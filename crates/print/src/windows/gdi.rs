//! Printing through the printer's own Windows driver (GDI): the rendered
//! receipt is drawn as a picture, so any printer with a Windows driver works,
//! office printers included.

use std::ptr::null;

use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACKONWHITE, CreateDCW, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, RGBQUAD,
    SRCCOPY, SetStretchBltMode, StretchDIBits, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};

use super::util::{last_error, wide};
use crate::printer::PrintError;
use crate::raster::Bitmap;

/// A printer device context, deleted on drop.
struct Dc(HDC);

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: the DC came from CreateDCW and is deleted once.
        unsafe { DeleteDC(self.0) };
    }
}

/// A 1-bit DIB header with its two-colour palette: index 0 white, 1 black.
#[repr(C)]
struct MonoInfo {
    header: BITMAPINFOHEADER,
    colors: [RGBQUAD; 2],
}

/// Prints the parts of a receipt through the driver of `printer`. Each part
/// starts a new page (receipt drivers usually cut there); long parts are
/// split into pages of the driver's page height. The picture is scaled to its
/// physical width (`width_dots` at `dpi`), never wider than the printable area.
pub(crate) fn print(printer: &str, parts: &[Bitmap], copies: u8, width_dots: u32, dpi: u32) -> Result<(), PrintError> {
    let what = format!("Windows printer \"{printer}\"");
    if parts.iter().all(|p| p.height == 0) {
        return Ok(());
    }
    let driver = wide("WINSPOOL");
    let device = wide(printer);
    // SAFETY: both strings are NUL-terminated; no port or DEVMODE.
    let hdc = unsafe { CreateDCW(driver.as_ptr(), device.as_ptr(), null(), null()) };
    if hdc.is_null() {
        let err = last_error();
        return Err(if err.raw_os_error() == Some(0) { PrintError::NotFound { what } } else { PrintError::from_io(&what, err) });
    }
    let dc = Dc(hdc);
    // SAFETY: dc is a valid printer DC for all queries below.
    let (horz, vert, dpi_x, dpi_y) = unsafe {
        (
            GetDeviceCaps(dc.0, HORZRES as i32),
            GetDeviceCaps(dc.0, VERTRES as i32),
            GetDeviceCaps(dc.0, LOGPIXELSX as i32),
            GetDeviceCaps(dc.0, LOGPIXELSY as i32),
        )
    };
    if horz <= 0 || vert <= 0 || dpi_x <= 0 || dpi_y <= 0 {
        return Err(PrintError::Unsupported { what: format!("{what} reports no printable area.") });
    }
    let source_width = parts.iter().map(|p| p.width).max().unwrap_or(width_dots).max(1);
    let physical = (width_dots as f64 / dpi.max(1) as f64 * dpi_x as f64).round() as i32;
    let dest_width = physical.clamp(1, horz);
    let scale_x = dest_width as f64 / source_width as f64;
    let scale_y = scale_x * dpi_y as f64 / dpi_x as f64;
    let rows_per_page = ((vert as f64 / scale_y).floor() as u32).max(1);

    let doc_name = wide("Alpha POS receipt");
    let info = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: doc_name.as_ptr(), lpszOutput: null(), lpszDatatype: null(), fwType: 0 };
    // SAFETY: dc is valid; info points to live data.
    if unsafe { StartDocW(dc.0, &info) } <= 0 {
        return Err(PrintError::from_io(&what, last_error()));
    }
    // Keep black dots when the picture is shrunk.
    // SAFETY: dc is valid.
    unsafe { SetStretchBltMode(dc.0, BLACKONWHITE) };
    let result = (|| {
        for _ in 0..copies.max(1) {
            for part in parts.iter().filter(|p| p.height > 0) {
                let mut top = 0;
                while top < part.height {
                    let rows = rows_per_page.min(part.height - top);
                    page(&dc, part, top, rows, scale_x, scale_y)?;
                    top += rows;
                }
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            // SAFETY: ends the document started above.
            if unsafe { EndDoc(dc.0) } <= 0 {
                return Err(PrintError::from_io(&what, last_error()));
            }
            Ok(())
        }
        Err(err) => {
            // SAFETY: cancels the document started above.
            unsafe { AbortDoc(dc.0) };
            Err(PrintError::from_io(&what, err))
        }
    }
}

/// Prints rows `top..top + rows` of `bitmap` on a page of its own.
fn page(dc: &Dc, bitmap: &Bitmap, top: u32, rows: u32, scale_x: f64, scale_y: f64) -> std::io::Result<()> {
    let width = bitmap.width;
    // DIB rows are padded to whole 32-bit words.
    let dib_stride = width.div_ceil(32) as usize * 4;
    let mut bits = vec![0u8; dib_stride * rows as usize];
    for y in 0..rows {
        let row = bitmap.row(top + y);
        let start = y as usize * dib_stride;
        bits[start..start + row.len()].copy_from_slice(row);
    }
    let info = MonoInfo {
        header: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative height: rows run top to bottom.
            biHeight: -(rows as i32),
            biPlanes: 1,
            biBitCount: 1,
            biCompression: BI_RGB,
            biSizeImage: bits.len() as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 2,
            biClrImportant: 2,
        },
        colors: [RGBQUAD { rgbBlue: 255, rgbGreen: 255, rgbRed: 255, rgbReserved: 0 }, RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
    };
    let dest_w = (width as f64 * scale_x).round().max(1.0) as i32;
    let dest_h = (rows as f64 * scale_y).round().max(1.0) as i32;
    // SAFETY: dc is valid and a document is open.
    if unsafe { StartPage(dc.0) } <= 0 {
        return Err(last_error());
    }
    // SAFETY: `bits` holds `rows` DWORD-aligned rows described by `info`,
    // whose palette directly follows the header as BITMAPINFO expects.
    let drawn = unsafe {
        StretchDIBits(
            dc.0,
            0,
            0,
            dest_w,
            dest_h,
            0,
            0,
            width as i32,
            rows as i32,
            bits.as_ptr().cast(),
            (&info as *const MonoInfo).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
            SRCCOPY,
        )
    };
    let drawn_err = if drawn == 0 { Some(last_error()) } else { None };
    // SAFETY: closes the page started above.
    let ended = unsafe { EndPage(dc.0) };
    if let Some(err) = drawn_err {
        return Err(err);
    }
    if ended <= 0 {
        return Err(last_error());
    }
    Ok(())
}
