//! Unix serial ports and printer devices (`/dev/usb/lp0`, `/dev/ttyUSB0`,
//! `/dev/rfcomm0`): non-blocking file descriptors with `poll()` timeouts and
//! termios for serial line settings.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use crate::transport::{Link, WRITE_TIMEOUT};

/// An open device.
pub(crate) struct Port {
    file: File,
    readable: bool,
}

impl Port {
    /// Opens a device for reading and writing, or writing only when the
    /// device refuses reads.
    pub(crate) fn open(path: &str) -> io::Result<Port> {
        let flags = libc::O_NONBLOCK | libc::O_NOCTTY;
        match OpenOptions::new().read(true).write(true).custom_flags(flags).open(path) {
            Ok(file) => Ok(Port { file, readable: true }),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied || err.raw_os_error() == Some(libc::EINVAL) => {
                let file = OpenOptions::new().write(true).custom_flags(flags).open(path)?;
                Ok(Port { file, readable: false })
            }
            Err(err) => Err(err),
        }
    }

    /// Sets raw 8N1 at `baud`, no flow control, ignoring modem lines.
    pub(crate) fn configure_serial(&self, baud: u32) -> io::Result<()> {
        let speed = speed(baud).ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, format!("{baud} baud is not a standard serial speed")))?;
        let fd = self.file.as_raw_fd();
        // SAFETY: termios is plain old data; tcgetattr fills it in for an open fd.
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: fd is a valid open descriptor owned by self.file.
        if unsafe { libc::tcgetattr(fd, &mut tio) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: tio was initialised by tcgetattr above.
        unsafe { libc::cfmakeraw(&mut tio) };
        tio.c_cflag &= !(libc::PARENB | libc::CSTOPB | libc::CSIZE);
        tio.c_cflag |= libc::CS8 | libc::CLOCAL | libc::CREAD;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            tio.c_cflag &= !libc::CRTSCTS;
        }
        tio.c_iflag &= !(libc::IXON | libc::IXOFF | libc::IXANY);
        // SAFETY: tio is valid; speed is one of the B* constants.
        let set = unsafe { libc::cfsetispeed(&mut tio, speed) == 0 && libc::cfsetospeed(&mut tio, speed) == 0 };
        // SAFETY: fd is open and tio is fully initialised.
        if !set || unsafe { libc::tcsetattr(fd, libc::TCSANOW, &tio) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Waits until the device is ready for `events`; false on timeout.
    fn wait(&self, events: libc::c_short, timeout: Duration) -> io::Result<bool> {
        let mut fds = libc::pollfd { fd: self.file.as_raw_fd(), events, revents: 0 };
        let ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
        loop {
            // SAFETY: fds points to one valid pollfd for the duration of the call.
            let n = unsafe { libc::poll(&mut fds, 1, ms) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n > 0 && fds.revents & (libc::POLLERR | libc::POLLNVAL) != 0 {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the device reported an error"));
            }
            return Ok(n > 0);
        }
    }
}

impl Link for Port {
    fn send(&mut self, mut data: &[u8]) -> io::Result<()> {
        let mut deadline = Instant::now() + WRITE_TIMEOUT;
        while !data.is_empty() {
            match self.file.write(data) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "the device accepted no data")),
                Ok(n) => {
                    data = &data[n..];
                    // Progress: the printer is alive, give the rest full time.
                    deadline = Instant::now() + WRITE_TIMEOUT;
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() || !self.wait(libc::POLLOUT, left)? {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "the printer stopped taking data"));
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }

    fn read_byte(&mut self, timeout: Duration) -> io::Result<Option<u8>> {
        if !self.readable || !self.wait(libc::POLLIN, timeout)? {
            return Ok(None);
        }
        let mut byte = [0u8; 1];
        match self.file.read(&mut byte) {
            Ok(1) => Ok(Some(byte[0])),
            Ok(_) => Ok(None),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(err),
        }
    }
}

/// The termios constant for a baud rate.
fn speed(baud: u32) -> Option<libc::speed_t> {
    Some(match baud {
        1200 => libc::B1200,
        2400 => libc::B2400,
        4800 => libc::B4800,
        9600 => libc::B9600,
        19200 => libc::B19200,
        38400 => libc::B38400,
        57600 => libc::B57600,
        115200 => libc::B115200,
        230400 => libc::B230400,
        #[cfg(any(target_os = "linux", target_os = "android"))]
        460800 => libc::B460800,
        #[cfg(any(target_os = "linux", target_os = "android"))]
        921600 => libc::B921600,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_speeds() {
        assert!(speed(9600).is_some() && speed(115200).is_some());
        assert!(speed(12345).is_none());
    }

    #[test]
    fn fifo_round_trip() {
        // A named pipe stands in for a device: what we send can be read back.
        let dir = std::env::temp_dir().join(format!("alpha-pos-print-fifo-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("lp");
        let _ = std::fs::remove_file(&path);
        let c_path = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: c_path is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let mut port = Port::open(path.to_str().unwrap()).unwrap();
        port.send(b"\x1b@hello").unwrap();
        let mut read = Vec::new();
        while let Some(b) = port.read_byte(Duration::from_millis(50)).unwrap() {
            read.push(b);
        }
        assert_eq!(read, b"\x1b@hello");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
