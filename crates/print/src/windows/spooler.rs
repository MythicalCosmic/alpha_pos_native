//! The Windows print spooler: RAW jobs, queue status and the list of
//! installed printers.

use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_DATATYPE};
use windows_sys::Win32::Graphics::Printing::{
    AbortPrinter, ClosePrinter, DOC_INFO_1W, EndDocPrinter, EndPagePrinter, EnumPrintersW, GetDefaultPrinterW, GetPrinterW, OpenPrinterW,
    PRINTER_ATTRIBUTE_WORK_OFFLINE, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_2W, PRINTER_STATUS_DOOR_OPEN,
    PRINTER_STATUS_ERROR, PRINTER_STATUS_NOT_AVAILABLE, PRINTER_STATUS_OFFLINE, PRINTER_STATUS_PAPER_OUT, PRINTER_STATUS_PAUSED, StartDocPrinterW,
    StartPagePrinter, WritePrinter,
};

use super::util::{from_wide, from_wide_ptr, last_error, wide};
use crate::printer::{PrintError, Status};

/// An open printer queue, closed on drop.
struct Queue(PRINTER_HANDLE);

impl Queue {
    fn open(name: &str) -> io::Result<Queue> {
        let name = wide(name);
        let mut handle = PRINTER_HANDLE::default();
        // SAFETY: name is NUL-terminated; handle is a valid out pointer; no defaults.
        if unsafe { OpenPrinterW(name.as_ptr(), &mut handle, null()) } == 0 {
            return Err(last_error());
        }
        Ok(Queue(handle))
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenPrinterW and is closed once.
        unsafe { ClosePrinter(self.0) };
    }
}

/// Sends `data` to a printer queue as one RAW job (or XPS_PASS on v4
/// drivers, which reject RAW).
pub(crate) fn write_raw(printer: &str, data: &[u8]) -> Result<(), PrintError> {
    let what = format!("Windows printer \"{printer}\"");
    let queue = Queue::open(printer).map_err(|e| PrintError::from_io(&what, e))?;
    let mut doc_name = wide("Alpha POS");
    let mut started = 0;
    for datatype in ["RAW", "XPS_PASS"] {
        let mut datatype = wide(datatype);
        let info = DOC_INFO_1W { pDocName: doc_name.as_mut_ptr(), pOutputFile: null_mut(), pDatatype: datatype.as_mut_ptr() };
        // SAFETY: the queue is open and `info` points to live NUL-terminated strings.
        started = unsafe { StartDocPrinterW(queue.0, 1, &info) };
        if started != 0 {
            break;
        }
        let err = last_error();
        if err.raw_os_error() != Some(ERROR_INVALID_DATATYPE as i32) {
            return Err(PrintError::from_io(&what, err));
        }
    }
    if started == 0 {
        return Err(PrintError::Unsupported { what: format!("{what} does not accept raw printer data.") });
    }
    // SAFETY: a document was started on the open queue.
    let result = if unsafe { StartPagePrinter(queue.0) } == 0 {
        Err(last_error())
    } else {
        let written = write_all(&queue, data);
        // SAFETY: a page was started above.
        unsafe { EndPagePrinter(queue.0) };
        written
    };
    match result {
        Ok(()) => {
            // SAFETY: ends the document started above.
            if unsafe { EndDocPrinter(queue.0) } == 0 {
                return Err(PrintError::from_io(&what, last_error()));
            }
            Ok(())
        }
        Err(err) => {
            // SAFETY: drops the half-written job instead of printing garbage.
            unsafe { AbortPrinter(queue.0) };
            Err(PrintError::from_io(&what, err))
        }
    }
}

fn write_all(queue: &Queue, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let chunk = data.len().min(1 << 20) as u32;
        let mut written = 0u32;
        // SAFETY: data holds at least `chunk` bytes; written is a valid out pointer.
        if unsafe { WritePrinter(queue.0, data.as_ptr().cast(), chunk, &mut written) } == 0 {
            return Err(last_error());
        }
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "the spooler accepted no data"));
        }
        data = &data[written as usize..];
    }
    Ok(())
}

/// Calls a "fill this buffer" API twice: once for the size, once for the data.
/// The buffer is 8-byte aligned so it can hold Windows structs.
fn fill_buffer(mut call: impl FnMut(*mut u8, u32, &mut u32) -> bool) -> Option<Vec<u64>> {
    let mut needed = 0u32;
    if call(null_mut(), 0, &mut needed) {
        return Some(Vec::new());
    }
    let err = last_error();
    if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || needed == 0 {
        return None;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let size = (buf.len() * 8) as u32;
    call(buf.as_mut_ptr().cast(), size, &mut needed).then_some(buf)
}

/// What the spooler knows about a queue: offline, paused, out of paper or
/// door open; [`Status::Unknown`] otherwise (drivers rarely report more).
pub(crate) fn queue_status(printer: &str) -> Status {
    let Ok(queue) = Queue::open(printer) else { return Status::Unknown };
    let Some(buf) = fill_buffer(|ptr, size, needed| {
        // SAFETY: ptr/size describe a writable buffer (or null/0 for the size query).
        unsafe { GetPrinterW(queue.0, 2, ptr, size, needed) != 0 }
    }) else {
        return Status::Unknown;
    };
    if buf.len() * 8 < std::mem::size_of::<PRINTER_INFO_2W>() {
        return Status::Unknown;
    }
    // SAFETY: GetPrinterW level 2 filled the aligned buffer with a PRINTER_INFO_2W.
    let info = unsafe { &*(buf.as_ptr() as *const PRINTER_INFO_2W) };
    let status = info.Status;
    if status & PRINTER_STATUS_DOOR_OPEN != 0 {
        Status::CoverOpen
    } else if status & PRINTER_STATUS_PAPER_OUT != 0 {
        Status::PaperOut
    } else if status & (PRINTER_STATUS_OFFLINE | PRINTER_STATUS_PAUSED | PRINTER_STATUS_NOT_AVAILABLE | PRINTER_STATUS_ERROR) != 0
        || info.Attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0
    {
        Status::Offline
    } else {
        Status::Unknown
    }
}

/// An installed printer queue.
pub(crate) struct QueueInfo {
    pub name: String,
    pub port: String,
    pub driver: String,
}

/// Local printers and printer connections (shared printers), level 2.
pub(crate) fn list() -> Vec<QueueInfo> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let mut count = 0u32;
    let Some(buf) = fill_buffer(|ptr, size, needed| {
        // SAFETY: ptr/size describe a writable buffer (or null/0 for the size query).
        unsafe { EnumPrintersW(flags, null(), 2, ptr, size, needed, &mut count) != 0 }
    }) else {
        return Vec::new();
    };
    let available = buf.len() * 8 / std::mem::size_of::<PRINTER_INFO_2W>();
    let infos = buf.as_ptr() as *const PRINTER_INFO_2W;
    (0..(count as usize).min(available))
        .map(|i| {
            // SAFETY: EnumPrintersW wrote `count` PRINTER_INFO_2W records at the
            // start of the buffer; their strings live in the same buffer.
            let info = unsafe { &*infos.add(i) };
            // SAFETY: the string pointers are null or NUL-terminated.
            unsafe { QueueInfo { name: from_wide_ptr(info.pPrinterName), port: from_wide_ptr(info.pPortName), driver: from_wide_ptr(info.pDriverName) } }
        })
        .filter(|q| !q.name.is_empty())
        .collect()
}

/// The name of the Windows default printer.
pub(crate) fn default_printer() -> Option<String> {
    let mut len = 0u32;
    // SAFETY: a null buffer asks for the needed length.
    unsafe { GetDefaultPrinterW(null_mut(), &mut len) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: buf holds `len` UTF-16 units.
    if unsafe { GetDefaultPrinterW(buf.as_mut_ptr(), &mut len) } == 0 {
        return None;
    }
    Some(from_wide(&buf)).filter(|s| !s.is_empty())
}
