//! Build a replacement offline map without editing the published one.
//! Only files listed in the previous OMT export may be retired.
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

type Manifest = HashMap<String, u64>;

pub(super) struct Output {
    pub stage: tempfile::TempDir,
    pub original: PathBuf,
    pub old: Option<Manifest>,
}

fn foreign() -> io::Error {
    io::Error::other(
        "Choose a new folder. This index or tile folder contains files outside the previous OmniMCTools export.",
    )
}

fn checked_file(path: &Path, max: u64) -> io::Result<String> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > max {
        return Err(foreign());
    }
    fs::read_to_string(path)
}

fn previous(dir: &Path) -> io::Result<Option<Manifest>> {
    let tiles = dir.join("tiles");
    let index = dir.join("index.html");
    if tiles.is_symlink() || index.is_symlink() {
        return Err(foreign());
    }
    if !tiles.try_exists()? && !index.try_exists()? {
        return Ok(None);
    }
    if !tiles.is_dir()
        || !checked_file(&index, 16 << 20)?.contains(r#"<div id="credit">OmniMCTools web map</div>"#)
    {
        return Err(foreign());
    }
    let text = checked_file(&tiles.join("manifest.json"), 32 << 20)?;
    let old: Manifest = serde_json::from_str(&text).map_err(|_| foreign())?;
    for entry in fs::read_dir(&tiles)? {
        let entry = entry?;
        if entry.file_name() == "manifest.json" {
            continue;
        }
        let level = entry.file_name().into_string().map_err(|_| foreign())?;
        if !entry.file_type()?.is_dir() || level.parse::<u8>().is_err() {
            return Err(foreign());
        }
        for file in fs::read_dir(entry.path())? {
            let file = file?;
            let path = file.path();
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or_else(foreign)?;
            if !file.file_type()?.is_file()
                || path.extension().is_none_or(|ext| ext != "png")
                || !old.contains_key(&format!("{level}/{stem}"))
            {
                return Err(foreign());
            }
        }
    }
    Ok(Some(old))
}

impl Output {
    pub fn new(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let old = previous(dir)?;
        let stage = tempfile::Builder::new().prefix(".omt-web-").tempdir_in(dir)?;
        Ok(Self {
            stage,
            original: dir.to_owned(),
            old,
        })
    }

    pub fn reuse(&self, name: &str, fingerprint: u64, dest: &Path) -> io::Result<bool> {
        if self.old.as_ref().and_then(|m| m.get(name)) != Some(&fingerprint) {
            return Ok(false);
        }
        let from = self.original.join("tiles").join(format!("{name}.png"));
        if !from.try_exists()? {
            return Ok(false);
        }
        if fs::hard_link(&from, dest).is_err() {
            fs::copy(&from, dest)?;
        }
        Ok(true)
    }

    pub fn publish(self) -> io::Result<()> {
        if previous(&self.original)? != self.old {
            return Err(io::Error::other(
                "Another export changed the output folder. Please retry.",
            ));
        }
        let tiles = self.original.join("tiles");
        let backup = self.stage.path().join("previous");
        let next = self.stage.path().join("tiles");
        if self.old.is_some() {
            fs::rename(&tiles, &backup)?;
        }
        let result = fs::rename(&next, &tiles)
            .and_then(|_| fs::rename(self.stage.path().join("index.html"), self.original.join("index.html")));
        if let Err(e) = result {
            let rollback = || -> io::Result<()> {
                if !next.try_exists()? {
                    fs::rename(&tiles, &next)?;
                }
                if self.old.is_some() {
                    fs::rename(&backup, &tiles)?;
                }
                Ok(())
            };
            if let Err(restore) = rollback() {
                let saved = self.stage.keep();
                return Err(io::Error::other(format!(
                    "Export failed ({e}). Could not restore ({restore}). Files retained in {}",
                    saved.display()
                )));
            }
            return Err(e);
        }
        self.stage.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(output: &Output, name: &str) {
        let p = output.stage.path();
        fs::create_dir_all(p.join("tiles/0")).unwrap();
        fs::write(p.join(format!("tiles/0/{name}.png")), "tile").unwrap();
        fs::write(p.join("tiles/manifest.json"), format!(r#"{{"0/{name}":1}}"#)).unwrap();
        fs::write(p.join("index.html"), r#"<div id="credit">OmniMCTools web map</div>"#).unwrap();
    }

    #[test]
    fn preserve_on_cancel_or_partial_failure_remove_only_old_generated_tiles() {
        let base = tempfile::tempdir().unwrap();
        let p = base.path();
        let first = Output::new(p).unwrap();
        stage(&first, "1_1");
        first.publish().unwrap();
        let second = Output::new(p).unwrap();
        stage(&second, "2_2");
        drop(second);
        let incomplete = Output::new(p).unwrap();
        stage(&incomplete, "3_3");
        fs::remove_file(incomplete.stage.path().join("index.html")).unwrap();
        assert!(incomplete.publish().is_err());
        assert!(p.join("tiles/0/1_1.png").is_file());
        let last = Output::new(p).unwrap();
        stage(&last, "4_4");
        last.publish().unwrap();
        assert!(!p.join("tiles/0/1_1.png").exists());
        fs::write(p.join("tiles/0/copy.png"), "unrelated").unwrap();
        assert!(Output::new(p).is_err());
        assert!(p.join("tiles/0/copy.png").is_file());
    }
}
