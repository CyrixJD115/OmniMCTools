//! Double chests store the partner in Java block state and Bedrock tile
//! coordinates. Absolute coordinates preserve pairs spanning chunks.
use omt_nbt::Tag;
use omt_world::BlockState;

use crate::ConversionReport;

fn right_of(facing: &str) -> Option<(i32, i32)> {
    match facing {
        "north" => Some((1, 0)),
        "east" => Some((0, 1)),
        "south" => Some((-1, 0)),
        "west" => Some((0, -1)),
        _ => None,
    }
}

pub fn write_pair(
    tile: &mut Tag,
    state: &BlockState,
    x: i32,
    z: i32,
    report: &mut ConversionReport,
) {
    let sign = match state.get("type") {
        Some("left") => 1,
        Some("right") => -1,
        _ => return,
    };
    let Some((dx, dz)) = state.get("facing").and_then(right_of) else {
        report.dropped("chest.type", "double chest has no valid facing");
        return;
    };
    let (Some(px), Some(pz)) = (x.checked_add(sign * dx), z.checked_add(sign * dz)) else {
        report.dropped("chest.type", "partner coordinates out of range");
        return;
    };
    tile.insert("pairx", Tag::Int(px));
    tile.insert("pairz", Tag::Int(pz));
    tile.insert("pairlead", Tag::Byte((sign == -1) as i8));
}

pub fn reset_type(state: &mut BlockState) {
    if matches!(
        state.name.as_str(),
        "minecraft:chest" | "minecraft:trapped_chest"
    ) && let Some((_, v)) = state.properties.iter_mut().find(|(k, _)| k == "type")
    {
        "single".clone_into(v);
    }
}

pub fn read_pair(
    tile: &Tag,
    state: &BlockState,
    report: &mut ConversionReport,
) -> Option<BlockState> {
    if tile.get("pairx").is_none() && tile.get("pairz").is_none() {
        return None;
    }
    let (x, _, z) = crate::block_entities::xyz(tile)?;
    let delta = |key, origin| tile.get(key)?.as_i64()?.checked_sub(i64::from(origin));
    let dir = state.get("facing").and_then(right_of);
    let side = match (dir, delta("pairx", x), delta("pairz", z)) {
        (Some((dx, dz)), Some(px), Some(pz)) if (px, pz) == (dx as i64, dz as i64) => "left",
        (Some((dx, dz)), Some(px), Some(pz)) if (px, pz) == (-dx as i64, -dz as i64) => "right",
        _ => {
            report.dropped("Chest.pair", "invalid partner coordinates or facing");
            return None;
        }
    };
    let mut result = state.clone();
    let (_, v) = result
        .properties
        .iter_mut()
        .find(|(k, v)| k == "type" && v == "single")?;
    side.clone_into(v);
    Some(result)
}
