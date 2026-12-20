//! OMT's design system: theme presets as color tokens, plus the component styles built on them.
//!
//! Look: a modern take on Minecraft's in-game UI — solid block buttons
//! with a hard darker "lip" under them that collapses when pressed, crisp
//! 1-px borders, small radii, soft elevation on cards, gradient top bar.
//! Colors are named after Minecraft materials (grass accent, diamond info,
//! gold warning, redstone danger) but are OMT's own palette.
//!
//! Tokens are read through functions (`fg()`, `muted()`, …) so switching
//! the theme in Settings re-skins everything on the next frame.

use std::sync::RwLock;

use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector, border, gradient};
mod palettes;

pub use palettes::{ThemeKind, Tokens, tokens_of};

const fn rgb(v: u32) -> Color {
    Color::from_rgb((((v >> 16) & 0xff) as f32) / 255.0, (((v >> 8) & 0xff) as f32) / 255.0, ((v & 0xff) as f32) / 255.0)
}

static THEME: RwLock<(ThemeKind, Tokens)> = RwLock::new((ThemeKind::Deepslate, palettes::DEEPSLATE));

/// Switch the active theme (startup + Settings).
pub fn set_theme(k: ThemeKind) {
    if let Ok(mut t) = THEME.write() {
        *t = (k, tokens_of(k));
    }
}

pub fn theme_kind() -> ThemeKind {
    THEME.read().map(|t| t.0).unwrap_or_default()
}

/// Tokens of the active theme.
pub fn t() -> Tokens {
    THEME.read().map(|t| t.1).unwrap_or(palettes::DEEPSLATE)
}

pub fn fg() -> Color {
    t().fg
}
pub fn muted() -> Color {
    t().muted
}
pub fn hint() -> Color {
    t().hint
}
pub fn accent() -> Color {
    t().accent
}
pub fn info() -> Color {
    t().info
}
pub fn success() -> Color {
    t().accent
}
pub fn warn() -> Color {
    t().warn
}
pub fn danger() -> Color {
    t().danger
}

/// Button variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// Stone-grey block button.
    Standard,
    /// Accent call-to-action (grass green by default).
    Primary,
    /// Same as Primary (save / convert / open).
    Confirm,
    /// Redstone destructive action.
    Danger,
    /// Borderless — toolbar chips, tab closers.
    Ghost,
    /// Side-rail item (inactive).
    Nav,
    /// Side-rail item (active page).
    NavActive,
    /// Filter chip, off.
    Chip,
    /// Filter chip, on.
    ChipOn,
    /// A clickable card (world tiles, tool cards).
    Card,
    /// Map tool-rail button (square, quiet until hovered).
    Rail,
    /// Map tool-rail button, active tool / layer on.
    RailOn,
}

fn lip(fill: Color, hover: Color, lip: Color, status: button::Status, radius: f32) -> button::Style {
    let (bg, off) = match status {
        button::Status::Hovered => (hover, 3.0),
        button::Status::Pressed => (fill, 1.0),
        _ => (fill, 3.0),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: t().fg,
        border: border::rounded(radius).color(lip).width(1),
        shadow: Shadow { color: lip, offset: Vector::new(0.0, off), blur_radius: 0.0 },
        snap: true,
    }
}

pub fn button_style(kind: Btn) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let k = t();
        if matches!(status, button::Status::Disabled) && matches!(kind, Btn::Rail | Btn::RailOn) {
            return button::Style { text_color: k.hint, border: border::rounded(5), ..Default::default() };
        }
        if matches!(status, button::Status::Disabled) && !matches!(kind, Btn::Ghost | Btn::Nav | Btn::NavActive) {
            return button::Style {
                background: Some(Background::Color(k.surface)),
                text_color: k.hint,
                border: border::rounded(4).color(k.border).width(1),
                shadow: Shadow::default(),
                snap: true,
            };
        }
        let hovered = matches!(status, button::Status::Hovered);
        match kind {
            Btn::Standard => lip(k.button, k.button_hi, k.button_lip, status, 4.0),
            Btn::Primary | Btn::Confirm => {
                let mut s = lip(k.accent, k.accent_hi, k.accent_lip, status, 4.0);
                s.text_color = k.on_accent;
                s
            }
            Btn::Danger => {
                let mut s = lip(mix(k.danger, Color::BLACK, 0.20), mix(k.danger, Color::BLACK, 0.12), k.danger_lip, status, 4.0);
                s.text_color = Color::WHITE;
                s
            }
            Btn::Ghost => button::Style {
                background: hovered.then_some(Background::Color(k.surface_hi)),
                text_color: if hovered { k.fg } else { k.muted },
                border: border::rounded(4),
                ..Default::default()
            },
            Btn::Nav => button::Style {
                background: hovered.then_some(Background::Color(k.surface)),
                text_color: if hovered { k.fg } else { k.muted },
                border: border::rounded(6),
                ..Default::default()
            },
            Btn::NavActive => button::Style {
                background: Some(Background::Color(k.surface_hi)),
                text_color: k.fg,
                border: border::rounded(6).color(k.border).width(1),
                ..Default::default()
            },
            Btn::Chip => button::Style {
                background: Some(Background::Color(if hovered { k.surface_hi } else { k.surface })),
                text_color: if hovered { k.fg } else { k.muted },
                border: border::rounded(14).color(k.border).width(1),
                ..Default::default()
            },
            Btn::ChipOn => button::Style {
                background: Some(Background::Color(k.info.scale_alpha(0.18))),
                text_color: k.fg,
                border: border::rounded(14).color(k.info).width(1),
                ..Default::default()
            },
            Btn::Card => button::Style {
                background: Some(Background::Color(if hovered { k.surface_hi } else { k.surface })),
                text_color: k.fg,
                border: border::rounded(8).color(if hovered { k.border_hi } else { k.border }).width(1),
                shadow: Shadow { color: Color::BLACK.scale_alpha(if hovered { 0.45 } else { 0.25 }), offset: Vector::new(0.0, if hovered { 6.0 } else { 2.0 }), blur_radius: if hovered { 16.0 } else { 6.0 } },
                snap: true,
            },
            Btn::Rail => button::Style {
                background: hovered.then_some(Background::Color(k.surface_hi)),
                text_color: if hovered { k.fg } else { k.muted },
                border: border::rounded(5).color(if hovered { k.border } else { Color::TRANSPARENT }).width(1),
                ..Default::default()
            },
            Btn::RailOn => button::Style {
                background: Some(Background::Color(k.info.scale_alpha(if hovered { 0.28 } else { 0.20 }))),
                text_color: k.fg,
                border: border::rounded(5).color(k.info).width(1),
                ..Default::default()
            },
        }
    }
}

fn mix(a: Color, b: Color, f: f32) -> Color {
    Color::from_rgba(a.r + (b.r - a.r) * f, a.g + (b.g - a.g) * f, a.b + (b.b - a.b) * f, a.a)
}

/// Elevated card.
pub fn card() -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let k = t();
        container::Style {
            background: Some(Background::Color(k.surface)),
            text_color: Some(k.fg),
            border: border::rounded(8).color(k.border).width(1),
            shadow: Shadow { color: Color::BLACK.scale_alpha(0.25), offset: Vector::new(0.0, 2.0), blur_radius: 6.0 },
            snap: true,
        }
    }
}

/// Flat card (no blur shadow) for dense side panels.
pub fn card_flat() -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let k = t();
        container::Style { background: Some(Background::Color(k.surface)), text_color: Some(k.fg), border: border::rounded(8).color(k.border).width(1), ..Default::default() }
    }
}

/// Selected card / active chip (info-colored border).
pub fn card_selected() -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let k = t();
        container::Style {
            background: Some(Background::Color(k.surface_hi)),
            text_color: Some(k.fg),
            border: border::rounded(6).color(k.info).width(1),
            ..Default::default()
        }
    }
}

/// Text input (well background, diamond focus ring).
pub fn input() -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let k = t();
        let line = match status {
            text_input::Status::Focused { .. } => k.info,
            text_input::Status::Hovered => k.border_hi,
            _ => k.border,
        };
        text_input::Style { background: Background::Color(k.well), border: border::rounded(6).color(line).width(1), icon: k.muted, placeholder: k.hint, value: k.fg, selection: k.info.scale_alpha(0.35) }
    }
}

/// Flat panel (session headers, side panels).
pub fn panel() -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let k = t();
        container::Style { background: Some(Background::Color(k.surface)), text_color: Some(k.fg), border: Border { color: k.border, width: 1.0, radius: 0.0.into() }, ..Default::default() }
    }
}

/// The side navigation rail.
pub fn rail() -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let k = t();
        container::Style { background: Some(Background::Color(k.nav)), text_color: Some(k.fg), border: Border { color: k.border, width: 1.0, radius: 0.0.into() }, ..Default::default() }
    }
}

/// The top navigation bar: a subtle vertical gradient over the nav color.
pub fn topbar() -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let k = t();
        let g = gradient::Linear::new(std::f32::consts::PI).add_stop(0.0, mix(k.nav, k.surface, 0.55)).add_stop(1.0, k.nav);
        container::Style { background: Some(Background::Gradient(g.into())), text_color: Some(k.fg), border: Border { color: k.border, width: 1.0, radius: 0.0.into() }, ..Default::default() }
    }
}

/// Page background.
pub fn page() -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style { background: Some(Background::Color(t().bg)), text_color: Some(t().fg), ..Default::default() }
}

/// Small colored badge (edition / launcher / status pills).
pub fn badge(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(color.scale_alpha(0.18))),
        text_color: Some(mix(color, t().fg, if t().dark { 0.25 } else { 0.0 })),
        border: border::rounded(10).color(color.scale_alpha(0.55)).width(1),
        ..Default::default()
    }
}

/// Solid badge for use on top of images.
pub fn badge_solid(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(mix(color, Color::BLACK, 0.25))),
        text_color: Some(Color::WHITE),
        border: border::rounded(10).color(mix(color, Color::WHITE, 0.3)).width(1),
        shadow: Shadow { color: Color::BLACK.scale_alpha(0.4), offset: Vector::new(0.0, 1.0), blur_radius: 3.0 },
        snap: true,
    }
}

/// Semi-transparent scrim over art (hero text, map HUD).
pub fn scrim(alpha: f32) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(Color::BLACK.scale_alpha(alpha))),
        text_color: Some(Color::WHITE),
        border: border::rounded(8),
        ..Default::default()
    }
}

/// The "ALPHA" pill for experimental features.
pub fn alpha_badge<'a, M: 'a>() -> iced::Element<'a, M> {
    container(iced::widget::text("ALPHA").size(10).font(BOLD)).padding([1, 7]).style(badge(rgb(0xf2913d))).into()
}

/// Edition badge colors.
pub fn java_color() -> Color {
    rgb(0xe07b39)
}
pub fn bedrock_color() -> Color {
    rgb(0x5aa9e6)
}

pub(crate) fn version_label(w: &omt_world::WorldSummary) -> String {
    if let Some(dv) = w.java_data_version {
        match crate::dictionary::data_version_name(i64::from(dv)) {
            Some(name) => format!("{name} · DataVersion {dv}"),
            None => format!("DataVersion {dv}"),
        }
    } else if let Some(v) = w.bedrock_last_opened {
        format!("{}.{}.{}", v[0], v[1], v[2])
    } else {
        "unknown version".into()
    }
}

/// The iced theme for built-in widgets (pick lists, togglers, sliders,
/// scrollbars) derived from the active tokens.
pub(crate) fn omnitheme() -> Theme {
    let k = t();
    Theme::custom("OmniMCTools", iced::theme::Palette { background: k.bg, text: k.fg, primary: k.info, success: k.accent, warning: k.warn, danger: k.danger })
}

/// Bold variant of the default font (headings).
pub const BOLD: iced::Font = iced::Font { weight: iced::font::Weight::Bold, ..iced::Font::DEFAULT };
