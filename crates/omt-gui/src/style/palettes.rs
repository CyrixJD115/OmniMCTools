//! Theme identities, daylight and dark ramps, and accent colors. Each theme
//! reuses a single token set across built-in controls and custom widgets.

use super::{Color, mix, rgb};
use omt_art::Scene;
use serde::{Deserialize, Serialize};

/// Theme presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeKind {
    /// Dark stone — the default.
    #[default]
    Deepslate,
    /// Light, daylight greens.
    Overworld,
    /// Crimson and lava.
    Nether,
    /// Void purple and amethyst.
    End,
    /// UMT-like slate with blue accents.
    Classic,
    Creeper,
    EnderDragon,
    Aether,
    CherryGrove,
    DeepDark,
    Badlands,
    OceanMonument,
    SnowyPeaks,
    RedstoneCavern,
    GoldenHour,
}

impl ThemeKind {
    pub const ALL: [Self; 15] = [
        Self::Deepslate, Self::Overworld, Self::Nether, Self::End, Self::Classic,
        Self::Creeper, Self::EnderDragon, Self::Aether, Self::CherryGrove, Self::DeepDark,
        Self::Badlands, Self::OceanMonument, Self::SnowyPeaks, Self::RedstoneCavern, Self::GoldenHour,
    ];

    /// Home panorama (Deepslate follows the local clock).
    pub fn scene(self) -> Option<Scene> {
        Some(match self {
            Self::Deepslate => return None,
            Self::Overworld => Scene::Day,
            Self::Classic => Scene::Cave,
            Self::Nether => Scene::Nether,
            Self::End => Scene::End,
            Self::Creeper => Scene::Creeper,
            Self::EnderDragon => Scene::Dragon,
            Self::Aether => Scene::Aether,
            Self::CherryGrove => Scene::Cherry,
            Self::DeepDark => Scene::Sculk,
            Self::Badlands => Scene::Mesa,
            Self::OceanMonument => Scene::Monument,
            Self::SnowyPeaks => Scene::Snow,
            Self::RedstoneCavern => Scene::Redstone,
            Self::GoldenHour => Scene::Sunset,
        })
    }
}

impl std::fmt::Display for ThemeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Deepslate => "Deepslate",
            Self::Overworld => "Overworld",
            Self::Nether => "Nether",
            Self::End => "The End",
            Self::Classic => "Classic",
            Self::Creeper => "Creeper",
            Self::EnderDragon => "Ender Dragon",
            Self::Aether => "Aether",
            Self::CherryGrove => "Cherry Grove",
            Self::DeepDark => "Deep Dark",
            Self::Badlands => "Badlands",
            Self::OceanMonument => "Ocean Monument",
            Self::SnowyPeaks => "Snowy Peaks",
            Self::RedstoneCavern => "Redstone Cavern",
            Self::GoldenHour => "Golden Hour",
        })
    }
}

/// Color tokens of one theme.
#[derive(Debug, Clone, Copy)]
pub struct Tokens {
    /// Page background.
    pub bg: Color,
    /// Side rail / top bar base.
    pub nav: Color,
    /// Cards and panels.
    pub surface: Color,
    /// Hovered / selected surfaces.
    pub surface_hi: Color,
    /// Inputs and wells.
    pub well: Color,
    pub border: Color,
    pub border_hi: Color,
    pub fg: Color,
    pub muted: Color,
    pub hint: Color,
    /// Primary call-to-action fill + its pressed lip.
    pub accent: Color,
    pub accent_hi: Color,
    pub accent_lip: Color,
    /// Focus rings, selection, links ("diamond").
    pub info: Color,
    pub warn: Color,
    pub danger: Color,
    pub danger_lip: Color,
    /// Standard button fill + lip.
    pub button: Color,
    pub button_hi: Color,
    pub button_lip: Color,
    /// Text on accent fills.
    pub on_accent: Color,
    /// Map canvas backdrop.
    pub map_bg: Color,
    pub dark: bool,
}

pub(super) const DEEPSLATE: Tokens = Tokens {
    bg: rgb(0x17181c),
    nav: rgb(0x111215),
    surface: rgb(0x1f2126),
    surface_hi: rgb(0x2a2d34),
    well: rgb(0x131418),
    border: rgb(0x2e3138),
    border_hi: rgb(0x4a4e58),
    fg: rgb(0xeceef1),
    muted: rgb(0xa3a8b2),
    hint: rgb(0x9299a6),
    accent: rgb(0x73c851),
    accent_hi: rgb(0x83da60),
    accent_lip: rgb(0x23561a),
    info: rgb(0x3fc8d8),
    warn: rgb(0xf2c14e),
    danger: rgb(0xd94444),
    danger_lip: rgb(0x6e1d1d),
    button: rgb(0x34373f),
    button_hi: rgb(0x40444d),
    button_lip: rgb(0x1a1c20),
    on_accent: rgb(0x0e1214),
    map_bg: rgb(0x0f1013),
    dark: true,
};

const OVERWORLD: Tokens = Tokens {
    bg: rgb(0xe8ebe3),
    nav: rgb(0xd5dacb),
    surface: rgb(0xf7f8f3),
    surface_hi: rgb(0xffffff),
    well: rgb(0xffffff),
    border: rgb(0xc2c8b7),
    border_hi: rgb(0x8e9783),
    fg: rgb(0x1b1f19),
    muted: rgb(0x4f564b),
    hint: rgb(0x57624e),
    accent: rgb(0x306b20),
    accent_hi: rgb(0x377f25),
    accent_lip: rgb(0x1d4d13),
    info: rgb(0x0c697b),
    warn: rgb(0xa86a00),
    danger: rgb(0xc23434),
    danger_lip: rgb(0x6e1414),
    button: rgb(0xd0d1d4),
    button_hi: rgb(0xe0e1e4),
    button_lip: rgb(0x58585a),
    on_accent: Color::WHITE,
    map_bg: rgb(0x2a2d27),
    dark: false,
};

const NETHER: Tokens = Tokens {
    bg: rgb(0x1a1113),
    nav: rgb(0x120b0c),
    surface: rgb(0x241619),
    surface_hi: rgb(0x321d22),
    well: rgb(0x140b0d),
    border: rgb(0x3e252b),
    border_hi: rgb(0x63383f),
    fg: rgb(0xf3e9e6),
    muted: rgb(0xc0a5a0),
    hint: rgb(0xb48d84),
    accent: rgb(0xf48649),
    accent_hi: rgb(0xff9e60),
    accent_lip: rgb(0x6b2a10),
    info: rgb(0xf2c14e),
    warn: rgb(0xf2c14e),
    danger: rgb(0xe23b4e),
    danger_lip: rgb(0x6e1420),
    button: rgb(0x3c252a),
    button_hi: rgb(0x4a2e34),
    button_lip: rgb(0x1a0d10),
    on_accent: rgb(0x0e1214),
    map_bg: rgb(0x0f0809),
    dark: true,
};

const END: Tokens = Tokens {
    bg: rgb(0x120f19),
    nav: rgb(0x0c0a11),
    surface: rgb(0x1b1725),
    surface_hi: rgb(0x262033),
    well: rgb(0x0e0b14),
    border: rgb(0x312a42),
    border_hi: rgb(0x524670),
    fg: rgb(0xf0ecf7),
    muted: rgb(0xb0a6c4),
    hint: rgb(0xa297bd),
    accent: rgb(0xb28aef),
    accent_hi: rgb(0xc29bf8),
    accent_lip: rgb(0x3d2470),
    info: rgb(0x6fe0c8),
    warn: rgb(0xe8dd8a),
    danger: rgb(0xe0566a),
    danger_lip: rgb(0x6a1a2a),
    button: rgb(0x2e2740),
    button_hi: rgb(0x3a3150),
    button_lip: rgb(0x120e1a),
    on_accent: rgb(0x0e1214),
    map_bg: rgb(0x0a0810),
    dark: true,
};

const CLASSIC: Tokens = Tokens {
    bg: rgb(0x1d2128),
    nav: rgb(0x16181e),
    surface: rgb(0x232830),
    surface_hi: rgb(0x2d333e),
    well: rgb(0x16181e),
    border: rgb(0x2c323a),
    border_hi: rgb(0x474e5a),
    fg: rgb(0xe8eaed),
    muted: rgb(0x9aa1ad),
    hint: rgb(0x939eac),
    accent: rgb(0x54abff),
    accent_hi: rgb(0x72baff),
    accent_lip: rgb(0x0f4d8f),
    info: rgb(0x54abff),
    warn: rgb(0xe0a030),
    danger: rgb(0xc04040),
    danger_lip: rgb(0x5a1d1d),
    button: rgb(0x2d333e),
    button_hi: rgb(0x384050),
    button_lip: rgb(0x14171c),
    on_accent: rgb(0x0e1214),
    map_bg: rgb(0x121418),
    dark: true,
};

/// Tint the entire surface ramp so panels, inputs, borders and button lips
/// keep their depth. Accent and focus colors stay independent of the tint.
fn tinted(light: bool, pigment: u32, accent: u32, focus: u32) -> Tokens {
    let base = if light { OVERWORLD } else { DEEPSLATE };
    let dye = |c| mix(c, rgb(pigment), 0.36);
    let accent = rgb(accent);
    Tokens {
        bg: dye(base.bg),
        nav: dye(base.nav),
        surface: dye(base.surface),
        surface_hi: dye(base.surface_hi),
        well: dye(base.well),
        border: dye(base.border),
        border_hi: dye(base.border_hi),
        button: dye(base.button),
        button_hi: dye(base.button_hi),
        button_lip: dye(base.button_lip),
        accent,
        accent_hi: mix(accent, Color::WHITE, if light { 0.06 } else { 0.18 }),
        accent_lip: mix(accent, Color::BLACK, 0.55),
        info: rgb(focus),
        map_bg: mix(base.map_bg, rgb(pigment), if light { 0.08 } else { 0.25 }),
        ..base
    }
}

/// Tokens of any theme, including inactive previews.
pub fn tokens_of(k: ThemeKind) -> Tokens {
    match k {
        ThemeKind::Deepslate => DEEPSLATE,
        ThemeKind::Overworld => OVERWORLD,
        ThemeKind::Nether => NETHER,
        ThemeKind::End => END,
        ThemeKind::Classic => CLASSIC,
        ThemeKind::Creeper => tinted(false, 0x173913, 0xa2e452, 0x6ee7c1),
        ThemeKind::EnderDragon => tinted(false, 0x2b094e, 0xf487fc, 0xb8a8ff),
        ThemeKind::Aether => tinted(true, 0xaee1ff, 0x1659a0, 0x006175),
        ThemeKind::CherryGrove => tinted(true, 0xffc5e0, 0x9e2857, 0x623f86),
        ThemeKind::DeepDark => tinted(false, 0x003145, 0x39e1ce, 0x82caff),
        ThemeKind::Badlands => tinted(false, 0x51210e, 0xffb16f, 0x86e0cd),
        ThemeKind::OceanMonument => tinted(false, 0x073367, 0x5ac6ff, 0x9fe7bb),
        ThemeKind::SnowyPeaks => tinted(true, 0xd8e1ff, 0x424e8e, 0x216277),
        ThemeKind::RedstoneCavern => tinted(false, 0x470e13, 0xff7373, 0xffbe83),
        ThemeKind::GoldenHour => tinted(false, 0x442248, 0xffcf5b, 0xff9cb4),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn theme_settings_round_trip() {
        let mut names = std::collections::HashSet::new();
        for theme in ThemeKind::ALL {
            assert!(names.insert(theme.to_string()));
            let saved = toml::to_string(&Settings { theme, ..Settings::default() }).unwrap();
            assert_eq!(toml::from_str::<Settings>(&saved).unwrap().theme, theme);
        }
    }

    #[test]
    fn text_contrast_in_each_palette() {
        for k in ThemeKind::ALL {
            let t = tokens_of(k);
            for (ink, background) in [(t.fg, t.bg), (t.fg, t.button_hi), (t.muted, t.nav),
                (t.muted, t.surface_hi), (t.hint, t.surface), (t.info, t.surface), (t.accent, t.surface),
                (t.on_accent, t.accent), (t.on_accent, t.accent_hi)] {
                let ratio = ink.relative_contrast(background);
                assert!(ratio >= 4.5, "{k} at {ratio:.2} with {ink:?} on {background:?}");
            }
        }
    }
}
