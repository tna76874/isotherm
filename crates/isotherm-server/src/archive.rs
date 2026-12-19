//! A measurement as one file ("Rohdaten"): an uncompressed tar (the frames are
//! compressed already), made while it is sent, so it takes no extra space here.
//!
//! The layout is fixed before the first byte goes out. So the length is known
//! (a download that breaks off is noticed), and any byte range can be made on
//! its own: that is how an archive is handed out in parts. Parts are plain
//! pieces of the tar (`….tar.001`, `….tar.002`, …): put together in order they
//! are the archive again (`cat`, 7-Zip, or the import of the app).

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Smallest part, so a wrong setting does not make thousands of files.
pub const MIN_PART: u64 = 64 << 10;
pub const MAX_PARTS: u64 = 999;

const BLOCK: u64 = 512;
/// Two empty blocks end a tar; without them it is incomplete.
const END: u64 = 2 * BLOCK;

struct Item {
    name: String,
    /// Open from the start: a file replaced meanwhile stays as announced.
    file: File,
    size: u64,
    mtime_s: u64,
}

pub struct Archive {
    items: Vec<Item>,
    pub len: u64,
    /// Changes with the content: parts with different tags do not fit together.
    pub tag: String,
}

/// FNV-1a: the same on every device and in every version.
pub fn hash(parts: &[&[u8]]) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in parts.iter().flat_map(|p| p.iter().chain(&[0xff])) {
        h = (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Files that belong to a measurement, by name: everything but the index
/// (made again when needed), temporary files and folders.
pub fn files(dir: &Path) -> io::Result<Vec<String>> {
    let mut v: Vec<String> = fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.ends_with(".tmp") && !n.starts_with('.') && n != "index.bin" && n != crate::nextcloud::SUMS)
        .collect();
    v.sort();
    Ok(v)
}

impl Archive {
    pub fn plan(dir: &Path) -> io::Result<Self> {
        let folder = dir.file_name().and_then(|n| n.to_str()).unwrap_or("session");
        let (mut items, mut len, mut seen) = (Vec::new(), END, Vec::new());
        for name in files(dir)? {
            let file = match File::open(dir.join(&name)) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue, // just deleted
                Err(e) => return Err(e),
            };
            let m = file.metadata()?;
            let mtime = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
            let size = m.len();
            seen.extend_from_slice(format!("{name}/{size}/{}\n", mtime.as_nanos()).as_bytes());
            len += BLOCK + size.div_ceil(BLOCK) * BLOCK;
            items.push(Item { name: format!("{folder}/{name}"), file, size, mtime_s: mtime.as_secs() });
        }
        Ok(Self { items, len, tag: hash(&[&seen]) })
    }

    /// Number of parts of `size` bytes.
    pub fn parts(&self, size: u64) -> u64 {
        self.len.div_ceil(size.max(1))
    }

    /// Writes bytes `from..to` of the archive.
    pub fn write(&self, from: u64, to: u64, w: &mut impl Write) -> io::Result<()> {
        let to = to.min(self.len);
        let mut at = 0u64;
        // The part of a piece of `len` bytes at `at` that lies in from..to.
        let cut = |at: u64, len: u64| {
            let a = from.clamp(at, at + len) - at;
            let b = to.clamp(at, at + len) - at;
            (a, b.saturating_sub(a))
        };
        for i in &self.items {
            let (a, n) = cut(at, BLOCK);
            w.write_all(&header(&i.name, i.size, i.mtime_s)[a as usize..(a + n) as usize])?;
            at += BLOCK;
            let (a, n) = cut(at, i.size);
            if n > 0 {
                let mut f = &i.file;
                f.seek(SeekFrom::Start(a))?;
                if io::copy(&mut f.take(n), w)? < n {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("{} became shorter", i.name)));
                }
            }
            at += i.size;
            let (_, n) = cut(at, i.size.next_multiple_of(BLOCK) - i.size);
            w.write_all(&[0u8; BLOCK as usize][..n as usize])?;
            at = at.next_multiple_of(BLOCK);
        }
        let (_, n) = cut(at, END);
        w.write_all(&[0u8; END as usize][..n as usize])
    }
}

pub fn header(name: &str, size: u64, mtime_s: u64) -> [u8; 512] {
    let mut h = [0u8; 512];
    let nb = name.as_bytes();
    h[..nb.len().min(100)].copy_from_slice(&nb[..nb.len().min(100)]);
    let octal = |h: &mut [u8; 512], at: usize, width: usize, v: u64| {
        let s = format!("{:0w$o}\0", v, w = width - 1);
        h[at..at + width].copy_from_slice(s.as_bytes());
    };
    octal(&mut h, 100, 8, 0o644);
    octal(&mut h, 108, 8, 0);
    octal(&mut h, 116, 8, 0);
    if size < 1 << 33 {
        octal(&mut h, 124, 12, size);
    } else {
        // 8 GiB and more do not fit: binary, as GNU tar, 7-Zip and others do it.
        h[124] = 0x80;
        h[128..136].copy_from_slice(&size.to_be_bytes());
    }
    octal(&mut h, 136, 12, mtime_s.min((1 << 33) - 1));
    h[148..156].copy_from_slice(b"        ");
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
    h
}

/// A size field of a header: octal, or binary for large files.
pub fn size_field(field: &[u8]) -> Option<u64> {
    if field.first()? & 0x80 != 0 {
        let (high, low) = field.split_at(field.len() - 8);
        if high[0] != 0x80 || high[1..].iter().any(|&b| b != 0) {
            return None;
        }
        return Some(u64::from_be_bytes(low.try_into().ok()?)).filter(|&n| n < 1 << 62);
    }
    let t = std::str::from_utf8(field).ok()?.trim_matches(['\0', ' ']);
    if t.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(t, 8).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_range_is_a_piece_of_the_whole() {
        let dir = std::env::temp_dir().join(format!("isotherm-archive-{}", std::process::id())).join("m");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (name, n) in [("a", 0usize), ("b", 1), ("c", 512), ("d", 1300), ("index.bin", 9), ("x.tmp", 9)] {
            fs::write(dir.join(name), (0..n).map(|i| i as u8).collect::<Vec<_>>()).unwrap();
        }
        let a = Archive::plan(&dir).unwrap();
        let mut all = Vec::new();
        a.write(0, u64::MAX, &mut all).unwrap();
        assert_eq!(all.len() as u64, a.len);
        for size in [1u64, 7, 511, 512, 513, 1000, 4096, 100_000] {
            let mut joined = Vec::new();
            for p in 0..a.parts(size) {
                let before = joined.len() as u64;
                a.write(p * size, (p + 1) * size, &mut joined).unwrap();
                assert_eq!(joined.len() as u64 - before, size.min(a.len - before));
            }
            assert!(joined == all, "parts of {size}");
        }
        let tag = a.tag.clone();
        assert_eq!(Archive::plan(&dir).unwrap().tag, tag);
        fs::write(dir.join("b"), "xy").unwrap();
        assert_ne!(Archive::plan(&dir).unwrap().tag, tag);
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn sizes_beyond_8_gib() {
        for n in [0, 1, (1 << 33) - 1, 1 << 33, 50 << 30] {
            assert_eq!(size_field(&header("a/b", n, 1)[124..136]), Some(n));
        }
        assert_eq!(size_field(&[0xff; 12]), None);
    }
}
