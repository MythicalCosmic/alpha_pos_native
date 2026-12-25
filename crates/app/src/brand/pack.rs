//! Reading a brand pack (BRAND_PACK.md §1): a folder, or a `.alphabrand` ZIP
//! with the same files. Everything is checked; whatever is wrong falls back
//! on its own and is written down as a problem, so a pack never crashes the
//! till or leaves a screen blank. Only a pack that cannot be read at all
//! (no brand.json, not JSON, a newer schema, too large) is refused, and then
//! the build's kit is used.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::picture;
use super::region::{self, Region};
use super::{Art, Colors, KIT, TENDERS};
use crate::theme;

/// A `.alphabrand` file is at most this large (the contract's limit).
pub const MAX_ARCHIVE: u64 = 8 * 1024 * 1024;
/// One file of a pack folder, and all of them.
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_FOLDER: u64 = 24 * 1024 * 1024;

/// The files a pack may have (anything else in it is ignored).
const FILES: [&str; 7] = ["brand.json", "mark.png", "wordmark.png", "wordmark-dark.png", "receipt.png", "app.ico", "splash.png"];

/// The warm off-white a pack without `paper` gets.
pub const PAPER: u32 = 0xF7F4EF;
/// The primary of a pack without a usable one and with no colourful mark.
const SLATE: u32 = 0x3C4655;

/// A pack, read and checked.
pub struct Pack {
    pub path: String,
    pub spec: Spec,
    pub art: Art,
    pub receipt_logo: Vec<u8>,
    pub problems: Vec<String>,
}

/// brand.json, checked: every value usable as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub id: String,
    pub version: u32,
    pub name: String,
    pub tagline: String,
    pub powered_by: bool,
    pub colors: Colors,
    /// "light", "dark" or "auto".
    pub look: String,
    pub region: Region,
    pub methods: Option<Vec<(String, String)>>,
    pub receipt_title: Option<String>,
    pub receipt_thanks: Option<String>,
    pub receipt_footer: Option<String>,
    pub smart_coin: bool,
    pub ready_voice: bool,
    pub update_url: String,
}

/// Whether a folder holds a pack (brand.json, or a .alphabrand file).
pub fn present(dir: &Path) -> bool {
    dir.join("brand.json").is_file() || archive_in(dir).is_some()
}

/// The first `.alphabrand` file in a folder (by name).
fn archive_in(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("alphabrand")))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Reads and checks the pack at `path` (a folder or a .alphabrand file).
pub fn open(path: &Path) -> Result<Pack, String> {
    check(read_files(path)?, &path.display().to_string())
}

/// The files of a .alphabrand archive held in memory (an install code's).
pub fn archive_files(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err(format!("is {} MiB, more than the 8 MiB a pack may be", bytes.len() / (1024 * 1024)));
    }
    let mut files = super::zip::read(bytes)?;
    files.retain(|name, _| FILES.contains(&name.as_str()));
    Ok(files)
}

/// Checks a pack's files; `path` says where they came from in the problems.
pub fn check(files: BTreeMap<String, Vec<u8>>, path: &str) -> Result<Pack, String> {
    let mut problems = Vec::new();
    let json = files.get("brand.json").ok_or("brand.json is missing")?;
    let text = std::str::from_utf8(json).map_err(|_| "brand.json is not UTF-8 text".to_string())?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("brand.json is not valid JSON ({e})"))?;
    if !value.is_object() {
        return Err("brand.json is not a JSON object".into());
    }
    match value.get("schema") {
        None => problems.push("brand.json: \"schema\" is missing: read as schema 1".into()),
        Some(Value::Number(n)) if n.as_u64() == Some(1) => {}
        Some(Value::Number(n)) if n.as_u64().is_some_and(|n| n > 1) => {
            return Err(format!("brand.json: schema {n} is newer than this till reads (1): update the till"));
        }
        Some(other) => return Err(format!("brand.json: \"schema\" must be 1, not {other}")),
    }
    let prefix = |p: &mut Vec<String>, name: &str| {
        for line in p.iter_mut() {
            *line = format!("{name}: {line}");
        }
    };
    let mut art_problems = Vec::new();
    let (art, dominant) = read_art(&files, &mut art_problems);
    let mut spec_problems = Vec::new();
    let spec = parse(&value, dominant, &mut spec_problems);
    prefix(&mut spec_problems, "brand.json");
    problems.extend(spec_problems);
    problems.extend(art_problems);
    let receipt_logo = receipt(&files, &art, &spec.name, &mut problems);
    if files.contains_key("app.ico") && !files["app.ico"].starts_with(&[0, 0, 1, 0]) {
        problems.push("app.ico: not a Windows icon (the setup makes one from the mark)".into());
    }
    let path = path.to_string();
    let problems = problems.into_iter().map(|p| format!("brand pack {path}: {p}")).collect();
    Ok(Pack { path, spec, art, receipt_logo, problems })
}

/// The pack's files by name, from a folder or an archive.
fn read_files(path: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot be opened ({e})"))?;
    if meta.is_file() {
        if meta.len() > MAX_ARCHIVE {
            return Err(format!("is {} MiB, more than the 8 MiB a pack may be", meta.len() / (1024 * 1024)));
        }
        return archive_files(&std::fs::read(path).map_err(|e| format!("cannot be read ({e})"))?);
    }
    // A folder with no brand.json but a .alphabrand file in it (as a setup may leave it).
    if !path.join("brand.json").is_file()
        && let Some(archive) = archive_in(path)
    {
        return read_files(&archive);
    }
    let mut files = BTreeMap::new();
    let mut total = 0;
    for name in FILES {
        let file = path.join(name);
        let Ok(meta) = std::fs::metadata(&file) else { continue };
        if meta.len() > MAX_FILE {
            return Err(format!("{name} is {} MiB, more than the 8 MiB a pack may be", meta.len() / (1024 * 1024)));
        }
        total += meta.len();
        if total > MAX_FOLDER {
            return Err("the pack's files are larger than a pack may be".into());
        }
        files.insert(name.to_string(), std::fs::read(&file).map_err(|e| format!("{name} cannot be read ({e})"))?);
    }
    Ok(files)
}

/// The pictures, sized for the screens; and the mark's own colour.
fn read_art(files: &BTreeMap<String, Vec<u8>>, problems: &mut Vec<String>) -> (Art, Option<u32>) {
    let mut art = Art::default();
    let mut dominant = None;
    match files.get("mark.png").map(|b| picture::decode(b, 8192)) {
        None => problems.push("mark.png is missing: the name's first letter shows instead".into()),
        Some(Err(e)) => problems.push(format!("mark.png: {e}: the name's first letter shows instead")),
        Some(Ok(mark)) => {
            if mark.width != mark.height {
                problems.push(format!("mark.png is {}x{} px, not square: it is centred on a square", mark.width, mark.height));
            }
            if mark.width.max(mark.height) < 512 {
                problems.push(format!("mark.png is {}x{} px (at least 512 x 512 is needed): it may look soft", mark.width, mark.height));
            }
            let square = mark.fit(1024, 1024).square();
            let tone = square.tone();
            dominant = square.dominant();
            art.dominant = dominant;
            art.mark_dark = tone.dark();
            art.mark_light = tone.light();
            art.mark_small = Some(square.fit(128, 128));
            art.mark = Some(square.fit(640, 640));
        }
    }
    for (name, dark) in [("wordmark.png", false), ("wordmark-dark.png", true)] {
        let ground = if dark { "dark" } else { "light" };
        let shown = match files.get(name).map(|b| picture::decode(b, 8192)) {
            None => None,
            Some(Err(e)) => {
                problems.push(format!("{name}: {e}: the mark and the name show on {ground} grounds instead"));
                None
            }
            Some(Ok(w)) if w.ratio() < 1.2 => {
                problems.push(format!("{name} is {}x{} px, not a horizontal logo: the mark and the name show instead", w.width, w.height));
                None
            }
            Some(Ok(w)) => Some(w.fit(1400, 480)),
        };
        if dark {
            art.wordmark_dark = shown;
        } else {
            art.wordmark = shown;
        }
    }
    match files.get("splash.png").map(|b| picture::decode(b, 8192)) {
        None => {}
        Some(Err(e)) => problems.push(format!("splash.png: {e}: the mark on the primary colour shows instead")),
        Some(Ok(s)) => {
            if (s.ratio() - 16.0 / 9.0).abs() > 0.06 {
                problems.push(format!("splash.png is {}x{} px, not 16:9: it is cut to fill the screen", s.width, s.height));
            }
            if s.width < 1920 || s.height < 1080 {
                problems.push(format!("splash.png is {}x{} px (at least 1920 x 1080 is needed): it may look soft", s.width, s.height));
            }
            if s.width < 640 || s.height < 360 {
                problems.push("splash.png is too small to fill a screen: the mark on the primary colour shows instead".into());
            } else {
                art.splash = Some(s.fit(1920, 1920));
            }
        }
    }
    (art, dominant)
}

/// The receipt logo: receipt.png when the printers can use it, else one made
/// from the mark and the name.
fn receipt(files: &BTreeMap<String, Vec<u8>>, art: &Art, name: &str, problems: &mut Vec<String>) -> Vec<u8> {
    if let Some(bytes) = files.get("receipt.png") {
        let checked = picture::header(bytes).and_then(|h| {
            alpha_pos_print::Gray::from_png(bytes).map_err(|e| format!("printers cannot read it ({e})"))?;
            if h.height as u64 * 576 > 400 * h.width as u64 {
                return Err(format!("is {}x{} px, taller than 400 px across 576", h.width, h.height));
            }
            Ok(h)
        });
        match checked {
            Ok(h) => {
                if h.width != 576 {
                    problems.push(format!("receipt.png is {} px wide (576 expected): it prints scaled", h.width));
                }
                if !h.one_bit {
                    problems.push("receipt.png is not 1-bit black and white: printers get it thresholded or dithered".into());
                }
                return bytes.clone();
            }
            Err(e) => problems.push(format!("receipt.png {e}: one is made from the mark and the name")),
        }
    }
    picture::receipt_logo(art.mark.as_ref(), name)
}

// --- brand.json -----------------------------------------------------------------

/// The value at a dotted path ("region.currency.code").
fn at<'v>(v: &'v Value, path: &str) -> Option<&'v Value> {
    path.split('.').try_fold(v, |v, key| v.get(key)).filter(|v| !v.is_null())
}

fn text(v: &Value, path: &str, max: usize, problems: &mut Vec<String>) -> Option<String> {
    match at(v, path)? {
        Value::String(s) => {
            let s = s.trim();
            if s.chars().count() > max {
                problems.push(format!("\"{path}\" is longer than {max} characters: cut to {max}"));
                Some(s.chars().take(max).collect::<String>().trim_end().to_string())
            } else {
                Some(s.to_string())
            }
        }
        other => {
            problems.push(format!("\"{path}\" must be text, not {other}: left out"));
            None
        }
    }
}

fn flag(v: &Value, path: &str, default: bool, problems: &mut Vec<String>) -> bool {
    match at(v, path) {
        None => default,
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            problems.push(format!("\"{path}\" must be true or false, not {other}: {default} is used"));
            default
        }
    }
}

fn color(v: &Value, path: &str, problems: &mut Vec<String>) -> Option<u32> {
    let raw = text(v, path, 16, problems)?;
    let ok = raw.len() == 7 && raw.starts_with('#') && raw[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        problems.push(format!("\"{path}\" must be a colour like #8B1E2D, not {raw:?}: left out"));
        return None;
    }
    theme::parse_rgb(&raw)
}

/// "Demo Kafe!" -> "demo-kafe".
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(40).collect()
}

fn valid_id(id: &str) -> bool {
    (2..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Every key of brand.json, checked, with its fallback.
pub fn parse(v: &Value, mark_colour: Option<u32>, problems: &mut Vec<String>) -> Spec {
    // Who: the id, the version, the name.
    let raw_id = text(v, "id", 64, problems).unwrap_or_default();
    let name = match text(v, "name", 40, problems) {
        Some(n) if !n.is_empty() => n,
        _ => {
            let words = if valid_id(&raw_id) { raw_id.split('-').filter(|w| !w.is_empty()).collect() } else { Vec::new() };
            let from_id = words.iter().map(|w| w[..1].to_uppercase() + &w[1..]).collect::<Vec<_>>().join(" ");
            let name = if from_id.is_empty() { "Alpha POS".to_string() } else { from_id };
            problems.push(format!("\"name\" is missing: {name:?} is used"));
            name
        }
    };
    let id = if valid_id(&raw_id) {
        raw_id
    } else {
        let made = Some(slug(&name)).filter(|s| valid_id(s)).unwrap_or_else(|| "pack".into());
        problems.push(format!("\"id\" {raw_id:?} is not 2-40 of a-z, 0-9 and -: {made:?} is used"));
        made
    };
    let version = match at(v, "version") {
        None => 0,
        Some(Value::Number(n)) if n.as_u64().is_some_and(|n| n <= u32::MAX as u64) => n.as_u64().unwrap_or(0) as u32,
        Some(other) => {
            problems.push(format!("\"version\" must be a whole number, not {other}: 0 is used"));
            0
        }
    };
    let tagline = text(v, "tagline", 80, problems).unwrap_or_default();
    let powered_by = flag(v, "powered_by", true, problems);

    // Colours, and text that reads on them.
    let primary = color(v, "colors.primary", problems).unwrap_or_else(|| {
        let (c, from) = match mark_colour {
            Some(c) => (c, "the mark's own colour"),
            None => (SLATE, "slate"),
        };
        problems.push(format!("\"colors.primary\" is missing: {from} ({}) is used", theme::rgb_text(c)));
        c
    });
    let on_primary = match color(v, "colors.on_primary", problems) {
        Some(c) if theme::contrast(c, primary) >= 4.5 => c,
        Some(c) => {
            let pick = theme::readable_on(primary);
            problems.push(format!(
                "\"colors.on_primary\" {} on {} reads at only {:.1}:1 (4.5:1 needed): {} is used",
                theme::rgb_text(c),
                theme::rgb_text(primary),
                theme::contrast(c, primary),
                theme::rgb_text(pick)
            ));
            pick
        }
        None => theme::readable_on(primary),
    };
    let accent = color(v, "colors.accent", problems).unwrap_or(primary);
    let paper = match color(v, "colors.paper", problems) {
        Some(p) if theme::luminance(p) >= 0.8 => p,
        Some(p) => {
            problems.push(format!("\"colors.paper\" {} is too dark for a light background: {} is used", theme::rgb_text(p), theme::rgb_text(PAPER)));
            PAPER
        }
        None => PAPER,
    };
    let look = match text(v, "look", 16, problems).as_deref() {
        None => "light".to_string(),
        Some(l @ ("light" | "dark" | "auto")) => l.to_string(),
        Some(other) => {
            problems.push(format!("\"look\" must be light, dark or auto, not {other:?}: light is used"));
            "light".into()
        }
    };

    let region = parse_region(v, problems);
    let methods = parse_methods(v, problems);

    let receipt_title = text(v, "receipt.title", 48, problems).filter(|t| !t.is_empty());
    let receipt_thanks = text(v, "receipt.thanks", 120, problems);
    let receipt_footer = text(v, "receipt.footer", 200, problems);
    let smart_coin = flag(v, "features.smart_coin", false, problems);
    let ready_voice = flag(v, "features.ready_voice", false, problems);
    let update_url = match text(v, "updates.manifest_url", 400, problems) {
        Some(u) if u.is_empty() || (u.starts_with("https://") && !u.contains(char::is_whitespace)) => u,
        Some(u) => {
            problems.push(format!("\"updates.manifest_url\" must start with https:// ({u:?}): updates stay off"));
            String::new()
        }
        None => String::new(),
    };
    Spec {
        id,
        version,
        name,
        tagline,
        powered_by,
        colors: Colors { primary, on_primary, accent, paper },
        look,
        region,
        methods,
        receipt_title,
        receipt_thanks,
        receipt_footer,
        smart_coin,
        ready_voice,
        update_url,
    }
}

fn parse_region(v: &Value, problems: &mut Vec<String>) -> Region {
    let country = match text(v, "region.country", 8, problems) {
        Some(c) if c.len() == 2 && c.chars().all(|c| c.is_ascii_alphabetic()) => c.to_uppercase(),
        other => {
            let kit = Region::of_kit(KIT);
            match other {
                None => problems.push(format!("\"region.country\" is missing: {} is used", kit.country)),
                Some(c) => problems.push(format!("\"region.country\" must be two letters like UZ or TR, not {c:?}: {} is used", kit.country)),
            }
            kit.country
        }
    };
    let preset = Region::preset(&country);
    let known = preset.is_some();
    let mut r = preset.unwrap_or_else(|| Region::elsewhere(&country));

    // The clock: the offset wins, else a zone the till knows, else the preset.
    let zone = text(v, "region.time_zone", 64, problems).unwrap_or_default();
    let minutes = match at(v, "region.utc_offset_minutes") {
        None => None,
        Some(Value::Number(n)) if n.as_i64().is_some_and(|m| (-720..=840).contains(&m)) => n.as_i64().map(|m| m as i32),
        Some(other) => {
            problems.push(format!("\"region.utc_offset_minutes\" must be minutes between -720 and 840, not {other}: left out"));
            None
        }
    };
    match minutes.or_else(|| region::zone_offset(&zone)) {
        Some(m) => r.utc_offset = m as i64 * 60,
        None if known => {}
        None => problems.push(format!("\"region.utc_offset_minutes\" is missing and {zone:?} is not a zone the till knows: UTC is used")),
    }
    if !zone.is_empty() {
        r.zone = zone;
    }

    // The money.
    if at(v, "region.currency").is_some() {
        let code = text(v, "region.currency.code", 8, problems).map(|c| c.to_uppercase()).filter(|c| c.len() == 3 && c.chars().all(|c| c.is_ascii_uppercase()));
        match code {
            None => problems.push(format!("\"region.currency.code\" must be three letters like TRY: {} is used", r.currency.code)),
            Some(code) => {
                let symbol = text(v, "region.currency.symbol", 8, problems).filter(|s| !s.is_empty()).unwrap_or_else(|| code.clone());
                let decimals = match at(v, "region.currency.decimals") {
                    None => {
                        if r.currency.code == code {
                            if r.currency.cents { 2 } else { 0 }
                        } else {
                            2
                        }
                    }
                    Some(Value::Number(n)) if matches!(n.as_u64(), Some(0 | 2)) => n.as_u64().unwrap_or(2) as u8,
                    Some(other) => {
                        problems.push(format!("\"region.currency.decimals\" must be 0 or 2, not {other}: 2 is used"));
                        2
                    }
                };
                let after = flag(v, "region.currency.symbol_after", true, problems);
                r.set_currency(&code, &symbol, decimals, !after);
            }
        }
    } else if !known {
        problems.push(format!("\"region.currency\" is missing: {} is used", r.currency.code));
    }

    // The language and keyboard of a fresh install.
    let language = text(v, "region.language", 8, problems);
    match language.as_deref() {
        None => {}
        Some(l @ ("uz" | "ru" | "en" | "tr")) => {
            r.language = l.into();
            r.keyboard = region::keyboard_for(l);
        }
        Some(other) => problems.push(format!("\"region.language\" must be uz, ru, en or tr, not {other:?}: {} is used", r.language)),
    }
    if let Some(k) = text(v, "region.keyboard", 16, problems) {
        match region::keyboard_named(&k) {
            Some(layout) => r.keyboard = layout,
            None => problems.push(format!("\"region.keyboard\" must be uz, ru, uz-cyrl, en or tr, not {k:?}: left out")),
        }
    }

    // The delivery map.
    if let Some(c) = at(v, "region.map_center") {
        let point = c.as_array().filter(|a| a.len() == 2).and_then(|a| Some((a[0].as_f64()?, a[1].as_f64()?)));
        match point {
            Some((lat, lon)) if (-85.0..=85.0).contains(&lat) && (-180.0..=180.0).contains(&lon) => {
                if (lat, lon) != r.map {
                    r.map = (lat, lon);
                    r.map_zoom = 13;
                }
            }
            _ => problems.push(format!("\"region.map_center\" must be [latitude, longitude], not {c}: left out")),
        }
    }
    r
}

fn parse_methods(v: &Value, problems: &mut Vec<String>) -> Option<Vec<(String, String)>> {
    match text(v, "payments.mode", 16, problems).as_deref() {
        None | Some("server") => return None,
        Some("fixed") => {}
        Some(other) => {
            problems.push(format!("\"payments.mode\" must be server or fixed, not {other:?}: the till server's methods are used"));
            return None;
        }
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for m in at(v, "payments.methods").and_then(Value::as_array).into_iter().flatten() {
        let code = m.get("code").and_then(Value::as_str).unwrap_or_default().trim().to_uppercase();
        let label = m.get("label").and_then(Value::as_str).unwrap_or_default().trim().chars().take(24).collect::<String>();
        if !TENDERS.contains(&code.as_str()) {
            problems.push(format!("payments: {code:?} is not one of {}: left out", TENDERS.join(", ")));
        } else if out.iter().any(|(c, _)| *c == code) {
            problems.push(format!("payments: {code} is listed twice: once is kept"));
        } else {
            out.push((code, label));
        }
    }
    if out.is_empty() {
        problems.push("payments: \"fixed\" with no method the till server takes: the till server's methods are used".into());
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests;
