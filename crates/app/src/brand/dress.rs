//! Dressing the windows as the pack's restaurant: the `Brand`, `Board` and
//! `Pack` globals of ui/brand (each window has its own copy). With no pack
//! nothing here runs: the kit's screens show exactly as they were built.

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

use super::{Brand as Identity, Colors, Picture, get, log_once};
use crate::theme::{self, contrast, hex, luminance, mix, readable_on};
use crate::{AppWindow, Board, Brand, CustomerWindow, Pack};

/// The till's window (call it once, right after the window is made).
pub fn dress_app(ui: &AppWindow) {
    log_once();
    if get().pack.is_some() {
        dress(&ui.global::<Brand>(), &ui.global::<Board>(), &ui.global::<Pack>());
    }
}

/// The customer display's window.
pub fn dress_display(w: &CustomerWindow) {
    if get().pack.is_some() {
        dress(&w.global::<Brand>(), &w.global::<Board>(), &w.global::<Pack>());
    }
}

fn image(p: &Picture) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&p.rgba, p.width, p.height))
}

/// The colours the brand screens use beyond the looks (crates/app/src/theme.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extras {
    pub panel_light: u32,
    pub panel_dark: u32,
    pub on_panel_light: u32,
    pub on_panel_2_light: u32,
    pub glow: u32,
    pub pill: u32,
    pub on_pill: u32,
    /// The hall board: its ground and lighter end, the light "ready" side,
    /// the numbers, the ready ring and the board's text.
    pub board: u32,
    pub board_light: u32,
    pub ready_bg: u32,
    pub ready: u32,
    pub ready_dark: u32,
    pub number: u32,
    pub ready_ring: u32,
    pub header: u32,
    pub takeover: u32,
    pub takeover_deep: u32,
    pub takeover_number: u32,
    pub on_takeover: u32,
}

/// Smart POS's "ready" green, for a brand of one colour.
const READY: u32 = 0x15935A;

impl Extras {
    pub fn of(c: &Colors) -> Extras {
        let day = theme::derived(c, theme::Look::Day);
        let text_on_white = |col: u32, ratio: f32| theme::darken_until(col, 0xFFFFFF, ratio);
        // A brand of two colours (Şehir's green and gold) wears both on the
        // board, as their kits do; a brand of one keeps the green "ready".
        let (ready, ring) = if c.two_tone() { (text_on_white(c.primary, 7.0), c.accent) } else { (READY, READY) };
        let number_on_primary = if contrast(c.accent, c.primary) >= 3.0 && c.two_tone() { c.accent } else { c.on_primary };
        let (takeover, takeover_number, on_takeover) =
            if c.two_tone() { (c.primary, number_on_primary, c.on_primary) } else { (READY, 0xFFFFFF, 0xFFFFFF) };
        Extras {
            panel_light: mix(c.paper, c.accent, 0.05),
            panel_dark: mix(0x0E1013, c.primary, 0.12),
            on_panel_light: day.text,
            on_panel_2_light: day.text_2,
            glow: c.accent,
            pill: c.primary,
            on_pill: number_on_primary,
            board: c.primary,
            board_light: mix(c.primary, 0xFFFFFF, 0.15),
            ready_bg: mix(c.primary, 0xFFFFFF, 0.92),
            ready,
            ready_dark: mix(ready, 0x000000, 0.15),
            number: text_on_white(c.primary, 4.5),
            ready_ring: ring,
            header: readable_on(c.primary),
            takeover,
            takeover_deep: mix(takeover, 0x000000, 0.18),
            takeover_number,
            on_takeover,
        }
    }
}

fn dress(brand: &Brand<'_>, board: &Board<'_>, pack: &Pack<'_>) {
    let b: &Identity = get();
    let Some(c) = b.colors else { return };
    let x = Extras::of(&c);

    // What the screens ask of every brand.
    brand.set_kit("pack".into());
    brand.set_loyalty(b.smart_coin);
    brand.set_splash(true);
    brand.set_mirror_cover(true);
    brand.set_gate_logo(true);
    brand.set_status_mark(true);
    brand.set_ready_voice(b.ready_voice);
    brand.set_window_title(b.name.as_str().into());
    if !b.region.own_word {
        brand.set_currency(b.region.currency.word.into());
    }
    let before = b.region.currency.before;
    brand.set_currency_before(before);
    let word = b.region.currency.word;
    let tight = word.chars().count() == 1 && !word.chars().any(char::is_alphanumeric);
    brand.set_currency_gap(if tight { "" } else { " " }.into());
    brand.set_phone_hint(b.region.phone_hint.as_str().into());
    let steps = &b.region.cash_steps;
    let hint: Vec<String> = steps.iter().rev().take(3).rev().map(|s| alpha_pos_core::Money::from_sum(*s).display()).collect();
    brand.set_cash_hint(hint.join(", ").into());
    brand.set_payme(super::payme());

    // The hall board.
    board.set_brand(hex(x.board));
    board.set_brand_light(hex(x.board_light));
    board.set_ready_bg(hex(x.ready_bg));
    board.set_ready(hex(x.ready));
    board.set_ready_dark(hex(x.ready_dark));
    board.set_header(hex(x.header));
    board.set_number(hex(x.number));
    board.set_ready_ring(hex(x.ready_ring));

    // The pack itself.
    let art = &b.art;
    pack.set_name(b.name.as_str().into());
    pack.set_name_upper(crate::i18n::upper(&b.name).into());
    pack.set_tagline(b.tagline.as_str().into());
    pack.set_powered_by(b.powered_by);
    if let Some(info) = &b.pack {
        pack.set_about(format!("{} v{}", info.id, info.version).into());
    }
    pack.set_monogram(b.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "A".into()).into());
    if let (Some(mark), Some(small)) = (&art.mark, &art.mark_small) {
        let big = image(mark);
        pack.set_has_mark(true);
        pack.set_mark(big.clone());
        pack.set_mark_small(image(small));
        pack.set_mark_dark(art.mark_dark);
        pack.set_mark_light(art.mark_light);
        // A mark in the primary's own colour would melt into the grounds
        // that are the primary (the splash, the hall board): a white tile there.
        pack.set_mark_like_primary(art.dominant.is_some_and(|d| contrast(d, c.primary) < 1.6));
        brand.set_app_icon(big);
    }
    if let Some(w) = &art.wordmark {
        pack.set_wordmark(image(w));
        pack.set_wordmark_ratio(w.ratio());
    }
    if let Some(w) = &art.wordmark_dark {
        pack.set_wordmark_dark(image(w));
        pack.set_wordmark_dark_ratio(w.ratio());
    }
    if let Some(s) = &art.splash {
        pack.set_splash_art(image(s));
        pack.set_has_splash_art(true);
    }
    pack.set_primary(hex(c.primary));
    pack.set_on_primary(hex(c.on_primary));
    pack.set_primary_dark(luminance(c.primary) < 0.4);
    pack.set_accent(hex(c.accent));
    pack.set_glow(hex(x.glow));
    pack.set_panel_light(hex(x.panel_light));
    pack.set_panel_dark(hex(x.panel_dark));
    pack.set_on_panel_light(hex(x.on_panel_light));
    pack.set_on_panel_2_light(hex(x.on_panel_2_light));
    pack.set_pill(hex(x.pill));
    pack.set_on_pill(hex(x.on_pill));
    pack.set_board_dark(luminance(x.board) < 0.4);
    pack.set_takeover(hex(x.takeover));
    pack.set_takeover_deep(hex(x.takeover_deep));
    pack.set_takeover_number(hex(x.takeover_number));
    pack.set_on_takeover(hex(x.on_takeover));
    pack.set_takeover_dark(luminance(x.takeover) < 0.4);
    pack.set_takeover_is_primary(x.takeover == c.primary);
    pack.set_active(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(primary: u32, accent: u32) -> Colors {
        Colors { primary, on_primary: readable_on(primary), accent, paper: 0xF7F4EF }
    }

    #[test]
    fn the_board_reads_for_any_brand() {
        for (p, a) in [(0x00493B, 0xFFCF78), (0xC94C00, 0xC94C00), (0xFFD400, 0xFFD400), (0x101010, 0xE0E0E0), (0xFFFFFF, 0x2F6BDB), (0x8B1E2D, 0xD4A24C)] {
            let x = Extras::of(&colors(p, a));
            assert!(contrast(x.header, x.board) >= 4.5, "{p:06X}: the board's text");
            assert!(contrast(x.number, 0xFFFFFF) >= 4.5, "{p:06X}: numbers on their white boxes");
            // Ready numbers are huge and bold (large text: 3:1); Smart POS's own
            // green reads at 3.9:1.
            assert!(contrast(x.ready, 0xFFFFFF) >= 3.0, "{p:06X}: ready numbers");
            // "ORDER READY!" is 48 px bold (large text): white on Smart POS's green is 3.9:1.
            assert!(contrast(x.on_takeover, x.takeover) >= 3.0, "{p:06X}: the takeover's words");
            assert!(contrast(x.takeover_number, x.takeover) >= 3.0, "{p:06X}: the ready number");
            assert!(contrast(x.on_pill, x.pill) >= 3.0, "{p:06X}: the order number's pill");
            assert!(contrast(x.on_panel_light, x.panel_light) >= 7.0, "{p:06X}: the sign-in panel");
        }
        // One colour: Smart POS's green "ready"; two: the brand's own, ringed in its accent.
        assert_eq!(Extras::of(&colors(0xC94C00, 0xC94C00)).ready, READY);
        let shehir = Extras::of(&colors(0x00493B, 0xFFCF78));
        assert_eq!((shehir.ready, shehir.ready_ring, shehir.takeover_number), (0x00493B, 0xFFCF78, 0xFFCF78));
    }
}
