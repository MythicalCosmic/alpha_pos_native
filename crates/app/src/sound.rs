//! Short sounds. The kitchen's new-order sound is Smart POS's own
//! `notifier.wav` (built in); the chime is synthesized. Both are played by
//! Windows asynchronously (PlaySoundW): from memory, or, when Windows refuses
//! that, from a copy in the temp folder. Every refusal is logged. On other
//! systems (the Linux dev machine) they are silent.

use std::sync::OnceLock;

/// Volume levels: 0 low, 1 medium, 2 high (each sound made once per level).
const LEVELS: [f32; 3] = [0.15, 0.35, 0.7];
/// The notifier is a recorded sound at full scale: quieter steps for it.
const NOTIFIER_LEVELS: [f32; 3] = [0.35, 0.65, 1.0];
static NOTIFIER: &[u8] = include_bytes!("../../../assets/sounds/notifier.wav");
static BEEP: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];
static CHIME: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];

/// The kitchen's new-order sound: Smart POS's notifier (3 s), so a speaker
/// that wakes from power saving still plays most of it.
pub fn beep(level: usize) {
    let level = level.min(2);
    play(&BEEP[level], &format!("alpha-pos-kitchen-{level}.wav"), || {
        scaled(NOTIFIER, NOTIFIER_LEVELS[level]).unwrap_or_else(|| wav(&[(880.0, 0.6)], LEVELS[level]))
    });
}

/// A soft two-tone chime: an order is ready, or a new online order came in.
pub fn chime(level: usize) {
    let level = level.min(2);
    play(&CHIME[level], &format!("alpha-pos-chime-{level}.wav"), || wav(&[(1046.5, 0.22), (784.0, 0.45)], LEVELS[level]));
}

/// Whether this computer plays the sounds (only Windows does).
pub fn available() -> bool {
    cfg!(windows)
}

fn play(cell: &'static OnceLock<Vec<u8>>, file_name: &str, make: impl FnOnce() -> Vec<u8>) {
    // The bytes live as long as the program, so asynchronous playback can
    // keep reading them after this returns.
    let bytes = cell.get_or_init(make);
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT};
        // SAFETY: `bytes` is a complete in-memory WAV that is never freed.
        let ok = unsafe { PlaySoundW(bytes.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
        if ok != 0 {
            return;
        }
        log::warn!("sound: Windows refused the in-memory {file_name} ({}); trying a file", std::io::Error::last_os_error());
        let path = std::env::temp_dir().join(file_name);
        if !path.exists()
            && let Err(e) = std::fs::write(&path, bytes)
        {
            log::warn!("sound: cannot write {}: {e}", path.display());
            return;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide_nul();
        // SAFETY: `wide` is a NUL-terminated path that outlives the call (SND_FILENAME copies it).
        let ok = unsafe { PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_ASYNC | SND_NODEFAULT) };
        if ok == 0 {
            log::warn!("sound: Windows refused {} too ({}): is an output device set as default?", path.display(), std::io::Error::last_os_error());
        }
    }
    #[cfg(not(windows))]
    let _ = (bytes, file_name);
}

#[cfg(windows)]
trait WideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}

#[cfg(windows)]
impl WideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}

/// A 16-bit PCM WAV with its samples scaled by `gain`; None if it is not one.
fn scaled(src: &[u8], gain: f32) -> Option<Vec<u8>> {
    if src.len() < 12 || &src[0..4] != b"RIFF" || &src[8..12] != b"WAVE" {
        return None;
    }
    let mut out = src.to_vec();
    let mut at = 12;
    let mut bits = 0u16;
    while at + 8 <= out.len() {
        let id = [out[at], out[at + 1], out[at + 2], out[at + 3]];
        let size = u32::from_le_bytes([out[at + 4], out[at + 5], out[at + 6], out[at + 7]]) as usize;
        let body = at + 8;
        let end = body.checked_add(size)?.min(out.len());
        if &id == b"fmt " && size >= 16 {
            if u16::from_le_bytes([out[body], out[body + 1]]) != 1 {
                return None; // not plain PCM
            }
            bits = u16::from_le_bytes([out[body + 14], out[body + 15]]);
        } else if &id == b"data" {
            if bits != 16 {
                return None;
            }
            for i in (body..end - (end - body) % 2).step_by(2) {
                let v = i16::from_le_bytes([out[i], out[i + 1]]) as f32 * gain;
                out[i..i + 2].copy_from_slice(&(v.clamp(i16::MIN as f32, i16::MAX as f32) as i16).to_le_bytes());
            }
            return Some(out);
        }
        at = body + size + (size & 1);
    }
    None
}

/// 16-bit mono PCM at 22 050 Hz; each tone fades in and out so it never
/// clicks on cheap speakers.
fn wav(tones: &[(f32, f32)], loudness: f32) -> Vec<u8> {
    const RATE: u32 = 22_050;
    // A third of a second of silence first: a sound card or HDMI speaker
    // waking from power saving swallows the start of a sound.
    let mut samples: Vec<i16> = vec![0; (RATE as f32 * 0.3) as usize];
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
    use super::{NOTIFIER, scaled, wav};

    #[test]
    fn the_notifier_is_scaled_in_place() {
        let half = scaled(NOTIFIER, 0.5).expect("notifier.wav is 16-bit PCM");
        assert_eq!(half.len(), NOTIFIER.len());
        assert_ne!(half, NOTIFIER);
        assert_eq!(scaled(NOTIFIER, 1.0).unwrap(), NOTIFIER);
        assert!(scaled(b"nope", 1.0).is_none());
    }

    #[test]
    fn the_tones_are_a_well_formed_wav() {
        let w = wav(&[(880.0, 0.25)], 0.35);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        let data = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
        assert_eq!(w.len(), 44 + data);
        assert_eq!(data, 2 * ((22_050.0f32 * 0.3) as usize + (22_050.0f32 * 0.25) as usize));
        // Starts silent (fade in), no click.
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 0);
    }
}
