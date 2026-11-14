//! ESC/POS text mode, for impact (dot-matrix) kitchen printers such as the
//! Epson TM-U220 where pictures print slowly. The document is laid out in
//! character columns and sent as text in a one-byte code page; sizes map to
//! the printer's double-height / double-width modes.

use super::{ESC, GS, LF, escpos};
use crate::codepage;
use crate::doc::{Align, Block, Cell, Doc, Rule, Size, Style, Weight, Width};
use crate::font::{Face, Ink};
use crate::layout::{self, Kind, Measured};
use crate::profile::{CodeTable, Profile};
use crate::raster::{Bitmap, Renderer};

/// One character column of transliterated text.
#[derive(Clone, Copy, Debug)]
struct Col {
    c: char,
    kind: Kind,
}

impl Measured for Col {
    fn width(&self) -> f32 {
        if self.kind == Kind::Newline { 0.0 } else { 1.0 }
    }
    fn kind(&self) -> Kind {
        self.kind
    }
}

/// Transliterates `text` for the profile's table and classifies each column.
fn columns_of(table: CodeTable, text: &str) -> Vec<Col> {
    let chars: Vec<char> = codepage::transliterate(table, text).chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let kind = match c {
                ' ' => Kind::Space,
                '\u{A0}' => Kind::Glue,
                '\n' => Kind::Newline,
                '-' | '/' if i > 0 && chars[i - 1].is_alphabetic() && chars.get(i + 1).is_some_and(|n| n.is_alphabetic()) => Kind::BreakAfter,
                _ => Kind::Char,
            };
            Col { c, kind }
        })
        .collect()
}

/// A run of characters printed bold or not.
#[derive(Clone, Debug, PartialEq)]
struct Segment {
    text: String,
    bold: bool,
}

/// One printed line.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    segments: Vec<Segment>,
    /// Character width and height multipliers (GS !).
    mag: (u8, u8),
    invert: bool,
    align: Align,
}

/// One step of a text-mode part.
#[derive(Clone, Debug)]
enum Item {
    Line(Line),
    /// Blank lines.
    Feed(u8),
    /// A logo or QR code printed as a picture (GS v 0), full paper width.
    Picture(Bitmap),
    /// A QR code printed by the printer itself (GS ( k).
    Qr {
        data: String,
        module: u8,
    },
}

/// Width and height multipliers for a text size.
fn magnification(size: Size) -> (u8, u8) {
    match size {
        Size::Small | Size::Normal => (1, 1),
        Size::Large => (1, 2),
        Size::XLarge => (2, 2),
        Size::Huge => (3, 3),
    }
}

fn is_bold(weight: Weight) -> bool {
    weight != Weight::Regular
}

/// Lays out one part (blocks between cuts) as text-mode items.
fn layout(profile: &Profile, blocks: &[Block]) -> Vec<Item> {
    let renderer = Renderer::new(&profile.render_options());
    let mut items = Vec::new();
    for block in blocks {
        match block {
            Block::Text { text, style } => text_lines(profile, text, *style, &mut items),
            Block::Row { cells, style } => row_lines(profile, cells, *style, &mut items),
            Block::Rule(rule) => {
                let (c, bold) = match rule {
                    Rule::Solid | Rule::Dashed => ('-', false),
                    Rule::Dotted => ('.', false),
                    Rule::Double => ('=', false),
                    Rule::Thick => ('=', true),
                };
                let text = std::iter::repeat_n(c, profile.text_columns()).collect();
                items.push(Item::Line(Line { segments: vec![Segment { text, bold }], mag: (1, 1), invert: false, align: Align::Left }));
            }
            Block::Space(dots) => {
                let lines = (*dots as u32 + 15) / 30;
                if lines > 0 {
                    items.push(Item::Feed(lines.min(255) as u8));
                }
            }
            Block::Image { .. } => {
                if profile.text_images {
                    items.push(Item::Picture(renderer.block(block)));
                }
            }
            Block::Qr { data, size_pct } => {
                let code = crate::qr::encode(data);
                match code {
                    Some(code) if profile.native_qr => {
                        let target = profile.render_options().width_dots * (*size_pct).clamp(1, 100) as u32 / 100;
                        let module = (target / code.size().max(1) as u32).clamp(1, 16) as u8;
                        items.push(Item::Qr { data: data.clone(), module });
                    }
                    Some(_) if profile.text_images => items.push(Item::Picture(renderer.block(block))),
                    _ => text_lines(profile, data, Style::NORMAL, &mut items),
                }
            }
            Block::Cut => {}
        }
    }
    items
}

fn text_lines(profile: &Profile, text: &str, style: Style, items: &mut Vec<Item>) {
    let mag = magnification(style.size);
    let cols = (profile.text_columns() / mag.0 as usize).max(1);
    let chars = columns_of(profile.codepage.table, text);
    for range in layout::wrap(&chars, cols as f32) {
        let mut line: String = chars[range].iter().map(|c| c.c).collect();
        let mut align = style.align;
        if style.invert {
            // Pad to the full width so the black band spans the paper.
            let len = line.chars().count();
            let left = crate::raster::offset(style.align, cols as i32, len as f32) as usize;
            line = format!("{}{}{}", " ".repeat(left), line, " ".repeat(cols.saturating_sub(left + len)));
            align = Align::Left;
        }
        items.push(Item::Line(Line { segments: vec![Segment { text: line, bold: is_bold(style.weight) }], mag, invert: style.invert, align }));
    }
}

fn row_lines(profile: &Profile, cells: &[Cell], style: Style, items: &mut Vec<Item>) {
    if cells.is_empty() {
        return;
    }
    let mag = magnification(style.size);
    let cols = (profile.text_columns() / mag.0 as usize).max(1);
    let texts: Vec<Vec<Col>> = cells.iter().map(|c| columns_of(profile.codepage.table, &c.text)).collect();
    let natural: Vec<f32> = texts.iter().map(|t| layout::natural_width(t)).collect();
    let gap = 1usize;
    let widths_f = layout::column_widths(cells, cols as f32, gap as f32, &natural);
    let mut widths: Vec<usize> = widths_f.iter().map(|w| w.floor().max(1.0) as usize).collect();
    let used = widths.iter().sum::<usize>() + gap * (cells.len() - 1);
    let leftover = cols.saturating_sub(used);
    let shift = match cells.iter().position(|c| c.width == Width::Fill) {
        Some(first_fill) => {
            widths[first_fill] += leftover;
            0
        }
        None => crate::raster::offset(style.align, leftover as i32, 0.0) as usize,
    };

    let wrapped: Vec<Vec<std::ops::Range<usize>>> = texts.iter().zip(&widths).map(|(t, &w)| layout::wrap(t, w as f32)).collect();
    let rows = wrapped.iter().map(Vec::len).max().unwrap_or(1);
    for row in 0..rows {
        let mut line: Vec<(char, bool)> = vec![(' ', false); cols.max(used + shift)];
        let mut x = shift;
        for (i, cell) in cells.iter().enumerate() {
            if let Some(range) = wrapped[i].get(row) {
                let text = &texts[i][range.clone()];
                let start = x + crate::raster::offset(cell.align, widths[i] as i32, text.len() as f32) as usize;
                let bold = is_bold(cell.weight.unwrap_or(style.weight));
                for (k, col) in text.iter().enumerate() {
                    if let Some(slot) = line.get_mut(start + k) {
                        *slot = (col.c, bold);
                    }
                }
            }
            x += widths[i] + gap;
        }
        line.truncate(cols);
        if !style.invert {
            while line.last().is_some_and(|&(c, _)| c == ' ') {
                line.pop();
            }
        }
        let mut segments: Vec<Segment> = Vec::new();
        for (c, bold) in line {
            match segments.last_mut() {
                Some(seg) if seg.bold == bold || c == ' ' => seg.text.push(c),
                _ => segments.push(Segment { text: c.to_string(), bold }),
            }
        }
        items.push(Item::Line(Line { segments, mag, invert: style.invert, align: Align::Left }));
    }
}

/// Selects the profile's code page (ESC t n); plain ASCII needs none.
pub(crate) fn select_code_page(profile: &Profile, out: &mut Vec<u8>) {
    if profile.codepage.table != CodeTable::Ascii {
        out.extend_from_slice(&[ESC, b't', profile.codepage.number]);
    }
}

/// Encodes every part of the document (split at cuts).
pub(crate) fn encode_parts(profile: &Profile, doc: &Doc) -> Vec<Vec<u8>> {
    doc.parts()
        .map(|blocks| {
            let mut out = Vec::new();
            encode_items(profile, &layout(profile, blocks), &mut out);
            out
        })
        .collect()
}

/// Printer modes, tracked so each command is sent only when it changes.
struct Modes {
    align: Align,
    mag: (u8, u8),
    bold: bool,
    invert: bool,
}

impl Default for Modes {
    fn default() -> Modes {
        Modes { align: Align::Left, mag: (1, 1), bold: false, invert: false }
    }
}

impl Modes {
    fn align(&mut self, align: Align, out: &mut Vec<u8>) {
        if self.align != align {
            let n = match align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            };
            out.extend_from_slice(&[ESC, b'a', n]);
            self.align = align;
        }
    }

    fn mag(&mut self, mag: (u8, u8), out: &mut Vec<u8>) {
        if self.mag != mag {
            out.extend_from_slice(&[GS, b'!', ((mag.0 - 1) << 4) | (mag.1 - 1)]);
            self.mag = mag;
        }
    }

    fn bold(&mut self, bold: bool, out: &mut Vec<u8>) {
        if self.bold != bold {
            out.extend_from_slice(&[ESC, b'E', bold as u8]);
            self.bold = bold;
        }
    }

    fn invert(&mut self, invert: bool, out: &mut Vec<u8>) {
        if self.invert != invert {
            out.extend_from_slice(&[GS, b'B', invert as u8]);
            self.invert = invert;
        }
    }

    /// Back to the power-on modes so the next part or copy starts clean.
    fn reset(&mut self, out: &mut Vec<u8>) {
        self.align(Align::Left, out);
        self.mag((1, 1), out);
        self.bold(false, out);
        self.invert(false, out);
    }
}

fn encode_items(profile: &Profile, items: &[Item], out: &mut Vec<u8>) {
    let table = profile.codepage.table;
    let mut modes = Modes::default();
    for item in items {
        match item {
            Item::Line(line) => {
                modes.align(line.align, out);
                modes.mag(line.mag, out);
                modes.invert(line.invert, out);
                for segment in &line.segments {
                    modes.bold(segment.bold, out);
                    out.extend_from_slice(&codepage::encode_prepared(table, &segment.text));
                }
                out.push(LF);
            }
            Item::Feed(lines) => out.extend_from_slice(&[ESC, b'd', *lines]),
            Item::Picture(bitmap) => {
                modes.align(Align::Left, out);
                escpos::raster(bitmap, profile.band_rows, out);
            }
            Item::Qr { data, module } => {
                modes.align(Align::Center, out);
                native_qr(data.as_bytes(), *module, out);
                out.push(LF);
            }
        }
    }
    modes.reset(out);
}

/// The printer's own QR code (GS ( k): model 2, module size, error
/// correction M, store the data, print.
fn native_qr(data: &[u8], module: u8, out: &mut Vec<u8>) {
    let data = &data[..data.len().min(7089)];
    out.extend_from_slice(&[GS, b'(', b'k', 4, 0, 49, 65, 50, 0]);
    out.extend_from_slice(&[GS, b'(', b'k', 3, 0, 49, 67, module.clamp(1, 16)]);
    out.extend_from_slice(&[GS, b'(', b'k', 3, 0, 49, 69, 49]);
    let len = (data.len() + 3) as u16;
    out.extend_from_slice(&[GS, b'(', b'k']);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&[49, 80, 48]);
    out.extend_from_slice(data);
    out.extend_from_slice(&[GS, b'(', b'k', 3, 0, 49, 81, 48]);
}

/// A fixed-pitch look-alike of the printed text, the paper width wide.
pub(crate) fn preview(profile: &Profile, doc: &Doc) -> Bitmap {
    let width = profile.render_options().width_dots;
    let mut out = Bitmap::new(width, 0);
    let mut first = true;
    for part in doc.parts() {
        if !first {
            out.append(&Bitmap::new(width, 40));
        }
        first = false;
        out.append(&preview_items(profile, &layout(profile, part)));
    }
    out
}

/// One look-alike picture per part.
pub(crate) fn preview_parts(profile: &Profile, doc: &Doc) -> Vec<Bitmap> {
    doc.parts().map(|part| preview_items(profile, &layout(profile, part))).collect()
}

fn preview_items(profile: &Profile, items: &[Item]) -> Bitmap {
    let opts = profile.render_options();
    let width = opts.width_dots;
    let cols = profile.text_columns();
    let cell = width as f32 / cols as f32;
    // Font A on 80 mm paper is 12 × 24 dots in a 30-dot line.
    let line_height = (cell * 2.5).round().max(8.0) as i32;
    let em = cell * 1.9;
    let mut out = Bitmap::new(width, 0);
    for item in items {
        match item {
            Item::Line(line) => {
                let (mw, mh) = (line.mag.0 as f32, line.mag.1 as f32);
                let height = line_height * line.mag.1 as i32;
                let mut bmp = Bitmap::new(width, height as u32);
                let total: usize = line.segments.iter().map(|s| s.text.chars().count()).sum();
                let used = total as f32 * cell * mw;
                let start = crate::raster::offset(line.align, width as i32, used) as f32;
                if line.invert {
                    bmp.fill_rect(start.round() as i32, 0, used.round() as i32, height, true);
                }
                let mut x = start;
                for segment in &line.segments {
                    let weight = if segment.bold { Weight::Bold } else { Weight::Regular };
                    let squeeze = 0.8 * mw / mh;
                    let face = Face::condensed(weight, em * mh, squeeze);
                    let room = cell * mw * 0.92;
                    for c in segment.text.chars() {
                        if c != ' ' && c != '\u{A0}' {
                            let text = c.to_string();
                            let mut glyphs = face.shape(&text);
                            let mut w = layout::run_width(&glyphs);
                            let mut used = face;
                            if w > room {
                                // Wide letters (Ж, Ш, M) are narrowed to fit their cell.
                                used = Face::condensed(weight, em * mh, squeeze * room / w);
                                glyphs = used.shape(&text);
                                w = layout::run_width(&glyphs);
                            }
                            let gx = (x + (cell * mw - w) / 2.0).round() as i32;
                            let top = (height - used.line_height) / 2;
                            let ink = Ink { black: !line.invert, threshold: 0.5, clip: (0, width as i32) };
                            used.draw(&glyphs, gx, top, &mut bmp, ink);
                        }
                        x += cell * mw;
                    }
                }
                out.append(&bmp);
            }
            Item::Feed(lines) => out.append(&Bitmap::new(width, (line_height * *lines as i32) as u32)),
            Item::Picture(bitmap) => out.append(bitmap),
            Item::Qr { data, module } => {
                if let Some(code) = crate::qr::encode(data) {
                    let (n, m) = (code.size(), *module as i32);
                    let side = n * m;
                    let mut bmp = Bitmap::new(width, (side + 2 * m) as u32);
                    let x0 = (width as i32 - side) / 2;
                    for y in 0..n {
                        for x in 0..n {
                            if code.get_module(x, y) {
                                bmp.fill_rect(x0 + x * m, m + y * m, m, m, true);
                            }
                        }
                    }
                    out.append(&bmp);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Doc;
    use crate::profile::{Codepage, Language};

    fn profile(columns: u8, table: CodeTable) -> Profile {
        Profile {
            language: Language::EscPosText,
            columns,
            codepage: Codepage { table, number: if table == CodeTable::Cp1251 { 46 } else { 17 } },
            ..Profile::default()
        }
    }

    fn lines_of(profile: &Profile, doc: &Doc) -> Vec<String> {
        layout(profile, &doc.blocks)
            .into_iter()
            .filter_map(|item| match item {
                Item::Line(l) => Some(l.segments.iter().map(|s| s.text.as_str()).collect()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rows_pad_to_columns_and_keep_prices_whole() {
        let p = profile(32, CodeTable::Cp866);
        let mut doc = Doc::new();
        doc.row(vec![Cell::fill("Lavash tovuqli katta, achchiq sous bilan"), Cell::fit("64\u{a0}000").right()], Style::NORMAL);
        doc.pair("Jami", "150\u{a0}000", Style::NORMAL);
        let lines = lines_of(&p, &doc);
        assert_eq!(lines[0], format!("{:<25}{:>7}", "Lavash tovuqli katta,", "64\u{a0}000"));
        assert_eq!(lines[1], "achchiq sous bilan");
        assert_eq!(lines[2].chars().count(), 32);
        assert!(lines[2].starts_with("Jami") && lines[2].ends_with("150\u{a0}000"));
    }

    #[test]
    fn sizes_shrink_columns() {
        let p = profile(48, CodeTable::Cp866);
        let mut doc = Doc::new();
        doc.text("X".repeat(30), Style::NORMAL.xlarge());
        let lines = lines_of(&p, &doc);
        assert_eq!(lines.iter().map(|l| l.len()).collect::<Vec<_>>(), vec![24, 6]);
    }

    #[test]
    fn bytes_for_a_small_job() {
        let p = profile(32, CodeTable::Cp866);
        let mut doc = Doc::new();
        doc.text("Привет", Style::NORMAL.bold().center()).rule(Rule::Double);
        let parts = encode_parts(&p, &doc);
        let mut expected = vec![ESC, b'a', 1, ESC, b'E', 1, 0x8F, 0xE0, 0xA8, 0xA2, 0xA5, 0xE2, LF];
        expected.extend_from_slice(&[ESC, b'a', 0, ESC, b'E', 0]);
        expected.extend(std::iter::repeat_n(b'=', 32));
        expected.push(LF);
        assert_eq!(parts, vec![expected]);
        let mut setup = Vec::new();
        select_code_page(&p, &mut setup);
        assert_eq!(setup, vec![ESC, b't', 17]);
    }

    #[test]
    fn double_sizes_and_invert_commands() {
        let p = profile(32, CodeTable::Ascii);
        let mut doc = Doc::new();
        doc.text("42", Style::NORMAL.huge().center().inverted());
        let bytes = encode_parts(&p, &doc).remove(0);
        assert!(bytes.starts_with(&[GS, b'!', 0x22, GS, b'B', 1]));
        // Padded to the full (triple-width) line: 32 / 3 = 10 columns.
        assert!(bytes.windows(10).any(|w| w == b"    42    "));
        assert!(bytes.ends_with(&[GS, b'!', 0, GS, b'B', 0]));
    }

    #[test]
    fn native_qr_bytes() {
        let p = profile(48, CodeTable::Cp866);
        let mut doc = Doc::new();
        doc.qr("ABC", 30);
        let bytes = encode_parts(&p, &doc).remove(0);
        let store = [GS, b'(', b'k', 6, 0, 49, 80, 48, b'A', b'B', b'C'];
        assert!(bytes.windows(store.len()).any(|w| w == store));
        assert!(bytes.windows(8).any(|w| w == [GS, b'(', b'k', 3, 0, 49, 81, 48]));
        // Without native QR or pictures, the data prints as text.
        let p = Profile { native_qr: false, text_images: false, ..p };
        assert_eq!(lines_of(&p, &doc), vec!["ABC"]);
    }

    #[test]
    fn preview_draws_something() {
        let p = profile(33, CodeTable::Cp866);
        let mut doc = Doc::new();
        doc.text("Kitchen", Style::NORMAL.large().center()).pair("2 x Lavash", "", Style::NORMAL);
        let bmp = preview(&p, &doc);
        assert_eq!(bmp.width, 576);
        assert!(!bmp.is_blank());
    }
}
