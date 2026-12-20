//! `omt-edit` — Amulet-style world editing in Rust: box selections and
//! block operations (fill, replace, clear, paste/clone, count) applied
//! directly to a world's stored chunk data, with undo, plus structure
//! export/import (`.mcstructure`, Java structure `.nbt`).
//!
//! Edits patch the *existing* records in place — Bedrock subchunk
//! payloads (byte-faithful codec; palette NBT incl. `version` preserved),
//! Java region sections (every other chunk copied sector-verbatim) — so
//! everything an operation does not touch (entities, ticks, biomes, other
//! sections) stays byte-identical. Block entities at changed positions are
//! removed (their block is gone). Java chunks are flagged `isLightOn = 0`
//! so the game relights them; Bedrock computes light at runtime. Chunks
//! that do not exist are never created (counted as `missing_chunks`).
//!
//! Always run against a workspace copy (the GUI does; Save writes back).

pub mod bedrock;
pub mod block_entities;
pub mod biome;
pub mod entities;
pub mod java;
mod history;
mod shape;
pub use history::swap;
pub use shape::Shape;
pub mod structure;
pub mod transform;
pub mod verify;

use std::path::PathBuf;
use std::sync::Arc;

use omt_nbt::Tag;
use omt_world::BlockState;

/// An inclusive block-space box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl Sel {
    /// Box spanning two corners (any order).
    pub fn new(a: [i32; 3], b: [i32; 3]) -> Self {
        Self { min: [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])], max: [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])] }
    }

    pub fn size(&self) -> [i32; 3] {
        std::array::from_fn(|i| self.max[i].saturating_sub(self.min[i]).saturating_add(1).max(0))
    }

    pub fn volume(&self) -> u64 {
        (0..3).map(|i| (self.max[i] as i64 - self.min[i] as i64 + 1).max(0) as u64)
            .fold(1, u64::saturating_mul)
    }

    /// Validate the work before iterating chunks or allocating a volume.
    pub fn validate(&self) -> Result<()> {
        if self.volume() == 0 {
            return Err(EditError::Other("the selection is outside the dimension".into()));
        }
        if self.min[1] < -2048 || self.max[1] > 2047 {
            return Err(EditError::Other("selection exceeds the supported section range".into()));
        }
        if [0, 2].iter().any(|&i| self.min[i] < -30_000_000 || self.max[i] > 30_000_000) {
            return Err(EditError::Other("X and Z must be inside the world border (±30,000,000)".into()));
        }
        let span = |i: usize| (self.max[i].div_euclid(16) - self.min[i].div_euclid(16) + 1) as u64;
        if span(0) * span(2) > 65_536 {
            return Err(EditError::Other("select at most 65,536 chunks per operation".into()));
        }
        Ok(())
    }

    fn check_copy(&self) -> Result<()> {
        self.validate()?;
        if self.volume() > 64 << 20 {
            return Err(EditError::Other("copy or analyze at most 67,108,864 blocks at a time".into()));
        }
        Ok(())
    }

    pub fn contains(&self, x: i32, y: i32, z: i32) -> bool {
        (self.min[0]..=self.max[0]).contains(&x) && (self.min[1]..=self.max[1]).contains(&y) && (self.min[2]..=self.max[2]).contains(&z)
    }

    /// Chunk columns the box touches.
    pub fn chunks(&self) -> impl Iterator<Item = (i32, i32)> {
        let (cx0, cz0, cx1, cz1) = (self.min[0].div_euclid(16), self.min[2].div_euclid(16), self.max[0].div_euclid(16), self.max[2].div_euclid(16));
        (cz0..=cz1).flat_map(move |cz| (cx0..=cx1).map(move |cx| (cx, cz)))
    }

    /// Clip to a Y range.
    pub fn clamp_y(mut self, lo: i32, hi: i32) -> Self {
        self.min[1] = self.min[1].max(lo);
        self.max[1] = self.max[1].min(hi);
        self
    }
}

/// A block plus (Bedrock) its palette NBT, so states and `version` are
/// written back exactly.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub state: BlockState,
    pub bedrock_raw: Option<Tag>,
}

impl Block {
    pub fn named(name: &str) -> Self {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        Self { state: BlockState { name, properties: Vec::new() }, bedrock_raw: None }
    }

    /// Parse the block-state syntax shared by the editor and extensions.
    pub fn parse(value: &str) -> Result<Self> {
        let Matcher { name, props } = Matcher::try_parse(value)?;
        Ok(Self { state: BlockState { name, properties: props }, bedrock_raw: None })
    }

    pub fn air() -> Self {
        Self::named("minecraft:air")
    }

    pub fn is_air(&self) -> bool {
        is_air(&self.state)
    }
}

pub fn is_air(s: &BlockState) -> bool {
    matches!(s.name.as_str(), "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
}

/// Block matcher: name (namespace optional) and optional properties.
#[derive(Debug, Clone, PartialEq)]
pub struct Matcher {
    pub name: String,
    pub props: Vec<(String, String)>,
}

impl Matcher {
    /// Parse a matcher for use in a write operation. Reject malformed
    /// properties instead of silently broadening the set of blocks hit.
    pub fn try_parse(input: &str) -> Result<Self> {
        let bad = || EditError::Other("use a block ID like oak_log or oak_log[axis=y]".into());
        let valid = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c));
        let qualified = |s: &str| match s.split_once(':') {
            Some((ns, id)) => valid(ns) && id.split('/').all(valid),
            None => s.split('/').all(valid),
        };
        let mut props = Vec::new();
        let name = match input.trim().split_once('[') {
            Some((name, rest)) => {
                for kv in rest.strip_suffix(']').ok_or_else(bad)?.split(',') {
                    let (k, v) = kv.split_once('=').ok_or_else(bad)?;
                    let (k, v) = (k.trim(), v.trim());
                    let v = if let Some(rest) = v.strip_prefix('"') { rest.strip_suffix('"').ok_or_else(bad)? } else { v };
                    if !qualified(k) || !qualified(v) || props.iter().any(|(p, _)| p == k) {
                        return Err(bad());
                    }
                    props.push((k.to_string(), v.to_string()));
                }
                name.trim()
            }
            None => input.trim(),
        };
        if !qualified(name) {
            return Err(bad());
        }
        props.sort_unstable();
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        Ok(Self { name, props })
    }

    /// Best-effort matcher for searches. Invalid syntax matches no valid ID.
    pub fn parse(s: &str) -> Self {
        Self::try_parse(s).unwrap_or_else(|_| Self { name: String::new(), props: Vec::new() })
    }

    pub fn matches(&self, s: &BlockState) -> bool {
        s.name == self.name && self.props.iter().all(|(k, v)| s.properties.iter().any(|(pk, pv)| pk == k && pv.trim_matches('"') == v))
    }
}

/// A dense box of blocks (copy buffer / structure), index
/// `(y * size_z + z) * size_x + x`.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub size: [i32; 3],
    pub palette: Vec<Block>,
    pub idx: Vec<u32>,
}

impl Volume {
    /// An unfilled cell of a sparse structure. Unlike air, this never
    /// overwrites the destination, even when paste includes air.
    pub const SKIP: u32 = u32::MAX;

    pub fn validate(&self) -> Result<()> {
        let n = self.size.iter().try_fold(1usize, |n, &v| n.checked_mul(usize::try_from(v).ok()?));
        if self.idx.is_empty() || n != Some(self.idx.len()) || self.idx.len() > (64 << 20) ||
            self.idx.iter().any(|&i| i != Self::SKIP && i as usize >= self.palette.len()) {
            return Err(EditError::Corrupt("invalid volume dimensions or block indices".into()));
        }
        Ok(())
    }

    pub fn at(&self, x: i32, y: i32, z: i32) -> Option<&Block> {
        if x < 0 || y < 0 || z < 0 || x >= self.size[0] || y >= self.size[1] || z >= self.size[2] {
            return None;
        }
        let i = (y as usize).checked_mul(self.size[2] as usize)?.checked_add(z as usize)?
            .checked_mul(self.size[0] as usize)?.checked_add(x as usize)?;
        self.palette.get(*self.idx.get(i)? as usize)
    }
}

/// An edit operation.
#[derive(Debug, Clone)]
pub enum Op {
    /// Set every block (or only air) in the box.
    Fill { to: Block, only_air: bool },
    /// Fill a shape bounded by a box. Cells outside the shape stay intact.
    Build { bounds: Sel, shape: Shape, to: Block, only_air: bool },
    /// Swap matching blocks.
    Replace { from: Matcher, to: Block },
    /// Set to air.
    Clear,
    /// Paste a volume with its minimum corner at `origin`.
    Paste { vol: Arc<Volume>, origin: [i32; 3], skip_air: bool },
}

impl Op {
    /// Check before looking up cached per-palette decisions.
    pub(crate) fn includes(&self, x: i32, y: i32, z: i32) -> bool {
        match self {
            Self::Build { bounds, shape, .. } => shape.contains(*bounds, x, y, z),
            _ => true,
        }
    }

    /// The block to write at a position currently holding `old`
    /// (`None` = leave it).
    pub fn decide<'a>(&'a self, x: i32, y: i32, z: i32, old: &BlockState, air: &'a Block) -> Option<&'a Block> {
        let new = match self {
            Op::Build { to, only_air, .. } => (self.includes(x, y, z) && (!*only_air || is_air(old))).then_some(to),
            Op::Fill { to, only_air } => (!*only_air || is_air(old)).then_some(to),
            Op::Replace { from, to } => from.matches(old).then_some(to),
            Op::Clear => (!is_air(old)).then_some(air),
            Op::Paste { vol, origin, skip_air } => vol.at(x.checked_sub(origin[0])?, y.checked_sub(origin[1])?, z.checked_sub(origin[2])?).filter(|b| !(*skip_air && b.is_air())),
        }?;
        (new.state != *old).then_some(new)
    }

    /// The box this op writes into, given the selection.
    pub fn target(&self, sel: Sel) -> Sel {
        match self {
            Op::Build { bounds, .. } => *bounds,
            Op::Paste { vol, origin, .. } => Sel::new(*origin, std::array::from_fn(|i| origin[i].saturating_add(vol.size[i].saturating_sub(1)))) ,
            _ => sel,
        }
    }
}

/// What an operation did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub changed: u64,
    pub chunks: usize,
    pub missing_chunks: usize,
    pub block_entities_removed: usize,
    /// Block counts (read pass).
    pub counts: Vec<(String, u64)>,
}

/// Previous record contents, enough to revert an operation.
#[derive(Debug, Clone)]
pub enum Undo {
    /// LevelDB key → previous value (`None` = key did not exist).
    Bedrock(Vec<(Vec<u8>, Option<Vec<u8>>)>),
    /// Region file → previous bytes.
    Java(Vec<(PathBuf, Vec<u8>)>),
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("world: {0}")]
    World(#[from] omt_world::WorldError),
    #[error("corrupt data: {0}")]
    Corrupt(String),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, EditError>;

/// An editable world.
#[derive(Clone)]
pub enum EditWorld {
    Java(Arc<omt_java::JavaWorld>),
    Bedrock(Arc<omt_bedrock::BedrockWorld>),
}

fn check_dimension(dim: u8) -> Result<()> {
    if omt_world::Dimension::from_id(dim).is_none() {
        return Err(EditError::Other(format!("unsupported dimension {dim}")));
    }
    Ok(())
}

/// World Y range per dimension (current versions).
pub fn y_range(dim: u8) -> (i32, i32) {
    match dim {
        1 => (0, 127),
        2 => (0, 255),
        _ => (-64, 319),
    }
}

/// Apply `op` inside `sel` (writes go to the store immediately).
pub fn apply(w: &EditWorld, dim: u8, sel: Sel, op: &Op, cancel: &(dyn Fn() -> bool + Sync)) -> Result<(Report, Undo)> {
    check_dimension(dim)?;
    let (lo, hi) = y_range(dim);
    if let Op::Paste { vol, origin, .. } = op {
        vol.validate()?;
        if origin[1] < lo || origin[1].saturating_add(vol.size[1] - 1) > hi {
            return Err(EditError::Other(format!("paste must fit entirely between Y {lo} and {hi}")));
        }
    }
    let target = op.target(sel).clamp_y(lo, hi);
    if target.min[1] > target.max[1] {
        return Ok((Report::default(), match w {
            EditWorld::Java(_) => Undo::Java(Vec::new()),
            EditWorld::Bedrock(_) => Undo::Bedrock(Vec::new()),
        }));
    }
    target.validate()?;
    match w {
        EditWorld::Bedrock(b) => bedrock::apply(b, dim, target, op, cancel),
        EditWorld::Java(j) => java::apply(j, dim, target, op, cancel),
    }
}

/// Read a box into a volume (copy / export) and count its blocks.
pub fn read(w: &EditWorld, dim: u8, sel: Sel, cancel: &(dyn Fn() -> bool + Sync)) -> Result<(Volume, Report)> {
    check_dimension(dim)?;
    let (lo, hi) = y_range(dim);
    let sel = sel.clamp_y(lo, hi);
    sel.check_copy()?;
    let vol = match w {
        EditWorld::Bedrock(b) => bedrock::read(b, dim, sel, cancel)?,
        EditWorld::Java(j) => java::read(j, dim, sel, cancel)?,
    };
    let mut counts: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
    let mut per_entry = vec![0u64; vol.palette.len()];
    for &i in &vol.idx {
        if i != Volume::SKIP {
            per_entry[i as usize] += 1;
        }
    }
    for (b, n) in vol.palette.iter().zip(per_entry) {
        if n > 0 {
            *counts.entry(b.state.name.as_str()).or_default() += n;
        }
    }
    let mut counts: Vec<(String, u64)> = counts.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    // A missing chunk has a SKIP marker at every selected position.
    let [sx, _, sz] = sel.size();
    let missing_chunks = sel.chunks().filter(|&(cx, cz)| {
        let x = (cx * 16 - sel.min[0]).max(0);
        let z = (cz * 16 - sel.min[2]).max(0);
        debug_assert!(x < sx && z < sz);
        vol.idx[(z * sx + x) as usize] == Volume::SKIP
    }).count();
    let report = Report { counts, chunks: sel.chunks().count() - missing_chunks, missing_chunks, ..Default::default() };
    Ok((vol, report))
}

/// Revert an operation.
pub fn undo(w: &EditWorld, u: &Undo) -> Result<()> {
    swap(w, u).map(drop)
}

/// Compact per-chunk change mask, one bit per cell. Used to remove
/// orphaned block entities without hashing every changed position.
struct Changed {
    chunk: (i32, i32),
    min_y: i32,
    words: Vec<u64>,
}

impl Changed {
    fn new(cx: i32, cz: i32, sel: Sel) -> Self {
        Self { chunk: (cx, cz), min_y: sel.min[1], words: vec![0; sel.size()[1] as usize * 4] }
    }

    fn word(&self, x: i32, y: i32, z: i32) -> (usize, u64) {
        let bit = ((z & 15) * 16 + (x & 15)) as usize;
        (((y as i64 - self.min_y as i64) * 4) as usize + (bit / 64), 1 << (bit % 64))
    }

    fn insert(&mut self, x: i32, y: i32, z: i32) {
        let (i, mask) = self.word(x, y, z);
        self.words[i] |= mask;
    }

    fn contains(&self, (x, y, z): (i32, i32, i32)) -> bool {
        if self.chunk != (x.div_euclid(16), z.div_euclid(16)) || y < self.min_y {
            return false;
        }
        let (i, mask) = self.word(x, y, z);
        self.words.get(i).is_some_and(|w| w & mask != 0)
    }
}

/// Builder for volumes (shared by the edition readers).
pub(crate) struct VolumeBuilder {
    vol: Volume,
    ids: std::collections::HashMap<(String, Vec<(String, String)>), u32>,
}

impl VolumeBuilder {
    pub fn new(size: [i32; 3]) -> Self {
        let n = size[0] as usize * size[1] as usize * size[2] as usize;
        let mut b = Self { vol: Volume { size, palette: Vec::new(), idx: vec![0; n] }, ids: Default::default() };
        b.id(&Block::air());
        b
    }

    pub fn id(&mut self, b: &Block) -> u32 {
        let key = (b.state.name.clone(), b.state.properties.clone());
        if let Some(&i) = self.ids.get(&key) {
            return i;
        }
        self.vol.palette.push(b.clone());
        let i = (self.vol.palette.len() - 1) as u32;
        self.ids.insert(key, i);
        i
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, id: u32) {
        let s = self.vol.size;
        let i = ((y * s[2] + z) * s[0] + x) as usize;
        self.vol.idx[i] = id;
    }

    /// A source chunk absent from the world is unknown, even when the
    /// user chooses to paste explicit air blocks.
    fn missing(&mut self, sel: Sel, cx: i32, cz: i32) {
        let [sx, sy, sz] = self.vol.size;
        let x = cx * 16 - sel.min[0];
        let z = cz * 16 - sel.min[2];
        for y in 0..sy {
            for row in z.max(0)..(z + 16).min(sz) {
                let base = (y * sz + row) * sx;
                self.vol.idx[(base + x.max(0)) as usize..(base + (x + 16).min(sx)) as usize].fill(Volume::SKIP);
            }
        }
    }

    pub fn finish(self) -> Volume {
        self.vol
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_geometry() {
        let s = Sel::new([5, 70, -3], [-20, 60, 17]);
        assert_eq!(s.min, [-20, 60, -3]);
        assert_eq!(s.size(), [26, 11, 21]);
        assert_eq!(s.volume(), 26 * 11 * 21);
        let c: Vec<_> = s.chunks().collect();
        assert_eq!(c.len(), 3 * 3, "x chunks -2..=0, z chunks -1..=1");
        assert!(c.contains(&(-2, -1)) && c.contains(&(0, 1)));
        assert_eq!(s.clamp_y(64, 300).min[1], 64);
    }

    #[test]
    fn absent_chunks_are_not_air() {
        let sel = Sel::new([-3, 70, -2], [4, 71, 10]);
        let mut v = VolumeBuilder::new(sel.size());
        v.missing(sel, -1, 0);
        let vol = v.finish();
        assert_eq!(vol.at(0, 0, 2), None);
        assert_eq!(vol.at(2, 1, 12), None);
        assert!(vol.at(3, 0, 2).unwrap().is_air());
        assert!(vol.at(0, 1, 1).unwrap().is_air());
        assert!(check_dimension(3).is_err());
    }

    #[test]
    fn bounds_and_input_validation() {
        let sel = Sel::new([i32::MIN; 3], [i32::MAX; 3]);
        assert_eq!(sel.volume(), u64::MAX);
        assert!(sel.validate().is_err());
        assert!(Sel::new([0; 3], [1000; 3]).check_copy().is_err());
        assert!(Sel::new([0; 3], [4; 3]).clamp_y(12, 15).check_copy().is_err());
        for s in ["", "[x=y]", "oak_log[axis]", "a[x=y,x=z]", "a[x=y", "a[x=]", "a[]", "a b"] {
            assert!(Block::parse(s).is_err(), "{s}");
        }
        let b = Block::parse("mod:block[minecraft:cardinal_direction=west, active=1b]").unwrap();
        assert_eq!(b.state.name, "mod:block");
        assert_eq!(b.state.properties[0], ("active".into(), "1b".into()));
    }

    #[test]
    fn matcher_and_decide() {
        let m = Matcher::parse("oak_log[axis=y]");
        assert_eq!(m.name, "minecraft:oak_log");
        let log_y = BlockState { name: "minecraft:oak_log".into(), properties: vec![("axis".into(), "y".into())] };
        let log_x = BlockState { name: "minecraft:oak_log".into(), properties: vec![("axis".into(), "x".into())] };
        assert!(m.matches(&log_y) && !m.matches(&log_x));
        assert!(Matcher::parse("minecraft:oak_log").matches(&log_x));
        let air = Block::air();
        let stone = Block::named("stone");
        let fill = Op::Fill { to: stone.clone(), only_air: true };
        assert!(fill.decide(0, 0, 0, &log_y, &air).is_none(), "only air");
        assert_eq!(fill.decide(0, 0, 0, &air.state, &air), Some(&stone));
        assert!(Op::Clear.decide(0, 0, 0, &air.state, &air).is_none(), "no-op skipped");
        let mut vb = VolumeBuilder::new([2, 1, 1]);
        let id = vb.id(&stone);
        vb.set(1, 0, 0, id);
        let vol = Arc::new(vb.finish());
        let paste = Op::Paste { vol, origin: [10, 64, 10], skip_air: true };
        assert_eq!(paste.decide(11, 64, 10, &log_y, &air), Some(&stone));
        assert!(paste.decide(10, 64, 10, &log_y, &air).is_none(), "air skipped");
        assert_eq!(paste.target(Sel::new([0; 3], [0; 3])).max, [11, 64, 10]);
    }
}
