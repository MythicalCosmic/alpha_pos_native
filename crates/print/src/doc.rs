//! A receipt described without knowing the printer: text, rows of columns,
//! rules, gaps, pictures, QR codes and cuts.
//!
//! Sizes are given in printer dots at 203 dpi (8 dots per millimetre) and are
//! scaled for printers with another resolution.

use std::fmt;

/// A receipt (or any other print job) as a list of blocks printed top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub blocks: Vec<Block>,
}

impl Doc {
    /// An empty document.
    pub fn new() -> Doc {
        Doc { blocks: Vec::new() }
    }

    /// Adds any block.
    pub fn push(&mut self, block: Block) -> &mut Doc {
        self.blocks.push(block);
        self
    }

    /// Adds a paragraph that wraps on word boundaries.
    pub fn text(&mut self, text: impl Into<String>, style: Style) -> &mut Doc {
        self.push(Block::Text { text: text.into(), style })
    }

    /// Adds a row of columns.
    pub fn row(&mut self, cells: Vec<Cell>, style: Style) -> &mut Doc {
        self.push(Block::Row { cells, style })
    }

    /// Adds a label on the left and a value on the right, the usual
    /// "Total ........ 125 000" line: `Row[fill(left), fit(right).right()]`.
    pub fn pair(&mut self, left: impl Into<String>, right: impl Into<String>, style: Style) -> &mut Doc {
        self.row(vec![Cell::fill(left), Cell::fit(right).right()], style)
    }

    /// Adds a horizontal line across the paper.
    pub fn rule(&mut self, rule: Rule) -> &mut Doc {
        self.push(Block::Rule(rule))
    }

    /// Adds an empty gap, in dots at 203 dpi.
    pub fn space(&mut self, dots: u16) -> &mut Doc {
        self.push(Block::Space(dots))
    }

    /// Adds a picture (a logo, a signature) `width_pct` percent of the
    /// printable width wide.
    pub fn image(&mut self, image: Gray, width_pct: u8, align: Align) -> &mut Doc {
        self.push(Block::Image { image, width_pct, align })
    }

    /// Adds a centred QR code `size_pct` percent of the printable width wide.
    pub fn qr(&mut self, data: impl Into<String>, size_pct: u8) -> &mut Doc {
        self.push(Block::Qr { data: data.into(), size_pct })
    }

    /// Cuts the paper here, between parts of one job (for example between
    /// kitchen copies). The cut at the very end of a job comes from [`crate::Job`].
    pub fn cut(&mut self) -> &mut Doc {
        self.push(Block::Cut)
    }

    /// Appends all blocks of another document.
    pub fn append(&mut self, other: &Doc) -> &mut Doc {
        self.blocks.extend(other.blocks.iter().cloned());
        self
    }

    /// True when the document has no blocks.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// The parts of the document between [`Block::Cut`]s. Empty parts (two
    /// cuts in a row, or a cut at the very start or end) are skipped.
    pub fn parts(&self) -> impl Iterator<Item = &[Block]> {
        self.blocks.split(|block| matches!(block, Block::Cut)).filter(|part| !part.is_empty())
    }
}

/// One piece of a [`Doc`].
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// A paragraph. Wraps on word boundaries; `'\n'` forces a line break; it
    /// never breaks at a no-break space (U+00A0), so prices written as
    /// "125 000" with a no-break space stay on one line.
    Text { text: String, style: Style },
    /// Columns side by side. [`Width::Fill`] and [`Width::Percent`] cells wrap
    /// inside their column; the other cells sit on the first line. All cells
    /// are top-aligned.
    Row { cells: Vec<Cell>, style: Style },
    /// A horizontal line across the printable width.
    Rule(Rule),
    /// A vertical gap in dots at 203 dpi (scaled for other resolutions).
    Space(u16),
    /// A picture, dithered (Floyd–Steinberg) in raster modes. Pictures that
    /// are already black and white (most logos) are thresholded instead so
    /// their edges stay clean.
    Image { image: Gray, width_pct: u8, align: Align },
    /// A centred QR code; the size is a percentage of the printable width,
    /// rounded down to whole modules.
    Qr { data: String, size_pct: u8 },
    /// A paper cut between parts of one job.
    Cut,
}

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Style {
    pub size: Size,
    pub weight: Weight,
    pub align: Align,
    /// White text on a black band.
    pub invert: bool,
}

impl Style {
    /// Normal size, regular weight, left aligned.
    pub const NORMAL: Style = Style { size: Size::Normal, weight: Weight::Regular, align: Align::Left, invert: false };

    pub const fn size(self, size: Size) -> Style {
        Style { size, ..self }
    }

    pub const fn weight(self, weight: Weight) -> Style {
        Style { weight, ..self }
    }

    pub const fn bold(self) -> Style {
        self.weight(Weight::Bold)
    }

    pub const fn heavy(self) -> Style {
        self.weight(Weight::Heavy)
    }

    pub const fn align(self, align: Align) -> Style {
        Style { align, ..self }
    }

    pub const fn left(self) -> Style {
        self.align(Align::Left)
    }

    pub const fn center(self) -> Style {
        self.align(Align::Center)
    }

    pub const fn right(self) -> Style {
        self.align(Align::Right)
    }

    pub const fn inverted(self) -> Style {
        Style { invert: true, ..self }
    }

    pub const fn small(self) -> Style {
        self.size(Size::Small)
    }

    pub const fn large(self) -> Style {
        self.size(Size::Large)
    }

    pub const fn xlarge(self) -> Style {
        self.size(Size::XLarge)
    }

    pub const fn huge(self) -> Style {
        self.size(Size::Huge)
    }
}

/// Text size, smallest to largest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Size {
    Small,
    #[default]
    Normal,
    Large,
    XLarge,
    /// For order numbers and other text that must be read from a distance.
    Huge,
}

impl Size {
    /// The font size (em height) in dots at 203 dpi and font scale 1.0.
    pub const fn em_dots(self) -> f32 {
        match self {
            Size::Small => 20.0,
            Size::Normal => 24.0,
            Size::Large => 30.0,
            Size::XLarge => 40.0,
            Size::Huge => 112.0,
        }
    }
}

/// Stroke weight. Regular uses Onest Medium rather than Onest Regular because
/// thin strokes fade on thermal paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Weight {
    #[default]
    Regular,
    Bold,
    Heavy,
}

/// Horizontal alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// One column of a [`Block::Row`].
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub text: String,
    pub width: Width,
    pub align: Align,
    /// Overrides the row's weight for this cell.
    pub weight: Option<Weight>,
}

impl Cell {
    /// A cell that takes the space the other cells leave; its text wraps.
    pub fn fill(text: impl Into<String>) -> Cell {
        Cell::with_width(text, Width::Fill)
    }

    /// A cell exactly as wide as its text.
    pub fn fit(text: impl Into<String>) -> Cell {
        Cell::with_width(text, Width::Fit)
    }

    /// A cell `pct` percent of the row wide; its text wraps.
    pub fn percent(text: impl Into<String>, pct: u8) -> Cell {
        Cell::with_width(text, Width::Percent(pct))
    }

    fn with_width(text: impl Into<String>, width: Width) -> Cell {
        Cell { text: text.into(), width, align: Align::Left, weight: None }
    }

    pub fn align(self, align: Align) -> Cell {
        Cell { align, ..self }
    }

    pub fn left(self) -> Cell {
        self.align(Align::Left)
    }

    pub fn center(self) -> Cell {
        self.align(Align::Center)
    }

    pub fn right(self) -> Cell {
        self.align(Align::Right)
    }

    pub fn weight(self, weight: Weight) -> Cell {
        Cell { weight: Some(weight), ..self }
    }

    pub fn bold(self) -> Cell {
        self.weight(Weight::Bold)
    }

    pub fn heavy(self) -> Cell {
        self.weight(Weight::Heavy)
    }
}

/// How wide a [`Cell`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Width {
    /// The space the other cells leave (shared equally between fill cells).
    #[default]
    Fill,
    /// As wide as the text.
    Fit,
    /// A percentage of the row.
    Percent(u8),
}

/// The look of a horizontal line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Rule {
    Solid,
    #[default]
    Dashed,
    Dotted,
    Double,
    Thick,
}

/// A grayscale picture: one byte per pixel, row by row, 0 = black, 255 = white.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Gray {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl fmt::Debug for Gray {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Gray({}x{})", self.width, self.height)
    }
}

impl Gray {
    /// A white picture.
    pub fn new(width: u32, height: u32) -> Gray {
        Gray { width, height, pixels: vec![255; width as usize * height as usize] }
    }

    /// Converts RGBA pixels (4 bytes each, row by row) to gray, laying
    /// transparent parts over white paper. Missing pixels are white.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Gray {
        let count = width as usize * height as usize;
        let mut pixels = vec![255; count];
        for (out, px) in pixels.iter_mut().zip(rgba.as_chunks::<4>().0) {
            *out = over_white(luma(px[0], px[1], px[2]), px[3]);
        }
        Gray { width, height, pixels }
    }

    /// Decodes a PNG file (any colour type and bit depth; transparency is
    /// laid over white paper).
    pub fn from_png(bytes: &[u8]) -> Result<Gray, ImageError> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(ImageError::png)?;
        let size = reader.output_buffer_size().ok_or_else(|| ImageError("the picture is too large".into()))?;
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf).map_err(ImageError::png)?;
        let (width, height) = (info.width, info.height);
        let mut pixels = Vec::with_capacity(width as usize * height as usize);
        for row in buf.chunks(info.line_size.max(1)).take(height as usize) {
            match info.color_type {
                png::ColorType::Grayscale => pixels.extend_from_slice(&row[..width as usize]),
                png::ColorType::GrayscaleAlpha => {
                    pixels.extend(row.as_chunks::<2>().0.iter().map(|p| over_white(p[0], p[1])));
                }
                png::ColorType::Rgb => pixels.extend(row.as_chunks::<3>().0.iter().map(|p| luma(p[0], p[1], p[2]))),
                png::ColorType::Rgba => {
                    pixels.extend(row.as_chunks::<4>().0.iter().map(|p| over_white(luma(p[0], p[1], p[2]), p[3])));
                }
                png::ColorType::Indexed => {
                    return Err(ImageError("the picture uses an unsupported colour type".into()));
                }
            }
        }
        pixels.resize(width as usize * height as usize, 255);
        Ok(Gray { width, height, pixels })
    }

    /// The pixel at (x, y); white outside the picture.
    pub fn get(&self, x: u32, y: u32) -> u8 {
        if x >= self.width || y >= self.height {
            return 255;
        }
        self.pixels.get(y as usize * self.width as usize + x as usize).copied().unwrap_or(255)
    }

    /// True when the picture has no pixels.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Perceived brightness (ITU-R BT.601 weights).
fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((299 * r as u32 + 587 * g as u32 + 114 * b as u32 + 500) / 1000) as u8
}

/// Lays a gray value with `alpha` coverage over white paper.
fn over_white(value: u8, alpha: u8) -> u8 {
    let a = alpha as u32;
    ((value as u32 * a + 255 * (255 - a) + 127) / 255) as u8
}

/// A picture could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageError(pub String);

impl ImageError {
    fn png(err: png::DecodingError) -> ImageError {
        ImageError(format!("not a readable PNG file ({err})"))
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Could not read the picture: {}", self.0)
    }
}

impl std::error::Error for ImageError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_and_parts() {
        let mut doc = Doc::new();
        doc.text("A", Style::NORMAL).cut().cut().pair("Total", "125 000", Style::NORMAL.bold()).cut();
        let parts: Vec<_> = doc.parts().collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].len(), 1);
        match &parts[1][0] {
            Block::Row { cells, style } => {
                assert_eq!(cells[0].width, Width::Fill);
                assert_eq!(cells[1].width, Width::Fit);
                assert_eq!(cells[1].align, Align::Right);
                assert_eq!(style.weight, Weight::Bold);
            }
            other => panic!("unexpected block {other:?}"),
        }
    }

    #[test]
    fn style_helpers() {
        let s = Style::NORMAL.size(Size::Large).heavy().center().inverted();
        assert_eq!(s, Style { size: Size::Large, weight: Weight::Heavy, align: Align::Center, invert: true });
        assert_eq!(Style::default(), Style::NORMAL);
        assert!(Size::Small < Size::Normal && Size::XLarge < Size::Huge);
    }

    #[test]
    fn rgba_over_white() {
        let g = Gray::from_rgba(3, 1, &[0, 0, 0, 255, 0, 0, 0, 0, 255, 255, 255, 128]);
        assert_eq!(g.pixels, vec![0, 255, 255]);
        // Short input: missing pixels are white.
        assert_eq!(Gray::from_rgba(2, 1, &[0, 0, 0, 255]).pixels, vec![0, 255]);
    }

    #[test]
    fn png_round_trip_gray_alpha() {
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, 2, 1);
            enc.set_color(png::ColorType::GrayscaleAlpha);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[0, 255, 0, 0]).unwrap();
        }
        let g = Gray::from_png(&bytes).unwrap();
        assert_eq!((g.width, g.height, g.pixels.clone()), (2, 1, vec![0, 255]));
        assert!(Gray::from_png(b"not a png").is_err());
    }
}
