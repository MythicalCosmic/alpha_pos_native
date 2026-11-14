//! The printer: a connection plus a profile. Previews, encodes, prints,
//! opens the cash drawer and reads the paper status.

use std::fmt;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::connection::Connection;
use crate::doc::Doc;
use crate::profile::{Language, Profile};
use crate::raster::{self, Bitmap};
use crate::transport;

/// A printer the app can print to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Printer {
    pub connection: Connection,
    pub profile: Profile,
}

/// How to print one document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Job {
    /// How many times the whole document prints (at least once).
    pub copies: u8,
    /// Cut after each copy (feed only when false).
    pub cut: bool,
    /// Open the cash drawer after the receipt has printed.
    pub open_drawer: bool,
    /// Sound the buzzer when the job ends (also on when the profile says so).
    pub beep: bool,
}

impl Default for Job {
    fn default() -> Job {
        Job { copies: 1, cut: true, open_drawer: false, beep: false }
    }
}

/// What the printer reports about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ready,
    PaperLow,
    PaperOut,
    CoverOpen,
    Offline,
    /// The printer cannot report its status over this connection.
    Unknown,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Ready => "Ready",
            Status::PaperLow => "Paper is running low",
            Status::PaperOut => "Out of paper",
            Status::CoverOpen => "The cover is open",
            Status::Offline => "Offline",
            Status::Unknown => "Status unknown",
        })
    }
}

/// The broad reason a print failed, for showing a translated message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The printer, port or device does not exist (unplugged, renamed, wrong name).
    NotFound,
    /// Nothing answered at that address, or the connection was refused.
    Unreachable,
    /// The printer stopped responding.
    Timeout,
    /// Another program is using the printer or port.
    Busy,
    /// This connection or printer cannot do what was asked.
    Unsupported,
    /// Any other input/output failure.
    Io,
}

/// Why printing failed. `what` names the printer or port in plain words.
#[derive(Debug)]
pub enum PrintError {
    NotFound { what: String },
    Unreachable { what: String, source: io::Error },
    Timeout { what: String },
    Busy { what: String },
    Unsupported { what: String },
    Io { what: String, source: io::Error },
}

impl PrintError {
    /// The broad reason, for a translated message.
    pub fn kind(&self) -> ErrorKind {
        match self {
            PrintError::NotFound { .. } => ErrorKind::NotFound,
            PrintError::Unreachable { .. } => ErrorKind::Unreachable,
            PrintError::Timeout { .. } => ErrorKind::Timeout,
            PrintError::Busy { .. } => ErrorKind::Busy,
            PrintError::Unsupported { .. } => ErrorKind::Unsupported,
            PrintError::Io { .. } => ErrorKind::Io,
        }
    }

    /// Sorts an operating-system error into the right kind.
    pub(crate) fn from_io(what: impl Into<String>, err: io::Error) -> PrintError {
        let what = what.into();
        if let Some(code) = err.raw_os_error()
            && let Some(kind) = os_error_kind(code)
        {
            return PrintError::with_kind(kind, what, err);
        }
        let kind = match err.kind() {
            io::ErrorKind::NotFound => ErrorKind::NotFound,
            io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::NotConnected
            | io::ErrorKind::AddrNotAvailable
            | io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::NetworkDown => ErrorKind::Unreachable,
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ErrorKind::Timeout,
            io::ErrorKind::ResourceBusy => ErrorKind::Busy,
            io::ErrorKind::Unsupported => ErrorKind::Unsupported,
            _ => ErrorKind::Io,
        };
        PrintError::with_kind(kind, what, err)
    }

    fn with_kind(kind: ErrorKind, what: String, source: io::Error) -> PrintError {
        match kind {
            ErrorKind::NotFound => PrintError::NotFound { what },
            ErrorKind::Unreachable => PrintError::Unreachable { what, source },
            ErrorKind::Timeout => PrintError::Timeout { what },
            ErrorKind::Busy => PrintError::Busy { what },
            ErrorKind::Unsupported => PrintError::Unsupported { what },
            ErrorKind::Io => PrintError::Io { what, source },
        }
    }
}

/// Operating-system error codes whose meaning `io::ErrorKind` misses.
fn os_error_kind(code: i32) -> Option<ErrorKind> {
    if cfg!(windows) {
        Some(match code {
            // FILE_NOT_FOUND, PATH_NOT_FOUND, BAD_NETPATH, DEV_NOT_EXIST, BAD_UNIT,
            // DEVICE_NOT_CONNECTED, INVALID_PRINTER_NAME, UNKNOWN_PRINTER_DRIVER, PRINTER_NOT_FOUND
            2 | 3 | 53 | 55 | 20 | 1167 | 1801 | 1797 | 3012 => ErrorKind::NotFound,
            // ACCESS_DENIED (a COM port held by another program), SHARING_VIOLATION, BUSY
            5 | 32 | 170 => ErrorKind::Busy,
            // SEM_TIMEOUT, WAIT_TIMEOUT, TIMEOUT
            121 | 258 | 1460 => ErrorKind::Timeout,
            // NOT_SUPPORTED, INVALID_DATATYPE
            50 | 1804 => ErrorKind::Unsupported,
            // NOT_READY, PRINTER_DELETED, GEN_FAILURE (device unplugged mid-write)
            21 | 1905 | 31 => ErrorKind::NotFound,
            _ => return None,
        })
    } else {
        Some(match code {
            // ENODEV, ENXIO (no such device)
            19 | 6 => ErrorKind::NotFound,
            // EBUSY
            16 => ErrorKind::Busy,
            _ => return None,
        })
    }
}

impl fmt::Display for PrintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrintError::NotFound { what } => {
                write!(f, "{what} was not found. Check that the printer is plugged in and switched on.")
            }
            PrintError::Unreachable { what, source } => write!(f, "Could not connect to {what} ({source})."),
            PrintError::Timeout { what } => write!(f, "{what} did not respond in time."),
            PrintError::Busy { what } => write!(f, "{what} is being used by another program."),
            PrintError::Unsupported { what } => write!(f, "{what}"),
            PrintError::Io { what, source } => write!(f, "Could not print to {what} ({source})."),
        }
    }
}

impl std::error::Error for PrintError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PrintError::Unreachable { source, .. } | PrintError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl Printer {
    pub fn new(connection: Connection, profile: Profile) -> Printer {
        Printer { connection, profile }
    }

    /// Exactly what raster modes print (cuts show as gaps). In text mode it
    /// is a fixed-pitch look-alike of the printer's own font.
    pub fn preview(&self, doc: &Doc) -> Bitmap {
        match self.profile.language {
            Language::EscPosText => crate::encode::text::preview(&self.profile, doc),
            _ => raster::render(doc, &self.profile.render_options()),
        }
    }

    /// The paper as it comes out of the printer for this job: every copy and
    /// part, with a dashed mark where the cutter cuts.
    pub fn preview_job(&self, doc: &Doc, job: &Job) -> Bitmap {
        let parts: Vec<Bitmap> = match self.profile.language {
            Language::EscPosText => crate::encode::text::preview_parts(&self.profile, doc),
            _ => raster::render_parts(doc, &self.profile.render_options()),
        };
        let width = self.profile.render_options().width_dots;
        let mut out = Bitmap::new(width, 0);
        let copies = job.copies.max(1);
        for copy in 0..copies {
            for (i, part) in parts.iter().enumerate() {
                out.append(part);
                let last = copy + 1 == copies && i + 1 == parts.len();
                if !last {
                    out.append(&cut_mark(width));
                }
            }
        }
        out
    }

    /// The complete byte stream for raw connections: initialise (ESC @),
    /// body with cuts, drawer kick, buzzer.
    pub fn encode(&self, doc: &Doc, job: &Job) -> Vec<u8> {
        crate::encode::job(&self.profile, doc, job)
    }

    /// Prints `doc`. Blocks until the data has been handed over, so call it
    /// from a worker thread, and use one thread per printer.
    pub fn print(&self, doc: &Doc, job: &Job) -> Result<(), PrintError> {
        match &self.connection {
            Connection::WindowsDriver { printer } => self.print_driver(printer, doc, job),
            Connection::Folder { path } => {
                let png = self.preview_job(doc, job).to_png();
                transport::write_folder(Path::new(path), &self.encode(doc, job), &png).map(|_| ())
            }
            connection => transport::send(connection, &self.encode(doc, job)),
        }
    }

    #[cfg(windows)]
    fn print_driver(&self, printer: &str, doc: &Doc, job: &Job) -> Result<(), PrintError> {
        let parts = match self.profile.language {
            Language::EscPosText => crate::encode::text::preview_parts(&self.profile, doc),
            _ => raster::render_parts(doc, &self.profile.render_options()),
        };
        let opts = self.profile.render_options();
        crate::windows::gdi::print(printer, &parts, job.copies.max(1), opts.width_dots, opts.dpi)?;
        if job.open_drawer {
            // Drivers cannot open drawers; most queues still pass RAW data through.
            if let Err(e) = crate::windows::spooler::write_raw(printer, &crate::encode::drawer_only(&self.profile)) {
                log::warn!("the receipt printed on {printer}, but the drawer did not open through the Windows queue: {e}");
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn print_driver(&self, printer: &str, _doc: &Doc, _job: &Job) -> Result<(), PrintError> {
        Err(PrintError::Unsupported { what: format!("Windows printer \"{printer}\" can only be used on Windows.") })
    }

    /// Opens the cash drawer wired to the printer. For a Windows queue in
    /// driver mode the kick is sent to the same queue as RAW data, which most
    /// receipt printer drivers pass through.
    pub fn open_drawer(&self) -> Result<(), PrintError> {
        let bytes = crate::encode::drawer_only(&self.profile);
        match &self.connection {
            Connection::Folder { path } => {
                let mut note = Doc::new();
                note.text(format!("Cash drawer opened ({:?} pin)", self.profile.drawer.pin), crate::doc::Style::NORMAL.center());
                let png = raster::render(&note, &self.profile.render_options()).to_png();
                transport::write_folder(Path::new(path), &bytes, &png).map(|_| ())
            }
            connection => transport::send(connection, &bytes),
        }
    }

    /// Asks the printer for its paper and cover status (DLE EOT) over
    /// network, serial and USB links, with short timeouts. Windows queues
    /// report what the spooler knows; everything else is
    /// [`Status::Unknown`]. Do not call it while the same printer prints.
    pub fn status(&self) -> Result<Status, PrintError> {
        match &self.connection {
            connection if connection.is_readable() => {
                if self.profile.language == Language::StarLine {
                    // Star line mode answers with its own status protocol.
                    return Ok(Status::Unknown);
                }
                let mut link = match connection {
                    Connection::Network { host, port } => Box::new(transport::connect(host, *port, STATUS_CONNECT_TIMEOUT)?) as Box<dyn transport::Link>,
                    _ => transport::open(connection)?,
                };
                crate::status::query(link.as_mut(), &connection.to_string())
            }
            #[cfg(windows)]
            Connection::WindowsRaw { printer } | Connection::WindowsDriver { printer } => Ok(crate::windows::spooler::queue_status(printer)),
            Connection::Folder { path } if Path::new(path).is_dir() => Ok(Status::Ready),
            _ => Ok(Status::Unknown),
        }
    }
}

/// Status checks should be quick: a printer that does not accept a
/// connection within this time is reported as unreachable.
const STATUS_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// A dashed line across the paper with white space around it, marking a cut
/// in job previews.
fn cut_mark(width: u32) -> Bitmap {
    let mut mark = Bitmap::new(width, 24);
    let mut x = 0;
    while x < width as i32 {
        mark.fill_rect(x, 11, 6, 2, true);
        x += 12;
    }
    mark
}
