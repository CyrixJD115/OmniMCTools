//! Image handles for the UI, generated from `omt-art` on first use and
//! cached for the life of the process: icons, tinted glyphs, the wordmark,
//! pixel-font headings, hero banners and per-world thumbnails.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use chrono::Timelike;
use iced::widget::image::{FilterMethod, Handle};
use iced::widget::image;
use iced::{Color, Element, Length};
use omt_art::{Glyph, Icon, Image, Material, Scene};

fn handle(img: Image) -> Handle {
    Handle::from_rgba(img.w, img.h, img.rgba)
}

fn rgba(c: Color) -> [u8; 4] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [q(c.r), q(c.g), q(c.b), q(c.a)]
}

type Cache<K> = OnceLock<Mutex<HashMap<K, Handle>>>;

fn cached<K: std::hash::Hash + Eq + Clone>(cell: &'static Cache<K>, key: K, make: impl FnOnce() -> Image) -> Handle {
    let map = cell.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(m) = map.lock()
        && let Some(h) = m.get(&key)
    {
        return h.clone();
    }
    let h = handle(make());
    if let Ok(mut m) = map.lock() {
        m.insert(key, h.clone());
    }
    h
}

/// Drop the previous texture generation when the game pack or add-on
/// stack changes. Existing views keep owning their image handles.
type TextureCache<K> = OnceLock<Mutex<(u64, HashMap<K, Handle>)>>;

fn textured<K: std::hash::Hash + Eq>(cell: &'static TextureCache<K>, key: K, make: impl FnOnce() -> Image) -> Handle {
    let generation = crate::textures::generation();
    let map = cell.get_or_init(|| Mutex::new((generation, HashMap::new())));
    if let Ok(mut entries) = map.lock() {
        if entries.0 != generation {
            entries.1.clear();
            entries.0 = generation;
        }
        if let Some(h) = entries.1.get(&key) {
            return h.clone();
        }
    }
    let h = handle(make());
    if let Ok(mut entries) = map.lock() && entries.0 == generation {
        entries.1.insert(key, h.clone());
    }
    h
}

/// Crisp (nearest-neighbor) image element of a handle.
pub fn pixel<'a, M: 'a>(h: Handle, w: f32, hgt: f32) -> Element<'a, M> {
    image(h).filter_method(FilterMethod::Nearest).width(Length::Fixed(w)).height(Length::Fixed(hgt)).into()
}

/// Raster size for an icon shown at `size` logical px: twice the size
/// (sharp on 1×–2× displays, filtered down smoothly), rounded up to a
/// multiple of the 24-px icon grid when close to one (pixel-exact).
fn icon_px(size: f32) -> u32 {
    let px = (size * 2.0).round().max(8.0) as u32;
    let snapped = px.div_ceil(24) * 24;
    if snapped - px <= 4 { snapped } else { px }
}

/// Smoothly scaled image element (icons rasterized above display size).
fn smooth<'a, M: 'a>(h: Handle, size: f32) -> Element<'a, M> {
    image(h).filter_method(FilterMethod::Linear).width(Length::Fixed(size)).height(Length::Fixed(size)).into()
}

/// A colored app icon (Pixelarticons, tinted + shadowed) at `size` px.
pub fn icon<'a, M: 'a>(i: Icon, size: f32) -> Element<'a, M> {
    static C: Cache<(Icon, u32)> = OnceLock::new();
    let px = icon_px(size);
    smooth(cached(&C, (i, px), || omt_art::icon(i, px)), size)
}

/// A theme-tinted glyph at `size` px.
pub fn glyph<'a, M: 'a>(g: Glyph, color: Color, size: f32) -> Element<'a, M> {
    static C: Cache<(Glyph, [u8; 4], u32)> = OnceLock::new();
    let c = rgba(color);
    let px = icon_px(size);
    smooth(cached(&C, (g, c, px), || omt_art::glyph(g, c, px)), size)
}

/// The OmniMCTools wordmark, `height` px tall.
pub fn wordmark<'a, M: 'a>(height: f32) -> Element<'a, M> {
    static C: Cache<[u8; 4]> = OnceLock::new();
    let accent = rgba(crate::style::accent());
    let h = cached(&C, accent, || {
        let hi = omt_art::mix(accent, omt_art::hex(0xffffff), 0.40);
        omt_art::wordmark_with(1, hi, omt_art::shade(accent, 0.85))
    });
    // Both words have a two-pixel outline and one shadow column.
    let w = (omt_art::text_width("OMNI") + omt_art::text_width("MCTOOLS") + 6) as f32;
    pixel(h, w * height / 10.0, height)
}

/// Pixel-font heading (scale 1 font = 7 px tall).
pub fn heading<'a, M: 'a>(text: &str, color: Color, scale: u32) -> Element<'a, M> {
    static C: Cache<(String, [u8; 4], u32)> = OnceLock::new();
    let c = rgba(color);
    let shadow = [0, 0, 0, 90];
    let make = || omt_art::pixel_text(text, scale, c).with_shadow(scale as i32 / 2 + 1, scale as i32 / 2 + 1, shadow);
    let h = cached(&C, (text.to_string(), c, scale), make);
    let w = (omt_art::text_width(text) * scale + scale / 2 + 1) as f32;
    pixel(h, w, (7 * scale + scale / 2 + 1) as f32)
}

/// A large isometric block (tool cards) — real textures when a pack is
/// active.
pub fn block<'a, M: 'a>(m: Material, size: f32) -> Element<'a, M> {
    static C: TextureCache<Material> = OnceLock::new();
    let make = || match crate::textures::material_faces(m) {
        Some(f) => omt_art::iso_block(&f, 32),
        None => omt_art::tool_block(m, 64),
    };
    pixel(textured(&C, m, make), size, size)
}

/// A block's top texture (active pack) or its map color, as an icon.
pub fn block_icon<'a, M: 'a>(name: &str, size: f32) -> Element<'a, M> {
    static C: TextureCache<String> = OnceLock::new();
    let make = || {
        if let Some(pack) = crate::textures::current()
            && let Some(img) = pack.face(name, omt_texpack::Face::Up, true).or_else(|| pack.face(name, omt_texpack::Face::Side, false))
        {
            return (*img).clone();
        }
        let c = omt_render::Palette::embedded().color_of(name);
        let mut img = Image::filled(16, 16, [c[0], c[1], c[2], 255]);
        for i in 0..16 {
            img.set(i, 0, [255, 255, 255, 60]);
            img.set(0, i, [255, 255, 255, 60]);
        }
        img
    };
    pixel(textured(&C, name.to_string(), make), size, size)
}

/// An item's inventory icon: its item texture from the active pack, else
/// the block's face (block items), else a colored tile with its initial.
pub fn item_icon<'a, M: 'a>(name: &str, size: f32) -> Element<'a, M> {
    static C: TextureCache<String> = OnceLock::new();
    let make = || {
        if let Some(pack) = crate::textures::current() {
            if let Some(img) = pack.item(name) {
                return (*img).clone();
            }
            if let Some(img) = pack.face(name, omt_texpack::Face::Up, true).or_else(|| pack.face(name, omt_texpack::Face::Side, false)) {
                return (*img).clone();
            }
        }
        let c = omt_render::Palette::embedded().color_of(name);
        let known = c[3] > 0 && c[..3] != [0, 0, 0];
        let base = if known { [c[0], c[1], c[2], 255] } else { [0x6b, 0x5b, 0x95, 255] };
        let mut img = Image::filled(16, 16, base);
        for i in 0..16 {
            img.set(i, 0, [255, 255, 255, 70]);
            img.set(0, i, [255, 255, 255, 70]);
            img.set(i, 15, [0, 0, 0, 90]);
            img.set(15, i, [0, 0, 0, 90]);
        }
        let initial: String = name.rsplit(':').next().unwrap_or(name).chars().next().map(|ch| ch.to_ascii_uppercase().to_string()).unwrap_or_default();
        let glyph = omt_art::pixel_text(&initial, 1, [255, 255, 255, 235]);
        img.draw(&glyph, (16 - glyph.w as i32) / 2, (16 - glyph.h as i32) / 2);
        img
    };
    pixel(textured(&C, name.to_string(), make), size, size)
}

fn scene_art(scene: Scene, seed: u64, w: u32, h: u32, cell: u32) -> Image {
    omt_art::landscape_with(scene, seed, w, h, cell, &crate::textures::material_texture)
}

/// Hero banner of a scene (fills the width, cropped to `height`).
pub fn banner<'a, M: 'a>(scene: Scene, height: f32) -> Element<'a, M> {
    static C: TextureCache<Scene> = OnceLock::new();
    let h = textured(&C, scene, || scene_art(scene, 7, 640, 160, 8));
    image(h).filter_method(FilterMethod::Nearest).content_fit(iced::ContentFit::Cover).width(Length::Fill).height(Length::Fixed(height)).into()
}

/// A stable thumbnail for a world without an icon.
pub fn world_thumb(name: &str, bedrock: bool) -> Handle {
    static C: TextureCache<(String, bool)> = OnceLock::new();
    let (scene, seed) = omt_art::scene_for(name, bedrock);
    textured(&C, (name.to_string(), bedrock), || scene_art(scene, seed, 160, 90, 5))
}

/// Inactive presets use compact, pack-independent previews so opening
/// Settings never generates fifteen full-resolution banners.
pub fn preview<'a, M: 'a>(scene: Scene) -> Element<'a, M> {
    static C: Cache<Scene> = OnceLock::new();
    let h = cached(&C, scene, || omt_art::landscape(scene, 7, 192, 64, 3));
    image(h).filter_method(FilterMethod::Nearest).content_fit(iced::ContentFit::Cover).width(Length::Fill).height(52).into()
}

pub fn hero_scene() -> Scene {
    crate::style::theme_kind().scene().unwrap_or_else(local_scene)
}

pub fn local_scene() -> Scene {
    // Respect the platform zone, including DST and non-hour offsets.
    clock_scene(chrono::Local::now().hour())
}

fn clock_scene(hour: u32) -> Scene {
    match hour {
        6..=16 => Scene::Day,
        17..=19 => Scene::Sunset,
        _ => Scene::Night,
    }
}

/// 16-pixel type marks for the tag tree. A raised tab on arrays separates
/// them from scalars even without color. Container marks use shell glyphs.
pub fn tag_icon<'a, M: 'a>(kind: omt_nbt::TagId) -> Element<'a, M> {
    use omt_nbt::TagId::*;
    let t = crate::style::t();
    let (letter, color) = match kind {
        Compound => return glyph(Glyph::Cube, t.accent, 16.0),
        List => return glyph(Glyph::List, t.info, 16.0),
        Byte | ByteArray => ("B", t.info),
        Short => ("S", t.info),
        Int | IntArray => ("I", t.accent),
        Long | LongArray => ("L", t.accent),
        Float => ("F", t.warn),
        Double => ("D", t.warn),
        String => ("T", t.fg),
    };
    static C: Cache<(omt_nbt::TagId, [u8; 4])> = OnceLock::new();
    let color = rgba(color);
    let h = cached(&C, (kind, color), || {
        let array = matches!(kind, ByteArray | IntArray | LongArray);
        let mut tile = Image::new(16, 16);
        let ink = if Color::from_rgb8(color[0], color[1], color[2]).relative_luminance() < 0.18 {
            omt_art::hex(0xffffff)
        } else {
            omt_art::hex(0x11151b)
        };
        if array {
            tile.fill_rect(4, 0, 12, 12, color);
            tile.fill_rect(2, 2, 12, 12, ink);
        }
        let x = if array { 0 } else { 2 };
        let y = if array { 4 } else { 2 };
        tile.fill_rect(x, y, 12, 12, color);
        tile.draw(&omt_art::pixel_text(letter, 1, ink), x + 4, y + 2);
        tile
    });
    pixel(h, 16.0, 16.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_presets() {
        for (hour, scene) in [(5, Scene::Night), (6, Scene::Day), (16, Scene::Day),
            (17, Scene::Sunset), (19, Scene::Sunset), (20, Scene::Night)] {
            assert_eq!(clock_scene(hour), scene);
        }
    }
}
