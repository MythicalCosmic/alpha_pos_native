//! Pictures to dots: resizing, darkness, Floyd–Steinberg dithering, and plain
//! thresholding for pictures that are already black and white (logos).

use crate::doc::Gray;
use crate::raster::Bitmap;

/// Resizes a gray picture to `width` × `height`: area averaging when
/// shrinking (sharp, no aliasing), bilinear interpolation when enlarging.
pub(crate) fn resize(src: &Gray, width: u32, height: u32) -> Vec<u8> {
    let (sw, sh) = (src.width as usize, src.height as usize);
    let (dw, dh) = (width as usize, height as usize);
    if sw == dw && sh == dh && src.pixels.len() >= sw * sh {
        return src.pixels[..sw * sh].to_vec();
    }
    let cols = weights(sw, dw);
    let rows = weights(sh, dh);
    // Horizontal pass into f32 rows, then vertical pass.
    let mut horizontal = vec![0.0f32; dw * sh];
    for y in 0..sh {
        for (x, (start, taps)) in cols.iter().enumerate() {
            let mut acc = 0.0;
            for (k, weight) in taps.iter().enumerate() {
                acc += weight * src.get((start + k) as u32, y as u32) as f32;
            }
            horizontal[y * dw + x] = acc;
        }
    }
    let mut out = vec![255u8; dw * dh];
    for (y, (start, taps)) in rows.iter().enumerate() {
        for x in 0..dw {
            let mut acc = 0.0;
            for (k, weight) in taps.iter().enumerate() {
                acc += weight * horizontal[(start + k) * dw + x];
            }
            out[y * dw + x] = acc.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Filter taps for resampling `src` samples to `dst`: for each output sample,
/// the first source index and the normalised weights from there on.
fn weights(src: usize, dst: usize) -> Vec<(usize, Vec<f32>)> {
    let src = src.max(1);
    let ratio = src as f32 / dst.max(1) as f32;
    (0..dst)
        .map(|i| {
            if ratio >= 1.0 {
                // Each output sample averages the source span it covers.
                let a = i as f32 * ratio;
                let b = a + ratio;
                let first = (a.floor() as usize).min(src - 1);
                let last = ((b.ceil() as usize).min(src)).max(first + 1);
                let taps: Vec<f32> = (first..last).map(|j| (b.min(j as f32 + 1.0) - a.max(j as f32)).max(0.0)).collect();
                (first, normalise(taps))
            } else {
                // Linear interpolation between the two nearest source samples.
                let center = ((i as f32 + 0.5) * ratio - 0.5).max(0.0);
                let first = (center.floor() as usize).min(src - 1);
                let t = center - first as f32;
                if first + 1 < src { (first, vec![1.0 - t, t]) } else { (first, vec![1.0]) }
            }
        })
        .collect()
}

fn normalise(mut taps: Vec<f32>) -> Vec<f32> {
    let sum: f32 = taps.iter().sum();
    if sum > 0.0 {
        taps.iter_mut().for_each(|t| *t /= sum);
        taps
    } else {
        vec![1.0]
    }
}

/// True when almost every pixel is close to black or white (a logo or line
/// art). Such pictures print cleaner thresholded than dithered.
pub(crate) fn is_line_art(image: &Gray) -> bool {
    let total = image.pixels.len();
    if total == 0 {
        return true;
    }
    let mid = image.pixels.iter().filter(|&&p| (40..=215).contains(&p)).count();
    mid * 100 <= total * 3
}

/// A lookup table that darkens (darkness above 50) or lightens (below 50)
/// mid-tones with a gamma curve; pure black and white stay as they are.
pub(crate) fn darkness_curve(darkness: u8) -> [u8; 256] {
    let gamma = 2f32.powf((darkness.min(100) as f32 - 50.0) / 50.0);
    let mut lut = [0u8; 256];
    for (i, v) in lut.iter_mut().enumerate() {
        *v = (255.0 * (i as f32 / 255.0).powf(gamma)).round() as u8;
    }
    lut
}

/// Draws `pixels` (`width` × `height`, already resized) at column `x0` of
/// `out`, either thresholded at `threshold` or dithered with Floyd–Steinberg
/// error diffusion (serpentine, so there are no diagonal "worm" artefacts).
pub(crate) fn draw(pixels: &[u8], width: usize, height: usize, out: &mut Bitmap, x0: i32, line_art: bool, threshold: u8) {
    if line_art {
        for y in 0..height {
            for x in 0..width {
                if pixels[y * width + x] < threshold {
                    out.put(x0 + x as i32, y as i32, true);
                }
            }
        }
        return;
    }
    // Two rows of error, with one spare cell on each side.
    let mut current = vec![0.0f32; width + 2];
    let mut next = vec![0.0f32; width + 2];
    for y in 0..height {
        let forward = y % 2 == 0;
        for step in 0..width {
            let x = if forward { step } else { width - 1 - step };
            let value = pixels[y * width + x] as f32 + current[x + 1];
            let black = value < 128.0;
            if black {
                out.put(x0 + x as i32, y as i32, true);
            }
            let err = value - if black { 0.0 } else { 255.0 };
            let (ahead, behind) = if forward { (x + 2, x) } else { (x, x + 2) };
            current[ahead] += err * 7.0 / 16.0;
            next[behind] += err * 3.0 / 16.0;
            next[x + 1] += err * 5.0 / 16.0;
            next[ahead] += err * 1.0 / 16.0;
        }
        std::mem::swap(&mut current, &mut next);
        next.iter_mut().for_each(|e| *e = 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_keeps_flat_areas_and_averages() {
        let g = Gray { width: 4, height: 2, pixels: vec![0, 0, 255, 255, 0, 0, 255, 255] };
        assert_eq!(resize(&g, 2, 1), vec![0, 255]);
        assert_eq!(resize(&g, 4, 2), g.pixels);
        let up = resize(&g, 8, 4);
        assert_eq!(up.len(), 32);
        assert_eq!((up[0], up[7]), (0, 255));
    }

    #[test]
    fn dither_preserves_mean_gray() {
        let (w, h) = (64usize, 64usize);
        let pixels = vec![128u8; w * h];
        let mut bmp = Bitmap::new(w as u32, h as u32);
        draw(&pixels, w, h, &mut bmp, 0, false, 128);
        let black = (0..h as u32).flat_map(|y| (0..w as u32).map(move |x| (x, y))).filter(|&(x, y)| bmp.get(x, y)).count();
        let ratio = black as f32 / (w * h) as f32;
        assert!((ratio - 0.5).abs() < 0.03, "{ratio}");
    }

    #[test]
    fn darkness_curve_fixes_ends() {
        for d in [0, 50, 100] {
            let lut = darkness_curve(d);
            assert_eq!((lut[0], lut[255]), (0, 255));
        }
        assert!(darkness_curve(100)[128] < 128 && darkness_curve(0)[128] > 128);
        assert_eq!(darkness_curve(50)[128], 128);
    }
}
