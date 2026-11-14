//! Devices opened directly: USB printing devices (no driver needed), COM
//! ports (including Bluetooth ones) and LPT ports. Overlapped I/O gives every
//! read and write a real timeout.

use std::io;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Devices::Communication::{
    COMMTIMEOUTS, DCB, GetCommState, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR, PURGE_TXCLEAR, PurgeComm, SetCommState, SetCommTimeouts,
};
use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

use super::util::{Handle, last_error, wide};
use crate::transport::{Link, WRITE_TIMEOUT};

/// Bytes per write call.
const CHUNK: usize = 16 * 1024;

/// An open device with an event for overlapped I/O.
pub(crate) struct Port {
    handle: Handle,
    event: Handle,
}

impl Port {
    /// Opens a USB device-interface path, `COM3`, `LPT1` or `\\.\…` path.
    pub(crate) fn open(path: &str) -> io::Result<Port> {
        let name = device_name(path);
        let wide_name = wide(&name);
        // SAFETY: the name is NUL-terminated; no security attributes or template.
        let raw = unsafe {
            CreateFileW(
                wide_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        let handle = Handle::checked(raw)?;
        // SAFETY: a manual-reset, initially non-signalled, unnamed event.
        let event = Handle::checked(unsafe { CreateEventW(null(), 1, 0, null()) })?;
        Ok(Port { handle, event })
    }

    /// Opens a COM port at `baud`, 8 data bits, no parity, one stop bit, no
    /// flow control (DTR and RTS held on, which some printers need).
    pub(crate) fn open_serial(port: &str, baud: u32) -> io::Result<Port> {
        let opened = Port::open(port)?;
        // SAFETY: DCB is plain old data; GetCommState fills it in.
        let mut dcb: DCB = unsafe { std::mem::zeroed() };
        dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
        // SAFETY: the handle is an open COM port and dcb is a valid out pointer.
        if unsafe { GetCommState(opened.handle.0, &mut dcb) } == 0 {
            return Err(last_error());
        }
        dcb.BaudRate = baud;
        dcb.ByteSize = 8;
        dcb.Parity = NOPARITY;
        dcb.StopBits = ONESTOPBIT;
        // Bit fields: fBinary (bit 0), fDtrControl = enable (bits 4-5 = 1),
        // fRtsControl = enable (bits 12-13 = 1); parity checks, CTS/DSR
        // and XON/XOFF flow control all off.
        dcb._bitfield = 1 | (1 << 4) | (1 << 12);
        // SAFETY: the handle is an open COM port and dcb is fully initialised.
        if unsafe { SetCommState(opened.handle.0, &dcb) } == 0 {
            return Err(last_error());
        }
        // Reads return as soon as a byte arrives (or after 1 s); writes are
        // limited by our own waits.
        let timeouts = COMMTIMEOUTS {
            ReadIntervalTimeout: u32::MAX,
            ReadTotalTimeoutMultiplier: u32::MAX,
            ReadTotalTimeoutConstant: 1000,
            WriteTotalTimeoutMultiplier: 0,
            WriteTotalTimeoutConstant: 0,
        };
        // SAFETY: the handle is an open COM port.
        unsafe {
            SetCommTimeouts(opened.handle.0, &timeouts);
            PurgeComm(opened.handle.0, PURGE_RXCLEAR | PURGE_TXCLEAR);
        }
        Ok(opened)
    }

    /// Waits for an overlapped operation; cancels it on timeout. Always
    /// returns after the operation is finished with `overlapped`.
    fn finish(&self, overlapped: &mut OVERLAPPED, timeout: Duration) -> io::Result<u32> {
        let ms = timeout.as_millis().min(u32::MAX as u128 - 1) as u32;
        // SAFETY: the event is valid for the life of self.
        let waited = unsafe { WaitForSingleObject(self.event.0, ms) };
        let mut transferred = 0u32;
        if waited != WAIT_OBJECT_0 {
            // SAFETY: cancel our own pending operation, then wait for the
            // cancellation so `overlapped` is no longer used by the system.
            unsafe {
                CancelIoEx(self.handle.0, overlapped);
                GetOverlappedResult(self.handle.0, overlapped, &mut transferred, 1);
            }
            return Err(if waited == WAIT_TIMEOUT { io::Error::new(io::ErrorKind::TimedOut, "the printer did not respond in time") } else { last_error() });
        }
        // SAFETY: the operation has completed.
        if unsafe { GetOverlappedResult(self.handle.0, overlapped, &mut transferred, 0) } == 0 {
            return Err(last_error());
        }
        Ok(transferred)
    }

    fn fresh_overlapped(&self) -> OVERLAPPED {
        // SAFETY: the event is valid; OVERLAPPED is plain old data.
        unsafe { ResetEvent(self.event.0) };
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = self.event.0;
        overlapped
    }

    /// The IEEE 1284 device id of a USB printing device
    /// (IOCTL_USBPRINT_GET_1284_ID), e.g. `MFG:Xprinter;MDL:XP-80C;CMD:ESC/POS;`.
    pub(crate) fn device_id(&self) -> Option<String> {
        const IOCTL_USBPRINT_GET_1284_ID: u32 = 0x0022_0034;
        let mut buf = vec![0u8; 1024];
        let mut overlapped = self.fresh_overlapped();
        let mut returned = 0u32;
        // SAFETY: buf is writable for its length; overlapped stays alive until finish().
        let ok = unsafe {
            DeviceIoControl(self.handle.0, IOCTL_USBPRINT_GET_1284_ID, null(), 0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut returned, &mut overlapped)
        };
        if ok == 0 && last_error().raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return None;
        }
        let returned = self.finish(&mut overlapped, Duration::from_millis(1000)).ok()? as usize;
        // The id starts with its length as a big-endian 16-bit number.
        let len = (u16::from_be_bytes([*buf.first()?, *buf.get(1)?]) as usize).min(returned);
        let text = String::from_utf8_lossy(buf.get(2..len.max(2))?).trim().to_string();
        Some(text).filter(|t| !t.is_empty())
    }
}

impl Link for Port {
    fn send(&mut self, data: &[u8]) -> io::Result<()> {
        let mut deadline = Instant::now() + WRITE_TIMEOUT;
        let mut rest = data;
        while !rest.is_empty() {
            let chunk = &rest[..rest.len().min(CHUNK)];
            let mut overlapped = self.fresh_overlapped();
            // SAFETY: chunk and overlapped stay alive until finish() returns.
            let ok = unsafe { WriteFile(self.handle.0, chunk.as_ptr(), chunk.len() as u32, null_mut(), &mut overlapped) };
            if ok == 0 && last_error().raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(last_error());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let written = self.finish(&mut overlapped, left.max(Duration::from_millis(1)))? as usize;
            if written == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "the printer accepted no data"));
            }
            rest = &rest[written.min(rest.len())..];
            deadline = Instant::now() + WRITE_TIMEOUT;
        }
        Ok(())
    }

    fn read_byte(&mut self, timeout: Duration) -> io::Result<Option<u8>> {
        let mut byte = [0u8; 1];
        let mut overlapped = self.fresh_overlapped();
        // SAFETY: byte and overlapped stay alive until finish() returns.
        let ok = unsafe { ReadFile(self.handle.0, byte.as_mut_ptr(), 1, null_mut(), &mut overlapped) };
        if ok == 0 && last_error().raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            // Many USB printers cannot be read at all: that is "no answer".
            return Ok(None);
        }
        match self.finish(&mut overlapped, timeout) {
            Ok(1) => Ok(Some(byte[0])),
            Ok(_) => Ok(None),
            Err(err) if err.kind() == io::ErrorKind::TimedOut => Ok(None),
            Err(err) => Err(err),
        }
    }
}

/// `COM3` → `\\.\COM3` (needed from COM10 up), `LPT1` → `\\.\LPT1`; other
/// paths are used as given.
fn device_name(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(':');
    let upper = trimmed.to_ascii_uppercase();
    let is_port =
        ["COM", "LPT"].iter().any(|p| upper.strip_prefix(p).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))) || upper == "PRN";
    if is_port { format!(r"\\.\{trimmed}") } else { trimmed.to_string() }
}
