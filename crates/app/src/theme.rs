//! The looks. Every colour token of the `Theme` global comes from a
//! `Palette`, which is plain data: a look (Day, Night, Saffron, or Auto,
//! which follows the clock), optionally re-tinted with the owner's accent.
//! A brand kit's looks are drawn by hand below; a brand pack's are derived
//! from its four colours (`derived`), with the same contrast rules.
//! Density, text size and motion are separate knobs (`apply_feel`).

use slint::{Color, ComponentHandle};

use crate::{AppWindow, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Day,
    Night,
    Saffron,
    /// Day from 07:00 to 19:00, Night otherwise.
    Auto,
}

impl Look {
    pub const ALL: [Look; 4] = [Look::Day, Look::Night, Look::Saffron, Look::Auto];

    pub fn from_name(name: &str) -> Look {
        match name {
            "night" => Look::Night,
            "saffron" => Look::Saffron,
            "auto" => Look::Auto,
            _ => Look::Day,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Look::Day => "day",
            Look::Night => "night",
            Look::Saffron => "saffron",
            Look::Auto => "auto",
        }
    }

    /// The look to show at `hour` (0–23, local time).
    pub fn at(self, hour: u32) -> Look {
        match self {
            Look::Auto if (7..19).contains(&hour) => Look::Day,
            Look::Auto => Look::Night,
            other => other,
        }
    }
}

/// Accent colours offered in Settings (the look's own comes first).
pub fn accents() -> [u32; 8] {
    if crate::brand::colors().is_some() { PACK_ACCENTS } else { ACCENTS }
}

/// A brand pack's: its own primary comes first (the look's), then these.
const PACK_ACCENTS: [u32; 8] = [0x1F7A8C, 0x2F6BDB, 0x7A5AC8, 0xB23A48, 0x2E7D4F, 0xB7791F, 0xC94C00, 0x3C4655];

/// A brand kit's.
pub const ACCENTS: [u32; 8] = match crate::brand::KIT {
    // Şehir Cafe: their green first; never Smart Food's orange.
    crate::brand::Kit::Shehir => [0x1E7B4F, 0x1F7A8C, 0x2F6BDB, 0x7A5AC8, 0xB23A48, 0x8A5A3C, 0xB7791F, 0x3C4655],
    // Sultan Tandir: their bread-crust brown first.
    crate::brand::Kit::Sultan => [0x6B3F1D, 0x1F7A8C, 0x2F6BDB, 0x7A5AC8, 0xB23A48, 0x2E7D4F, 0xB7791F, 0x3C4655],
    crate::brand::Kit::SmartFood => [0x0E8655, 0xC94C00, 0x2F6BDB, 0x7A5AC8, 0xD23B3B, 0x1F9AA0, 0xC08A00, 0x3C4655],
};

/// Every colour token, as 0xRRGGBB (or 0xRRGGBBAA when it has alpha).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub canvas: u32,
    pub sunken: u32,
    pub surface: u32,
    pub raised: u32,
    pub scrim: u32,
    pub line: u32,
    pub line_strong: u32,
    pub text: u32,
    pub text_2: u32,
    pub text_3: u32,
    pub ink: u32,
    pub ink_2: u32,
    pub text_on_ink: u32,
    /// The dark frame: top bar and category rail.
    pub chrome: u32,
    pub chrome_2: u32,
    pub on_chrome: u32,
    pub on_chrome_2: u32,
    pub accent: u32,
    pub accent_pressed: u32,
    pub accent_soft: u32,
    pub accent_text: u32,
    pub text_on_accent: u32,
    /// What is chosen or waiting on the frame (the accent, unless the frame
    /// is the accent's own colour).
    pub highlight: u32,
    pub highlight_soft: u32,
    pub text_on_highlight: u32,
    pub success: u32,
    pub success_soft: u32,
    pub warning: u32,
    pub warning_soft: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub info: u32,
    pub info_soft: u32,
    pub coin: u32,
    pub coin_soft: u32,
    pub shadow: u32,
}

// Day: the old till's cool, crisp neutrals (white cards on a grey-blue
// canvas, hairline borders, near-black text), and the Smart Food orange
// (white on it is 4.66:1) for the one main action. Green is for money taken.
const DAY: Palette = Palette {
    dark: false,
    canvas: 0xF4F6F8,
    sunken: 0xECEFF3,
    surface: 0xFFFFFF,
    raised: 0xFFFFFF,
    scrim: 0x0F172299,
    line: 0xE4E7EC,
    line_strong: 0xD3D8E0,
    text: 0x0F1722,
    text_2: 0x586172,
    text_3: 0x8A929E,
    ink: 0x0F1722,
    ink_2: 0x1D2633,
    text_on_ink: 0xFFFFFF,
    chrome: 0xFFFFFF,
    chrome_2: 0xF1F4F7,
    on_chrome: 0x0F1722,
    on_chrome_2: 0x586172,
    accent: 0xC94C00,
    accent_pressed: 0xA84200,
    accent_soft: 0xFFEADB,
    accent_text: 0xB34300,
    text_on_accent: 0xFFFFFF,
    highlight: 0xC94C00,
    highlight_soft: 0xFFEADB,
    text_on_highlight: 0xFFFFFF,
    success: 0x0E8655,
    success_soft: 0xDCF2E7,
    warning: 0xB86E00,
    warning_soft: 0xFDF0D5,
    danger: 0xD23B3B,
    danger_soft: 0xFBE3E1,
    info: 0x2F6BDB,
    info_soft: 0xE2EBFC,
    coin: 0xE0A100,
    coin_soft: 0xFFF3CC,
    shadow: 0x0F172214,
};

const NIGHT: Palette = Palette {
    dark: true,
    canvas: 0x0E1117,
    sunken: 0x090B10,
    surface: 0x161A22,
    raised: 0x1C212B,
    scrim: 0x000000A6,
    line: 0x252B36,
    line_strong: 0x343C4A,
    text: 0xEEF1F5,
    text_2: 0xA7B0BE,
    text_3: 0x6F7A8B,
    ink: 0x1E2533,
    ink_2: 0x273046,
    text_on_ink: 0xFFFFFF,
    chrome: 0x090B0F,
    chrome_2: 0x1A1E26,
    on_chrome: 0xFFFFFF,
    on_chrome_2: 0x8D96A5,
    accent: 0xFF7A2E,
    accent_pressed: 0xE5661C,
    accent_soft: 0x3A2112,
    accent_text: 0xFF9A5C,
    text_on_accent: 0x1A0B00,
    highlight: 0xFF7A2E,
    highlight_soft: 0x3A2112,
    text_on_highlight: 0x1A0B00,
    success: 0x22B47A,
    success_soft: 0x133628,
    warning: 0xE5A23A,
    warning_soft: 0x3A2C14,
    danger: 0xF26464,
    danger_soft: 0x3A1A1C,
    info: 0x6EA2FF,
    info_soft: 0x17243D,
    coin: 0xF0B429,
    coin_soft: 0x3A2E0A,
    shadow: 0x00000066,
};

// Charcoal: the bold look, a charcoal frame (top bar and rail) around the
// same warm paper. Kept under the old "saffron" key, so saved settings stay.
const SAFFRON: Palette = Palette { chrome: 0x16181D, chrome_2: 0x262A33, on_chrome: 0xFFFFFF, on_chrome_2: 0x9BA2AE, ..DAY };

// Şehir Cafe (ALPHA_POS_BRAND_KIT=shehir): their green frame around warm
// ivory paper, the green for the one main action (white on it is 9.9:1) and
// their gold for what is chosen on the frame. Colours from their artboards:
// green #00493B, gold #FFCF78.
const SHEHIR_DAY: Palette = Palette {
    dark: false,
    canvas: 0xF5F1E8,
    sunken: 0xECE6D8,
    surface: 0xFFFFFF,
    raised: 0xFFFFFF,
    scrim: 0x0A1F1A99,
    line: 0xE4DCCB,
    line_strong: 0xD2C8B3,
    text: 0x13241F,
    text_2: 0x4F5E58,
    text_3: 0x85908A,
    ink: 0x0B3A30,
    ink_2: 0x125043,
    text_on_ink: 0xFFFFFF,
    chrome: 0x00493B,
    chrome_2: 0x0F5B4B,
    on_chrome: 0xFFFFFF,
    on_chrome_2: 0xAFCBC1,
    accent: 0x00493B,
    accent_pressed: 0x00382D,
    accent_soft: 0xDDEBE4,
    accent_text: 0x00614D,
    text_on_accent: 0xFFFFFF,
    highlight: 0xFFCF78,
    highlight_soft: 0xFFF1D6,
    text_on_highlight: 0x00382D,
    success: 0x1A8752,
    success_soft: 0xDBF0E3,
    warning: 0xB06A00,
    warning_soft: 0xFBEFD6,
    danger: 0xC8372F,
    danger_soft: 0xF9E2DF,
    info: 0x2F6BDB,
    info_soft: 0xE2EBFC,
    // No Smart Coin here: these mark priority orders, in Şehir's gold.
    coin: 0xD9A23A,
    coin_soft: 0xFFF1D6,
    shadow: 0x0B2A2214,
};

// Night: the frame goes deep green, the paper near-black green, and the main
// action turns gold (green on near-black would not read).
const SHEHIR_NIGHT: Palette = Palette {
    dark: true,
    canvas: 0x0A1613,
    sunken: 0x06100D,
    surface: 0x11201B,
    raised: 0x172923,
    scrim: 0x000000A6,
    line: 0x20352D,
    line_strong: 0x2D463C,
    text: 0xEEF3EF,
    text_2: 0xA8BAB1,
    text_3: 0x6F857B,
    ink: 0x1A3B31,
    ink_2: 0x23493E,
    text_on_ink: 0xFFFFFF,
    chrome: 0x05241D,
    chrome_2: 0x0F372D,
    on_chrome: 0xFFFFFF,
    on_chrome_2: 0x8DB0A3,
    accent: 0xFFCF78,
    accent_pressed: 0xF0BC5C,
    accent_soft: 0x33301F,
    accent_text: 0xFFD88E,
    text_on_accent: 0x00382D,
    highlight: 0xFFCF78,
    highlight_soft: 0x33301F,
    text_on_highlight: 0x00382D,
    success: 0x2DB67A,
    success_soft: 0x123528,
    warning: 0xE5A23A,
    warning_soft: 0x3A2C14,
    danger: 0xF26464,
    danger_soft: 0x3A1A1C,
    info: 0x6EA2FF,
    info_soft: 0x17243D,
    coin: 0xF0B84A,
    coin_soft: 0x3A2E0A,
    shadow: 0x00000066,
};

// Light: the same paper in a light frame (the look kept under the old
// "saffron" key, as Smart Food's Charcoal is).
const SHEHIR_LIGHT: Palette =
    Palette { chrome: 0xFFFDF8, chrome_2: 0xF2ECDF, on_chrome: 0x13241F, on_chrome_2: 0x5A6962, ..SHEHIR_DAY };

// Sultan Tandir (ALPHA_POS_BRAND_KIT=sultan): the deep chocolate of their
// badge's frame around cream paper, a bread-crust brown for the one main
// action and their gold for what is chosen on the frame. Colours from their
// logo: chocolate #2A1A10, gold #D9A441, cream #F6EBD9.
const SULTAN_DAY: Palette = Palette {
    dark: false,
    canvas: 0xF7F0E4,
    sunken: 0xEFE5D4,
    surface: 0xFFFFFF,
    raised: 0xFFFFFF,
    scrim: 0x1A100999,
    line: 0xE9DDC9,
    line_strong: 0xD7C7AD,
    text: 0x24170E,
    text_2: 0x5C4A3C,
    text_3: 0x8E7C6C,
    ink: 0x2A1A10,
    ink_2: 0x3D2717,
    text_on_ink: 0xFFFFFF,
    chrome: 0x2A1A10,
    chrome_2: 0x3E2818,
    on_chrome: 0xFFFFFF,
    on_chrome_2: 0xCDB89E,
    accent: 0x6B3F1D,
    accent_pressed: 0x553116,
    accent_soft: 0xF3E6D6,
    accent_text: 0x7A4720,
    text_on_accent: 0xFFFFFF,
    highlight: 0xD9A441,
    highlight_soft: 0xFBEFD5,
    text_on_highlight: 0x2A1A10,
    success: 0x1A8752,
    success_soft: 0xDBF0E3,
    warning: 0xB06A00,
    warning_soft: 0xFBEFD6,
    danger: 0xC8372F,
    danger_soft: 0xF9E2DF,
    info: 0x2F6BDB,
    info_soft: 0xE2EBFC,
    // No Smart Coin here: these mark priority orders, in their gold.
    coin: 0xC08A2E,
    coin_soft: 0xFBEFD5,
    shadow: 0x2A1A1014,
};

// Night: a near-black brown, the main action in their gold.
const SULTAN_NIGHT: Palette = Palette {
    dark: true,
    canvas: 0x15100C,
    sunken: 0x0E0A07,
    surface: 0x1E1712,
    raised: 0x261D17,
    scrim: 0x000000A6,
    line: 0x33281F,
    line_strong: 0x463729,
    text: 0xF4EDE4,
    text_2: 0xBFAE9C,
    text_3: 0x8A7A6A,
    ink: 0x3A2A1D,
    ink_2: 0x4A3626,
    text_on_ink: 0xFFFFFF,
    chrome: 0x1A100A,
    chrome_2: 0x2E2016,
    on_chrome: 0xFFFFFF,
    on_chrome_2: 0xBBA58C,
    accent: 0xD9A441,
    accent_pressed: 0xC4902F,
    accent_soft: 0x3A2E1A,
    accent_text: 0xE8BC66,
    text_on_accent: 0x2A1A10,
    highlight: 0xD9A441,
    highlight_soft: 0x3A2E1A,
    text_on_highlight: 0x2A1A10,
    success: 0x2DB67A,
    success_soft: 0x123528,
    warning: 0xE5A23A,
    warning_soft: 0x3A2C14,
    danger: 0xF26464,
    danger_soft: 0x3A1A1C,
    info: 0x6EA2FF,
    info_soft: 0x17243D,
    coin: 0xF0B84A,
    coin_soft: 0x3A2E0A,
    shadow: 0x00000066,
};

// Light (their default): the same paper in a light frame.
const SULTAN_LIGHT: Palette =
    Palette { chrome: 0xFFFDF8, chrome_2: 0xF3EADB, on_chrome: 0x24170E, on_chrome_2: 0x6A5848, ..SULTAN_DAY };

/// The palette of a look (Auto must be resolved first with `Look::at`): the
/// brand pack's, else this build's brand kit's.
pub fn palette(look: Look) -> Palette {
    if let Some(c) = crate::brand::colors() {
        return derived(&c, look);
    }
    match (crate::brand::KIT, look) {
        (crate::brand::Kit::Shehir, Look::Night) => SHEHIR_NIGHT,
        (crate::brand::Kit::Shehir, Look::Saffron) => SHEHIR_LIGHT,
        (crate::brand::Kit::Shehir, Look::Day | Look::Auto) => SHEHIR_DAY,
        (crate::brand::Kit::Sultan, Look::Night) => SULTAN_NIGHT,
        (crate::brand::Kit::Sultan, Look::Saffron) => SULTAN_LIGHT,
        (crate::brand::Kit::Sultan, Look::Day | Look::Auto) => SULTAN_DAY,
        (crate::brand::Kit::SmartFood, Look::Night) => NIGHT,
        (crate::brand::Kit::SmartFood, Look::Saffron) => SAFFRON,
        (crate::brand::Kit::SmartFood, Look::Day | Look::Auto) => DAY,
    }
}

/// Re-tints a palette's accent family around `accent`, keeping text on it
/// readable and the soft tint quiet on both light and dark looks.
pub fn tinted(mut p: Palette, accent: u32) -> Palette {
    let light_text = luminance(accent) < 0.30;
    p.accent = accent;
    p.accent_pressed = mix(accent, 0x000000, 0.16);
    p.text_on_accent = if light_text { 0xFFFFFF } else { mix(accent, 0x000000, 0.85) };
    if p.dark {
        p.accent_soft = mix(accent, p.surface, 0.78);
        p.accent_text = mix(accent, 0xFFFFFF, 0.35);
    } else {
        p.accent_soft = mix(accent, 0xFFFFFF, 0.86);
        p.accent_text = mix(accent, 0x000000, 0.25);
    }
    // The frame's highlight is the accent in Smart Food's kit and in a pack
    // of one colour; Şehir (and a pack with a second colour) keeps its own
    // whatever the buttons are.
    let follows = match crate::brand::colors() {
        Some(c) => !c.two_tone(),
        None => crate::brand::KIT == crate::brand::Kit::SmartFood,
    };
    if follows {
        p.highlight = p.accent;
        p.highlight_soft = p.accent_soft;
        p.text_on_highlight = p.text_on_accent;
    }
    p
}

/// The look's palette (with Auto resolved for `hour`) and the owner's accent.
pub fn resolve(look: Look, accent: Option<u32>, hour: u32) -> Palette {
    let p = palette(look.at(hour));
    accent.map_or(p, |a| tinted(p, a))
}

pub fn apply_palette(ui: &AppWindow, p: &Palette) {
    set_palette(&ui.global::<Theme>(), p);
}

/// Sets every token of a window's `Theme` (each window has its own copy).
pub fn set_palette(t: &Theme<'_>, p: &Palette) {
    t.set_dark(p.dark);
    t.set_canvas(hex(p.canvas));
    t.set_sunken(hex(p.sunken));
    t.set_surface(hex(p.surface));
    t.set_raised(hex(p.raised));
    t.set_scrim(rgba(p.scrim));
    t.set_line(hex(p.line));
    t.set_line_strong(hex(p.line_strong));
    t.set_text(hex(p.text));
    t.set_text_2(hex(p.text_2));
    t.set_text_3(hex(p.text_3));
    t.set_ink(hex(p.ink));
    t.set_ink_2(hex(p.ink_2));
    t.set_text_on_ink(hex(p.text_on_ink));
    t.set_chrome(hex(p.chrome));
    t.set_chrome_dark(luminance(p.chrome) < 0.3);
    t.set_chrome_2(hex(p.chrome_2));
    t.set_on_chrome(hex(p.on_chrome));
    t.set_on_chrome_2(hex(p.on_chrome_2));
    t.set_accent(hex(p.accent));
    t.set_accent_pressed(hex(p.accent_pressed));
    t.set_accent_soft(hex(p.accent_soft));
    t.set_accent_text(hex(p.accent_text));
    t.set_text_on_accent(hex(p.text_on_accent));
    t.set_highlight(hex(p.highlight));
    t.set_highlight_soft(hex(p.highlight_soft));
    t.set_text_on_highlight(hex(p.text_on_highlight));
    t.set_success(hex(p.success));
    t.set_success_soft(hex(p.success_soft));
    t.set_warning(hex(p.warning));
    t.set_warning_soft(hex(p.warning_soft));
    t.set_danger(hex(p.danger));
    t.set_danger_soft(hex(p.danger_soft));
    t.set_info(hex(p.info));
    t.set_info_soft(hex(p.info_soft));
    t.set_coin(hex(p.coin));
    t.set_coin_soft(hex(p.coin_soft));
    t.set_shadow(rgba(p.shadow));
}

/// Applies a fixed look (snapshots, demos).
pub fn apply_look(ui: &AppWindow, look: Look) {
    apply_palette(ui, &palette(look.at(12)));
}

pub fn apply_feel(ui: &AppWindow, density: f32, font_scale: f32, motion: f32) {
    let t = ui.global::<Theme>();
    t.set_user_density(density.clamp(0.8, 1.3));
    t.set_user_font_scale(font_scale.clamp(0.85, 1.35));
    t.set_motion(motion.clamp(0.0, 1.0));
}

/// 0xRRGGBBAA, always with alpha (a mostly transparent black like
/// 0x000000A6 is numerically small, so `hex` cannot tell it apart from RGB).
pub fn rgba(v: u32) -> Color {
    Color::from_argb_u8((v & 0xFF) as u8, (v >> 24) as u8, (v >> 16 & 0xFF) as u8, (v >> 8 & 0xFF) as u8)
}

/// 0xRRGGBB, or 0xRRGGBBAA when the value is larger than 24 bits. Colours
/// that may start with 00 and carry alpha go through `rgba`.
pub fn hex(v: u32) -> Color {
    if v > 0xFF_FFFF {
        Color::from_argb_u8((v & 0xFF) as u8, (v >> 24) as u8, (v >> 16 & 0xFF) as u8, (v >> 8 & 0xFF) as u8)
    } else {
        Color::from_rgb_u8((v >> 16) as u8, (v >> 8 & 0xFF) as u8, (v & 0xFF) as u8)
    }
}

/// "#36db33" (as the till stores category colours) -> a colour.
pub fn parse_hex(text: &str) -> Option<Color> {
    parse_rgb(text).map(hex)
}

/// "#36db33" -> 0x36DB33.
pub fn parse_rgb(text: &str) -> Option<u32> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 {
        return None;
    }
    u32::from_str_radix(t, 16).ok()
}

/// 0x36DB33 -> "#36DB33".
pub fn rgb_text(v: u32) -> String {
    format!("#{:06X}", v & 0xFF_FFFF)
}

fn channels(v: u32) -> [f32; 3] {
    [(v >> 16 & 0xFF) as f32, (v >> 8 & 0xFF) as f32, (v & 0xFF) as f32]
}

/// `a` moved `t` of the way towards `b` (RGB only).
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (x, y) = (channels(a), channels(b & 0xFF_FFFF));
    let c = |i: usize| ((x[i] + (y[i] - x[i]) * t).round().clamp(0.0, 255.0)) as u32;
    c(0) << 16 | c(1) << 8 | c(2)
}

/// Relative luminance (WCAG): 0 = black, 1 = white.
pub fn luminance(v: u32) -> f32 {
    let lin = |c: f32| {
        let c = c / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let [r, g, b] = channels(v);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// The contrast ratio of two colours (WCAG): 1 (none) to 21 (black on white).
pub fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a) + 0.05, luminance(b) + 0.05);
    x.max(y) / x.min(y)
}

/// White or near-black, whichever reads better on `bg`.
pub fn readable_on(bg: u32) -> u32 {
    if contrast(0xFFFFFF, bg) >= contrast(INK, bg) { 0xFFFFFF } else { INK }
}

/// `prefer` if it reads on `bg` at `ratio`, else white or near-black.
fn text_on(bg: u32, prefer: u32, ratio: f32) -> u32 {
    if contrast(prefer, bg) >= ratio { prefer } else { readable_on(bg) }
}

/// `c` darkened, as little as needed, to read on `bg` at `ratio`.
pub fn darken_until(c: u32, bg: u32, ratio: f32) -> u32 {
    shift_until(c, 0x000000, bg, ratio)
}

/// `c` lightened, as little as needed, to read on `bg` at `ratio`.
pub fn lighten_until(c: u32, bg: u32, ratio: f32) -> u32 {
    shift_until(c, 0xFFFFFF, bg, ratio)
}

fn shift_until(c: u32, towards: u32, bg: u32, ratio: f32) -> u32 {
    (0..=40).map(|i| mix(c, towards, i as f32 / 40.0)).find(|&v| contrast(v, bg) >= ratio).unwrap_or(towards)
}

/// The near-black text of the derived looks.
const INK: u32 = 0x111418;

/// A colour a button can carry text on: `c`, unless neither white nor
/// near-black reads on it at 4.5:1 (a mid gray), then darkened until white
/// does (`lighter`: lightened until near-black does, on a dark frame).
fn button(c: u32, lighter: bool) -> u32 {
    if contrast(0xFFFFFF, c).max(contrast(INK, c)) >= 4.5 {
        c
    } else if lighter {
        lighten_until(c, INK, 4.5)
    } else {
        darken_until(c, 0xFFFFFF, 4.5)
    }
}

/// A brand pack's palette for a look, from its four colours. Light by
/// default: the pack's paper for the canvas, white cards and frame, the
/// primary for the one main action and the prices; Night: deep surfaces
/// tinted with the primary, and the main action in whichever brand colour
/// reads on them; Charcoal (the "saffron" key): Day in a dark frame. Text
/// on every colour reaches 4.5:1 (on a card 7:1).
pub fn derived(c: &crate::brand::Colors, look: Look) -> Palette {
    match look {
        Look::Night => derived_night(c),
        Look::Saffron => {
            let day = derived_day(c);
            let chrome = mix(0x16181D, c.primary, 0.08);
            let highlight = button(lighten_until(c.accent, chrome, 3.0), true);
            Palette {
                chrome,
                chrome_2: mix(chrome, 0xFFFFFF, 0.08),
                on_chrome: 0xFFFFFF,
                on_chrome_2: mix(0xFFFFFF, chrome, 0.38),
                highlight,
                highlight_soft: mix(highlight, chrome, 0.75),
                text_on_highlight: text_on(highlight, if c.two_tone() { darken_until(c.primary, highlight, 4.5) } else { c.on_primary }, 4.5),
                ..day
            }
        }
        Look::Day | Look::Auto => derived_day(c),
    }
}

fn derived_day(c: &crate::brand::Colors) -> Palette {
    let paper = c.paper;
    let text = mix(INK, c.primary, 0.10);
    let text = darken_until(text, 0xFFFFFF, 12.0);
    let text_2 = darken_until(mix(text, 0xFFFFFF, 0.32), 0xFFFFFF, 5.5);
    // The main action: the primary, darkened only if it would vanish on white.
    let accent = button(if contrast(c.primary, 0xFFFFFF) < 1.3 { darken_until(c.primary, 0xFFFFFF, 1.3) } else { c.primary }, false);
    let ink = if luminance(c.primary) < 0.08 && contrast(c.primary, 0xFFFFFF) >= 7.0 { c.primary } else { text };
    let highlight = if c.two_tone() { button(c.accent, false) } else { accent };
    Palette {
        dark: false,
        canvas: paper,
        sunken: mix(paper, text, 0.045),
        surface: 0xFFFFFF,
        raised: 0xFFFFFF,
        scrim: text << 8 | 0x99,
        line: mix(paper, text, 0.075),
        line_strong: mix(paper, text, 0.16),
        text,
        text_2,
        text_3: mix(text, 0xFFFFFF, 0.5),
        ink,
        ink_2: mix(ink, 0xFFFFFF, 0.1),
        text_on_ink: 0xFFFFFF,
        chrome: mix(paper, 0xFFFFFF, 0.85),
        chrome_2: mix(paper, text, 0.025),
        on_chrome: text,
        on_chrome_2: text_2,
        accent,
        accent_pressed: mix(accent, 0x000000, 0.16),
        accent_soft: mix(accent, 0xFFFFFF, 0.86),
        accent_text: darken_until(accent, 0xFFFFFF, 4.5),
        text_on_accent: text_on(accent, c.on_primary, 4.5),
        highlight,
        highlight_soft: mix(highlight, 0xFFFFFF, 0.82),
        text_on_highlight: text_on(highlight, if c.two_tone() { darken_until(c.primary, highlight, 4.5) } else { c.on_primary }, 4.5),
        success: 0x0E8655,
        success_soft: 0xDCF2E7,
        warning: 0xB86E00,
        warning_soft: 0xFDF0D5,
        danger: 0xD23B3B,
        danger_soft: 0xFBE3E1,
        info: 0x2F6BDB,
        info_soft: 0xE2EBFC,
        coin: 0xE0A100,
        coin_soft: 0xFFF3CC,
        shadow: text << 8 | 0x14,
    }
}

fn derived_night(c: &crate::brand::Colors) -> Palette {
    let canvas = mix(0x0D0F12, c.primary, 0.08);
    let surface = mix(canvas, 0xFFFFFF, 0.035);
    let text = mix(0xF2F4F7, c.primary, 0.04);
    // The main action: the second colour if it reads on the dark, else the
    // primary, lightened as much as it takes.
    let base = if c.two_tone() && contrast(c.accent, surface) >= 4.5 { c.accent } else { c.primary };
    let accent = button(lighten_until(base, surface, 4.5), true);
    let on_accent = if c.two_tone() && base == c.accent { darken_until(c.primary, accent, 4.5) } else { mix(accent, 0x000000, 0.85) };
    let text_on_accent = text_on(accent, on_accent, 4.5);
    Palette {
        dark: true,
        canvas,
        sunken: mix(canvas, 0x000000, 0.35),
        surface,
        raised: mix(canvas, 0xFFFFFF, 0.06),
        scrim: 0x000000A6,
        line: mix(canvas, 0xFFFFFF, 0.09),
        line_strong: mix(canvas, 0xFFFFFF, 0.15),
        text,
        text_2: lighten_until(mix(text, canvas, 0.35), surface, 5.0),
        text_3: mix(text, canvas, 0.55),
        ink: mix(mix(canvas, c.primary, 0.12), 0xFFFFFF, 0.09),
        ink_2: mix(mix(canvas, c.primary, 0.12), 0xFFFFFF, 0.15),
        text_on_ink: 0xFFFFFF,
        chrome: mix(canvas, 0x000000, 0.35),
        chrome_2: mix(canvas, 0xFFFFFF, 0.06),
        on_chrome: 0xFFFFFF,
        on_chrome_2: mix(0xFFFFFF, canvas, 0.42),
        accent,
        accent_pressed: mix(accent, 0x000000, 0.1),
        accent_soft: mix(accent, surface, 0.78),
        accent_text: lighten_until(mix(accent, 0xFFFFFF, 0.2), surface, 4.5),
        text_on_accent,
        highlight: accent,
        highlight_soft: mix(accent, surface, 0.78),
        text_on_highlight: text_on_accent,
        success: 0x22B47A,
        success_soft: 0x133628,
        warning: 0xE5A23A,
        warning_soft: 0x3A2C14,
        danger: 0xF26464,
        danger_soft: 0x3A1A1C,
        info: 0x6EA2FF,
        info_soft: 0x17243D,
        coin: 0xF0B429,
        coin_soft: 0x3A2E0A,
        shadow: 0x00000066,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_accent_keeps_its_text_readable() {
        for look in [Look::Day, Look::Night, Look::Saffron] {
            for accent in ACCENTS.into_iter().chain(PACK_ACCENTS) {
                let p = tinted(palette(look), accent);
                assert!(contrast(p.text_on_accent, p.accent) >= 3.0, "{look:?} {accent:06X}: text on the accent button");
                assert!(contrast(p.accent_text, p.surface) >= 3.0, "{look:?} {accent:06X}: accent text on a card");
            }
        }
    }

    #[test]
    fn transparent_black_stays_black() {
        let scrim = rgba(NIGHT.scrim);
        assert_eq!((scrim.red(), scrim.green(), scrim.blue(), scrim.alpha()), (0, 0, 0, 0xA6));
        let day = rgba(DAY.scrim);
        // The day look's dim, as it is written.
        assert_eq!((day.red(), day.green(), day.blue(), day.alpha()), (0x0F, 0x17, 0x22, 0x99));
        let shehir = rgba(SHEHIR_DAY.scrim);
        assert_eq!((shehir.red(), shehir.green(), shehir.blue(), shehir.alpha()), (0x0A, 0x1F, 0x1A, 0x99));
    }

    #[test]
    fn every_look_reads_well() {
        for p in [DAY, NIGHT, SAFFRON, SHEHIR_DAY, SHEHIR_NIGHT, SHEHIR_LIGHT, SULTAN_DAY, SULTAN_NIGHT, SULTAN_LIGHT] {
            assert!(contrast(p.text, p.surface) >= 7.0, "text on a card");
            assert!(contrast(p.text_2, p.surface) >= 4.5, "secondary text on a card");
            assert!(contrast(p.text_on_accent, p.accent) >= 4.5, "the main button");
            assert!(contrast(p.on_chrome, p.chrome) >= 7.0, "the frame's text");
            assert!(contrast(p.text_on_highlight, p.highlight) >= 4.5, "what is chosen on the frame");
            assert!(contrast(p.text_on_ink, p.ink) >= 7.0, "strong buttons");
        }
        // Şehir's gold stands out on its green frame, by day and by night.
        assert!(contrast(SHEHIR_DAY.highlight, SHEHIR_DAY.chrome) >= 7.0);
        assert!(contrast(SHEHIR_NIGHT.highlight, SHEHIR_NIGHT.chrome) >= 7.0);
        // Sultan's gold on its chocolate frame.
        assert!(contrast(SULTAN_DAY.highlight, SULTAN_DAY.chrome) >= 7.0);
        assert!(contrast(SULTAN_NIGHT.highlight, SULTAN_NIGHT.chrome) >= 7.0);
    }

    /// Brands from the kits, the contract's example, and the hard cases: a
    /// near-white, a yellow, a black, a mid gray, a pure blue.
    const BRANDS: [(u32, u32, u32); 11] = [
        (0xC94C00, 0xC94C00, 0xF4F6F8),
        (0x00493B, 0xFFCF78, 0xF5F1E8),
        (0x6B3F1D, 0xD9A441, 0xF7F0E4),
        (0x8B1E2D, 0xD4A24C, 0xFBF7F2),
        (0xF8F8F8, 0xF8F8F8, 0xF7F4EF),
        (0xFFD400, 0x1A1A1A, 0xFFFBEA),
        (0x000000, 0x000000, 0xF7F4EF),
        (0x808080, 0x808080, 0xF2F2F2),
        (0x0000FF, 0xFF00FF, 0xF7F4EF),
        (0x1BA36D, 0x1BA36D, 0xFFFFFF),
        (0x777777, 0x777777, 0xFFFFFF),
    ];

    fn pack_colors((primary, accent, paper): (u32, u32, u32)) -> crate::brand::Colors {
        crate::brand::Colors { primary, on_primary: readable_on(primary), accent, paper }
    }

    #[test]
    fn every_derived_look_reads_well() {
        for brand in BRANDS {
            let c = pack_colors(brand);
            for look in [Look::Day, Look::Night, Look::Saffron] {
                let p = derived(&c, look);
                let what = format!("{:06X} {look:?}", brand.0);
                assert!(contrast(p.text, p.surface) >= 7.0, "{what}: text on a card");
                assert!(contrast(p.text_2, p.surface) >= 4.5, "{what}: secondary text on a card");
                assert!(contrast(p.text_on_accent, p.accent) >= 4.5, "{what}: the main button");
                assert!(contrast(p.accent_text, p.surface) >= 4.5, "{what}: prices and links");
                assert!(contrast(p.on_chrome, p.chrome) >= 7.0, "{what}: the frame's text");
                assert!(contrast(p.text_on_highlight, p.highlight) >= 4.5, "{what}: what is chosen on the frame");
                assert!(contrast(p.text_on_ink, p.ink) >= 7.0, "{what}: strong buttons");
                assert!(contrast(p.accent, p.surface) >= 1.3, "{what}: a button stands out from its card");
                assert_eq!(p.dark, look == Look::Night);
                // The owner's accents keep their text readable on a pack's looks too.
                for accent in PACK_ACCENTS {
                    let t = tinted(p, accent);
                    assert!(contrast(t.text_on_accent, t.accent) >= 3.0, "{what} {accent:06X}");
                }
            }
            // Light by default: the paper and white, the colour only as accents.
            let day = derived(&c, Look::Day);
            assert_eq!(day.canvas, c.paper);
            assert_eq!((day.surface, luminance(day.chrome) > 0.8), (0xFFFFFF, true));
        }
    }

    #[test]
    fn a_kits_colours_give_close_to_its_own_looks() {
        // tools/kit-to-pack.py: primary = the kit's accent, accent = its
        // highlight, paper = its canvas.
        let shehir = derived(&pack_colors((0x00493B, 0xFFCF78, 0xF5F1E8)), Look::Day);
        assert_eq!((shehir.accent, shehir.highlight, shehir.canvas), (SHEHIR_LIGHT.accent, SHEHIR_LIGHT.highlight, SHEHIR_LIGHT.canvas));
        let night = derived(&pack_colors((0x00493B, 0xFFCF78, 0xF5F1E8)), Look::Night);
        assert_eq!(night.accent, SHEHIR_NIGHT.accent, "Şehir's gold leads at night, as in their kit");
        let sf = derived(&pack_colors((0xC94C00, 0xC94C00, 0xF4F6F8)), Look::Day);
        assert_eq!((sf.accent, sf.highlight, sf.canvas, sf.chrome > 0xF8F8F8), (DAY.accent, DAY.highlight, DAY.canvas, true));
    }

    #[test]
    fn auto_follows_the_clock() {
        assert_eq!(Look::Auto.at(9), Look::Day);
        assert_eq!(Look::Auto.at(21), Look::Night);
        assert_eq!(Look::Saffron.at(23), Look::Saffron);
        assert_eq!(Look::from_name(Look::Auto.name()), Look::Auto);
        assert_eq!(rgb_text(parse_rgb("#36db33").unwrap()), "#36DB33");
    }
}
