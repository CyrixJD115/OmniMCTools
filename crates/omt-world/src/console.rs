//! Read-only inventory of exported Minecraft console saves. These formats
//! share metadata with Java / Bedrock but do not share their chunk stores.
//! Sources: MC3DS-Save-Research/3DS-Chunker (minecraft3ds.h), Team Lodestone
//! Legacy Docs (Saves), LibLCE (SaveFile, post-B0033 index).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use omt_nbt::{BedrockLevelDat, ByteOrder, Container, Nbt, Tag};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read console save: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid console metadata: {0}")]
    Nbt(#[from] omt_nbt::Error),
    #[error("invalid or unsupported console save: {0}")]
    Format(&'static str),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub struct Inventory {
    pub edition: &'static str,
    pub version: u32,
    pub level: Option<Nbt>,
    pub chunks: BTreeMap<u8, BTreeSet<(i32, i32)>>,
    pub files: usize,
    pub notes: Vec<String>,
}

impl Inventory {
    pub fn data(&self) -> Option<&Tag> {
        let root = &self.level.as_ref()?.tag;
        Some(root.get("Data").unwrap_or(root))
    }
    pub fn name(&self) -> &str {
        self.data()
            .and_then(|d| d.get("LevelName"))
            .and_then(Tag::as_str)
            .unwrap_or("Unnamed world")
    }
    pub fn seed(&self) -> Option<i64> {
        self.data()?.get("RandomSeed")?.as_i64()
    }
    pub fn count(&self) -> usize {
        self.chunks.values().map(BTreeSet::len).sum()
    }
}

pub fn is_3ds(path: &Path) -> bool {
    path.join("db/cdb").is_dir() || path.join("db/vdb").is_dir()
}

pub fn is_wii_u(path: &Path) -> bool {
    (path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("wii"))
        && path.is_file())
        || path.join("savegame.wii").is_file()
}

pub fn inspect(path: &Path) -> Result<Inventory> {
    if is_3ds(path) {
        inspect_3ds(path)
    } else if is_wii_u(path) {
        let file = if path.is_dir() {
            path.join("savegame.wii")
        } else {
            path.to_owned()
        };
        let bytes = bounded(&file, 256 << 20)?;
        // Raw indexes and zlib streams, including size-prefixed dumps. Only
        // accept a stream if its entire internal file index validates.
        for offset in [0, 4, 8, 12, 16] {
            if let Some(stream) = bytes.get(offset..)
                && Container::detect(stream) == Container::Zlib
                && let Ok((data, _)) = Container::decode_limited(stream, 256 << 20)
                && let Ok(result) = legacy_index(&data)
            {
                return Ok(result);
            }
        }
        legacy_index(&bytes)
    } else {
        Err(Error::Format(
            "expected an exported Nintendo 3DS world folder or savegame.wii",
        ))
    }
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(Error::Format("file exceeds size limit"));
    }
    Ok(data)
}

fn inspect_3ds(root: &Path) -> Result<Inventory> {
    let ld = BedrockLevelDat::parse(&bounded(&root.join("level.dat"), 16 << 20)?)?;
    let mut result = Inventory {
        edition: "New Nintendo 3DS",
        version: ld.storage_version,
        level: Some(ld.nbt),
        chunks: BTreeMap::new(),
        files: 0,
        notes: Vec::new(),
    };
    for kind in ["cdb", "vdb"] {
        let dir = root.join("db").join(kind);
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(kind))
            {
                result.files += 1;
            }
        }
    }
    for name in ["newindex.cdb", "index.cdb"] {
        let path = root.join("db/cdb").join(name);
        if !path.try_exists()? {
            continue;
        }
        match bounded(&path, 32 << 20).and_then(|bytes| cdb(&bytes)) {
            Ok(chunks) => {
                result.chunks = chunks;
                if name == "index.cdb" {
                    result.notes.push("Using the backup CDB index".into());
                }
                return Ok(result);
            }
            Err(e) => result.notes.push(format!("{name} — {e}")),
        }
    }
    result
        .notes
        .push("No readable CDB index. Only level metadata is available.".into());
    Ok(result)
}

type Columns = BTreeMap<u8, BTreeSet<(i32, i32)>>;

fn cdb(data: &[u8]) -> Result<Columns> {
    if data.len() < 24 {
        return Err(Error::Format("short CDB header"));
    }
    let word =
        |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
    if word(0) != 2 || word(12) != 16 || word(20) != 128 {
        return Err(Error::Format("unsupported CDB header"));
    }
    let n = word(4);
    let pointers = word(16);
    if pointers > (data.len() - 24) / 4 {
        return Err(Error::Format("truncated pointer array"));
    }
    let start = 24 + 4 * pointers;
    if n > (data.len() - start) / 16 {
        return Err(Error::Format("truncated chunk table"));
    }
    let mut chunks = Columns::new();
    for i in 0..n {
        let packed = word(start + i * 16) as i32;
        let (x, z) = (packed << 18 >> 18, packed << 4 >> 18);
        chunks
            .entry(((packed as u32) >> 28) as u8)
            .or_default()
            .insert((x, z));
    }
    Ok(chunks)
}

fn be32(data: &[u8], offset: usize) -> usize {
    u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]) as usize
}

fn legacy_index(data: &[u8]) -> Result<Inventory> {
    if data.len() < 12 {
        return Err(Error::Format("short Wii U header"));
    }
    let table = be32(data, 0);
    let files = be32(data, 4);
    if !(12..=data.len()).contains(&table) || files == 0 || files > (data.len() - table) / 144 {
        return Err(Error::Format(
            "expected a big-endian Wii U index (144-byte entries)",
        ));
    }
    let mut result = Inventory {
        edition: "Wii U",
        version: u16::from_be_bytes([data[10], data[11]]) as u32,
        files,
        level: None,
        chunks: Columns::new(),
        notes: Vec::new(),
    };
    let mut ranges = Vec::with_capacity(files);
    let mut recognized = false;
    for entry in data[table..].as_chunks::<144>().0.iter().take(files) {
        let units: Vec<u16> = entry[..128]
            .as_chunks::<2>().0.iter()
            .map(|s| u16::from_be_bytes([s[0], s[1]]))
            .take_while(|&n| n != 0)
            .collect();
        let name = String::from_utf16(&units)
            .map_err(|_| Error::Format("invalid filename"))?
            .replace('\\', "/")
            .to_ascii_lowercase();
        let (size, start) = (be32(entry, 128), be32(entry, 132));
        if size == 0 {
            continue;
        }
        if !(12..=table).contains(&start) || size > table - start {
            return Err(Error::Format("entry points outside file data"));
        }
        ranges.push((start, start + size));
        let bytes = &data[start..start + size];
        match name.rsplit('/').next().unwrap_or("") {
            "level.dat" => {
                recognized = true;
                match Container::decode_limited(bytes, 16 << 20)
                    .and_then(|(b, _)| omt_nbt::read(&b, ByteOrder::Big))
                {
                    Ok(ld) => result.level = Some(ld),
                    Err(e) => result.notes.push(format!("Could not read level.dat — {e}")),
                }
            }
            file if file.ends_with(".mcr") => {
                let parts: Vec<_> = file.split('.').collect();
                let ["r", x, z, "mcr"] = parts.as_slice() else {
                    continue;
                };
                let coord = |s: &str| {
                    s.parse::<i32>()
                        .ok()
                        .and_then(|n| n.checked_mul(32))
                        .ok_or(Error::Format("bad region coordinate"))
                };
                let (rx, rz) = (coord(x)?, coord(z)?);
                let dim = if name.contains("dim-1/") {
                    1
                } else if name.contains("dim1/") {
                    2
                } else {
                    0
                };
                if bytes.len() < 8192 {
                    return Err(Error::Format("truncated region header"));
                }
                recognized = true;
                for i in 0..1024 {
                    let loc = be32(bytes, 4 * i);
                    if loc == 0 {
                        continue;
                    }
                    let (offset, count) = (loc >> 8, loc & 255);
                    if offset < 2 || count == 0 || offset + count > bytes.len() / 4096 {
                        return Err(Error::Format("invalid region sector range"));
                    }
                    result
                        .chunks
                        .entry(dim)
                        .or_default()
                        .insert((rx + (i % 32) as i32, rz + (i / 32) as i32));
                }
            }
            _ => {}
        }
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|p| p[0].1 > p[1].0) {
        return Err(Error::Format("overlapping files"));
    }
    if !recognized {
        return Err(Error::Format("no Minecraft metadata or regions"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdb_signed_positions_pointers_and_backup() {
        let mut bytes = Vec::new();
        for v in [
            2u32,
            1,
            0,
            16,
            1,
            128,
            0,
            (2 << 28) | (0x3fff << 14) | 0x2000,
            0,
            0,
            0,
        ] {
            bytes.extend(v.to_le_bytes());
        }
        assert!(cdb(&bytes[..43]).is_err());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("db/cdb")).unwrap();
        fs::write(root.join("db/cdb/newindex.cdb"), [255; 32]).unwrap();
        fs::write(root.join("db/cdb/index.cdb"), bytes).unwrap();
        let level = BedrockLevelDat {
            storage_version: 4,
            nbt: Nbt {
                name: String::new(),
                tag: Tag::Compound(vec![("LevelName".into(), Tag::String("Test".into()))]),
            },
        };
        fs::write(root.join("level.dat"), level.serialize().unwrap()).unwrap();
        let info = inspect(root).unwrap();
        assert_eq!(info.name(), "Test");
        assert!(info.chunks[&2].contains(&(-8192, -1)));
        assert_eq!(info.notes.len(), 2);
        assert!(crate::detect(root).is_err());
    }

    #[test]
    fn wii_u_compressed_region_and_bounds() {
        let mut data = vec![0; 12 + 12288 + 144];
        let table = 12 + 12288;
        data[..4].copy_from_slice(&(table as u32).to_be_bytes());
        data[7] = 1;
        data[11] = 11;
        data[14] = 2;
        data[15] = 1;
        for (i, unit) in "DIM-1/r.-1.0.mcr".encode_utf16().enumerate() {
            data[table + 2 * i..table + 2 * i + 2].copy_from_slice(&unit.to_be_bytes());
        }
        data[table + 128..table + 132].copy_from_slice(&12288u32.to_be_bytes());
        data[table + 135] = 12;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("savegame.wii");
        let mut buf = (data.len() as u64).to_be_bytes().to_vec();
        buf.extend(Container::Zlib.encode(&data));
        fs::write(&file, buf).unwrap();
        assert!(inspect(&file).unwrap().chunks[&1].contains(&(-32, 0)));
        data[table + 132] = 0xff;
        assert!(legacy_index(&data).is_err());
    }
}
