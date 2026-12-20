//! Offline extension catalog. Only the embedded Lua sources are exported.
//! No downloads, native loading or script execution occur here.
use std::io::Write;
use std::path::{Path, PathBuf};

use omt_extensions::builtin::CATALOG_URL;
use serde_json::json;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Machine-readable catalog and relative source paths.
    #[arg(long)]
    json: bool,
    /// Write the bundled Lua ZIPs to a new folder.
    #[arg(long, value_name = "NEW_DIRECTORY")]
    export: Option<PathBuf>,
}

fn export_to(folder: &Path) -> Result<()> {
    let parent = folder
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    let mut names = Vec::new();
    for b in omt_extensions::builtins() {
        let name = format!("{}.zip", b.id);
        let mut writer = zip::ZipWriter::new(std::fs::File::create(stage.path().join(&name))?);
        for (key, data) in (b.files)() {
            writer.start_file(key, zip::write::SimpleFileOptions::default())?;
            writer.write_all(&data)?;
        }
        writer.finish()?.sync_all()?;
        names.push(name);
    }
    std::fs::create_dir(folder)?;
    for name in names {
        std::fs::rename(stage.path().join(&name), folder.join(name))?;
    }
    Ok(())
}

pub fn run(args: &Args) -> Result<()> {
    if let Some(path) = &args.export {
        export_to(path)?;
    }
    let builtins = omt_extensions::builtins();
    if args.json {
        let extensions: Vec<_> = builtins
            .iter()
            .map(|b| json!({"id":b.id, "manifest":b.manifest(), "archive":format!("{}.zip", b.id)}))
            .collect();
        let catalog = json!({
            "url": CATALOG_URL, "lua": extensions,
            "native": [{"name":"Native sample", "source":"examples/native-sample", "build":"cargo build --release -p omt-native-sample"}],
            "exported_to": args.export
        });
        println!("{}", serde_json::to_string_pretty(&catalog)?);
    } else {
        println!("OmniMCTools extension catalog\n{CATALOG_URL}");
        for b in builtins {
            println!(
                "\n{} {} (Lua, {}.zip)\n  {}",
                b.name,
                b.manifest().version,
                b.id,
                b.description
            );
        }
        println!("\nNative sample (Rust)\n  cargo build --release -p omt-native-sample");
        if let Some(path) = &args.export {
            println!("\nExported {} Lua packages to {}", builtins.len(), path.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_zips_install_and_existing_folders_are_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("catalog");
        export_to(&out).unwrap();
        assert!(export_to(&out).is_err());
        let manager = omt_script::Manager::open(dir.path().join("extensions"));
        for b in omt_extensions::builtins() {
            let installed = manager.install_zip(&out.join(format!("{}.zip", b.id))).unwrap();
            let records = manager.records();
            let record = records.iter().find(|r| r.id == installed).unwrap();
            assert_eq!(record.manifest, b.manifest());
            assert!(!record.native);
        }
    }
}
