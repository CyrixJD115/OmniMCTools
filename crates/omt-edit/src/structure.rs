//! Structure files: Bedrock `.mcstructure` (uncompressed little-endian
//! NBT; `block_indices` nested x → y → z with z fastest, a second layer of
//! −1 for "no waterlog block", palette `default.block_palette`) and Java
//! structure `.nbt` (gzip big-endian; `palette` + `blocks[{pos,state}]`).
//! Import produces a [`Volume`] to paste with [`crate::Op::Paste`].

use omt_nbt::{ByteOrder, Container, Nbt, Tag, TagId};
use omt_world::{BlockState, Edition};

use crate::{Block, EditError, Result, Volume, VolumeBuilder};

fn ints(v: &[i32]) -> Tag {
    Tag::List(v.iter().map(|&i| Tag::Int(i)).collect())
}

fn corrupt(e: impl std::fmt::Display) -> EditError {
    EditError::Corrupt(e.to_string())
}

// Stream the repeated, fixed-width block records straight into the
// serialized compound. Reserving millions of Tag trees for these lists
// consumes several hundred bytes per block in Java structures.
fn reserve_records(raw: &mut Vec<u8>, bytes: usize) -> Result<()> {
    // Match Container::decode's decompressed input budget.
    if raw.len().saturating_add(bytes) > 256 << 20 {
        return Err(EditError::Other("structure exceeds 256 MiB uncompressed. Split the selection.".into()));
    }
    raw.try_reserve_exact(bytes).map_err(|e| EditError::Other(e.to_string()))
}

/// Bedrock `.mcstructure` bytes. `version` = block data version for
/// palette entries without their own NBT.
pub fn to_mcstructure(vol: &Volume, origin: [i32; 3], version: Option<i32>) -> Result<Vec<u8>> {
    vol.validate()?;
    let [sx, sy, sz] = vol.size;
    let n = vol.idx.len();
    let palette: Vec<Tag> = vol.palette.iter().map(|b| crate::bedrock::raw_entry_pub(b, version)).collect();
    let structure = Tag::Compound(vec![
        ("entities".into(), Tag::List(Vec::new())),
        (
            "palette".into(),
            Tag::Compound(vec![("default".into(), Tag::Compound(vec![("block_palette".into(), Tag::List(palette)), ("block_position_data".into(), Tag::Compound(Vec::new()))]))]),
        ),
    ]);
    let root = Tag::Compound(vec![
        ("format_version".into(), Tag::Int(1)),
        ("size".into(), ints(&vol.size)),
        ("structure_world_origin".into(), ints(&origin)),
        ("structure".into(), structure),
    ]);
    let mut raw = omt_nbt::write(&Nbt { name: String::new(), tag: root }, ByteOrder::Little).map_err(corrupt)?;
    // Reopen the root and the final "structure" compound. Write
    // block_indices as list<list<int>>, including the empty fluid layer.
    raw.truncate(raw.len() - 2);
    reserve_records(&mut raw, 33 + 8 * n)?;
    raw.push(TagId::List.id());
    raw.extend_from_slice(&13u16.to_le_bytes());
    raw.extend_from_slice(b"block_indices");
    raw.push(TagId::List.id());
    raw.extend_from_slice(&2u32.to_le_bytes());
    raw.push(TagId::Int.id());
    raw.extend_from_slice(&(n as u32).to_le_bytes());
    for x in 0..sx {
        for y in 0..sy {
            for z in 0..sz {
                let block = vol.idx[((y * sz + z) * sx + x) as usize];
                raw.extend_from_slice(&block.to_le_bytes()); // SKIP encodes -1
            }
        }
    }
    raw.push(TagId::Int.id());
    raw.extend_from_slice(&(n as u32).to_le_bytes());
    raw.resize(raw.len() + 4 * n, 0xff);
    raw.extend_from_slice(&[0, 0]);
    Ok(raw)
}

/// Java structure `.nbt` bytes (gzip).
pub fn to_java_structure(vol: &Volume, data_version: i32) -> Result<Vec<u8>> {
    vol.validate()?;
    let [sx, sy, sz] = vol.size;
    let palette: Vec<Tag> = vol
        .palette
        .iter()
        .map(|b| {
            let mut f = vec![("Name".to_string(), Tag::String(b.state.name.clone()))];
            if !b.state.properties.is_empty() {
                f.push(("Properties".into(), Tag::Compound(b.state.properties.iter().map(|(k, v)| (k.clone(), Tag::String(v.clone()))).collect())));
            }
            Tag::Compound(f)
        })
        .collect();
    let count = vol.idx.iter().filter(|&&i| i != Volume::SKIP).count();
    let root = Tag::Compound(vec![
        ("DataVersion".into(), Tag::Int(data_version)),
        ("size".into(), ints(&vol.size)),
        ("palette".into(), Tag::List(palette)),
        ("entities".into(), Tag::List(Vec::new())),
    ]);
    let mut raw = omt_nbt::write(&Nbt { name: String::new(), tag: root }, ByteOrder::Big).map_err(corrupt)?;
    raw.pop(); // reopen root
    reserve_records(&mut raw, 15 + count * 36)?;
    raw.push(TagId::List.id());
    raw.extend_from_slice(&6u16.to_be_bytes());
    raw.extend_from_slice(b"blocks");
    raw.push(TagId::Compound.id());
    raw.extend_from_slice(&(count as u32).to_be_bytes());
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                let state = vol.idx[((y * sz + z) * sx + x) as usize];
                if state == Volume::SKIP {
                    continue;
                }
                raw.push(TagId::List.id());
                raw.extend_from_slice(&3u16.to_be_bytes());
                raw.extend_from_slice(b"pos");
                raw.push(TagId::Int.id());
                raw.extend_from_slice(&3u32.to_be_bytes());
                for c in [x, y, z] {
                    raw.extend_from_slice(&c.to_be_bytes());
                }
                raw.push(TagId::Int.id());
                raw.extend_from_slice(&5u16.to_be_bytes());
                raw.extend_from_slice(b"state");
                raw.extend_from_slice(&state.to_be_bytes());
                raw.push(0);
            }
        }
    }
    raw.push(0);
    Ok(Container::Gzip.encode(&raw))
}

fn size_of(t: &Tag) -> Option<[i32; 3]> {
    let l = t.get("size")?.as_list()?;
    if l.len() != 3 { return None; }
    let g = |i: usize| i32::try_from(l.get(i)?.as_i64()?).ok();
    let s = [g(0)?, g(1)?, g(2)?];
    (s.iter().all(|&v| (1..=4096).contains(&v)) && (s[0] as i64 * s[1] as i64 * s[2] as i64) <= 64 << 20).then_some(s)
}

fn props_of(t: Option<&Tag>) -> Vec<(String, String)> {
    t.and_then(Tag::as_compound)
        .map(|c| {
            c.iter()
                .map(|(k, v)| {
                    let s = match v {
                        Tag::String(s) => s.clone(),
                        other => omt_nbt::snbt::to_snbt(other),
                    };
                    (k.clone(), s)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Read a primary block layer without translating the source edition.
pub fn import(bytes: &[u8]) -> Result<Volume> {
    decode(bytes).map(|(v, _)| v)
}

fn decode(bytes: &[u8]) -> Result<(Volume, Edition)> {
    let (raw, container) = Container::decode(bytes).map_err(corrupt)?;
    if container == Container::Raw
        && let Ok(n) = omt_nbt::read(&raw, ByteOrder::Little)
        && n.tag.get("structure").is_some()
    {
        return from_mcstructure(&n.tag).map(|v| (v, Edition::Bedrock));
    }
    let n = omt_nbt::read(&raw, ByteOrder::Big).map_err(corrupt)?;
    from_java_structure(&n.tag).map(|v| (v, Edition::Java))
}

/// Translate a structure through the converter's registry. A clipboard
/// has no loss ledger, so stop on any reported coercion or dropped state.
pub fn import_for(bytes: &[u8], target: Edition) -> Result<Volume> {
    let (mut volume, source) = decode(bytes)?;
    if source != target {
        translate(&mut volume, source)?;
    }
    Ok(volume)
}

/// Map the primary palette to the other edition, retaining all cell indices.
/// On failure the caller's palette is unchanged.
pub fn translate(volume: &mut Volume, source: Edition) -> Result<()> {
    let rules = omt_convert::RegistryRules::embedded();
    let reverse = (source == Edition::Bedrock).then(|| rules.reverse());
    let mut reported = std::collections::BTreeSet::new();
    let mut report = omt_convert::ConversionReport::new();
    let mut palette = Vec::with_capacity(volume.palette.len());
    for block in &volume.palette {
        let mapped = match &reverse {
            Some(r) => r.map_block(&block.state, &mut reported, &mut report),
            None => rules.map_block(&block.state, &mut reported, &mut report),
        };
        if !report.is_clean() || mapped.states_dropped {
            let state = omt_convert::state_key(&block.state.name, &block.state.properties);
            return Err(EditError::Other(format!("no exact mapping for {state}. Use the original edition to keep its properties.")));
        }
        palette.push(Block { state: mapped.state, bedrock_raw: None });
    }
    volume.palette = palette;
    Ok(())
}

fn import_palette(pal: &[Tag], vb: &mut VolumeBuilder, bedrock: bool) -> Result<Vec<u32>> {
    let (id_key, prop_key) = if bedrock { ("name", "states") } else { ("Name", "Properties") };
    pal.iter().map(|e| {
        let name = e.get(id_key).and_then(Tag::as_str).filter(|n| !n.is_empty())
            .ok_or_else(|| corrupt("missing block name"))?.to_string();
        if name == "minecraft:structure_void" {
            return Ok(Volume::SKIP);
        }
        if e.get(prop_key).is_some_and(|t| t.as_compound().is_none()) {
            return Err(corrupt("invalid block state properties"));
        }
        Ok(vb.id(&Block {
            state: BlockState { name, properties: props_of(e.get(prop_key)) },
            bedrock_raw: bedrock.then(|| e.clone()),
        }))
    }).collect()
}

fn from_mcstructure(t: &Tag) -> Result<Volume> {
    let size = size_of(t).ok_or_else(|| EditError::Corrupt("bad structure size".into()))?;
    let st = t.get("structure").ok_or_else(|| EditError::Corrupt("no structure".into()))?;
    let pal = st.get("palette").and_then(|p| p.get("default")).and_then(|d| d.get("block_palette")).and_then(Tag::as_list).ok_or_else(|| EditError::Corrupt("no palette".into()))?;
    let layers = st.get("block_indices").and_then(Tag::as_list).ok_or_else(|| EditError::Corrupt("no block_indices".into()))?;
    let primary = layers.first().and_then(Tag::as_list).ok_or_else(|| EditError::Corrupt("empty block_indices".into()))?;
    if primary.len() != size.iter().map(|&s| s as usize).product::<usize>() {
        return Err(corrupt("block_indices length differs from structure volume"));
    }
    let mut vb = VolumeBuilder::new(size);
    let ids = import_palette(pal, &mut vb, true)?;
    let [sx, sy, sz] = size;
    let mut i = 0;
    for x in 0..sx {
        for y in 0..sy {
            for z in 0..sz {
                let id = match primary[i] {
                    Tag::Int(-1) => Volume::SKIP,
                    Tag::Int(v) if v >= 0 => *ids.get(v as usize).ok_or_else(|| corrupt("invalid structure palette index"))?,
                    _ => return Err(corrupt("invalid structure block index")),
                };
                vb.set(x, y, z, id);
                i += 1;
            }
        }
    }
    Ok(vb.finish())
}

fn from_java_structure(t: &Tag) -> Result<Volume> {
    let size = size_of(t).ok_or_else(|| EditError::Corrupt("bad structure size".into()))?;
    let pal = t.get("palette").and_then(Tag::as_list).ok_or_else(|| EditError::Corrupt("no palette".into()))?;
    let blocks = t.get("blocks").and_then(Tag::as_list).ok_or_else(|| corrupt("missing blocks list"))?;
    let mut vb = VolumeBuilder::new(size);
    vb.vol.idx.fill(Volume::SKIP);
    let ids = import_palette(pal, &mut vb, false)?;
    for b in blocks {
        let p = b.get("pos").and_then(Tag::as_list).filter(|v| v.len() == 3).ok_or_else(|| corrupt("missing block position"))?;
        let coord = |i: usize| match p[i] {
            Tag::Int(v) if (0..size[i]).contains(&v) => Ok(v),
            _ => Err(corrupt("block position outside structure")),
        };
        let Some(Tag::Int(s)) = b.get("state") else { return Err(corrupt("missing block state")) };
        let id = *ids.get(*s as usize).ok_or_else(|| corrupt("invalid structure palette index"))?;
        vb.set(coord(0)?, coord(1)?, coord(2)?, id);
    }
    Ok(vb.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Volume {
        let mut vb = VolumeBuilder::new([3, 2, 4]);
        let stone = vb.id(&Block::named("stone"));
        let log = vb.id(&Block { state: BlockState { name: "minecraft:oak_log".into(), properties: vec![("axis".into(), "y".into())] }, bedrock_raw: None });
        vb.set(0, 0, 0, stone);
        vb.set(2, 1, 3, log);
        vb.finish()
    }

    #[test]
    fn sparse_formats_preserve_explicit_air_and_unset_cells() {
        let mut v = sample();
        v.idx[1] = Volume::SKIP;
        for bytes in [to_mcstructure(&v, [0; 3], None).unwrap(), to_java_structure(&v, 4671).unwrap()] {
            let back = import(&bytes).unwrap();
            assert_eq!(back.at(1, 0, 0), None);
            assert!(back.at(2, 0, 0).unwrap().is_air());
            let paste = crate::Op::Paste { vol: std::sync::Arc::new(back), origin: [0; 3], skip_air: false };
            let old = Block::named("stone");
            assert!(paste.decide(1, 0, 0, &old.state, &Block::air()).is_none());
            assert!(paste.decide(2, 0, 0, &old.state, &Block::air()).unwrap().is_air());
        }
    }

    #[test]
    fn across_editions_maps_axis_or_rejects_loss() {
        let v = sample();
        let bytes = to_java_structure(&v, 4671).unwrap();
        let bed = import_for(&bytes, Edition::Bedrock).unwrap();
        assert!(bed.at(2, 1, 3).unwrap().state.properties.iter().any(|(k, v)| k == "pillar_axis" && v == "y"));
        let mut unknown = sample();
        unknown.palette[2].state.name = "mod:my_log".into();
        let old = unknown.clone();
        assert!(translate(&mut unknown, Edition::Java).is_err());
        assert_eq!(unknown, old);
    }

    #[test]
    fn bad_structure_indices_and_coordinates_are_errors() {
        let mut v = sample();
        v.idx[0] = 900;
        assert!(to_java_structure(&v, 4671).is_err());
        assert!(to_mcstructure(&v, [0; 3], None).is_err());
        let bytes = to_mcstructure(&sample(), [0; 3], None).unwrap();
        let mut n = omt_nbt::read(&bytes, ByteOrder::Little).unwrap();
        n.tag.insert("size", ints(&[1, 1, 1]));
        assert!(from_mcstructure(&n.tag).is_err());
        let bytes = Container::decode(&to_java_structure(&sample(), 4671).unwrap()).unwrap().0;
        let mut n = omt_nbt::read(&bytes, ByteOrder::Big).unwrap();
        n.tag.insert("size", ints(&[1, 1, 1]));
        assert!(from_java_structure(&n.tag).is_err());
    }

    #[test]
    fn mcstructure_roundtrip_and_layout() {
        let v = sample();
        let bytes = to_mcstructure(&v, [10, 64, -5], Some(18_100_737)).unwrap();
        let n = omt_nbt::read(&bytes, ByteOrder::Little).unwrap();
        let idx = n.tag.get("structure").unwrap().get("block_indices").unwrap().as_list().unwrap()[0].as_list().unwrap().to_vec();
        // (x=2, y=1, z=3) is the last entry with z fastest.
        assert_eq!(idx.last(), Some(&Tag::Int(2)));
        let back = import(&bytes).unwrap();
        assert_eq!(back.size, [3, 2, 4]);
        assert_eq!(back.at(2, 1, 3).unwrap().state.name, "minecraft:oak_log");
        assert_eq!(back.at(0, 0, 0).unwrap().state.name, "minecraft:stone");
        assert_eq!(back.at(1, 0, 0).unwrap().state.name, "minecraft:air");
    }

    #[test]
    fn java_structure_roundtrip() {
        let v = sample();
        let bytes = to_java_structure(&v, 4671).unwrap();
        assert_eq!(&bytes[..2], &[0x1f, 0x8b], "gzip");
        let back = import(&bytes).unwrap();
        assert_eq!(back.at(2, 1, 3).unwrap().state, BlockState { name: "minecraft:oak_log".into(), properties: vec![("axis".into(), "y".into())] });
        assert!(import(b"garbage").is_err());
    }
}
