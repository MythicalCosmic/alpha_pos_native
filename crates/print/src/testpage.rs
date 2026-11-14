//! The printer test page: shows what the printer is set up as, whether the
//! full paper width prints (a ruler labelled 384 / 512 / 576 dots), the
//! Uzbek and Russian alphabets, every size and weight, rules, a QR code and a
//! gray ramp for judging darkness.

use crate::doc::{Align, Cell, Doc, Gray, Rule, Size, Style, Weight};
use crate::font::{Face, Ink};
use crate::layout;
use crate::profile::{CodeTable, Language, Profile};
use crate::raster::Bitmap;

/// Widths a cashier can pick by eye on the ruler.
const MARKS: [u32; 3] = [384, 512, 576];

/// Builds the test page for `profile`. `printer_name` and `connection` are
/// printed as given (for example the queue name and `connection.to_string()`).
pub fn test_page(profile: &Profile, printer_name: &str, connection: &str) -> Doc {
    let opts = profile.render_options();
    let text_mode = profile.language == Language::EscPosText;
    let mut doc = Doc::new();

    doc.text("ALPHA POS", Style::NORMAL.xlarge().heavy().center())
        .text("Test page · Sinov sahifasi · Тестовая страница", Style::NORMAL.small().center())
        .space(12)
        .rule(Rule::Solid);
    let info = |doc: &mut Doc, label: &str, value: String| {
        doc.row(vec![Cell::fit(label), Cell::fill(value).right().bold()], Style::NORMAL);
    };
    info(&mut doc, "Printer", printer_name.to_string());
    info(&mut doc, "Connection", connection.to_string());
    info(&mut doc, "Mode", profile.language.label().to_string());
    if text_mode {
        let table = match profile.codepage.table {
            CodeTable::Cp866 => "CP866",
            CodeTable::Cp1251 => "CP1251",
            CodeTable::Ascii => "ASCII",
        };
        info(&mut doc, "Characters per line", profile.text_columns().to_string());
        info(&mut doc, "Code page", format!("{table} (ESC t {})", profile.codepage.number));
    } else {
        info(&mut doc, "Width", format!("{} dots · {:.0} mm", opts.width_dots, profile.printable_mm()));
        info(&mut doc, "Resolution", format!("{} dpi", opts.dpi));
    }
    doc.rule(Rule::Solid).space(8);

    // Width check.
    doc.text("Width check · Kenglik", Style::NORMAL.bold().center());
    if text_mode {
        let columns = profile.text_columns();
        let digits: String = (1..=columns).map(|i| char::from(b'0' + (i % 10) as u8)).collect();
        let tens: String = (1..=columns).map(|i| if i % 10 == 0 { char::from(b'0' + ((i / 10) % 10) as u8) } else { ' ' }).collect();
        doc.text(tens.trim_end().to_string(), Style::NORMAL)
            .text(digits, Style::NORMAL)
            .text("The digits must fill exactly one line. If they wrap or stop short, change the characters per line.", Style::NORMAL.small().center());
    }
    if !text_mode || profile.text_images {
        let (ruler, _) = ruler(profile);
        doc.space(6)
            .image(ruler, 0, Align::Left)
            .space(6)
            .text("The ruler must reach both edges of the paper. If it is cut off, choose the width written where it ends.", Style::NORMAL.small().center());
    }
    doc.space(8).rule(Rule::Dashed);

    // Alphabets.
    doc.text("Oʻzbekcha: gʻoʻsht, choʻchqa — Rahmat!", Style::NORMAL)
        .text("Спасибо за покупку!", Style::NORMAL)
        .text("Қовурилган гўшт, ҳалол", Style::NORMAL)
        .text("0123456789  № 42  125 000 soʻm  −5 000", Style::NORMAL);
    if text_mode {
        doc.space(6)
            .text("Code page sample:", Style::NORMAL.small())
            .text("АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ", Style::NORMAL)
            .text("абвгдеёжзийклмнопрстуфхцчшщъыьэюя", Style::NORMAL)
            .text("Ўў Ққ Ғғ Ҳҳ № «» — should print as letters, not symbols", Style::NORMAL.small());
    }
    doc.rule(Rule::Dashed);

    // Sizes and weights.
    for (size, name) in [(Size::Small, "Small"), (Size::Normal, "Normal"), (Size::Large, "Large"), (Size::XLarge, "XLarge")] {
        doc.pair(name, "125 000", Style::NORMAL.size(size));
    }
    doc.text("42", Style::NORMAL.huge().heavy().center());
    doc.row(
        vec![
            Cell::percent("Regular", 33).center(),
            Cell::percent("Bold", 34).center().weight(Weight::Bold),
            Cell::percent("Heavy", 33).center().weight(Weight::Heavy),
        ],
        Style::NORMAL,
    );
    doc.space(8).text("Inverted · Teskari", Style::NORMAL.bold().center().inverted()).space(4);

    // Rules.
    for rule in [Rule::Solid, Rule::Dashed, Rule::Dotted, Rule::Double, Rule::Thick] {
        doc.rule(rule);
    }

    // QR code and darkness.
    doc.qr(format!("ALPHA POS TEST · {printer_name}"), 40).text("Scan me", Style::NORMAL.small().center());
    if !text_mode || profile.text_images {
        doc.space(8)
            .image(gray_ramp(profile), 0, Align::Left)
            .row(vec![Cell::fit("white"), Cell::fill("darkness").center(), Cell::fit("black").right()], Style::NORMAL.small().center());
    }
    doc.space(8).text("All sharp and complete? The printer is ready.", Style::NORMAL.small().center());
    doc
}

/// The width ruler, exactly the printable width: ticks every 8 dots, longer
/// every 64, a bar and a label at 384, 512 and 576 dots, and solid ends. The
/// positions count dots from the left edge of the printable area.
fn ruler(profile: &Profile) -> (Gray, u32) {
    let opts = profile.render_options();
    let scale = opts.dpi as f32 / 203.0;
    let margin = opts.margin_dots.min((opts.width_dots / 4) as u16) as u32;
    let width = opts.width_dots - 2 * margin;
    let dots = |d: f32| (d * scale).round().max(1.0) as i32;
    let height = dots(56.0);
    let mut bmp = Bitmap::new(width, height as u32);
    // Top line and both ends.
    bmp.fill_rect(0, 0, width as i32, dots(2.0), true);
    bmp.fill_rect(0, 0, dots(3.0), height, true);
    bmp.fill_rect(width as i32 - dots(3.0), 0, dots(3.0), height, true);
    for x in (0..width).step_by(8) {
        let absolute = x + margin;
        let long = absolute.is_multiple_of(64);
        let tick = if long { dots(16.0) } else { dots(8.0) };
        bmp.fill_rect(x as i32, 0, if long { 2 } else { 1 }, tick, true);
    }
    let face = Face::new(Weight::Bold, 20.0 * scale);
    for mark in MARKS.iter().copied().chain(std::iter::once(opts.width_dots)) {
        if mark < 8 + margin || mark > width + margin {
            continue;
        }
        let x = (mark - margin) as i32;
        bmp.fill_rect(x - 2, 0, 2, height, true);
        let glyphs = face.shape(&mark.to_string());
        let w = layout::run_width(&glyphs).round() as i32;
        let left = (x - 2 - dots(4.0) - w).max(dots(4.0));
        face.draw(&glyphs, left, dots(18.0), &mut bmp, Ink { black: true, threshold: 0.5, clip: (0, width as i32) });
    }
    (bmp.to_gray(), width)
}

/// A strip fading from white to black across the printable width, dithered
/// when printed, for judging the darkness setting.
fn gray_ramp(profile: &Profile) -> Gray {
    let opts = profile.render_options();
    let margin = opts.margin_dots.min((opts.width_dots / 4) as u16) as u32;
    let width = opts.width_dots - 2 * margin;
    let height = (32.0 * opts.dpi as f32 / 203.0).round() as u32;
    let row: Vec<u8> = (0..width).map(|x| 255 - (x * 255 / width.saturating_sub(1).max(1)) as u8).collect();
    let pixels = row.iter().copied().cycle().take((width * height) as usize).collect();
    Gray { width, height, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::render;

    #[test]
    fn ruler_is_exact_and_labelled() {
        for width in [384u32, 512, 576] {
            let profile = Profile { width_dots: width, ..Profile::default() };
            let (gray, w) = ruler(&profile);
            assert_eq!((gray.width, w), (width, width));
            // The doc places it 1:1: the rendered ruler has ticks every 8 dots.
            let mut doc = Doc::new();
            doc.image(gray, 0, Align::Left);
            let bmp = render(&doc, &profile.render_options());
            for x in (0..width).step_by(8) {
                assert!(bmp.get(x, 4), "tick at {x}");
            }
            assert!(bmp.get(width - 1, 40), "right end bar");
        }
    }

    #[test]
    fn renders_for_every_preset() {
        for preset in crate::presets() {
            let doc = test_page(&preset.profile, preset.name, "folder /tmp");
            let printer = crate::Printer::new(crate::Connection::Folder { path: "/nonexistent".into() }, preset.profile.clone());
            let bmp = printer.preview(&doc);
            assert!(bmp.height > 500, "{} is too short", preset.id);
            assert!(!printer.encode(&doc, &crate::Job::default()).is_empty());
        }
    }
}
