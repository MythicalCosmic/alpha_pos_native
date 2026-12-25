//! Just enough ZIP to open a `.alphabrand` pack: the central directory,
//! stored and deflated entries, their CRC checked, read into memory (nothing
//! is ever written to disk, so an entry's path cannot point anywhere).
//! Encrypted entries and ZIP64 archives are refused (a pack is at most 8 MiB).

use std::collections::BTreeMap;

/// The most one entry may unpack to, and all of them together (a small file
/// that unpacks to gigabytes is refused).
const ENTRY_LIMIT: usize = 24 * 1024 * 1024;
const TOTAL_LIMIT: usize = 48 * 1024 * 1024;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The files of a ZIP archive by name (folders left out). When every entry
/// sits in one top folder ("demo-kafe/brand.json", as zipping a folder
/// makes it), the folder is dropped from the names.
pub fn read(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let bad = |what: &str| format!("not a ZIP archive the till can read ({what})");
    // The end of the central directory: the last 22 bytes, or before a comment.
    let floor = bytes.len().saturating_sub(22 + 65_535);
    let eocd = (floor..=bytes.len().saturating_sub(22)).rev().find(|&i| u32_at(bytes, i) == Some(0x0605_4b50)).ok_or_else(|| bad("no directory"))?;
    let count = u16_at(bytes, eocd + 10).ok_or_else(|| bad("directory"))? as usize;
    let mut at = u32_at(bytes, eocd + 16).ok_or_else(|| bad("directory"))? as usize;
    if count == 0xFFFF || at == 0xFFFF_FFFF as usize {
        return Err(bad("ZIP64"));
    }
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    for _ in 0..count {
        if u32_at(bytes, at) != Some(0x0201_4b50) {
            return Err(bad("directory entry"));
        }
        let field = |off: usize| u16_at(bytes, at + off).ok_or_else(|| bad("directory entry"));
        let flags = field(8)?;
        let method = field(10)?;
        let crc = u32_at(bytes, at + 16).ok_or_else(|| bad("directory entry"))?;
        let packed = u32_at(bytes, at + 20).ok_or_else(|| bad("directory entry"))? as usize;
        let size = u32_at(bytes, at + 24).ok_or_else(|| bad("directory entry"))? as usize;
        let (name_len, extra_len, comment_len) = (field(28)? as usize, field(30)? as usize, field(32)? as usize);
        let local = u32_at(bytes, at + 42).ok_or_else(|| bad("directory entry"))? as usize;
        let name = bytes.get(at + 46..at + 46 + name_len).ok_or_else(|| bad("entry name"))?;
        let name = String::from_utf8_lossy(name).replace('\\', "/");
        at += 46 + name_len + extra_len + comment_len;
        if name.ends_with('/') {
            continue;
        }
        if flags & 1 != 0 {
            return Err(format!("{name} is encrypted"));
        }
        if size > ENTRY_LIMIT || total + size > TOTAL_LIMIT {
            return Err(format!("{name} unpacks too large ({size} bytes)"));
        }
        if u32_at(bytes, local) != Some(0x0403_4b50) {
            return Err(bad("entry header"));
        }
        let start = local + 30 + u16_at(bytes, local + 26).ok_or_else(|| bad("entry header"))? as usize + u16_at(bytes, local + 28).ok_or_else(|| bad("entry header"))? as usize;
        let data = bytes.get(start..start + packed).ok_or_else(|| format!("{name} is cut short"))?;
        let content = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, ENTRY_LIMIT).map_err(|_| format!("{name} could not be unpacked"))?,
            other => return Err(format!("{name} is packed in a way the till cannot read (method {other})")),
        };
        if content.len() != size || crc32fast::hash(&content) != crc {
            return Err(format!("{name} is damaged (its check does not match)"));
        }
        total += content.len();
        files.insert(name.trim_start_matches("./").to_string(), content);
    }
    // One top folder for everything: drop it.
    let tops: std::collections::BTreeSet<&str> = files.keys().map(|n| n.split('/').next().unwrap_or("")).collect();
    if tops.len() == 1 && files.keys().all(|n| n.contains('/')) {
        let top = format!("{}/", tops.into_iter().next().unwrap_or_default());
        files = files.into_iter().map(|(n, c)| (n[top.len()..].to_string(), c)).collect();
    }
    Ok(files)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A ZIP archive of `files`, stored or deflated (the tests' packs).
    pub(crate) fn zip(files: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, content) in files {
            let packed = if deflate { miniz_oxide::deflate::compress_to_vec(content, 6) } else { content.to_vec() };
            let crc = crc32fast::hash(content);
            let local = out.len() as u32;
            let method: u16 = if deflate { 8 } else { 0 };
            let head = |sig: u32, central: bool| {
                let mut h = Vec::new();
                h.extend_from_slice(&sig.to_le_bytes());
                if central {
                    h.extend_from_slice(&20u16.to_le_bytes());
                }
                h.extend_from_slice(&20u16.to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                h.extend_from_slice(&method.to_le_bytes());
                h.extend_from_slice(&[0; 4]);
                h.extend_from_slice(&crc.to_le_bytes());
                h.extend_from_slice(&(packed.len() as u32).to_le_bytes());
                h.extend_from_slice(&(content.len() as u32).to_le_bytes());
                h.extend_from_slice(&(name.len() as u16).to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                if central {
                    // Comment length, disk, internal and external attributes.
                    h.extend_from_slice(&[0; 10]);
                    h.extend_from_slice(&local.to_le_bytes());
                }
                h.extend_from_slice(name.as_bytes());
                h
            };
            out.extend_from_slice(&head(0x0403_4b50, false));
            out.extend_from_slice(&packed);
            directory.extend_from_slice(&head(0x0201_4b50, true));
        }
        let at = out.len() as u32;
        out.extend_from_slice(&directory);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn stored_and_deflated_entries_read_back() {
        for deflate in [false, true] {
            let z = zip(&[("brand.json", b"{\"schema\": 1}"), ("mark.png", &[7u8; 3000])], deflate);
            let files = read(&z).unwrap();
            assert_eq!(files["brand.json"], b"{\"schema\": 1}");
            assert_eq!(files["mark.png"], vec![7u8; 3000]);
        }
    }

    #[test]
    fn one_top_folder_is_dropped() {
        let z = zip(&[("demo-kafe/brand.json", b"{}"), ("demo-kafe/mark.png", b"x")], true);
        let files = read(&z).unwrap();
        assert!(files.contains_key("brand.json") && files.contains_key("mark.png"));
    }

    #[test]
    fn damage_is_found() {
        let mut z = zip(&[("brand.json", b"{\"schema\": 1}")], false);
        // One byte of the content changed: the check no longer matches.
        let i = z.windows(6).position(|w| w == b"schema").unwrap();
        z[i] = b'X';
        assert!(read(&z).unwrap_err().contains("damaged"));
        assert!(read(b"PK nothing here").is_err());
        assert!(read(&[]).is_err());
    }
}
