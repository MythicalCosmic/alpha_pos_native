//! Short sounds. `notifier.wav` (built in) is Smart POS's recorded voice
//! ("your order is ready"); the chime and the kitchen bell are synthesized.
//! Which sound goes where is the brand's (`brand::ready_voice`, a pack's
//! `features.ready_voice`): Şehir plays the voice for the customers at the
//! hall board and the bell in the kitchen; Smart Food plays the voice in the
//! kitchen and the chime at the board.
//! All are played by Windows asynchronously (PlaySoundW): from memory, or,
//! when Windows refuses that, from a copy in the temp folder. Every refusal is
//! logged. On other systems (the Linux dev machine) they are silent.

use std::sync::OnceLock;

/// Volume levels: 0 low, 1 medium, 2 high (each sound made once per level).
const LEVELS: [f32; 3] = [0.15, 0.35, 0.7];
/// The notifier is a recorded sound at full scale: quieter steps for it.
const NOTIFIER_LEVELS: [f32; 3] = [0.35, 0.65, 1.0];
static NOTIFIER: &[u8] = include_bytes!("../../../assets/sounds/notifier.wav");
/// The kitchen bell is louder than the chime: a kitchen is a noisy room.
const BELL_LEVELS: [f32; 3] = [0.3, 0.55, 0.85];
static VOICE: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];
static CHIME: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];
static BELL: [OnceLock<Vec<u8>>; 3] = [const { OnceLock::new() }; 3];

/// A new order in the kitchen.
pub fn kitchen(level: usize) {
    if crate::brand::ready_voice() { bell(level) } else { voice(level) }
}

/// A number turned ready on the hall board.
pub fn ready(level: usize) {
    if crate::brand::ready_voice() { voice(level) } else { chime(level) }
}

/// Smart POS's recorded voice (3 s, half a second of silence first, so a
/// speaker that wakes from power saving still plays all of the words).
pub fn voice(level: usize) {
    let level = level.min(2);
    play(&VOICE[level], &format!("alpha-pos-voice-{level}.wav"), || {
        scaled(NOTIFIER, NOTIFIER_LEVELS[level]).unwrap_or_else(|| wav(&[(880.0, 0.6)], LEVELS[level]))
    });
}

/// The kitchen bell: three bright strikes, the last one higher ("ding, ding,
/// dong"), nothing like the voice or the till's chime, so the cooks know it
/// is theirs.
pub fn bell(level: usize) {
    let level = level.min(2);
    play(&BELL[level], &format!("alpha-pos-bell-{level}.wav"), || strikes(&[(987.77, 0.0), (987.77, 0.17), (1318.51, 0.34)], BELL_LEVELS[level]));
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

const RATE: u32 = 22_050;
/// A third of a second of silence first: a sound card or HDMI speaker waking
/// from power saving swallows the start of a sound.
const LEAD: f32 = 0.3;

/// 16-bit mono PCM at 22 050 Hz; each tone fades in and out so it never
/// clicks on cheap speakers.
fn wav(tones: &[(f32, f32)], loudness: f32) -> Vec<u8> {
    let mut samples: Vec<i16> = vec![0; (RATE as f32 * LEAD) as usize];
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
    pcm(&samples)
}

/// Bell strikes `(pitch Hz, start s)`: each a struck tone with its upper
/// partials dying away faster than the note, mixed and kept under full scale.
fn strikes(notes: &[(f32, f32)], loudness: f32) -> Vec<u8> {
    const RING: f32 = 1.1;
    const PARTIALS: [(f32, f32, f32); 4] = [(1.0, 1.0, 3.2), (2.0, 0.42, 5.5), (3.0, 0.2, 8.0), (4.07, 0.12, 11.0)];
    let lead = (RATE as f32 * LEAD) as usize;
    let end = notes.iter().map(|&(_, at)| at).fold(0.0, f32::max) + RING;
    let mut mix = vec![0f32; lead + (RATE as f32 * end) as usize];
    let attack = RATE as f32 * 0.004;
    let ring = (RATE as f32 * RING) as usize;
    let fade = RATE as f32 * 0.12;
    for &(hz, at) in notes {
        let start = lead + (RATE as f32 * at) as usize;
        for (i, slot) in mix[start..].iter_mut().enumerate().take(ring) {
            let t = i as f32 / RATE as f32;
            let rise = (i as f32 / attack).min(1.0) * ((ring - i) as f32 / fade).min(1.0);
            let mut v = 0.0;
            for &(ratio, gain, decay) in &PARTIALS {
                v += (2.0 * std::f32::consts::PI * hz * ratio * t).sin() * gain * (-decay * t).exp();
            }
            *slot += v * rise;
        }
    }
    let peak = mix.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-6);
    let samples: Vec<i16> = mix.iter().map(|v| (v / peak * loudness * i16::MAX as f32) as i16).collect();
    pcm(&samples)
}

/// The WAV container for 16-bit mono samples at RATE.
fn pcm(samples: &[i16]) -> Vec<u8> {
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
    use super::{NOTIFIER, RATE, scaled, strikes, wav};

    #[test]
    fn the_kitchen_bell_is_its_own_sound() {
        let bell = strikes(&[(987.77, 0.0), (987.77, 0.17), (1318.51, 0.34)], 0.85);
        assert_eq!(&bell[0..4], b"RIFF");
        assert_eq!(&bell[8..12], b"WAVE");
        let secs = (bell.len() - 44) as f32 / 2.0 / RATE as f32;
        assert!((1.6..1.9).contains(&secs), "{secs} s");
        let peak = bell[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs()).max().unwrap();
        assert!((25_000..32_767).contains(&peak), "peak {peak}");
        assert_ne!(bell, wav(&[(1046.5, 0.22), (784.0, 0.45)], 0.85));
    }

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
