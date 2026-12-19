//! Looking at recorded sessions: a frame index with per-frame statistics
//! (for the timeline), random access to single frames, and temperature
//! series of spots and areas over the whole recording.
//!
//! Reads `frames.isr` through a [`Source`], so the same code runs on the
//! server (a file) and in the web viewer (WebAssembly, the browser's storage).

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::flatfield::FlatField;
use crate::record::{self, RawRecord};
use crate::track::{Region, Sample, Shape};
use crate::{raw_to_celsius, ThermalFrame};

/// Random access to the bytes of `frames.isr`.
pub trait Source {
    fn len(&self) -> io::Result<u64>;
    /// Reads up to `buf.len()` bytes at `offset`; 0 at the end.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}

/// Buffered Read + Seek over a Source.
struct Reader<'a, S: Source + ?Sized> {
    src: &'a S,
    pos: u64,
    buf: Vec<u8>,
    start: u64,
    filled: usize,
}

impl<'a, S: Source + ?Sized> Reader<'a, S> {
    fn new(src: &'a S, pos: u64) -> Self {
        Self { src, pos, buf: vec![0; 1 << 20], start: 0, filled: 0 }
    }
}

impl<S: Source + ?Sized> Read for Reader<'_, S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let in_buf = self.pos >= self.start && self.pos < self.start + self.filled as u64;
        if !in_buf {
            self.start = self.pos;
            self.filled = self.src.read_at(self.pos, &mut self.buf)?;
            if self.filled == 0 {
                return Ok(0);
            }
        }
        let at = (self.pos - self.start) as usize;
        let n = out.len().min(self.filled - at);
        out[..n].copy_from_slice(&self.buf[at..at + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<S: Source + ?Sized> Seek for Reader<'_, S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(d) => self.pos.checked_add_signed(d).ok_or(io::ErrorKind::InvalidInput)?,
            SeekFrom::End(d) => self.src.len()?.checked_add_signed(d).ok_or(io::ErrorKind::InvalidInput)?,
        };
        Ok(self.pos)
    }
}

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
const INDEX_MAGIC: &[u8; 4] = b"IDX2";
const HEAD_LEN: usize = 24;
/// Histogram of all pixels of all frames: steps of 16 raw units (0.25 K).
const HIST_SHIFT: u32 = 4;
const HIST_BINS: usize = 1 << (16 - HIST_SHIFT);
const HIST_LEN: usize = HIST_BINS * 8;

pub struct Index {
    pub width: usize,
    pub height: usize,
    pub entries: Vec<Entry>,
    /// File position after the last complete record read.
    pub scanned: u64,
    hist: Vec<u64>,
    /// Halo corrections by the first frame they apply to.
    flatfields: Vec<(u32, Arc<FlatField>)>,
}

impl Index {
    /// Reads the file header; frames come with [`Index::refresh`].
    pub fn open<S: Source + ?Sized>(src: &S) -> io::Result<Self> {
        let r = record::Reader::new(Reader::new(src, 0))?;
        Ok(Self {
            width: r.width,
            height: r.height,
            entries: Vec::new(),
            scanned: record::HEADER_LEN,
            hist: vec![0; HIST_BINS],
            flatfields: Vec::new(),
        })
    }

    /// Halo corrections (from_seq, correction); they change the statistics,
    /// so the index starts over.
    pub fn set_flatfields(&mut self, mut v: Vec<(u32, Arc<FlatField>)>) {
        v.sort_by_key(|(s, _)| *s);
        self.flatfields = v;
        self.entries.clear();
        self.hist.fill(0);
        self.scanned = record::HEADER_LEN;
    }

    /// Reads records the file gained since the last call; `progress` gets
    /// the bytes read so far now and then.
    pub fn refresh<S: Source + ?Sized>(&mut self, src: &S, mut progress: impl FnMut(u64)) -> io::Result<()> {
        if src.len()? <= self.scanned {
            return Ok(());
        }
        let mut r = Reader::new(src, self.scanned);
        while let Some(raw) = record::read_raw(&mut r)? {
            let frame = self.frame_of(&raw, true)?;
            let s = frame.stats();
            for &v in frame.raw.iter() {
                self.hist[(v >> HIST_SHIFT) as usize] += 1;
            }
            self.entries.push(Entry {
                offset: self.scanned,
                seq: raw.seq,
                time_ms: raw.time_ms,
                min: s.min.raw,
                max: s.max.raw,
                mean: s.mean_raw,
            });
            self.scanned += raw.stored_len();
            if self.entries.len() % 500 == 0 {
                progress(self.scanned);
            }
        }
        Ok(())
    }

    fn flatfield_for(&self, seq: u32) -> Option<&FlatField> {
        self.flatfields.iter().rev().find(|(from, _)| *from <= seq).map(|(_, f)| f.as_ref())
    }

    fn frame_of(&self, raw: &RawRecord, corrected: bool) -> io::Result<ThermalFrame> {
        let rec = raw.decode(self.width, self.height)?;
        Ok(match self.flatfield_for(rec.seq).filter(|_| corrected) {
            Some(ff) => ff.apply(&rec.frame),
            None => rec.frame,
        })
    }

    /// Frame `i`, with the halo correction recorded for it unless `corrected` is false.
    pub fn frame<S: Source + ?Sized>(&self, src: &S, i: usize, corrected: bool) -> io::Result<(Entry, ThermalFrame)> {
        let e = *self.entries.get(i).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such frame"))?;
        let mut r = Reader::new(src, e.offset);
        let raw = record::read_raw(&mut r)?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated"))?;
        Ok((e, self.frame_of(&raw, corrected)?))
    }

    /// The index as bytes (index.bin), valid for a file of `file_len`
    /// bytes with `flatfields` corrections.
    pub fn to_bytes(&self, file_len: u64, flatfields: usize) -> Vec<u8> {
        let mut w = Vec::with_capacity(HEAD_LEN + HIST_LEN + self.entries.len() * ENTRY_LEN);
        w.extend_from_slice(INDEX_MAGIC);
        w.extend_from_slice(&file_len.to_le_bytes());
        w.extend_from_slice(&self.scanned.to_le_bytes());
        w.extend_from_slice(&(flatfields as u32).to_le_bytes());
        for h in &self.hist {
            w.extend_from_slice(&h.to_le_bytes());
        }
        for e in &self.entries {
            w.extend_from_slice(&e.offset.to_le_bytes());
            w.extend_from_slice(&e.seq.to_le_bytes());
            w.extend_from_slice(&e.time_ms.to_le_bytes());
            w.extend_from_slice(&e.min.to_le_bytes());
            w.extend_from_slice(&e.max.to_le_bytes());
            w.extend_from_slice(&e.mean.to_le_bytes());
        }
        w
    }

    /// Takes the entries from index.bin if it fits the file; false otherwise.
    pub fn load_bytes(&mut self, b: &[u8], file_len: u64, flatfields: usize) -> bool {
        let ok = (|| {
            if b.len() < HEAD_LEN + HIST_LEN || &b[0..4] != INDEX_MAGIC {
                return None;
            }
            let len = u64::from_le_bytes(b[4..12].try_into().ok()?);
            let scanned = u64::from_le_bytes(b[12..20].try_into().ok()?);
            let ffs = u32::from_le_bytes(b[20..24].try_into().ok()?) as usize;
            if len != file_len || ffs != flatfields {
                return None;
            }
            let (hist, entries) = b[HEAD_LEN..].split_at(HIST_LEN);
            let hist = hist.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect::<Vec<_>>();
            let entries = entries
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
            Some((entries, scanned, hist))
        })();
        match ok {
            Some((entries, scanned, hist)) => {
                self.entries = entries;
                self.hist = hist;
                self.scanned = scanned;
                true
            }
            None => false,
        }
    }
}

impl Index {
    /// Temperature (°C) below which the share `p` of all pixels of all frames lies.
    pub fn percentile(&self, p: f64) -> Option<f32> {
        let total: u64 = self.hist.iter().sum();
        if total == 0 {
            return None;
        }
        let target = p * total as f64;
        let mut acc = 0f64;
        for (i, &n) in self.hist.iter().enumerate() {
            if n > 0 && acc + n as f64 >= target {
                let part = ((target - acc) / n as f64).clamp(0.0, 1.0);
                return Some((((i as f64 + part) * (1 << HIST_SHIFT) as f64) / 64.0 - 273.15) as f32);
            }
            acc += n as f64;
        }
        None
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
    /// 1st, 25th, 75th and 99th percentile of all pixels of all frames, °C
    /// (for the colour scale).
    pub spread: Option<[f32; 4]>,
}

pub fn timeline(idx: &Index, max: usize) -> Timeline {
    let n = idx.entries.len();
    let per = n.div_ceil(max.max(1)).max(1);
    let mut t = Timeline { frames: n, index: vec![], time_ms: vec![], min: vec![], max: vec![], mean: vec![], spread: None };
    if let [Some(a), Some(b), Some(c), Some(d)] = [0.01, 0.25, 0.75, 0.99].map(|p| idx.percentile(p)) {
        t.spread = Some([a, b, c, d]);
    }
    for (b, chunk) in idx.entries.chunks(per).enumerate() {
        t.index.push(b * per);
        t.time_ms.push(chunk[0].time_ms);
        t.min.push(raw_to_celsius(chunk.iter().map(|e| e.min).min().unwrap()));
        t.max.push(raw_to_celsius(chunk.iter().map(|e| e.max).max().unwrap()));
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
pub fn track<S: Source + ?Sized>(idx: &Index, src: &S, req: &TrackReq) -> io::Result<TrackResult> {
    let n = idx.entries.len();
    if n == 0 {
        return Ok(TrackResult { index: vec![], time_ms: vec![], series: vec![] });
    }
    let from = req.from.min(n - 1);
    let to = req.to.unwrap_or(n - 1).clamp(from, n - 1);
    let stride = (to - from + 1).div_ceil(req.max_samples.clamp(10, 100_000)).max(1);
    let mut regions: Vec<Region> = req
        .rois
        .iter()
        .map(|r| {
            let shape = if r.kind == "rect" {
                Shape::Rect { x: r.x, y: r.y, w: r.w.max(1.0), h: r.h.max(1.0) }
            } else {
                Shape::Spot { x: r.x, y: r.y, r: r.r.clamp(0.0, 20.0) }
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
    let mut file = Reader::new(src, 0);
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

/// A whole file in memory as Source (tests, small data).
impl Source for [u8] {
    fn len(&self) -> io::Result<u64> {
        Ok(<[u8]>::len(self) as u64)
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let at = (offset as usize).min(<[u8]>::len(self));
        let n = buf.len().min(<[u8]>::len(self) - at);
        buf[..n].copy_from_slice(&self[at..at + n]);
        Ok(n)
    }
}

impl Source for std::fs::File {
    fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }
    #[cfg(unix)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(self, buf, offset)
    }
    #[cfg(windows)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(self, buf, offset)
    }
    #[cfg(not(any(unix, windows)))]
    fn read_at(&self, _offset: u64, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
