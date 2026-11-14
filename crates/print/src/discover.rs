//! Finding printers: Windows printer queues, USB printers and serial ports
//! (Bluetooth printers are serial ports), and optionally network printers on
//! this computer's local network.

use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::connection::{Connection, DEFAULT_PORT};

/// A printer (or port that may have a printer) found by [`discover`].
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// A name to show, e.g. "XP-80C" or "Network printer 192.168.1.87".
    pub label: String,
    pub connection: Connection,
    /// The id of a preset that probably fits ([`crate::preset`]).
    pub preset: Option<&'static str>,
    /// Extra facts for the settings screen (port, driver, device id).
    pub detail: String,
    /// The same printer through its Windows driver, when that is possible
    /// (Windows printer queues only).
    pub driver: Option<Connection>,
    /// True for the Windows default printer.
    pub is_default: bool,
}

/// What to look for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiscoverOptions {
    /// Also scan the local network for printers on port 9100 (a second or two).
    pub network: bool,
    /// Per-host connect timeout for the network scan.
    pub timeout_ms: u64,
}

impl Default for DiscoverOptions {
    fn default() -> DiscoverOptions {
        DiscoverOptions { network: false, timeout_ms: 300 }
    }
}

/// Lists printers and printer ports attached to this computer, and with
/// `opts.network` the network printers on its /24 network. Never fails:
/// anything that cannot be listed is skipped.
pub fn discover(opts: &DiscoverOptions) -> Vec<Found> {
    let mut found = local();
    if opts.network {
        found.extend(scan_network(Duration::from_millis(opts.timeout_ms.clamp(50, 5000))));
    }
    found
}

#[cfg(windows)]
fn local() -> Vec<Found> {
    crate::windows::discover::local()
}

#[cfg(not(windows))]
fn local() -> Vec<Found> {
    let mut found = Vec::new();
    let mut devices: Vec<String> = std::fs::read_dir("/dev/usb")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("lp"))
        .collect();
    devices.sort();
    for name in devices {
        let id = std::fs::read_to_string(format!("/sys/class/usbmisc/{name}/device/ieee1284_id")).unwrap_or_default();
        let (label, preset) = describe_1284(&id);
        let label = label.unwrap_or_else(|| format!("USB printer {name}"));
        found.push(Found {
            connection: Connection::Usb { path: format!("/dev/usb/{name}"), label: label.clone() },
            label,
            preset,
            detail: id.trim().to_string(),
            driver: None,
            is_default: false,
        });
    }
    let mut serial: Vec<String> = std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| ["ttyUSB", "ttyACM", "rfcomm"].iter().any(|p| n.starts_with(p)))
        .collect();
    serial.sort();
    for name in serial {
        let kind = if name.starts_with("rfcomm") { "Bluetooth serial port" } else { "Serial port" };
        found.push(Found {
            label: format!("{kind} {name}"),
            connection: Connection::Serial { port: format!("/dev/{name}"), baud: crate::connection::DEFAULT_BAUD },
            preset: None,
            detail: String::new(),
            driver: None,
            is_default: false,
        });
    }
    found
}

/// A label ("Xprinter XP-80C") and preset guess from an IEEE 1284 device id
/// such as `MFG:Xprinter;CMD:ESC/POS;MDL:XP-80C;CLS:PRINTER;`.
pub(crate) fn describe_1284(id: &str) -> (Option<String>, Option<&'static str>) {
    let field = |keys: &[&str]| {
        id.split(';').find_map(|part| {
            let (key, value) = part.split_once(':')?;
            keys.iter().any(|k| key.trim().eq_ignore_ascii_case(k)).then(|| value.trim().to_string())
        })
    };
    let maker = field(&["MFG", "MANUFACTURER"]).filter(|s| !s.is_empty());
    let model = field(&["MDL", "MODEL"]).filter(|s| !s.is_empty());
    let label = match (&maker, &model) {
        (Some(m), Some(d)) if d.to_lowercase().starts_with(&m.to_lowercase()) => Some(d.clone()),
        (Some(m), Some(d)) => Some(format!("{m} {d}")),
        (None, Some(d)) => Some(d.clone()),
        (Some(m), None) => Some(m.clone()),
        (None, None) => None,
    };
    let preset = label.as_deref().and_then(guess_preset);
    (label, preset)
}

/// Guesses a preset from a printer, driver or port name: "TM-T88" → Epson
/// 512 dots, "Star"/"TSP" → Star line mode, "58" → 58 mm, and so on.
pub fn guess_preset(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    let has = |s: &str| n.contains(s);
    let rules: &[(&[&str], &str)] = &[
        (&["tm-t88", "tm t88", "tmt88"], "epson-tm-t88"),
        (&["tm-u220", "tm u220", "tmu220"], "epson-tm-u220"),
        (&["tm-t20", "tm t20", "tmt20"], "epson-tm-t20"),
        (&["tm-m30", "tm m30", "tmm30"], "epson-tm-m30"),
        (&["tsp100", "tsp143", "tsp 100", "tsp 143"], "star-tsp100"),
        (&["tsp650", "tsp654", "tsp 650"], "star-tsp650"),
        (&["tsp700", "tsp743", "tsp 700"], "star-tsp700"),
        (&["xp-q", "xpq"], "xprinter-q"),
        (&["xp-58", "xp58"], "xprinter-58"),
        (&["xp-80", "xp80"], "xprinter-80"),
        (&["rp58", "rp-58"], "rongta-58"),
        (&["rp80", "rp-80", "rp326", "rp-326"], "rongta-80"),
        (&["tp805", "tp806", "tp808"], "hprt-80"),
        (&["gp-58", "gp58"], "gprinter-58"),
        (&["gp-80", "gp80"], "gprinter-80"),
    ];
    if let Some((_, id)) = rules.iter().find(|(keys, _)| keys.iter().any(|k| has(k))) {
        return Some(id);
    }
    if has("tsp") || n.starts_with("star") || has(" star") {
        return Some("star-tsp100");
    }
    if has_number(&n, "58") {
        return Some("generic-58");
    }
    if has_number(&n, "80") {
        return Some("generic-80");
    }
    None
}

/// True when `number` appears in `text` with no digit right before or after
/// it ("POS-58" and "58mm" match, "M158" does not).
fn has_number(text: &str, number: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices(number).any(|(i, m)| {
        let before = i.checked_sub(1).map(|j| bytes[j]);
        let after = bytes.get(i + m.len()).copied();
        !before.is_some_and(|b| b.is_ascii_digit()) && !after.is_some_and(|b| b.is_ascii_digit())
    })
}

/// This computer's IPv4 address on the local network. Connecting a UDP
/// socket only picks a route; no packet is sent.
fn local_ipv4() -> Option<Ipv4Addr> {
    for target in ["8.8.8.8:80", "1.1.1.1:80", "192.168.0.1:9", "10.0.0.1:9", "172.16.0.1:9"] {
        let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else { continue };
        if socket.connect(target).is_err() {
            continue;
        }
        if let Ok(SocketAddr::V4(addr)) = socket.local_addr() {
            let ip = *addr.ip();
            if !ip.is_unspecified() && !ip.is_loopback() {
                return Some(ip);
            }
        }
    }
    None
}

/// Tries port 9100 on the 254 hosts of this computer's /24 network, with at
/// most 64 connections at a time. Only private networks are scanned.
fn scan_network(timeout: Duration) -> Vec<Found> {
    let Some(ip) = local_ipv4() else { return Vec::new() };
    if !(ip.is_private() || ip.is_link_local()) {
        return Vec::new();
    }
    let [a, b, c, me] = ip.octets();
    let next = AtomicUsize::new(1);
    let hits = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..64 {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n > 254 {
                        break;
                    }
                    if n == me as usize {
                        continue;
                    }
                    let addr = SocketAddr::from(([a, b, c, n as u8], DEFAULT_PORT));
                    if TcpStream::connect_timeout(&addr, timeout).is_ok()
                        && let Ok(mut list) = hits.lock()
                    {
                        list.push(n as u8);
                    }
                }
            });
        }
    });
    let mut hosts = hits.into_inner().unwrap_or_default();
    hosts.sort_unstable();
    hosts
        .into_iter()
        .map(|n| {
            let host = Ipv4Addr::new(a, b, c, n).to_string();
            Found {
                label: format!("Network printer {host}"),
                connection: Connection::Network { host, port: DEFAULT_PORT },
                preset: None,
                detail: format!("Port {DEFAULT_PORT} is open"),
                driver: None,
                is_default: false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses() {
        assert_eq!(guess_preset("EPSON TM-T88V Receipt"), Some("epson-tm-t88"));
        assert_eq!(guess_preset("Star TSP100 Cutter (TSP143)"), Some("star-tsp100"));
        assert_eq!(guess_preset("TSP650II"), Some("star-tsp650"));
        assert_eq!(guess_preset("XP-58 (copy 1)"), Some("xprinter-58"));
        assert_eq!(guess_preset("POS-58"), Some("generic-58"));
        assert_eq!(guess_preset("58mm Series Printer"), Some("generic-58"));
        assert_eq!(guess_preset("POS-80C"), Some("generic-80"));
        assert_eq!(guess_preset("HP LaserJet M158"), None);
        assert_eq!(guess_preset("Microsoft Print to PDF"), None);
    }

    #[test]
    fn ieee_1284_ids() {
        let (label, preset) = describe_1284("MFG:Xprinter;CMD:ESC/POS;MDL:XP-80C;CLS:PRINTER;");
        assert_eq!(label.as_deref(), Some("Xprinter XP-80C"));
        assert_eq!(preset, Some("xprinter-80"));
        let (label, preset) = describe_1284("MANUFACTURER:EPSON;MODEL:TM-T20II;");
        assert_eq!((label.as_deref(), preset), (Some("EPSON TM-T20II"), Some("epson-tm-t20")));
        assert_eq!(describe_1284(""), (None, None));
    }

    #[test]
    fn local_listing_does_not_panic() {
        let _ = discover(&DiscoverOptions::default());
    }
}
