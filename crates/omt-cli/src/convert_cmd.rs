//! `omt convert item-stack` — hand-testable Java ⇄ Bedrock stack mapping.
//!
//! Reads one item stack as SNBT (argument or stdin) and writes the
//! converted stack as pretty SNBT on stdout. The loss ledger always goes
//! to stderr so piping stays clean.

use std::io::{IsTerminal, Read};

use omt_convert::{
    ConversionReport, ItemConvertOpts, StackEra, apply_conversions, apply_java_conversions,
    bedrock_stack_to_java, convert_bedrock_chunks, convert_java_chunks, java_stack_to_bedrock,
    load_rules,
};
use omt_nbt::Tag;
use omt_nbt::snbt::{from_snbt, to_snbt_pretty};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Convert one item stack given as SNBT (stdin when omitted).
    ItemStack {
        /// Convert a Java stack (either era) to Bedrock item NBT.
        #[arg(long, conflicts_with = "to_java")]
        to_bedrock: bool,

        /// Convert a Bedrock stack to Java item NBT.
        #[arg(long)]
        to_java: bool,

        /// With --to-java: emit the pre-1.20.5 (`tag`) layout instead of
        /// 1.20.5+ `components`.
        #[arg(long, requires = "to_java")]
        legacy_java: bool,

        /// The stack as SNBT; read from stdin when omitted.
        snbt: Option<String>,
    },

    /// Convert chunk columns between worlds, either direction
    /// (`--to-bedrock` is the default, mirroring the item-stack command).
    /// Record-bearing columns of the target are replaced — always convert
    /// into a disposable copy of the source.
    Chunks {
        /// Convert a Java world into the Bedrock world (default).
        #[arg(long, conflicts_with = "to_java")]
        to_bedrock: bool,

        /// Convert a Bedrock world into the Java world folder (`--java`
        /// is the target; created when missing).
        #[arg(long)]
        to_java: bool,

        /// Java world folder (source for --to-bedrock, target for --to-java).
        #[arg(long)]
        java: std::path::PathBuf,

        /// Bedrock world folder (target for --to-bedrock, source for --to-java).
        #[arg(long)]
        bedrock: std::path::PathBuf,

        /// Dimension to convert.
        #[arg(long, value_enum, default_value = "overworld")]
        dim: DimArg,

        /// Rule table RON (block state mappings, extra biome ids); seeded
        /// defaults when omitted.
        #[arg(long)]
        rules: Option<std::path::PathBuf>,

        /// Keep proto chunks (default: skip, UMT `skipProtoChunks` ON).
        #[arg(long)]
        keep_proto: bool,

        /// Convert and print the report without touching the target.
        #[arg(long)]
        dry_run: bool,
    },
    /// Convert a whole world into a NEW world folder of the other edition
    /// (level.dat settings + every enabled dimension). The source is only read.
    World {
        /// Source world folder or archive (.zip/.mcworld).
        src: std::path::PathBuf,
        /// New output folder (must not exist; `.mcworld`/`.zip` → archive).
        dst: std::path::PathBuf,
        /// Output edition.
        #[arg(long, value_enum)]
        to: EditionArg,
        /// Dimensions to convert (repeatable; default all three).
        #[arg(long, value_enum)]
        dim: Vec<DimArg>,
        /// Keep partially-generated chunks (default: skip, as UMT).
        #[arg(long)]
        keep_proto: bool,
        /// Override the output game mode (0 survival, 1 creative, 2 adventure, 3 spectator).
        #[arg(long)]
        game_mode: Option<i32>,
        /// Output world name.
        #[arg(long)]
        name: Option<String>,
        /// Print the N most frequent loss rows (grouped).
        #[arg(long, default_value_t = 0)]
        losses: usize,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum EditionArg {
    Java,
    Bedrock,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum DimArg {
    Overworld,
    Nether,
    End,
}

impl From<DimArg> for u8 {
    fn from(d: DimArg) -> u8 {
        match d {
            DimArg::Overworld => 0,
            DimArg::Nether => 1,
            DimArg::End => 2,
        }
    }
}

/// The loss kind tallies shown in the summary.
fn loss_tally(report: &omt_convert::ConversionReport) -> String {
    use omt_convert::LossKind;
    let kinds = [
        LossKind::FieldDropped,
        LossKind::ValueCoerced,
        LossKind::MixedEra,
        LossKind::UnmappedId,
        LossKind::UnsupportedComponent,
    ];
    let parts: Vec<String> = kinds
        .iter()
        .map(|k| (k.label(), report.count_with_kind(*k)))
        .filter(|(_, n)| *n > 0)
        .map(|(label, n)| format!("{label}={n}"))
        .collect();
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(", ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    ToBedrock,
    ToJava,
}

fn run_chunks(
    to_java: bool,
    java: std::path::PathBuf,
    bedrock: std::path::PathBuf,
    dim: DimArg,
    rules: Option<std::path::PathBuf>,
    keep_proto: bool,
    dry_run: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let direction = if to_java { Direction::ToJava } else { Direction::ToBedrock };
    let rules = match &rules {
        Some(path) => load_rules(path).map_err(|e| format!("rule table: {e}"))?,
        // The embedded generated table (tools/registry-gen output) is the
        // production default; --rules overrides it wholesale.
        None => omt_convert::RegistryRules::embedded().clone(),
    };
    let opts = omt_convert::ConvertOptions {
        filter: omt_convert::ProtoFilter::new(!keep_proto),
        rules,
    };

    match direction {
        Direction::ToBedrock => {
            let java = omt_java::JavaWorld::open(&java)?;
            let mut outcome = convert_java_chunks(&java, dim.into(), &opts)?;
            println!("direction: Java → Bedrock");
            println!(
                "chunks: {} converted, {} skipped (proto), {} failed",
                outcome.converted.len(),
                outcome.skipped_proto,
                outcome.failed.len(),
            );
            for (x, z, err) in outcome.failed.iter().take(10) {
                eprintln!("  failed ({x},{z}): {err}");
            }
            if dry_run {
                println!("dry run: target untouched");
            } else {
                use omt_world::WorldStore;
                let mut target = omt_bedrock::BedrockWorld::open_writable(&bedrock)?;
                let applied = apply_conversions(&target, dim.into(), &mut outcome)?;
                target.flush().map_err(|e| format!("flush: {e}"))?;
                println!("applied {applied} chunk columns to {}", bedrock.display());
            }
            println!("losses: {}", loss_tally(&outcome.merged_report()));
        }
        Direction::ToJava => {
            let source = omt_bedrock::BedrockWorld::open_read_only(&bedrock)?;
            let mut outcome = convert_bedrock_chunks(&source, dim.into(), &opts)?;
            println!("direction: Bedrock → Java");
            println!(
                "chunks: {} converted, {} skipped (proto), {} failed",
                outcome.converted.len(),
                outcome.skipped_proto,
                outcome.failed.len(),
            );
            for (x, z, err) in outcome.failed.iter().take(10) {
                eprintln!("  failed ({x},{z}): {err}");
            }
            if dry_run {
                println!("dry run: target untouched");
            } else {
                let applied = apply_java_conversions(
                    &java,
                    dim.into(),
                    &mut outcome,
                    source.levelname.as_deref(),
                )?;
                println!("applied {applied} chunk columns to {}", java.display());
            }
            println!("losses: {}", loss_tally(&outcome.merged_report()));
        }
    }
    Ok(())
}

pub fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    match &args.command {
        Command::ItemStack { to_bedrock, to_java, legacy_java, snbt } => {
            run_item_stack(*to_bedrock, *to_java, *legacy_java, snbt)
        }
        Command::Chunks { to_java, java, bedrock, dim, rules, keep_proto, dry_run, .. } => {
            run_chunks(*to_java, java.clone(), bedrock.clone(), *dim, rules.clone(), *keep_proto, *dry_run)
        }
        Command::World { src, dst, to, dim, keep_proto, game_mode, name, losses } => run_world(&WorldJob {
            src,
            dst,
            to: *to,
            dims: dim,
            keep_proto: *keep_proto,
            game_mode: *game_mode,
            name: name.clone(),
            top_losses: *losses,
        }),
    }
}

struct WorldJob<'a> {
    src: &'a std::path::Path,
    dst: &'a std::path::Path,
    to: EditionArg,
    dims: &'a [DimArg],
    keep_proto: bool,
    game_mode: Option<i32>,
    name: Option<String>,
    top_losses: usize,
}

fn run_world(job: &WorldJob<'_>) -> Result<(), Box<dyn std::error::Error>> {
    use omt_world::workspace::{self, Workspace};
    let WorldJob { src, dst, to, dims, keep_proto, game_mode, ref name, top_losses } = *job;
    let name = name.clone();
    let mut opts = omt_convert::world::WorldOptions { skip_partial: !keep_proto, game_mode, level_name: name, ..Default::default() };
    if !dims.is_empty() {
        opts.dims = [false; 3];
        for d in dims {
            opts.dims[u8::from(*d) as usize] = true;
        }
    }
    let edition = match to {
        EditionArg::Java => omt_world::Edition::Java,
        EditionArg::Bedrock => omt_world::Edition::Bedrock,
    };
    if dst.try_exists()? {
        return Err(format!("{} already exists. Choose a new destination.", dst.display()).into());
    }
    // Archives in, archives out: work through workspaces.
    let src_ws = workspace::is_archive(src).then(|| Workspace::open(src, &workspace::default_base())).transpose()?;
    let src_root = src_ws.as_ref().map_or_else(|| src.to_path_buf(), |w| w.root().to_path_buf());
    let scratch = workspace::is_archive(dst)
        .then(|| tempfile::Builder::new().prefix("omt-convert-").tempdir())
        .transpose()?;
    let out_dir = scratch.as_ref().map_or_else(|| dst.to_path_buf(), |dir| dir.path().join("world"));
    let started = std::time::Instant::now();
    let result = omt_convert::world::convert_world(&src_root, &out_dir, edition, &opts, &|m| eprintln!("{m}"));
    if let Some(ws) = src_ws {
        ws.discard()?;
    }
    let report = result?;
    if scratch.is_some() {
        workspace::write_archive(&out_dir, dst)?;
    }
    for d in &report.dims {
        let name = omt_world::Dimension::from_id(d.dim).map(|x| x.name()).unwrap_or("?");
        println!("{name}: {} converted, {} skipped (partial), {} failed", d.converted, d.skipped_proto, d.failed);
    }
    println!("losses: {}", loss_tally(&report.losses));
    for (kind, path, detail, n) in report.losses.grouped().into_iter().take(top_losses) {
        println!("  {n:>6} × [{}] {path}: {detail}", kind.label());
    }
    println!("wrote {} in {:.1}s", dst.display(), started.elapsed().as_secs_f32());
    Ok(())
}

fn run_item_stack(
    to_bedrock: bool,
    to_java: bool,
    legacy_java: bool,
    snbt: &Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !to_bedrock && !to_java {
        return Err("choose a direction: --to-bedrock or --to-java".into());
    }

    let input = match snbt_or_stdin(snbt)? {
        Some(s) => s,
        None => return Err("no SNBT given (pass it as an argument or pipe it in)".into()),
    };
    let tag = from_snbt(&input).map_err(|e| format!("invalid SNBT: {e}"))?;

    // Enchantment ids come from the embedded registry table (empty before
    // registry-gen existed; unmapped ids still drop with a loss row).
    let item_opts = ItemConvertOpts {
        enchant_ids: omt_convert::RegistryRules::embedded().enchant_id_map(),
        ..ItemConvertOpts::default()
    };
    let (out, report): (Tag, ConversionReport) = if to_bedrock {
        java_stack_to_bedrock(&tag, &item_opts)?
    } else {
        let era = if legacy_java { StackEra::Legacy } else { StackEra::Components };
        bedrock_stack_to_java(&tag, era, &item_opts)?
    };

    if !report.is_clean() {
        eprintln!("{report}");
    }
    println!("{}", to_snbt_pretty(&out));
    Ok(())
}

/// Positional argument, or all of stdin when absent.
fn snbt_or_stdin(snbt: &Option<String>) -> Result<Option<String>, Box<dyn std::error::Error>> {
    if let Some(s) = snbt {
        return Ok(Some(s.clone()));
    }
    if std::io::stdin().is_terminal() {
        return Ok(None);
    }
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf)?;
    Ok(Some(buf))
}
