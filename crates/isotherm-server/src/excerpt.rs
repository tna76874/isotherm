//! Part of a measurement as a measurement of its own ("Ausschnitt"): a time
//! range, every n-th frame, with or without camera pictures, sound tracks and
//! sensor data. It is put together in `<data>/.exports/<key>/<id>/` and then
//! handed out like any measurement (archive.rs); the import of the app takes
//! it like any other.
//!
//! The files keep their formats; only what lies outside the range is left
//! out (frames by time, camera pictures with their frames, markers, sensor
//! rows, transcript segments and recognised text by time). session.json says
//! what it is part of (`excerpt`).

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use isotherm_core::record;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session::{self, local_time};

/// What the excerpt is to hold.
#[derive(Clone, Debug, Deserialize)]
pub struct Options {
    /// Time range, ms since the epoch (server clock, as frames are stored);
    /// both ends belong to it. Missing: from the start / to the end.
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    /// Keep every n-th frame of the range.
    #[serde(default = "one")]
    pub every: u32,
    /// Camera pictures (camera.*, phone.*, recognised text).
    #[serde(default = "yes")]
    pub pictures: bool,
    /// Sound tracks (voice-*); without them markers keep `audio_deleted`.
    #[serde(default = "yes")]
    pub sound: bool,
    /// Phone sensors (motion.csv, sensors.json, sensors.jsonl).
    #[serde(default = "yes")]
    pub sensors: bool,
    /// The FLIR ONE's counts as delivered (flirone.isr/.jsonl).
    #[serde(default = "yes")]
    pub counts: bool,
    /// Besides: frames.npy (°C, float32, halo correction applied) and
    /// markers.csv, as `isotherm export --celsius` writes them.
    #[serde(default)]
    pub numpy: bool,
}

fn one() -> u32 {
    1
}
fn yes() -> bool {
    true
}

/// In session.json of an excerpt: what it was cut from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Excerpt {
    /// Id of the measurement it is part of.
    pub of: String,
    /// The range asked for (ms since the epoch).
    pub from_ms: u64,
    pub to_ms: u64,
    /// Every n-th frame of the original was kept.
    pub every: u32,
    pub pictures: bool,
    pub sound: bool,
    pub sensors: bool,
    #[serde(default)]
    pub numpy: bool,
    /// When it was made.
    pub created: String,
}

pub fn root(data: &Path) -> PathBuf {
    data.join(".exports")
}

/// Keys are made here: 16 hex digits, nothing else.
fn valid_key(key: &str) -> bool {
    key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The folder of an excerpt made before (its session directory).
pub fn dir(data: &Path, key: &str) -> Option<PathBuf> {
    if !valid_key(key) {
        return None;
    }
    fs::read_dir(root(data).join(key))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join("session.json").is_file())
}

/// Removes excerpts older than a day, and all but the `keep` newest: they
/// are copies and can be made again.
pub fn cleanup(data: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(root(data)) else {
        return;
    };
    let mut all: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), e.path()))
        .collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    let day = SystemTime::now() - Duration::from_secs(24 * 3600);
    for (i, (t, p)) in all.into_iter().enumerate() {
        if i >= keep || t < day {
            let _ = fs::remove_dir_all(p);
        }
    }
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.into())
}

/// Seconds as "1:05" or "1:02:05", for names.
fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Makes the excerpt of the session in `src`; returns its key and folder.
pub fn create(data: &Path, src: &Path, o: &Options) -> io::Result<(String, PathBuf)> {
    let root = root(data);
    fs::create_dir_all(&root)?;
    // Two before stay: one may still be downloading.
    cleanup(data, 2);
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(io::Error::other)?;
    let key: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let meta = session::read_meta(src)?;
    let from = o.from_ms.unwrap_or(0);
    let to = o.to_ms.unwrap_or(u64::MAX);
    if to < from {
        return Err(err("Das Ende liegt vor dem Anfang."));
    }
    // Named when it is known which frames it holds.
    let work = root.join(&key).join("work");
    fs::create_dir_all(&work)?;
    match write(src, &work, &meta, from, to, o).and_then(|id| {
        let out = root.join(&key).join(id);
        fs::rename(&work, &out)?;
        Ok(out)
    }) {
        Ok(out) => Ok((key, out)),
        Err(e) => {
            let _ = fs::remove_dir_all(root.join(&key));
            Err(e)
        }
    }
}

/// Frames of `isr` in the range (every n-th) into `out`; returns
/// (seq, time) of those kept and the bytes written.
fn frames(isr: &Path, out: &Path, mut keep: impl FnMut(u32, u64, u64) -> bool) -> io::Result<(Vec<(u32, u64)>, u64)> {
    let mut r = BufReader::with_capacity(1 << 20, File::open(isr)?);
    let mut header = [0u8; record::HEADER_LEN as usize];
    r.read_exact(&mut header)?;
    let mut w = BufWriter::with_capacity(1 << 20, File::create(out)?);
    w.write_all(&header)?;
    let (mut kept, mut bytes, mut i) = (Vec::new(), record::HEADER_LEN, 0u64);
    while let Some(rec) = record::read_raw(&mut r)? {
        if keep(rec.seq, rec.time_ms, i) {
            w.write_all(&(rec.payload.len() as u32).to_le_bytes())?;
            w.write_all(&rec.seq.to_le_bytes())?;
            w.write_all(&rec.time_ms.to_le_bytes())?;
            w.write_all(&rec.payload)?;
            bytes += rec.stored_len();
            kept.push((rec.seq, rec.time_ms));
        }
        i += 1;
    }
    w.flush()?;
    Ok((kept, bytes))
}

fn read_lines(path: &Path) -> io::Result<Vec<Value>> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut v = Vec::new();
    for line in BufReader::new(f).lines() {
        let line = line?;
        // A line cut off by a crash: as the readers of the app, skip it.
        if let Ok(x) = serde_json::from_str::<Value>(&line) {
            v.push(x);
        }
    }
    Ok(v)
}

fn write_lines(path: &Path, lines: &[Value]) -> io::Result<()> {
    let mut w = BufWriter::new(File::create(path)?);
    for l in lines {
        writeln!(w, "{l}")?;
    }
    w.flush()
}

fn write_json(path: &Path, v: &Value) -> io::Result<()> {
    fs::write(path, serde_json::to_vec_pretty(v).map_err(io::Error::other)?)
}

/// Pictures of one .mjpg referred to by index lines: copied once each, the
/// lines pointed at the new place.
struct Pictures {
    src: File,
    out: BufWriter<File>,
    at: u64,
    moved: HashMap<(u64, u64), u64>,
}

impl Pictures {
    fn open(src: &Path, out: &Path) -> io::Result<Option<Self>> {
        match File::open(src) {
            Ok(f) => Ok(Some(Self { src: f, out: BufWriter::with_capacity(1 << 20, File::create(out)?), at: 0, moved: HashMap::new() })),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn take(&mut self, line: &mut Value) -> io::Result<()> {
        let (Some(off), Some(len)) = (line["off"].as_u64(), line["len"].as_u64()) else {
            return Ok(());
        };
        let new = match self.moved.get(&(off, len)) {
            Some(&n) => n,
            None => {
                self.src.seek(SeekFrom::Start(off))?;
                let n = io::copy(&mut (&mut self.src).take(len), &mut self.out)?;
                if n < len {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Kamerabild fehlt in der Datei"));
                }
                let at = self.at;
                self.at += len;
                self.moved.insert((off, len), at);
                at
            }
        };
        line["off"] = new.into();
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Writes the excerpt into `out`; returns its id.
fn write(src: &Path, out: &Path, meta: &session::SessionMeta, from: u64, to: u64, o: &Options) -> io::Result<String> {
    let every = o.every.max(1) as u64;
    let in_range = |t: u64| t >= from && t <= to;

    // Frames: the n-th of those in the range.
    let mut n = 0u64;
    let (kept, bytes) = frames(&src.join("frames.isr"), &out.join("frames.isr"), |_, t, _| {
        if !in_range(t) {
            return false;
        }
        n += 1;
        (n - 1).is_multiple_of(every)
    })?;
    let (Some(&(first_seq, first_ms)), Some(&(last_seq, last_ms))) = (kept.first(), kept.last()) else {
        return Err(err("Im gewählten Abschnitt liegen keine Bilder."));
    };
    let rel = |t: u64| t.saturating_sub(meta.started_ms) / 1000;
    let id = format!("{}_teil_{}-{}s", meta.id, rel(first_ms), rel(last_ms));
    let seqs: HashSet<u32> = kept.iter().map(|k| k.0).collect();
    if o.counts && src.join("flirone.isr").is_file() {
        frames(&src.join("flirone.isr"), &out.join("flirone.isr"), |s, _, _| seqs.contains(&s))?;
        let lines: Vec<Value> = read_lines(&src.join("flirone.jsonl"))?
            .into_iter()
            .filter(|l| l["seq"].as_u64().is_some_and(|s| seqs.contains(&(s as u32))))
            .collect();
        if !lines.is_empty() {
            write_lines(&out.join("flirone.jsonl"), &lines)?;
        }
    }

    // Camera pictures: those of the frames kept; the phone's by time.
    if o.pictures {
        if let Some(mut pics) = Pictures::open(&src.join("camera.mjpg"), &out.join("camera.mjpg"))? {
            for name in ["camera.jsonl", "camera.orig.jsonl"] {
                let mut lines = read_lines(&src.join(name))?;
                lines.retain(|l| l["seq"].as_u64().is_some_and(|s| seqs.contains(&(s as u32))));
                for l in &mut lines {
                    pics.take(l)?;
                }
                if !lines.is_empty() {
                    write_lines(&out.join(name), &lines)?;
                }
            }
            pics.finish()?;
        }
        if let Some(mut pics) = Pictures::open(&src.join("phone.mjpg"), &out.join("phone.mjpg"))? {
            let mut lines = read_lines(&src.join("phone.jsonl"))?;
            lines.retain(|l| l["time_ms"].as_u64().is_some_and(in_range));
            for l in &mut lines {
                pics.take(l)?;
            }
            pics.finish()?;
            if !lines.is_empty() {
                write_lines(&out.join("phone.jsonl"), &lines)?;
            }
        }
        if let Ok(text) = fs::read(src.join("ocr.json")) {
            if let Ok(mut v) = serde_json::from_slice::<Value>(&text) {
                cut_ocr(&mut v, &seqs, first_seq, last_seq, in_range);
                write_json(&out.join("ocr.json"), &v)?;
            }
        }
        for name in ["camera.mjpg", "phone.mjpg"] {
            // Nothing in the range: no empty files.
            if fs::metadata(out.join(name)).is_ok_and(|m| m.len() == 0) {
                fs::remove_file(out.join(name))?;
            }
        }
    }

    // Markers in the range; sound tracks that overlap it.
    let mut markers = 0u64;
    let mut lines = Vec::new();
    for mut m in read_lines(&src.join("markers.jsonl"))? {
        let t = m["time_ms"].as_u64().unwrap_or(0);
        let end = t + m["duration_ms"].as_u64().unwrap_or(0);
        if !(in_range(t) || (t <= to && end >= from)) {
            continue;
        }
        if let Some(audio) = m["audio"].as_str().map(str::to_string) {
            let copied = o.sound
                && session::media_mime(&audio).is_some()
                && match fs::copy(src.join(&audio), out.join(&audio)) {
                    Ok(_) => true,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                    Err(e) => return Err(e),
                };
            if !copied {
                if let Some(obj) = m.as_object_mut() {
                    obj.remove("audio");
                    obj.insert("audio_deleted".into(), true.into());
                }
            }
        }
        markers += 1;
        lines.push(m);
    }
    write_lines(&out.join("markers.jsonl"), &lines)?;
    // What was said: kept as text also without the sound.
    if let Ok(text) = fs::read(src.join("transcript.json")) {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&text) {
            if let Some(tracks) = v["tracks"].as_array_mut() {
                for t in tracks.iter_mut() {
                    if let Some(segs) = t["segments"].as_array_mut() {
                        segs.retain(|s| s["start_ms"].as_u64().unwrap_or(0) <= to && s["end_ms"].as_u64().unwrap_or(0) >= from);
                    }
                }
                tracks.retain(|t| t["segments"].as_array().is_some_and(|s| !s.is_empty()));
            }
            if v["tracks"].as_array().is_some_and(|t| !t.is_empty()) {
                write_json(&out.join("transcript.json"), &v)?;
            }
        }
    }

    // Sensors: with a little before, so a baseline (air pressure) is there.
    if o.sensors {
        let near = |t: u64| t + 2000 >= from && t <= to.saturating_add(2000);
        if let Ok(f) = File::open(src.join("motion.csv")) {
            let mut w = BufWriter::new(File::create(out.join("motion.csv"))?);
            for (i, line) in BufReader::new(f).lines().enumerate() {
                let line = line?;
                let t = line.split(',').next().and_then(|t| t.parse::<u64>().ok());
                if i == 0 || t.is_some_and(near) {
                    writeln!(w, "{line}")?;
                }
            }
            w.flush()?;
        }
        if src.join("sensors.json").is_file() {
            fs::copy(src.join("sensors.json"), out.join("sensors.json"))?;
        }
        let lines: Vec<Value> = read_lines(&src.join("sensors.jsonl"))?
            .into_iter()
            .filter(|l| l["server_ms"].as_u64().or(l["time_ms"].as_u64()).is_some_and(near))
            .collect();
        if !lines.is_empty() {
            write_lines(&out.join("sensors.jsonl"), &lines)?;
        }
    }

    // Halo corrections and turns that apply to the frames kept.
    let applies = |list: &[u32]| -> Vec<usize> {
        let start = list.iter().rposition(|&s| s <= first_seq);
        (0..list.len()).filter(|&i| Some(i) == start || (list[i] > first_seq && list[i] <= last_seq)).collect()
    };
    let ff_seqs: Vec<u32> = meta.flatfields.iter().map(|f| f.from_seq).collect();
    let mut flatfields = Vec::new();
    for i in applies(&ff_seqs) {
        let f = &meta.flatfields[i];
        if session::plain_name(&f.file) && fs::copy(src.join(&f.file), out.join(&f.file)).is_ok() {
            flatfields.push(f.clone());
        }
    }
    let or_seqs: Vec<u32> = meta.orientation.iter().map(|o| o.from_seq).collect();
    let orientation = applies(&or_seqs).into_iter().map(|i| meta.orientation[i]).collect();

    // Spots and areas stay; the range of the analysis is the whole excerpt now.
    if let Ok(text) = fs::read(src.join("analysis.json")) {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&text) {
            if v.is_object() {
                v["from"] = 0.into();
                v["to"] = Value::Null;
            }
            write_json(&out.join("analysis.json"), &v)?;
        }
    }

    let mut m = meta.clone();
    m.id = id.clone();
    m.name = format!("{} (Ausschnitt {}–{})", meta.name, clock(first_ms.saturating_sub(meta.started_ms)), clock(last_ms.saturating_sub(meta.started_ms)));
    m.started = local_time(first_ms);
    m.started_ms = first_ms;
    m.ended = Some(local_time(last_ms));
    m.ended_ms = Some(last_ms);
    m.record_every = meta.record_every.max(1) * every as u32;
    m.frames = kept.len() as u64;
    m.bytes = bytes;
    m.dropped = 0;
    m.markers = markers;
    m.flatfields = flatfields;
    m.orientation = orientation;
    m.excerpt = Some(Excerpt {
        of: meta.id.clone(),
        from_ms: from.max(meta.started_ms),
        to_ms: if to == u64::MAX { last_ms } else { to },
        every: every as u32,
        pictures: o.pictures,
        sound: o.sound,
        sensors: o.sensors,
        numpy: o.numpy,
        created: local_time(crate::capture::now_ms()),
    });
    fs::write(out.join("session.json"), serde_json::to_vec_pretty(&m).map_err(io::Error::other)?)?;

    if o.numpy {
        numpy(out)?;
    }
    // frames.csv and README.md, as every measurement has them.
    if let Err(e) = crate::derive::write(out) {
        tracing::warn!("excerpt: frames.csv: {e}");
    }
    Ok(id)
}

/// frames.npy and markers.csv of `isotherm export --celsius` next to the
/// session's files (frames.csv there is the one of derive.rs).
fn numpy(dir: &Path) -> io::Result<()> {
    let tmp = dir.with_extension("npy.tmp");
    let args = crate::export::ExportArgs {
        session: dir.to_path_buf(),
        out: Some(tmp.clone()),
        celsius: true,
        no_flatfield: false,
        every: 1,
        data: dir.to_path_buf(),
    };
    let res = crate::export::export(&args)
        .map_err(|e| io::Error::other(format!("NumPy: {e}")))
        .and_then(|_| {
            fs::rename(tmp.join("frames.npy"), dir.join("frames.npy"))?;
            fs::rename(tmp.join("markers.csv"), dir.join("markers.csv"))
        });
    let _ = fs::remove_dir_all(&tmp);
    res
}

/// Recognised text: lines of the pictures kept, texts seen on them.
fn cut_ocr(v: &mut Value, seqs: &HashSet<u32>, first: u32, last: u32, in_range: impl Fn(u64) -> bool) {
    let keep_line = |l: &Value| {
        if l["source"].as_str() == Some("phone") {
            l["time_ms"].as_u64().is_some_and(&in_range)
        } else {
            l["seq"].as_u64().is_some_and(|s| seqs.contains(&(s as u32)))
        }
    };
    let mut first_seen: HashMap<String, u64> = HashMap::new();
    if let Some(lines) = v["lines"].as_array_mut() {
        lines.retain(keep_line);
        for l in lines.iter() {
            if let (Some(t), Some(ms)) = (l["text"].as_str(), l["time_ms"].as_u64()) {
                let e = first_seen.entry(t.to_string()).or_insert(ms);
                *e = (*e).min(ms);
            }
        }
    }
    if let Some(texts) = v["texts"].as_array_mut() {
        for t in texts.iter_mut() {
            if let Some(s) = t["seqs"].as_array_mut() {
                s.retain(|x| x.as_u64().is_some_and(|x| x >= first as u64 && x <= last as u64));
            }
            if let Some(&ms) = t["text"].as_str().and_then(|x| first_seen.get(x)) {
                t["first_ms"] = ms.into();
            }
        }
        texts.retain(|t| t["seqs"].as_array().is_some_and(|s| !s.is_empty()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use isotherm_core::record::Writer;
    use isotherm_core::ThermalFrame;

    fn session(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        let mut w = Writer::new(File::create(dir.join("frames.isr")).unwrap(), 4, 2).unwrap();
        for i in 0..10u32 {
            let f = ThermalFrame { width: 4, height: 2, raw: vec![i as u16 + 18_000; 8] };
            w.write(&f, 100 + i, 1_000_000 + i as u64 * 100).unwrap();
        }
        w.flush().unwrap();
        let mut jpg = Vec::new();
        let mut cam = String::new();
        for i in 0..10u64 {
            let pic = vec![i as u8; 5 + i as usize];
            cam += &format!("{{\"seq\":{},\"time_ms\":{},\"off\":{},\"len\":{}}}\n", 100 + i, 1_000_000 + i * 100, jpg.len(), pic.len());
            jpg.extend(pic);
        }
        fs::write(dir.join("camera.mjpg"), jpg).unwrap();
        fs::write(dir.join("camera.jsonl"), cam).unwrap();
        fs::write(
            dir.join("markers.jsonl"),
            "{\"time_ms\":1000250,\"time\":\"\",\"seq\":102,\"label\":\"a\",\"kind\":\"voice\",\"audio\":\"voice-1000250.webm\",\"duration_ms\":100}\n{\"time_ms\":1000900,\"time\":\"\",\"seq\":109,\"label\":\"b\"}\n",
        )
        .unwrap();
        fs::write(dir.join("voice-1000250.webm"), b"sound").unwrap();
        fs::write(dir.join("motion.csv"), "time_ms,sensor,v0,v1,v2,v3,v4,accuracy\n990000,acc,1,,,,,\n1000300,acc,2,,,,,\n").unwrap();
        let meta = serde_json::json!({
            "format": "isotherm-session/1", "id": "m1", "name": "Messung", "started": "", "started_ms": 1_000_000u64,
            "ended": "", "ended_ms": 1_000_900u64, "camera": {}, "width": 4, "height": 2, "raw_to_celsius": "raw / 64 - 273.15",
            "record_every": 1, "frames": 10, "bytes": 0, "dropped": 0, "markers": 2,
            "flatfields": [], "orientation": [{"from_seq": 0, "turn": 1}, {"from_seq": 105, "turn": 2}],
        });
        fs::write(dir.join("session.json"), meta.to_string()).unwrap();
    }

    #[test]
    fn cuts_frames_pictures_markers_and_sensors() {
        let tmp = std::env::temp_dir().join(format!("isotherm-excerpt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let src = tmp.join("sessions/m1");
        session(&src);
        let o = Options { from_ms: Some(1_000_200), to_ms: Some(1_000_600), every: 2, pictures: true, sound: false, sensors: true, counts: true, numpy: true };
        let (key, dir) = create(&tmp, &src, &o).unwrap();
        assert_eq!(super::dir(&tmp, &key).as_deref(), Some(dir.as_path()));

        let meta = session::read_meta(&dir).unwrap();
        // Frames 102..106 in the range, every second: 102, 104, 106.
        assert_eq!(meta.frames, 3);
        assert_eq!(meta.record_every, 2);
        assert_eq!(meta.started_ms, 1_000_200);
        assert_eq!(meta.excerpt.as_ref().unwrap().of, "m1");
        assert_eq!(meta.orientation.len(), 2);
        let seqs: Vec<u32> = record::Reader::new(File::open(dir.join("frames.isr")).unwrap()).unwrap().map(|r| r.unwrap().seq).collect();
        assert_eq!(seqs, [102, 104, 106]);

        // Pictures of those frames, packed together, offsets pointing at them.
        let lines = read_lines(&dir.join("camera.jsonl")).unwrap();
        let jpg = fs::read(dir.join("camera.mjpg")).unwrap();
        assert_eq!(lines.len(), 3);
        for l in &lines {
            let (off, len) = (l["off"].as_u64().unwrap() as usize, l["len"].as_u64().unwrap() as usize);
            let i = (l["seq"].as_u64().unwrap() - 100) as u8;
            assert!(jpg[off..off + len].iter().all(|&b| b == i));
        }

        // Marker in the range kept, without its sound; the other one left out.
        let m = read_lines(&dir.join("markers.jsonl")).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0]["audio_deleted"], true);
        assert!(!dir.join("voice-1000250.webm").exists());
        assert_eq!(fs::read_to_string(dir.join("motion.csv")).unwrap().lines().count(), 2);
        assert!(dir.join("frames.npy").is_file() && dir.join("markers.csv").is_file() && dir.join("frames.csv").is_file());

        // Its archive imports as a measurement of its own.
        let a = crate::archive::Archive::plan(&dir).unwrap();
        let mut tar = Vec::new();
        a.write(0, a.len, &mut tar).unwrap();
        let id = session::import_tar(&tmp, &mut tar.as_slice()).unwrap();
        assert!(id.starts_with("m1_teil_"));
        let _ = fs::remove_dir_all(&tmp);
    }
}
