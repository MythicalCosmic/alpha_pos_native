//! End-to-end checks through the public API: a virtual folder printer, a fake
//! network printer on 127.0.0.1, status replies and the settings format.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;

use alpha_pos_print::{Cell, Connection, Doc, ErrorKind, Gray, Job, Language, Printer, Profile, Status, Style, preset, test_page};

fn receipt() -> Doc {
    let mut doc = Doc::new();
    doc.text("SMART FOOD", Style::NORMAL.xlarge().heavy().center())
        .row(vec![Cell::fill("Lavash tovuqli"), Cell::fit("2 × 32\u{a0}000"), Cell::fit("64\u{a0}000").right()], Style::NORMAL)
        .pair("JAMI", "64\u{a0}000 soʻm", Style::NORMAL.large().heavy())
        .qr("https://ofd.soliq.uz/check?t=1&r=2", 40)
        .cut()
        .text("Oshxona nusxasi · Kitchen copy", Style::NORMAL.bold());
    doc
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("alpha-pos-print-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn folder_printer_writes_picture_and_bytes() {
    let dir = temp_dir("folder");
    let printer = Printer::new(Connection::Folder { path: dir.to_string_lossy().into_owned() }, Profile::default());
    let job = Job { copies: 2, ..Job::default() };
    printer.print(&receipt(), &job).expect("print to folder");
    printer.open_drawer().expect("drawer to folder");

    let bin = std::fs::read(dir.join("0001.bin")).expect("0001.bin");
    assert_eq!(bin, printer.encode(&receipt(), &job));
    let png = std::fs::read(dir.join("0001.png")).expect("0001.png");
    let picture = Gray::from_png(&png).expect("a PNG");
    assert_eq!(picture.width, 576);
    // Two copies of two parts, with cut marks between them.
    let one_copy = printer.preview(&receipt()).height;
    assert!(picture.height > 2 * one_copy - 100, "{} vs {}", picture.height, one_copy);

    assert_eq!(std::fs::read(dir.join("0002.bin")).expect("0002.bin"), vec![0x1B, b'@', 0x1B, b'p', 0, 25, 250]);
    assert!(dir.join("0002.png").exists());
    assert_eq!(printer.status().expect("status"), Status::Ready);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fake network printer that records what it receives and answers status
/// requests with the given replies (one per DLE EOT).
fn fake_printer(replies: Vec<u8>) -> (u16, thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        let mut got = Vec::new();
        let mut replies = replies.into_iter();
        let mut buf = [0u8; 8192];
        loop {
            match socket.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    got.extend_from_slice(&buf[..n]);
                    for _ in buf[..n].windows(2).filter(|w| *w == [0x10, 0x04]) {
                        if let Some(reply) = replies.next() {
                            let _ = socket.write_all(&[reply]);
                        }
                    }
                }
            }
        }
        got
    });
    (port, handle)
}

#[test]
fn network_printer_receives_exact_bytes() {
    for id in ["generic-80", "generic-58-columns", "star-tsp100", "epson-tm-u220", "epson-tm-t88"] {
        let (port, handle) = fake_printer(Vec::new());
        let profile = preset(id).expect("preset").profile;
        let printer = Printer::new(Connection::Network { host: "127.0.0.1".into(), port }, profile);
        let job = Job { open_drawer: true, beep: true, ..Job::default() };
        printer.print(&receipt(), &job).expect("print");
        assert_eq!(handle.join().expect("join"), printer.encode(&receipt(), &job), "{id}");
    }
}

#[test]
fn status_reads_paper_low() {
    let (port, handle) = fake_printer(vec![0x12, 0x12, 0x1E]);
    let printer = Printer::new(Connection::Network { host: "127.0.0.1".into(), port }, Profile::default());
    assert_eq!(printer.status().expect("status"), Status::PaperLow);
    drop(printer);
    let _ = handle.join();
}

#[test]
fn status_of_a_silent_printer_is_unknown() {
    let (port, handle) = fake_printer(Vec::new());
    let printer = Printer::new(Connection::Network { host: "127.0.0.1".into(), port }, Profile::default());
    assert_eq!(printer.status().expect("status"), Status::Unknown);
    let _ = handle.join();
}

#[test]
fn errors_have_kinds_and_plain_messages() {
    let port = TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port();
    let printer = Printer::new(Connection::Network { host: "127.0.0.1".into(), port }, Profile::default());
    let err = printer.print(&receipt(), &Job::default()).expect_err("nobody listens");
    assert_eq!(err.kind(), ErrorKind::Unreachable);
    assert!(err.to_string().starts_with("Could not connect to network printer 127.0.0.1:"), "{err}");

    let driver = Printer::new(Connection::WindowsDriver { printer: "XP-80C".into() }, Profile::default());
    if cfg!(not(windows)) {
        assert_eq!(driver.print(&receipt(), &Job::default()).expect_err("no spooler").kind(), ErrorKind::Unsupported);
    }
}

#[test]
fn settings_json_round_trip() {
    let printer =
        Printer::new(Connection::Serial { port: "COM3".into(), baud: 19200 }, Profile { language: Language::EscPosText, columns: 40, ..Profile::default() });
    let json = serde_json::to_string(&printer).expect("to json");
    assert!(json.contains(r#""connection":{"kind":"serial","port":"COM3","baud":19200}"#), "{json}");
    let back: Printer = serde_json::from_str(&json).expect("from json");
    assert_eq!(back, printer);
    // A file written before most profile fields existed still loads.
    let old: Printer = serde_json::from_str(r#"{"connection":{"kind":"network","host":"10.0.0.5"},"profile":{"width_dots":384}}"#).expect("old settings");
    assert_eq!(old.profile.dpi, 203);
    assert_eq!(old.connection, Connection::Network { host: "10.0.0.5".into(), port: 9100 });
}

#[test]
fn test_page_prints_everywhere() {
    for p in alpha_pos_print::presets() {
        let doc = test_page(&p.profile, p.name, "test");
        let printer = Printer::new(Connection::Folder { path: String::new() }, p.profile.clone());
        let bytes = printer.encode(&doc, &Job::default());
        assert!(bytes.starts_with(&[0x1B, b'@']), "{}", p.id);
        assert!(bytes.len() > 500, "{}", p.id);
    }
}
