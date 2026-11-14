//! Drawing a [`Doc`] as a 1-bit picture the width of the paper. Every raster
//! printer language prints exactly this picture, so a receipt looks the same
//! on every printer and the on-screen preview is what comes out.

use std::fmt;

use crate::dither;
use crate::doc::{Align, Block, Cell, Doc, Gray, Rule, Size, Style, Weight, Width};
use crate::font::{Face, Glyph, Ink};
use crate::layout;

/// A 1-bit picture: row by row, `stride()` bytes per row, the most
/// significant bit is the leftmost dot, 1 = black.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bits: Vec<u8>,
}

impl fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bitmap({}x{})", self.width, self.height)
    }
}

impl Bitmap {
    /// A white picture.
    pub fn new(width: u32, height: u32) -> Bitmap {
        let stride = (width as usize).div_ceil(8);
        Bitmap { width, height, bits: vec![0; stride * height as usize] }
    }

    /// Bytes per row.
    pub fn stride(&self) -> usize {
        (self.width as usize).div_ceil(8)
    }

    /// True when the dot at (x, y) is black; false outside the picture.
    pub fn get(&self, x: u32, y: u32) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let i = y as usize * self.stride() + x as usize / 8;
        self.bits.get(i).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)
    }

    /// Sets the dot at (x, y) to black or white; ignored outside the picture.
    pub fn set(&mut self, x: u32, y: u32, black: bool) {
        if x >= self.width || y >= self.height {
            return;
        }
        let i = y as usize * self.stride() + x as usize / 8;
        if let Some(byte) = self.bits.get_mut(i) {
            let mask = 0x80 >> (x % 8);
            if black {
                *byte |= mask;
            } else {
                *byte &= !mask;
            }
        }
    }

    /// Like [`Bitmap::set`] with signed coordinates (clipped).
    pub(crate) fn put(&mut self, x: i32, y: i32, black: bool) {
        if x >= 0 && y >= 0 {
            self.set(x as u32, y as u32, black);
        }
    }

    /// The bytes of one row.
    pub fn row(&self, y: u32) -> &[u8] {
        let stride = self.stride();
        let start = (y as usize * stride).min(self.bits.len());
        &self.bits[start..(start + stride).min(self.bits.len())]
    }

    /// Paints a rectangle (clipped to the picture).
    pub fn fill_rect(&mut self, x: i32, y: i32, width: i32, height: i32, black: bool) {
        let x0 = x.max(0);
        let x1 = (x + width).min(self.width as i32);
        let y0 = y.max(0);
        let y1 = (y + height).min(self.height as i32);
        for yy in y0..y1 {
            for xx in x0..x1 {
                self.set(xx as u32, yy as u32, black);
            }
        }
    }

    /// Adds `other` below this picture (left-aligned and clipped when the
    /// widths differ).
    pub fn append(&mut self, other: &Bitmap) {
        if other.width == self.width {
            self.bits.extend_from_slice(&other.bits);
            self.height += other.height;
            return;
        }
        let top = self.height;
        self.height += other.height;
        self.bits.resize(self.stride() * self.height as usize, 0);
        for y in 0..other.height {
            for x in 0..other.width.min(self.width) {
                if other.get(x, y) {
                    self.set(x, top + y, true);
                }
            }
        }
    }

    /// True when no dot is black.
    pub fn is_blank(&self) -> bool {
        self.bits.iter().all(|&b| b == 0)
    }

    /// The picture as a 1-bit grayscale PNG file.
    pub fn to_png(&self) -> Vec<u8> {
        let (width, height) = (self.width.max(1), self.height.max(1));
        let source = if self.width == 0 || self.height == 0 { Bitmap::new(1, 1) } else { self.clone() };
        // PNG grays are 0 = black, so the bits are inverted.
        let data: Vec<u8> = source.bits.iter().map(|b| !b).collect();
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        encoder.set_compression(png::Compression::Fast);
        let written = encoder.write_header().and_then(|mut writer| {
            writer.write_image_data(&data)?;
            writer.finish()
        });
        match written {
            Ok(()) => out,
            // Encoding into memory only fails for impossible sizes.
            Err(_) => Vec::new(),
        }
    }

    /// RGBA pixels (black or white, opaque) for on-screen previews.
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for y in 0..self.height {
            for x in 0..self.width {
                let v = if self.get(x, y) { 0 } else { 255 };
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        out
    }

    /// The picture as gray pixels (0 or 255).
    pub fn to_gray(&self) -> Gray {
        let mut pixels = Vec::with_capacity(self.width as usize * self.height as usize);
        for y in 0..self.height {
            for x in 0..self.width {
                pixels.push(if self.get(x, y) { 0 } else { 255 });
            }
        }
        Gray { width: self.width, height: self.height, pixels }
    }
}

/// How to draw a document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOptions {
    /// Printable width in dots (576 for 80 mm paper at 203 dpi).
    pub width_dots: u32,
    /// Printer resolution; sizes given at 203 dpi are scaled to it.
    pub dpi: u32,
    /// Text size multiplier (0.8 to 1.5).
    pub scale: f32,
    /// 0 to 100: higher draws text strokes bolder and pictures darker.
    pub darkness: u8,
    /// Blank dots kept at the left and right edges.
    pub margin_dots: u16,
}

impl Default for RenderOptions {
    fn default() -> RenderOptions {
        RenderOptions { width_dots: 576, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 }
    }
}

/// Draws the whole document as one picture. Its height is the content
/// height; a [`Block::Cut`] shows as a gap (printers cut using
/// [`render_parts`]).
pub fn render(doc: &Doc, opts: &RenderOptions) -> Bitmap {
    Renderer::new(opts).blocks(&doc.blocks)
}

/// Draws each part of the document between cuts as its own picture.
pub fn render_parts(doc: &Doc, opts: &RenderOptions) -> Vec<Bitmap> {
    let renderer = Renderer::new(opts);
    doc.parts().map(|part| renderer.blocks(part)).collect()
}

/// Sizes at 203 dpi.
const CELL_GAP_EM: f32 = 0.5;
const INVERT_INSET_EM: f32 = 0.4;
const RULE_PAD: f32 = 10.0;
const RULE_LINE: f32 = 2.0;
const DASH_ON: f32 = 10.0;
const DASH_OFF: f32 = 6.0;
const DOT_PERIOD: f32 = 6.0;
const DOUBLE_GAP: f32 = 3.0;
const THICK_LINE: f32 = 5.0;
const CUT_GAP: f32 = 40.0;
const QR_QUIET_MIN: f32 = 8.0;

/// Draws blocks for one set of options.
pub(crate) struct Renderer {
    width: u32,
    left: i32,
    avail: i32,
    dpi_factor: f32,
    font_scale: f32,
    threshold: f32,
    darkness: u8,
}

impl Renderer {
    pub(crate) fn new(opts: &RenderOptions) -> Renderer {
        let width = opts.width_dots.clamp(8, 8192);
        let margin = (opts.margin_dots as i32).min(width as i32 / 4);
        let darkness = opts.darkness.min(100);
        Renderer {
            width,
            left: margin,
            avail: width as i32 - 2 * margin,
            dpi_factor: opts.dpi.clamp(60, 1200) as f32 / 203.0,
            font_scale: if opts.scale.is_finite() { opts.scale.clamp(0.5, 3.0) } else { 1.0 },
            // 50 → half-covered pixels print; 100 → a fifth covered is enough.
            threshold: (0.5 - (darkness as f32 - 50.0) * 0.006).clamp(0.15, 0.85),
            darkness,
        }
    }

    /// Dots at this resolution for a length given at 203 dpi.
    fn dots(&self, at_203: f32) -> i32 {
        (at_203 * self.dpi_factor).round() as i32
    }

    pub(crate) fn face(&self, size: Size, weight: Weight) -> Face {
        Face::new(weight, size.em_dots() * self.dpi_factor * self.font_scale)
    }

    pub(crate) fn blocks(&self, blocks: &[Block]) -> Bitmap {
        let mut out = Bitmap::new(self.width, 0);
        for block in blocks {
            out.append(&self.block(block));
        }
        out
    }

    pub(crate) fn block(&self, block: &Block) -> Bitmap {
        match block {
            Block::Text { text, style } => self.text(text, *style),
            Block::Row { cells, style } => self.row(cells, *style),
            Block::Rule(rule) => self.rule(*rule),
            Block::Space(dots) => Bitmap::new(self.width, self.dots(*dots as f32).max(0) as u32),
            Block::Image { image, width_pct, align } => self.image(image, *width_pct, *align),
            Block::Qr { data, size_pct } => self.qr(data, *size_pct),
            Block::Cut => Bitmap::new(self.width, self.dots(CUT_GAP) as u32),
        }
    }

    fn text(&self, text: &str, style: Style) -> Bitmap {
        let face = self.face(style.size, style.weight);
        let glyphs = face.shape(text);
        let inset = if style.invert { (face.em * INVERT_INSET_EM).round() as i32 } else { 0 };
        let avail = (self.avail - 2 * inset).max(1);
        let lines = layout::wrap(&glyphs, avail as f32);
        let mut out = Bitmap::new(self.width, lines.len() as u32 * face.line_height as u32);
        if style.invert {
            out.fill_rect(self.left, 0, self.avail, out.height as i32, true);
        }
        for (i, range) in lines.iter().enumerate() {
            let run = &glyphs[range.clone()];
            let x = self.left + inset + offset(style.align, avail, layout::run_width(run));
            face.draw(run, x, i as i32 * face.line_height, &mut out, self.ink(style.invert));
        }
        out
    }

    fn row(&self, cells: &[Cell], style: Style) -> Bitmap {
        if cells.is_empty() {
            return Bitmap::new(self.width, 0);
        }
        let faces: Vec<Face> = cells.iter().map(|c| self.face(style.size, c.weight.unwrap_or(style.weight))).collect();
        let shaped: Vec<Vec<Glyph>> = cells.iter().zip(&faces).map(|(c, f)| f.shape(&c.text)).collect();
        let natural: Vec<f32> = shaped.iter().map(|g| layout::natural_width(g)).collect();
        let em = faces[0].em;
        let inset = if style.invert { (em * INVERT_INSET_EM).round() as i32 } else { 0 };
        let total = (self.avail - 2 * inset).max(1);
        let gap = (em * CELL_GAP_EM).round();
        let widths = layout::column_widths(cells, total as f32, gap, &natural);

        // Whole-dot column edges; any width left over (rows without fill
        // cells) positions the group by the row's alignment.
        let used = widths.iter().sum::<f32>() + gap * (cells.len() - 1) as f32;
        let shift = if cells.iter().any(|c| c.width == Width::Fill) { 0 } else { offset(style.align, total, used) };
        let mut edges = Vec::with_capacity(cells.len());
        let mut x = 0.0f32;
        for w in &widths {
            let x0 = self.left + inset + shift + x.round() as i32;
            let x1 = self.left + inset + shift + (x + w).round() as i32;
            edges.push((x0, x1.max(x0 + 1)));
            x += w + gap;
        }

        // Wrap against the exact (unrounded) widths, so a fit cell always
        // holds its text on one line; half a dot of slack absorbs float noise.
        let lines: Vec<Vec<std::ops::Range<usize>>> = shaped.iter().zip(&widths).map(|(glyphs, w)| layout::wrap(glyphs, w + 0.5)).collect();
        let line_height = faces.iter().map(|f| f.line_height).max().unwrap_or(1);
        let rows = lines.iter().map(Vec::len).max().unwrap_or(1) as i32;
        let mut out = Bitmap::new(self.width, (rows * line_height) as u32);
        if style.invert {
            out.fill_rect(self.left, 0, self.avail, out.height as i32, true);
        }
        for (i, cell) in cells.iter().enumerate() {
            let (x0, x1) = edges[i];
            for (n, range) in lines[i].iter().enumerate() {
                let run = &shaped[i][range.clone()];
                let x = x0 + offset(cell.align, x1 - x0, layout::run_width(run));
                faces[i].draw(run, x, n as i32 * line_height, &mut out, self.ink(style.invert));
            }
        }
        out
    }

    /// Black text, or white text on a black band, kept inside the margins.
    fn ink(&self, inverted: bool) -> Ink {
        Ink { black: !inverted, threshold: self.threshold, clip: (self.left, self.left + self.avail) }
    }

    fn rule(&self, rule: Rule) -> Bitmap {
        let pad = self.dots(RULE_PAD).max(1);
        let line = self.dots(RULE_LINE).max(1);
        let thick = self.dots(THICK_LINE).max(2);
        let gap = self.dots(DOUBLE_GAP).max(1);
        let body = match rule {
            Rule::Solid | Rule::Dashed | Rule::Dotted => line,
            Rule::Double => 2 * line + gap,
            Rule::Thick => thick,
        };
        let mut out = Bitmap::new(self.width, (2 * pad + body) as u32);
        let (x, w) = (self.left, self.avail);
        match rule {
            Rule::Solid => out.fill_rect(x, pad, w, line, true),
            Rule::Thick => out.fill_rect(x, pad, w, thick, true),
            Rule::Double => {
                out.fill_rect(x, pad, w, line, true);
                out.fill_rect(x, pad + line + gap, w, line, true);
            }
            Rule::Dashed => {
                for (start, len) in pattern(w, self.dots(DASH_ON).max(2), self.dots(DASH_OFF).max(1)) {
                    out.fill_rect(x + start, pad, len, line, true);
                }
            }
            Rule::Dotted => {
                let period = self.dots(DOT_PERIOD).max(line + 1);
                for (start, len) in pattern(w, line, period - line) {
                    out.fill_rect(x + start, pad, len, line, true);
                }
            }
        }
        out
    }

    fn image(&self, image: &Gray, width_pct: u8, align: Align) -> Bitmap {
        if image.is_empty() || image.pixels.len() < image.width as usize * image.height as usize {
            return Bitmap::new(self.width, 0);
        }
        // 0 % means the picture's own size, one pixel per dot.
        let width = if width_pct == 0 {
            (image.width as i32).min(self.avail)
        } else {
            ((self.avail as f32 * width_pct.min(100) as f32 / 100.0).round() as i32).clamp(1, self.avail)
        };
        let height = ((image.height as f64 * width as f64 / image.width as f64).round() as i32).max(1);
        let mut pixels = dither::resize(image, width as u32, height as u32);
        let line_art = dither::is_line_art(image);
        if !line_art && self.darkness != 50 {
            let curve = dither::darkness_curve(self.darkness);
            pixels.iter_mut().for_each(|p| *p = curve[*p as usize]);
        }
        let threshold = (128 + (self.darkness as i32 - 50) * 3 / 2).clamp(40, 215) as u8;
        let mut out = Bitmap::new(self.width, height as u32);
        let x0 = self.left + offset(align, self.avail, width as f32);
        dither::draw(&pixels, width as usize, height as usize, &mut out, x0, line_art, threshold);
        out
    }

    fn qr(&self, data: &str, size_pct: u8) -> Bitmap {
        let Some(code) = crate::qr::encode(data) else {
            // Too long for any QR code: print the data so nothing is lost.
            return self.text(data, Style::NORMAL.small().center());
        };
        let n = code.size();
        let target = (self.avail as f32 * size_pct.clamp(1, 100) as f32 / 100.0) as i32;
        let mut module = target / n;
        // Phones read 3-dot modules reliably; go below only if the paper is too narrow.
        let floor = (3 * self.dots(1.0).max(1)).min(self.avail / n).max(1);
        module = module.max(floor);
        let side = module * n;
        let quiet = (2 * module).max(self.dots(QR_QUIET_MIN));
        let mut out = Bitmap::new(self.width, (side + 2 * quiet) as u32);
        let x0 = self.left + (self.avail - side) / 2;
        for y in 0..n {
            let mut x = 0;
            while x < n {
                if code.get_module(x, y) {
                    let start = x;
                    while x < n && code.get_module(x, y) {
                        x += 1;
                    }
                    out.fill_rect(x0 + start * module, quiet + y * module, (x - start) * module, module, true);
                } else {
                    x += 1;
                }
            }
        }
        out
    }
}

/// Where a run of `content` width starts inside `room` for an alignment.
pub(crate) fn offset(align: Align, room: i32, content: f32) -> i32 {
    let free = (room as f32 - content).max(0.0);
    match align {
        Align::Left => 0,
        Align::Center => (free / 2.0).round() as i32,
        Align::Right => free.round() as i32,
    }
}

/// An on/off pattern exactly filling `total` dots: whole marks at both ends,
/// with the leftover spread over the gaps.
fn pattern(total: i32, on: i32, off: i32) -> Vec<(i32, i32)> {
    if total <= on {
        return vec![(0, total.max(0))];
    }
    let count = ((total + off) / (on + off)).max(1);
    let gaps = count - 1;
    let extra = total - count * on - gaps * off;
    let mut out = Vec::with_capacity(count as usize);
    let mut x = 0;
    for i in 0..count {
        out.push((x, on));
        if gaps > 0 {
            x += on + off + extra * (i + 1) / gaps - extra * i / gaps;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(width: u32) -> RenderOptions {
        RenderOptions { width_dots: width, ..RenderOptions::default() }
    }

    #[test]
    fn bitmap_bits_msb_first() {
        let mut b = Bitmap::new(10, 2);
        assert_eq!(b.stride(), 2);
        b.set(0, 0, true);
        b.set(9, 1, true);
        assert_eq!(b.bits, vec![0x80, 0, 0, 0x40]);
        assert!(b.get(0, 0) && b.get(9, 1) && !b.get(1, 0) && !b.get(50, 50));
        b.set(0, 0, false);
        assert_eq!(b.bits[0], 0);
    }

    #[test]
    fn png_and_rgba() {
        let mut b = Bitmap::new(3, 2);
        b.set(1, 0, true);
        let g = Gray::from_png(&b.to_png()).unwrap();
        assert_eq!(g.pixels, vec![255, 0, 255, 255, 255, 255]);
        assert_eq!(&b.to_rgba()[4..8], &[0, 0, 0, 255]);
        assert!(!Bitmap::new(0, 0).to_png().is_empty());
    }

    #[test]
    fn pattern_fills_exactly() {
        for total in [100, 383, 512, 576] {
            let p = pattern(total, 10, 6);
            assert_eq!(p.first().map(|s| s.0), Some(0));
            let last = p.last().unwrap();
            assert_eq!(last.0 + last.1, total);
        }
    }

    #[test]
    fn render_heights_and_parts() {
        let mut doc = Doc::new();
        doc.text("Hello", Style::NORMAL).cut().space(10).rule(Rule::Solid);
        let o = opts(384);
        let whole = render(&doc, &o);
        let parts = render_parts(&doc, &o);
        assert_eq!(whole.width, 384);
        assert_eq!(parts.len(), 2);
        assert_eq!(whole.height, parts[0].height + parts[1].height + 40);
        assert!(!parts[0].is_blank());
    }

    #[test]
    fn margins_keep_ink_inside() {
        let mut doc = Doc::new();
        doc.rule(Rule::Solid).text("W".repeat(80), Style::NORMAL.bold());
        let bmp = render(&doc, &RenderOptions { margin_dots: 16, ..opts(384) });
        for y in 0..bmp.height {
            for x in (0..16).chain(368..384) {
                assert!(!bmp.get(x, y), "ink in the margin at {x},{y}");
            }
        }
    }

    #[test]
    fn dpi_scales_sizes() {
        let mut doc = Doc::new();
        doc.space(203);
        assert_eq!(render(&doc, &RenderOptions { dpi: 180, ..opts(512) }).height, 180);
    }

    #[test]
    fn qr_whole_modules_centered() {
        let mut doc = Doc::new();
        doc.qr("https://ofd.soliq.uz/check?t=UZ123&r=42", 50);
        let bmp = render(&doc, &opts(576));
        let code = crate::qr::encode("https://ofd.soliq.uz/check?t=UZ123&r=42").unwrap();
        // Find the first black row and measure the finder pattern width.
        let y = (0..bmp.height).find(|&y| (0..576).any(|x| bmp.get(x, y))).unwrap();
        let xs: Vec<u32> = (0..576).filter(|&x| bmp.get(x, y)).collect();
        let (first, last) = (xs[0], *xs.last().unwrap());
        let side = last - first + 1;
        assert_eq!(side % code.size() as u32, 0, "whole modules");
        let module = side / code.size() as u32;
        assert_eq!(module, 288 / code.size() as u32);
        assert!((first as i32 - (576 - last as i32 - 1)).abs() <= 1, "centred");
    }

    /// Paper widths as (dots, dpi): 58 mm, 80 mm Epson TM-T88, 80 mm.
    const PAPERS: [(u32, u32); 3] = [(384, 203), (512, 180), (576, 203)];

    const PARAGRAPH: &str = "Oʻzbekcha: gʻoʻsht, choʻchqa — Rahmat! Спасибо за покупку! \
        Қовурилган гўшт, ҳалол. Lavash tovuqli katta, achchiq sous bilan, \
        jami 1\u{a0}250\u{a0}000 soʻm.";

    #[test]
    fn text_lines_fill_but_never_exceed_each_width() {
        for (width, dpi) in PAPERS {
            let r = Renderer::new(&RenderOptions { width_dots: width, dpi, ..RenderOptions::default() });
            let face = r.face(Size::Normal, Weight::Regular);
            let glyphs = face.shape(PARAGRAPH);
            let lines = layout::wrap(&glyphs, r.avail as f32);
            assert!(lines.len() >= 2, "{width}: the paragraph wraps");
            for (i, range) in lines.iter().enumerate() {
                let w = layout::run_width(&glyphs[range.clone()]);
                assert!(w <= r.avail as f32 + 0.01, "{width}: line {i} is {w} dots wide");
                // Greedy filling: the next word would not have fitted.
                if let Some(next) = lines.get(i + 1) {
                    let word_end =
                        (next.start..next.end).find(|&k| matches!(glyphs[k].kind, crate::layout::Kind::Space | crate::layout::Kind::Glue)).unwrap_or(next.end);
                    let with_next = layout::run_width(&glyphs[range.start..word_end]);
                    assert!(with_next > r.avail as f32, "{width}: line {i} could have taken the next word");
                }
            }
            // The picture is exactly the paper width and holds every line.
            let mut doc = Doc::new();
            doc.text(PARAGRAPH, Style::NORMAL);
            let bmp = render(&doc, &RenderOptions { width_dots: width, dpi, ..RenderOptions::default() });
            assert_eq!(bmp.width, width);
            assert_eq!(bmp.height, lines.len() as u32 * face.line_height as u32);
        }
    }

    #[test]
    fn prices_with_no_break_spaces_stay_whole() {
        let price = "1\u{a0}250\u{a0}000";
        for (width, dpi) in PAPERS {
            let r = Renderer::new(&RenderOptions { width_dots: width, dpi, ..RenderOptions::default() });
            for size in [Size::Normal, Size::Large, Size::XLarge] {
                let face = r.face(size, Weight::Bold);
                let text = format!("Jami toʻlov: {price} soʻm, naqd pul bilan");
                let glyphs = face.shape(&text);
                let start = text.chars().position(|c| c == '1').unwrap();
                let number = start..start + price.chars().count();
                // Narrow the column step by step; while the price fits on a
                // line of its own it must never be split.
                let price_width = layout::run_width(&glyphs[number.clone()]);
                let mut max = r.avail as f32;
                while max >= price_width {
                    for line in layout::wrap(&glyphs, max) {
                        let inside = line.start > number.start && line.start < number.end;
                        assert!(!inside, "{width} {size:?} at {max}: the price was split");
                    }
                    max -= 7.0;
                }
            }
        }
    }

    #[test]
    fn long_item_name_wraps_but_price_stays_on_first_line() {
        for (width, dpi) in PAPERS {
            let opts = RenderOptions { width_dots: width, dpi, ..RenderOptions::default() };
            let mut doc = Doc::new();
            doc.row(vec![Cell::fill("Lavash tovuqli katta, achchiq sous va qovurilgan kartoshka bilan"), Cell::fit("64\u{a0}000").right()], Style::NORMAL);
            let bmp = render(&doc, &opts);
            let r = Renderer::new(&opts);
            let face = r.face(Size::Normal, Weight::Regular);
            let line = face.line_height as u32;
            assert!(bmp.height >= 2 * line, "{width}: the name wraps");
            // The price column (right edge) has ink on the first line only.
            let price = layout::run_width(&face.shape("64\u{a0}000")).ceil() as u32;
            let first_line_ink = (0..line).any(|y| (width - price..width).any(|x| bmp.get(x, y)));
            let later_ink = (line..bmp.height).any(|y| (width - price..width).any(|x| bmp.get(x, y)));
            assert!(first_line_ink, "{width}: the price is printed");
            assert!(!later_ink, "{width}: nothing below the price");
            // The price ends at the right edge.
            assert!((0..line).any(|y| (width - 4..width).any(|x| bmp.get(x, y))), "{width}: right-aligned");
        }
    }
}
