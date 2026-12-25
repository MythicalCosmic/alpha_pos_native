//! What a branded installer carries after its own exe (BRAND_PACK.md §3):
//! a brand pack (`brand/…`), the till server's installer for a main till
//! (`engine/AlphaPOS-Server-Setup.exe`) and presets (`install.json`). The
//! universal setup has none of it and behaves exactly as before.

use std::fs::File;
use std::path::{Path, PathBuf};

use alpha_pos_pack::brand::{self, Pack};
use alpha_pos_pack::overlay;
use alpha_pos_pack::zip::{Entry, Zip};

use crate::install::log;

pub const ENGINE_ENTRY: &str = "engine/AlphaPOS-Server-Setup.exe";

/// The installer's presets: all optional; what is missing is asked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Presets {
    pub install_code: String,
    pub server_url: String,
    /// "main", "terminal" or "".
    pub role: String,
}

impl Presets {
    pub fn parse(bytes: &[u8]) -> Presets {
        let text = String::from_utf8_lossy(bytes);
        let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
        let s = |k: &str| v.get(k).and_then(serde_json::Value::as_str).map(|s| s.trim().to_string()).unwrap_or_default();
        let role = s("role").to_lowercase();
        Presets {
            install_code: s("install_code"),
            server_url: s("server_url"),
            role: if role == "main" || role == "terminal" { role } else { String::new() },
        }
    }

    /// As the till reads it from its settings folder (install.json there).
    pub fn to_json(&self, role: &str) -> String {
        serde_json::json!({
            "install_code": self.install_code,
            "server_url": self.server_url,
            "role": if role.is_empty() { self.role.as_str() } else { role },
        })
        .to_string()
    }
}

pub struct Overlay {
    /// Where the setup exe proper ends: the uninstaller is a copy of this
    /// much (it needs no overlay, and the server installer is big).
    pub exe_len: u64,
    pub brand: Option<Pack>,
    pub engine: Option<Entry>,
    pub presets: Presets,
    path: PathBuf,
}

impl Overlay {
    /// The overlay of the exe at `path`; None for a plain setup. A broken
    /// overlay is logged and ignored as a whole: the plain setup still works.
    pub fn read(path: &Path) -> Option<Overlay> {
        match Self::try_read(path) {
            Ok(found) => found,
            Err(e) => {
                log(&format!("the installer's overlay could not be read ({e}): installing without it"));
                None
            }
        }
    }

    fn try_read(path: &Path) -> Result<Option<Overlay>, alpha_pos_pack::PackError> {
        let mut file = File::open(path)?;
        let Some(region) = overlay::find(&mut file)? else { return Ok(None) };
        let mut zip = Zip::open(file, region.offset, region.length)?;
        let engine = zip.find(ENGINE_ENTRY).filter(|e| e.size > 0);
        let presets = match zip.find("install.json") {
            Some(e) => Presets::parse(&zip.read(&e, 64 * 1024)?),
            None => Presets::default(),
        };
        let has_brand = zip.entries().iter().any(|e| e.name.starts_with("brand/"));
        let brand = if has_brand {
            match brand::from_zip(&mut zip, "brand/") {
                Ok(pack) => {
                    for p in &pack.info.problems {
                        log(&format!("brand pack {}: {p}", pack.info.id));
                    }
                    Some(pack)
                }
                Err(e) => {
                    log(&format!("the brand pack in this installer is not usable ({e}): the standard look is used"));
                    None
                }
            }
        } else {
            None
        };
        log(&format!(
            "overlay: {} bytes at {}; brand {}; till server {}; presets role {:?}, code {}, address {:?}",
            region.length,
            region.offset,
            brand.as_ref().map_or("none".into(), |b| format!("{} v{}", b.info.id, b.info.version)),
            engine.as_ref().map_or("none".into(), |e| format!("{} bytes", e.size)),
            presets.role,
            !presets.install_code.is_empty(),
            presets.server_url
        ));
        Ok(Some(Overlay { exe_len: region.offset, brand, engine, presets, path: path.to_path_buf() }))
    }

    /// Writes the server installer to `dest`, reporting the bytes written.
    pub fn extract_engine(&self, dest: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
        let entry = self.engine.clone().ok_or("this installer carries no till server")?;
        let mut file = File::open(&self.path).map_err(|e| e.to_string())?;
        let region = overlay::find(&mut file).map_err(|e| e.to_string())?.ok_or("the overlay is gone")?;
        let mut zip = Zip::open(file, region.offset, region.length).map_err(|e| e.to_string())?;
        let mut out = std::io::BufWriter::new(File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?);
        let total = entry.size;
        zip.extract(&entry, &mut out, &mut |n| progress(n, total)).map_err(|e| format!("the till server's installer in this setup is damaged ({e})"))?;
        use std::io::Write;
        out.flush().map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// "#RRGGBB" values of the brand made into the setup's colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_pressed: u32,
    pub accent_soft: u32,
    pub on_accent: u32,
    pub text: u32,
    pub line: u32,
    pub field: u32,
    pub footer: u32,
}

fn channels(c: u32) -> [f32; 3] {
    [((c >> 16) & 0xFF) as f32, ((c >> 8) & 0xFF) as f32, (c & 0xFF) as f32]
}

fn pack_rgb(c: [f32; 3]) -> u32 {
    let b = |v: f32| v.round().clamp(0.0, 255.0) as u32;
    (b(c[0]) << 16) | (b(c[1]) << 8) | b(c[2])
}

/// `c` moved towards `to` by `t` (0..1).
fn mix(c: u32, to: u32, t: f32) -> u32 {
    let (a, b) = (channels(c), channels(to));
    pack_rgb([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t])
}

/// WCAG relative luminance.
fn luminance(c: u32) -> f32 {
    let lin = |v: f32| {
        let v = v / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let [r, g, b] = channels(c);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

pub fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The setup's colours for a brand: its primary for the buttons, and text
/// on them that reads (its on_primary when that reaches 4.5:1, else black or
/// white, whichever reads better), BRAND_PACK.md §1.
pub fn colors(primary: u32, on_primary: Option<u32>, paper: Option<u32>) -> Colors {
    let readable = on_primary.filter(|c| contrast(*c, primary) >= 4.5);
    let on_accent = readable.unwrap_or(if contrast(0xFFFFFF, primary) >= contrast(0x14171A, primary) { 0xFFFFFF } else { 0x14171A });
    let paper = paper.unwrap_or(0xF8F9F8);
    Colors {
        accent: primary,
        accent_hover: mix(primary, 0x000000, 0.08),
        accent_pressed: mix(primary, 0x000000, 0.16),
        accent_soft: mix(primary, 0xFFFFFF, 0.88),
        on_accent,
        text: 0x14171A,
        line: mix(paper, 0x000000, 0.10),
        field: mix(paper, 0xFFFFFF, 0.4),
        footer: paper,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use alpha_pos_pack::overlay::footer;
    use alpha_pos_pack::zip::Writer;

    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut p = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        p.extend(w.to_be_bytes());
        p.extend(h.to_be_bytes());
        p.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        p
    }

    /// A fake setup exe with an overlay, as the control center builds it.
    fn packed(entries: &[(&str, &[u8], bool)]) -> PathBuf {
        let mut w = Writer::default();
        for (name, data, deflate) in entries {
            w.add(name, data, *deflate);
        }
        let zip = w.finish();
        let mut exe = b"MZ".to_vec();
        exe.resize(4096, 0);
        let offset = exe.len() as u64;
        let path = std::env::temp_dir().join(format!("alpha-pos-setup-overlay-{}-{}.exe", std::process::id(), entries.len()));
        let mut f = File::create(&path).unwrap();
        f.write_all(&exe).unwrap();
        f.write_all(&zip).unwrap();
        f.write_all(&footer(offset, zip.len() as u64)).unwrap();
        path
    }

    #[test]
    fn a_plain_setup_has_no_overlay() {
        let path = std::env::temp_dir().join(format!("alpha-pos-setup-plain-{}.exe", std::process::id()));
        std::fs::write(&path, b"MZ just an exe").unwrap();
        assert!(Overlay::read(&path).is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn brand_engine_and_presets_are_read() {
        let json = br##"{"schema": 1, "id": "sultan-tandir", "version": 3, "name": "Sultan Tandir",
            "colors": {"primary": "#8B1E2D"}, "installer": {"product_name": "Sultan Tandir POS", "shortcut_name": "Sultan Tandir POS"}}"##;
        let engine = vec![0x4Du8; 300_000];
        let path = packed(&[
            ("brand/brand.json", json, true),
            ("brand/mark.png", &png(512, 512), true),
            (ENGINE_ENTRY, &engine, false),
            ("install.json", br#"{"role": "MAIN", "install_code": "K7QD-2MHX-9TPA", "future": 1}"#, true),
        ]);
        let o = Overlay::read(&path).expect("an overlay");
        assert_eq!(o.exe_len, 4096);
        let brand = o.brand.as_ref().unwrap();
        assert_eq!((brand.info.name.as_str(), brand.info.shortcut_name.as_str(), brand.info.primary), ("Sultan Tandir", "Sultan Tandir POS", Some(0x8B1E2D)));
        assert_eq!(o.presets, Presets { install_code: "K7QD-2MHX-9TPA".into(), server_url: String::new(), role: "main".into() });
        let dest = path.with_extension("server.exe");
        let mut last = (0, 0);
        o.extract_engine(&dest, &mut |n, t| last = (n, t)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), engine);
        assert_eq!(last, (300_000, 300_000));
        let _ = std::fs::remove_file(dest);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_broken_brand_falls_back_and_the_rest_still_counts() {
        // No mark.png: no brand, but the presets still apply.
        let path = packed(&[("brand/brand.json", br#"{"schema": 1, "id": "x-1", "name": "X"}"#, true), ("install.json", br#"{"role": "terminal", "server_url": "http://192.168.1.20:8000"}"#, false)]);
        let o = Overlay::read(&path).expect("an overlay");
        assert!(o.brand.is_none() && o.engine.is_none());
        assert_eq!(o.presets.role, "terminal");
        let written: serde_json::Value = serde_json::from_str(&o.presets.to_json("")).unwrap();
        assert_eq!(written, serde_json::json!({"install_code": "", "role": "terminal", "server_url": "http://192.168.1.20:8000"}));
        assert_eq!(Presets::parse(o.presets.to_json("main").as_bytes()).role, "main", "the role picked in the setup wins");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn brand_colours_stay_readable() {
        let c = colors(0x8B1E2D, Some(0xFFFFFF), None);
        assert_eq!((c.accent, c.on_accent), (0x8B1E2D, 0xFFFFFF));
        // A pale yellow with white text asked for: dark text instead.
        let pale = colors(0xF4D35E, Some(0xFFFFFF), None);
        assert_eq!(pale.on_accent, 0x14171A);
        assert!(contrast(pale.on_accent, pale.accent) >= 4.5);
        assert!(contrast(0xFFFFFF, 0x000000) > 20.0);
    }
}
