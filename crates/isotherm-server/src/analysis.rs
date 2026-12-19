//! Looking at recorded sessions: a frame index with per-frame statistics
//! (for the timeline), random access to single frames, and temperature
//! series of spots and areas over the whole recording.
//!
//! The index is built on first use by reading `frames.isr` once. For a
//! finished session it is kept in `index.bin` next to it, so large recordings
//! are scanned only once. While a session is still recording, the index grows
//! with the file.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use isotherm_core::flatfield::FlatField;
use isotherm_core::record::{self, RawRecord};
use isotherm_core::track::{Region, Sample, Shape};
use isotherm_core::{raw_to_celsius, ThermalFrame};
use serde::{Deserialize, Serialize};

use crate::session;

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub offset: u64,
    pub seq: u32,
    pub time_ms: u64,
    pub min: u16,
    pub max: u16,
    pub mean: f32,
}

const ENTRY_LEN: usize = 8 + 4 + 8 + 2 + 2 + 4;
const INDEX_MAGIC: &[u8; 4] = b"IDX1";

pub struct Index {
    dir: PathBuf,
    pub width: usize,
    pub height: usize,
    pub entries: Vec<Entry>,
    /// File position after the last complete record read.
    scanned: u64,
    flatfields: Vec<(u32, Arc<FlatField>)>,
    flatfield_files: usize,
}

impl Index {
    fn open(dir: &Path) -> io::Result<Self> {
        let mut f = File::open(dir.join("frames.isr"))?;
        let r = record::Reader::new(&mut f)?;
        let mut idx = Self {
            dir: dir.to_path_buf(),
            width: r.width,
            height: r.height,
            entries: Vec::new(),
            scanned: record::HEADER_LEN,
            flatfields: Vec::new(),
            flatfield_files: 0,
        };
        idx.load_flatfields()?;
        if let Some((entries, scanned)) = idx.load_cache() {
            idx.entries = entries;
            idx.scanned = scanned;
        }
        Ok(idx)
    }

    fn load_flatfields(&mut self) -> io::Result<()> {
        let meta = session::read_meta(&self.dir)?;
        if meta.flatfields.len() == self.flatfield_files {
            return Ok(());
        }
        let mut v = Vec::new();
        for r in &meta.flatfields {
            if let Some(ff) = fs::read(self.dir.join(&r.file))
                .ok()
                .and_then(|b| FlatField::from_bytes(&b))
            {
                v.push((r.from_seq, Arc::new(ff)));
            }
        }
        v.sort_by_key(|(s, _)| *s);
        self.flatfields = v;
        self.flatfield_files = meta.flatfields.len();
        Ok(())
    }

    /// Reads records the file gained since the last call.
    pub fn refresh(&mut self) -> io::Result<()> {
        let path = self.dir.join("frames.isr");
        let len = fs::metadata(&path)?.len();
        if len <= self.scanned {
            return Ok(());
        }
        self.load_flatfields()?;
        let mut r = BufReader::with_capacity(1 << 20, File::open(&path)?);
        r.seek(SeekFrom::Start(self.scanned))?;
        while let Some(raw) = record::read_raw(&mut r)? {
            let frame = self.frame_of(&raw, true)?;
            let s = frame.stats();
            self.entries.push(Entry {
                offset: self.scanned,
                seq: raw.seq,
                time_ms: raw.time_ms,
                min: s.min.raw,
                max: s.max.raw,
                mean: s.mean_raw,
            });
            self.scanned += raw.stored_len();
        }
        let finished = session::read_meta(&self.dir)
            .map(|m| m.ended_ms.is_some())
            .unwrap_or(false);
        if finished {
            if let Err(e) = self.save_cache() {
                tracing::warn!(
                    "could not write frame index for {}: {e}",
                    self.dir.display()
                );
            }
        }
        Ok(())
    }

    fn flatfield_for(&self, seq: u32) -> Option<&FlatField> {
        self.flatfields
            .iter()
            .rev()
            .find(|(from, _)| *from <= seq)
            .map(|(_, f)| f.as_ref())
    }

    fn frame_of(&self, raw: &RawRecord, corrected: bool) -> io::Result<ThermalFrame> {
        let rec = raw.decode(self.width, self.height)?;
        Ok(match self.flatfield_for(rec.seq).filter(|_| corrected) {
            Some(ff) => ff.apply(&rec.frame),
            None => rec.frame,
        })
    }

    /// Frame `i`, with the halo correction recorded for it unless `corrected` is false.
    pub fn frame(&self, i: usize, corrected: bool) -> io::Result<(Entry, ThermalFrame)> {
        let e = *self
            .entries
            .get(i)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such frame"))?;
        let mut f = File::open(self.dir.join("frames.isr"))?;
        f.seek(SeekFrom::Start(e.offset))?;
        let raw = record::read_raw(&mut f)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated"))?;
        Ok((e, self.frame_of(&raw, corrected)?))
    }

    fn cache_key(&self) -> io::Result<u64> {
        Ok(fs::metadata(self.dir.join("frames.isr"))?.len())
    }

    fn load_cache(&self) -> Option<(Vec<Entry>, u64)> {
        let b = fs::read(self.dir.join("index.bin")).ok()?;
        if b.len() < 24 || &b[0..4] != INDEX_MAGIC {
            return None;
        }
        let file_len = u64::from_le_bytes(b[4..12].try_into().ok()?);
        let scanned = u64::from_le_bytes(b[12..20].try_into().ok()?);
        let ffs = u32::from_le_bytes(b[20..24].try_into().ok()?) as usize;
        if file_len != self.cache_key().ok()? || ffs != self.flatfield_files {
            return None;
        }
        let entries = b[24..]
            .chunks_exact(ENTRY_LEN)
            .map(|c| Entry {
                offset: u64::from_le_bytes(c[0..8].try_into().unwrap()),
                seq: u32::from_le_bytes(c[8..12].try_into().unwrap()),
                time_ms: u64::from_le_bytes(c[12..20].try_into().unwrap()),
                min: u16::from_le_bytes(c[20..22].try_into().unwrap()),
                max: u16::from_le_bytes(c[22..24].try_into().unwrap()),
                mean: f32::from_le_bytes(c[24..28].try_into().unwrap()),
            })
            .collect();
        Some((entries, scanned))
    }

    fn save_cache(&self) -> io::Result<()> {
        let tmp = self.dir.join("index.bin.tmp");
        let mut w = BufWriter::new(File::create(&tmp)?);
        w.write_all(INDEX_MAGIC)?;
        w.write_all(&self.cache_key()?.to_le_bytes())?;
        w.write_all(&self.scanned.to_le_bytes())?;
        w.write_all(&(self.flatfield_files as u32).to_le_bytes())?;
        for e in &self.entries {
            w.write_all(&e.offset.to_le_bytes())?;
            w.write_all(&e.seq.to_le_bytes())?;
            w.write_all(&e.time_ms.to_le_bytes())?;
            w.write_all(&e.min.to_le_bytes())?;
            w.write_all(&e.max.to_le_bytes())?;
            w.write_all(&e.mean.to_le_bytes())?;
        }
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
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

/// Per-frame statistics reduced to at most `max` buckets (min of minima,
/// max of maxima, mean of means), in °C.
#[derive(Serialize)]
pub struct Timeline {
    pub frames: usize,
    pub index: Vec<usize>,
    pub time_ms: Vec<u64>,
    pub min: Vec<f32>,
    pub max: Vec<f32>,
    pub mean: Vec<f32>,
}

pub fn timeline(idx: &Index, max: usize) -> Timeline {
    let n = idx.entries.len();
    let per = n.div_ceil(max.max(1)).max(1);
    let mut t = Timeline {
        frames: n,
        index: vec![],
        time_ms: vec![],
        min: vec![],
        max: vec![],
        mean: vec![],
    };
    for (b, chunk) in idx.entries.chunks(per).enumerate() {
        t.index.push(b * per);
        t.time_ms.push(chunk[0].time_ms);
        t.min
            .push(raw_to_celsius(chunk.iter().map(|e| e.min).min().unwrap()));
        t.max
            .push(raw_to_celsius(chunk.iter().map(|e| e.max).max().unwrap()));
        let m = chunk.iter().map(|e| e.mean as f64).sum::<f64>() / chunk.len() as f64;
        t.mean.push((m / 64.0 - 273.15) as f32);
    }
    t
}

#[derive(Deserialize, Clone, Debug)]
pub struct RoiReq {
    /// "spot" or "rect".
    pub kind: String,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub r: f32,
    #[serde(default)]
    pub w: f32,
    #[serde(default)]
    pub h: f32,
    #[serde(default)]
    pub follow: bool,
}

#[derive(Deserialize, Debug)]
pub struct TrackReq {
    pub rois: Vec<RoiReq>,
    /// First frame index; the regions are where they were drawn in this frame.
    #[serde(default)]
    pub from: usize,
    /// Last frame index (inclusive); default the last frame.
    pub to: Option<usize>,
    #[serde(default = "default_max_samples")]
    pub max_samples: usize,
    #[serde(default = "yes")]
    pub corrected: bool,
}

fn default_max_samples() -> usize {
    4000
}
fn yes() -> bool {
    true
}

#[derive(Serialize, Default)]
pub struct Series {
    pub min: Vec<Option<f32>>,
    pub max: Vec<Option<f32>>,
    pub mean: Vec<Option<f32>>,
    pub x: Vec<Option<f32>>,
    pub y: Vec<Option<f32>>,
}

#[derive(Serialize)]
pub struct TrackResult {
    pub index: Vec<usize>,
    pub time_ms: Vec<u64>,
    pub series: Vec<Series>,
}

/// Measures the regions in frames `from..=to`. Following regions look at
/// every frame; otherwise only the frames that end up in the result are read.
pub fn track(idx: &Index, req: &TrackReq) -> io::Result<TrackResult> {
    let n = idx.entries.len();
    if n == 0 {
        return Ok(TrackResult {
            index: vec![],
            time_ms: vec![],
            series: vec![],
        });
    }
    let from = req.from.min(n - 1);
    let to = req.to.unwrap_or(n - 1).clamp(from, n - 1);
    let stride = (to - from + 1)
        .div_ceil(req.max_samples.clamp(10, 100_000))
        .max(1);
    let mut regions: Vec<Region> = req
        .rois
        .iter()
        .map(|r| {
            let shape = if r.kind == "rect" {
                Shape::Rect {
                    x: r.x,
                    y: r.y,
                    w: r.w.max(1.0),
                    h: r.h.max(1.0),
                }
            } else {
                Shape::Spot {
                    x: r.x,
                    y: r.y,
                    r: r.r.clamp(0.0, 20.0),
                }
            };
            Region::new(shape, r.follow)
        })
        .collect();
    let follow = req.rois.iter().any(|r| r.follow);

    let mut out = TrackResult {
        index: vec![],
        time_ms: vec![],
        series: (0..regions.len()).map(|_| Series::default()).collect(),
    };
    let mut file = BufReader::with_capacity(1 << 20, File::open(idx.dir.join("frames.isr"))?);
    let mut pos = u64::MAX;
    for i in from..=to {
        let keep = (i - from) % stride == 0 || i == to;
        if !keep && !follow {
            continue;
        }
        let e = idx.entries[i];
        if pos != e.offset {
            file.seek(SeekFrom::Start(e.offset))?;
        }
        let Some(raw) = record::read_raw(&mut file)? else {
            break;
        };
        pos = e.offset + raw.stored_len();
        let frame = idx.frame_of(&raw, req.corrected)?;
        let samples: Vec<Option<Sample>> = regions.iter_mut().map(|r| r.step(&frame)).collect();
        if keep {
            out.index.push(i);
            out.time_ms.push(e.time_ms);
            for (s, series) in samples.iter().zip(&mut out.series) {
                let round = |v: f32| (v * 100.0).round() / 100.0;
                series.min.push(s.map(|s| round(s.min)));
                series.max.push(s.map(|s| round(s.max)));
                series.mean.push(s.map(|s| round(s.mean)));
                series.x.push(s.map(|s| s.x));
                series.y.push(s.map(|s| s.y));
            }
        }
    }
    Ok(out)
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

        let mut tar = Vec::new();
        write_tar(&session::session_dir(&tmp, &id).unwrap(), &mut tar).unwrap();
        assert_eq!(tar.len() % 512, 0);
        assert_eq!(&tar[257..262], b"ustar");
        let _ = fs::remove_dir_all(&tmp);
    }
}
