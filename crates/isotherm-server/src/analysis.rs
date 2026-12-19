//! Looking at recorded sessions (see isotherm_core::analysis): the server
//! side keeps one index per session, reads the halo corrections from the
//! session folder and stores the index of a finished session in `index.bin`
//! next to `frames.isr`, so large recordings are scanned only once. While a
//! session is still recording, the index grows with the file.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use isotherm_core::analysis::{self as core, Entry};
use isotherm_core::flatfield::FlatField;
use isotherm_core::ThermalFrame;

pub use isotherm_core::analysis::{RoiReq, Timeline, TrackReq, TrackResult};

use crate::session;

pub struct Index {
    dir: PathBuf,
    core: core::Index,
    flatfield_files: usize,
}

impl std::ops::Deref for Index {
    type Target = core::Index;
    fn deref(&self) -> &core::Index {
        &self.core
    }
}

impl Index {
    pub(crate) fn open(dir: &Path) -> io::Result<Self> {
        let f = File::open(dir.join("frames.isr"))?;
        let mut idx = Self { dir: dir.to_path_buf(), core: core::Index::open(&f)?, flatfield_files: 0 };
        idx.load_flatfields()?;
        if let Ok(b) = fs::read(dir.join("index.bin")) {
            let len = f.metadata()?.len();
            idx.core.load_bytes(&b, len, idx.flatfield_files);
        }
        Ok(idx)
    }

    fn load_flatfields(&mut self) -> io::Result<()> {
        let meta = session::read_meta(&self.dir)?;
        if meta.flatfields.len() == self.flatfield_files {
            return Ok(());
        }
        let v = meta
            .flatfields
            .iter()
            .filter_map(|r| {
                let ff = FlatField::from_bytes(&fs::read(self.dir.join(&r.file)).ok()?)?;
                Some((r.from_seq, Arc::new(ff)))
            })
            .collect();
        self.core.set_flatfields(v);
        self.flatfield_files = meta.flatfields.len();
        Ok(())
    }

    /// Reads records the file gained since the last call.
    pub fn refresh(&mut self) -> io::Result<()> {
        self.load_flatfields()?;
        let f = File::open(self.dir.join("frames.isr"))?;
        let len = f.metadata()?.len();
        if len <= self.core.scanned {
            return Ok(());
        }
        self.core.refresh(&f, |_| {})?;
        let finished = session::read_meta(&self.dir).map(|m| m.ended_ms.is_some()).unwrap_or(false);
        if finished {
            if let Err(e) = self.save_cache(len) {
                tracing::warn!("could not write frame index for {}: {e}", self.dir.display());
            }
        }
        Ok(())
    }

    /// Frame `i`, with the halo correction recorded for it unless `corrected` is false.
    pub fn frame(&self, i: usize, corrected: bool) -> io::Result<(Entry, ThermalFrame)> {
        self.core.frame(&File::open(self.dir.join("frames.isr"))?, i, corrected)
    }

    fn save_cache(&self, len: u64) -> io::Result<()> {
        let tmp = self.dir.join("index.bin.tmp");
        let mut f = File::create(&tmp)?;
        f.write_all(&self.core.to_bytes(len, self.flatfield_files))?;
        f.sync_all()?;
        fs::rename(tmp, self.dir.join("index.bin"))
    }
}

/// Open indexes, by session id.
#[derive(Default)]
pub struct Cache {
    map: Mutex<HashMap<String, Arc<Mutex<Index>>>>,
}

impl Cache {
    /// The up-to-date index of a session.
    pub fn get(&self, data: &Path, id: &str) -> io::Result<Arc<Mutex<Index>>> {
        let dir = session::session_dir(data, id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such session"))?;
        let idx = {
            let mut map = self.map.lock().unwrap();
            match map.get(id) {
                Some(i) => i.clone(),
                None => {
                    let i = Arc::new(Mutex::new(Index::open(&dir)?));
                    map.insert(id.to_string(), i.clone());
                    i
                }
            }
        };
        idx.lock().unwrap().refresh()?;
        Ok(idx)
    }

    pub fn forget(&self, id: &str) {
        self.map.lock().unwrap().remove(id);
    }
}

pub fn timeline(idx: &Index, max: usize) -> Timeline {
    core::timeline(&idx.core, max)
}

/// Measures the regions in frames `from..=to` (see isotherm_core::analysis::track).
pub fn track(idx: &Index, req: &TrackReq) -> io::Result<TrackResult> {
    core::track(&idx.core, &File::open(idx.dir.join("frames.isr"))?, req)
}

/// Writes a session directory as an uncompressed tar archive (the frames
/// are already compressed). Index and temporary files are left out.
pub fn write_tar(dir: &Path, w: &mut impl Write) -> io::Result<()> {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("session")
        .to_string();
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            !n.ends_with(".tmp") && n != "index.bin"
        })
        .collect();
    files.sort();
    for p in files {
        let mut f = File::open(&p)?;
        let len = f.metadata()?.len();
        let fname = format!("{name}/{}", p.file_name().unwrap().to_string_lossy());
        w.write_all(&tar_header(&fname, len))?;
        // A session still recording may grow; copy exactly the announced length.
        let copied = io::copy(&mut (&mut f).take(len), w)?;
        if copied < len {
            io::copy(&mut io::repeat(0).take(len - copied), w)?;
        }
        let pad = (512 - (len % 512) as usize) % 512;
        w.write_all(&vec![0u8; pad])?;
    }
    w.write_all(&[0u8; 1024])
}

pub(crate) fn tar_header(name: &str, size: u64) -> [u8; 512] {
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
    octal(&mut h, 124, 12, size);
    octal(&mut h, 136, 12, crate::capture::now_ms() / 1000);
    h[148..156].copy_from_slice(b"        ");
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    let s = format!("{:06o}\0 ", sum);
    h[148..156].copy_from_slice(s.as_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use isotherm_core::synth;

    fn make_session(data: &Path, frames: usize) -> String {
        let mut rec =
            session::Recorder::start(data, "Test", "", 1, Default::default(), 1_000_000, None)
                .unwrap();
        for i in 0..frames {
            rec.push(
                &synth::frame(i as f32 * 0.1),
                i as u32,
                1_000_000 + i as u64 * 40,
            );
        }
        let meta = rec.stop(1_000_000 + frames as u64 * 40).unwrap();
        meta.id
    }

    #[test]
    fn index_timeline_track_and_cache() {
        let tmp = std::env::temp_dir().join(format!("isotherm-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let id = make_session(&tmp, 50);
        let cache = Cache::default();
        let idx = cache.get(&tmp, &id).unwrap();
        let idx = idx.lock().unwrap();
        assert_eq!(idx.entries.len(), 50);
        assert!(session::session_dir(&tmp, &id)
            .unwrap()
            .join("index.bin")
            .is_file());

        let t = timeline(&idx, 10);
        assert_eq!(t.index.len(), 10);
        assert!(
            t.max[0] > 30.0 && t.min[0] < 21.0,
            "{:?} {:?}",
            t.max,
            t.min
        );

        let (e, f) = idx.frame(7, true).unwrap();
        assert_eq!(e.seq, 7);
        assert_eq!(f.raw, synth::frame(0.7).raw);

        let req = TrackReq {
            rois: vec![RoiReq {
                kind: "spot".into(),
                x: 10.0,
                y: 10.0,
                r: 1.0,
                w: 0.0,
                h: 0.0,
                follow: false,
            }],
            from: 0,
            to: None,
            max_samples: 10,
            corrected: true,
        };
        let r = track(&idx, &req).unwrap();
        assert_eq!(r.index.first(), Some(&0));
        assert_eq!(r.index.last(), Some(&49));
        assert!((r.series[0].mean[0].unwrap() - 20.15).abs() < 0.2);

        // A second index from the cache file gives the same entries.
        let reopened = Index::open(&session::session_dir(&tmp, &id).unwrap()).unwrap();
        assert_eq!(reopened.entries.len(), 50);
        let (a, b) = (t.spread.unwrap(), timeline(&reopened, 10).spread.unwrap());
        assert_eq!(a, b);
        assert!(a[0] >= t.min.iter().cloned().fold(f32::MAX, f32::min) - 0.3 && a.windows(2).all(|w| w[0] <= w[1]), "{a:?}");

        let mut tar = Vec::new();
        write_tar(&session::session_dir(&tmp, &id).unwrap(), &mut tar).unwrap();
        assert_eq!(tar.len() % 512, 0);
        assert_eq!(&tar[257..262], b"ustar");
        let _ = fs::remove_dir_all(&tmp);
    }
}
