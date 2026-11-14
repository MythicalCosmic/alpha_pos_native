//! The alpha-pos.exe this installer carries, zstd-compressed by build.rs.

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zst"));
const SIZE: &str = env!("ALPHA_POS_PAYLOAD_SIZE");

/// The exe, checked against the frame checksum and its original size.
pub fn unpack() -> Result<Vec<u8>, String> {
    let damaged = |why: &str| format!("This installer is damaged, download it again ({why}).");
    let size: usize = SIZE.parse().unwrap_or(0);
    let mut exe = Vec::with_capacity(size);
    let mut decoder = ruzstd::decoding::FrameDecoder::new();
    decoder.decode_all_to_vec(PACKED, &mut exe).map_err(|e| damaged(&e.to_string()))?;
    let checksum_ok = matches!(
        (decoder.get_checksum_from_data(), decoder.get_calculated_checksum()),
        (Some(stored), Some(computed)) if stored == computed
    );
    if !checksum_ok {
        return Err(damaged("checksum"));
    }
    if exe.len() != size || !exe.starts_with(b"MZ") {
        return Err(damaged("size"));
    }
    Ok(exe)
}
