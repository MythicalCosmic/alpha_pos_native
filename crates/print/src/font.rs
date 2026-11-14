//! The embedded Onest fonts: turning text into glyphs (with stand-ins for the
//! few characters Onest lacks) and drawing glyphs as crisp 1-bit dots.
//!
//! Onest covers Latin, the Uzbek ʻ and ʼ (U+02BB, U+02BC), Russian and Uzbek
//! Cyrillic (Қ Ғ Ҳ Ў), № and the minus sign, so receipts look the same on every
//! printer regardless of its built-in fonts.

use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, point};

use crate::doc::Weight;
use crate::layout::{Kind, Measured};
use crate::raster::Bitmap;

static MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/onest/Onest-Medium.ttf");
static BOLD: &[u8] = include_bytes!("../../../assets/fonts/onest/Onest-Bold.ttf");
static EXTRA_BOLD: &[u8] = include_bytes!("../../../assets/fonts/onest/Onest-ExtraBold.ttf");

/// Regular (Onest Medium), Bold and Heavy (Onest ExtraBold), parsed once.
static FONTS: LazyLock<[FontRef<'static>; 3]> = LazyLock::new(|| [load(MEDIUM), load(BOLD), load(EXTRA_BOLD)]);

fn load(bytes: &'static [u8]) -> FontRef<'static> {
    // The fonts are compiled into the program and a unit test parses them, so
    // this cannot fail at run time.
    FontRef::try_from_slice(bytes).expect("the embedded Onest font is a valid font file")
}

fn font(weight: Weight) -> &'static FontRef<'static> {
    let fonts = &*FONTS;
    match weight {
        Weight::Regular => &fonts[0],
        Weight::Bold => &fonts[1],
        Weight::Heavy => &fonts[2],
    }
}

/// One positioned-later glyph of shaped text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glyph {
    pub id: GlyphId,
    pub advance: f32,
    pub kind: Kind,
}

impl Measured for Glyph {
    fn width(&self) -> f32 {
        self.advance
    }
    fn kind(&self) -> Kind {
        self.kind
    }
}

/// A font at one size, in dots.
#[derive(Clone, Copy)]
pub(crate) struct Face {
    font: &'static FontRef<'static>,
    scale: PxScale,
    per_unit: f32,
    /// Horizontal squeeze (1.0 = the font's own proportions).
    x_factor: f32,
    /// The font size (em height) in dots.
    pub em: f32,
    /// Distance from the top of a line to its baseline, in dots.
    pub baseline: i32,
    /// Height of one line, in dots. Tall enough for accents above capitals
    /// (Ё, Й, Ў) and descenders (Щ, ҳ, g), so nothing is ever clipped.
    pub line_height: i32,
}

impl Face {
    pub fn new(weight: Weight, em: f32) -> Face {
        let font = font(weight);
        let em = em.max(4.0);
        let units = font.units_per_em().unwrap_or(1000.0);
        let per_unit = em / units;
        let ascent = font.ascent_unscaled() * per_unit;
        let descent = -font.descent_unscaled() * per_unit;
        Face {
            font,
            scale: PxScale::from(font.height_unscaled() * per_unit),
            per_unit,
            x_factor: 1.0,
            em,
            baseline: ascent.round() as i32,
            line_height: (ascent + descent).round().max(1.0) as i32,
        }
    }

    /// The same font drawn `x_factor` times as wide (below 1.0: condensed).
    /// Used by the text-mode preview to fit glyphs into fixed-width cells.
    pub fn condensed(weight: Weight, em: f32, x_factor: f32) -> Face {
        let mut face = Face::new(weight, em);
        let x_factor = x_factor.clamp(0.3, 3.0);
        face.x_factor = x_factor;
        face.scale.x *= x_factor;
        face
    }

    fn advance(&self, id: GlyphId) -> f32 {
        self.font.h_advance_unscaled(id) * self.per_unit * self.x_factor
    }

    fn glyph(&self, c: char, kind: Kind) -> Glyph {
        let id = self.font.glyph_id(c);
        Glyph { id, advance: self.advance(id), kind }
    }

    /// Turns text into glyphs, classifying each for line breaking and putting
    /// stand-ins in place of characters the font has no glyph for.
    pub fn shape(&self, text: &str) -> Vec<Glyph> {
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::with_capacity(chars.len());
        for (i, &c) in chars.iter().enumerate() {
            match class(c) {
                Class::Newline => out.push(Glyph { id: GlyphId(0), advance: 0.0, kind: Kind::Newline }),
                Class::Ignore => {}
                Class::ZeroWidthBreak => out.push(Glyph { id: GlyphId(0), advance: 0.0, kind: Kind::Space }),
                Class::Space => out.push(self.glyph(' ', Kind::Space)),
                Class::Glue => {
                    let shown = if self.has(c) { c } else { ' ' };
                    out.push(self.glyph(shown, Kind::Glue));
                }
                Class::Visible => {
                    let between_letters = i > 0 && chars[i - 1].is_alphabetic() && chars.get(i + 1).is_some_and(|n| n.is_alphabetic());
                    let kind = if is_hyphen(c) && between_letters { Kind::BreakAfter } else { Kind::Char };
                    if self.has(c) {
                        out.push(self.glyph(c, kind));
                    } else {
                        for s in stand_in(c).chars() {
                            let s_kind = if s == ' ' { Kind::Glue } else { kind };
                            let shown = if self.has(s) { s } else { '?' };
                            out.push(self.glyph(shown, s_kind));
                        }
                    }
                }
            }
        }
        out
    }

    /// True when the font has a real glyph for `c`.
    pub fn has(&self, c: char) -> bool {
        self.font.glyph_id(c).0 != 0
    }

    /// Draws a run of glyphs with its left edge at `x` and the top of its line
    /// at `top`. Glyph origins snap to whole dots so equal letters look
    /// identical.
    pub fn draw(&self, glyphs: &[Glyph], x: i32, top: i32, canvas: &mut Bitmap, ink: Ink) {
        let baseline = (top + self.baseline) as f32;
        let mut pen = x as f32;
        for g in glyphs {
            if g.kind == Kind::Char || g.kind == Kind::BreakAfter {
                let origin = point(pen.round(), baseline);
                if let Some(outline) = self.font.outline_glyph(g.id.with_scale_and_position(self.scale, origin)) {
                    let bounds = outline.px_bounds();
                    let (left, upper) = (bounds.min.x as i32, bounds.min.y as i32);
                    outline.draw(|gx, gy, coverage| {
                        if coverage >= ink.threshold {
                            let px = left + gx as i32;
                            if px >= ink.clip.0 && px < ink.clip.1 {
                                canvas.put(px, upper + gy as i32, ink.black);
                            }
                        }
                    });
                }
            }
            pen += g.advance;
        }
    }
}

/// How glyphs are painted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ink {
    /// Black dots, or white ones for text on a black band.
    pub black: bool,
    /// Pixels at least this much covered (0 to 1) are painted.
    pub threshold: f32,
    /// Nothing is painted outside this x range.
    pub clip: (i32, i32),
}

/// Line-breaking class of a source character.
enum Class {
    Visible,
    Space,
    Glue,
    ZeroWidthBreak,
    Newline,
    Ignore,
}

fn class(c: char) -> Class {
    match c {
        '\n' | '\u{2028}' | '\u{2029}' => Class::Newline,
        ' ' | '\t' | '\u{2000}'..='\u{2006}' | '\u{2008}'..='\u{200A}' | '\u{205F}' | '\u{3000}' => Class::Space,
        '\u{00A0}' | '\u{2007}' | '\u{202F}' | '\u{2060}' | '\u{FEFF}' => Class::Glue,
        '\u{200B}' => Class::ZeroWidthBreak,
        // Soft hyphen, joiners, direction marks and emoji variation selectors.
        '\u{00AD}' | '\u{200C}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}' => Class::Ignore,
        c if c.is_control() => Class::Ignore,
        _ => Class::Visible,
    }
}

fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}' | '/')
}

/// What to draw for a character the font has no glyph for. Emoji and other
/// pictographs are dropped; anything else unknown becomes "?".
pub(crate) fn stand_in(c: char) -> &'static str {
    match c {
        '№' => "No",
        '\u{2212}' | '\u{2010}' | '\u{2011}' | '\u{2012}' => "-",
        '\u{2013}' | '\u{2014}' | '\u{2015}' => "-",
        '‘' | '’' | 'ʻ' | 'ʼ' | '`' | '´' => "'",
        '“' | '”' | '«' | '»' | '„' => "\"",
        '…' => "...",
        '●' | '◆' | '♦' | '⬤' | '▪' | '▸' | '►' | '▶' | '◉' => "•",
        '■' | '◼' | '⬛' | '█' => "#",
        '○' | '◇' | '◦' => "o",
        '□' | '☐' => "[ ]",
        '☑' | '☒' => "[x]",
        '★' | '☆' | '✱' | '✳' | '✶' => "*",
        '✔' | '✅' | '✓' => "v",
        '✕' | '✖' | '✗' | '✘' | '❌' => "x",
        '\u{FFFD}' => "?",
        c if is_pictograph(c) => "",
        _ => "?",
    }
}

fn is_pictograph(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xE000..=0xF8FF | 0xE0000..=0xE007F)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_parse_and_cover_receipt_alphabets() {
        let sample = "Oʻzbekcha: gʻoʻsht, choʻchqa — Rahmat! Спасибо за покупку! \
                      Қовурилган гўшт, ҳалол. ЁёЙйЎўҚқҒғҲҳ № 125\u{a0}000 −5 «»‘’“”…";
        for weight in [Weight::Regular, Weight::Bold, Weight::Heavy] {
            let face = Face::new(weight, 24.0);
            for c in sample.chars().filter(|c| !c.is_whitespace()) {
                assert!(face.has(c), "{weight:?} has no glyph for {c:?} (U+{:04X})", c as u32);
            }
            // Every shaped glyph is real: no boxes, no stand-ins.
            let glyphs = face.shape(sample);
            assert!(glyphs.iter().filter(|g| g.kind == Kind::Char).all(|g| g.id.0 != 0));
            assert_eq!(glyphs.len(), sample.chars().count());
        }
    }

    #[test]
    fn missing_glyphs_get_stand_ins() {
        let face = Face::new(Weight::Regular, 24.0);
        assert!(!face.has('■') && !face.has('★'));
        let ids = |s: &str| face.shape(s).iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids("★"), ids("*"));
        assert_eq!(ids("■"), ids("#"));
        assert!(face.shape("🍔").is_empty(), "emoji are dropped");
        assert!(face.shape("a\u{FE0F}").len() == 1);
    }

    #[test]
    fn classes() {
        let face = Face::new(Weight::Regular, 24.0);
        let kinds: Vec<Kind> = face.shape("a b\u{a0}c\nCoca-Cola -5").iter().map(|g| g.kind).collect();
        use Kind::*;
        assert_eq!(kinds, vec![Char, Space, Char, Glue, Char, Newline, Char, Char, Char, Char, BreakAfter, Char, Char, Char, Char, Space, Char, Char]);
    }

    #[test]
    fn line_box_holds_accents_and_descenders() {
        let face = Face::new(Weight::Heavy, 24.0);
        let mut canvas = Bitmap::new(200, face.line_height as u32);
        let glyphs = face.shape("ЁЙЎÇЩg");
        face.draw(&glyphs, 2, 0, &mut canvas, Ink { black: true, threshold: 0.5, clip: (0, 200) });
        // Something lands on the first rows (accents) but the box is not
        // overflowed: the top and bottom rows stay inside the line.
        let rows_with_ink: Vec<u32> = (0..canvas.height).filter(|&y| (0..200).any(|x| canvas.get(x, y))).collect();
        assert!(rows_with_ink.first().is_some_and(|&y| y <= 3));
        assert!(rows_with_ink.last().is_some_and(|&y| y < canvas.height));
    }
}
