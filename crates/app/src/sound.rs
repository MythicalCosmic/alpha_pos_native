//! Short sounds without audio files: tones are synthesized into a WAV in
//! memory once and played by Windows asynchronously (PlaySoundW). On other
//! systems (the Linux dev machine) they are silent.

use std::sync::OnceLock;

/// Volume levels: 0 low, 1 medium, 2 high (each tone made once per level).
const LEVELS: [f32; 3] = [0.15, 0.35, 0.7];
static BEEP: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];
static CHIME: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];

/// The kitchen's new-order beep (as Smart POS: 880 Hz, a quarter second).
pub fn beep(level: usize) {
    let level = level.min(2);
    play(&BEEP[level], || wav(&[(880.0, 0.25)], LEVELS[level]));
}

/// A soft two-tone chime: an order is ready, or a new online order came in.
pub fn chime(level: usize) {
    let level = level.min(2);
    play(&CHIME[level], || wav(&[(1046.5, 0.16), (784.0, 0.34)], LEVELS[level]));
}

/// Whether this computer plays the sounds (only Windows does).
pub fn available() -> bool {
    cfg!(windows)
}

fn play(cell: &'static OnceLock<Vec<u8>>, make: impl FnOnce() -> Vec<u8>) {
    // The bytes live as long as the program, so asynchronous playback can
    // keep reading them after this returns.
    let bytes = cell.get_or_init(make);
    #[cfg(windows)]
    // SAFETY: `bytes` is a complete in-memory WAV that is never freed.
    unsafe {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        PlaySoundW(bytes.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
    #[cfg(not(windows))]
    let _ = bytes;
}

/// 16-bit mono PCM at 22 050 Hz; each tone fades in and out so it never
/// clicks on cheap speakers.
fn wav(tones: &[(f32, f32)], loudness: f32) -> Vec<u8> {
    const RATE: u32 = 22_050;
    let mut samples: Vec<i16> = Vec::new();
    for &(hz, secs) in tones {
        let n = (RATE as f32 * secs) as usize;
        let fade = (RATE as f32 * 0.012) as usize;
        for i in 0..n {
            let edge = i.min(n - 1 - i).min(fade) as f32 / fade as f32;
            let t = i as f32 / RATE as f32;
            let v = (2.0 * std::f32::consts::PI * hz * t).sin() * loudness * edge;
            samples.push((v * i16::MAX as f32) as i16);
        }
    }
    let data = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::wav;

    #[test]
    fn the_tones_are_a_well_formed_wav() {
        let w = wav(&[(880.0, 0.25)], 0.35);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        let data = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
        assert_eq!(w.len(), 44 + data);
        assert_eq!(data, 2 * (22_050.0f32 * 0.25) as usize);
        // Starts silent (fade in), no click.
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 0);
    }
}
