//! Prints or saves the printer test page.
//!
//! ```text
//! cargo run --example testpage -- <out_dir>
//!     writes <preset>.png (what prints) and <preset>.bin (the exact bytes)
//!     for every built-in preset
//! cargo run --example testpage -- --send tcp:192.168.1.50:9100 [--preset epson-tm-t20]
//! cargo run --example testpage -- --send folder:/tmp/printer [--preset generic-58]
//!     also: usb:/dev/usb/lp0, serial:/dev/ttyUSB0:9600, device:LPT1,
//!     windows:"XP-80C" (RAW queue), driver:"XP-80C" (Windows driver)
//! ```

use std::process::ExitCode;

use alpha_pos_print::{Connection, Job, Printer, preset, presets, test_page};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut send = None;
    let mut preset_id = String::from("generic-80");
    let mut out_dir = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--send" => send = it.next().cloned(),
            "--preset" => preset_id = it.next().cloned().unwrap_or_default(),
            "-h" | "--help" => {
                eprintln!("usage: testpage <out_dir> | --send <target> [--preset <id>]");
                return ExitCode::SUCCESS;
            }
            other => out_dir = Some(other.to_string()),
        }
    }

    if let Some(target) = send {
        let connection = match parse_target(&target) {
            Ok(c) => c,
            Err(message) => {
                eprintln!("{message}");
                return ExitCode::FAILURE;
            }
        };
        let Some(chosen) = preset(&preset_id) else {
            eprintln!("unknown preset {preset_id:?}; known: {}", ids().join(", "));
            return ExitCode::FAILURE;
        };
        let printer = Printer::new(connection, chosen.profile);
        let doc = test_page(&printer.profile, chosen.name, &printer.connection.to_string());
        return match printer.print(&doc, &Job::default()) {
            Ok(()) => {
                println!("sent the test page to {}", printer.connection);
                match printer.status() {
                    Ok(status) => println!("status: {status}"),
                    Err(err) => println!("status: {err}"),
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err} ({:?})", err.kind());
                ExitCode::FAILURE
            }
        };
    }

    let Some(dir) = out_dir else {
        eprintln!("usage: testpage <out_dir> | --send <target> [--preset <id>]");
        return ExitCode::FAILURE;
    };
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!("cannot create {dir}: {err}");
        return ExitCode::FAILURE;
    }
    for p in presets() {
        let printer = Printer::new(Connection::Folder { path: dir.clone() }, p.profile.clone());
        let doc = test_page(&p.profile, p.name, "folder (test)");
        let started = std::time::Instant::now();
        let png = printer.preview(&doc).to_png();
        let bytes = printer.encode(&doc, &Job::default());
        let took = started.elapsed();
        let base = format!("{dir}/testpage-{}", p.id);
        for (path, data) in [(format!("{base}.png"), &png), (format!("{base}.bin"), &bytes)] {
            if let Err(err) = std::fs::write(&path, data) {
                eprintln!("cannot write {path}: {err}");
                return ExitCode::FAILURE;
            }
        }
        println!("{base}.png  {} bytes to send, rendered in {:.1} ms", bytes.len(), took.as_secs_f64() * 1000.0);
    }
    ExitCode::SUCCESS
}

fn ids() -> Vec<&'static str> {
    presets().iter().map(|p| p.id).collect()
}

/// `tcp:HOST:PORT`, `folder:PATH`, `usb:PATH`, `serial:PORT[:BAUD]`,
/// `device:PATH`, `windows:NAME`, `driver:NAME`.
fn parse_target(target: &str) -> Result<Connection, String> {
    let (kind, rest) = target.split_once(':').ok_or_else(|| format!("bad target {target:?}"))?;
    Ok(match kind {
        "tcp" => {
            let (host, port) = match rest.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse().map_err(|_| format!("bad port in {target:?}"))?),
                None => (rest.to_string(), 9100),
            };
            Connection::Network { host, port }
        }
        "folder" => Connection::Folder { path: rest.into() },
        "usb" => Connection::Usb { path: rest.into(), label: String::new() },
        "serial" => match rest.rsplit_once(':') {
            Some((port, baud)) if baud.chars().all(|c| c.is_ascii_digit()) && !baud.is_empty() => {
                Connection::Serial { port: port.into(), baud: baud.parse().map_err(|_| "bad baud".to_string())? }
            }
            _ => Connection::Serial { port: rest.into(), baud: 9600 },
        },
        "device" => Connection::Device { path: rest.into() },
        "windows" => Connection::WindowsRaw { printer: rest.into() },
        "driver" => Connection::WindowsDriver { printer: rest.into() },
        _ => return Err(format!("unknown target kind {kind:?}")),
    })
}
