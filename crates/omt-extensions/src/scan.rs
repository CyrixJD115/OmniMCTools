//! Shared Lua/native world scans. A visitor can stop as soon as it has
//! enough results. Only the current decoded chunk is retained.
use std::collections::BTreeMap;

use omt_plugin_abi::Rect;
use omt_world::Chunk;

use crate::runtime::{Shared, WorldHandle};

pub const MAX_RESULTS: usize = 20_000;

struct Progress<'a>(&'a Shared);

impl Drop for Progress<'_> {
    fn drop(&mut self) {
        self.0.set_progress(None);
    }
}

/// Use a direct range for local selections. For a world-scale selection,
/// stream the store's own index, filtering coordinates before reading data.
/// The visitor returns false to stop, or an error in its host's native type.
pub fn visit<E>(
    h: &WorldHandle,
    shared: &Shared,
    rect: Rect,
    what: &str,
    error: impl Fn(String) -> E,
    mut visit_chunk: impl FnMut(&Chunk) -> Result<bool, E>,
) -> Result<(), E> {
    let _progress = Progress(shared);
    if shared.cancelled() {
        return Err(error("cancelled".into()));
    }
    let (x0, x1) = ordered(rect.x0.div_euclid(16), rect.x1.div_euclid(16));
    let (z0, z1) = ordered(rect.z0.div_euclid(16), rect.z1.div_euclid(16));
    let area = i64::from(x1 - x0 + 1) * i64::from(z1 - z0 + 1);
    let (coords, total): (Box<dyn Iterator<Item = (i32, i32)> + '_>, _) = if area > 4096 {
        let it = h
            .store
            .iter_chunks(rect.dim)
            .map_err(|e| error(e.to_string()))?;
        let total = it.size_hint().1;
        (it, total)
    } else {
        let it = (z0..=z1).flat_map(|z| (x0..=x1).map(move |x| (x, z)));
        (Box::new(it), Some(area as usize))
    };
    for (i, (x, z)) in coords.enumerate() {
        if shared.cancelled() {
            return Err(error("cancelled".into()));
        }
        if i % 16 == 0 {
            let (text, fraction) = match total {
                Some(n) => (
                    format!("{what}: chunk {} / {n}", i + 1),
                    i as f32 / n.max(1) as f32,
                ),
                None => (format!("{what}: chunk {}", i + 1), 0.0),
            };
            shared.set_progress(Some((text, fraction)));
        }
        if !(x0..=x1).contains(&x) || !(z0..=z1).contains(&z) {
            continue;
        }
        if let Some(chunk) = h
            .store
            .read_chunk(rect.dim, x, z)
            .map_err(|e| error(e.to_string()))?
            && !visit_chunk(&chunk)?
        {
            break;
        }
    }
    Ok(())
}

fn ordered(a: i32, b: i32) -> (i32, i32) {
    (a.min(b), a.max(b))
}

pub fn check_fill(a: [i32; 3], b: [i32; 3]) -> Result<(), String> {
    // An inclusive box of signed block coordinates can have 2^96 blocks.
    let vol: u128 = (0..3)
        .map(|i| u128::from(a[i].abs_diff(b[i])) + 1)
        .product();
    if vol > 4_000_000 {
        return Err(format!(
            "fill: {vol} blocks is over the 4 000 000 limit — split the box"
        ));
    }
    Ok(())
}

fn non_air(name: &str) -> bool {
    !matches!(
        name,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

pub fn height(chunk: &Chunk, x: i32, z: i32) -> Option<i32> {
    let local = z.rem_euclid(16) as usize * 16 + x.rem_euclid(16) as usize;
    for (&slot, slice) in chunk.slices.iter().rev() {
        for y in (0..16).rev() {
            if let Some(index) = slice.indices.get(y * 256 + local)
                && slice
                    .palette
                    .get(*index as usize)
                    .is_some_and(|state| non_air(&state.name))
            {
                return Some(i32::from(slot) * 16 + y as i32);
            }
        }
    }
    None
}

/// Clip an inclusive world interval to a 16-wide chunk or section.
fn clip((min, max): (i32, i32), slot: i32) -> Option<(usize, usize)> {
    let base = i64::from(slot) * 16;
    let start = (i64::from(min) - base).max(0);
    let end = (i64::from(max) - base).min(15);
    (start <= end).then_some((start as usize, end as usize))
}

/// Count by block identifier, collapsing property variants and skipping
/// air. Count integer palette indices in the hot loop and merge names once
/// per section. Missing chunks and slices contribute nothing.
pub fn block_counts(
    h: &WorldHandle,
    shared: &Shared,
    dim: u8,
    a: [i32; 3],
    b: [i32; 3],
) -> Result<BTreeMap<String, u64>, String> {
    let rect = Rect {
        dim,
        x0: a[0],
        z0: a[2],
        x1: b[0],
        z1: b[2],
    };
    let mut result = BTreeMap::<String, u64>::new();
    visit(
        h,
        shared,
        rect,
        "counting blocks",
        std::convert::identity,
        |c| {
            let Some((x0, x1)) = clip(ordered(a[0], b[0]), c.x) else {
                return Ok(true);
            };
            let Some((z0, z1)) = clip(ordered(a[2], b[2]), c.z) else {
                return Ok(true);
            };
            for (&slot, slice) in &c.slices {
                let Some((y0, y1)) = clip(ordered(a[1], b[1]), i32::from(slot)) else {
                    continue;
                };
                let invalid = || {
                    format!(
                        "invalid block storage in chunk ({}, {}), section {slot}",
                        c.x, c.z
                    )
                };
                let mut counts = vec![0u32; slice.palette.len()];
                for y in y0..=y1 {
                    for z in z0..=z1 {
                        let row = (y << 8) | (z << 4);
                        for &index in slice.indices.get(row + x0..=row + x1).ok_or_else(invalid)? {
                            *counts.get_mut(index as usize).ok_or_else(invalid)? += 1;
                        }
                    }
                }
                for (state, count) in slice.palette.iter().zip(counts) {
                    if count == 0 || !non_air(&state.name) {
                        continue;
                    }
                    if let Some(n) = result.get_mut(&state.name) {
                        *n = n
                            .checked_add(u64::from(count))
                            .ok_or("block count overflow")?;
                    } else {
                        if result.len() >= MAX_RESULTS {
                            return Err(format!(
                                "more than {MAX_RESULTS} block IDs, split the box"
                            ));
                        }
                        result.insert(state.name.clone(), u64::from(count));
                    }
                }
            }
            Ok(true)
        },
    )?;
    Ok(result)
}

/// Script coordinates are arbitrary signed integers. Reject overflowing
/// section IDs before handing the local coordinates to the point readers.
pub fn block_at(chunk: &Chunk, x: i32, y: i32, z: i32) -> Option<&omt_world::BlockState> {
    i8::try_from(y.div_euclid(16)).ok()?;
    chunk.block_at(x.rem_euclid(16) as usize, y, z.rem_euclid(16) as usize)
}

pub fn biome_at(chunk: &Chunk, x: i32, y: i32, z: i32) -> Option<String> {
    let slot = i8::try_from(y.div_euclid(16)).ok()?;
    if !chunk.java_biomes.contains_key(&slot)
        && chunk.bedrock_biomes.as_ref().is_none_or(Vec::is_empty)
    {
        return None;
    }
    omt_render::biome_at(
        chunk,
        omt_render::Palette::embedded(),
        x.rem_euclid(16) as usize,
        y,
        z.rem_euclid(16) as usize,
    )
    .map(str::to_string)
}

/// Java uses doubles and Bedrock uses floats. Malformed coordinates
/// cannot contribute an entity to a result or cross the JSON boundary.
pub fn entity_position(entity: &omt_nbt::Tag) -> Option<[f64; 3]> {
    use omt_nbt::Tag;
    let [x, y, z] = entity.get("Pos")?.as_list()? else {
        return None;
    };
    let coord = |value: &Tag| match value {
        Tag::Double(d) if d.is_finite() => Some(*d),
        Tag::Float(f) if f.is_finite() => Some(f64::from(*f)),
        _ => None,
    };
    let x = coord(x)?;
    let z = coord(z)?;
    let valid = f64::from(i32::MIN)..=f64::from(i32::MAX);
    if !valid.contains(&x.floor()) || !valid.contains(&z.floor()) {
        return None;
    }
    Some([x, coord(y)?, z])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_positions_do_not_alias_the_origin() {
        use omt_nbt::Tag;
        let mut t = Tag::compound();
        for x in [f64::NAN, f64::INFINITY, -1e30, 1e30] {
            t.insert(
                "Pos",
                Tag::List(vec![Tag::Double(x), Tag::Double(0.0), Tag::Double(0.0)]),
            );
            assert!(entity_position(&t).is_none());
        }
        t.insert(
            "Pos",
            Tag::List(vec![Tag::Float(-1.5), Tag::Float(0.0), Tag::Float(2.5)]),
        );
        assert_eq!(entity_position(&t), Some([-1.5, 0.0, 2.5]));
        let c = Chunk {
            bedrock_biomes: Some(vec![]),
            ..Default::default()
        };
        assert!(biome_at(&c, 0, 0, 0).is_none());
        assert!(biome_at(&c, 0, i32::MAX, 0).is_none());
    }
}
