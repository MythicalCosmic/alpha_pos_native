//! A pack's pictures: PNG files decoded to RGBA (any colour type and bit
//! depth), sized for the screens once at start-up (a 4000 px logo drawn at
//! 40 px every frame would be slow on a weak PC), and read for how they sit
//! on a ground. Also the receipt logo a pack without `receipt.png` prints:
//! the mark and the name, drawn by the receipt engine.

use alpha_pos_print::{Align, Doc, Gray, RenderOptions, Style};

/// Pixels as straight (not premultiplied) RGBA, row by row.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// What a PNG says about itself, before its pixels are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    /// One bit per pixel, black and white (a receipt logo as printers take it).
    pub one_bit: bool,
}

/// The size and kind of a PNG, without decoding it.
pub fn header(bytes: &[u8]) -> Result<Header, String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let reader = decoder.read_info().map_err(|e| format!("not a PNG the till can read ({e})"))?;
    let info = reader.info();
    let one_bit = info.bit_depth == png::BitDepth::One && matches!(info.color_type, png::ColorType::Grayscale | png::ColorType::Indexed);
    Ok(Header { width: info.width, height: info.height, one_bit })
}

/// Decodes a PNG. Pictures larger than `max_side` on either side are refused
/// (the memory a weak PC would need to open them).
pub fn decode(bytes: &[u8], max_side: u32) -> Result<Picture, String> {
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: 96 * 1024 * 1024 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| format!("not a PNG the till can read ({e})"))?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 {
        return Err("the picture is empty".into());
    }
    if width > max_side || height > max_side {
        return Err(format!("{width}x{height} px is too large (at most {max_side} px a side)"));
    }
    let size = reader.output_buffer_size().ok_or("the picture is too large")?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("the picture is damaged ({e})"))?;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for row in buf.chunks(info.line_size.max(1)).take(height as usize) {
        match info.color_type {
            png::ColorType::Grayscale => row[..width as usize].iter().for_each(|&g| rgba.extend_from_slice(&[g, g, g, 255])),
            png::ColorType::GrayscaleAlpha => row.as_chunks::<2>().0.iter().take(width as usize).for_each(|p| rgba.extend_from_slice(&[p[0], p[0], p[0], p[1]])),
            png::ColorType::Rgb => row.as_chunks::<3>().0.iter().take(width as usize).for_each(|p| rgba.extend_from_slice(&[p[0], p[1], p[2], 255])),
            png::ColorType::Rgba => rgba.extend_from_slice(&row[..width as usize * 4]),
            png::ColorType::Indexed => return Err("the picture uses a colour type the till cannot read".into()),
        }
    }
    rgba.resize(width as usize * height as usize * 4, 0);
    Ok(Picture { width, height, rgba })
}

/// How a picture sits on a ground.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tone {
    /// The share of the square the picture covers (0–1).
    pub cover: f32,
    /// The average lightness of what it covers (WCAG luminance, 0–1).
    pub luminance: f32,
}

impl Tone {
    /// A tile, a badge or a photo: it brings its own ground and reads on any.
    pub fn grounded(&self) -> bool {
        self.cover >= 0.7
    }

    /// Mostly dark lines: it needs a light ground (on a near-black frame it
    /// would read at under 2:1).
    pub fn dark(&self) -> bool {
        !self.grounded() && self.luminance < 0.07
    }

    /// Mostly light lines: it needs a dark ground (under 2:1 on white).
    pub fn light(&self) -> bool {
        !self.grounded() && self.luminance > 0.5
    }
}

impl Picture {
    pub fn ratio(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }

    /// The picture made smaller to fit in `max_w` × `max_h` (never larger).
    pub fn fit(&self, max_w: u32, max_h: u32) -> Picture {
        let scale = (max_w as f64 / self.width as f64).min(max_h as f64 / self.height as f64);
        if scale >= 1.0 {
            return self.clone();
        }
        let w = ((self.width as f64 * scale).round() as u32).max(1);
        let h = ((self.height as f64 * scale).round() as u32).max(1);
        self.resized(w, h)
    }

    /// The picture centred on a transparent square (a mark that is not square).
    pub fn square(&self) -> Picture {
        if self.width == self.height {
            return self.clone();
        }
        let side = self.width.max(self.height);
        let (dx, dy) = ((side - self.width) / 2, (side - self.height) / 2);
        let mut out = vec![0u8; side as usize * side as usize * 4];
        for y in 0..self.height as usize {
            let from = y * self.width as usize * 4;
            let to = ((y + dy as usize) * side as usize + dx as usize) * 4;
            out[to..to + self.width as usize * 4].copy_from_slice(&self.rgba[from..from + self.width as usize * 4]);
        }
        Picture { width: side, height: side, rgba: out }
    }

    /// Area averaging over premultiplied pixels: sharp when shrinking, and
    /// no dark fringe where the picture turns transparent.
    fn resized(&self, w: u32, h: u32) -> Picture {
        let (sw, sh) = (self.width as usize, self.height as usize);
        let (dw, dh) = (w as usize, h as usize);
        let cols = spans(sw, dw);
        let rows = spans(sh, dh);
        let px = |x: usize, y: usize| {
            let i = (y * sw + x) * 4;
            let a = self.rgba[i + 3] as f32 / 255.0;
            [self.rgba[i] as f32 * a, self.rgba[i + 1] as f32 * a, self.rgba[i + 2] as f32 * a, a * 255.0]
        };
        let mut horizontal = vec![[0f32; 4]; dw * sh];
        for y in 0..sh {
            for (x, taps) in cols.iter().enumerate() {
                let mut acc = [0f32; 4];
                for &(sx, weight) in taps {
                    let p = px(sx, y);
                    for c in 0..4 {
                        acc[c] += p[c] * weight;
                    }
                }
                horizontal[y * dw + x] = acc;
            }
        }
        let mut out = vec![0u8; dw * dh * 4];
        for (y, taps) in rows.iter().enumerate() {
            for x in 0..dw {
                let mut acc = [0f32; 4];
                for &(sy, weight) in taps {
                    let p = horizontal[sy * dw + x];
                    for c in 0..4 {
                        acc[c] += p[c] * weight;
                    }
                }
                let i = (y * dw + x) * 4;
                let a = acc[3];
                if a > 0.0 {
                    for c in 0..3 {
                        out[i + c] = (acc[c] * 255.0 / a).round().clamp(0.0, 255.0) as u8;
                    }
                }
                out[i + 3] = a.round().clamp(0.0, 255.0) as u8;
            }
        }
        Picture { width: w, height: h, rgba: out }
    }

    /// How much of the square it covers and how light that is.
    pub fn tone(&self) -> Tone {
        let (mut alpha, mut light) = (0f64, 0f64);
        for p in self.rgba.as_chunks::<4>().0 {
            let a = p[3] as f64 / 255.0;
            if a > 0.0 {
                alpha += a;
                light += a * crate::theme::luminance(u32::from_be_bytes([0, p[0], p[1], p[2]])) as f64;
            }
        }
        let side = self.width.max(self.height) as f64;
        let cover = (alpha / (side * side)).clamp(0.0, 1.0) as f32;
        Tone { cover, luminance: if alpha > 0.0 { (light / alpha) as f32 } else { 0.0 } }
    }

    /// The picture's own colour: the average of its solid, colourful pixels
    /// (a pack without a primary colour takes it), if it has any.
    pub fn dominant(&self) -> Option<u32> {
        let (mut sum, mut n) = ([0f64; 3], 0f64);
        for p in self.rgba.as_chunks::<4>().0 {
            if p[3] < 200 {
                continue;
            }
            let (hi, lo) = (p[0].max(p[1]).max(p[2]) as f64, p[0].min(p[1]).min(p[2]) as f64);
            if hi < 40.0 || (hi - lo) / hi < 0.3 {
                continue;
            }
            for c in 0..3 {
                sum[c] += p[c] as f64;
            }
            n += 1.0;
        }
        (n >= 1.0 && n >= (self.width * self.height) as f64 * 0.02).then(|| {
            let c = |i: usize| (sum[i] / n).round() as u32;
            c(0) << 16 | c(1) << 8 | c(2)
        })
    }
}

/// For each output index, the source indices it averages and their weights.
fn spans(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = src as f64 / dst as f64;
    (0..dst)
        .map(|i| {
            let (start, end) = (i as f64 * scale, ((i + 1) as f64 * scale).min(src as f64));
            let mut taps = Vec::new();
            let mut s = start.floor() as usize;
            while (s as f64) < end && s < src {
                let cover = (end.min(s as f64 + 1.0) - start.max(s as f64)).max(0.0);
                if cover > 0.0 {
                    taps.push((s, (cover / (end - start)) as f32));
                }
                s += 1;
            }
            if taps.is_empty() {
                taps.push((start.floor().min(src as f64 - 1.0) as usize, 1.0));
            }
            taps
        })
        .collect()
}

/// A receipt logo for a pack without one: the mark over the cafe's name in
/// the receipt's heavy type, 1-bit and 576 dots across, at most 400 high.
pub fn receipt_logo(mark: Option<&Picture>, name: &str) -> Vec<u8> {
    let mut doc = Doc::new();
    if let Some(mark) = mark {
        let small = mark.fit(512, 512);
        doc.image(Gray::from_rgba(small.width, small.height, &small.rgba), 36, Align::Center);
        doc.space(10);
    }
    doc.text(crate::i18n::upper(name.trim()), Style::NORMAL.xlarge().heavy().center());
    let mut bitmap = alpha_pos_print::render(&doc, &RenderOptions { width_dots: 576, dpi: 203, scale: 1.0, darkness: 50, margin_dots: 0 });
    if bitmap.height > 400 {
        bitmap.height = 400;
        bitmap.bits.truncate(bitmap.stride() * 400);
    }
    bitmap.to_png()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(color);
        e.set_depth(depth);
        e.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Picture {
        Picture { width, height, rgba: rgba.repeat((width * height) as usize) }
    }

    #[test]
    fn every_kind_of_png_reads_as_rgba() {
        let gray = decode(&png(2, 1, png::ColorType::Grayscale, png::BitDepth::Eight, &[0, 255]), 64).unwrap();
        assert_eq!(gray.rgba, [0, 0, 0, 255, 255, 255, 255, 255]);
        let rgb = decode(&png(1, 1, png::ColorType::Rgb, png::BitDepth::Eight, &[10, 20, 30]), 64).unwrap();
        assert_eq!(rgb.rgba, [10, 20, 30, 255]);
        // 1-bit black and white (a receipt logo): 8 pixels in one byte.
        let bits = png(8, 1, png::ColorType::Grayscale, png::BitDepth::One, &[0b1010_0000]);
        assert!(header(&bits).unwrap().one_bit);
        let one = decode(&bits, 64).unwrap();
        assert_eq!(&one.rgba[..8], &[255, 255, 255, 255, 0, 0, 0, 255]);
        assert!(decode(b"not a png", 64).is_err());
        assert!(decode(&png(100, 1, png::ColorType::Grayscale, png::BitDepth::Eight, &[0; 100]), 64).unwrap_err().contains("too large"));
    }

    #[test]
    fn shrinking_keeps_colour_and_never_grows() {
        let red = solid(400, 200, [200, 30, 40, 255]);
        let small = red.fit(100, 100);
        assert_eq!((small.width, small.height), (100, 50));
        assert!(small.rgba.as_chunks::<4>().0.iter().all(|p| *p == [200, 30, 40, 255]));
        assert_eq!(red.fit(1000, 1000), red, "never enlarged");
        // Half transparent, half red: no dark fringe at the edge.
        let mut edge = solid(4, 1, [200, 30, 40, 255]);
        edge.rgba[8..].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        let one = edge.fit(1, 1);
        assert_eq!(&one.rgba[..3], &[200, 30, 40], "the colour of what is there");
        assert!((126..=129).contains(&one.rgba[3]));
    }

    #[test]
    fn a_mark_knows_its_ground() {
        // A tile filling the square brings its own ground.
        assert!(solid(10, 10, [0, 73, 59, 255]).tone().grounded());
        // Thin dark lines on transparency need a light ground; light ones a dark one.
        let lines = |rgb: [u8; 3]| {
            let mut p = solid(10, 10, [0, 0, 0, 0]);
            for i in 0..20 {
                p.rgba[i * 4..i * 4 + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            p
        };
        assert!(lines([20, 20, 30]).tone().dark());
        assert!(lines([250, 250, 250]).tone().light());
        let mid = lines([201, 76, 0]).tone();
        assert!(!mid.dark() && !mid.light(), "orange reads on both");
        assert_eq!(solid(3, 1, [0, 0, 0, 255]).square().width, 3);
        assert_eq!(solid(3, 1, [0, 0, 0, 255]).square().height, 3);
    }

    #[test]
    fn the_own_colour_is_the_colourful_part() {
        let mut p = solid(10, 10, [255, 255, 255, 255]);
        for i in 0..30 {
            p.rgba[i * 4..i * 4 + 4].copy_from_slice(&[0, 73, 59, 255]);
        }
        assert_eq!(p.dominant(), Some(0x00493B));
        assert_eq!(solid(4, 4, [128, 128, 128, 255]).dominant(), None, "gray has no colour");
    }

    #[test]
    fn a_receipt_logo_is_made_from_the_mark_and_name() {
        let logo = receipt_logo(Some(&solid(600, 600, [0, 0, 0, 255])), "Demo Kafe");
        let h = header(&logo).unwrap();
        assert_eq!(h.width, 576);
        assert!(h.one_bit && h.height <= 400 && h.height > 100, "{h:?}");
        // Without a mark: the name alone.
        let text = header(&receipt_logo(None, "Demo Kafe")).unwrap();
        assert!(text.height < h.height);
    }
}
