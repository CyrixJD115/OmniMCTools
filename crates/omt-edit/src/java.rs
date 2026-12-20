//! Java edits: chunks are patched inside their region file (sections'
//! `block_states` palette + packed data; every other chunk copied
//! sector-verbatim), block entities at changed positions dropped, and the
//! chunk flagged `isLightOn = 0` so the game recomputes its light.
//! Current (1.18+) chunk layout only.

use std::collections::BTreeMap;
use std::path::Path;

use omt_java::JavaWorld;
use omt_java::region::{RegionFile, RegionPatches};
use omt_nbt::{ByteOrder, Tag};
use omt_world::BlockState;
use omt_world::packing::{java_block_bits, pack_java_indices, unpack_java_indices};

use crate::{Block, EditError, Op, Report, Result, Sel, Undo, Volume, VolumeBuilder};

fn corrupt(e: impl std::fmt::Display) -> EditError {
    EditError::Corrupt(e.to_string())
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("omt-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Decode strictly before editing. Silently dropping a palette entry
/// shifts every subsequent block ID, even outside the selection.
fn section_blocks(sec: &Tag) -> Result<(Vec<BlockState>, Vec<u16>)> {
    let Some(bs) = sec.get("block_states") else {
        // Light-only sections are valid.
        return Ok((vec![Block::air().state], vec![0; 4096]));
    };
    let entries = bs.get("palette").and_then(Tag::as_list)
        .filter(|l| (1..=4096).contains(&l.len())).ok_or_else(|| corrupt("invalid block palette"))?;
    let palette = entries.iter().map(omt_java::store::java_palette_entry)
        .collect::<Option<Vec<_>>>().ok_or_else(|| corrupt("unknown block palette entry"))?;
    let idx = if palette.len() == 1 {
        vec![0; 4096]
    } else {
        let Some(Tag::LongArray(data)) = bs.get("data") else {
            return Err(corrupt("missing packed block data"));
        };
        if data.len() != 4096usize.div_ceil(64 / java_block_bits(palette.len()) as usize) {
            return Err(corrupt("incorrect packed block data length"));
        }
        let values = unpack_java_indices(data, palette.len());
        if values.iter().any(|&i| i as usize >= palette.len()) {
            return Err(corrupt("block index outside palette"));
        }
        values
    };
    Ok((palette, idx))
}

fn set_section_blocks(sec: &mut Tag, palette: &[BlockState], idx: &[u16], version: u32) {
    // Compact unused entries.
    let mut used = vec![false; palette.len()];
    for &i in idx {
        used[i as usize] = true;
    }
    let mut remap = vec![0u16; palette.len()];
    let mut pal = Vec::new();
    for (i, u) in used.iter().enumerate() {
        if *u {
            remap[i] = pal.len() as u16;
            pal.push(palette[i].clone());
        }
    }
    let mut f = vec![("palette".to_string(), omt_java::store::java_palette(&pal, version))];
    if pal.len() > 1 {
        let idx: Vec<u16> = idx.iter().map(|&i| remap[i as usize]).collect();
        f.push(("data".to_string(), Tag::LongArray(pack_java_indices(&idx, pal.len()))));
    }
    sec.insert("block_states", Tag::Compound(f));
}

fn sections_mut(chunk: &mut Tag) -> Result<&mut Vec<Tag>> {
    match chunk.get_mut("sections") {
        Some(Tag::List(l)) => Ok(l),
        _ => Err(EditError::Corrupt("chunk has no sections list (pre-1.18 layout?)".into())),
    }
}

fn section_y(s: &Tag) -> Option<i32> {
    s.get("Y").and_then(Tag::as_i64).and_then(|v| i8::try_from(v).ok()).map(i32::from)
}

/// Edit one chunk compound. Returns (blocks changed, block entities removed).
pub fn edit_chunk(chunk: &mut Tag, cx: i32, cz: i32, sel: Sel, op: &Op) -> Result<(u64, usize)> {
    sel.validate()?;
    let air = Block::air();
    let (x0, x1) = (sel.min[0].max(cx * 16), sel.max[0].min(cx * 16 + 15));
    let (z0, z1) = (sel.min[2].max(cz * 16), sel.max[2].min(cz * 16 + 15));
    let mut changed = crate::Changed::new(cx, cz, sel);
    let mut columns = [false; 256];
    let version = chunk.get("DataVersion").and_then(Tag::as_i64).unwrap_or(0) as u32;
    let mut total = 0u64;
    let sections = sections_mut(chunk)?;
    let mut seen = [false; 256];
    for section in sections.iter() {
        let y = section_y(section).ok_or_else(|| corrupt("invalid section Y"))?;
        if std::mem::replace(&mut seen[(y + 128) as usize], true) {
            return Err(corrupt("duplicate section Y"));
        }
    }
    for sy in sel.min[1].div_euclid(16)..=sel.max[1].div_euclid(16) {
        let pos = sections.iter().position(|s| section_y(s) == Some(sy));
        let (mut palette, mut idx) = match pos {
            Some(p) => section_blocks(&sections[p])?,
            None => (vec![air.state.clone()], vec![0; 4096]),
        };
        let mut decided = vec![None; palette.len()];
        let mut n = 0u64;
        let (y0, y1) = (sel.min[1].max(sy * 16), sel.max[1].min(sy * 16 + 15));
        for y in y0..=y1 {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let i = ((y - sy * 16) * 256 + (z - cz * 16) * 16 + (x - cx * 16)) as usize;
                    if !op.includes(x, y, z) {
                        continue;
                    }
                    let cur = idx[i];
                    let resolve = |b: Option<&Block>, palette: &mut Vec<BlockState>| {
                        b.map(|b| match palette.iter().position(|s| *s == b.state) {
                            Some(p) => p as u16,
                            None => {
                                palette.push(b.state.clone());
                                (palette.len() - 1) as u16
                            }
                        })
                    };
                    let new = if matches!(op, Op::Paste { .. }) {
                        let b = op.decide(x, y, z, &palette[cur as usize], &air);
                        resolve(b, &mut palette)
                    } else {
                        *decided[cur as usize].get_or_insert_with(|| {
                            let b = op.decide(x, y, z, &palette[cur as usize], &air);
                            resolve(b, &mut palette)
                        })
                    };
                    if let Some(p) = new
                        && p != cur
                    {
                        idx[i] = p;
                        n += 1;
                        if palette[cur as usize].name != palette[p as usize].name {
                            changed.insert(x, y, z);
                        }
                        columns[i % 256] = true;
                    }
                }
            }
        }
        if n == 0 {
            continue;
        }
        total += n;
        match pos {
            Some(p) => set_section_blocks(&mut sections[p], &palette, &idx, version),
            None => {
                // New section: biomes copied from the nearest section.
                let biomes = sections
                    .iter()
                    .filter_map(|s| Some(((section_y(s)? - sy).abs(), s.get("biomes")?.clone())))
                    .min_by_key(|(d, _)| *d)
                    .map(|(_, b)| b)
                    .unwrap_or_else(|| Tag::Compound(vec![("palette".into(), Tag::List(vec![Tag::String("minecraft:plains".into())]))]));
                let mut sec = Tag::Compound(vec![("Y".into(), Tag::Byte(sy as i8)), ("biomes".into(), biomes)]);
                set_section_blocks(&mut sec, &palette, &idx, version);
                sections.push(sec);
                sections.sort_by_key(|s| section_y(s).unwrap_or(i32::MIN));
            }
        }
    }
    if total == 0 {
        return Ok((0, 0));
    }
    update_surface(chunk, &columns)?;
    let mut removed = 0;
    if let Some(Tag::List(bes)) = chunk.get_mut("block_entities") {
        let before = bes.len();
        bes.retain(|t| {
            let g = |k: &str| t.get(k).and_then(Tag::as_i64).map(|v| v as i32);
            !matches!((g("x"), g("y"), g("z")), (Some(x), Some(y), Some(z)) if changed.contains((x, y, z)))
        });
        removed = before - bes.len();
    }
    chunk.insert("isLightOn", Tag::Byte(0));
    Ok((total, removed))
}

/// WORLD_SURFACE is the first free cell over the highest non-air block.
/// Update only edited columns. Keep the collision-dependent maps verbatim
/// until the registry has collision rules for modded blocks.
fn update_surface(chunk: &mut Tag, columns: &[bool; 256]) -> Result<()> {
    use omt_world::packing::{pack_java_heightmap, unpack_java_heightmap};
    let Some(Tag::LongArray(old)) = chunk.get("Heightmaps").and_then(|h| h.get("WORLD_SURFACE")) else {
        return Ok(());
    };
    let Some(bottom) = chunk.get("yPos").and_then(Tag::as_i64).and_then(|v| i8::try_from(v).ok()) else {
        return Ok(());
    };
    if old.len() != 37 {
        // Non-standard height limits may use a different bit width.
        return Ok(());
    }
    let mut heights = unpack_java_heightmap(old);
    let mut pending: Vec<_> = (0..256).filter(|&i| columns[i]).collect();
    for &i in &pending {
        heights[i] = 0;
    }
    let sections = sections_mut(chunk)?;
    let mut order: Vec<_> = sections.iter().filter_map(|s| Some((section_y(s)?, s))).collect();
    order.sort_unstable_by_key(|(sy, _)| -sy);
    for (sy, section) in order {
        if pending.is_empty() || sy < bottom as i32 {
            break;
        }
        let (palette, idx) = section_blocks(section)?;
        let air: Vec<_> = palette.iter().map(crate::is_air).collect();
        if air.iter().all(|&v| v) {
            continue;
        }
        pending.retain(|&i| {
            let top = (0..16).rev().find(|&y| !air[idx[(y << 8) + i] as usize]);
            if let Some(y) = top {
                heights[i] = ((sy - bottom as i32) * 16 + y as i32 + 1) as u16;
                false
            } else {
                true
            }
        });
    }
    if heights.iter().any(|&h| h >= 512) {
        return Err(corrupt("surface outside the 9-bit heightmap range"));
    }
    if let Some(maps) = chunk.get_mut("Heightmaps") {
        maps.insert("WORLD_SURFACE", Tag::LongArray(pack_java_heightmap(&heights)));
    }
    Ok(())
}

fn by_region(sel: Sel) -> BTreeMap<(i32, i32), Vec<(i32, i32)>> {
    let mut m: BTreeMap<(i32, i32), Vec<(i32, i32)>> = BTreeMap::new();
    for (cx, cz) in sel.chunks() {
        m.entry((cx.div_euclid(32), cz.div_euclid(32))).or_default().push((cx, cz));
    }
    m
}

pub fn apply(w: &JavaWorld, dim: u8, sel: Sel, op: &Op, cancel: &(dyn Fn() -> bool + Sync)) -> Result<(Report, Undo)> {
    for_chunks(w, dim, sel, false, cancel, &mut |t, cx, cz| edit_chunk(t, cx, cz, sel, op))
}

/// Per-chunk edit: (chunk compound, cx, cz) → (blocks changed, block
/// entities removed).
pub(crate) type ChunkEdit<'a> = dyn FnMut(&mut Tag, i32, i32) -> Result<(u64, usize)> + 'a;

/// Run `edit` on every existing chunk the box touches, region by region
/// (each touched region rewritten once, atomically; previous bytes kept
/// for undo). `edit` returns (blocks changed, block entities removed).
pub(crate) fn for_chunks(
    w: &JavaWorld,
    dim: u8,
    sel: Sel,
    entities: bool,
    cancel: &(dyn Fn() -> bool + Sync),
    edit: &mut ChunkEdit<'_>,
) -> Result<(Report, Undo)> {
    let mut report = Report::default();
    crate::check_dimension(dim)?;
    sel.validate()?;
    let ((), undo) = crate::history::reversible(|undo| {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
    for ((rx, rz), chunks) in by_region(sel) {
        if cancel() {
            return Err(EditError::Cancelled);
        }
        let path = if entities {
            match w.entity_dimension_dir(dim) {
                Some(d) => d.join(format!("r.{rx}.{rz}.mca")),
                None => {
                    report.missing_chunks += chunks.len();
                    continue;
                }
            }
        } else {
            w.region_path(dim, rx, rz)
        };
        let orig = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                report.missing_chunks += chunks.len();
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let region = RegionFile::from_bytes(&path, &orig).map_err(corrupt)?;
        let mut patches = RegionPatches::default();
        for (cx, cz) in chunks {
            if cancel() {
                return Err(EditError::Cancelled);
            }
            if !region.contains(cx, cz) {
                report.missing_chunks += 1;
                continue;
            }
            let mut nbt = region.read_chunk(&orig, cx, cz).map_err(corrupt)?;
            let (n, be) = edit(&mut nbt.tag, cx, cz)?;
            if n > 0 {
                let raw = omt_nbt::write(&nbt, ByteOrder::Big).map_err(corrupt)?;
                patches.insert(cx, cz, &raw).map_err(corrupt)?;
                report.changed += n;
                report.chunks += 1;
                report.block_entities_removed += be;
            }
        }
        if !patches.is_empty() {
            let bytes = region.with_patches(&orig, patches, now).map_err(corrupt)?;
            write_atomic(&path, &bytes)?;
            undo.push((path, orig));
        }
    }
    Ok(())
    })?;
    Ok((report, Undo::Java(undo)))
}

pub fn read(w: &JavaWorld, dim: u8, sel: Sel, cancel: &(dyn Fn() -> bool + Sync)) -> Result<Volume> {
    crate::check_dimension(dim)?;
    sel.check_copy()?;
    let mut vb = VolumeBuilder::new(sel.size());
    for (cx, cz) in sel.chunks() {
        if cancel() {
            return Err(EditError::Cancelled);
        }
        let Some(nbt) = w.read_chunk_nbt(dim, cx, cz)? else {
            vb.missing(sel, cx, cz);
            continue;
        };
        let Some(Tag::List(sections)) = nbt.tag.get("sections") else { return Err(corrupt("copy requires a Java 1.18+ world")) };
        let (x0, x1) = (sel.min[0].max(cx * 16), sel.max[0].min(cx * 16 + 15));
        let (z0, z1) = (sel.min[2].max(cz * 16), sel.max[2].min(cz * 16 + 15));
        for sec in sections {
            let sy = section_y(sec).ok_or_else(|| corrupt("invalid section Y"))?;
            let (y0, y1) = (sel.min[1].max(sy * 16), sel.max[1].min(sy * 16 + 15));
            if y0 > y1 {
                continue;
            }
            let (palette, idx) = section_blocks(sec)?;
            let ids: Vec<u32> = palette.iter().map(|s| vb.id(&Block { state: s.clone(), bedrock_raw: None })).collect();
            for y in y0..=y1 {
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        let i = ((y - sy * 16) * 256 + (z - cz * 16) * 16 + (x - cx * 16)) as usize;
                        vb.set(x - sel.min[0], y - sel.min[1], z - sel.min[2], ids[idx[i] as usize]);
                    }
                }
            }
        }
    }
    Ok(vb.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk() -> Tag {
        let pal = omt_java::store::java_palette(&[Block::air().state, Block::named("stone").state], 3953);
        let sec0 = Tag::Compound(vec![
            ("Y".into(), Tag::Byte(4)),
            ("block_states".into(), Tag::Compound(vec![("palette".into(), pal), ("data".into(), Tag::LongArray(vec![0; 256]))])),
            ("biomes".into(), Tag::Compound(vec![("palette".into(), Tag::List(vec![Tag::String("minecraft:forest".into())]))])),
        ]);
        // Palette [air, stone] with all air (index 0).
        let be = Tag::Compound(vec![("id".into(), Tag::String("minecraft:chest".into())), ("x".into(), Tag::Int(3)), ("y".into(), Tag::Int(70)), ("z".into(), Tag::Int(3))]);
        Tag::Compound(vec![("sections".into(), Tag::List(vec![sec0])), ("block_entities".into(), Tag::List(vec![be])), ("isLightOn".into(), Tag::Byte(1))])
    }

    #[test]
    fn shapes_cross_sections_and_update_only_touched_surface_columns() {
        use omt_world::packing::{pack_java_heightmap, unpack_java_heightmap};
        let mut c = chunk();
        c.insert("DataVersion", Tag::Int(5023));
        c.insert("yPos", Tag::Int(-4));
        c.insert("Heightmaps", Tag::Compound(vec![("WORLD_SURFACE".into(), Tag::LongArray(pack_java_heightmap(&[10; 256])))]));
        let bounds = Sel::new([1, 77, 1], [5, 81, 5]);
        let op = Op::Build { shape: crate::Shape::Walls, bounds, to: Block::named("tuff"), only_air: false };
        assert_eq!(edit_chunk(&mut c, 0, 0, bounds, &op).unwrap().0, 80);
        let get = |c: &Tag| {
            let Some(Tag::LongArray(data)) = c.get("Heightmaps").unwrap().get("WORLD_SURFACE") else { panic!() };
            unpack_java_heightmap(data)
        };
        assert_eq!(get(&c)[17], 81 + 64 + 1);
        assert_eq!(get(&c)[34], 10);
        let sec = &c.get("sections").unwrap().as_list().unwrap()[0];
        let pal = sec.get("block_states").unwrap().get("palette").unwrap().as_list().unwrap();
        assert!(pal.iter().all(|t| matches!(t, Tag::String(_))));
        assert_eq!(edit_chunk(&mut c, 0, 0, bounds, &Op::Clear).unwrap().0, 80);
        assert_eq!(get(&c)[17], 0);
    }

    #[test]
    fn corrupt_block_index_is_rejected_before_editing() {
        let mut c = chunk();
        let sec = &mut sections_mut(&mut c).unwrap()[0];
        sec.get_mut("block_states").unwrap().insert("data", Tag::LongArray(vec![15; 256]));
        let old = c.clone();
        assert!(edit_chunk(&mut c, 0, 0, Sel::new([0, 64, 0], [0, 64, 0]), &Op::Clear).is_err());
        assert_eq!(c, old);
    }

    #[test]
    fn fill_patches_sections_and_creates_new_ones() {
        let mut c = chunk();
        let op = Op::Fill { to: Block::named("gold_block"), only_air: false };
        // Box crosses section 4 (y 64..79) into 5 (80..95, absent).
        let (n, be) = edit_chunk(&mut c, 0, 0, Sel::new([0, 70, 0], [3, 81, 3]), &op).unwrap();
        assert_eq!(n, 4 * 12 * 4);
        assert_eq!(be, 1, "chest at (3,70,3) removed");
        assert_eq!(c.get("isLightOn"), Some(&Tag::Byte(0)));
        let secs = c.get("sections").and_then(Tag::as_list).unwrap();
        assert_eq!(secs.len(), 2);
        assert_eq!(section_y(&secs[1]), Some(5));
        assert_eq!(secs[1].get("biomes").and_then(|b| b.get("palette")).and_then(Tag::as_list).unwrap()[0], Tag::String("minecraft:forest".into()), "biomes copied");
        let (pal, idx) = section_blocks(&secs[0]).unwrap();
        let at = |x: usize, y: usize, z: usize| &pal[idx[y * 256 + z * 16 + x] as usize].name;
        assert_eq!(at(0, 6, 0), "minecraft:gold_block");
        assert_eq!(at(4, 6, 0), "minecraft:air", "outside the box");
        assert!(!pal.iter().any(|s| s.name == "minecraft:stone"), "unused entries compacted");
        // Clear it again: back to air.
        let (n2, _) = edit_chunk(&mut c, 0, 0, Sel::new([0, 70, 0], [3, 81, 3]), &Op::Clear).unwrap();
        assert_eq!(n2, n);
        let secs = c.get("sections").and_then(Tag::as_list).unwrap();
        let (pal, _) = section_blocks(&secs[0]).unwrap();
        assert_eq!(pal.len(), 1);
    }
}
