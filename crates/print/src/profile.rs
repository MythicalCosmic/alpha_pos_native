//! Printer profiles: paper width, resolution, command language, cutter,
//! cash drawer and text-mode settings, plus ready-made presets for common
//! printer families.
//!
//! The app stores profiles in settings.json, so every struct uses
//! `#[serde(default)]`: files written by older versions keep loading and
//! missing fields take the defaults (a generic 80 mm ESC/POS printer).

use serde::{Deserialize, Serialize};

use crate::raster::RenderOptions;

/// Everything needed to talk to one printer model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Printable width in dots: 576 (80 mm paper at 203 dpi), 512 (80 mm at
    /// 180 dpi, Epson TM-T88), 384 (58 mm at 203 dpi) or a custom value.
    pub width_dots: u32,
    /// Resolution in dots per inch: 203 or 180.
    pub dpi: u32,
    pub language: Language,
    /// Picture rows per raster command; 0 sends the whole picture in one
    /// command. Cheap printers choke on huge commands, hence 128.
    pub band_rows: u16,
    pub cut: Cut,
    /// Lines fed before a cut, so the last printed line clears the cutter.
    pub feed_lines: u8,
    pub drawer: Drawer,
    /// Character table, used by the text mode only.
    pub codepage: Codepage,
    /// Characters per line in text mode (48 for 80 mm, 42 for TM-T88,
    /// 32 for 58 mm, 40 or 33 for the TM-U220).
    pub columns: u8,
    /// 0 to 100, default 50: higher prints text bolder and pictures darker.
    pub darkness: u8,
    /// Text size multiplier, 0.8 to 1.5.
    pub font_scale: f32,
    /// Blank dots kept at the left and right edges.
    pub margin_dots: u16,
    /// Text mode: print QR codes with the printer's own QR command (GS ( k).
    pub native_qr: bool,
    /// Text mode: still print logos (and QR codes, if not native) as pictures.
    pub text_images: bool,
    /// Sound the buzzer (ESC B, Xprinter style) after every job.
    pub beep: bool,
}

impl Default for Profile {
    fn default() -> Profile {
        Profile {
            width_dots: 576,
            dpi: 203,
            language: Language::EscPos,
            band_rows: 128,
            cut: Cut::Partial,
            feed_lines: 4,
            drawer: Drawer::default(),
            codepage: Codepage::default(),
            columns: 48,
            darkness: 50,
            font_scale: 1.0,
            margin_dots: 0,
            native_qr: true,
            text_images: true,
            beep: false,
        }
    }
}

impl Profile {
    /// Drawing options for this printer, with out-of-range values clamped.
    pub fn render_options(&self) -> RenderOptions {
        RenderOptions {
            width_dots: self.width_dots.clamp(64, 4096),
            dpi: self.dpi.clamp(60, 1200),
            scale: if self.font_scale.is_finite() { self.font_scale.clamp(0.8, 1.5) } else { 1.0 },
            darkness: self.darkness.min(100),
            margin_dots: self.margin_dots,
        }
    }

    /// The printable width in millimetres (72 for 576 dots at 203 dpi).
    pub fn printable_mm(&self) -> f32 {
        self.width_dots as f32 / self.dpi.max(1) as f32 * 25.4
    }

    /// Characters per line in text mode, kept to a sane range.
    pub fn text_columns(&self) -> usize {
        self.columns.clamp(16, 80) as usize
    }

    /// The preset this profile was made from, when it still matches one.
    pub fn matching_preset(&self) -> Option<&'static str> {
        presets().into_iter().find(|p| p.profile == *self).map(|p| p.id)
    }
}

/// The command language a printer understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// ESC/POS raster pictures (GS v 0). Almost every receipt printer made in
    /// the last fifteen years.
    #[default]
    EscPos,
    /// ESC/POS column graphics (ESC * 33), for very old ESC/POS printers.
    EscPosColumns,
    /// ESC/POS text with a code page, for impact (dot-matrix) kitchen
    /// printers such as the Epson TM-U220, where pictures print slowly.
    EscPosText,
    /// Star line mode raster (ESC * r), for Star TSP printers.
    StarLine,
    /// Through the Windows printer driver (GDI). Works with any printer that
    /// has a Windows driver, office printers included.
    Driver,
}

impl Language {
    /// A short English name for settings screens and the test page.
    pub fn label(self) -> &'static str {
        match self {
            Language::EscPos => "ESC/POS raster",
            Language::EscPosColumns => "ESC/POS column graphics",
            Language::EscPosText => "ESC/POS text",
            Language::StarLine => "Star line mode",
            Language::Driver => "Windows driver",
        }
    }

    /// True for languages that print the rendered picture.
    pub fn is_raster(self) -> bool {
        !matches!(self, Language::EscPosText)
    }
}

/// How the paper is cut at the end of a job and at [`crate::Block::Cut`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cut {
    /// No cutter: feed only, to tear off by hand.
    None,
    /// Feed `feed_lines`, then a partial cut (GS V 1).
    #[default]
    Partial,
    /// Feed `feed_lines`, then a full cut (GS V 0).
    Full,
    /// The printer feeds to its cutter by itself, then cuts partially (GS V 66 0).
    PartialAuto,
    /// The printer feeds to its cutter by itself, then cuts fully (GS V 65 0).
    FullAuto,
}

/// The cash drawer kick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Drawer {
    pub pin: DrawerPin,
    /// Pulse on time in milliseconds.
    pub on_ms: u16,
    /// Pulse off time in milliseconds.
    pub off_ms: u16,
}

impl Default for Drawer {
    fn default() -> Drawer {
        Drawer { pin: DrawerPin::Two, on_ms: 50, off_ms: 500 }
    }
}

/// The drawer connector pin the drawer is wired to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawerPin {
    /// Pin 2, the usual one.
    #[default]
    Two,
    /// Pin 5, for a second drawer.
    Five,
}

/// The character table used in text mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Codepage {
    pub table: CodeTable,
    /// The printer's number for that table, sent as ESC t n. On Epson
    /// printers 17 is PC866 and 46 is WPC1251; other brands may differ.
    pub number: u8,
}

impl Default for Codepage {
    fn default() -> Codepage {
        Codepage { table: CodeTable::Cp866, number: 17 }
    }
}

/// A one-byte character table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeTable {
    /// DOS Cyrillic (PC866), the most widely supported Cyrillic table.
    #[default]
    Cp866,
    /// Windows Cyrillic (WPC1251).
    Cp1251,
    /// Plain ASCII; Cyrillic is transliterated to Latin letters.
    Ascii,
}

/// A ready-made profile for a printer family.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub family: &'static str,
    pub profile: Profile,
}

/// The built-in presets: generic 80 mm and 58 mm ESC/POS first, then printer
/// families whose paper width and resolution are known for certain. Any
/// other printer works with a generic preset; the test page ruler shows the
/// right width.
pub fn presets() -> Vec<Preset> {
    let p80 = Profile::default();
    let p58 = Profile { width_dots: 384, columns: 32, ..Profile::default() };
    let epson80 = Profile { cut: Cut::PartialAuto, ..p80.clone() };
    let star = Profile { language: Language::StarLine, ..p80.clone() };
    let preset = |id, name, family, profile| Preset { id, name, family, profile };
    vec![
        preset("generic-80", "Generic 80 mm printer (ESC/POS)", "Generic", p80.clone()),
        preset("generic-58", "Generic 58 mm printer (ESC/POS)", "Generic", p58.clone()),
        preset("generic-80-columns", "Old 80 mm printer (ESC/POS column graphics)", "Generic", Profile { language: Language::EscPosColumns, ..p80.clone() }),
        preset("generic-58-columns", "Old 58 mm printer (ESC/POS column graphics)", "Generic", Profile { language: Language::EscPosColumns, ..p58.clone() }),
        preset("generic-80-text", "80 mm printer, text only (ESC/POS, CP866)", "Generic", Profile { language: Language::EscPosText, ..p80.clone() }),
        preset("windows-driver", "Any printer through its Windows driver", "Windows", Profile { language: Language::Driver, ..p80.clone() }),
        preset("xprinter-58", "Xprinter XP-58 series", "Xprinter", p58.clone()),
        preset("xprinter-80", "Xprinter XP-80 series", "Xprinter", p80.clone()),
        preset("xprinter-q", "Xprinter XP-Q series (80 mm)", "Xprinter", p80.clone()),
        preset("rongta-80", "Rongta RP80 / RP326 (80 mm)", "Rongta", p80.clone()),
        preset("rongta-58", "Rongta RP58 (58 mm)", "Rongta", p58.clone()),
        preset("hprt-80", "HPRT TP805 / TP806 / TP808 (80 mm)", "HPRT", p80.clone()),
        preset("gprinter-80", "Gprinter GP-80 series (80 mm)", "Gprinter", p80.clone()),
        preset("gprinter-58", "Gprinter GP-58 series (58 mm)", "Gprinter", p58),
        preset("epson-tm-t20", "Epson TM-T20 (II, III)", "Epson", epson80.clone()),
        preset("epson-tm-m30", "Epson TM-m30 (II, III)", "Epson", epson80.clone()),
        preset("epson-tm-t88", "Epson TM-T88 IV / V / VI / VII", "Epson", Profile { width_dots: 512, dpi: 180, columns: 42, ..epson80 }),
        preset("star-tsp100", "Star TSP100 / TSP143", "Star", star.clone()),
        preset("star-tsp650", "Star TSP650", "Star", star.clone()),
        preset("star-tsp700", "Star TSP700", "Star", star),
        preset(
            "epson-tm-u220",
            "Epson TM-U220 (impact kitchen printer)",
            "Epson",
            // 33 columns with the 9×9 font; set 40 if the printer uses its
            // 7×9 font (the text test page shows a column ruler). The width
            // in dots is only used for the on-screen preview.
            Profile { language: Language::EscPosText, columns: 33, native_qr: false, text_images: false, ..p80 },
        ),
    ]
}

/// The preset with this id.
pub fn preset(id: &str) -> Option<Preset> {
    presets().into_iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_unique_and_generic_first() {
        let all = presets();
        assert_eq!(all[0].id, "generic-80");
        assert_eq!(all[1].id, "generic-58");
        let mut ids: Vec<_> = all.iter().map(|p| p.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
        assert_eq!(preset("epson-tm-t88").map(|p| (p.profile.width_dots, p.profile.dpi)), Some((512, 180)));
        assert_eq!(preset("star-tsp143"), None);
        assert_eq!(preset("star-tsp100").map(|p| p.profile.language), Some(Language::StarLine));
    }

    #[test]
    fn old_settings_keep_loading() {
        let p: Profile = serde_json::from_str(r#"{"width_dots": 384, "language": "esc_pos_text"}"#).unwrap();
        assert_eq!(p.width_dots, 384);
        assert_eq!(p.language, Language::EscPosText);
        assert_eq!(p.dpi, 203);
        assert_eq!(p.band_rows, 128);
        let p: Profile = serde_json::from_str("{}").unwrap();
        assert_eq!(p, Profile::default());
        let p: Profile = serde_json::from_str(r#"{"drawer": {"pin": "five"}, "codepage": {"table": "cp1251"}}"#).unwrap();
        assert_eq!(p.drawer, Drawer { pin: DrawerPin::Five, on_ms: 50, off_ms: 500 });
        assert_eq!(p.codepage, Codepage { table: CodeTable::Cp1251, number: 17 });
    }

    #[test]
    fn round_trip_and_names() {
        let p = Profile { cut: Cut::FullAuto, language: Language::StarLine, ..Profile::default() };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""cut":"full_auto""#) && json.contains(r#""language":"star_line""#), "{json}");
        assert_eq!(serde_json::from_str::<Profile>(&json).unwrap(), p);
        assert!((Profile::default().printable_mm() - 72.07).abs() < 0.1);
        assert_eq!(Profile::default().matching_preset(), Some("generic-80"));
    }

    #[test]
    fn render_options_are_clamped() {
        let p = Profile { darkness: 250, font_scale: 9.0, width_dots: 5, ..Profile::default() };
        let o = p.render_options();
        assert_eq!((o.darkness, o.scale, o.width_dots), (100, 1.5, 64));
    }
}
