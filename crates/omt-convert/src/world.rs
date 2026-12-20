//! Whole-world conversion (UMT Converter: input world → output edition →
//! options → convert → save). Builds a brand-new target world folder:
//! settings via [`crate::level`], chunks per enabled dimension via the
//! per-chunk pipeline. The source is only read.

use std::path::{Path, PathBuf};

use omt_world::Edition;

use crate::error::{ConvertError, Result};
use crate::loss::ConversionReport;
use crate::pipeline::{self, ConvertOptions};
use crate::proto::ProtoFilter;
use crate::rules::RegistryRules;

/// UMT converter options that apply to latest ⇄ latest conversion.
#[derive(Debug, Clone)]
pub struct WorldOptions {
    /// Overworld / Nether / End.
    pub dims: [bool; 3],
    /// "Skip Partially-Generated Chunks" (UMT default on).
    pub skip_partial: bool,
    /// "Game Mode" override for the output world.
    pub game_mode: Option<i32>,
    /// Output world name (defaults to the source's).
    pub level_name: Option<String>,
}

impl Default for WorldOptions {
    fn default() -> Self {
        Self { dims: [true; 3], skip_partial: true, game_mode: None, level_name: None }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DimSummary {
    pub dim: u8,
    pub converted: usize,
    pub skipped_proto: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Default)]
pub struct WorldReport {
    pub output: PathBuf,
    pub dims: Vec<DimSummary>,
    pub losses: ConversionReport,
}

impl WorldReport {
    pub fn total_converted(&self) -> usize {
        self.dims.iter().map(|d| d.converted).sum()
    }
}

impl DimSummary {
    fn collect(
        &mut self,
        losses: &mut ConversionReport,
        converted: usize,
        skipped: usize,
        failed: Vec<(i32, i32, String)>,
        reports: Vec<ConversionReport>,
    ) {
        self.converted += converted;
        self.skipped_proto += skipped;
        self.failed += failed.len();
        for (x, z, err) in failed {
            losses.dropped(format!("{} chunk ({x},{z})", dim_name(self.dim)), err);
        }
        for mut report in reports {
            losses.losses.append(&mut report.losses);
        }
    }

    fn progress(&self, total: usize, progress: &(dyn Fn(String) + Sync)) {
        let done = self.converted + self.failed + self.skipped_proto;
        progress(format!("{} · {done}/{total} chunks processed", dim_name(self.dim)));
    }
}

/// Convert `src` (any supported world folder) into a new world at `dst`
/// in edition `to`. `dst` must not exist yet. `progress` receives short
/// stage messages.
pub fn convert_world(src: &Path, dst: &Path, to: Edition, opts: &WorldOptions, progress: &(dyn Fn(String) + Sync)) -> Result<WorldReport> {
    if dst.exists() {
        return Err(ConvertError::Store(format!("{} already exists — pick a new output folder", dst.display())));
    }
    if opts.game_mode.is_some_and(|g| !(0..=3).contains(&g)) {
        return Err(ConvertError::Store("game mode must be between 0 and 3".into()));
    }
    if !opts.dims.iter().any(|&d| d) {
        return Err(ConvertError::Store("select at least one dimension".into()));
    }
    let detected = omt_world::detect(src).map_err(|e| ConvertError::Store(e.to_string()))?;
    let copts = ConvertOptions { filter: ProtoFilter::new(opts.skip_partial), rules: RegistryRules::embedded().clone() };
    let mut report = WorldReport { output: dst.to_path_buf(), ..Default::default() };
    let io = |e: std::io::Error| ConvertError::Store(format!("{}: {e}", dst.display()));
    let create = || -> Result<()> {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::create_dir(dst).map_err(io)
    };
    match (detected, to) {
        (omt_world::Detected::JavaFolder { .. }, Edition::Bedrock) => {
            let java = omt_java::JavaWorld::open(src).map_err(|e| ConvertError::Store(e.to_string()))?;
            let mut settings = crate::level::try_read_java_settings(src)?;
            if let Some(n) = &opts.level_name {
                settings.name = Some(n.clone());
            }
            create()?;
            std::fs::write(dst.join("level.dat"), crate::level::bedrock_level_with_report(&settings, opts.game_mode, &mut report.losses)?).map_err(io)?;
            std::fs::write(dst.join("levelname.txt"), settings.name.clone().unwrap_or_else(|| "Converted World".into())).map_err(io)?;
            let mut target = omt_bedrock::BedrockWorld::open_writable(dst).map_err(|e| ConvertError::Store(e.to_string()))?;
            for dim in 0..3u8 {
                if !opts.dims[dim as usize] {
                    continue;
                }
                progress(format!("Converting {}…", dim_name(dim)));
                let coords = java.list_chunks(dim).map_err(|e| ConvertError::Store(e.to_string()))?;
                let mut summary = DimSummary { dim, ..Default::default() };
                for batch in coords.chunks(256) {
                    let outcome = pipeline::convert_java_batch(&java, dim, &copts, batch);
                    let written = pipeline::write_new_columns(&target, outcome.writes)?;
                    summary.collect(&mut report.losses, written, outcome.skipped_proto, outcome.failed, outcome.reports);
                    summary.progress(coords.len(), progress);
                }
                report.dims.push(summary);
            }
            progress("Flushing database…".into());
            omt_world::WorldStore::flush(&mut target).map_err(|e| ConvertError::Store(e.to_string()))?;
        }
        (omt_world::Detected::BedrockFolder { level_dat, .. }, Edition::Java) => {
            let source = omt_bedrock::BedrockWorld::open_read_only(src).map_err(|e| ConvertError::Store(e.to_string()))?;
            let mut tag = level_dat.nbt.tag.clone();
            if let Some(n) = &opts.level_name {
                tag.insert("LevelName", omt_nbt::Tag::String(n.clone()));
            }
            let index = source.column_index().map_err(|e| ConvertError::Store(e.to_string()))?;
            let reverse = copts.rules.reverse();
            create()?;
            crate::level::write_java_level_with_report(dst, &tag, omt_versions::registry().java_data_version, opts.game_mode, &mut report.losses)?;
            for dim in 0..3u8 {
                if !opts.dims[dim as usize] {
                    continue;
                }
                progress(format!("Converting {}…", dim_name(dim)));
                // Every region is written once. At most 1024 chunk payloads
                // are retained even when the dimension has millions.
                let mut coords: Vec<_> = index.dim(dim).map(|d| d.chunks().iter().collect()).unwrap_or_default();
                let region = |&(x, z): &(i32, i32)| (x.div_euclid(32), z.div_euclid(32));
                coords.sort_unstable_by_key(region);
                let mut summary = DimSummary { dim, ..Default::default() };
                for batch in coords.chunk_by(|a, b| region(a) == region(b)) {
                    let mut outcome = pipeline::convert_bedrock_batch(&source, dim, &copts, &reverse, batch);
                    let written = pipeline::apply_java_conversions(dst, dim, &mut outcome, None)?;
                    summary.collect(&mut report.losses, written, outcome.skipped_proto, outcome.failed, outcome.reports);
                    summary.progress(coords.len(), progress);
                }
                report.dims.push(summary);
            }
            if let Some(icon) = ["world_icon.jpeg"].iter().map(|n| src.join(n)).find(|p| p.is_file()) {
                // Java expects icon.png; keep the Bedrock JPEG beside it
                // rather than mislabeling the format.
                let _ = std::fs::copy(icon, dst.join("world_icon.jpeg"));
            }
        }
        (omt_world::Detected::JavaFolder { .. }, Edition::Java) | (omt_world::Detected::BedrockFolder { .. }, Edition::Bedrock) => {
            return Err(ConvertError::Store("source and output edition are the same — both are already the latest version; nothing to convert".into()));
        }
        (omt_world::Detected::Archive(p), _) => {
            return Err(ConvertError::Store(format!("{} is an archive; open it through a workspace first", p.display())));
        }
    }
    progress("Done.".into());
    Ok(report)
}

fn dim_name(dim: u8) -> &'static str {
    omt_world::Dimension::from_id(dim).map(|d| d.name()).unwrap_or("?")
}
