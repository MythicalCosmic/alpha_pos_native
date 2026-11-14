//! Moving bytes to printers: raw TCP, serial ports, USB and other devices,
//! Windows printer queues, and the test folder.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::connection::Connection;
use crate::printer::PrintError;

/// How long to wait for a network printer to accept a connection.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a printer may go without taking any data before we give up.
pub(crate) const WRITE_TIMEOUT: Duration = Duration::from_secs(20);

/// A two-way byte link to a printer.
pub(crate) trait Link {
    /// Sends all of `data`.
    fn send(&mut self, data: &[u8]) -> io::Result<()>;
    /// Reads one byte, or `None` when nothing arrives within `timeout` (or
    /// the link cannot be read at all).
    fn read_byte(&mut self, timeout: Duration) -> io::Result<Option<u8>>;
}

impl Link for TcpStream {
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        self.set_write_timeout(Some(WRITE_TIMEOUT))?;
        self.write_all(data)?;
        self.flush()
    }

    fn read_byte(&mut self, timeout: Duration) -> io::Result<Option<u8>> {
        self.set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        let mut byte = [0u8; 1];
        match self.read(&mut byte) {
            Ok(1) => Ok(Some(byte[0])),
            Ok(_) => Ok(None),
            Err(err) if matches!(err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Ok(None),
            Err(err) => Err(err),
        }
    }
}

/// A plain file standing in for a printer (write only).
struct FileLink(File);

impl Link for FileLink {
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        self.0.write_all(data)?;
        self.0.flush()
    }

    fn read_byte(&mut self, _timeout: Duration) -> io::Result<Option<u8>> {
        Ok(None)
    }
}

/// Opens a byte link for stream-like connections (network, serial, USB,
/// device). Windows queues and folders are not streams.
pub(crate) fn open(connection: &Connection) -> Result<Box<dyn Link>, PrintError> {
    let what = connection.to_string();
    match connection {
        Connection::Network { host, port } => Ok(Box::new(connect(host, *port, CONNECT_TIMEOUT)?)),
        Connection::Serial { port, baud } => open_serial(port, *baud).map_err(|e| PrintError::from_io(what, e)),
        Connection::Usb { path, .. } => open_usb(path).map_err(|e| PrintError::from_io(what, e)),
        Connection::Device { path } => open_device(path).map_err(|e| PrintError::from_io(what, e)),
        Connection::WindowsRaw { .. } | Connection::WindowsDriver { .. } | Connection::Folder { .. } => {
            Err(PrintError::Unsupported { what: format!("The {what} is not a byte stream.") })
        }
    }
}

/// Sends a complete job's bytes. For a Windows queue in driver mode the
/// bytes go to the same queue as RAW data (used for drawer kicks).
pub(crate) fn send(connection: &Connection, data: &[u8]) -> Result<(), PrintError> {
    let what = connection.to_string();
    match connection {
        Connection::Network { host, port } => send_tcp(host, *port, data, &what),
        Connection::WindowsRaw { printer } | Connection::WindowsDriver { printer } => send_queue(printer, data),
        Connection::Folder { path } => write_folder(Path::new(path), data, &[]).map(|_| ()),
        _ => {
            let mut link = open(connection)?;
            link.send(data).map_err(|e| PrintError::from_io(what, e))
        }
    }
}

#[cfg(windows)]
fn send_queue(printer: &str, data: &[u8]) -> Result<(), PrintError> {
    crate::windows::spooler::write_raw(printer, data)
}

#[cfg(not(windows))]
fn send_queue(printer: &str, _data: &[u8]) -> Result<(), PrintError> {
    Err(PrintError::Unsupported { what: format!("Windows printer \"{printer}\" can only be used on Windows.") })
}

#[cfg(unix)]
fn open_serial(port: &str, baud: u32) -> io::Result<Box<dyn Link>> {
    let device = crate::unix::Port::open(port)?;
    device.configure_serial(baud)?;
    Ok(Box::new(device))
}

#[cfg(unix)]
fn open_usb(path: &str) -> io::Result<Box<dyn Link>> {
    Ok(Box::new(crate::unix::Port::open(path)?))
}

#[cfg(unix)]
fn open_device(path: &str) -> io::Result<Box<dyn Link>> {
    let p = Path::new(path);
    let is_device_path = path.starts_with("/dev/");
    if p.is_file() || (!p.exists() && !is_device_path) {
        let file = OpenOptions::new().append(true).create(true).open(p)?;
        return Ok(Box::new(FileLink(file)));
    }
    Ok(Box::new(crate::unix::Port::open(path)?))
}

#[cfg(windows)]
fn open_serial(port: &str, baud: u32) -> io::Result<Box<dyn Link>> {
    Ok(Box::new(crate::windows::port::Port::open_serial(port, baud)?))
}

#[cfg(windows)]
fn open_usb(path: &str) -> io::Result<Box<dyn Link>> {
    Ok(Box::new(crate::windows::port::Port::open(path)?))
}

#[cfg(windows)]
fn open_device(path: &str) -> io::Result<Box<dyn Link>> {
    let upper = path.trim().to_ascii_uppercase();
    let is_port = (upper.starts_with("LPT") || upper.starts_with("COM") || upper == "PRN") || path.starts_with(r"\\.\");
    let p = Path::new(path);
    if !is_port && (p.is_file() || !p.exists()) {
        let file = OpenOptions::new().append(true).create(true).open(p)?;
        return Ok(Box::new(FileLink(file)));
    }
    Ok(Box::new(crate::windows::port::Port::open(path)?))
}

#[cfg(not(any(unix, windows)))]
fn open_serial(_port: &str, _baud: u32) -> io::Result<Box<dyn Link>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "serial ports are not supported on this system"))
}

#[cfg(not(any(unix, windows)))]
fn open_usb(_path: &str) -> io::Result<Box<dyn Link>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "USB printers are not supported on this system"))
}

#[cfg(not(any(unix, windows)))]
fn open_device(path: &str) -> io::Result<Box<dyn Link>> {
    Ok(Box::new(FileLink(OpenOptions::new().append(true).create(true).open(path)?)))
}

/// Connects to a network printer, trying every address the host name has.
pub(crate) fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, PrintError> {
    let what = Connection::Network { host: host.to_string(), port }.to_string();
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = match (host, port).to_socket_addrs() {
        Ok(addrs) => addrs.collect(),
        Err(_) => return Err(PrintError::NotFound { what }),
    };
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the host name has no address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(err) => last = err,
        }
    }
    Err(PrintError::from_io(what, last))
}

/// Sends a job over raw TCP and closes the connection gracefully: our side
/// is shut down first and anything the printer says (automatic status
/// bytes) is read, so closing never resets the connection before the
/// printer has received everything.
fn send_tcp(host: &str, port: u16, data: &[u8], what: &str) -> Result<(), PrintError> {
    let mut stream = connect(host, port, CONNECT_TIMEOUT)?;
    stream.send(data).map_err(|e| PrintError::from_io(what, e))?;
    let _ = stream.shutdown(Shutdown::Write);
    let deadline = Instant::now() + Duration::from_millis(1500);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut buf = [0u8; 256];
    while Instant::now() < deadline {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    Ok(())
}

/// Writes one job into a test folder as `NNNN.bin` (the exact bytes) and
/// `NNNN.png` (what was printed; skipped when `png` is empty). Returns the
/// path without extension.
pub(crate) fn write_folder(dir: &Path, bin: &[u8], png: &[u8]) -> Result<PathBuf, PrintError> {
    let what = format!("folder {}", dir.display());
    std::fs::create_dir_all(dir).map_err(|e| PrintError::from_io(&what, e))?;
    let mut number = next_number(dir);
    for _ in 0..1000 {
        let stem = dir.join(format!("{number:04}"));
        // Claiming the .bin name with create_new keeps parallel jobs apart.
        match OpenOptions::new().write(true).create_new(true).open(stem.with_extension("bin")) {
            Ok(mut file) => {
                file.write_all(bin).map_err(|e| PrintError::from_io(&what, e))?;
                if !png.is_empty() {
                    std::fs::write(stem.with_extension("png"), png).map_err(|e| PrintError::from_io(&what, e))?;
                }
                return Ok(stem);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(err) => return Err(PrintError::from_io(&what, err)),
        }
    }
    Err(PrintError::Busy { what })
}

/// One more than the highest `NNNN.bin` / `NNNN.png` in the folder.
fn next_number(dir: &Path) -> u32 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 1 };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".bin").or_else(|| name.strip_suffix(".png"))?;
            stem.parse::<u32>().ok()
        })
        .max()
        .map_or(1, |n| n.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    /// A fake network printer: accepts one connection, answers status
    /// requests like an idle Epson printer, and returns everything it got.
    fn fake_printer() -> (u16, thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (mut socket, _) = listener.accept().expect("accept");
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        got.extend_from_slice(&buf[..n]);
                        // Answer DLE EOT n with "all fine" (0x12) for each request.
                        let requests = buf[..n].windows(2).filter(|w| *w == [0x10, 0x04]).count();
                        for _ in 0..requests {
                            let _ = socket.write_all(&[0x12]);
                        }
                    }
                }
            }
            got
        });
        (port, handle)
    }

    #[test]
    fn network_send_delivers_every_byte() {
        let (port, handle) = fake_printer();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let connection = Connection::Network { host: "127.0.0.1".into(), port };
        send(&connection, &data).expect("send");
        assert_eq!(handle.join().expect("join"), data);
    }

    #[test]
    fn network_status_round_trip() {
        let (port, handle) = fake_printer();
        let mut stream = connect("127.0.0.1", port, CONNECT_TIMEOUT).expect("connect");
        let status = crate::status::query(&mut stream, "test").expect("status");
        assert_eq!(status, crate::printer::Status::Ready);
        drop(stream);
        assert_eq!(handle.join().expect("join"), vec![0x10, 0x04, 1, 0x10, 0x04, 2, 0x10, 0x04, 4]);
    }

    #[test]
    fn unreachable_printer_is_reported() {
        // Bind and drop to get a port nobody listens on.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let err = send(&Connection::Network { host: "127.0.0.1".into(), port }, b"x").unwrap_err();
        assert_eq!(err.kind(), crate::printer::ErrorKind::Unreachable);
        let err = connect("no-such-printer.invalid", 9100, CONNECT_TIMEOUT).unwrap_err();
        assert_eq!(err.kind(), crate::printer::ErrorKind::NotFound);
    }

    #[test]
    fn folder_numbers_jobs() {
        let dir = std::env::temp_dir().join(format!("alpha-pos-print-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = write_folder(&dir, b"one", b"png1").unwrap();
        let second = write_folder(&dir, b"two", b"").unwrap();
        assert_eq!(first.file_name().unwrap(), "0001");
        assert_eq!(second.file_name().unwrap(), "0002");
        assert_eq!(std::fs::read(dir.join("0001.bin")).unwrap(), b"one");
        assert_eq!(std::fs::read(dir.join("0001.png")).unwrap(), b"png1");
        assert!(!dir.join("0002.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn device_path_can_be_a_file() {
        let path = std::env::temp_dir().join(format!("alpha-pos-print-device-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let connection = Connection::Device { path: path.to_string_lossy().into_owned() };
        send(&connection, b"abc").unwrap();
        send(&connection, b"def").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abcdef");
        let _ = std::fs::remove_file(&path);
        let missing = Connection::Usb { path: "/dev/usb/lp97".into(), label: String::new() };
        assert_eq!(send(&missing, b"x").unwrap_err().kind(), crate::printer::ErrorKind::NotFound);
    }
}
