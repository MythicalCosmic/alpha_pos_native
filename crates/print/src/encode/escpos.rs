//! ESC/POS picture commands: raster bands (GS v 0) and, for very old
//! printers, 24-dot column graphics (ESC * 33).

use super::{ESC, GS, LF};
use crate::raster::Bitmap;

/// Appends `bitmap` as GS v 0 raster commands of at most `band_rows` rows
/// each (0 = one command for the whole picture). Each command is
/// `GS v 0 m=0 xL xH yL yH` followed by the rows, `x` bytes per row.
pub(crate) fn raster(bitmap: &Bitmap, band_rows: u16, out: &mut Vec<u8>) {
    let stride = bitmap.stride();
    if stride == 0 || bitmap.height == 0 {
        return;
    }
    let stride = stride.min(u16::MAX as usize);
    let band = if band_rows == 0 { u16::MAX as u32 } else { band_rows as u32 };
    let mut y = 0;
    while y < bitmap.height {
        let rows = band.min(bitmap.height - y);
        out.extend_from_slice(&[GS, b'v', b'0', 0]);
        out.extend_from_slice(&(stride as u16).to_le_bytes());
        out.extend_from_slice(&(rows as u16).to_le_bytes());
        let start = y as usize * bitmap.stride();
        for row in 0..rows as usize {
            let from = start + row * bitmap.stride();
            out.extend_from_slice(&bitmap.bits[from..from + stride]);
        }
        y += rows;
    }
}

/// Appends `bitmap` as 24-dot stripes: line spacing 24 (ESC 3 24), then per
/// stripe `ESC * 33 nL nH` with three bytes per column (top to bottom, most
/// significant bit on top) and a line feed; finally the default spacing (ESC 2).
pub(crate) fn columns(bitmap: &Bitmap, out: &mut Vec<u8>) {
    if bitmap.width == 0 || bitmap.height == 0 {
        return;
    }
    let width = bitmap.width.min(u16::MAX as u32);
    out.extend_from_slice(&[ESC, b'3', 24]);
    for top in (0..bitmap.height).step_by(24) {
        out.extend_from_slice(&[ESC, b'*', 33]);
        out.extend_from_slice(&(width as u16).to_le_bytes());
        for x in 0..width {
            for slice in 0..3 {
                let mut byte = 0u8;
                for bit in 0..8 {
                    if bitmap.get(x, top + slice * 8 + bit) {
                        byte |= 0x80 >> bit;
                    }
                }
                out.push(byte);
            }
        }
        out.push(LF);
    }
    out.extend_from_slice(&[ESC, b'2']);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A deterministic pattern with diagonal lines and noise, so any
    /// misplaced bit shows.
    pub(crate) fn sample(width: u32, height: u32) -> Bitmap {
        let mut b = Bitmap::new(width, height);
        let mut seed = 0x2545_F491u32;
        for y in 0..height {
            for x in 0..width {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                if (x + y).is_multiple_of(7) || seed.is_multiple_of(5) || x == width - 1 || y == height - 1 {
                    b.set(x, y, true);
                }
            }
        }
        b
    }

    /// Reads GS v 0 commands back into one picture.
    fn decode_raster(mut bytes: &[u8]) -> Bitmap {
        let mut out: Option<Bitmap> = None;
        while !bytes.is_empty() {
            assert_eq!(&bytes[..4], &[GS, b'v', b'0', 0]);
            let x = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
            let y = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
            let data = &bytes[8..8 + x * y as usize];
            let band = Bitmap { width: x as u32 * 8, height: y, bits: data.to_vec() };
            match &mut out {
                Some(all) => all.append(&band),
                None => out = Some(band),
            }
            bytes = &bytes[8 + x * y as usize..];
        }
        out.unwrap_or_default()
    }

    /// Reads ESC * 33 stripes back into a picture `width` dots wide.
    fn decode_columns(bytes: &[u8], width: u32) -> Bitmap {
        assert_eq!(&bytes[..3], &[ESC, b'3', 24]);
        assert_eq!(&bytes[bytes.len() - 2..], &[ESC, b'2']);
        let mut rest = &bytes[3..bytes.len() - 2];
        let mut out = Bitmap::new(width, 0);
        while !rest.is_empty() {
            assert_eq!(&rest[..3], &[ESC, b'*', 33]);
            let n = u16::from_le_bytes([rest[3], rest[4]]) as u32;
            assert_eq!(n, width);
            let data = &rest[5..5 + 3 * n as usize];
            let mut stripe = Bitmap::new(width, 24);
            for x in 0..n {
                for row in 0..24u32 {
                    let byte = data[(x * 3 + row / 8) as usize];
                    if byte & (0x80 >> (row % 8)) != 0 {
                        stripe.set(x, row, true);
                    }
                }
            }
            out.append(&stripe);
            assert_eq!(rest[5 + 3 * n as usize], LF);
            rest = &rest[6 + 3 * n as usize..];
        }
        out
    }

    /// Compares the decoded picture with the source, ignoring stride padding
    /// and the white rows that complete the last stripe.
    fn same_dots(source: &Bitmap, decoded: &Bitmap) {
        assert!(decoded.height >= source.height);
        for y in 0..decoded.height {
            for x in 0..decoded.width {
                let expected = x < source.width && y < source.height && source.get(x, y);
                assert_eq!(decoded.get(x, y), expected, "dot {x},{y}");
            }
        }
    }

    #[test]
    fn raster_round_trip() {
        for (w, h) in [(576, 300), (383, 129), (9, 1), (512, 128), (1, 257)] {
            let source = sample(w, h);
            for band in [0u16, 1, 24, 128, 255] {
                let mut bytes = Vec::new();
                raster(&source, band, &mut bytes);
                let decoded = decode_raster(&bytes);
                assert_eq!(decoded.height, h);
                same_dots(&source, &decoded);
                let commands = bytes.windows(3).filter(|w| *w == [GS, b'v', b'0']).count() as u32;
                if band > 0 {
                    assert!(commands >= h.div_ceil(band as u32));
                }
            }
        }
    }

    #[test]
    fn raster_header_bytes() {
        let mut bytes = Vec::new();
        raster(&Bitmap::new(576, 300), 128, &mut bytes);
        assert_eq!(&bytes[..8], &[0x1D, 0x76, 0x30, 0x00, 72, 0, 128, 0]);
        let last = bytes.len() - 72 * 44 - 8;
        assert_eq!(&bytes[last..last + 8], &[0x1D, 0x76, 0x30, 0x00, 72, 0, 44, 0]);
    }

    #[test]
    fn columns_round_trip() {
        for (w, h) in [(576, 48), (383, 50), (7, 1), (384, 24), (100, 25)] {
            let source = sample(w, h);
            let mut bytes = Vec::new();
            columns(&source, &mut bytes);
            let decoded = decode_columns(&bytes, w);
            assert_eq!(decoded.height, h.div_ceil(24) * 24);
            same_dots(&source, &decoded);
        }
    }
}
