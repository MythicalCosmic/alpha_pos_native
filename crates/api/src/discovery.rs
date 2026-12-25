//! Finding the main till on the restaurant's network.
//!
//! While its POS server is ready, the till server answers a UDP probe
//! `ALPHAPOS?` on port 8768 with one JSON line:
//! `{"alphapos":1,"pos_url":"http://<ip>:8000","name":"<branch>","version":"…"}`.
//! A terminal asks the whole network at once (the broadcast address, its own
//! /24's broadcast, then every address of that /24 for networks that drop
//! broadcasts) and lists whatever answers within a second or two. Port 8768
//! is the server's own: never the phones' 8765/8766 or the control API's 8780.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::Value;

pub const PORT: u16 = 8768;
pub const PROBE: &[u8] = b"ALPHAPOS?";

/// A till server that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// "http://192.168.1.20:8000"
    pub pos_url: String,
    /// The branch or restaurant as the server calls itself.
    pub name: String,
    pub version: String,
}

/// Reads one answer. A server that could not tell its own LAN address
/// (0.0.0.0, loopback, none) is named by the address the answer came from.
pub fn parse_answer(bytes: &[u8], from: SocketAddr) -> Option<Found> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    if v.get("alphapos").and_then(Value::as_i64) != Some(1) {
        return None;
    }
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(|s| s.trim().chars().take(80).collect::<String>()).unwrap_or_default();
    let url = text("pos_url");
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"));
    let (host, port) = match rest {
        Some(r) => {
            let hostport = r.split('/').next().unwrap_or("");
            match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
                None => (hostport.to_string(), 8000),
            }
        }
        None => (String::new(), 8000),
    };
    let unusable = host.is_empty() || host == "0.0.0.0" || host == "localhost" || host.starts_with("127.");
    let sender = match from.ip() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    let host = if unusable { sender } else { host };
    Some(Found { pos_url: format!("http://{host}:{port}"), name: text("name"), version: text("version") })
}

/// Asks the network and collects the answers for `wait`. Never fails: no
/// network means nothing found. `ALPHA_POS_DISCOVERY=loopback` asks only this
/// PC (tests and screenshots that must not reach the LAN).
pub fn discover(wait: Duration) -> Vec<Found> {
    let loopback = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, PORT));
    if std::env::var("ALPHA_POS_DISCOVERY").is_ok_and(|v| v == "loopback") {
        return probe(&[loopback], wait);
    }
    let mut targets = vec![SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::BROADCAST, PORT)), loopback];
    if let Some(me) = primary_ipv4() {
        let [a, b, c, _] = me.octets();
        targets.push(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(a, b, c, 255), PORT)));
        // Some routers and Wi-Fi access points drop broadcasts: ask each
        // neighbour too (254 tiny packets, once).
        targets.extend((1..=254u8).map(|d| SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(a, b, c, d), PORT))));
    }
    probe(&targets, wait)
}

/// Sends the probe to every target and gathers the answers until `wait`
/// is over (one per address, newest wins).
pub fn probe(targets: &[SocketAddr], wait: Duration) -> Vec<Found> {
    // The server drops probes from ports under 1024 (no reflection attacks):
    // an ephemeral port is always above, but say so.
    let socket = (0..3).find_map(|_| {
        let s = UdpSocket::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))).ok()?;
        (s.local_addr().ok()?.port() >= 1024).then_some(s)
    });
    let Some(socket) = socket else {
        return Vec::new();
    };
    let _ = socket.set_broadcast(true);
    for t in targets {
        // An unreachable neighbour or a network without broadcast: next.
        let _ = socket.send_to(PROBE, t);
    }
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    let until = Instant::now() + wait;
    let mut buf = [0u8; 2048];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let _ = socket.set_read_timeout(Some(left.max(Duration::from_millis(1))));
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                if let Some(f) = parse_answer(&buf[..n], from) {
                    found.insert(f.pos_url.clone(), f);
                }
            }
            // A timeout ends the wait; an ICMP "port unreachable" echo (Windows
            // reports it as an error on the next receive) does not.
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
            Err(_) => continue,
        }
    }
    found.into_values().collect()
}

/// This PC's address on its main network, without sending anything (a UDP
/// socket "connected" to a public address picks the outgoing interface).
pub fn primary_ipv4() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:53").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 8768)
    }

    #[test]
    fn answers_are_read_and_odd_addresses_fixed() {
        let a = parse_answer(br#"{"alphapos":1,"pos_url":"http://192.168.1.20:8000","name":"Sultan Tandir","version":"1.0.51"}"#, from("192.168.1.20")).unwrap();
        assert_eq!(a, Found { pos_url: "http://192.168.1.20:8000".into(), name: "Sultan Tandir".into(), version: "1.0.51".into() });
        // A server that only knows 0.0.0.0 is named by the sender.
        let b = parse_answer(br#"{"alphapos":1,"pos_url":"http://0.0.0.0:8001","name":"x"}"#, from("10.0.0.7")).unwrap();
        assert_eq!(b.pos_url, "http://10.0.0.7:8001");
        let c = parse_answer(br#"{"alphapos":1,"name":"no url"}"#, from("10.0.0.8")).unwrap();
        assert_eq!(c.pos_url, "http://10.0.0.8:8000");
        assert!(parse_answer(br#"{"alphapos":2,"pos_url":"http://1.2.3.4:8000"}"#, from("1.2.3.4")).is_none());
        assert!(parse_answer(b"ALPHAPOS?", from("1.2.3.4")).is_none());
        assert!(parse_answer(br#"{"pos_url":"http://1.2.3.4:8000"}"#, from("1.2.3.4")).is_none());
    }

    /// A stand-in server on loopback answers like the real one.
    #[test]
    fn a_probe_finds_a_server_that_answers() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            server.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let (n, from) = server.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..n], PROBE);
            server.send_to(br#"{"alphapos":1,"pos_url":"http://127.0.0.1:8000","name":"Kassa","version":"1.0.51"}"#, from).unwrap();
        });
        let found = probe(&[SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))], Duration::from_millis(800));
        t.join().unwrap();
        assert_eq!(found.len(), 1);
        // Loopback is not an address another PC can use: the sender's is kept.
        assert_eq!(found[0].pos_url, "http://127.0.0.1:8000");
        assert_eq!(found[0].name, "Kassa");
    }
}
