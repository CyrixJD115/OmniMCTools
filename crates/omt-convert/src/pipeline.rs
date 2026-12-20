//! The per-chunk conversion pipeline (PLAN §4 M3): `read → parse → remap →
//! serialize`, parallel over chunks with rayon — UMT's task stages
//! Load/Parse/Prepare/Convert/Clean minus Light/Render (latest-only scope).
//!
//! The pipelines are pure with respect to the target:
//! - [`convert_java_chunks`] produces per-chunk Bedrock record writes;
//!   [`apply_conversions`] applies them to a Bedrock world.
//! - [`convert_bedrock_chunks`] (M3b, the reverse direction) produces
//!   per-chunk Java NBT payloads + carried entity lists;
//!   [`apply_java_conversions`] writes them into a Java world folder
//!   (region files + entity regions, merged with existing content).
//!
//! Dry-run = skip the apply step and keep the reports.

use rayon::prelude::*;
use std::collections::BTreeMap;
use std::path::Path;

use omt_bedrock::BedrockWorld;
use omt_java::{JavaWorld, RegionWriter, region::RegionFile};
use omt_nbt::{ByteOrder, Container, Nbt, Tag};

use crate::chunk_bedrock::{ChunkConversion, ChunkWrites, java_chunk_to_bedrock};
use crate::chunk_java::{JavaChunk, parse_java_chunk};
use crate::chunk_to_java::{BedrockConversion, JavaChunkWrite};
use crate::entities::entity_region_root;
use crate::error::{ConvertError, Result};
use crate::loss::ConversionReport;
use crate::proto::ProtoFilter;
use crate::rules::RegistryRules;

/// Pipeline configuration. The default rule table is the embedded
/// generated registry (`tools/registry-gen` output) — build a custom
/// `ConvertOptions` to override it.
#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub filter: ProtoFilter,
    pub rules: RegistryRules,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self { filter: ProtoFilter::default(), rules: RegistryRules::embedded().clone() }
    }
}


/// One chunk's pipeline outcome.
#[derive(Debug, Clone)]
pub enum ChunkOutcome {
    Converted(Box<ChunkWrites>),
    SkippedProto { report: ConversionReport },
    Failed { error: String },
}

/// Aggregate result of converting every Java chunk of one dimension.
#[derive(Debug, Default)]
pub struct DimensionOutcome {
    pub converted: Vec<(i32, i32)>,
    /// Raw records for every converted chunk, ready to apply.
    pub writes: Vec<ChunkWrites>,
    pub skipped_proto: usize,
    pub failed: Vec<(i32, i32, String)>,
    /// Per-chunk loss ledgers, in conversion order.
    pub reports: Vec<ConversionReport>,
}

impl DimensionOutcome {
    /// Merged loss ledger (one row per loss across all chunks).
    pub fn merged_report(&self) -> ConversionReport {
        let mut merged = ConversionReport::new();
        for r in &self.reports {
            merged.extend(r);
        }
        merged
    }
}

/// Convert every Java chunk in `dim` (read → parse → remap → serialize).
/// No writes happen here; see [`apply_conversions`].
pub fn convert_java_chunks(
    java: &JavaWorld,
    dim: u8,
    opts: &ConvertOptions,
) -> Result<DimensionOutcome> {
    let coords = java
        .list_chunks(dim)
        .map_err(|e| ConvertError::Store(format!("listing Java chunks: {e}")))?;

    Ok(convert_java_batch(java, dim, opts, &coords))
}

pub(crate) fn convert_java_batch(
    java: &JavaWorld,
    dim: u8,
    opts: &ConvertOptions,
    coords: &[(i32, i32)],
) -> DimensionOutcome {
    let outcomes: Vec<(i32, i32, ChunkOutcome)> = coords
        .par_iter()
        .map(|&(x, z)| {
            let outcome = convert_one(java, dim, x, z, opts);
            (x, z, outcome)
        })
        .collect();

    let mut result = DimensionOutcome::default();
    for (x, z, outcome) in outcomes {
        match outcome {
            ChunkOutcome::Converted(writes) => {
                result.reports.push(writes.report.clone());
                result.converted.push((writes.x, writes.z));
                result.writes.push(*writes);
            }
            ChunkOutcome::SkippedProto { report } => {
                result.reports.push(report);
                result.skipped_proto += 1;
            }
            ChunkOutcome::Failed { error } => result.failed.push((x, z, error)),
        }
    }
    result.converted.sort_unstable();
    result
}

/// Pipeline stages for one chunk. Parse errors are per-chunk failures, not
/// pipeline aborts — one corrupt chunk must not stop a world conversion.
fn convert_one(
    java: &JavaWorld,
    dim: u8,
    x: i32,
    z: i32,
    opts: &ConvertOptions,
) -> ChunkOutcome {
    let nbt = match java.read_chunk_nbt(dim, x, z) {
        Ok(Some(nbt)) => nbt,
        Ok(None) => {
            return ChunkOutcome::Failed { error: "chunk vanished between list and read".into() };
        }
        Err(e) => return ChunkOutcome::Failed { error: format!("read: {e}") },
    };
    let parsed: Result<JavaChunk> = parse_java_chunk(&nbt)
        .map_err(|e| ConvertError::Store(format!("parse ({x},{z}): {e}")));
    let mut parsed = match parsed {
        Ok(p) => p,
        Err(e) => return ChunkOutcome::Failed { error: e.to_string() },
    };
    if (parsed.x, parsed.z) != (x, z) {
        return ChunkOutcome::Failed {
            error: format!("NBT position ({},{}) disagrees with region slot", parsed.x, parsed.z),
        };
    }
    let entities = read_java_entities(java, dim, x, z).map(|list| parsed.entities = list);
    match java_chunk_to_bedrock(&parsed, dim, &opts.rules, &opts.filter) {
        Ok(ChunkConversion::Converted(mut writes)) => {
            if let Err(error) = entities {
                writes.report.dropped(format!("entities ({x},{z})"), error);
            }
            ChunkOutcome::Converted(Box::new(writes))
        }
        Ok(ChunkConversion::SkippedProto { report }) => ChunkOutcome::SkippedProto { report },
        Err(e) => ChunkOutcome::Failed { error: e.to_string() },
    }
}

/// Entities of one chunk from its Java entity region (empty when the
/// region or chunk is absent — vanilla omits empty entity chunks).
fn read_java_entities(java: &JavaWorld, dim: u8, x: i32, z: i32) -> std::result::Result<Vec<Tag>, String> {
    let Some(dir) = java.entity_dimension_dir(dim) else { return Ok(Vec::new()) };
    let path = dir.join(format!("r.{}.{}.mca", x.div_euclid(32), z.div_euclid(32)));
    // The region may be many MiB. Read its header and just this chunk.
    let region = match RegionFile::open(&path) {
        Err(omt_java::region::RegionError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other.map_err(|e| e.to_string())?,
    };
    if !region.contains(x, z) {
        return Ok(Vec::new());
    }
    let mut nbt = region.read_chunk_from_file(x, z).map_err(|e| e.to_string())?;
    match nbt.tag.get_mut("Entities") {
        Some(Tag::List(l)) => Ok(std::mem::take(l)),
        _ => Err("entity region chunk lacks an Entities list".into()),
    }
}

/// Apply converted records to a writable Bedrock world: delete the chunk
/// column's existing records first (stale subchunks must not survive a
/// re-conversion), then batched-put the new ones. Consumes the writes out
/// of `outcome`; a dry run simply never calls this.
pub fn apply_conversions(
    bedrock: &BedrockWorld,
    dim: u8,
    outcome: &mut DimensionOutcome,
) -> Result<usize> {
    let writes = std::mem::take(&mut outcome.writes);
    // Clear every target column in one database pass (not one per chunk).
    let columns: std::collections::HashSet<(i32, i32)> = writes.iter().map(|w| (w.x, w.z)).collect();
    bedrock
        .delete_columns(dim, &columns)
        .map_err(|e| ConvertError::Store(format!("clearing target columns: {e}")))?;
    write_new_columns(bedrock, writes)
}

/// A fresh destination has no stale columns to remove. A delete scan per
/// batch would rescan every previously written record.
pub(crate) fn write_new_columns(bedrock: &BedrockWorld, writes: Vec<ChunkWrites>) -> Result<usize> {
    let mut applied = 0;
    for w in writes {
        bedrock
            .raw_put_many(&w.records)
            .map_err(|e| ConvertError::Store(format!("writing ({},{}): {e}", w.x, w.z)))?;
        applied += 1;
    }
    Ok(applied)
}

// ---------------------------------------------------------------------------
// Reverse direction (M3b): Bedrock → Java
// ---------------------------------------------------------------------------

/// One chunk's reverse-direction outcome.
#[derive(Debug, Clone)]
pub enum BedrockOutcome {
    Converted(Box<JavaChunkWrite>),
    SkippedProto { report: ConversionReport },
    Failed { error: String },
}

/// Aggregate result of converting every Bedrock chunk of one dimension
/// toward Java.
#[derive(Debug, Default)]
pub struct JavaDimensionOutcome {
    pub converted: Vec<(i32, i32)>,
    /// Java NBT payloads + carried entity lists, ready for
    /// [`apply_java_conversions`].
    pub writes: Vec<JavaChunkWrite>,
    pub skipped_proto: usize,
    pub failed: Vec<(i32, i32, String)>,
    pub reports: Vec<ConversionReport>,
    /// The Java `DataVersion` stamped on chunks and entity-region roots
    /// (workspace registry pin).
    pub data_version: u32,
}

impl JavaDimensionOutcome {
    /// Merged loss ledger (one row per loss across all chunks).
    pub fn merged_report(&self) -> ConversionReport {
        let mut merged = ConversionReport::new();
        for r in &self.reports {
            merged.extend(r);
        }
        merged
    }
}

/// Convert every Bedrock chunk in `dim` (read → parse → remap → serialize)
/// toward Java. No writes happen here; see [`apply_java_conversions`].
///
/// This dry-run API retains all converted payloads for the caller.
/// Whole-world conversion calls the same worker per region instead.
pub fn convert_bedrock_chunks(
    bedrock: &BedrockWorld,
    dim: u8,
    opts: &ConvertOptions,
) -> Result<JavaDimensionOutcome> {
    let coords = bedrock
        .list_chunks(dim)
        .map_err(|e| ConvertError::Store(format!("listing Bedrock chunks: {e}")))?;
    Ok(convert_bedrock_batch(bedrock, dim, opts, &opts.rules.reverse(), &coords))
}

pub(crate) fn convert_bedrock_batch(
    bedrock: &BedrockWorld,
    dim: u8,
    opts: &ConvertOptions,
    reverse: &crate::rules::ReverseBlockRules,
    coords: &[(i32, i32)],
) -> JavaDimensionOutcome {
    let data_version = omt_versions::registry().java_data_version;
    const READ_BATCH: usize = 256;
    let mut result = JavaDimensionOutcome {
        data_version,
        ..Default::default()
    };
    for batch in coords.chunks(READ_BATCH) {
        let read: Vec<(i32, i32, BedrockOutcome)> = batch
            .par_iter()
            .map(|&(x, z)| {
                let records = bedrock.column_records(dim, x, z);
                let mut overlays = crate::layers::Overlays::default();
                let decoded = records.and_then(|r| BedrockWorld::decode_column_with_layers(
                    dim, x, z, &r, |y, sub| overlays.capture(y, sub),
                ));
                let outcome = match decoded {
                    Ok(Some(chunk)) => match crate::chunk_to_java::convert_with_layers(
                        &chunk,
                        &opts.rules,
                        reverse,
                        &opts.filter,
                        data_version,
                        overlays,
                    ) {
                        Ok(BedrockConversion::Converted(writes)) => {
                            BedrockOutcome::Converted(Box::new(writes))
                        }
                        Ok(BedrockConversion::SkippedProto { report }) => {
                            BedrockOutcome::SkippedProto { report }
                        }
                        Err(e) => BedrockOutcome::Failed { error: e.to_string() },
                    },
                    Ok(None) => BedrockOutcome::Failed {
                        error: "chunk vanished between list and read".into(),
                    },
                    Err(e) => BedrockOutcome::Failed { error: format!("read: {e}") },
                };
                (x, z, outcome)
            })
            .collect();
        for (x, z, outcome) in read {
            match outcome {
                BedrockOutcome::Converted(writes) => {
                    result.reports.push(writes.report.clone());
                    result.converted.push((writes.x, writes.z));
                    result.writes.push(*writes);
                }
                BedrockOutcome::SkippedProto { report } => {
                    result.reports.push(report);
                    result.skipped_proto += 1;
                }
                BedrockOutcome::Failed { error } => result.failed.push((x, z, error)),
            }
        }
    }
    result.converted.sort_unstable();
    result
}

/// Apply converted chunks to a Java world folder: scaffold a minimal
/// `level.dat` when the folder has none, then write/merge region files and
/// entity regions under [`omt_java::store::writer_dimension_dir`] (26.3
/// namespaced layout for new targets, classic kept for classic targets). Existing chunks
/// of rewritten regions are carried over untouched; existing entity-region
/// payloads keep their raw bytes. `level_name` is only used for the
/// scaffold (full `level.dat` field mapping is M4). Consumes the writes;
/// a dry run never calls this.
pub fn apply_java_conversions(
    java_root: &Path,
    dim: u8,
    outcome: &mut JavaDimensionOutcome,
    level_name: Option<&str>,
) -> Result<usize> {
    if !java_root.join("level.dat").is_file() {
        scaffold_java_world(java_root, level_name, outcome.data_version)?;
    }
    let writes = std::mem::take(&mut outcome.writes);

    // Group by region so each region file is rewritten once.
    let mut by_region: BTreeMap<(i32, i32), Vec<&JavaChunkWrite>> = BTreeMap::new();
    for w in &writes {
        let key = (w.x.div_euclid(32), w.z.div_euclid(32));
        by_region.entry(key).or_default().push(w);
    }

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    let converted_keys: std::collections::BTreeSet<(i32, i32)> =
        writes.iter().map(|w| (w.x, w.z)).collect();

    for (&(rx, rz), chunks) in &by_region {
        // Terrain region: converted payloads + carried-over existing chunks.
        let mut writer = RegionWriter::new();
        merge_existing(
            &omt_java::store::writer_dimension_dir(java_root, dim, "region").join(format!("r.{rx}.{rz}.mca")),
            rx,
            rz,
            &converted_keys,
            &mut writer,
        )?;
        for w in chunks {
            writer.put(w.x, w.z, w.chunk_nbt.clone(), timestamp);
        }
        // Entity region: one root per converted chunk (findings Task C
        // shape; carried opaquely from `read_chunk_full`'s digp walk).
        let mut entities_writer = RegionWriter::new();
        merge_existing(
            &omt_java::store::writer_dimension_dir(java_root, dim, "entities").join(format!("r.{rx}.{rz}.mca")),
            rx,
            rz,
            &converted_keys,
            &mut entities_writer,
        )?;
        for w in chunks {
            let root = entity_region_root(w.x, w.z, outcome.data_version as i32, w.entities.clone());
            let raw = omt_nbt::write(&Nbt { name: String::new(), tag: root }, ByteOrder::Big)
                .map_err(|e| ConvertError::Store(format!("entity root NBT: {e}")))?;
            entities_writer.put(w.x, w.z, raw, timestamp);
        }
        // Read and validate both existing region files before changing either.
        let dir = omt_java::store::writer_dimension_dir(java_root, dim, "region");
        std::fs::create_dir_all(&dir)
            .map_err(|e| ConvertError::Store(format!("creating {}: {e}", dir.display())))?;
        writer.finish_image().write_to(&dir, rx, rz)
            .map_err(|e| ConvertError::Store(format!("writing region r.{rx}.{rz}: {e}")))?;

        let edir = omt_java::store::writer_dimension_dir(java_root, dim, "entities");
        std::fs::create_dir_all(&edir)
            .map_err(|e| ConvertError::Store(format!("creating {}: {e}", edir.display())))?;
        entities_writer.finish_image().write_to(&edir, rx, rz)
            .map_err(|e| ConvertError::Store(format!("writing entities r.{rx}.{rz}: {e}")))?;
    }
    Ok(writes.len())
}

/// Carry every existing chunk of an on-disk region file (skipping chunks
/// the conversion replaces) into `writer`. An unreadable file aborts
/// the merge so existing data stays on disk.
fn merge_existing(
    path: &Path,
    rx: i32,
    rz: i32,
    converted: &std::collections::BTreeSet<(i32, i32)>,
    writer: &mut RegionWriter,
) -> Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(ConvertError::Store(format!("reading {}: {e}", path.display()))),
    };
    let invalid = |e| ConvertError::Store(format!("refusing to replace {}: {e}", path.display()));
    let region = RegionFile::from_bytes(path, &bytes).map_err(invalid)?;
    region.validate_for_rewrite(&bytes).map_err(invalid)?;
    for (x, z) in region.chunk_coords(rx, rz) {
        if converted.contains(&(x, z)) {
            continue;
        }
        let ts = region.timestamp(x, z).unwrap_or(0);
        let raw = region.read_raw(&bytes, x, z).map_err(|e| {
            ConvertError::Store(format!("carrying over ({x},{z}) from {}: {e}", path.display()))
        })?;
        writer.put(x, z, raw, ts);
    }
    Ok(())
}

/// Minimal Java world scaffold (OMT design — full `level.dat` field
/// mapping is M4): a gzip `Data` compound with `DataVersion` (registry
/// pin) and `LevelName`. The target game fills every other field with its
/// defaults.
fn scaffold_java_world(root: &Path, level_name: Option<&str>, data_version: u32) -> Result<()> {
    let nbt = Nbt {
        name: String::new(),
        tag: Tag::Compound(vec![(
            "Data".to_string(),
            Tag::Compound(vec![
                ("DataVersion".to_string(), Tag::Int(data_version as i32)),
                (
                    "LevelName".to_string(),
                    Tag::String(level_name.unwrap_or("Converted World").to_string()),
                ),
            ]),
        )]),
    };
    std::fs::create_dir_all(root)
        .map_err(|e| ConvertError::Store(format!("creating {}: {e}", root.display())))?;
    let bytes = Container::Gzip
        .encode(&omt_nbt::write(&nbt, ByteOrder::Big).map_err(|e| ConvertError::Store(format!("scaffold NBT: {e}")))?);
    std::fs::write(root.join("level.dat"), bytes)
        .map_err(|e| ConvertError::Store(format!("writing {}: {e}", root.join("level.dat").display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_report_accumulates() {
        let mut a = ConversionReport::new();
        a.dropped("x", "one");
        let mut b = ConversionReport::new();
        b.dropped("y", "two");
        let out = DimensionOutcome {
            converted: vec![(0, 0), (1, 1)],
            writes: vec![],
            skipped_proto: 1,
            failed: vec![],
            reports: vec![a, b],
        };
        assert_eq!(out.merged_report().losses.len(), 2);
        assert_eq!(out.converted.len(), 2);
    }
}
