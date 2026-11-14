//! Renders a sample customer receipt (80 mm, Epson 80 mm at 180 dpi, 58 mm)
//! and a kitchen ticket in text mode to PNG files:
//! `cargo run --example receipt -- <out_dir>`.

use std::process::ExitCode;

use alpha_pos_print::{Align, Cell, Connection, Doc, Gray, Job, Printer, Rule, Style, Weight, preset};

/// One order line: name, quantity, unit price and line total (no-break
/// spaces inside numbers, as `Money::display` writes them).
const ITEMS: [(&str, u32, &str, &str); 4] = [
    ("Lavash tovuqli katta, achchiq sous bilan", 2, "32\u{a0}000", "64\u{a0}000"),
    ("Kartoshka fri", 1, "18\u{a0}000", "18\u{a0}000"),
    ("Coca-Cola 0,5 л", 3, "9\u{a0}000", "27\u{a0}000"),
    ("Гамбургер двойной с сыром", 1, "41\u{a0}000", "41\u{a0}000"),
];

fn receipt(logo: Option<Gray>) -> Doc {
    let small = Style::NORMAL.small();
    let mut doc = Doc::new();
    if let Some(logo) = logo {
        doc.image(logo, 22, Align::Center).space(6);
    }
    doc.text("SMART FOOD", Style::NORMAL.xlarge().heavy().center())
        .text("Toshkent, Chilonzor 9-kvartal, 12-uy", small.center())
        .text("+998 90 123 45 67", small.center())
        .space(10)
        .text("BUYURTMA № 418", Style::NORMAL.bold().center().inverted())
        .space(6)
        .pair("Sana", "11.11.2026 13:42", small)
        .pair("Kassir", "Dilnoza", small)
        .pair("Turi", "Olib ketish", small)
        .rule(Rule::Dashed);
    for (name, qty, price, total) in ITEMS {
        doc.row(vec![Cell::fill(name), Cell::fit(total).right().bold()], Style::NORMAL).text(format!("{qty} × {price}"), small);
    }
    doc.rule(Rule::Dashed)
        .pair("Oraliq jami", "150\u{a0}000", Style::NORMAL)
        .pair("Chegirma 5%", "−7\u{a0}500", Style::NORMAL)
        .rule(Rule::Solid)
        .row(vec![Cell::fill("JAMI"), Cell::fit("142\u{a0}500 soʻm").right()], Style::NORMAL.large().heavy())
        .rule(Rule::Solid)
        .pair("Naqd", "150\u{a0}000", Style::NORMAL)
        .pair("Qaytim", "7\u{a0}500", Style::NORMAL)
        .pair("QQS 12% (jami ichida)", "15\u{a0}268", small)
        .space(12)
        .qr("https://ofd.soliq.uz/check?t=UZ210987654321&r=418&c=20261111134200&s=123456789012", 42)
        .text("Fiskal chek · Фискальный чек", small.center())
        .space(10)
        .text("Rahmat! Yana kutib qolamiz.", Style::NORMAL.bold().center())
        .text("Спасибо за покупку!", Style::NORMAL.center());
    doc
}

fn kitchen() -> Doc {
    let mut doc = Doc::new();
    doc.text("OSHXONA", Style::NORMAL.large().heavy().center())
        .text("418", Style::NORMAL.huge().heavy().center())
        .pair("13:42", "Olib ketish", Style::NORMAL)
        .rule(Rule::Dashed);
    for (name, qty, _, _) in ITEMS {
        doc.row(vec![Cell::fit(format!("{qty} ×")).weight(Weight::Bold), Cell::fill(name)], Style::NORMAL.large());
    }
    doc.rule(Rule::Dashed).text("Izoh: piyozsiz, sous alohida", Style::NORMAL.bold());
    doc
}

fn main() -> ExitCode {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    if let Err(err) = std::fs::create_dir_all(&out) {
        eprintln!("cannot create {out}: {err}");
        return ExitCode::FAILURE;
    }
    let logo_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/brand/alpha-pos.png");
    let logo = match std::fs::read(logo_path).map(|bytes| Gray::from_png(&bytes)) {
        Ok(Ok(gray)) => Some(gray),
        Ok(Err(err)) => {
            eprintln!("logo skipped: {err}");
            None
        }
        Err(err) => {
            eprintln!("logo skipped: {logo_path}: {err}");
            None
        }
    };
    let doc = receipt(logo);
    let mut ok = true;
    for (id, name) in [("generic-80", "receipt-576"), ("epson-tm-t88", "receipt-512"), ("generic-58", "receipt-384")] {
        let Some(p) = preset(id) else { continue };
        let printer = Printer::new(Connection::Folder { path: out.clone() }, p.profile);
        let started = std::time::Instant::now();
        let picture = printer.preview(&doc);
        let bytes = printer.encode(&doc, &Job::default());
        let took = started.elapsed().as_secs_f64() * 1000.0;
        ok &= save(&format!("{out}/{name}.png"), &picture.to_png());
        println!("{out}/{name}.png {}x{}, {} bytes, {took:.1} ms", picture.width, picture.height, bytes.len());
    }
    if let Some(p) = preset("epson-tm-u220") {
        let printer = Printer::new(Connection::Folder { path: out.clone() }, p.profile);
        let ticket = kitchen();
        ok &= save(&format!("{out}/kitchen-u220.png"), &printer.preview(&ticket).to_png());
        println!("{out}/kitchen-u220.png, {} bytes", printer.encode(&ticket, &Job::default()).len());
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn save(path: &str, data: &[u8]) -> bool {
    match std::fs::write(path, data) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("{path}: {err}");
            false
        }
    }
}
