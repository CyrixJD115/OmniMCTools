//! Copy-on-open workspaces — UMT's safety model, PLAN §3.3.
//!
//! Opening a world never touches the original: folders are copied and
//! archives (`.zip`, `.mcworld`, `.mctemplate`) are extracted into a private
//! workspace directory, every tool edits that copy, **Save** writes the copy
//! back over the origin (keeping one `<name>.omt_backup` of what it
//! replaced), **Save As** exports a folder or archive anywhere, and
//! **Close/discard** deletes the copy.

use std::io::{Read, Write};
use std::fs::{self, File};
use std::path::{Path, PathBuf};


use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("I/O on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("archive {path}: {reason}")]
    Archive { path: PathBuf, reason: String },
    #[error("no level.dat found inside {0}")]
    NoWorld(PathBuf),
    #[error("refusing to copy {0} into itself")]
    RecursiveCopy(PathBuf),
    #[error("world contains a link or special file at {0}; use a regular copy")]
    SpecialFile(PathBuf),
}

pub type WorkspaceResult<T> = Result<T, WorkspaceError>;

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> WorkspaceError + '_ {
    move |source| WorkspaceError::Io { path: path.to_path_buf(), source }
}

/// Where a workspace came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginKind {
    Folder,
    /// `.zip`, `.mcworld` or `.mctemplate`.
    Archive,
}

/// Archive extensions the workspace opens and writes.
pub const ARCHIVE_EXTENSIONS: [&str; 3] = ["zip", "mcworld", "mctemplate"];

pub fn is_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ARCHIVE_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// Default parent for workspaces: `$XDG_DATA_HOME/omt/workspaces` (or the
/// platform equivalent), overridable by the Settings "Working Directory".
pub fn default_base() -> PathBuf {
    if let Some(dir) = std::env::var_os("OMT_WORKSPACE_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(dir).join("OmniMCTools").join("workspaces");
    }
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(dir).join("omt").join("workspaces");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local/share/omt/workspaces");
    }
    std::env::temp_dir().join("omt-workspaces")
}

/// An open world copy.
#[derive(Debug)]
pub struct Workspace {
    origin: PathBuf,
    kind: OriginKind,
    /// The workspace directory (owned; removed by [`Workspace::discard`]).
    dir: PathBuf,
    lock: Option<File>,
    /// The world root inside `dir` (the folder holding `level.dat`).
    root: PathBuf,
}

impl Workspace {
    /// Copy/extract `origin` into a fresh directory under `base`.
    pub fn open(origin: &Path, base: &Path) -> WorkspaceResult<Self> {
        let stem = origin
            .file_stem()
            .map(|s| sanitize(&s.to_string_lossy()))
            .unwrap_or_else(|| "world".into());
        fs::create_dir_all(base).map_err(io(base))?;
        if origin.is_dir() {
            reject_inside(origin, base)?;
        }
        let tmp = tempfile::Builder::new().prefix(&format!("{stem}-")).tempdir_in(base).map_err(io(base))?;
        let data = tmp.path().join("data");
        fs::create_dir(&data).map_err(io(&data))?;
        let (kind, root) = if origin.is_dir() {
            if !origin.join("level.dat").is_file() {
                return Err(WorkspaceError::NoWorld(origin.to_path_buf()));
            }
            copy_contents(origin, &data)?;
            (OriginKind::Folder, data)
        } else if is_archive(origin) {
            extract(origin, &data)?;
            let root = find_world_root(&data).ok_or_else(|| WorkspaceError::NoWorld(origin.to_path_buf()))?;
            (OriginKind::Archive, root)
        } else {
            return Err(WorkspaceError::NoWorld(origin.to_path_buf()));
        };
        Ok(Self { origin: origin.to_path_buf(), kind, dir: tmp.keep(), root, lock: None })
    }

    /// Advertise an editable GUI copy only after a complete, successful open.
    /// The lock disappears on process death. No origin path from disk is trusted.
    pub fn enable_recovery(&mut self) -> WorkspaceResult<()> {
        let marker = self.dir.join("omt-session");
        let mut f = File::create_new(&marker).map_err(io(&marker))?;
        fs2::FileExt::try_lock_exclusive(&f).map_err(io(&marker))?;
        f.write_all(b"omt-session-v1").map_err(io(&marker))?;
        f.sync_all().map_err(io(&marker))?;
        self.lock = Some(f);
        Ok(())
    }

    /// Preserve an interrupted session on shutdown. Explicit Close always discards.
    pub fn preserve(mut self) {
        self.dir.clear();
    }

    pub fn origin(&self) -> &Path {
        &self.origin
    }

    pub fn kind(&self) -> OriginKind {
        self.kind
    }

    /// The editable world root (contains `level.dat`).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Write the workspace back over the origin. The replaced original is
    /// kept as `<origin>.omt_backup` (one generation; an older backup is
    /// replaced). Returns the backup path.
    pub fn save(&self) -> WorkspaceResult<PathBuf> {
        let backup = sibling(&self.origin, ".omt_backup");
        let staging = sibling(&self.origin, ".omt_saving");
        // A previous interrupted save may have left the only usable copy.
        if staging.try_exists().map_err(io(&staging))? || !self.origin.try_exists().map_err(io(&self.origin))? {
            return Err(WorkspaceError::Io {
                path: self.origin.clone(),
                source: std::io::Error::other("missing original or unfinished .omt_saving file; use Save As"),
            });
        }
        match self.kind {
            OriginKind::Folder => export_folder(&self.root, &staging)?,
            // Preserve the wrapper and sibling files of a nested Java ZIP.
            OriginKind::Archive => write_archive(&self.dir.join("data"), &staging)?,
        }
        remove_any(&backup)?;
        if self.origin.exists() {
            std::fs::rename(&self.origin, &backup).map_err(io(&self.origin))?;
        }
        if let Err(source) = fs::rename(&staging, &self.origin) {
            let _ = fs::rename(&backup, &self.origin);
            return Err(io(&self.origin)(source));
        }
        Ok(backup)
    }

    /// Export to `dest`: an archive when `dest` has an archive extension
    /// (Bedrock → `.mcworld`), otherwise a folder. Refuses to overwrite.
    pub fn save_as(&self, dest: &Path) -> WorkspaceResult<()> {
        if dest.exists() {
            return Err(WorkspaceError::Io {
                path: dest.to_path_buf(),
                source: std::io::Error::new(std::io::ErrorKind::AlreadyExists, "destination exists"),
            });
        }
        if is_archive(dest) { write_archive(&self.root, dest) } else { export_folder(&self.root, dest) }
    }

    /// Delete the workspace copy (UMT "Close" without saving).
    pub fn discard(mut self) -> WorkspaceResult<()> {
        self.lock.take();
        remove_any(&std::mem::take(&mut self.dir))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.lock.take();
        if !self.dir.as_os_str().is_empty() {
            let _ = remove_any(&self.dir);
        }
    }
}

/// Find completed, inactive session copies. Recover by opening the returned
/// world as a new session or exporting it. Never overwrite the original.
pub fn recoverable(base: &Path) -> WorkspaceResult<Vec<PathBuf>> {
    let mut worlds = Vec::new();
    if !base.try_exists().map_err(io(base))? { return Ok(worlds); }
    for entry in fs::read_dir(base).map_err(io(base))? {
        let e = entry.map_err(io(base))?;
        if !e.file_type().map_err(io(&e.path()))?.is_dir() { continue; }
        let marker = e.path().join("omt-session");
        let data = e.path().join("data");
        if !marker.symlink_metadata().is_ok_and(|m| m.is_file())
            || !data.symlink_metadata().is_ok_and(|m| m.is_dir()) { continue; }
        let Ok(mut f) = File::options().read(true).write(true).open(&marker) else { continue };
        let mut magic = [0; 14];
        if fs2::FileExt::try_lock_exclusive(&f).is_ok()
            && f.read_exact(&mut magic).is_ok() && &magic == b"omt-session-v1"
            && let Some(root) = find_world_root(&data)
        {
            worlds.push(root);
        }
    }
    worlds.sort();
    Ok(worlds)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(48)
        .collect();
    if s.is_empty() { "world".into() } else { s }
}

fn remove_any(path: &Path) -> WorkspaceResult<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path).map_err(io(path)),
        Ok(_) => std::fs::remove_file(path).map_err(io(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(path)(e)),
    }
}

fn reject_inside(src: &Path, dir: &Path) -> WorkspaceResult<()> {
    if dir.canonicalize().map_err(io(dir))?.starts_with(src.canonicalize().map_err(io(src))?) {
        return Err(WorkspaceError::RecursiveCopy(src.to_path_buf()));
    }
    Ok(())
}

/// Export a folder into a fresh destination. Refuses existing paths.
pub fn export_folder(src: &Path, dst: &Path) -> WorkspaceResult<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(io(parent))?;
    }
    fs::create_dir(dst).map_err(io(dst))?;
    let result = copy_dir(src, dst);
    if result.is_err() { let _ = fs::remove_dir_all(dst); }
    result
}

/// Recursive copy that refuses links, special files and recursive destinations.
pub fn copy_dir(src: &Path, dst: &Path) -> WorkspaceResult<()> {
    fs::create_dir_all(dst).map_err(io(dst))?;
    reject_inside(src, dst)?;
    copy_contents(src, dst)
}

fn copy_contents(src: &Path, dst: &Path) -> WorkspaceResult<()> {
    for entry in std::fs::read_dir(src).map_err(io(src))? {
        let entry = entry.map_err(io(src))?;
        let ty = entry.file_type().map_err(io(&entry.path()))?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            fs::create_dir(&to).map_err(io(&to))?;
            copy_contents(&entry.path(), &to)?;
        } else if ty.is_file() {
            if to.symlink_metadata().is_ok() {
                return Err(io(&to)(std::io::ErrorKind::AlreadyExists.into()));
            }
            fs::copy(entry.path(), &to).map_err(io(&entry.path()))?;
        } else {
            return Err(WorkspaceError::SpecialFile(entry.path()));
        }
    }
    Ok(())
}

/// The shallowest directory under `dir` holding a `level.dat` (Java zips
/// usually wrap the world in a folder; `.mcworld` puts it at the root).
pub fn find_world_root(dir: &Path) -> Option<PathBuf> {
    let mut queue = std::collections::VecDeque::from([(dir.to_path_buf(), 0u8)]);
    while let Some((d, depth)) = queue.pop_front() {
        if d.join("level.dat").is_file() {
            return Some(d);
        }
        if depth >= 3 {
            continue;
        }
        let mut subs: Vec<PathBuf> = std::fs::read_dir(&d)
            .ok()?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n != "__MACOSX"))
            .collect();
        subs.sort();
        queue.extend(subs.into_iter().map(|p| (p, depth + 1)));
    }
    None
}

fn extract(archive: &Path, dir: &Path) -> WorkspaceResult<()> {
    let bad = |reason: String| WorkspaceError::Archive { path: archive.to_path_buf(), reason };
    let file = std::fs::File::open(archive).map_err(io(archive))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(e.to_string()))?;
    // Count actual bytes as well as declared lengths. Never reserve a buffer
    // based on a ZIP entry's advertised size.
    let mut remaining = 256_u64 << 30;
    if zip.len() > 1_000_000 { return Err(bad("too many entries".into())); }
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| bad(e.to_string()))?;
        // `enclosed_name` rejects absolute paths and `..` (zip-slip).
        let Some(rel) = entry.enclosed_name() else {
            return Err(bad(format!("unsafe entry path {:?}", entry.name())));
        };
        if entry.is_symlink() || entry.name().contains([':', '\\'])
            || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_)))
            || rel.components().count() > 128 || entry.size() > remaining
        {
            return Err(bad(format!("unsupported entry or extraction limit exceeded: {:?}", entry.name())));
        }
        let out = dir.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(io(&out))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let expected = entry.size();
        let mut output = File::create_new(&out).map_err(io(&out))?;
        let n = std::io::copy(&mut entry.by_ref().take(expected + 1), &mut output).map_err(io(&out))?;
        if n != expected { return Err(bad(format!("incorrect size for {:?}", entry.name()))); }
        remaining -= n;
    }
    Ok(())
}

/// Zip `root`'s contents (world files at the archive root, the layout both
/// `.mcworld` and Java world zips use when produced by OMT).
pub fn write_archive(root: &Path, dest: &Path) -> WorkspaceResult<()> {
    let bad = |reason: String| WorkspaceError::Archive { path: dest.to_path_buf(), reason };
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    reject_inside(root, parent)?;
    let file = tempfile::NamedTempFile::new_in(parent).map_err(io(dest))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut stack = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).map_err(io(&d))? {
            let entry = entry.map_err(io(&d))?;
            let ty = entry.file_type().map_err(io(&entry.path()))?;
            let p = entry.path();
            if ty.is_dir() {
                stack.push(p);
            } else if ty.is_file() {
                files.push(p);
            } else {
                return Err(WorkspaceError::SpecialFile(p));
            }
        }
    }
    files.sort();
    for p in files {
        let rel = p.strip_prefix(root).unwrap_or(&p);
        let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        zip.start_file(name, opts).map_err(|e| bad(e.to_string()))?;
        let mut source = File::open(&p).map_err(io(&p))?;
        std::io::copy(&mut source, &mut zip).map_err(io(&p))?;
    }
    let file = zip.finish().map_err(|e| bad(e.to_string()))?;
    file.as_file().sync_all().map_err(io(dest))?;
    file.persist_noclobber(dest).map_err(|e| io(dest)(e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("omt-ws-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn folder_roundtrip_with_backup() {
        let t = tmp("folder");
        let origin = t.join("World");
        std::fs::create_dir_all(origin.join("db")).unwrap();
        std::fs::write(origin.join("level.dat"), b"v1").unwrap();
        std::fs::write(origin.join("db/a"), b"x").unwrap();
        let ws = Workspace::open(&origin, &t.join("ws")).unwrap();
        assert_eq!(ws.kind(), OriginKind::Folder);
        std::fs::write(ws.root().join("level.dat"), b"v2").unwrap();
        // Original untouched until save.
        assert_eq!(std::fs::read(origin.join("level.dat")).unwrap(), b"v1");
        let backup = ws.save().unwrap();
        assert_eq!(std::fs::read(origin.join("level.dat")).unwrap(), b"v2");
        assert_eq!(std::fs::read(backup.join("level.dat")).unwrap(), b"v1");
        assert_eq!(std::fs::read(origin.join("db/a")).unwrap(), b"x");
        let dir = ws.dir.clone();
        ws.discard().unwrap();
        assert!(!dir.exists());
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn archive_roundtrip_nested_root() {
        let t = tmp("archive");
        let src = t.join("src/MyWorld");
        std::fs::create_dir_all(src.join("region")).unwrap();
        std::fs::write(src.join("level.dat"), b"lvl").unwrap();
        std::fs::write(src.join("region/r.0.0.mca"), b"rg").unwrap();
        // A Java-style zip wrapping the world in a folder.
        let zip_path = t.join("w.zip");
        write_archive(&t.join("src"), &zip_path).unwrap();
        let ws = Workspace::open(&zip_path, &t.join("ws")).unwrap();
        assert_eq!(ws.kind(), OriginKind::Archive);
        assert!(ws.root().ends_with("MyWorld"));
        assert_eq!(std::fs::read(ws.root().join("region/r.0.0.mca")).unwrap(), b"rg");
        // Export as .mcworld (world at archive root) and reopen.
        let out = t.join("out.mcworld");
        ws.save_as(&out).unwrap();
        let again = Workspace::open(&out, &t.join("ws2")).unwrap();
        assert_eq!(std::fs::read(again.root().join("level.dat")).unwrap(), b"lvl");
        assert!(ws.save_as(&out).is_err(), "never overwrites");
        // Save back into the zip origin.
        std::fs::write(ws.root().join("level.dat"), b"new").unwrap();
        ws.save().unwrap();
        let re = Workspace::open(&zip_path, &t.join("ws3")).unwrap();
        assert_eq!(std::fs::read(re.root().join("level.dat")).unwrap(), b"new");
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn non_world_is_rejected_and_cleaned() {
        let t = tmp("none");
        let zip_path = t.join("empty.zip");
        std::fs::create_dir_all(t.join("e")).unwrap();
        std::fs::write(t.join("e/readme.txt"), b"hi").unwrap();
        write_archive(&t.join("e"), &zip_path).unwrap();
        let base = t.join("ws");
        assert!(matches!(Workspace::open(&zip_path, &base), Err(WorkspaceError::NoWorld(_))));
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0, "failed open leaves nothing");
        std::fs::remove_dir_all(&t).unwrap();
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn only_interrupted_workspaces_are_recoverable() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("World");
        let base = t.path().join("ws");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("level.dat"), b"source").unwrap();
        let mut one = Workspace::open(&root, &base).unwrap();
        one.enable_recovery().unwrap();
        let mut two = Workspace::open(&root, &base).unwrap();
        two.enable_recovery().unwrap();
        assert_ne!(one.root(), two.root());
        let path = one.root().to_owned();
        assert!(recoverable(&base).unwrap().is_empty());
        assert!(one.save_as(&path.join("inside.zip")).is_err());
        assert!(Workspace::open(&root, &root).is_err());
        one.preserve();
        two.discard().unwrap();
        assert_eq!(recoverable(&base).unwrap(), [path]);
    }

    #[test]
    fn archive_save_preserves_siblings_and_refuses_clobber() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("ws");
        let src = t.path().join("src");
        let zip = t.path().join("world.zip");
        fs::create_dir_all(src.join("World")).unwrap();
        fs::write(src.join("World/level.dat"), b"before").unwrap();
        fs::write(src.join("notes.txt"), b"keep").unwrap();
        write_archive(&src, &zip).unwrap();
        assert!(write_archive(&src, &zip).is_err());
        let ws = Workspace::open(&zip, &base).unwrap();
        fs::write(ws.root().join("level.dat"), b"after").unwrap();
        ws.save().unwrap();
        drop(ws);
        let restored = Workspace::open(&zip, &base).unwrap();
        assert!(restored.root().ends_with("World"));
        assert_eq!(fs::read(restored.root().join("../notes.txt")).unwrap(), b"keep");
        assert_eq!(fs::read(restored.root().join("level.dat")).unwrap(), b"after");
        drop(restored);
        assert_eq!(fs::read_dir(base).unwrap().count(), 0);
    }
}
