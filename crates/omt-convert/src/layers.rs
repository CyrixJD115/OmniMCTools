//! Bedrock stores waterlogging as a second block storage. Java stores
//! waterlogged=true on each affected block, even inside shared palettes.
use std::collections::BTreeMap;

use omt_bedrock::subchunk::{Subchunk, SubchunkStorage};
use omt_nbt::Tag;
use omt_world::{BlockState, packing};

use crate::{ConversionReport, JavaSection};

/// Preserve typed state values and include the registry's block version
/// on every newly generated palette entry, including air.
pub fn entry(state: &BlockState, version: i32) -> Tag {
    let states = state
        .properties
        .iter()
        .map(|(name, value)| {
            let tag = match omt_nbt::snbt::from_snbt(value) {
                Ok(n @ (Tag::Int(_) | Tag::Byte(_))) => n,
                _ => Tag::String(value.clone()),
            };
            (name.clone(), tag)
        })
        .collect();
    Tag::Compound(vec![
        ("name".into(), Tag::String(state.name.clone())),
        ("states".into(), Tag::Compound(states)),
        ("version".into(), Tag::Int(version)),
    ])
}

pub fn water_layer(section: &JavaSection, version: i32) -> Option<SubchunkStorage> {
    let wet: Vec<_> = section
        .palette
        .iter()
        .map(|s| s.get("waterlogged") == Some("true"))
        .collect();
    if !wet.contains(&true) {
        return None;
    }
    let yzx: Vec<u16> = section
        .indices
        .iter()
        .map(|&p| u16::from(wet.get(p as usize) == Some(&true)))
        .collect();
    if !yzx.contains(&1) {
        return None;
    }
    let palette = vec![
        BlockState::air(),
        BlockState {
            name: "minecraft:water".into(),
            properties: vec![("liquid_depth".into(), "0".into())],
        },
    ];
    let raw_entries = Some(palette.iter().map(|s| entry(s, version)).collect());
    Some(SubchunkStorage {
        palette,
        raw_entries,
        bits: 1,
        indices: Some(packing::permute_yzx_to_xzy(&yzx)),
    })
}

#[derive(Default)]
pub struct Overlays {
    pub water: BTreeMap<i8, Vec<usize>>,
    pub report: ConversionReport,
}

impl Overlays {
    /// Keep only the YZX positions of water. No complete second copy
    /// of the decoded chunk is needed.
    pub fn capture(&mut self, y: i8, sub: &Subchunk) {
        let Some(layer) = sub.storages.get(1) else {
            return;
        };
        if sub.storages.len() > 2 {
            self.report.dropped(
                format!("sections[{y}]"),
                "additional Bedrock block layers beyond layer 1",
            );
        }
        let mut positions = Vec::new();
        let mut unsupported = 0;
        for p in 0..4096 {
            let index = layer
                .indices
                .as_deref()
                .and_then(|ix| ix.get(p))
                .copied()
                .unwrap_or(0);
            match layer.palette.get(index as usize).map(|s| s.name.as_str()) {
                Some("minecraft:air") => {}
                Some("minecraft:water" | "minecraft:flowing_water") => {
                    positions.push(((p & 15) << 8) | (p & 240) | (p >> 8));
                }
                _ => unsupported += 1,
            }
        }
        if unsupported > 0 {
            self.report.dropped(
                format!("sections[{y}].overlay"),
                format!("{unsupported} unsupported secondary blocks"),
            );
        }
        if !positions.is_empty() {
            self.water.insert(y, positions);
        }
    }
}

pub fn apply_water(
    positions: &[usize],
    palette: &mut Vec<BlockState>,
    indices: &mut [u16],
    report: &mut ConversionReport,
) {
    let mut remap = vec![None; palette.len()];
    for &position in positions {
        let Some(index) = indices.get_mut(position) else {
            continue;
        };
        let Some(entry) = remap.get_mut(*index as usize) else {
            continue;
        };
        *index = *entry.get_or_insert_with(|| {
            let mut state = palette[*index as usize].clone();
            if let Some((_, v)) = state
                .properties
                .iter_mut()
                .find(|(k, _)| k == "waterlogged")
            {
                "true".clone_into(v);
            } else if state.name == BlockState::AIR {
                state.name = "minecraft:water".into();
                state.properties = vec![("level".into(), "0".into())];
            } else {
                if !matches!(
                    state.name.as_str(),
                    "minecraft:water"
                        | "minecraft:kelp"
                        | "minecraft:kelp_plant"
                        | "minecraft:seagrass"
                        | "minecraft:tall_seagrass"
                        | "minecraft:bubble_column"
                ) {
                    report.dropped(
                        format!("{}.waterlogged", state.name),
                        "no matching Java state for Bedrock water layer",
                    );
                }
                return *index;
            }
            palette.iter().position(|s| *s == state).unwrap_or_else(|| {
                palette.push(state);
                palette.len() - 1
            }) as u16
        });
    }
}
