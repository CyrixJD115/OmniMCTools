//! NBT documents on disk (M2): load with format provenance, save without
//! losing the container/byte-order/header the file arrived in.
//!
//! Safety model: saves are written to a temp file next to the target, the
//! original is copied to `<name>.omt_backup` (first save only), then the temp
//! file is renamed over the target — an interrupted save can never leave a
//! half-written original.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::container::DOCUMENT_LIMIT;

use crate::{ByteOrder, Container, Nbt, Tag};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NbtFormat {
    /// Bedrock `level.dat`: `[u32 LE storage version][u32 LE length]` + LE NBT.
    BedrockLevelDat,
    /// Java-flavored `.dat`: gzip-compressed big-endian NBT.
    JavaGzip,
    ZlibBigEndian,
    GzipLittleEndian,
    ZlibLittleEndian,
    /// Uncompressed big-endian.
    RawBigEndian,
    /// Uncompressed little-endian.
    RawLittleEndian,
}

impl NbtFormat {
    pub fn describe(&self) -> &'static str {
        match self {
            Self::BedrockLevelDat => "Bedrock level.dat (8-byte header, little-endian)",
            Self::JavaGzip => "gzip big-endian (Java .dat)",
            Self::ZlibBigEndian => "zlib big-endian",
            Self::ZlibLittleEndian => "zlib little-endian",
            Self::GzipLittleEndian => "gzip little-endian",
            Self::RawBigEndian => "raw big-endian",
            Self::RawLittleEndian => "raw little-endian",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DocumentError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("NBT parse error in {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: crate::Error,
    },
    #[error("unknown NBT container in {path}; open it raw via `omt nbt --hex`")]
    UnknownFormat { path: PathBuf },
    #[error("file exceeds the {limit}-byte NBT editor limit at {path}")]
    TooLarge { path: PathBuf, limit: usize },
    #[error("save failed: {0}")]
    Save(String),
}

/// An NBT file loaded for editing: the parsed tree plus everything needed to
/// write it back exactly the way it was found.
#[derive(Debug, Clone)]
pub struct NbtDocument {
    pub path: PathBuf,
    pub format: NbtFormat,
    pub nbt: Nbt,
    /// Bedrock level.dat storage version (format-provenance).
    pub bedrock_storage_version: u32,
    /// Empty-list element types from the original bytes (see
    /// [`omt_nbt::ListHints`]) — honored on write so no-op saves stay
    /// byte-identical.
    pub list_hints: crate::ListHints,
    /// Bytes beyond the declared length in a padded Bedrock level.dat.
    pub padding: Vec<u8>,
}

fn check_size(path: &Path, size: u64) -> Result<(), DocumentError> {
    if size > DOCUMENT_LIMIT as u64 {
        return Err(DocumentError::TooLarge {
            path: path.into(),
            limit: DOCUMENT_LIMIT,
        });
    }
    Ok(())
}

/// Refuse oversized files before allocating. The read itself has the same
/// bound in case the file grows between the metadata check and the read.
pub fn read_file(path: &Path) -> Result<Vec<u8>, DocumentError> {
    let io = |source| DocumentError::Io {
        path: path.into(),
        source,
    };
    let meta = std::fs::metadata(path).map_err(io)?;
    if !meta.is_file() {
        return Err(io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "expected a regular file",
        )));
    }
    check_size(path, meta.len())?;
    let file = std::fs::File::open(path).map_err(io)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(DOCUMENT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    check_size(path, bytes.len() as u64)?;
    Ok(bytes)
}

/// Read a regular file with the same byte limit as [`NbtDocument::load`].
/// This entry point preserves OS errors for stores that work in terms of
/// `io::Result` and reports over-limit inputs as invalid data.
pub fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    read_file(path).map_err(|error| match error {
        DocumentError::Io { source, .. } => source,
        other => std::io::Error::new(std::io::ErrorKind::InvalidData, other),
    })
}

impl NbtDocument {
    /// Load a file, sniffing its format.
    pub fn load(path: &Path) -> Result<Self, DocumentError> {
        Self::from_bytes(path, &read_file(path)?)
    }

    /// Load a raw little-endian payload (caller knows the provenance).
    pub fn load_le(path: &Path) -> Result<Self, DocumentError> {
        Self::from_order(path, &read_file(path)?, ByteOrder::Little)
    }

    /// Decode exactly one editable root. Never truncate the rest of a multi-root stream on save.
    pub fn from_order(path: &Path, bytes: &[u8], order: ByteOrder) -> Result<Self, DocumentError> {
        check_size(path, bytes.len() as u64)?;
        let (payload, container) =
            Container::decode(bytes).map_err(|source| DocumentError::Parse {
                path: path.into(),
                source,
            })?;
        Self::payload(path, &payload, order, container)
    }

    fn payload(
        path: &Path,
        bytes: &[u8],
        order: ByteOrder,
        container: Container,
    ) -> Result<Self, DocumentError> {
        let parse = |source| DocumentError::Parse {
            path: path.into(),
            source,
        };
        let (nbt, n, list_hints) = crate::read_prefix_with_hints(bytes, order).map_err(parse)?;
        if n != bytes.len() {
            return Err(parse(crate::Error::TrailingData(bytes.len() - n)));
        }
        let format = match (container, order) {
            (Container::Gzip, ByteOrder::Big) => NbtFormat::JavaGzip,
            (Container::Gzip, ByteOrder::Little) => NbtFormat::GzipLittleEndian,
            (Container::Zlib, ByteOrder::Big) => NbtFormat::ZlibBigEndian,
            (Container::Zlib, ByteOrder::Little) => NbtFormat::ZlibLittleEndian,
            (Container::Raw, ByteOrder::Big) => NbtFormat::RawBigEndian,
            (Container::Raw, ByteOrder::Little) => NbtFormat::RawLittleEndian,
        };
        Ok(Self {
            path: path.into(),
            format,
            nbt,
            bedrock_storage_version: 0,
            list_hints,
            padding: Vec::new(),
        })
    }

    pub fn from_level_dat(path: &Path, bytes: &[u8]) -> Result<Self, DocumentError> {
        check_size(path, bytes.len() as u64)?;
        let parse = |source| DocumentError::Parse {
            path: path.into(),
            source,
        };
        let header = bytes
            .get(..8)
            .ok_or_else(|| parse(crate::Error::BadLevelDatHeader("short header".into())))?;
        let version = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let payload = bytes[8..]
            .get(..len)
            .ok_or_else(|| parse(crate::Error::BadLevelDatHeader("truncated payload".into())))?;
        let mut doc = Self::payload(path, payload, ByteOrder::Little, Container::Raw)?;
        doc.bedrock_storage_version = version;
        doc.format = NbtFormat::BedrockLevelDat;
        doc.padding = bytes[8 + len..].to_vec();
        Ok(doc)
    }

    /// Sniff the file format. Prefer LE for .mcstructure when both byte orders parse.
    pub fn from_bytes(path: &Path, bytes: &[u8]) -> Result<Self, DocumentError> {
        check_size(path, bytes.len() as u64)?;
        if looks_like_bedrock_level_dat(bytes) {
            return Self::from_level_dat(path, bytes);
        }
        let container = Container::detect(bytes);
        let decoded;
        let payload = if container == Container::Raw {
            bytes
        } else {
            decoded = Container::decode(bytes)
                .map_err(|source| DocumentError::Parse {
                    path: path.into(),
                    source,
                })?
                .0;
            &decoded
        };
        let (first, second) = if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("mcstructure"))
        {
            (ByteOrder::Little, ByteOrder::Big)
        } else {
            (ByteOrder::Big, ByteOrder::Little)
        };
        Self::payload(path, payload, first, container).or_else(|original| {
            Self::payload(path, payload, second, container).map_err(|_| original)
        })
    }

    /// Serialize in the original format, including empty-list type hints.
    pub fn to_bytes(&self) -> Result<Vec<u8>, DocumentError> {
        use NbtFormat::*;
        let order = match self.format {
            JavaGzip | ZlibBigEndian | RawBigEndian => ByteOrder::Big,
            _ => ByteOrder::Little,
        };
        let payload = crate::write_with_list_hints(&self.nbt, order, &self.list_hints)
            .map_err(|e| DocumentError::Save(e.to_string()))?;
        Ok(match self.format {
            BedrockLevelDat => {
                let len = u32::try_from(payload.len())
                    .map_err(|_| DocumentError::Save("level.dat is too large".into()))?;
                let mut out = Vec::with_capacity(8 + payload.len() + self.padding.len());
                out.extend(self.bedrock_storage_version.to_le_bytes());
                out.extend(len.to_le_bytes());
                out.extend(payload);
                out.extend(&self.padding);
                out
            }
            JavaGzip | GzipLittleEndian => Container::Gzip.encode(&payload),
            ZlibBigEndian | ZlibLittleEndian => Container::Zlib.encode(&payload),
            _ => payload,
        })
    }

    /// Save safely: backup the original once, write a temp file, rename over.
    /// Returns the backup path when one was created.
    pub fn save(&self) -> Result<Option<PathBuf>, DocumentError> {
        self.save_to(&self.path)
    }

    pub fn save_to(&self, target: &Path) -> Result<Option<PathBuf>, DocumentError> {
        let bytes = self.to_bytes()?;
        let dir = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document.nbt".to_string());

        // First-save backup of the pristine original.
        let mut backup_created = None;
        let backup_path = dir.join(format!("{file_name}.omt_backup"));
        if target.exists() && !backup_path.exists() {
            std::fs::copy(target, &backup_path).map_err(|source| DocumentError::Io {
                path: backup_path.clone(),
                source,
            })?;
            backup_created = Some(backup_path);
        }

        use std::io::Write;
        let io = |source| DocumentError::Io {
            path: target.into(),
            source,
        };
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
        tmp.write_all(&bytes).map_err(io)?;
        tmp.as_file().sync_all().map_err(io)?;
        tmp.persist(target).map_err(|e| io(e.error))?;
        Ok(backup_created)
    }

    pub fn root(&self) -> &Tag {
        &self.nbt.tag
    }

    pub fn root_mut(&mut self) -> &mut Tag {
        &mut self.nbt.tag
    }
}

/// Shared with `omt_world::detect`'s heuristic but inlined here to keep
/// `omt-nbt` dependency-free.
fn looks_like_bedrock_level_dat(bytes: &[u8]) -> bool {
    if bytes.len() < 8 {
        return false;
    }
    let ver = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    (1..=64).contains(&ver) && len <= bytes.len().saturating_add(8) && bytes.get(8) == Some(&0x0a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BedrockLevelDat;

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("omt-doc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn bedrock_level_dat_roundtrip_preserves_bytes() {
        let dir = tmp_dir("be");
        let original = BedrockLevelDat {
            storage_version: 10,
            nbt: Nbt {
                name: "".into(),
                tag: Tag::Compound(vec![("LevelName".into(), Tag::String("T".into()))]),
            },
        }
        .serialize()
        .unwrap();
        let path = dir.join("level.dat");
        std::fs::write(&path, &original).unwrap();

        let mut doc = NbtDocument::load(&path).unwrap();
        assert_eq!(doc.format, NbtFormat::BedrockLevelDat);
        // Direct mutation for this test; the edit engine is covered in edit.rs.
        doc.root_mut().insert("BonusChest", Tag::Byte(1)); // direct mutation is fine for this test
        let backup = doc.save().unwrap();
        assert!(backup.is_some(), "first save creates a backup");
        let saved = std::fs::read(&path).unwrap();
        let re = NbtDocument::load(&path).unwrap();
        assert_eq!(re.nbt.tag.get("BonusChest"), Some(&Tag::Byte(1)));
        assert_eq!(re.nbt.tag.get("LevelName").unwrap().as_str(), Some("T"));
        assert_eq!(re.bedrock_storage_version, 10);
        // Backup is the pristine original.
        assert_eq!(std::fs::read(backup.unwrap()).unwrap(), original);
        assert!(saved.len() > original.len());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn java_gzip_roundtrip_preserves_container() {
        let dir = tmp_dir("je");
        let payload = crate::write(
            &Nbt {
                name: "".into(),
                tag: Tag::Compound(vec![(
                    "Data".into(),
                    Tag::Compound(vec![("v".into(), Tag::Int(7))]),
                )]),
            },
            ByteOrder::Big,
        )
        .unwrap();
        let path = dir.join("player.dat");
        std::fs::write(&path, Container::Gzip.encode(&payload)).unwrap();

        let mut doc = NbtDocument::load(&path).unwrap();
        assert_eq!(doc.format, NbtFormat::JavaGzip);
        doc.root_mut().insert("Seen", Tag::Long(1));
        doc.save().unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert_eq!(
            Container::detect(&raw),
            Container::Gzip,
            "container preserved"
        );
        let re = NbtDocument::load(&path).unwrap();
        assert_eq!(re.nbt.tag.get("Data").unwrap().get("v"), Some(&Tag::Int(7)));
        assert_eq!(re.nbt.tag.get("Seen"), Some(&Tag::Long(1)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn second_save_does_not_clobber_backup() {
        let dir = tmp_dir("bk");
        let path = dir.join("level.dat");
        let original = BedrockLevelDat {
            storage_version: 10,
            nbt: Nbt {
                name: "".into(),
                tag: Tag::Compound(vec![]),
            },
        }
        .serialize()
        .unwrap();
        std::fs::write(&path, &original).unwrap();
        let mut doc = NbtDocument::load(&path).unwrap();
        doc.root_mut().insert("a", Tag::Byte(1));
        assert!(doc.save().unwrap().is_some());
        doc.root_mut().insert("b", Tag::Byte(2));
        assert!(
            doc.save().unwrap().is_none(),
            "second save keeps the first backup"
        );
        let backup = std::fs::read(dir.join("level.dat.omt_backup")).unwrap();
        assert_eq!(backup, original, "backup still the pristine original");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn raw_defaults_be_with_explicit_le_override() {
        // Raw payloads are byte-level ambiguous; detection defaults to BE.
        let be = crate::write(
            &Nbt {
                name: "".into(),
                tag: Tag::Int(1),
            },
            ByteOrder::Big,
        )
        .unwrap();
        let doc = NbtDocument::from_bytes(Path::new("x"), &be).unwrap();
        assert_eq!(doc.format, NbtFormat::RawBigEndian);

        // Known-LE callers (Bedrock contexts) can force the order.
        let dir = tmp_dir("le");
        let path = dir.join("raw.nbt");
        std::fs::write(
            &path,
            crate::write(
                &Nbt {
                    name: "".into(),
                    tag: Tag::Compound(vec![("v".into(), Tag::Int(9))]),
                },
                ByteOrder::Little,
            )
            .unwrap(),
        )
        .unwrap();
        let doc = NbtDocument::load_le(&path).unwrap();
        assert_eq!(doc.format, NbtFormat::RawLittleEndian);
        doc.save().unwrap();
        let re = NbtDocument::load_le(&path).unwrap();
        assert_eq!(re.nbt.tag.get("v"), Some(&Tag::Int(9)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod read_limit_tests {
    use super::*;

    #[test]
    fn oversized_input_is_rejected_before_parsing() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(DOCUMENT_LIMIT as u64 + 1).unwrap();
        assert!(matches!(NbtDocument::load(file.path()), Err(DocumentError::TooLarge { .. })));
        assert!(matches!(NbtDocument::load_le(file.path()), Err(DocumentError::TooLarge { .. })));
        assert_eq!(read_bounded(file.path()).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert!(check_size(file.path(), DOCUMENT_LIMIT as u64).is_ok());
    }

    #[test]
    fn bounded_reader_preserves_os_errors_and_exact_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("level.dat");
        assert_eq!(read_bounded(&path).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        std::fs::write(&path, [0, 2, 4]).unwrap();
        assert_eq!(read_bounded(&path).unwrap(), [0, 2, 4]);
    }
}
