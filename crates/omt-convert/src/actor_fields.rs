//! Type-specific actor fields used by both conversion directions.
use crate::items::{ItemConvertOpts, StackEra, bedrock_stack_to_java, java_stack_to_bedrock};
use crate::{ConversionReport, LossKind};
use omt_nbt::Tag;

// Bedrock Variant ordinal order, cross-checked against Geyser's BoatVariant
// (core/src/main/java/org/geysermc/geyser/entity/type/BoatEntity.java).
const WOODS: &[&str] = &[
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "bamboo", "cherry",
    "pale_oak", "poplar",
];

fn java_boat(wood: &str, chest: bool) -> String {
    let hull = if wood == "bamboo" { "raft" } else { "boat" };
    let cargo = if chest { "chest_" } else { "" };
    format!("minecraft:{wood}_{cargo}{hull}")
}

pub fn boat_variant(id: &str) -> Option<i32> {
    let wood = id.strip_prefix("minecraft:").unwrap_or(id);
    let wood = ["_chest_boat", "_chest_raft", "_boat", "_raft"]
        .iter()
        .find_map(|suffix| wood.strip_suffix(suffix))?;
    WOODS.iter().position(|w| *w == wood).map(|v| v as i32)
}

pub fn boat_id(actor: &Tag, chest: bool, report: &mut ConversionReport) -> String {
    let variant = actor.get("Variant").and_then(Tag::as_i64).unwrap_or(0);
    let wood = usize::try_from(variant)
        .ok()
        .and_then(|i| WOODS.get(i))
        .copied()
        .unwrap_or_else(|| {
            report.record(
                LossKind::UnmappedId,
                "boat.Variant",
                format!("unknown variant {variant}, using oak"),
            );
            "oak"
        });
    java_boat(wood, chest)
}

/// Bedrock stores the current health of a mob in its attributes. Items
/// store a short Health value at the root, like their Java counterparts.
pub fn health_to_java(actor: &Tag, out: &mut Tag, report: &mut ConversionReport) {
    if let Some(Tag::Short(h)) = actor.get("Health") {
        out.insert("Health", Tag::Short(*h));
    }
    let Some(attrs) = actor.get("Attributes").and_then(Tag::as_list) else {
        return;
    };
    if let Some(health) = attrs
        .iter()
        .find(|a| a.get("Name").and_then(Tag::as_str) == Some("minecraft:health"))
    {
        match health.get("Current") {
            Some(Tag::Float(h)) if h.is_finite() => out.insert("Health", Tag::Float(*h)),
            _ => report.dropped(
                "entities.Attributes.health",
                "missing or invalid Current value",
            ),
        }
        if let Some(Tag::Float(max)) = health.get("Max")
            && max.is_finite()
            && *max > 0.0
        {
            out.insert(
                "attributes",
                Tag::List(vec![Tag::Compound(vec![
                    ("id".into(), Tag::String("minecraft:max_health".into())),
                    ("base".into(), Tag::Double(*max as f64)),
                ])]),
            );
        }
    }
    if attrs
        .iter()
        .any(|a| a.get("Name").and_then(Tag::as_str) != Some("minecraft:health"))
    {
        report.dropped("entities.Attributes", "only health attributes transferred");
    }
}

pub fn health_to_bedrock(entity: &Tag, out: &mut Tag, report: &mut ConversionReport) {
    let attrs = entity
        .get("attributes")
        .and_then(Tag::as_list)
        .unwrap_or_default();
    let max_id = |a: &Tag| a.get("id").and_then(Tag::as_str) == Some("minecraft:max_health");
    if attrs
        .iter()
        .any(|a| !max_id(a) || a.get("modifiers").is_some())
    {
        report.dropped(
            "entities.attributes",
            "only base maximum health transferred",
        );
    }
    match entity.get("Health") {
        Some(Tag::Short(h)) => out.insert("Health", Tag::Short(*h)),
        Some(Tag::Float(h)) if h.is_finite() => {
            // The game does not always serialize its default max_health.
            // Do not invent a maximum from the mob's current health.
            let max = attrs.iter().find(|a| max_id(a)).and_then(|a| a.get("base"));
            if let Some(Tag::Double(m)) = max
                && (*m as f32).is_finite()
                && *m > 0.0
            {
                let mut attr = Tag::compound();
                attr.insert("Name", Tag::String("minecraft:health".into()));
                attr.insert("Current", Tag::Float(*h));
                for key in ["Max", "DefaultMax", "Base"] {
                    attr.insert(key, Tag::Float(*m as f32));
                }
                for key in ["Min", "DefaultMin"] {
                    attr.insert(key, Tag::Float(0.0));
                }
                out.insert("Attributes", Tag::List(vec![attr]));
            } else {
                report.dropped(
                    "entities.Health",
                    "missing explicit max health, using Bedrock defaults",
                );
            }
        }
        Some(_) => report.dropped("entities.Health", "invalid health value"),
        None => {}
    }
}

pub fn cargo_to_bedrock(
    entity: &Tag,
    out: &mut Tag,
    opts: &ItemConvertOpts,
    report: &mut ConversionReport,
) {
    if let Some(loot) = entity.get("LootTable").and_then(Tag::as_str) {
        out.insert(
            "LootTable",
            Tag::String(crate::block_entities::loot_to_bedrock(loot)),
        );
        if let Some(seed) = entity.get("LootTableSeed").and_then(Tag::as_i64) {
            if i32::try_from(seed).is_err() {
                report.record(
                    LossKind::ValueCoerced,
                    "entities.LootTableSeed",
                    "Bedrock stores a 32-bit seed",
                );
            }
            out.insert("LootTableSeed", Tag::Int(seed as i32));
        }
    }
    let Some(list) = entity.get("Items").and_then(Tag::as_list) else {
        return;
    };
    let size = if out.get("identifier").and_then(Tag::as_str) == Some("minecraft:hopper_minecart") {
        5
    } else {
        27
    };
    let mut items = Vec::with_capacity(size);
    for i in 0..size {
        let mut item = crate::entity_convert::empty_bedrock_item();
        item.insert("Slot", Tag::Byte(i as i8));
        items.push(item);
    }
    for item in list {
        let slot = item
            .get("Slot")
            .and_then(Tag::as_i64)
            .and_then(|i| usize::try_from(i).ok());
        let Some(cell) = slot.and_then(|i| items.get_mut(i)) else {
            report.dropped("entities.Items.Slot", "missing or out-of-range cargo slot");
            continue;
        };
        if cell.get("Count").and_then(Tag::as_i64) != Some(0) {
            report.dropped("entities.Items.Slot", "duplicate cargo slot");
            continue;
        }
        match java_stack_to_bedrock(item, opts) {
            Ok((stack, losses)) => {
                *cell = stack;
                report.extend(&losses);
            }
            Err(e) => report.dropped("entities.Items", e.to_string()),
        }
    }
    out.insert("ChestItems", Tag::List(items));
}

pub fn cargo_to_java(
    actor: &Tag,
    out: &mut Tag,
    opts: &ItemConvertOpts,
    report: &mut ConversionReport,
) {
    if let Some(loot) = actor
        .get("LootTable")
        .and_then(Tag::as_str)
        .filter(|s| !s.is_empty())
    {
        out.insert(
            "LootTable",
            Tag::String(crate::block_entities::loot_to_java(loot)),
        );
        if let Some(seed) = actor.get("LootTableSeed").and_then(Tag::as_i64) {
            out.insert("LootTableSeed", Tag::Long(seed));
        }
    }
    let Some(list) = actor.get("ChestItems").and_then(Tag::as_list) else {
        return;
    };
    let mut items = Vec::new();
    for (index, item) in list.iter().enumerate() {
        if item.get("Count").and_then(Tag::as_i64) == Some(0) {
            continue;
        }
        match bedrock_stack_to_java(item, StackEra::Components, opts) {
            Ok((mut stack, losses)) => {
                let slot = stack
                    .get("Slot")
                    .and_then(Tag::as_i64)
                    .unwrap_or(index as i64);
                let size =
                    if out.get("id").and_then(Tag::as_str) == Some("minecraft:hopper_minecart") {
                        5
                    } else {
                        27
                    };
                if !(0..size).contains(&slot) {
                    report.dropped("entities.ChestItems.Slot", "out-of-range cargo slot");
                    continue;
                }
                stack.insert("Slot", Tag::Byte(slot as i8));
                items.push(stack);
                report.extend(&losses);
            }
            Err(e) => report.dropped("entities.ChestItems", e.to_string()),
        }
    }
    if !items.is_empty() || out.get("LootTable").is_none() {
        out.insert("Items", Tag::List(items));
    }
}
