//! QR codes, encoded with the `qrcodegen` crate.

use qrcodegen::{QrCode, QrCodeEcc};

/// Encodes `data` with medium error correction (about 15% of the code can be
/// damaged and still read), falling back to low correction for long data.
/// Returns `None` when the data is too long for any QR code.
pub(crate) fn encode(data: &str) -> Option<QrCode> {
    QrCode::encode_text(data, QrCodeEcc::Medium).or_else(|_| QrCode::encode_text(data, QrCodeEcc::Low)).ok()
}
