//! Design tokens. Every colour, radius and type size in the UI comes from here.

use gpui_kit::*;
use std::borrow::Cow;
use std::sync::Arc;

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

pub const R_CHIP: f32 = 6.0;
pub const R_CONTROL: f32 = 8.0;
pub const R_CARD: f32 = 12.0;

pub const T_LABEL: f32 = 10.0;
pub const T_MONO: f32 = 11.0;
pub const T_BODY: f32 = 12.0;
pub const T_TITLE: f32 = 13.0;
pub const T_LOGO: f32 = 14.0;
pub const T_GAUGE: f32 = 22.0;
pub const T_KPI: f32 = 34.0;

/// Letter spacing of the uppercase mono labels, and the width of a space in them.
pub const TRACKING: f32 = 1.1;
pub const TRACKING_SPACE: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    pub bg: u32,
    pub surface: u32,
    pub surface_hi: u32,
    pub recessed: u32,
    pub divider: u32,
    pub border_card: u32,
    pub text: u32,
    pub muted: u32,
    /// Quietest text colour: table headers, axis labels, hints. Still readable at 10 px.
    pub faint: u32,
    pub dot: u32,
    /// Marks only (ticks, guide lines). Too low in contrast for text.
    pub dot_dim: u32,
    pub dot_empty: u32,
    pub land: u32,
    pub accent: u32,
    /// The accent for small text. Same hue; darker on light so 10 px labels stay readable.
    pub accent_text: u32,
    /// Alpha of the tint behind a status pill.
    pub pill_alpha: u32,
    pub positive: u32,
    pub warning: u32,
    pub shadow: u32,
    pub highlight: u32,
}

impl Global for Tokens {}

impl Tokens {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: 0x0A0A0A,
            surface: 0x141414,
            surface_hi: 0x1C1C1C,
            recessed: 0x070707,
            divider: 0x1C1C1C,
            border_card: 0x2A2A2A,
            text: 0xF5F5F5,
            muted: 0xA6A6AB,
            faint: 0x848488,
            dot: 0x808080,
            dot_dim: 0x565656,
            dot_empty: 0x2D2D2D,
            land: 0x3A3A3A,
            accent: 0xFF6B1A,
            accent_text: 0xFF6B1A,
            pill_alpha: 0x24,
            positive: 0x6FBF8B,
            warning: 0xD9A441,
            shadow: 0x00000059,
            highlight: 0xFFFFFF0D,
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg: 0xF3F3F1,
            surface: 0xFFFFFF,
            surface_hi: 0xECECEA,
            recessed: 0xEDEDEB,
            divider: 0xE5E5E3,
            border_card: 0xD2D2D0,
            text: 0x121212,
            muted: 0x5E5E64,
            faint: 0x6B6B6F,
            dot: 0x5A5A5A,
            dot_dim: 0x9A9A9A,
            dot_empty: 0xCFCFCD,
            land: 0xCCCCCA,
            accent: 0xE8590C,
            accent_text: 0xAD3F08,
            pill_alpha: 0x14,
            positive: 0x1F6B3F,
            warning: 0x7A5408,
            shadow: 0x0000001F,
            highlight: 0xFFFFFFB3,
        }
    }
}

pub fn hex(c: u32) -> Hsla {
    rgb(c).into()
}

pub fn hexa(c: u32) -> Hsla {
    rgba(c).into()
}

pub fn bgra(c: u32) -> [u8; 4] {
    [(c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8, 0xFF]
}

pub fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

pub fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Light.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Medium.ttf").as_slice()),
    ];
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        log::error!("could not register bundled fonts: {err:#}");
    }
}
