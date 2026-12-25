//! The installer overlay (BRAND_PACK.md §3): a universal setup exe with a
//! ZIP appended and a 32-byte footer after it:
//!
//! ```text
//! [ PE file as built ][ ZIP archive ][ "ALPHAPOS-OVERLAY" | zip_offset u64 LE | zip_length u64 LE ]
//! ```
//!
//! The footer is the file's last 32 bytes, or, once the packed setup has
//! been signed, the last 32 bytes before its Authenticode certificate table
//! (signing appends the table at the very end).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::PackError;
use crate::zip::Zip;

pub const MAGIC: &[u8; 16] = b"ALPHAPOS-OVERLAY";
pub const FOOTER_LEN: u64 = 32;

/// Where the overlay's ZIP is inside the exe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub offset: u64,
    pub length: u64,
}

/// The footer, as 32 bytes.
pub fn footer(offset: u64, length: u64) -> [u8; 32] {
    let mut f = [0u8; 32];
    f[..16].copy_from_slice(MAGIC);
    f[16..24].copy_from_slice(&offset.to_le_bytes());
    f[24..].copy_from_slice(&length.to_le_bytes());
    f
}

/// The overlay of the exe in `file`, or None (a plain setup: behave as
/// always). A footer that points anywhere but just before itself is no
/// overlay either: an error.
pub fn find<R: Read + Seek>(file: &mut R) -> Result<Option<Region>, PackError> {
    let len = file.seek(SeekFrom::End(0))?;
    let mut ends = vec![len];
    if let Some(cert) = certificate_table(file, len)? {
        ends.push(cert);
    }
    for end in ends {
        if end < FOOTER_LEN {
            continue;
        }
        let mut f = [0u8; 32];
        file.seek(SeekFrom::Start(end - FOOTER_LEN))?;
        file.read_exact(&mut f)?;
        if &f[..16] != MAGIC {
            continue;
        }
        let offset = u64::from_le_bytes(f[16..24].try_into().expect("8 bytes"));
        let length = u64::from_le_bytes(f[24..].try_into().expect("8 bytes"));
        if offset.checked_add(length) != Some(end - FOOTER_LEN) || length < 22 || offset < 64 {
            return Err(PackError::Overlay(format!("the overlay footer points outside the file (offset {offset}, length {length})")));
        }
        return Ok(Some(Region { offset, length }));
    }
    Ok(None)
}

/// The overlay of the exe at `path`, opened as a ZIP.
pub fn open(path: &Path) -> Result<Option<Zip<File>>, PackError> {
    let mut file = File::open(path)?;
    match find(&mut file)? {
        Some(r) => Ok(Some(Zip::open(file, r.offset, r.length)?)),
        None => Ok(None),
    }
}

/// Where the PE certificate table (an Authenticode signature) starts, when
/// it ends the file.
fn certificate_table<R: Read + Seek>(file: &mut R, len: u64) -> Result<Option<u64>, PackError> {
    let mut dos = [0u8; 64];
    file.seek(SeekFrom::Start(0))?;
    if file.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" {
        return Ok(None);
    }
    let pe = u32::from_le_bytes(dos[60..64].try_into().expect("4 bytes")) as u64;
    let mut head = [0u8; 24 + 2];
    file.seek(SeekFrom::Start(pe))?;
    if file.read_exact(&mut head).is_err() || &head[..4] != b"PE\0\0" {
        return Ok(None);
    }
    // The data directories follow the optional header's fixed part:
    // 96 bytes in PE32, 112 in PE32+; the certificate table is entry 4.
    let fixed = match u16::from_le_bytes([head[24], head[25]]) {
        0x10b => 96,
        0x20b => 112,
        _ => return Ok(None),
    };
    let mut dir = [0u8; 8];
    file.seek(SeekFrom::Start(pe + 24 + fixed + 4 * 8))?;
    if file.read_exact(&mut dir).is_err() {
        return Ok(None);
    }
    let (at, size) = (u32::from_le_bytes(dir[..4].try_into().expect("4")) as u64, u32::from_le_bytes(dir[4..].try_into().expect("4")) as u64);
    // The table is 8-byte aligned and the last thing in a signed file.
    Ok((at > 0 && size > 0 && at + size <= len && len - (at + size) < 8).then_some(at))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::zip::Writer;

    /// A tiny PE32+ header with room for the data directories.
    fn fake_pe(cert: Option<(u32, u32)>) -> Vec<u8> {
        let mut pe = vec![0u8; 512];
        pe[..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&128u32.to_le_bytes());
        pe[128..132].copy_from_slice(b"PE\0\0");
        pe[128 + 24..128 + 26].copy_from_slice(&0x20bu16.to_le_bytes());
        if let Some((at, size)) = cert {
            let d = 128 + 24 + 112 + 32;
            pe[d..d + 4].copy_from_slice(&at.to_le_bytes());
            pe[d + 4..d + 8].copy_from_slice(&size.to_le_bytes());
        }
        pe
    }

    fn overlay_zip() -> Vec<u8> {
        let mut w = Writer::default();
        w.add("install.json", br#"{"role":"main"}"#, true);
        w.finish()
    }

    fn packed(pe: Vec<u8>) -> Vec<u8> {
        let zip = overlay_zip();
        let mut file = pe;
        let offset = file.len() as u64;
        file.extend(&zip);
        file.extend(footer(offset, zip.len() as u64));
        file
    }

    #[test]
    fn a_plain_setup_has_no_overlay() {
        assert_eq!(find(&mut Cursor::new(fake_pe(None))).unwrap(), None);
        assert_eq!(find(&mut Cursor::new(Vec::new())).unwrap(), None);
    }

    #[test]
    fn the_footer_at_the_end_is_found_and_opens() {
        let file = packed(fake_pe(None));
        let region = find(&mut Cursor::new(&file)).unwrap().unwrap();
        assert_eq!(region.offset, 512);
        let mut z = Zip::open(Cursor::new(&file), region.offset, region.length).unwrap();
        let e = z.find("install.json").unwrap();
        assert_eq!(z.read(&e, 100).unwrap(), br#"{"role":"main"}"#);
    }

    #[test]
    fn a_signed_overlay_is_found_before_the_certificate() {
        let mut file = packed(fake_pe(None));
        let cert_at = file.len() as u32;
        let cert = vec![0xAB; 1024];
        // Point the certificate directory at the appended signature.
        let d = 128 + 24 + 112 + 32;
        file[d..d + 4].copy_from_slice(&cert_at.to_le_bytes());
        file[d + 4..d + 8].copy_from_slice(&(cert.len() as u32).to_le_bytes());
        file.extend(&cert);
        let region = find(&mut Cursor::new(&file)).unwrap().unwrap();
        assert_eq!(region.offset, 512);
    }

    #[test]
    fn a_footer_pointing_elsewhere_is_an_error() {
        let mut file = fake_pe(None);
        file.extend(overlay_zip());
        file.extend(footer(10, 99));
        assert!(matches!(find(&mut Cursor::new(&file)), Err(PackError::Overlay(_))));
    }
}
