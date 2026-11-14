//! Star line mode raster graphics, for Star TSP printers.

use super::ESC;
use crate::raster::Bitmap;

/// Appends `bitmap` in Star raster mode: initialise and enter raster mode
/// (ESC * r R, ESC * r A), continuous page length (ESC * r P 0 NUL), one
/// `b n1 n2` command per row, then leave raster mode (ESC * r B).
pub(crate) fn raster(bitmap: &Bitmap, out: &mut Vec<u8>) {
    let stride = bitmap.stride();
    if stride == 0 || bitmap.height == 0 {
        return;
    }
    let stride = stride.min(u16::MAX as usize);
    out.extend_from_slice(&[ESC, b'*', b'r', b'R']);
    out.extend_from_slice(&[ESC, b'*', b'r', b'A']);
    out.extend_from_slice(&[ESC, b'*', b'r', b'P', b'0', 0]);
    for y in 0..bitmap.height {
        out.push(b'b');
        out.extend_from_slice(&(stride as u16).to_le_bytes());
        out.extend_from_slice(&bitmap.row(y)[..stride]);
    }
    out.extend_from_slice(&[ESC, b'*', b'r', b'B']);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::escpos::tests::sample;

    /// Reads Star raster commands back into a picture.
    fn decode(bytes: &[u8]) -> Bitmap {
        let header = [ESC, b'*', b'r', b'R', ESC, b'*', b'r', b'A', ESC, b'*', b'r', b'P', b'0', 0];
        assert_eq!(&bytes[..header.len()], &header);
        assert_eq!(&bytes[bytes.len() - 4..], &[ESC, b'*', b'r', b'B']);
        let mut rest = &bytes[header.len()..bytes.len() - 4];
        let mut rows: Vec<Vec<u8>> = Vec::new();
        while !rest.is_empty() {
            assert_eq!(rest[0], b'b');
            let n = u16::from_le_bytes([rest[1], rest[2]]) as usize;
            rows.push(rest[3..3 + n].to_vec());
            rest = &rest[3 + n..];
        }
        let width = rows.first().map_or(0, |r| r.len() as u32 * 8);
        Bitmap { width, height: rows.len() as u32, bits: rows.concat() }
    }

    #[test]
    fn round_trip() {
        for (w, h) in [(576, 300), (383, 7), (9, 1), (512, 129)] {
            let source = sample(w, h);
            let mut bytes = Vec::new();
            raster(&source, &mut bytes);
            let decoded = decode(&bytes);
            assert_eq!(decoded.height, h);
            for y in 0..h {
                for x in 0..decoded.width {
                    assert_eq!(decoded.get(x, y), x < w && source.get(x, y), "dot {x},{y}");
                }
            }
        }
    }
}
