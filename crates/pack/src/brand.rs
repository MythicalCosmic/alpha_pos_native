//! Brand packs (BRAND_PACK.md §1) as the installer and the install code
//! handle them: read from a ZIP (an `.alphabrand`, or the `brand/` folder of
//! an installer overlay), checked, and written to the till's brand folder.
//! The till checks a pack again, item by item, when it starts.

use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::PackError;
use crate::zip::Zip;

/// The files a pack may have; anything else in the archive is left out.
pub const FILES: [&str; 7] = ["brand.json", "mark.png", "wordmark.png", "wordmark-dark.png", "receipt.png", "app.ico", "splash.png"];
/// A pack's largest size, all files together.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// What the installer needs from brand.json (the till reads the rest).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Info {
    pub id: String,
    pub version: i64,
    pub name: String,
    pub powered_by: bool,
    pub primary: Option<u32>,
    pub on_primary: Option<u32>,
    pub accent: Option<u32>,
    pub paper: Option<u32>,
    /// Installed apps and the setup's title ("Sultan Tandir POS").
    pub product_name: String,
    /// The desktop and Start-menu shortcut.
    pub shortcut_name: String,
    /// Things that were wrong but did not stop the pack (a bad colour).
    pub problems: Vec<String>,
}

/// A checked pack: its files (name, bytes) and what brand.json says.
#[derive(Debug, Clone)]
pub struct Pack {
    pub info: Info,
    pub files: Vec<(String, Vec<u8>)>,
}

impl Pack {
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files.iter().find(|(n, _)| n == name).map(|(_, b)| b.as_slice())
    }
}

/// "#8B1E2D" -> 0x8B1E2D.
pub fn parse_color(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// A shortcut file name from a product name: no characters Windows forbids
/// in file names, no trailing dots or spaces, at most 60 characters.
pub fn file_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.chars().take(60).collect();
    clean.trim_end_matches(['.', ' ']).to_string()
}

/// Reads and checks brand.json (schema 1, id, name, colours).
pub fn read_info(json: &[u8]) -> Result<Info, PackError> {
    let text = String::from_utf8_lossy(json);
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| PackError::Brand(format!("brand.json is not JSON: {e}")))?;
    let schema = v.get("schema").and_then(Value::as_i64).unwrap_or(0);
    if schema != 1 {
        return Err(PackError::Brand(format!("brand.json schema {schema} is not 1")));
    }
    let text = |path: &str| v.pointer(path).and_then(Value::as_str).map(|s| s.trim().to_string()).unwrap_or_default();
    let id = text("/id");
    if !(2..=40).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(PackError::Brand(format!("brand.json id {id:?} must be 2 to 40 of a-z, 0-9 and -")));
    }
    let name = text("/name");
    let chars = name.chars().count();
    if chars == 0 || chars > 40 {
        return Err(PackError::Brand(format!("brand.json name must be 1 to 40 characters (it has {chars})")));
    }
    let mut problems = Vec::new();
    let mut color = |key: &str| {
        let raw = text(&format!("/colors/{key}"));
        if raw.is_empty() {
            return None;
        }
        let c = parse_color(&raw);
        if c.is_none() {
            problems.push(format!("colors.{key} {raw:?} is not #RRGGBB"));
        }
        c
    };
    let (primary, on_primary, accent, paper) = (color("primary"), color("on_primary"), color("accent"), color("paper"));
    let product = text("/installer/product_name");
    let shortcut = text("/installer/shortcut_name");
    let product_name = if product.is_empty() { name.clone() } else { product.chars().take(60).collect() };
    let shortcut_name = file_name(if shortcut.is_empty() { &product_name } else { &shortcut });
    Ok(Info {
        id,
        version: v.get("version").and_then(Value::as_i64).unwrap_or(0),
        name,
        powered_by: v.get("powered_by").and_then(Value::as_bool).unwrap_or(true),
        primary,
        on_primary,
        accent,
        paper,
        shortcut_name: if shortcut_name.is_empty() { file_name(&product_name) } else { shortcut_name },
        product_name,
        problems,
    })
}

/// The width and height of a PNG, from its header.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    Some((u32::from_be_bytes(bytes[16..20].try_into().ok()?), u32::from_be_bytes(bytes[20..24].try_into().ok()?)))
}

/// Whether the bytes look like a Windows .ico with at least one image.
pub fn is_ico(bytes: &[u8]) -> bool {
    bytes.len() > 22 && bytes[..4] == [0, 0, 1, 0] && u16::from_le_bytes([bytes[4], bytes[5]]) > 0
}

/// Reads a pack from a ZIP: its files under `prefix` ("brand/" in an
/// installer overlay, "" in an .alphabrand, whose files may also sit in one
/// folder). brand.json and mark.png must be there and right; an optional
/// file that is wrong is left out with a problem noted.
pub fn from_zip<R: Read + Seek>(zip: &mut Zip<R>, prefix: &str) -> Result<Pack, PackError> {
    let mut prefix = prefix.to_string();
    if zip.find(&format!("{prefix}brand.json")).is_none() {
        // One folder around the files ("sultan-tandir/brand.json").
        if let Some(e) = zip.entries().iter().find(|e| e.name.ends_with("/brand.json") && e.name.starts_with(&prefix) && e.name[prefix.len()..].matches('/').count() == 1) {
            prefix = e.name[..e.name.len() - "brand.json".len()].to_string();
        } else {
            return Err(PackError::Brand("the pack has no brand.json".into()));
        }
    }
    let mut total = 0u64;
    let mut files = Vec::new();
    for name in FILES {
        let Some(entry) = zip.find(&format!("{prefix}{name}")) else { continue };
        total += entry.size;
        if total > MAX_BYTES {
            return Err(PackError::Brand(format!("the pack is bigger than {} MiB", MAX_BYTES / (1024 * 1024))));
        }
        files.push((name.to_string(), zip.read(&entry, MAX_BYTES)?));
    }
    check(files)
}

/// Checks the files of a pack (see `from_zip`).
pub fn check(mut files: Vec<(String, Vec<u8>)>) -> Result<Pack, PackError> {
    let json = files.iter().find(|(n, _)| n == "brand.json").map(|(_, b)| b.clone()).ok_or_else(|| PackError::Brand("the pack has no brand.json".into()))?;
    let mut info = read_info(&json)?;
    match files.iter().find(|(n, _)| n == "mark.png").and_then(|(_, b)| png_size(b)) {
        Some((w, h)) if w == h && w >= 512 => {}
        Some((w, h)) if w == h => info.problems.push(format!("mark.png is {w}x{h}; 512x512 or more draws sharper")),
        Some((w, h)) => info.problems.push(format!("mark.png is {w}x{h}, not square")),
        None => return Err(PackError::Brand("the pack has no mark.png (a PNG)".into())),
    }
    files.retain(|(name, bytes)| {
        let ok = match name.as_str() {
            "brand.json" | "mark.png" => true,
            "app.ico" => is_ico(bytes),
            "receipt.png" => png_size(bytes).is_some_and(|(w, h)| w == 576 && h <= 400),
            _ => png_size(bytes).is_some(),
        };
        if !ok {
            info.problems.push(format!("{name} is not usable and was left out"));
        }
        ok
    });
    Ok(Pack { info, files })
}

/// Writes the pack into `dir` (the till's brand folder) as a whole: into
/// `<dir>.new` first, then swapped in, so a till never sees half a pack.
pub fn install(pack: &Pack, dir: &Path) -> Result<(), PackError> {
    let with = |suffix: &str| -> PathBuf {
        let mut s = dir.as_os_str().to_owned();
        s.push(suffix);
        PathBuf::from(s)
    };
    let (new, old) = (with(".new"), with(".old"));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new)?;
    for (name, bytes) in &pack.files {
        std::fs::write(new.join(name), bytes)?;
    }
    let _ = std::fs::remove_dir_all(&old);
    if dir.exists() {
        std::fs::rename(dir, &old)?;
    }
    if let Err(e) = std::fs::rename(&new, dir) {
        let _ = std::fs::rename(&old, dir);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_png(w: u32, h: u32) -> Vec<u8> {
    let mut p = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    p.extend(w.to_be_bytes());
    p.extend(h.to_be_bytes());
    p.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    p
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::zip::Writer;

    const JSON: &str = r##"{
        "schema": 1, "id": "sultan-tandir", "version": 3, "name": "Sultan Tandir",
        "colors": {"primary": "#8B1E2D", "on_primary": "#FFFFFF", "accent": "#D4A24C", "paper": "nope"},
        "installer": {"product_name": "Sultan Tandir POS", "shortcut_name": "Sultan: Tandir POS?"},
        "unknown_future_key": {"ignored": true}
    }"##;

    #[test]
    fn brand_json_is_read_and_checked() {
        let info = read_info(JSON.as_bytes()).unwrap();
        assert_eq!((info.id.as_str(), info.version, info.name.as_str()), ("sultan-tandir", 3, "Sultan Tandir"));
        assert_eq!((info.primary, info.on_primary, info.accent, info.paper), (Some(0x8B1E2D), Some(0xFFFFFF), Some(0xD4A24C), None));
        assert_eq!(info.problems, ["colors.paper \"nope\" is not #RRGGBB"]);
        assert_eq!(info.product_name, "Sultan Tandir POS");
        assert_eq!(info.shortcut_name, "Sultan Tandir POS", "no characters Windows forbids");
        assert!(info.powered_by);
        assert!(read_info(br#"{"schema": 2, "id": "x1", "name": "X"}"#).is_err(), "a newer schema is refused");
        assert!(read_info(br#"{"schema": 1, "id": "Bad Id", "name": "X"}"#).is_err());
        assert!(read_info(br#"{"schema": 1, "id": "ok-id", "name": ""}"#).is_err());
        let plain = read_info(br#"{"schema": 1, "id": "cafe-1", "name": "Cafe One"}"#).unwrap();
        assert_eq!((plain.product_name.as_str(), plain.shortcut_name.as_str()), ("Cafe One", "Cafe One"));
    }

    #[test]
    fn a_pack_comes_out_of_an_overlay_and_into_a_folder() {
        let mut w = Writer::default();
        w.add("brand/brand.json", JSON.as_bytes(), true);
        w.add("brand/mark.png", &test_png(512, 512), true);
        w.add("brand/receipt.png", &test_png(300, 100), false); // wrong width: left out
        w.add("brand/app.ico", &[0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 22, 0, 0, 0, 0], false);
        w.add("brand/notes.txt", b"not a pack file", false);
        w.add("engine/AlphaPOS-Server-Setup.exe", b"MZ", false);
        let bytes = w.finish();
        let mut zip = Zip::open(Cursor::new(&bytes), 0, bytes.len() as u64).unwrap();
        let pack = from_zip(&mut zip, "brand/").unwrap();
        let names: Vec<_> = pack.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["brand.json", "mark.png", "app.ico"]);
        assert!(pack.info.problems.iter().any(|p| p.contains("receipt.png")));

        let dir = std::env::temp_dir().join(format!("alpha-pos-pack-test-{}", std::process::id())).join("brand");
        install(&pack, &dir).unwrap();
        assert_eq!(std::fs::read(dir.join("mark.png")).unwrap(), test_png(512, 512));
        // A second pack replaces the first completely.
        let mut again = pack.clone();
        again.files.retain(|(n, _)| n != "app.ico");
        install(&again, &dir).unwrap();
        assert!(!dir.join("app.ico").exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn an_alphabrand_may_keep_its_files_in_one_folder() {
        let mut w = Writer::default();
        w.add("sultan-tandir/brand.json", JSON.as_bytes(), true);
        w.add("sultan-tandir/mark.png", &test_png(1024, 1024), false);
        let bytes = w.finish();
        let mut zip = Zip::open(Cursor::new(&bytes), 0, bytes.len() as u64).unwrap();
        let pack = from_zip(&mut zip, "").unwrap();
        assert_eq!(pack.files.len(), 2);
        // Without a mark there is no pack.
        let mut w = Writer::default();
        w.add("brand.json", JSON.as_bytes(), true);
        let bytes = w.finish();
        let mut zip = Zip::open(Cursor::new(&bytes), 0, bytes.len() as u64).unwrap();
        assert!(from_zip(&mut zip, "").is_err());
    }
}
