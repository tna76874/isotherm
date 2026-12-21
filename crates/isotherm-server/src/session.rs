//! Measurement sessions: continuous recording of raw frames plus markers, stored as
//! one directory per session:
//!
//! ```text
//! <data>/sessions/2026-12-18_1530_pruefstand-2/
//!   session.json        metadata (name, notes, camera, device, projects, times, counts)
//!   frames.isr          raw frames, lossless (see isotherm_core::record)
//!   markers.jsonl       one JSON object per marker (room, finding, note)
//!   sensors.jsonl       phone sensors about once a second: orientation, GPS,
//!                       camera overlay alignment (only when sent by the app)
//!   flatfield-<seq>.bin flat-field correction active from frame <seq> on
//!   motion.csv          every sensor reading of the device (gyroscope,
//!                       accelerometer, pressure, light, ...), sensors.json
//!                       says which sensors there are
//!   camera.mjpg/.jsonl  camera picture of every frame (with a FLIR ONE: its own
//!                       visual camera, exactly the moment of the frame)
//!   phone.mjpg/.jsonl   with a FLIR ONE: pictures of the phone camera in full
//!                       resolution, for a closer look
//!   flirone.isr/.jsonl  with a FLIR ONE: its counts as delivered (80×60) and
//!                       per frame what the temperature conversion used
//!   frames.csv          one row per frame with everything known (derive.rs)
//!   README.md           what is in the folder, for people and agents
//! ```

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use chrono::{Local, TimeZone};
use isotherm_core::record::Writer;
use isotherm_core::ThermalFrame;
#[cfg(test)]
use isotherm_core::{HEIGHT, WIDTH};
use serde::{Deserialize, Serialize};

use crate::archive::size_field;

pub const FORMAT: &str = "isotherm-session/1";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Camera {
    pub device: Option<String>,
    pub card: Option<String>,
    pub bus: Option<String>,
    /// How the stored temperatures were computed, when the camera does not
    /// give temperatures itself (FLIR ONE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radiometry: Option<String>,
    /// USB identity as the camera reports it (vendor/product id, release,
    /// manufacturer, product, serial number), for proof of what was used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb: Option<crate::cameras::UsbInfo>,
    /// The model as far as known, with data sheet values, how temperatures
    /// come about and the sources (see cameras.rs, docs/kameras.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<serde_json::Value>,
    /// What the camera module itself reported when it connected: firmware,
    /// part and serial number, gain and its parameters for emissivity,
    /// reflected and air temperature, transmission and distance (infiray.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<serde_json::Value>,
}

/// The two kinds of pictures a measurement can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PicStream {
    /// Lies under the thermal image (camera.mjpg): the phone camera, or the
    /// FLIR ONE's own visual camera.
    Camera,
    /// With a FLIR ONE: the phone camera besides, in full resolution (phone.mjpg).
    Phone,
}

impl PicStream {
    pub fn files(self) -> (&'static str, &'static str) {
        match self {
            PicStream::Camera => ("camera.mjpg", "camera.jsonl"),
            PicStream::Phone => ("phone.mjpg", "phone.jsonl"),
        }
    }
}

/// How the camera's own picture lies under the thermal image (set by the live view).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PictureView {
    pub a: [f32; 4],
    pub b: [f32; 2],
    pub mode: String,
    pub strength: f32,
}

impl Default for PictureView {
    /// FLIR ONE before it was aligned: the thermal image in the middle of the
    /// wider visual picture. (The live view aligns it and sends the result.)
    fn default() -> Self {
        Self { a: [0.8, 0.0, 0.0, 0.8], b: [0.1, 0.1], mode: "blend".into(), strength: 0.4 }
    }
}

/// A project a measurement belongs to. The name goes along, so that another
/// device can show it even if it does not know the project yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRef {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// Where a measurement was recorded, and by whom.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Stays the same for one installation, also if the name changes.
    pub id: String,
    /// As set by the user, else the computer's or phone's name.
    pub name: String,
    /// The person measuring, if given.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub operator: String,
    /// Operating system and processor, e.g. "android aarch64".
    #[serde(default)]
    pub os: String,
    /// Phone model, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Isotherm version.
    #[serde(default)]
    pub app: String,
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
    /// How the image was shown while measuring (frames are stored as the
    /// sensor gives them). A new entry whenever it changed, e.g. because the
    /// phone was turned. Empty in recordings made before this was stored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orientation: Vec<Orientation>,
    /// Projects it belongs to; each project has its place in a Nextcloud.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectRef>,
    /// Recorded with; missing in measurements made before this was stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceInfo>,
    /// Set when this is part of another measurement (see excerpt.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<crate::excerpt::Excerpt>,
}

/// Upright view of the sensor image: mirrored first, then turned clockwise.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Orientation {
    /// Applies from this frame on.
    #[serde(default)]
    pub from_seq: u32,
    /// Clockwise quarter turns, 0 to 3.
    pub turn: u8,
    #[serde(default)]
    pub flip: bool,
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
    /// Voice note (kind "voice"): audio file in the session folder; the marker
    /// time is where speaking began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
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
    /// FLIR ONE counts as delivered, to flirone.isr.
    Counts(ThermalFrame, u32, u64),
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
    /// Frames recorded lately (sequence number, time): a camera picture is
    /// only stored for a frame that is in the recording.
    recent: std::collections::VecDeque<(u32, u64)>,
    /// All frames recorded, to give each one a camera picture in the end.
    recorded: Vec<(u32, u64)>,
    /// camera.mjpg (pictures one after another) and camera.jsonl (index);
    /// the same for phone.* (PicStream::Phone).
    camera: Option<(fs::File, fs::File, u64)>,
    phone: Option<(fs::File, fs::File, u64)>,
    /// Phone pictures can only be stored for frames still in `recent`; they
    /// come later than the camera's. Its own list of the frames.
    phone_recent: std::collections::VecDeque<(u32, u64)>,
    /// flirone.jsonl.
    flir_log: Option<BufWriter<fs::File>>,
}

/// Where a camera picture lies in camera.mjpg, and how it lies under the
/// thermal image of its frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraPic {
    /// Sequence number of the thermal frame it belongs to.
    pub seq: u32,
    pub time_ms: u64,
    /// Byte range in camera.mjpg.
    pub off: u64,
    pub len: u64,
    pub width: u32,
    pub height: u32,
    /// cam_uv = A·sensor_uv + b (A column-major): camera picture coordinates
    /// 0..1 of a point of the thermal sensor image (0..1, unturned).
    pub a: [f32; 4],
    pub b: [f32; 2],
    pub mode: String,
    pub strength: f32,
    /// Not 0: no picture was taken with this frame, so it refers to the
    /// closest one, taken this many milliseconds later (negative: earlier).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dt_ms: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// A frame without its own picture refers to the closest one at most this
/// far away. Longer gaps mean the camera was off.
const CAMERA_GAP_MS: u64 = 2000;

/// Index with one entry per recorded frame: frames without their own picture
/// refer to the closest one. `pics` and `frames` in order of time.
fn complete_camera(frames: &[(u32, u64)], pics: &[CameraPic]) -> Vec<CameraPic> {
    let mut next = 0;
    frames
        .iter()
        .filter_map(|&(seq, time)| {
            while next < pics.len() && pics[next].time_ms < time {
                next += 1;
            }
            let near = [next.checked_sub(1), Some(next)]
                .into_iter()
                .flatten()
                .filter_map(|i| pics.get(i))
                .min_by_key(|p| p.time_ms.abs_diff(time))?;
            if near.seq == seq {
                return Some(near.clone());
            }
            (near.time_ms.abs_diff(time) <= CAMERA_GAP_MS).then(|| CameraPic {
                seq,
                time_ms: time,
                dt_ms: near.time_ms as i64 - time as i64,
                ..near.clone()
            })
        })
        .collect()
}

pub fn local_time(ms: u64) -> String {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, false))
        .unwrap_or_default()
}

pub(crate) fn slug(name: &str) -> String {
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
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        data: &Path,
        name: &str,
        notes: &str,
        every: u32,
        camera: Camera,
        (width, height): (usize, usize),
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
        let mut writer = Writer::new(BufWriter::with_capacity(1 << 20, file), width, height)?;
        let counts_path = dir.join("flirone.isr");
        let mut counts: Option<Writer<BufWriter<File>>> = None;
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
            width,
            height,
            raw_to_celsius: "raw / 64 - 273.15".into(),
            record_every: every.max(1),
            frames: 0,
            bytes: 0,
            dropped: 0,
            markers: 0,
            flatfields: Vec::new(),
            orientation: Vec::new(),
            projects: Vec::new(),
            device: None,
            excerpt: None,
        };

        let counters = Arc::new(Mutex::new(Counters::default()));
        let (tx, rx) = sync_channel::<Job>(64);
        let c = counters.clone();
        let handle = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let mut since_flush = 0;
                for job in rx {
                    let (frame, seq, time_ms) = match job {
                        Job::Frame(f, s, t) => (f, s, t),
                        Job::Counts(f, s, t) => {
                            let res = match &mut counts {
                                Some(w) => w.write(&f, s, t),
                                None => File::create(&counts_path)
                                    .and_then(|file| Writer::new(BufWriter::with_capacity(1 << 18, file), f.width, f.height))
                                    .and_then(|mut w| w.write(&f, s, t).map(|_| counts = Some(w))),
                            };
                            if let Err(e) = res {
                                tracing::warn!("flirone.isr: {e}");
                            }
                            continue;
                        }
                    };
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
                if let Some(Err(e)) = counts.as_mut().map(|w| w.flush()) {
                    tracing::warn!("flirone.isr: {e}");
                }
            })?;

        let mut rec = Self {
            dir,
            meta,
            tx: Some(tx),
            writer: Some(handle),
            counters,
            every: every.max(1),
            recent: Default::default(),
            recorded: Vec::new(),
            camera: None,
            phone: None,
            phone_recent: Default::default(),
            flir_log: None,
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
        if self.recent.len() >= 512 {
            self.recent.pop_front();
        }
        self.recent.push_back((seq, time_ms));
        if self.phone_recent.len() >= 512 {
            self.phone_recent.pop_front();
        }
        self.phone_recent.push_back((seq, time_ms));
        self.recorded.push((seq, time_ms));
        if let Some(tx) = &self.tx {
            match tx.try_send(Job::Frame(frame.clone(), seq, time_ms)) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                    self.counters.lock().unwrap().dropped += 1;
                }
            }
        }
    }

    /// First recorded frame; every `record_every`-th from there is recorded.
    pub fn first_seq(&self) -> Option<u32> {
        self.recorded.first().map(|f| f.0)
    }

    /// Notes how the image is shown from frame `o.from_seq` on.
    pub fn set_orientation(&mut self, o: Orientation) -> io::Result<()> {
        let list = &mut self.meta.orientation;
        match list.last_mut() {
            Some(l) if l.turn == o.turn && l.flip == o.flip => return Ok(()),
            Some(l) if l.from_seq == o.from_seq => *l = o,
            _ => list.push(o),
        }
        self.write_meta()
    }

    /// Gives every recorded frame an entry in camera.jsonl (phone.jsonl).
    fn finish_camera(&mut self, stream: PicStream) -> io::Result<()> {
        let open = match stream {
            PicStream::Camera => self.camera.take(),
            PicStream::Phone => self.phone.take(),
        };
        if open.is_none() {
            return Ok(());
        }
        let index = stream.files().1;
        let path = self.dir.join(index);
        let mut pics: Vec<CameraPic> =
            fs::read_to_string(&path)?.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        pics.sort_by_key(|p| (p.time_ms, p.seq));
        let mut text = Vec::new();
        for p in complete_camera(&self.recorded, &pics) {
            serde_json::to_writer(&mut text, &p).map_err(io::Error::other)?;
            text.push(b'\n');
        }
        let tmp = self.dir.join(format!("{index}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(tmp, path)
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

    /// Stores the camera picture taken with frame `seq`. Ok(None): that frame
    /// is not in the recording (only every n-th is, or it is too old).
    pub fn add_camera(&mut self, jpeg: &[u8], pic: CameraPic) -> io::Result<Option<CameraPic>> {
        self.add_picture(PicStream::Camera, jpeg, pic)
    }

    /// Stores a picture of `stream` taken with frame `seq`, see add_camera.
    pub fn add_picture(&mut self, stream: PicStream, jpeg: &[u8], mut pic: CameraPic) -> io::Result<Option<CameraPic>> {
        let recent = match stream {
            PicStream::Camera => &mut self.recent,
            PicStream::Phone => &mut self.phone_recent,
        };
        let Some(&(_, time)) = recent.iter().find(|(s, _)| *s == pic.seq) else {
            return Ok(None);
        };
        // One picture per frame: a second one for the same frame is ignored.
        recent.retain(|(s, _)| *s != pic.seq);
        let slot = match stream {
            PicStream::Camera => &mut self.camera,
            PicStream::Phone => &mut self.phone,
        };
        if slot.is_none() {
            let (mjpg, jsonl) = stream.files();
            let data = OpenOptions::new().create(true).append(true).open(self.dir.join(mjpg))?;
            let index = OpenOptions::new().create(true).append(true).open(self.dir.join(jsonl))?;
            let len = data.metadata()?.len();
            *slot = Some((data, index, len));
        }
        let (data, index, end) = slot.as_mut().unwrap();
        pic.time_ms = time;
        pic.off = *end;
        pic.len = jpeg.len() as u64;
        data.write_all(jpeg)?;
        *end += pic.len;
        writeln!(index, "{}", serde_json::to_string(&pic).map_err(io::Error::other)?)?;
        Ok(Some(pic))
    }

    /// A FLIR ONE frame that was just pushed: its own picture into
    /// camera.mjpg, the counts as delivered into flirone.isr and what the
    /// conversion used into flirone.jsonl. Only for recorded frames.
    pub fn add_flir(&mut self, seq: u32, f: &isotherm_core::flirone::Frame, conv: &isotherm_core::flirone::Conversion, view: Option<&PictureView>) {
        let Some(&(_, time_ms)) = self.recent.iter().find(|(s, _)| *s == seq) else {
            return;
        };
        if let Some(tx) = &self.tx {
            // Lost with a full queue, like frames.
            let _ = tx.try_send(Job::Counts(f.counts_frame(), seq, time_ms));
        }
        if self.flir_log.is_none() {
            match OpenOptions::new().create(true).append(true).open(self.dir.join("flirone.jsonl")) {
                Ok(file) => self.flir_log = Some(BufWriter::new(file)),
                Err(e) => tracing::warn!("flirone.jsonl: {e}"),
            }
        }
        if let Some(w) = &mut self.flir_log {
            let mut line = serde_json::to_value(conv).unwrap_or_default();
            line["seq"] = seq.into();
            line["time_ms"] = time_ms.into();
            line["ffc_state"] = f.status.ffc_state.clone().into();
            let _ = writeln!(w, "{line}");
        }
        if f.jpeg.is_empty() {
            return;
        }
        let v = view.cloned().unwrap_or_default();
        let (width, height) = isotherm_core::flirone::jpeg_size(&f.jpeg).unwrap_or((0, 0));
        let pic = CameraPic { seq, time_ms, off: 0, len: 0, width, height, a: v.a, b: v.b, mode: v.mode, strength: v.strength, dt_ms: 0 };
        if let Err(e) = self.add_picture(PicStream::Camera, &f.jpeg, pic) {
            tracing::warn!("FLIR ONE picture: {e}");
        }
    }

    /// Appends sensor readings (motion.csv rows) sent by the page.
    pub fn add_motion(&mut self, rows: &str) -> io::Result<()> {
        let path = self.dir.join("motion.csv");
        let fresh = !path.exists();
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        if fresh {
            f.write_all(b"time_ms,sensor,v0,v1,v2,v3,v4,accuracy\n")?;
        }
        f.write_all(rows.as_bytes())
    }

    /// Which sensors the page records (sensors.json), unless the app wrote it.
    pub fn set_motion_info(&mut self, info: &serde_json::Value) -> io::Result<()> {
        fs::write(self.dir.join("sensors.json"), serde_json::to_vec_pretty(info).map_err(io::Error::other)?)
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
        // The pictures themselves are safe already; the recording still ends.
        for stream in [PicStream::Camera, PicStream::Phone] {
            if let Err(e) = self.finish_camera(stream) {
                tracing::error!("could not complete {}: {e}", stream.files().1);
            }
        }
        if let Some(Err(e)) = self.flir_log.take().map(|mut w| w.flush()) {
            tracing::warn!("flirone.jsonl: {e}");
        }
        self.meta.ended_ms = Some(now_ms);
        self.meta.ended = Some(local_time(now_ms));
        self.write_meta()?;
        if let Err(e) = crate::derive::write(&self.dir) {
            tracing::warn!("could not write frames.csv/README.md: {e}");
        }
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
        // Hidden directories are imports still being unpacked.
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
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

/// Changes name, notes and projects of a stored session (not the directory name).
pub fn update_meta(dir: &Path, name: Option<&str>, notes: Option<&str>, projects: Option<&[ProjectRef]>) -> io::Result<SessionMeta> {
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
    if let Some(p) = projects {
        meta.projects = clean_projects(p);
    }
    let json = serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?;
    let tmp = dir.join("session.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(tmp, dir.join("session.json"))?;
    Ok(meta)
}

/// Each project once, without empty ids.
pub fn clean_projects(p: &[ProjectRef]) -> Vec<ProjectRef> {
    let mut out: Vec<ProjectRef> = Vec::new();
    for p in p {
        let id = p.id.trim();
        if !id.is_empty() && out.iter().all(|o| o.id != id) {
            out.push(ProjectRef { id: id.into(), name: p.name.trim().into() });
        }
    }
    out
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

/// Appends a marker to a stored (not recording) session.
pub fn append_marker(dir: &Path, m: &Marker) -> io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(dir.join("markers.jsonl"))?;
    writeln!(f, "{}", serde_json::to_string(m).map_err(io::Error::other)?)?;
    f.sync_data()?;
    let mut meta = read_meta(dir)?;
    meta.markers += 1;
    let tmp = dir.join("session.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?)?;
    fs::rename(tmp, dir.join("session.json"))
}

/// Media files a session may hold besides the frames, with their type:
/// sound tracks `voice-<ms>.<ext>` and the camera pictures (`camera.mjpg`
/// with its index `camera.jsonl`). Anything else is refused.
pub fn media_mime(name: &str) -> Option<&'static str> {
    match name {
        "camera.jsonl" | "camera.orig.jsonl" | "sensors.jsonl" | "phone.jsonl" | "flirone.jsonl" => return Some("application/x-ndjson"),
        "transcript.json" | "ocr.json" | "sensors.json" => return Some("application/json"),
        "frames.csv" | "motion.csv" => return Some("text/csv; charset=utf-8"),
        "README.md" => return Some("text/markdown; charset=utf-8"),
        // Read in pieces (Range), one JPEG each.
        "camera.mjpg" | "phone.mjpg" => return Some("application/octet-stream"),
        _ => {}
    }
    if name.contains(['/', '\\', '\0']) || name.contains("..") {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let ms = |p: &str| stem.strip_prefix(p).is_some_and(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()));
    if ms("voice-") {
        Some(match ext {
            "webm" => "audio/webm",
            "ogg" => "audio/ogg",
            "m4a" | "mp4" => "audio/mp4",
            "aac" => "audio/aac",
            "wav" => "audio/wav",
            _ => return None,
        })
    } else {
        None
    }
}

/// Resolves a session id to its directory, refusing path tricks.
pub fn session_dir(data: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    let dir = sessions_dir(data).join(id);
    dir.join("session.json").is_file().then_some(dir)
}

/// Why an import was refused.
#[derive(Debug)]
pub enum ImportError {
    /// The same measurement (same id and start time) is already there.
    Exists(String),
    /// Not an Isotherm measurement archive.
    Invalid(String),
    Io(io::Error),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Exists(id) => write!(f, "Die Messung {id} ist schon vorhanden."),
            ImportError::Invalid(m) => write!(f, "Keine Isotherm-Messung: {m}"),
            ImportError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<io::Error> for ImportError {
    fn from(e: io::Error) -> Self {
        ImportError::Io(e)
    }
}

/// A plain file or directory name: no paths, nothing hidden.
pub(crate) fn plain_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with('.') && !n.contains(['/', '\\', ':', '\0'])
}

fn cstr(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// Unpacks a measurement archive (as written by the download: one folder with
/// the session's files) into the sessions folder. It shows up only when
/// complete; a failed import leaves nothing behind. Returns the session id.
pub fn import_tar(data: &Path, input: &mut impl Read) -> Result<String, ImportError> {
    let sessions = sessions_dir(data);
    fs::create_dir_all(&sessions)?;
    let tmp = sessions.join(format!(".import-{}-{}", std::process::id(), crate::capture::now_ms()));
    fs::create_dir_all(&tmp)?;
    let result = unpack(input, &tmp).and_then(|top| place(&sessions, &tmp, top));
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}

fn unpack(input: &mut impl Read, dir: &Path) -> Result<String, ImportError> {
    let bad = |m: &str| ImportError::Invalid(m.to_string());
    let incomplete = || bad("Archiv ist unvollständig (abgebrochener Download, oder es fehlt ein Teil)");
    let mut top: Option<String> = None;
    let mut header = [0u8; 512];
    loop {
        match input.read_exact(&mut header) {
            Ok(()) => {}
            // The end is marked by empty blocks: without them something is missing.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && top.is_some() => return Err(incomplete()),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(bad("Datei ist leer oder kein tar-Archiv")),
            Err(e) => return Err(e.into()),
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }
        if &header[257..262] != b"ustar" && top.is_none() && size_field(&header[124..136]).is_none() {
            return Err(bad("kein tar-Archiv"));
        }
        let size = size_field(&header[124..136]).ok_or_else(|| bad("beschädigter Eintrag"))?;
        let mut name = cstr(&header[0..100]);
        let prefix = cstr(&header[345..500]);
        if &header[257..262] == b"ustar" && !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let padded = size.div_ceil(512) * 512;
        match header[156] {
            b'0' | 0 => {
                let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
                let [folder, file] = parts[..] else {
                    return Err(bad(&format!("unerwarteter Eintrag {name}")));
                };
                if !plain_name(folder) || !plain_name(file) {
                    return Err(bad(&format!("unerlaubter Name {name}")));
                }
                match &top {
                    None => top = Some(folder.to_string()),
                    Some(t) if t != folder => return Err(bad("mehr als eine Messung im Archiv")),
                    _ => {}
                }
                let mut out = BufWriter::new(File::create(dir.join(file))?);
                let copied = io::copy(&mut input.by_ref().take(size), &mut out)?;
                out.flush()?;
                if copied < size {
                    return Err(incomplete());
                }
                io::copy(&mut input.by_ref().take(padded - size), &mut io::sink())?;
            }
            // Folders, pax headers: nothing to keep.
            b'5' | b'x' | b'g' => {
                io::copy(&mut input.by_ref().take(padded), &mut io::sink())?;
            }
            t => return Err(bad(&format!("nicht unterstützter Eintrag {name} (Typ {})", t as char))),
        }
    }
    let top = top.ok_or_else(|| bad("keine Dateien im Archiv"))?;
    if !dir.join("session.json").is_file() {
        return Err(bad("session.json fehlt"));
    }
    read_meta(dir).map_err(|e| bad(&format!("session.json unlesbar: {e}")))?;
    Ok(top)
}

/// Files of a stored session the analysis may write afterwards: the camera
/// transform (adjusted or aligned again), transcripts and recognised text.
pub fn writable(name: &str) -> bool {
    matches!(name, "camera.jsonl" | "camera.orig.jsonl" | "transcript.json" | "ocr.json")
}

/// Writes one of the `writable` files (whole, via a temporary file).
/// camera.orig.jsonl only once: it keeps the transform as recorded.
pub fn write_file(dir: &Path, name: &str, data: &[u8]) -> io::Result<bool> {
    if !writable(name) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "file not writable"));
    }
    let path = dir.join(name);
    if name == "camera.orig.jsonl" && path.exists() {
        return Ok(false);
    }
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, data)?;
    fs::rename(&tmp, &path)?;
    Ok(true)
}

/// Deletes a sound track (e.g. once it is transcribed). Its marker stays, with
/// `audio_deleted: true` instead of the file name.
pub fn delete_voice(dir: &Path, name: &str) -> io::Result<()> {
    let ok = name.starts_with("voice-") && media_mime(name).is_some();
    if !ok {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "not a sound track"));
    }
    let markers = dir.join("markers.jsonl");
    if let Ok(text) = fs::read_to_string(&markers) {
        let mut out = String::with_capacity(text.len());
        for line in text.lines() {
            match serde_json::from_str::<serde_json::Value>(line) {
                Ok(mut v) if v["audio"].as_str() == Some(name) => {
                    if let Some(o) = v.as_object_mut() {
                        o.remove("audio");
                        o.insert("audio_deleted".into(), true.into());
                    }
                    out.push_str(&v.to_string());
                }
                _ => out.push_str(line),
            }
            out.push('\n');
        }
        let tmp = dir.join("markers.jsonl.tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, &markers)?;
    }
    match fs::remove_file(dir.join(name)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Moves the unpacked session into place under a free id.
fn place(sessions: &Path, tmp: &Path, top: String) -> Result<String, ImportError> {
    let mut meta = read_meta(tmp)?;
    let mut id = top.clone();
    let mut n = 1;
    loop {
        let target = sessions.join(&id);
        if !target.exists() {
            break;
        }
        if read_meta(&target).is_ok_and(|o| o.started_ms == meta.started_ms) {
            return Err(ImportError::Exists(id));
        }
        // Another measurement under the same name (same second on two devices).
        n += 1;
        id = format!("{top}-{n}");
    }
    if meta.id != id {
        meta.id = id.clone();
        fs::write(tmp.join("session.json"), serde_json::to_vec_pretty(&meta).map_err(io::Error::other)?)?;
    }
    fs::rename(tmp, sessions.join(&id))?;
    // Older exports have no frames.csv / README.md yet (or an older one).
    if let Err(e) = crate::derive::write(&sessions.join(&id)) {
        tracing::warn!("import {id}: could not write frames.csv: {e}");
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_frame_gets_a_camera_picture() {
        let data = std::env::temp_dir().join(format!("isotherm-campics-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let mut rec = Recorder::start(&data, "", "", 2, Camera::default(), (WIDTH, HEIGHT), 1_000_000, None).unwrap();
        let frame = ThermalFrame { width: WIDTH, height: HEIGHT, raw: vec![19000; WIDTH * HEIGHT] };
        // Every 2nd of 25 fps; the camera goes off after 4 s.
        for i in 0..200u32 {
            rec.push(&frame, 10 + i, 1_000_000 + i as u64 * 40);
            let pic = CameraPic {
                seq: 10 + i,
                time_ms: 0,
                off: 0,
                len: 0,
                width: if i % 10 == 0 { 1280 } else { 640 },
                height: 480,
                a: [1.0, 0.0, 0.0, 1.0],
                b: [0.0; 2],
                mode: "blend".into(),
                strength: 0.5,
                dt_ms: 0,
            };
            // One frame without a picture now and then, none at the start.
            if (3..100).contains(&i) && i % 14 != 0 {
                let stored = rec.add_camera(&[0xff, 0xd8, i as u8], pic).unwrap();
                assert_eq!(stored.is_some(), i % 2 == 0, "only recorded frames");
            }
        }
        assert_eq!(rec.first_seq(), Some(10));
        rec.set_orientation(Orientation { from_seq: 10, turn: 1, flip: false }).unwrap();
        rec.set_orientation(Orientation { from_seq: 50, turn: 1, flip: false }).unwrap();
        rec.set_orientation(Orientation { from_seq: 90, turn: 2, flip: false }).unwrap();
        let dir = rec.dir.clone();
        rec.stop(1_010_000).unwrap();
        let meta = read_meta(&dir).unwrap();
        assert_eq!(meta.orientation.len(), 2, "only changes");
        assert_eq!(meta.orientation[1].from_seq, 90);

        let pics: Vec<CameraPic> = fs::read_to_string(dir.join("camera.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // Until 2 s after the last picture (frame 96; 98 has none): every recorded frame once.
        let want: Vec<u32> = (0..=146).step_by(2).map(|i| 10 + i).collect();
        assert_eq!(pics.iter().map(|p| p.seq).collect::<Vec<_>>(), want);
        let file = fs::read(dir.join("camera.mjpg")).unwrap();
        for p in &pics {
            let i = p.seq - 10;
            let own = (4..100).contains(&i) && i % 14 != 0;
            assert_eq!(p.dt_ms == 0, own, "frame {i}");
            let jpeg = &file[p.off as usize..(p.off + p.len) as usize];
            assert_eq!(jpeg[2] as i64, i as i64 + p.dt_ms / 40, "frame {i} shows that picture");
        }
        fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Haus Müller, EG / Küche"), "haus-mueller-eg-kueche");
        assert_eq!(slug("  "), "");
    }

    fn meta_json(id: &str, started_ms: u64) -> String {
        format!(
            r#"{{"format":"isotherm-session/1","id":"{id}","name":"Test","started":"x","started_ms":{started_ms},
            "ended":null,"ended_ms":null,"camera":{{}},"width":256,"height":192,"raw_to_celsius":"r/64-273.15",
            "record_every":1,"frames":0,"bytes":0,"dropped":0,"markers":0,"flatfields":[]}}"#
        )
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("isotherm-import-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A session folder on "device A", packed like the download.
    fn archive(id: &str, started_ms: u64) -> Vec<u8> {
        let src = tmpdir(&format!("src-{id}-{started_ms}")).join(id);
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("session.json"), meta_json(id, started_ms)).unwrap();
        fs::write(src.join("frames.isr"), vec![7u8; 1000]).unwrap();
        let mut tar = Vec::new();
        crate::archive::Archive::plan(&src).unwrap().write(0, u64::MAX, &mut tar).unwrap();
        tar
    }

    fn raw_entry(name: &str, body: &[u8]) -> Vec<u8> {
        let mut v = crate::archive::header(name, body.len() as u64, 0).to_vec();
        v.extend_from_slice(body);
        v.resize(v.len().div_ceil(512) * 512, 0);
        v
    }

    #[test]
    fn media_names() {
        assert_eq!(media_mime("voice-123.ogg"), Some("audio/ogg"));
        assert_eq!(media_mime("camera.mjpg"), Some("application/octet-stream"));
        assert_eq!(media_mime("camera.jsonl"), Some("application/x-ndjson"));
        for bad in ["frames.isr", "session.json", "voice-.ogg", "voice-1/../x.ogg", "video-12a.webm", "voice-1.exe", "x/camera.jsonl"] {
            assert_eq!(media_mime(bad), None, "{bad}");
        }
    }

    #[test]
    fn import_round_trip() {
        let data = tmpdir("rt");
        let tar = archive("2026-01-01_120000", 1000);
        let id = import_tar(&data, &mut &tar[..]).unwrap();
        assert_eq!(id, "2026-01-01_120000");
        let dir = session_dir(&data, &id).unwrap();
        assert_eq!(fs::read(dir.join("frames.isr")).unwrap(), vec![7u8; 1000]);
        assert_eq!(list(&data).len(), 1);
        // The same measurement again: refused, nothing changes.
        assert!(matches!(import_tar(&data, &mut &tar[..]), Err(ImportError::Exists(_))));
        // Another measurement with the same folder name: gets a new id.
        let other = archive("2026-01-01_120000", 2000);
        let id2 = import_tar(&data, &mut &other[..]).unwrap();
        assert_eq!(id2, "2026-01-01_120000-2");
        assert_eq!(read_meta(&session_dir(&data, &id2).unwrap()).unwrap().id, id2);
        assert_eq!(list(&data).len(), 2);
        // No leftovers.
        assert!(fs::read_dir(sessions_dir(&data)).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')));
    }

    #[test]
    fn import_refuses_bad_archives() {
        let data = tmpdir("bad");
        let cases: Vec<Vec<u8>> = vec![
            raw_entry("../evil/session.json", b"{}"),
            raw_entry("a/../../x", b"x"),
            raw_entry("a/b/c", b"x"),
            raw_entry("a/.hidden", b"x"),
            [raw_entry("a/session.json", meta_json("a", 1).as_bytes()), raw_entry("b/frames.isr", b"x")].concat(),
            raw_entry("a/frames.isr", b"x"), // no session.json
            raw_entry("a/session.json", b"not json"),
            b"hello, this is not a tar file".to_vec(),
            Vec::new(),
        ];
        for (i, c) in cases.iter().enumerate() {
            assert!(import_tar(&data, &mut &c[..]).is_err(), "case {i} accepted");
        }
        // Cut off in the middle (aborted download).
        let tar = archive("cut", 5);
        assert!(import_tar(&data, &mut &tar[..700]).is_err());
        // The last part is missing, cut exactly between two files.
        assert!(import_tar(&data, &mut &tar[..tar.len() - 1024]).is_err());
        assert!(list(&data).is_empty());
        assert!(fs::read_dir(sessions_dir(&data)).unwrap().next().is_none(), "leftovers");
    }
}
