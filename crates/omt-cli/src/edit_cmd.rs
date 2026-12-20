//! World building from scripts. Edits always run in an isolated copy,
//! even for preview counts. Only --out publishes a world.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use omt_edit::{Block, EditWorld, Matcher, Op, Sel, Shape, structure};
use omt_world::{Edition, Workspace, WorldStore};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn point(s: &str) -> std::result::Result<[i32; 3], String> {
    let mut parts = s.split(',');
    let mut xyz = [0; 3];
    for item in &mut xyz {
        *item = parts
            .next()
            .and_then(|v| v.trim().parse().ok())
            .ok_or("expected x,y,z integers")?;
    }
    if parts.next().is_some() {
        return Err("expected exactly three coordinates".into());
    }
    Ok(xyz)
}

fn shape(s: &str) -> std::result::Result<Shape, String> {
    match s {
        "box" => Ok(Shape::Box),
        "walls" => Ok(Shape::Walls),
        "shell" => Ok(Shape::Shell),
        "frame" => Ok(Shape::Frame),
        "cylinder" => Ok(Shape::Cylinder),
        "tube" => Ok(Shape::Tube),
        "ellipsoid" => Ok(Shape::Ellipsoid),
        "sphere-shell" => Ok(Shape::SphereShell),
        "dome" => Ok(Shape::Dome),
        _ => Err(format!("unknown shape {s}")),
    }
}

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Java or Bedrock world folder or archive. The source is never edited.
    world: PathBuf,
    /// First block corner or paste origin (x,y,z).
    #[arg(long, value_parser=point, allow_hyphen_values=true)]
    from: [i32; 3],
    /// Second block corner (inclusive). Omit for a single block.
    #[arg(long, value_parser=point, allow_hyphen_values=true, conflicts_with="paste")]
    to: Option<[i32; 3]>,
    /// 0 Overworld, 1 Nether, 2 End.
    #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u8).range(0..=2))]
    dim: u8,
    /// Fill with this block or state (e.g. oak_log[axis=y]). Use air to clear.
    #[arg(long,conflicts_with_all=["paste","export"])]
    block: Option<String>,
    /// box, walls, frame, shell, cylinder, tube, ellipsoid, sphere-shell or dome.
    #[arg(long,value_parser=shape,requires="block",conflicts_with="replace")]
    shape: Option<Shape>,
    /// Only replace matching blocks or states.
    #[arg(long, requires = "block", conflicts_with = "only_air")]
    replace: Option<String>,
    /// Restrict building to empty cells.
    #[arg(long, requires = "block")]
    only_air: bool,
    /// Paste a Java .nbt or Bedrock .mcstructure at --from.
    #[arg(long, conflicts_with = "export")]
    paste: Option<PathBuf>,
    /// Leave existing blocks intact where a pasted structure contains air.
    #[arg(long, requires = "paste")]
    skip_air: bool,
    /// Export the selection to a new .nbt or .mcstructure file.
    #[arg(long, conflicts_with = "out")]
    export: Option<PathBuf>,
    /// Save edited world to a NEW destination. Without this, preview only.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Print counts as JSON.
    #[arg(long)]
    json: bool,
}

fn export(file: &Path, mut vol: omt_edit::Volume, origin: [i32; 3], source: Edition) -> Result<()> {
    let ext = file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bedrock = match ext.as_str() {
        "nbt" => false,
        "mcstructure" => true,
        _ => return Err("use .nbt or .mcstructure for --export".into()),
    };
    if bedrock != (source == Edition::Bedrock) {
        structure::translate(&mut vol, source)?;
    }
    let bytes = if bedrock {
        structure::to_mcstructure(
            &vol,
            origin,
            Some(omt_convert::RegistryRules::embedded().block_palette_version),
        )?
    } else {
        structure::to_java_structure(&vol, omt_versions::registry().java_data_version as i32)?
    };
    let parent = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(file)?;
    Ok(())
}

pub fn run(args: &Args) -> Result<()> {
    let selection = Sel::new(args.from, args.to.unwrap_or(args.from));
    selection.validate()?;
    let (lo, hi) = omt_edit::y_range(args.dim);
    if selection.min[1] < lo || selection.max[1] > hi {
        return Err(format!("Y must be between {lo} and {hi}").into());
    }
    let editing = args.block.is_some() || args.paste.is_some();
    if !editing && args.out.is_some() {
        return Err("choose --block or --paste for a world edit, or --export for a structure".into());
    }
    if let Some(dest) = args.out.as_ref().or(args.export.as_ref())
        && dest.try_exists()?
    {
        return Err(format!("{} already exists", dest.display()).into());
    }
    let mut input = if editing {
        crate::WorldInput {
            original: &args.world,
            extracted: Some(Workspace::open(
                &args.world,
                &omt_world::workspace::default_base(),
            )?),
        }
    } else {
        crate::WorldInput::open(&args.world)?
    };
    let root = input.root();
    let summary = omt_world::WorldSummary::from_detected(&omt_world::detect(root)?)?;
    if editing && summary.below_floor {
        return Err("update this save in Minecraft before editing".into());
    }
    let mut world = match summary.edition {
        Edition::Java => EditWorld::Java(Arc::new(omt_java::JavaWorld::open(root)?)),
        Edition::Bedrock => EditWorld::Bedrock(Arc::new(if editing {
            omt_bedrock::BedrockWorld::open_writable(root)?
        } else {
            omt_bedrock::BedrockWorld::open_read_only(root)?
        })),
    };
    let report = if editing {
        let op = if let Some(file) = &args.paste {
            let bytes = omt_nbt::document::read_bounded(file)?;
            Op::Paste {
                vol: Arc::new(structure::import_for(&bytes, summary.edition)?),
                origin: args.from,
                skip_air: args.skip_air,
            }
        } else {
            let to = Block::parse(args.block.as_deref().ok_or("missing block")?)?;
            match &args.replace {
                Some(old) => Op::Replace {
                    from: Matcher::try_parse(old)?,
                    to,
                },
                None => Op::Build {
                    bounds: selection,
                    shape: args.shape.unwrap_or_default(),
                    to,
                    only_air: args.only_air,
                },
            }
        };
        let (report, _) = omt_edit::apply(&world, args.dim, selection, &op, &|| false)?;
        if let EditWorld::Bedrock(db) = &mut world {
            Arc::get_mut(db).ok_or("world is still busy")?.flush()?;
        }
        drop(world);
        if let Some(out) = &args.out {
            input.extracted.take().ok_or("no editable copy")?.save_as(out)?;
        }
        report
    } else {
        let (vol, report) = omt_edit::read(&world, args.dim, selection, &|| false)?;
        if let Some(file) = &args.export {
            export(file, vol, selection.min, summary.edition)?;
        }
        report
    };
    let preview = editing && args.out.is_none();
    if args.json {
        println!(
            "{}",
            serde_json::json!({"preview":preview,"changed":report.changed,"chunks":report.chunks,"missing_chunks":report.missing_chunks,
        "block_entities_removed":report.block_entities_removed,"counts":report.counts,"world_output":args.out,"structure":args.export})
        );
    } else {
        println!(
            "{} chunks, {} missing, {} blocks changed, {} block entities removed{}",
            report.chunks,
            report.missing_chunks,
            report.changed,
            report.block_entities_removed,
            if preview { " (preview only)" } else { "" }
        );
        for (name, n) in report.counts {
            println!("{n:>10}  {name}");
        }
        if let Some(file) = args.out.as_ref().or(args.export.as_ref()) {
            println!("Saved {}", file.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[test]
    fn signed_points_and_conflicting_operations() {
        assert_eq!(point("-12, 3, -40").unwrap(), [-12, 3, -40]);
        for bad in ["1,2", "1,2,3,4", "1,,2", "0,999999999999,0"] {
            assert!(point(bad).is_err());
        }
        assert!(
            crate::Cli::try_parse_from([
                "omt", "edit", "world", "--from", "-1,2,3", "--block", "stone", "--shape", "dome"
            ])
            .is_ok()
        );
        assert!(
            crate::Cli::try_parse_from([
                "omt", "edit", "world", "--from", "-1,2,3", "--paste", "a.nbt", "--block", "stone"
            ])
            .is_err()
        );
    }
}
