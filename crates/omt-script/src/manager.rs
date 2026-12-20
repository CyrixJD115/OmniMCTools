//! Extension packages on disk: discovery, install (zip / built-in files),
//! enable/disable, ordering, removal. State persists as `extensions.json`
//! next to the extension folders (`{ "order": […], "disabled": […] }`,
//! written atomically). Unknown folders without a `main.lua` are ignored.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Context, NbtStyleRun, host};

/// Per-package limits (sanity, not security — see the crate trust model).
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_ENTRY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ManagerError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad manifest.json: {0}")]
    Manifest(String),
    #[error("not an OMT extension zip: {0}")]
    NotExtension(String),
    #[error("unsafe zip entry {0:?}")]
    UnsafeEntry(String),
    #[error("invalid extension id {0:?} (allowed: a-z, 0-9, '-', '_')")]
    BadId(String),
    #[error("{0}")]
    Other(String),
}

/// `manifest.json` (OMT-defined schema; unknown keys are tolerated).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Human-readable name (required).
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
}

/// One installed extension.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionRecord {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// This folder is a compiled **native plugin** (a dynamic library),
    /// not a Lua `main.lua` package.
    pub native: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Config {
    #[serde(default)]
    order: Vec<String>,
    #[serde(default)]
    disabled: Vec<String>,
}

/// Extensions directory handle. Cheap to share behind an `Arc`; every
/// mutation bumps [`Manager::revision`] so users (e.g. editor tabs caching a
/// pass) can invalidate.
pub struct Manager {
    root: PathBuf,
    // Serialize updates and rescans so a second operation cannot observe
    // a package between the two directory renames.
    changes: Mutex<()>,
    records: RwLock<Vec<ExtensionRecord>>,
    disabled: RwLock<BTreeSet<String>>,
    /// Master switch: when off, no extension runs at all (styles pass
    /// short-circuits; tool discovery is the caller's to gate). The GUI
    /// persists it in its settings and mirrors it here.
    master: AtomicBool,
    rev: AtomicU64,
}

/// Recover from a poisoned lock: a prior panic mid-write leaves the data
/// structurally valid (each critical section is a single Vec/BTreeSet op).
fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

impl Manager {
    /// Opens (and if needed creates) the extensions directory. A missing or
    /// corrupt `extensions.json` degrades to "everything enabled, folder
    /// order" rather than an error.
    pub fn open(root: impl Into<PathBuf>) -> Self {
        let mgr = Self {
            root: root.into(),
            changes: Mutex::new(()),
            records: RwLock::new(Vec::new()),
            disabled: RwLock::new(BTreeSet::new()),
            master: AtomicBool::new(true),
            rev: AtomicU64::new(1),
        };
        mgr.reload();
        mgr
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Monotonic revision; changes on any mutation or reload.
    pub fn revision(&self) -> u64 {
        self.rev.load(Ordering::Relaxed)
    }

    /// Master switch: `false` = no extension runs (styles pass returns
    /// nothing) and the revision changes so discoverers re-run and see the
    /// empty set. Persisted by the caller (GUI settings), not on disk here.
    pub fn set_master(&self, on: bool) {
        if self.master.swap(on, Ordering::Relaxed) != on {
            self.bump();
        }
    }

    /// Whether the master switch is on (default).
    pub fn master(&self) -> bool {
        self.master.load(Ordering::Relaxed)
    }

    fn bump(&self) {
        self.rev.fetch_add(1, Ordering::Relaxed);
    }

    /// Rescans the directory and re-applies saved ordering.
    pub fn reload(&self) {
        let _change = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        self.reload_inner();
    }

    fn reload_inner(&self) {
        let cfg = std::fs::read_to_string(self.root.join("extensions.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Config>(&t).ok())
            .unwrap_or_default();
        let mut records = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.root) {
            for e in entries.flatten() {
                let dir = e.path();
                let lua = dir.join("main.lua").is_file();
                let native = native_lib(&dir).is_some();
                if !lua && !native {
                    continue;
                }
                let Some(id) = e.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                let manifest = std::fs::read_to_string(dir.join("manifest.json"))
                    .ok()
                    .and_then(|t| serde_json::from_str::<Manifest>(&t).ok())
                    .unwrap_or(Manifest {
                        name: id.clone(),
                        version: String::new(),
                        author: String::new(),
                        description: String::new(),
                    });
                records.push(ExtensionRecord {
                    id,
                    dir,
                    manifest,
                    native,
                });
            }
        }
        // Saved order first (existing ids only), then any new folders.
        records.sort_by_key(|r| {
            let pos = cfg.order.iter().position(|o| o == &r.id);
            (pos.unwrap_or(usize::MAX), r.id.clone())
        });
        *write(&self.disabled) = cfg.disabled.into_iter().collect();
        *write(&self.records) = records;
        self.bump();
    }

    /// Installed extensions in run order.
    pub fn records(&self) -> Vec<ExtensionRecord> {
        read(&self.records).clone()
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        !read(&self.disabled).contains(id)
    }

    /// Enabled ids in run order.
    pub fn enabled_ids(&self) -> Vec<String> {
        read(&self.records)
            .iter()
            .filter(|r| self.is_enabled(&r.id))
            .map(|r| r.id.clone())
            .collect()
    }

    pub fn set_enabled(&self, id: &str, on: bool) -> Result<(), ManagerError> {
        let _change = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        let order = self.order();
        if !order.iter().any(|r| r == id) {
            return Err(ManagerError::Other(format!("no extension {id:?}")));
        }
        let mut disabled = read(&self.disabled).clone();
        if on {
            disabled.remove(id);
        } else {
            disabled.insert(id.to_string());
        }
        self.persist(&order, disabled)
    }

    fn order(&self) -> Vec<String> {
        read(&self.records).iter().map(|r| r.id.clone()).collect()
    }

    /// Move `id` one slot up (−1) or down (+1) in the run order.
    pub fn reorder(&self, id: &str, delta: i32) -> Result<(), ManagerError> {
        let _change = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        let mut order = self.order();
        let Some(pos) = order.iter().position(|o| o == id) else {
            return Err(ManagerError::Other(format!("no extension {id:?}")));
        };
        let target = pos as i64 + i64::from(delta);
        if !(0..order.len() as i64).contains(&target) {
            return Ok(());
        }
        let target = target as usize;
        order.swap(pos, target);
        let disabled = read(&self.disabled).clone();
        self.persist(&order, disabled)
    }

    /// Deletes an extension's folder and config entries.
    pub fn remove(&self, id: &str) -> Result<(), ManagerError> {
        let _change = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        let mut order = self.order();
        let Some(index) = order.iter().position(|r| r == id) else {
            return Err(ManagerError::Other(format!("no extension {id:?}")));
        };
        order.remove(index);
        let mut disabled = read(&self.disabled).clone();
        disabled.remove(id);
        let temp = tempfile::tempdir_in(&self.root)?;
        self.publish(temp, id, true, false, &order, disabled)
    }

    fn persist(&self, order: &[String], disabled: BTreeSet<String>) -> Result<(), ManagerError> {
        let cfg = Config {
            order: order.to_vec(),
            disabled: disabled.into_iter().collect(),
        };
        let text =
            serde_json::to_string_pretty(&cfg).map_err(|e| ManagerError::Other(e.to_string()))?;
        fs::create_dir_all(&self.root)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root)?;
        tmp.write_all(text.as_bytes())?;
        tmp.persist(self.root.join("extensions.json"))
            .map_err(|e| e.error)?;
        self.reload_inner();
        Ok(())
    }

    /// The staging directory lives on the destination filesystem. Its nested
    /// new and previous packages cannot be discovered as installed plugins.
    fn publish(
        &self,
        staging: tempfile::TempDir,
        id: &str,
        had_previous: bool,
        install: bool,
        order: &[String],
        disabled: BTreeSet<String>,
    ) -> Result<(), ManagerError> {
        let dir = self.root.join(id);
        let fresh = staging.path().join("new");
        let old = staging.path().join("old");
        if had_previous {
            fs::rename(&dir, &old)?;
        }
        let mut published = false;
        let commit = (|| {
            if install {
                fs::rename(&fresh, &dir)?;
                published = true;
            }
            self.persist(order, disabled)
        })();
        if let Err(err) = commit {
            let rollback = (|| -> std::io::Result<()> {
                if published {
                    fs::rename(&dir, &fresh)?;
                }
                if had_previous {
                    fs::rename(&old, &dir)?;
                }
                Ok(())
            })();
            if let Err(restore) = rollback {
                let backup = staging.keep();
                return Err(ManagerError::Other(format!(
                    "{err}. Failed to restore {id}: {restore}. Recovery files kept in {}",
                    backup.display()
                )));
            }
            return Err(err);
        }
        Ok(())
    }

    /// Installs an extension from a `.zip` archive. The zip must carry
    /// `manifest.json` + `main.lua` either at its root or under a single
    /// top-level folder. Installing an existing id replaces it.
    pub fn install_zip(&self, zip_path: &Path) -> Result<String, ManagerError> {
        let file = File::open(zip_path)?;
        if file.metadata()?.len() > MAX_ARCHIVE_BYTES {
            return Err(ManagerError::UnsafeEntry(
                "archive exceeds size budget".into(),
            ));
        }
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| ManagerError::NotExtension(e.to_string()))?;
        if archive.len() > MAX_ENTRIES {
            return Err(ManagerError::UnsafeEntry("too many entries".into()));
        }
        let names: Vec<_> = archive.file_names().collect();
        let prefix = install_prefix(&names)?.to_owned();
        let mut paths = PackagePaths::default();
        let mut files = Vec::new();
        let mut remaining = MAX_TOTAL_BYTES;
        for index in 0..archive.len() {
            let entry = archive
                .by_index(index)
                .map_err(|e| ManagerError::NotExtension(e.to_string()))?;
            let name = entry.name();
            if entry.is_symlink() {
                return Err(ManagerError::UnsafeEntry(name.to_owned()));
            }
            paths.add(name.strip_suffix('/').unwrap_or(name), entry.is_dir())?;
            if entry.is_dir() {
                continue;
            }
            let rel = name
                .strip_prefix(&prefix)
                .ok_or_else(|| ManagerError::UnsafeEntry(name.to_owned()))?;
            let rel = rel.to_owned();
            let bytes = read_entry(&rel, entry.size(), &mut remaining, entry)?;
            files.push((rel, bytes));
        }

        let manifest = parse_manifest(&files)?;
        let main = package_file(&files, "main.lua")?;
        // This built-in predates name-based ids. Match the shipped package
        // exactly so a third-party Tick Clock keeps its own tick-clock id.
        let id = if files.len() == 2
            && main == include_bytes!("../assets/ticks-time/main.lua")
            && manifest == parse_manifest(&example_files())?
        {
            "ticks-time".to_owned()
        } else {
            id_from_name(&manifest.name)?
        };
        self.install_validated(&id, &files, None, true)?;
        Ok(id)
    }

    /// Installs local file sets (e.g. the built-in example). A development
    /// extension may start out broken, but updates must compile.
    pub fn install_files(
        &self,
        id: &str,
        files: &[(String, Vec<u8>)],
        manifest: Option<Manifest>,
    ) -> Result<(), ManagerError> {
        if files.len() > MAX_ENTRIES {
            return Err(ManagerError::UnsafeEntry("too many entries".into()));
        }
        let mut paths = PackagePaths::default();
        let mut remaining = MAX_TOTAL_BYTES;
        for (name, bytes) in files {
            paths.add(name, false)?;
            check_size(name, bytes.len() as u64, remaining)?;
            remaining -= bytes.len() as u64;
        }
        let generated = match manifest {
            Some(m) => {
                if m.name.trim().is_empty() {
                    return Err(ManagerError::Manifest("empty name".into()));
                }
                if !files.iter().any(|(name, _)| name == "manifest.json") {
                    paths.add("manifest.json", false)?;
                }
                let data = serde_json::to_vec_pretty(&m)
                    .map_err(|e| ManagerError::Manifest(e.to_string()))?;
                check_size("manifest.json", data.len() as u64, remaining)?;
                Some(data)
            }
            None => {
                parse_manifest(files)?;
                None
            }
        };
        self.install_validated(id, files, generated, false)
    }

    fn install_validated(
        &self,
        id: &str,
        files: &[(String, Vec<u8>)],
        generated: Option<Vec<u8>>,
        from_zip: bool,
    ) -> Result<(), ManagerError> {
        if !valid_id(id) {
            return Err(ManagerError::BadId(id.to_owned()));
        }
        let main = package_file(files, "main.lua")?;
        let _change = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        fs::create_dir_all(&self.root)?;
        let dir = self.root.join(id);
        let existing = match fs::symlink_metadata(&dir) {
            Ok(meta) => {
                if !meta.is_dir()
                    || !fs::symlink_metadata(dir.join("main.lua")).is_ok_and(|m| m.is_file())
                    || native_lib(&dir).is_some()
                {
                    return Err(ManagerError::Other(format!(
                        "{} is not a Lua package",
                        dir.display()
                    )));
                }
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        if existing || from_zip {
            check_lua(main)?;
        }
        let staging = tempfile::tempdir_in(&self.root)?;
        let fresh = staging.path().join("new");
        fs::create_dir(&fresh)?;
        for (name, bytes) in files {
            if name == "manifest.json" && generated.is_some() {
                continue;
            }
            let dest = fresh.join(name);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            File::create_new(dest)?.write_all(bytes)?;
        }
        if let Some(data) = generated {
            File::create_new(fresh.join("manifest.json"))?.write_all(&data)?;
        }
        let mut order = self.order();
        if !order.iter().any(|s| s == id) {
            order.push(id.to_owned());
        }
        let disabled = read(&self.disabled).clone();
        self.publish(staging, id, existing, true, &order, disabled)
    }

    /// Runs all enabled extensions over one document (see [`crate::host`]).
    /// Returns nothing when the master switch is off.
    pub fn run(&self, root_name: &str, root: &omt_nbt::Tag, ctx: &Context) -> NbtStyleRun {
        if !self.master() {
            return NbtStyleRun::default();
        }
        let ids = self.enabled_ids();
        if ids.is_empty() {
            return NbtStyleRun::default();
        }
        let run = host::run(&self.root, &ids, root_name, root, ctx);
        if std::env::var_os("OMT_SCRIPT_DEBUG").is_some() {
            eprintln!(
                "[omt-script] run ids={ids:?} errors={:?} logs={:?} styles={} edited={}",
                run.errors,
                run.logs,
                run.styles.len(),
                run.edited_root.is_some()
            );
        }
        run
    }
}

/// The empty prefix for flat archives, otherwise the sole top-level folder
/// including its trailing slash. Validate wrapper paths before stripping.
fn install_prefix<'a>(names: &[&'a str]) -> Result<&'a str, ManagerError> {
    if names.contains(&"manifest.json") || names.contains(&"main.lua") {
        return Ok("");
    }
    if let Some((first, _)) = names.first().and_then(|n| n.split_once('/')) {
        let prefix = &names[0][..=first.len()];
        if names.iter().all(|n| n.starts_with(prefix)) {
            return Ok(prefix);
        }
    }
    Err(ManagerError::NotExtension(
        "expected one folder or a flat archive".into(),
    ))
}

fn package_file<'a>(files: &'a [(String, Vec<u8>)], name: &str) -> Result<&'a [u8], ManagerError> {
    files
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, b)| b.as_slice())
        .ok_or_else(|| ManagerError::NotExtension(format!("{name} missing")))
}

fn parse_manifest(files: &[(String, Vec<u8>)]) -> Result<Manifest, ManagerError> {
    let m: Manifest = serde_json::from_slice(package_file(files, "manifest.json")?)
        .map_err(|e| ManagerError::Manifest(e.to_string()))?;
    if m.name.trim().is_empty() {
        return Err(ManagerError::Manifest("empty name".into()));
    }
    Ok(m)
}

fn check_lua(main: &[u8]) -> Result<(), ManagerError> {
    // Compile source only. Installing a package must never execute its code.
    mlua::Lua::new()
        .load(main)
        .set_name("main.lua")
        .set_mode(mlua::ChunkMode::Text)
        .into_function()
        .map_err(|e| ManagerError::NotExtension(e.to_string()))?;
    Ok(())
}

fn check_size(name: &str, size: u64, remaining: u64) -> Result<(), ManagerError> {
    if size > MAX_ENTRY_BYTES || size > remaining {
        return Err(ManagerError::UnsafeEntry(format!(
            "{name} exceeds size budget"
        )));
    }
    Ok(())
}

fn read_entry(
    name: &str,
    size: u64,
    remaining: &mut u64,
    reader: impl Read,
) -> Result<Vec<u8>, ManagerError> {
    check_size(name, size, *remaining)?;
    let mut bytes = Vec::new();
    // One extra byte detects a lying central directory even with a full budget.
    reader.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(ManagerError::UnsafeEntry(format!("{name} size mismatch")));
    }
    *remaining -= bytes.len() as u64;
    Ok(bytes)
}

fn reserved(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// Validate archive names identically across platforms. Reserve every parent
/// path too, so file/directory and case aliases fail in either entry order.
#[derive(Default)]
struct PackagePaths(BTreeMap<String, (String, Option<PackagePaths>)>);

impl PackagePaths {
    fn add(&mut self, name: &str, directory: bool) -> Result<(), ManagerError> {
        let invalid = || ManagerError::UnsafeEntry(name.to_owned());
        if name.len() > 1024
            || name.split('/').count() > 32
            || name
                .chars()
                .any(|c| c.is_control() || r#"\:<>"|?*"#.contains(c))
        {
            return Err(invalid());
        }
        // Keep one record per component instead of duplicating every prefix.
        let mut parent = self;
        let mut parts = name.split('/').peekable();
        while let Some(piece) = parts.next() {
            if piece.is_empty()
                || piece.len() > 255
                || piece.ends_with([' ', '.'])
                || reserved(piece)
            {
                return Err(invalid());
            }
            let key = piece.to_uppercase();
            if !directory && parts.peek().is_none() {
                if key.ends_with(".SO")
                    || key.ends_with(".DLL")
                    || key.ends_with(".DYLIB")
                    || key.contains(".SO.")
                    || parent.0.contains_key(&key)
                {
                    return Err(invalid());
                }
                parent.0.insert(key, (piece.to_owned(), None));
                break;
            }
            let (original, subdir) = parent
                .0
                .entry(key)
                .or_insert_with(|| (piece.to_owned(), Some(Self::default())));
            if original != piece {
                return Err(invalid());
            }
            parent = subdir.as_mut().ok_or_else(invalid)?;
        }
        Ok(())
    }
}

/// The dynamic library inside a native-plugin folder, if any
/// (`*.so` / `*.dll` / `*.dylib`). Files starting with `.` are ignored.
pub fn native_lib(dir: &std::path::Path) -> Option<PathBuf> {
    let mut libs: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && !p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
                && p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| matches!(x, "so" | "dll" | "dylib"))
        })
        .collect();
    libs.sort();
    libs.into_iter().next()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && id.len() <= 64
        && !reserved(id)
}

fn id_from_name(name: &str) -> Result<String, ManagerError> {
    let mut id = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_' {
            id.push(ch);
        } else if ch.is_ascii_uppercase() {
            id.push(ch.to_ascii_lowercase());
        } else {
            id.push('-');
        }
    }
    while id.contains("--") {
        id = id.replace("--", "-");
    }
    let id = id.trim_matches('-').to_string();
    if valid_id(&id) {
        Ok(id)
    } else {
        Err(ManagerError::BadId(name.to_string()))
    }
}

/// The OMT-authored example extension (also shipped as source files under
/// `assets/ticks-time/`): tick counters shown as in-game time.
pub fn example_files() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "manifest.json".into(),
            include_bytes!("../assets/ticks-time/manifest.json").to_vec(),
        ),
        (
            "main.lua".into(),
            include_bytes!("../assets/ticks-time/main.lua").to_vec(),
        ),
    ]
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod tests;
