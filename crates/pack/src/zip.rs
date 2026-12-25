//! Reading a ZIP archive that may sit inside a bigger file (an installer's
//! overlay): the central directory, then one entry at a time, stored or
//! deflated, checked against its CRC-32 and size. Streams to any writer, so a
//! 200 MB server installer never has to fit in memory. ZIP64 sizes in the
//! extra field are read; archives over 65 535 entries or 4 GiB are refused.

use std::io::{Read, Seek, SeekFrom, Write};

use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

use crate::PackError;

const EOCD: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

/// One file in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// "/"-separated, as stored ("brand/mark.png").
    pub name: String,
    /// 0 stored, 8 deflated.
    pub method: u16,
    pub crc32: u32,
    pub compressed: u64,
    pub size: u64,
    /// Where its local header starts, from the archive's start.
    header: u64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }
}

/// An archive found at `base`, `len` bytes long, inside `reader`.
pub struct Zip<R> {
    reader: R,
    base: u64,
    len: u64,
    entries: Vec<Entry>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

impl<R: Read + Seek> Zip<R> {
    /// Reads the central directory of the archive in `[base, base + len)`.
    pub fn open(mut reader: R, base: u64, len: u64) -> Result<Zip<R>, PackError> {
        if len < 22 {
            return Err(PackError::Zip("too short to be a ZIP archive".into()));
        }
        // The end record sits in the last 22 + 65535 (comment) bytes.
        let tail_len = len.min(22 + 65_535);
        let mut tail = vec![0u8; tail_len as usize];
        reader.seek(SeekFrom::Start(base + len - tail_len))?;
        reader.read_exact(&mut tail)?;
        let at = (0..=tail.len() - 22).rev().find(|&i| u32_at(&tail, i) == EOCD).ok_or_else(|| PackError::Zip("no end of central directory".into()))?;
        let eocd = &tail[at..];
        let (count, cd_size, cd_offset) = (u16_at(eocd, 10), u32_at(eocd, 12) as u64, u32_at(eocd, 16) as u64);
        if count == 0xFFFF || cd_offset == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF {
            return Err(PackError::Zip("ZIP64 archives are not supported".into()));
        }
        let eocd_pos = len - tail_len + at as u64;
        // Where the directory really is; a tool that wrote offsets from
        // another start (an archive appended without fixing them) is
        // corrected by the difference.
        let real_cd = eocd_pos.checked_sub(cd_size).ok_or_else(|| PackError::Zip("central directory out of range".into()))?;
        let shift = real_cd as i128 - cd_offset as i128;
        let mut cd = vec![0u8; cd_size as usize];
        reader.seek(SeekFrom::Start(base + real_cd))?;
        reader.read_exact(&mut cd)?;
        let mut entries = Vec::with_capacity(count as usize);
        let mut p = 0usize;
        for _ in 0..count {
            if p + 46 > cd.len() || u32_at(&cd, p) != CENTRAL {
                return Err(PackError::Zip("damaged central directory".into()));
            }
            let flags = u16_at(&cd, p + 8);
            let method = u16_at(&cd, p + 10);
            let crc32 = u32_at(&cd, p + 16);
            let mut compressed = u32_at(&cd, p + 20) as u64;
            let mut size = u32_at(&cd, p + 24) as u64;
            let (name_len, extra_len, comment_len) = (u16_at(&cd, p + 28) as usize, u16_at(&cd, p + 30) as usize, u16_at(&cd, p + 32) as usize);
            let mut header = u32_at(&cd, p + 42) as u64;
            let name_at = p + 46;
            if name_at + name_len + extra_len + comment_len > cd.len() {
                return Err(PackError::Zip("damaged central directory".into()));
            }
            let raw_name = &cd[name_at..name_at + name_len];
            // Bit 11: UTF-8 names; others are code page 437, which for the
            // ASCII names packs use is the same.
            let name = String::from_utf8_lossy(raw_name).replace('\\', "/");
            // ZIP64 extra field: the values that were 0xFFFFFFFF, in order.
            let mut extra = &cd[name_at + name_len..name_at + name_len + extra_len];
            while extra.len() >= 4 {
                let (id, n) = (u16_at(extra, 0), u16_at(extra, 2) as usize);
                if 4 + n > extra.len() {
                    break;
                }
                if id == 0x0001 {
                    let mut f = &extra[4..4 + n];
                    for slot in [&mut size, &mut compressed, &mut header] {
                        if *slot == 0xFFFF_FFFF && f.len() >= 8 {
                            *slot = u64_at(f, 0);
                            f = &f[8..];
                        }
                    }
                }
                extra = &extra[4 + n..];
            }
            if flags & 1 != 0 {
                return Err(PackError::Zip(format!("{name}: encrypted entries are not supported")));
            }
            let header = u64::try_from(header as i128 + shift).map_err(|_| PackError::Zip(format!("{name}: offset out of range")))?;
            entries.push(Entry { name, method, crc32, compressed, size, header });
            p = name_at + name_len + extra_len + comment_len;
        }
        Ok(Zip { reader, base, len, entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn find(&self, name: &str) -> Option<Entry> {
        self.entries.iter().find(|e| e.name == name).cloned()
    }

    /// The whole entry in memory, refused past `limit` bytes.
    pub fn read(&mut self, entry: &Entry, limit: u64) -> Result<Vec<u8>, PackError> {
        if entry.size > limit {
            return Err(PackError::TooBig(entry.name.clone(), entry.size));
        }
        let mut out = Vec::with_capacity(entry.size as usize);
        self.extract(entry, &mut out, &mut |_| {})?;
        Ok(out)
    }

    /// Streams the entry into `out`, telling `progress` the bytes written
    /// so far, and checks its size and CRC-32 at the end.
    pub fn extract(&mut self, entry: &Entry, out: &mut dyn Write, progress: &mut dyn FnMut(u64)) -> Result<(), PackError> {
        let mut head = [0u8; 30];
        if entry.header + 30 > self.len {
            return Err(PackError::Zip(format!("{}: outside the archive", entry.name)));
        }
        self.reader.seek(SeekFrom::Start(self.base + entry.header))?;
        self.reader.read_exact(&mut head)?;
        if u32_at(&head, 0) != LOCAL {
            return Err(PackError::Zip(format!("{}: no local header", entry.name)));
        }
        let data = entry.header + 30 + u16_at(&head, 26) as u64 + u16_at(&head, 28) as u64;
        if data + entry.compressed > self.len {
            return Err(PackError::Zip(format!("{}: data outside the archive", entry.name)));
        }
        self.reader.seek(SeekFrom::Start(self.base + data))?;
        let mut crc = crc32fast::Hasher::new();
        let mut written = 0u64;
        let mut emit = |bytes: &[u8], out: &mut dyn Write| -> Result<(), PackError> {
            written += bytes.len() as u64;
            if written > entry.size {
                return Err(PackError::Zip(format!("{}: longer than it says", entry.name)));
            }
            crc.update(bytes);
            out.write_all(bytes)?;
            progress(written);
            Ok(())
        };
        let mut left = entry.compressed;
        let mut buf = vec![0u8; 64 * 1024];
        match entry.method {
            0 => {
                while left > 0 {
                    let n = (left as usize).min(buf.len());
                    self.reader.read_exact(&mut buf[..n])?;
                    left -= n as u64;
                    emit(&buf[..n], out)?;
                }
            }
            8 => {
                let mut state = InflateState::new_boxed(DataFormat::Raw);
                let mut outbuf = vec![0u8; 64 * 1024];
                let (mut start, mut end) = (0usize, 0usize);
                let mut stuck = 0;
                loop {
                    if start == end && left > 0 {
                        let n = (left as usize).min(buf.len());
                        self.reader.read_exact(&mut buf[..n])?;
                        left -= n as u64;
                        (start, end) = (0, n);
                    }
                    let r = inflate(&mut state, &buf[start..end], &mut outbuf, MZFlush::None);
                    start += r.bytes_consumed;
                    if r.bytes_written > 0 {
                        emit(&outbuf[..r.bytes_written], out)?;
                    }
                    let input_gone = start == end && left == 0;
                    match r.status {
                        Ok(MZStatus::StreamEnd) => break,
                        Ok(_) | Err(MZError::Buf) if input_gone && r.bytes_written == 0 => {
                            return Err(PackError::Zip(format!("{}: cut short", entry.name)));
                        }
                        Ok(_) | Err(MZError::Buf) => {
                            stuck = if r.bytes_consumed == 0 && r.bytes_written == 0 { stuck + 1 } else { 0 };
                            if stuck > 3 {
                                return Err(PackError::Zip(format!("{}: damaged data", entry.name)));
                            }
                        }
                        Err(_) => return Err(PackError::Zip(format!("{}: damaged data", entry.name))),
                    }
                }
            }
            m => return Err(PackError::Zip(format!("{}: compression method {m} is not supported", entry.name))),
        }
        if written != entry.size {
            return Err(PackError::Zip(format!("{}: {written} bytes instead of {}", entry.name, entry.size)));
        }
        if crc.finalize() != entry.crc32 {
            return Err(PackError::Zip(format!("{}: checksum mismatch", entry.name)));
        }
        Ok(())
    }
}

/// A ZIP archive written in memory (tests, and tools that need a small
/// archive): stored or deflated entries, no comment.
#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl Writer {
    pub fn add(&mut self, name: &str, data: &[u8], deflate: bool) {
        let mut crc = crc32fast::Hasher::new();
        crc.update(data);
        let crc = crc.finalize();
        let body = if deflate { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
        let method: u16 = if deflate { 8 } else { 0 };
        let offset = self.out.len() as u32;
        let mut local = Vec::new();
        local.extend(LOCAL.to_le_bytes());
        local.extend([20u8, 0, 0, 8]); // version 2.0; flags: UTF-8 names
        local.extend(method.to_le_bytes());
        local.extend([0u8; 4]); // time, date
        local.extend(crc.to_le_bytes());
        local.extend((body.len() as u32).to_le_bytes());
        local.extend((data.len() as u32).to_le_bytes());
        local.extend((name.len() as u16).to_le_bytes());
        local.extend([0u8, 0]);
        local.extend(name.as_bytes());
        self.out.extend(&local);
        self.out.extend(&body);
        let c = &mut self.central;
        c.extend(CENTRAL.to_le_bytes());
        c.extend([20u8, 0, 20, 0, 0, 8]);
        c.extend(method.to_le_bytes());
        c.extend([0u8; 4]);
        c.extend(crc.to_le_bytes());
        c.extend((body.len() as u32).to_le_bytes());
        c.extend((data.len() as u32).to_le_bytes());
        c.extend((name.len() as u16).to_le_bytes());
        c.extend([0u8; 12]); // extra, comment, disk, internal, external attributes
        c.extend(offset.to_le_bytes());
        c.extend(name.as_bytes());
        self.count += 1;
    }

    pub fn finish(mut self) -> Vec<u8> {
        let cd_offset = self.out.len() as u32;
        let cd_size = self.central.len() as u32;
        self.out.extend(&self.central);
        self.out.extend(EOCD.to_le_bytes());
        self.out.extend([0u8; 4]);
        self.out.extend(self.count.to_le_bytes());
        self.out.extend(self.count.to_le_bytes());
        self.out.extend(cd_size.to_le_bytes());
        self.out.extend(cd_offset.to_le_bytes());
        self.out.extend([0u8, 0]);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn sample() -> Vec<u8> {
        let mut w = Writer::default();
        w.add("brand/brand.json", br#"{"schema":1}"#, true);
        w.add("engine/AlphaPOS-Server-Setup.exe", &vec![7u8; 200_000], false);
        w.add("brand/mark.png", &(0..100_000u32).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>(), true);
        w.finish()
    }

    #[test]
    fn stored_and_deflated_entries_come_back_whole() {
        let bytes = sample();
        let mut z = Zip::open(Cursor::new(&bytes), 0, bytes.len() as u64).unwrap();
        let names: Vec<_> = z.entries().iter().map(|e| e.name.clone()).collect();
        assert_eq!(names, ["brand/brand.json", "engine/AlphaPOS-Server-Setup.exe", "brand/mark.png"]);
        let json = z.find("brand/brand.json").unwrap();
        assert_eq!(z.read(&json, 1024).unwrap(), br#"{"schema":1}"#);
        let mark = z.find("brand/mark.png").unwrap();
        let data = z.read(&mark, 1 << 20).unwrap();
        assert_eq!(data.len(), 100_000);
        assert_eq!(data[99_999], (99_999u32 * 7 % 251) as u8);
        let exe = z.find("engine/AlphaPOS-Server-Setup.exe").unwrap();
        let mut out = Vec::new();
        let mut last = 0;
        z.extract(&exe, &mut out, &mut |n| last = n).unwrap();
        assert_eq!((out.len(), last), (200_000, 200_000));
        assert!(matches!(z.read(&exe, 1000), Err(PackError::TooBig(_, 200_000))));
    }

    #[test]
    fn an_archive_inside_a_bigger_file_is_found_by_its_region() {
        let zip = sample();
        let mut file = b"MZ fake installer".repeat(1000);
        let base = file.len() as u64;
        file.extend(&zip);
        file.extend(b"tail");
        let mut z = Zip::open(Cursor::new(&file), base, zip.len() as u64).unwrap();
        let json = z.find("brand/brand.json").unwrap();
        assert_eq!(z.read(&json, 1024).unwrap(), br#"{"schema":1}"#);
    }

    #[test]
    fn damage_is_noticed() {
        let mut bytes = sample();
        // Flip a byte inside the stored exe: the CRC catches it.
        let at = bytes.windows(4).position(|w| w == [7, 7, 7, 7]).unwrap() + 1000;
        bytes[at] ^= 0xFF;
        let mut z = Zip::open(Cursor::new(&bytes), 0, bytes.len() as u64).unwrap();
        let exe = z.find("engine/AlphaPOS-Server-Setup.exe").unwrap();
        assert!(matches!(z.read(&exe, 1 << 20), Err(PackError::Zip(m)) if m.contains("checksum")));
        assert!(Zip::open(Cursor::new(b"not a zip at all, sorry".to_vec()), 0, 23).is_err());
        // A cut archive has no end record.
        let cut = &sample()[..5000];
        assert!(Zip::open(Cursor::new(cut), 0, cut.len() as u64).is_err());
    }
}
