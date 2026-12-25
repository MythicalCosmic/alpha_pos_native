//! Brand packs and installer overlays (BRAND_PACK.md §1 and §3), shared by
//! the till (a pack that comes with an install code) and its installer (a
//! pack, a server installer and presets appended to the universal setup).
//!
//!   zip      a small ZIP reader that works inside a bigger file
//!   overlay  the footer that says where the ZIP is in the setup exe
//!   brand    brand.json, the pack's files and writing them to the till

pub mod brand;
pub mod overlay;
pub mod zip;

use std::fmt;

#[derive(Debug)]
pub enum PackError {
    Io(std::io::Error),
    /// The archive is damaged or uses something this reader does not.
    Zip(String),
    /// An entry is bigger than its use allows.
    TooBig(String, u64),
    /// The overlay footer is there but wrong.
    Overlay(String),
    /// The brand pack breaks a rule of BRAND_PACK.md.
    Brand(String),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::Io(e) => write!(f, "{e}"),
            PackError::Zip(m) | PackError::Overlay(m) | PackError::Brand(m) => f.write_str(m),
            PackError::TooBig(name, size) => write!(f, "{name} is too big ({size} bytes)"),
        }
    }
}

impl std::error::Error for PackError {}

impl From<std::io::Error> for PackError {
    fn from(e: std::io::Error) -> Self {
        PackError::Io(e)
    }
}
