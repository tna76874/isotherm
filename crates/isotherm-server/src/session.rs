//! Measurement sessions: continuous recording of raw frames plus markers, stored as
//! one directory per session:
//!
//! ```text
//! <data>/sessions/2026-12-18_1530_pruefstand-2/
//!   session.json        metadata (name, notes, camera, times, counts)
//!   frames.isr          raw frames, lossless (see isotherm_core::record)
//!   markers.jsonl       one JSON object per marker (room, finding, note)
//!   sensors.jsonl       phone sensors about once a second: orientation, GPS,
//!                       camera overlay alignment (only when sent by the app)
//!   flatfield-<seq>.bin flat-field correction active from frame <seq> on
//! ```

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use chrono::{Local, TimeZone};
use isotherm_core::record::Writer;
use isotherm_core::{ThermalFrame, HEIGHT, WIDTH};
use serde::{Deserialize, Serialize};

pub const FORMAT: &str = "isotherm-session/1";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Camera {
    pub device: Option<String>,
    pub card: Option<String>,
    pub bus: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionMeta {
    pub format: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub started: String,
    pub started_ms: u64,
    pub ended: Option<String>,
    pub ended_ms: Option<u64>,
    pub camera: Camera,
    pub width: usize,
    pub height: usize,
    /// How raw values map to temperature.
    pub raw_to_celsius: String,
    /// Every n-th camera frame was recorded.
    pub record_every: u32,
    pub frames: u64,
    pub bytes: u64,
    /// Frames lost because the disk could not keep up.
    pub dropped: u64,
    pub markers: u64,
    /// Flat-field files in this directory, by the first frame they apply to.
    pub flatfields: Vec<FlatfieldRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlatfieldRef {
    pub from_seq: u32,
    pub file: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub time_ms: u64,
    pub time: String,
    /// Sequence number of the last frame before the marker.
    pub seq: u32,
    pub label: String,
    #[serde(default)]
    pub note: String,
    /// Free category, e.g. "location", "mark", "photo".
    #[serde(default)]
    pub kind: String,
    /// Phone sensors at that moment (orientation, GPS, …), as sent by the client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensors: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Counters {
    pub frames: u64,
    pub bytes: u64,
    pub dropped: u64,
    pub error: Option<String>,
}

enum Job {
    Frame(ThermalFrame, u32, u64),
}

/// A running recording. Frames go to a writer thread so a slow disk never
/// stalls the live view; if the queue fills up, frames are counted as dropped.
pub struct Recorder {
    pub dir: PathBuf,
    pub meta: SessionMeta,
    tx: Option<SyncSender<Job>>,
    writer: Option<JoinHandle<()>>,
    pub counters: Arc<Mutex<Counters>>,
    every: u32,
    seen: u64,
}

pub fn local_time(ms: u64) -> String {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, false))
        .unwrap_or_default()
}

fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        let c = match c {
            'ä' => "ae".into(),
            'ö' => "oe".into(),
            'ü' => "ue".into(),
            'ß' => "ss".into(),
            c if c.is_ascii_alphanumeric() => c.to_string(),
            _ => "-".into(),
        };
        s.push_str(&c);
    }
    let s: Vec<&str> = s.split('-').filter(|p| !p.is_empty()).collect();
    s.join("-").chars().take(40).collect()
}

pub fn sessions_dir(data: &Path) -> PathBuf {
    data.join("sessions")
}

impl Recorder {
    pub fn start(
        data: &Path,
        name: &str,
        notes: &str,
        every: u32,
        camera: Camera,
        now_ms: u64,
        flatfield: Option<(&[u8], u32)>,
    ) -> io::Result<Self> {
        let now = Local
            .timestamp_millis_opt(now_ms as i64)
            .single()
            .unwrap_or_else(Local::now);
        let mut id = now.format("%Y-%m-%d_%H%M%S").to_string();
        let s = slug(name);
        if !s.is_empty() {
            id = format!("{id}_{s}");
        }
        let dir = sessions_dir(data).join(&id);
        fs::create_dir_all(&dir)?;

        let file = File::create(dir.join("frames.isr"))?;
        let mut writer = Writer::new(BufWriter::with_capacity(1 << 20, file), WIDTH, HEIGHT)?;
        File::create(dir.join("markers.jsonl"))?;

        let meta = SessionMeta {
            format: FORMAT.into(),
            id,
            name: if name.trim().is_empty() {
                "Messung".into()
            } else {
                name.trim().into()
            },
            notes: notes.into(),
            started: local_time(now_ms),
            started_ms: now_ms,
            ended: None,
            ended_ms: None,
            camera,
            width: WIDTH,
            height: HEIGHT,
            raw_to_celsius: "raw / 64 - 273.15".into(),
            record_every: every.max(1),
            frames: 0,
            bytes: 0,
            dropped: 0,
            markers: 0,
            flatfields: Vec::new(),
        };

        let counters = Arc::new(Mutex::new(Counters::default()));
        let (tx, rx) = sync_channel::<Job>(64);
        let c = counters.clone();
        let handle = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let mut since_flush = 0;
                for job in rx {
                    let Job::Frame(frame, seq, time_ms) = job;
                    let res = writer.write(&frame, seq, time_ms).and_then(|_| {
                        since_flush += 1;
                        if since_flush >= 25 {
                            since_flush = 0;
                            writer.flush()
                        } else {
                            Ok(())
                        }
                    });
                    let mut c = c.lock().unwrap();
                    c.frames = writer.frames;
                    c.bytes = writer.bytes;
                    if let Err(e) = res {
                        tracing::error!("recording write failed: {e}");
                        c.error = Some(e.to_string());
                        break;
                    }
                }
                if let Err(e) = writer.flush() {
                    c.lock().unwrap().error = Some(e.to_string());
                }
            })?;

        let mut rec = Self {
            dir,
            meta,
            tx: Some(tx),
            writer: Some(handle),
            counters,
            every: every.max(1),
            seen: 0,
        };
        if let Some((bytes, seq)) = flatfield {
            rec.add_flatfield(bytes, seq);
        }
        rec.write_meta()?;
        tracing::info!("recording session {}", rec.dir.display());
        Ok(rec)
    }

    pub fn push(&mut self, frame: &ThermalFrame, seq: u32, time_ms: u64) {
        self.seen += 1;
        if (self.seen - 1) % self.every as u64 != 0 {
            return;
        }
        if let Some(tx) = &self.tx {
            match tx.try_send(Job::Frame(frame.clone(), seq, time_ms)) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                    self.counters.lock().unwrap().dropped += 1;
                }
            }
        }
    }

    /// Stores a flat-field that applies from frame `seq` on.
    pub fn add_flatfield(&mut self, bytes: &[u8], seq: u32) {
        let file = format!("flatfield-{seq}.bin");
        match fs::write(self.dir.join(&file), bytes) {
            Ok(()) => {
                self.meta.flatfields.push(FlatfieldRef {
                    from_seq: seq,
                    file,
                });
                let _ = self.write_meta();
            }
            Err(e) => tracing::error!("could not store flat-field in session: {e}"),
        }
    }

    pub fn add_marker(&mut self, m: &Marker) -> io::Result<()> {
        let mut f = OpenOptions::new()
            .append(true)
            .open(self.dir.join("markers.jsonl"))?;
        let line = serde_json::to_string(m).map_err(io::Error::other)?;
        writeln!(f, "{line}")?;
        f.sync_data()?;
        self.meta.markers += 1;
        self.write_meta()
    }

    /// Appends one line of phone sensor data (orientation, GPS, …).
    pub fn add_sensors(&mut self, line: &serde_json::Value) -> io::Result<()> {
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("sensors.jsonl"))?;
        let text = serde_json::to_string(line).map_err(io::Error::other)?;
        writeln!(f, "{text}")
    }

    fn sync_counters(&mut self) {
        let c = self.counters.lock().unwrap();
        self.meta.frames = c.frames;
        self.meta.bytes = c.bytes;
        self.meta.dropped = c.dropped;
    }

    pub fn write_meta(&mut self) -> io::Result<()> {
        self.sync_counters();
        let json = serde_json::to_vec_pretty(&self.meta).map_err(io::Error::other)?;
        let tmp = self.dir.join("session.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(tmp, self.dir.join("session.json"))
    }

    pub fn stop(mut self, now_ms: u64) -> io::Result<SessionMeta> {
        drop(self.tx.take());
        if let Some(h) = self.writer.take() {
            let _ = h.join();
        }
        self.meta.ended_ms = Some(now_ms);
        self.meta.ended = Some(local_time(now_ms));
        self.write_meta()?;
        tracing::info!(
            "session {} stopped: {} frames",
            self.meta.id,
            self.meta.frames
        );
        Ok(self.meta)
    }

    pub fn snapshot(&mut self) -> SessionMeta {
        self.sync_counters();
        self.meta.clone()
    }
}

pub fn read_meta(dir: &Path) -> io::Result<SessionMeta> {
    serde_json::from_slice(&fs::read(dir.join("session.json"))?).map_err(io::Error::other)
}

pub fn read_markers(dir: &Path) -> io::Result<Vec<Marker>> {
    let text = match fs::read_to_string(dir.join("markers.jsonl")) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

pub fn list(data: &Path) -> Vec<SessionMeta> {
    let mut v: Vec<SessionMeta> = fs::read_dir(sessions_dir(data))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let mut m = read_meta(&e.path()).ok()?;
            // Running sessions update session.json only now and then.
            m.bytes = m.bytes.max(dir_size(&e.path()));
            Some(m)
        })
        .collect();
    v.sort_by(|a, b| b.started_ms.cmp(&a.started_ms));
    v
}

/// Changes name and notes of a stored session (not the directory name).
pub fn update_meta(dir: &Path, name: Option<&str>, notes: Option<&str>) -> io::Result<SessionMeta> {
    let mut meta = read_meta(dir)?;
    if let Some(n) = name {
        let n = n.trim();
        meta.name = if n.is_empty() {
            "Messung".into()
        } else {
            n.into()
        };
    }
    if let Some(n) = notes {
        meta.notes = n.into();
    }
    let json = serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?;
    let tmp = dir.join("session.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(tmp, dir.join("session.json"))?;
    Ok(meta)
}

/// Total size of the files in a session directory.
pub fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Resolves a session id to its directory, refusing path tricks.
pub fn session_dir(data: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    let dir = sessions_dir(data).join(id);
    dir.join("session.json").is_file().then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Haus Müller, EG / Küche"), "haus-mueller-eg-kueche");
        assert_eq!(slug("  "), "");
    }
}
