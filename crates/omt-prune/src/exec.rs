//! Planning and executing a prune on a (workspace copy of a) world.
//!
//! Java: every region family of the dimension (`region/`, `entities/`,
//! `poi/`) is rebuilt with [`omt_java::RegionFile::retain`] — surviving
//! chunks are copied sector-verbatim, dead sectors reclaimed, emptied
//! regions deleted (UMT: "pruning deletes entities and points of interest
//! in the chunks"). Bedrock: one pass over the LevelDB deletes the columns'
//! records, `digp` lists and the actors they reference; **Optimize** then
//! compacts the database so the space is actually returned.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use omt_bedrock::BedrockWorld;
use omt_java::{JavaWorld, RegionFile};
use omt_java::region::RegionError;
use omt_world::{Edition, WorldError};
use rayon::prelude::*;
use thiserror::Error;

use crate::layer::Selection;

#[derive(Debug, Error)]
pub enum PruneError {
    #[error(transparent)]
    World(#[from] WorldError),
    #[error("I/O on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("region {path}: {source}")]
    Region { path: PathBuf, source: RegionError },
    #[error("not a Minecraft world: {0}")]
    NotAWorld(String),
    #[error("{0}")]
    Unsupported(&'static str),
}

pub type PruneResult<T> = Result<T, PruneError>;

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> PruneError + '_ {
    move |source| PruneError::Io { path: path.to_path_buf(), source }
}

/// One chunk column as the pruner sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkInfo {
    pub x: i32,
    pub z: i32,
    /// `InhabitedTime` in ticks (Java); `None` on Bedrock or when the scan
    /// was asked not to read chunk payloads or the value is unknown.
    pub inhabited: Option<i64>,
}

/// The chunks a selection would delete — shown to the user before Prune.
#[derive(Debug, Clone, Default)]
pub struct PrunePlan {
    pub dim: u8,
    pub total: usize,
    pub selected: Vec<(i32, i32)>,
}

impl PrunePlan {
    pub fn kept(&self) -> usize {
        self.total - self.selected.len()
    }
}

/// What a prune actually removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub chunks_deleted: usize,
    /// Java: region/entities/poi files rewritten / deleted.
    pub files_rewritten: usize,
    pub files_deleted: usize,
    /// Bedrock: records and actors removed.
    pub records_deleted: usize,
    pub actors_deleted: usize,
}

/// A world opened for pruning. Always operate on a workspace copy.
/// Handles are shared (`Arc`) so a GUI session can prune through the same
/// store it renders from — one LevelDB handle per world.
pub enum PruneWorld {
    Java(Arc<JavaWorld>),
    Bedrock(Arc<BedrockWorld>),
}

impl PruneWorld {
    /// Open writable. Detects the edition from the folder contents.
    pub fn open(root: &Path) -> PruneResult<Self> {
        match omt_world::detect(root).map_err(|e| PruneError::NotAWorld(e.to_string()))? {
            omt_world::Detected::JavaFolder { .. } => Ok(Self::Java(Arc::new(JavaWorld::open(root)?))),
            omt_world::Detected::BedrockFolder { .. } => {
                Ok(Self::Bedrock(Arc::new(BedrockWorld::open_writable(root)?)))
            }
            omt_world::Detected::Archive(p) => Err(PruneError::NotAWorld(format!(
                "{} is an archive; extract it into a workspace first",
                p.display()
            ))),
        }
    }

    pub fn edition(&self) -> Edition {
        match self {
            Self::Java(_) => Edition::Java,
            Self::Bedrock(_) => Edition::Bedrock,
        }
    }

    /// Present chunk columns; `with_time` reads Java chunk payloads for
    /// `InhabitedTime` (parallel per region).
    pub fn scan(&self, dim: u8, with_time: bool) -> PruneResult<Vec<ChunkInfo>> {
        match self {
            Self::Bedrock(w) => Ok(w
                .list_chunks(dim)?
                .into_iter()
                .map(|(x, z)| ChunkInfo { x, z, inhabited: None })
                .collect()),
            Self::Java(w) => {
                let Some(dir) = w.dimension_dir(dim) else { return Ok(Vec::new()) };
                let regions = region_files(&dir)?;
                let per: Vec<PruneResult<Vec<ChunkInfo>>> = regions
                    .par_iter()
                    .map(|(path, rx, rz)| scan_region(path, *rx, *rz, with_time))
                    .collect();
                let mut out = Vec::new();
                for r in per {
                    out.extend(r?);
                }
                out.sort_unstable_by_key(|c| (c.x, c.z));
                Ok(out)
            }
        }
    }

    /// Resolve the selection against the world's present chunks.
    pub fn plan(&self, dim: u8, selection: &Selection) -> PruneResult<PrunePlan> {
        let chunks = self.scan(dim, selection.needs_inhabited_time())?;
        let selected = chunks
            .iter()
            .filter(|c| selection.selects(c.x, c.z, c.inhabited))
            .map(|c| (c.x, c.z))
            .collect();
        Ok(PrunePlan { dim, total: chunks.len(), selected })
    }

    /// Delete the planned chunks.
    pub fn execute(&self, plan: &PrunePlan) -> PruneResult<PruneReport> {
        let doomed: HashSet<(i32, i32)> = plan.selected.iter().copied().collect();
        if doomed.is_empty() {
            return Ok(PruneReport::default());
        }
        match self {
            Self::Bedrock(w) => {
                let stats = w.delete_columns(plan.dim, &doomed)?;
                Ok(PruneReport {
                    chunks_deleted: stats.columns,
                    records_deleted: stats.records,
                    actors_deleted: stats.actors,
                    ..Default::default()
                })
            }
            Self::Java(w) => {
                let mut report = PruneReport::default();
                let mut changes = Vec::new();
                let touched: HashSet<_> = doomed.iter().map(|(x, z)| (x.div_euclid(32), z.div_euclid(32))).collect();
                for kind in ["region", "entities", "poi"] {
                    let Some(dir) = w.dimension_subdir(plan.dim, kind) else { continue };
                    let part = stage_regions(&dir, &doomed, &touched, &mut changes)?;
                    if kind == "region" {
                        report.chunks_deleted = part.chunks_deleted;
                    }
                    report.files_rewritten += part.files_rewritten;
                    report.files_deleted += part.files_deleted;
                }
                // All affected region families must be readable and every
                // replacement staged before the first destructive operation.
                for change in changes {
                    change.commit()?;
                }
                Ok(report)
            }
        }
    }

    /// UMT's **Optimize** tool: LevelDB compaction (Bedrock only). Java
    /// regions are already compacted by [`Self::execute`].
    pub fn optimize(&self) -> PruneResult<()> {
        match self {
            Self::Bedrock(w) => Ok(w.compact()?),
            Self::Java(_) => Err(PruneError::Unsupported(
                "Optimize is a Bedrock LevelDB compaction; Java regions are compacted when pruned",
            )),
        }
    }
}

fn region_files(dir: &Path) -> PruneResult<Vec<(PathBuf, i32, i32)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(dir)(e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io(dir))?;
        let p = entry.path();
        if let Some((rx, rz)) = RegionFile::coords_from_name(&p) {
            if !entry.file_type().map_err(io(&p))?.is_file() {
                return Err(io(&p)(std::io::Error::other("expected a region file")));
            }
            out.push((p, rx, rz));
        }
    }
    out.sort();
    Ok(out)
}

fn scan_region(path: &Path, rx: i32, rz: i32, with_time: bool) -> PruneResult<Vec<ChunkInfo>> {
    // Geometry selections need only the 8 KiB header. For time selections
    // read the payloads once per region, bounded for sparse or giant files.
    let error = |source| PruneError::Region { path: path.to_owned(), source };
    let bytes = if with_time && std::fs::metadata(path).map_err(io(path))?.len() <= 16 * 1024 * 1024 {
        Some(std::fs::read(path).map_err(io(path))?)
    } else {
        None
    };
    let region = match &bytes {
        Some(b) => RegionFile::from_bytes(path, b),
        None => RegionFile::open(path),
    }.map_err(error)?;
    Ok(region.chunk_coords(rx, rz).into_iter().map(|(x, z)| {
        let inhabited = if with_time {
            let chunk = match &bytes {
                Some(b) => region.read_chunk(b, x, z),
                None => region.read_chunk_from_file(x, z),
            };
            // Missing or unreadable time cannot be treated as zero. A
            // time filter (including an inverted one) must skip this chunk.
            chunk.ok().and_then(|n| {
                n.tag.get("InhabitedTime").or_else(|| n.tag.get("Level")?.get("InhabitedTime"))?
                    .as_i64().filter(|t| *t >= 0)
            })
        } else {
            None
        };
        ChunkInfo { x, z, inhabited }
    }).collect())
}

struct RegionChange {
    path: PathBuf,
    replacement: Option<tempfile::TempPath>,
    external: Vec<PathBuf>,
}

impl RegionChange {
    fn commit(self) -> PruneResult<()> {
        match self.replacement {
            Some(tmp) => tmp.persist(&self.path).map_err(|e| io(&self.path)(e.error))?,
            None => std::fs::remove_file(&self.path).map_err(io(&self.path))?,
        }
        // An interrupted replacement may leave unreferenced .mcc files.
        // Never delete payloads that are still referenced by the old header.
        for mcc in self.external {
            match std::fs::remove_file(&mcc) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(&mcc)(e)),
            }
        }
        Ok(())
    }
}

fn stage_regions(
    dir: &Path,
    doomed: &HashSet<(i32, i32)>,
    touched: &HashSet<(i32, i32)>,
    changes: &mut Vec<RegionChange>,
) -> PruneResult<PruneReport> {
    use std::io::Write;
    let mut report = PruneReport::default();
    for (path, rx, rz) in region_files(dir)? {
        if !touched.contains(&(rx, rz)) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(io(&path))?;
        let error = |source| PruneError::Region { path: path.clone(), source };
        let region = RegionFile::from_bytes(&path, &bytes).map_err(error)?;
        region.validate_for_rewrite(&bytes).map_err(error)?;
        let kept = region.retain(&bytes, rx, rz, |x, z| !doomed.contains(&(x, z)));
        if kept.removed.is_empty() {
            continue;
        }
        report.chunks_deleted += kept.removed.len();
        let external = kept.removed_external.iter().map(|(x,z)| dir.join(format!("c.{x}.{z}.mcc"))).collect();
        let replacement = match kept.image {
            Some(image) => {
                let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(io(&path))?;
                tmp.write_all(&image).map_err(io(&path))?;
                tmp.as_file().sync_all().map_err(io(&path))?;
                report.files_rewritten += 1;
                Some(tmp.into_temp_path())
            }
            None => {
                report.files_deleted += 1;
                None
            }
        };
        changes.push(RegionChange { path, replacement, external });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omt_java::RegionWriter;
    use omt_nbt::{ByteOrder, Nbt};
    use crate::{Layer, Shape, TimeOp};

    fn raw(s: &str) -> Vec<u8> {
        let tag = omt_nbt::snbt::from_snbt(s).unwrap();
        omt_nbt::write(&Nbt { name: String::new(), tag }, ByteOrder::Big).unwrap()
    }

    #[test]
    fn time_filters_never_assume_missing_or_damaged_chunks_are_new() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.0.0.mca");
        let mut writer = RegionWriter::new();
        writer.put(0, 0, raw("{InhabitedTime:0L}"), 0);
        writer.put(1, 0, raw("{Level:{InhabitedTime:150L}}"), 0);
        writer.put(2, 0, raw("{}"), 0);
        writer.put(3, 0, vec![10, 0], 0);
        std::fs::write(&path, writer.finish()).unwrap();
        let headers = scan_region(&path, 0, 0, false).unwrap();
        assert_eq!(headers.len(), 4);
        assert!(headers.iter().all(|c| c.inhabited.is_none()));
        let chunks = scan_region(&path, 0, 0, true).unwrap();
        assert_eq!(chunks.iter().map(|c| c.inhabited).collect::<Vec<_>>(), vec![Some(0), Some(150), None, None]);
        let layer = Layer::new(Shape::Time { op: TimeOp::Less, ticks: 100 });
        for layer in [layer.clone(), layer.inverted()] {
            assert_eq!(chunks.iter().filter(|c| layer.selects(c.x, c.z, c.inhabited)).count(), 1);
        }
    }

    #[test]
    fn corrupt_header_in_a_later_region_stops_deletion_before_any_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = RegionWriter::new();
        writer.put(0, 0, raw("{}"), 0);
        writer.put(1, 0, raw("{}"), 0);
        let image = writer.finish();
        let original = dir.path().join("r.0.0.mca");
        std::fs::write(&original, &image).unwrap();
        let mut corrupt = image.clone();
        corrupt.copy_within(0..4, 4);
        std::fs::write(dir.path().join("r.1.0.mca"), corrupt).unwrap();
        let mut changes = Vec::new();
        let doomed = HashSet::from([(0,0), (32,0)]);
        let touched = HashSet::from([(0,0), (1,0)]);
        assert!(stage_regions(dir.path(), &doomed, &touched, &mut changes).is_err());
        assert_eq!(changes.len(), 1);
        drop(changes);
        assert_eq!(std::fs::read(original).unwrap(), image);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
