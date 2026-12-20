//! `omt inspect <world>` — detect + summarize.

use std::path::PathBuf;

use omt_world::{detect, WorldSummary, WorldSource};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// World folder, .mcworld/.mctemplate/.zip archive, or a level.dat file.
    world: PathBuf,

    /// Machine-readable JSON output.
    #[arg(long)]
    json: bool,
}

pub fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let path = if args.world.is_file() && args.world.file_name().is_some_and(|n| n == "level.dat") {
        args.world.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."))
    } else { &args.world };
    let input = crate::WorldInput::open(path)?;
    let source = if input.extracted.is_some() { "archive" } else { "folder" };
    if omt_world::console::is_3ds(input.root()) || omt_world::console::is_wii_u(input.root()) {
        let info = omt_world::console::inspect(input.root())?;
        let dims: std::collections::BTreeMap<_,_> = info.chunks.iter().map(|(d,set)| (*d, set.len())).collect();
        if args.json {
            let value = serde_json::json!({
                "edition": info.edition, "root": path, "name": info.name(),
                "version": info.version, "seed": info.seed(), "read_only": true,
                "files": info.files, "indexed_chunks": dims, "notes": info.notes,
            });
            println!("{}", serde_json::to_string_pretty(&value)?);
        } else {
            println!("{} Edition (read only) — {}",info.edition,info.name());
            println!("Save version {} · {} files · {} indexed chunks",info.version,info.files,info.count());
            if let Some(seed) = info.seed() { println!("Seed {seed}"); }
            for (d,count) in dims { println!("Dimension {d} — {count} chunks"); }
            for note in info.notes { eprintln!("{note}"); }
        }
        return Ok(());
    }
    let detected = detect(input.root())?;
    let mut summary = WorldSummary::from_detected(&detected)?;
    if args.json {
        if input.extracted.is_some() {
            summary.source = WorldSource::Archive;
            summary.root = path.to_owned();
            summary.icon = None;
        }
        println!("{}", serde_json::to_string_pretty(&summary_json(&summary))?);
        return Ok(());
    }

    match &detected {
        omt_world::Detected::BedrockFolder { root, level_dat } => {
            println!("edition          : Bedrock Edition ({source})");
            println!("path             : {}", path.display());
            println!("level name       : {}", level_dat.level_name().unwrap_or("(unnamed)"));
            println!("storage version  : {}", level_dat.storage_version);
            if let Some(v) = level_dat.last_opened_with_version() {
                println!("last opened with : {}", fmt_ver(&v));
            }
            if let Some(v) = level_dat.minimum_compatible_client_version() {
                println!("min client       : {}", fmt_ver(&v));
            }
            print_common(summary.gamemode, summary.time_played_seconds, summary.spawn);
            let db = root.join("db");
            if db.is_dir() {
                let n_ldb = std::fs::read_dir(&db)?
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().extension().is_some_and(|x| x == "ldb"))
                    .count();
                println!("db .ldb files    : {n_ldb}");
            }
        }
        omt_world::Detected::JavaFolder { root, level_dat } => {
            println!("edition          : Java Edition ({source})");
            println!("path             : {}", path.display());
            let data = level_dat.tag.get("Data").unwrap_or(&level_dat.tag);
            println!("level name       : {}", data.get("LevelName").and_then(|t| t.as_str()).unwrap_or("(unnamed)"));
            println!("DataVersion      : {}", data.get("DataVersion").and_then(|t| t.as_i64()).unwrap_or(0));
            print_common(summary.gamemode, summary.time_played_seconds, summary.spawn);
            let layout = omt_java::store::JavaLayout::detect(root);
            let regions = omt_java::JavaWorld::open(root).ok().and_then(|w| w.dimension_dir(0));
            match regions {
                Some(dir) if dir.is_dir() => {
                    let rel = dir.strip_prefix(root).unwrap_or(&dir).display();
                    println!("regions          : {rel} ({})", match layout {
                        omt_java::store::JavaLayout::Namespaced => "26.3+ namespaced",
                        omt_java::store::JavaLayout::Classic => "classic",
                    });
                }
                _ => println!("regions          : none (unexplored?)"),
            }
        }
        omt_world::Detected::Archive(_) => return Err("nested archives are unsupported".into()),
    }

    if summary.below_floor {
        eprintln!(
            "warning: world is below the read floor ({}); browsing still works, writing is refused.",
            omt_versions::registry().bedrock_release
        );
    }
    Ok(())
}

fn print_common(gamemode: Option<i32>, time: Option<i64>, spawn: Option<(i32, i32)>) {
    if let Some(gm) = gamemode {
        println!("game mode        : {}", gamemode_name(gm));
    }
    if let Some(t) = time {
        println!("world age        : {}s", t);
    }
    if let Some((x, z)) = spawn {
        println!("spawn            : {x}, {z}");
    }
}

fn gamemode_name(gm: i32) -> &'static str {
    match gm {
        0 => "survival",
        1 => "creative",
        2 => "adventure",
        3 => "spectator",
        _ => "unknown",
    }
}

fn fmt_ver(v: &[i32; 5]) -> String {
    format!("{}.{}.{}.{}.{}", v[0], v[1], v[2], v[3], v[4])
}

fn summary_json(s: &WorldSummary) -> serde_json::Value {
    use serde_json::json;
    json!({
        "edition": match s.edition { omt_world::Edition::Java => "java", omt_world::Edition::Bedrock => "bedrock" },
        "source": match s.source {
            WorldSource::JavaFolder => "java_folder",
            WorldSource::BedrockFolder => "bedrock_folder",
            WorldSource::Archive => "archive",
        },
        "root": s.root.display().to_string(),
        "name": s.name,
        "java_data_version": s.java_data_version,
        "bedrock_storage_version": s.bedrock_storage_version,
        "bedrock_last_opened_with": s.bedrock_last_opened.map(|v| v.to_vec()),
        "gamemode": s.gamemode,
        "time_played_seconds": s.time_played_seconds,
        "spawn_xz": s.spawn.map(|(x, z)| serde_json::json!([x, z])),
        "icon": s.icon.as_ref().map(|p| p.display().to_string()),
        "below_floor": s.below_floor,
    })
}
