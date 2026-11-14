//! Turning documents into printer bytes: job framing (initialise, drawer,
//! copies, cuts, buzzer) around a body in the profile's command language.

pub(crate) mod escpos;
pub(crate) mod star;
pub(crate) mod text;

use crate::doc::Doc;
use crate::printer::Job;
use crate::profile::{Cut, DrawerPin, Language, Profile};
use crate::raster;

pub(crate) const ESC: u8 = 0x1B;
pub(crate) const GS: u8 = 0x1D;
pub(crate) const LF: u8 = 0x0A;

/// The complete byte stream for printing `doc`.
///
/// Layout: initialise, then every part of every copy, then the drawer kick
/// and the buzzer. A cut follows each part except the very last one of each
/// copy, which is cut only when `job.cut` is set (and otherwise fed out so it
/// can be torn off). The drawer opens once the receipt is out, and not at all
/// if the printer stops half way (paper out).
pub(crate) fn job(profile: &Profile, doc: &Doc, job: &Job) -> Vec<u8> {
    let dialect = Dialect::of(profile.language);
    let parts: Vec<Vec<u8>> = match profile.language {
        Language::EscPosText => text::encode_parts(profile, doc),
        language => raster::render_parts(doc, &profile.render_options())
            .iter()
            .map(|bitmap| {
                let mut body = Vec::new();
                match language {
                    Language::EscPosColumns => escpos::columns(bitmap, &mut body),
                    Language::StarLine => star::raster(bitmap, &mut body),
                    _ => escpos::raster(bitmap, profile.band_rows, &mut body),
                }
                body
            })
            .collect(),
    };

    let mut out = Vec::with_capacity(parts.iter().map(Vec::len).sum::<usize>() * job.copies.max(1) as usize + 64);
    out.extend_from_slice(&[ESC, b'@']);
    if profile.language == Language::EscPosText {
        text::select_code_page(profile, &mut out);
    }
    for _ in 0..job.copies.max(1) {
        for (i, part) in parts.iter().enumerate() {
            out.extend_from_slice(part);
            if i + 1 < parts.len() || job.cut {
                dialect.cut(profile, &mut out);
            } else {
                dialect.feed(profile, &mut out);
            }
        }
    }
    if job.open_drawer {
        dialect.drawer(profile, &mut out);
    }
    if job.beep || profile.beep {
        dialect.beep(&mut out);
    }
    out
}

/// Initialise and kick the cash drawer, nothing else.
pub(crate) fn drawer_only(profile: &Profile) -> Vec<u8> {
    let mut out = vec![ESC, b'@'];
    Dialect::of(profile.language).drawer(profile, &mut out);
    out
}

/// Job framing commands differ between ESC/POS and Star line mode.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialect {
    EscPos,
    Star,
}

impl Dialect {
    fn of(language: Language) -> Dialect {
        if language == Language::StarLine { Dialect::Star } else { Dialect::EscPos }
    }

    /// Feed so the last line can be torn off (no cut).
    fn feed(self, profile: &Profile, out: &mut Vec<u8>) {
        match self {
            Dialect::EscPos if profile.feed_lines > 0 => out.extend_from_slice(&[ESC, b'd', profile.feed_lines]),
            Dialect::EscPos => {}
            Dialect::Star => out.extend(std::iter::repeat_n(LF, profile.feed_lines as usize)),
        }
    }

    fn cut(self, profile: &Profile, out: &mut Vec<u8>) {
        match (self, profile.cut) {
            (_, Cut::None) => self.feed(profile, out),
            (Dialect::EscPos, Cut::Partial) => {
                self.feed(profile, out);
                out.extend_from_slice(&[GS, b'V', 1]);
            }
            (Dialect::EscPos, Cut::Full) => {
                self.feed(profile, out);
                out.extend_from_slice(&[GS, b'V', 0]);
            }
            (Dialect::EscPos, Cut::PartialAuto) => out.extend_from_slice(&[GS, b'V', 66, 0]),
            (Dialect::EscPos, Cut::FullAuto) => out.extend_from_slice(&[GS, b'V', 65, 0]),
            // Star: feed to the cutter, then cut (3 = partial, 2 = full).
            (Dialect::Star, Cut::Partial | Cut::PartialAuto) => out.extend_from_slice(&[ESC, b'd', 3]),
            (Dialect::Star, Cut::Full | Cut::FullAuto) => out.extend_from_slice(&[ESC, b'd', 2]),
        }
    }

    fn drawer(self, profile: &Profile, out: &mut Vec<u8>) {
        let drawer = profile.drawer;
        match self {
            Dialect::EscPos => {
                let pin = match drawer.pin {
                    DrawerPin::Two => 0,
                    DrawerPin::Five => 1,
                };
                // Pulse times are in units of 2 ms.
                let on = (drawer.on_ms / 2).clamp(1, 255) as u8;
                let off = (drawer.off_ms / 2).clamp(1, 255) as u8;
                out.extend_from_slice(&[ESC, b'p', pin, on, off]);
            }
            Dialect::Star => out.push(match drawer.pin {
                DrawerPin::Two => 0x07,  // BEL: drawer 1
                DrawerPin::Five => 0x1A, // SUB: drawer 2
            }),
        }
    }

    fn beep(self, out: &mut Vec<u8>) {
        // Xprinter-style buzzer: 3 beeps of 2 × 50 ms. Star has no common
        // buzzer command, so nothing is sent there.
        if self == Dialect::EscPos {
            out.extend_from_slice(&[ESC, b'B', 3, 2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Style;

    fn doc_with_cut() -> Doc {
        let mut doc = Doc::new();
        doc.text("Kitchen copy 1", Style::NORMAL).cut().text("Kitchen copy 2", Style::NORMAL);
        doc
    }

    fn count(haystack: &[u8], needle: &[u8]) -> usize {
        haystack.windows(needle.len()).filter(|w| *w == needle).count()
    }

    #[test]
    fn framing_cuts_copies_drawer_beep() {
        let profile = Profile::default();
        let job_opts = Job { copies: 2, cut: true, open_drawer: true, beep: true };
        let bytes = job(&profile, &doc_with_cut(), &job_opts);
        assert_eq!(&bytes[..2], &[ESC, b'@']);
        // Two parts × two copies, every part cut.
        assert_eq!(count(&bytes, &[ESC, b'd', 4, GS, b'V', 1]), 4);
        // Then the drawer kick and the buzzer, in that order, at the very end.
        assert!(bytes.ends_with(&[ESC, b'd', 4, GS, b'V', 1, ESC, b'p', 0, 25, 250, ESC, b'B', 3, 2]));

        let no_cut = job(&profile, &doc_with_cut(), &Job { cut: false, ..Job::default() });
        assert_eq!(count(&no_cut, &[GS, b'V', 1]), 1, "only the Block::Cut");
        assert!(no_cut.ends_with(&[ESC, b'd', 4]), "fed out for tearing");
    }

    #[test]
    fn cut_variants() {
        let doc = {
            let mut d = Doc::new();
            d.text("x", Style::NORMAL);
            d
        };
        let tail = |cut, language| {
            let p = Profile { cut, language, feed_lines: 3, ..Profile::default() };
            let bytes = job(&p, &doc, &Job::default());
            bytes[bytes.len() - 6..].to_vec()
        };
        assert!(tail(Cut::Full, Language::EscPos).ends_with(&[ESC, b'd', 3, GS, b'V', 0]));
        assert!(tail(Cut::PartialAuto, Language::EscPos).ends_with(&[GS, b'V', 66, 0]));
        assert!(tail(Cut::FullAuto, Language::EscPos).ends_with(&[GS, b'V', 65, 0]));
        assert!(tail(Cut::None, Language::EscPos).ends_with(&[ESC, b'd', 3]));
        assert!(tail(Cut::Partial, Language::StarLine).ends_with(&[ESC, b'd', 3]));
        assert!(tail(Cut::FullAuto, Language::StarLine).ends_with(&[ESC, b'd', 2]));
    }

    #[test]
    fn drawer_commands() {
        let mut p = Profile::default();
        p.drawer.pin = DrawerPin::Five;
        p.drawer.on_ms = 100;
        p.drawer.off_ms = 1000;
        assert_eq!(drawer_only(&p), vec![ESC, b'@', ESC, b'p', 1, 50, 255]);
        p.language = Language::StarLine;
        assert_eq!(drawer_only(&p), vec![ESC, b'@', 0x1A]);
    }

    #[test]
    fn empty_doc_prints_nothing() {
        let bytes = job(&Profile::default(), &Doc::new(), &Job::default());
        assert_eq!(bytes, vec![ESC, b'@']);
    }
}
