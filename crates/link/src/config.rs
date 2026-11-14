//! Link configuration, the till's permanent pairing identity, and the QR the
//! phone scans.

use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::util::{hex, js_len, js_trim, random_bytes, random_uuid, write_atomically};

/// The WebSocket port. Real phones only accept discovery replies naming this
/// port and always reconnect to it after discovery, so keep it in production.
pub const DEFAULT_PORT: u16 = 8765;
/// The UDP discovery port (also written into the QR).
pub const DEFAULT_DISCOVERY_PORT: u16 = 8766;

/// How the link runs. Build it with [`LinkConfig::new`] and adjust fields.
#[derive(Clone)]
pub struct LinkConfig {
    /// Shown on the phone when it scans the QR (the old till used the
    /// computer name, see [`computer_name`]). 1–128 characters.
    pub name: String,
    /// The till's permanent id ([`LinkSettings::id`]). Phones use it to find
    /// the till by UDP broadcast after its IP address changes.
    pub device_id: String,
    /// The pairing secret ([`LinkSettings::token`]). Phones send it as
    /// `?token=` and get HTTP 401 without it.
    pub token: String,
    /// Folder for the call archive (`operator-calls/`). The old till used
    /// `C:\ProgramData\AlphaPOS`.
    pub data_dir: PathBuf,
    /// Address to listen on: all interfaces (`0.0.0.0`) normally, loopback in tests.
    pub bind_ip: IpAddr,
    /// WebSocket port, [`DEFAULT_PORT`]. 0 picks a free port (tests).
    pub port: u16,
    /// UDP discovery port, [`DEFAULT_DISCOVERY_PORT`]. 0 picks a free port (tests).
    pub discovery_port: u16,
    /// Host or IP address written into the QR. `None` uses `bind_ip` when it
    /// is a specific address, otherwise this computer's LAN IPv4 address. A
    /// wrong guess is not fatal: the phone finds the till by UDP discovery.
    pub advertise_host: Option<String>,
    /// A phone that sends nothing for this long is dropped. The link pings
    /// every third of it (the phone answers automatically, and pings the till
    /// every 20 s itself). Default 45 s.
    pub idle_timeout: Duration,
}

impl LinkConfig {
    /// Production defaults: all interfaces, ports 8765/8766, 45 s idle timeout.
    pub fn new(settings: &LinkSettings, name: impl Into<String>, data_dir: impl Into<PathBuf>) -> LinkConfig {
        LinkConfig {
            name: name.into(),
            device_id: settings.id.clone(),
            token: settings.token.clone(),
            data_dir: data_dir.into(),
            bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: DEFAULT_PORT,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            advertise_host: None,
            idle_timeout: Duration::from_secs(45),
        }
    }

    /// Checks everything the phone will insist on when it scans the QR.
    pub fn validate(&self) -> io::Result<()> {
        let invalid = |what: &str| Err(io::Error::new(io::ErrorKind::InvalidInput, what.to_owned()));
        let name = js_trim(&self.name);
        if name.is_empty() || js_len(&self.name) > 128 {
            return invalid("the till name must be 1-128 characters");
        }
        if !valid_id(&self.device_id) {
            return invalid("the device id must be 1-128 letters, digits, '-' or '_'");
        }
        if !valid_token(&self.token) {
            return invalid("the pairing token must be 1-256 letters, digits or '.', '_', '~', '-'");
        }
        if let Some(host) = &self.advertise_host
            && url_host(host).is_none()
        {
            return invalid("the advertised host must be a host name or an IP address");
        }
        if self.idle_timeout < Duration::from_millis(300) {
            return invalid("the idle timeout must be at least 300 ms");
        }
        Ok(())
    }

    /// The pairing QR for this configuration. Available while the link is
    /// off too: the old till showed it either way.
    pub fn pairing(&self) -> Pairing {
        self.pairing_for(self.port, self.discovery_port)
    }

    pub(crate) fn pairing_for(&self, port: u16, discovery_port: u16) -> Pairing {
        let host = self
            .advertise_host
            .as_deref()
            .and_then(url_host)
            .or_else(|| match self.bind_ip {
                IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip.to_string()),
                IpAddr::V6(ip) if !ip.is_unspecified() => Some(format!("[{ip}]")),
                _ => None,
            })
            .or_else(|| lan_ipv4().map(|ip| ip.to_string()))
            .unwrap_or_else(|| Ipv4Addr::LOCALHOST.to_string());
        Pairing { id: self.device_id.clone(), name: js_trim(&self.name).to_owned(), url: format!("ws://{host}:{port}?token={}", self.token), discovery_port }
    }
}

impl std::fmt::Debug for LinkConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the pairing secret into logs.
        f.debug_struct("LinkConfig")
            .field("name", &self.name)
            .field("device_id", &self.device_id)
            .field("token", &"<hidden>")
            .field("data_dir", &self.data_dir)
            .field("bind_ip", &self.bind_ip)
            .field("port", &self.port)
            .field("discovery_port", &self.discovery_port)
            .field("advertise_host", &self.advertise_host)
            .field("idle_timeout", &self.idle_timeout)
            .finish()
    }
}

/// What the phone stores when it scans the till's QR.
#[derive(Clone, PartialEq, Eq)]
pub struct Pairing {
    /// The till's permanent id.
    pub id: String,
    /// The till's display name.
    pub name: String,
    /// `ws://<LAN IP>:8765?token=<token>`.
    pub url: String,
    /// Where the phone sends UDP discovery requests (8766).
    pub discovery_port: u16,
}

impl Pairing {
    /// The QR format version the phone expects.
    pub const VERSION: u32 = 2;

    /// The text to encode in the QR code:
    /// `{"version":2,"id":…,"name":…,"url":"ws://…:8765?token=…","discoveryPort":8766}`.
    /// It contains the pairing secret: show it only on the till's screen.
    pub fn qr_text(&self) -> String {
        let text = |value: &str| Value::String(value.to_owned()).to_string();
        format!(
            r#"{{"version":{},"id":{},"name":{},"url":{},"discoveryPort":{}}}"#,
            Self::VERSION,
            text(&self.id),
            text(&self.name),
            text(&self.url),
            self.discovery_port
        )
    }
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The URL carries the pairing secret; keep it out of logs.
        let url = self.url.split_once("?token=").map_or(self.url.clone(), |(base, _)| format!("{base}?token=<hidden>"));
        f.debug_struct("Pairing").field("id", &self.id).field("name", &self.name).field("url", &url).field("discovery_port", &self.discovery_port).finish()
    }
}

/// The till's permanent pairing identity and the saved on/off state of
/// operator mode.
///
/// Stored as `operator-link.json` in the same format the old till used
/// (`{"id": …, "token": …, "enabled": …}`). Reusing the old file keeps every
/// phone that was paired with Smart POS working without a rescan. Losing it
/// means every phone must scan the new QR.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkSettings {
    /// A UUID; phones use it to find this till by UDP discovery.
    pub id: String,
    /// 64 hex characters; the secret in the QR.
    pub token: String,
    /// Whether operator mode was left on (the old till restored it at startup).
    pub enabled: bool,
}

impl std::fmt::Debug for LinkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the pairing secret into logs.
        f.debug_struct("LinkSettings").field("id", &self.id).field("token", &"<hidden>").field("enabled", &self.enabled).finish()
    }
}

impl LinkSettings {
    /// File name inside the settings folder.
    pub const FILE_NAME: &'static str = "operator-link.json";

    /// Reads `<dir>/operator-link.json`, creating a new identity (operator
    /// mode off) if the file or its id/token is missing.
    ///
    /// A damaged file is an error rather than silently replaced, because a
    /// new identity unpairs every phone.
    pub fn load_or_create(dir: &Path) -> io::Result<LinkSettings> {
        let stored = read_object(&dir.join(Self::FILE_NAME))?.unwrap_or_default();
        let text = |key: &str| stored.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (id, token) = (text("id"), text("token"));
        let damaged = |what: &str| Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} has an unusable {what}", Self::FILE_NAME)));
        if !id.is_empty() && !valid_id(&id) {
            return damaged("id");
        }
        if !token.is_empty() && !valid_token(&token) {
            return damaged("token");
        }
        let missing = id.is_empty() || token.is_empty();
        let settings = LinkSettings {
            id: if id.is_empty() { random_uuid()? } else { id },
            token: if token.is_empty() { new_token()? } else { token },
            enabled: stored.get("enabled") == Some(&Value::Bool(true)),
        };
        if missing {
            // Save the identity and the secret together, before any QR shows them.
            settings.save(dir)?;
        }
        Ok(settings)
    }

    /// A new pairing secret: every phone paired so far is refused until it
    /// scans the new QR (after a phone was lost, or the QR was seen by the
    /// wrong person). The till's id stays, so phones find it again.
    pub fn new_secret(&mut self) -> io::Result<()> {
        self.token = new_token()?;
        Ok(())
    }

    /// Saves the settings (for example after operator mode is switched),
    /// keeping any other keys already in the file.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let path = dir.join(Self::FILE_NAME);
        let mut object = read_object(&path).ok().flatten().unwrap_or_default();
        object.insert("id".into(), Value::String(self.id.clone()));
        object.insert("token".into(), Value::String(self.token.clone()));
        object.insert("enabled".into(), Value::Bool(self.enabled));
        let bytes = serde_json::to_vec_pretty(&Value::Object(object)).map_err(io::Error::other)?;
        write_atomically(&path, &bytes)
    }
}

/// This computer's name, the default till name in the QR (as on the old till).
pub fn computer_name() -> String {
    let variable = |key: &str| std::env::var(key).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
    if cfg!(windows)
        && let Some(name) = variable("COMPUTERNAME")
    {
        return name;
    }
    if cfg!(unix)
        && let Ok(name) = fs::read_to_string("/etc/hostname")
        && !name.trim().is_empty()
    {
        return name.trim().to_owned();
    }
    variable("HOSTNAME").unwrap_or_else(|| "Alpha POS".to_owned())
}

/// 64 random hex characters, like the old till's `randomBytes(32)`.
fn new_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    random_bytes(&mut bytes)?;
    Ok(hex(&bytes))
}

/// The phone accepts ids matching `^[A-Za-z0-9_-]{1,128}$`.
fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The phone accepts tokens matching `^[A-Za-z0-9._~-]{1,256}$`; they go into
/// the URL unescaped.
fn valid_token(token: &str) -> bool {
    (1..=256).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
}

/// The host as it goes into the URL, if the phone's QR check accepts it
/// (a DNS-style name, an IPv4 address, or a bracketed IPv6 address).
fn url_host(host: &str) -> Option<String> {
    let host = host.trim();
    let bare = host.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).unwrap_or(host);
    if let Ok(ip) = bare.parse::<Ipv6Addr>() {
        // The phone only accepts hex digits and colons inside the brackets.
        let text = ip.to_string();
        return text.bytes().all(|b| b.is_ascii_hexdigit() || b == b':').then(|| format!("[{text}]"));
    }
    let bytes = host.as_bytes();
    let edge_ok = |b: Option<&u8>| b.is_some_and(u8::is_ascii_alphanumeric);
    let valid = edge_ok(bytes.first()) && edge_ok(bytes.last()) && bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'-');
    valid.then(|| host.to_owned())
}

/// The LAN IPv4 address phones can most likely reach: the one the operating
/// system would use towards the default route or a private network. Asking
/// the routing table this way sends no packets.
fn lan_ipv4() -> Option<Ipv4Addr> {
    const PROBES: [Ipv4Addr; 4] = [Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(192, 168, 0, 1), Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(172, 16, 0, 1)];
    PROBES.into_iter().find_map(|probe| {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        socket.connect((probe, 9)).ok()?;
        match socket.local_addr().ok()? {
            SocketAddr::V4(local) if !local.ip().is_unspecified() && !local.ip().is_loopback() => Some(*local.ip()),
            _ => None,
        }
    })
}

/// Reads a JSON object file: `Ok(None)` when it does not exist.
fn read_object(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(object)) => Ok(Some(object)),
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} is not a JSON object", path.display()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> LinkSettings {
        LinkSettings { id: "till-1".into(), token: "abc123".into(), enabled: false }
    }

    #[test]
    fn qr_matches_the_old_till() {
        let mut config = LinkConfig::new(&settings(), "Kassa 1", "/unused");
        config.advertise_host = Some("192.168.1.5".into());
        assert_eq!(
            config.pairing().qr_text(),
            r#"{"version":2,"id":"till-1","name":"Kassa 1","url":"ws://192.168.1.5:8765?token=abc123","discoveryPort":8766}"#
        );
        config.advertise_host = Some("fe80::1".into());
        assert_eq!(config.pairing().url, "ws://[fe80::1]:8765?token=abc123");
        assert!(config.validate().is_ok());
        // Debug output never shows the secret.
        assert!(!format!("{config:?} {:?}", config.pairing()).contains("abc123"));
    }

    #[test]
    fn rejects_what_the_phone_would_reject() {
        let mut config = LinkConfig::new(&settings(), " ", "/unused");
        assert!(config.validate().is_err());
        config.name = "Kassa".into();
        config.token = "has space".into();
        assert!(config.validate().is_err());
        config.token = "ok".into();
        config.device_id = "id/with/slash".into();
        assert!(config.validate().is_err());
        config.device_id = "ok".into();
        config.advertise_host = Some("-bad".into());
        assert!(config.validate().is_err());
    }

    #[test]
    fn settings_are_created_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("alpha-pos-link-unit-settings-{}-{}", std::process::id(), crate::util::now_ms()));
        let created = LinkSettings::load_or_create(&dir).unwrap_or_else(|error| panic!("create: {error}"));
        assert_eq!((created.id.len(), created.token.len(), created.enabled), (36, 64, false));
        let mut changed = created.clone();
        changed.enabled = true;
        changed.save(&dir).unwrap_or_else(|error| panic!("save: {error}"));
        let loaded = LinkSettings::load_or_create(&dir).unwrap_or_else(|error| panic!("load: {error}"));
        assert_eq!(loaded, changed);
        // The old till's electron-store file (tab-indented, extra keys) loads as is.
        fs::write(dir.join(LinkSettings::FILE_NAME), "{\n\t\"id\": \"5b0c\",\n\t\"token\": \"ff00\",\n\t\"enabled\": true,\n\t\"__internal__\": {}\n}")
            .unwrap_or_else(|error| panic!("write: {error}"));
        let legacy = LinkSettings::load_or_create(&dir).unwrap_or_else(|error| panic!("load: {error}"));
        assert_eq!((legacy.id.as_str(), legacy.token.as_str(), legacy.enabled), ("5b0c", "ff00", true));
        fs::write(dir.join(LinkSettings::FILE_NAME), "not json").unwrap_or_else(|error| panic!("write: {error}"));
        assert!(LinkSettings::load_or_create(&dir).is_err(), "a damaged file must not be replaced silently");
        let _ = fs::remove_dir_all(&dir);
    }
}
