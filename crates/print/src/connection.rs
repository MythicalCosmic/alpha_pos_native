//! Where a printer is attached. Stored in settings.json as a tagged object,
//! for example `{"kind": "network", "host": "192.168.1.50", "port": 9100}`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The raw TCP port of network receipt printers (JetDirect / AppSocket).
pub const DEFAULT_PORT: u16 = 9100;
/// The usual serial speed of receipt printers.
pub const DEFAULT_BAUD: u32 = 9600;

/// How bytes reach the printer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Connection {
    /// Raw TCP, port 9100 by default.
    Network {
        host: String,
        #[serde(default = "default_port")]
        port: u16,
    },
    /// A Windows printer queue, sent as RAW data (or XPS_PASS for v4 drivers).
    WindowsRaw { printer: String },
    /// A Windows printer queue, printed as a picture through the printer's
    /// own driver (GDI). Works with any printer that has a Windows driver.
    WindowsDriver { printer: String },
    /// A USB printer without a driver: the Windows device-interface path of a
    /// USB printing device, or `/dev/usb/lpN` on Linux.
    Usb {
        path: String,
        #[serde(default)]
        label: String,
    },
    /// A serial port (`COM3`, `/dev/ttyUSB0`), 8 data bits, no parity, one
    /// stop bit. Bluetooth printers appear as serial ports.
    Serial {
        port: String,
        #[serde(default = "default_baud")]
        baud: u32,
    },
    /// `LPT1` or any writable device or file path.
    Device { path: String },
    /// A virtual printer for testing without hardware: every job writes
    /// `NNNN.png` (what was printed) and `NNNN.bin` (the exact bytes).
    Folder { path: String },
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_baud() -> u32 {
    DEFAULT_BAUD
}

impl Connection {
    /// True when the printer can answer status requests over this link.
    pub fn is_readable(&self) -> bool {
        matches!(self, Connection::Network { .. } | Connection::Serial { .. } | Connection::Usb { .. })
    }

    /// True when the connection goes through a Windows printer queue.
    pub fn is_windows_queue(&self) -> bool {
        matches!(self, Connection::WindowsRaw { .. } | Connection::WindowsDriver { .. })
    }
}

impl fmt::Display for Connection {
    /// A short name for messages and the test page, e.g. "192.168.1.50:9100"
    /// or "USB printer XP-80C".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Connection::Network { host, port } if host.contains(':') => write!(f, "network printer [{host}]:{port}"),
            Connection::Network { host, port } => write!(f, "network printer {host}:{port}"),
            Connection::WindowsRaw { printer } => write!(f, "Windows printer \"{printer}\""),
            Connection::WindowsDriver { printer } => write!(f, "Windows printer \"{printer}\" (driver)"),
            Connection::Usb { label, .. } if !label.is_empty() => write!(f, "USB printer {label}"),
            Connection::Usb { path, .. } => write!(f, "USB printer {path}"),
            Connection::Serial { port, baud } => write!(f, "serial port {port} ({baud} baud)"),
            Connection::Device { path } => write!(f, "device {path}"),
            Connection::Folder { path } => write!(f, "folder {path}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape() {
        let c = Connection::Network { host: "192.168.1.50".into(), port: 9100 };
        assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"kind":"network","host":"192.168.1.50","port":9100}"#);
        let c: Connection = serde_json::from_str(r#"{"kind":"network","host":"10.0.0.7"}"#).unwrap();
        assert_eq!(c, Connection::Network { host: "10.0.0.7".into(), port: 9100 });
        let c: Connection = serde_json::from_str(r#"{"kind":"serial","port":"COM3"}"#).unwrap();
        assert_eq!(c, Connection::Serial { port: "COM3".into(), baud: 9600 });
        let c: Connection = serde_json::from_str(r#"{"kind":"windows_driver","printer":"XP-80C"}"#).unwrap();
        assert_eq!(c, Connection::WindowsDriver { printer: "XP-80C".into() });
        let c: Connection = serde_json::from_str(r#"{"kind":"usb","path":"/dev/usb/lp0"}"#).unwrap();
        assert_eq!(c.to_string(), "USB printer /dev/usb/lp0");
    }
}
