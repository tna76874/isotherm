//! Capture thread: reads frames from the camera (or the synthetic source),
//! encodes them in the wire format and broadcasts them to all clients.
//! Reconnects on its own when the camera is unplugged and plugged back in.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use isotherm_core::{record, synth, wire, ThermalFrame, UVC_HEIGHT, WIDTH};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::pipeline::Pipeline;
use crate::session::Camera;
use crate::v4l2::{self, Device};

pub type Packet = Arc<Vec<u8>>;

#[derive(Clone, Debug)]
pub enum Source {
    /// A specific V4L2 node.
    Device(PathBuf),
    /// Probe /dev/video* for the first node that accepts 256x384 YUYV.
    Auto,
    /// Synthetic frames, no hardware needed.
    Demo,
    /// Loop over a recorded session at its original pace.
    Replay(PathBuf),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub connected: bool,
    pub device: Option<String>,
    pub card: Option<String>,
    pub bus: Option<String>,
    pub frames: u64,
    pub fps: f32,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct Shared {
    pub frames: broadcast::Sender<Packet>,
    pub status: Arc<Mutex<Status>>,
    pub pipeline: Arc<Mutex<Pipeline>>,
    pub data_dir: PathBuf,
}

impl Shared {
    pub fn new(data_dir: PathBuf) -> Self {
        let (frames, _) = broadcast::channel(4);
        Self {
            frames,
            status: Arc::default(),
            pipeline: Arc::new(Mutex::new(Pipeline::new(&data_dir))),
            data_dir,
        }
    }

    pub fn camera(&self) -> Camera {
        let s = self.status.lock().unwrap();
        Camera { device: s.device.clone(), card: s.card.clone(), bus: s.bus.clone() }
    }

    fn set_status(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

struct Counter {
    seq: u32,
    window_start: Instant,
    window_frames: u32,
}

impl Counter {
    fn new() -> Self {
        Self { seq: 0, window_start: Instant::now(), window_frames: 0 }
    }

    fn publish(&mut self, shared: &Shared, raw: &ThermalFrame) {
        self.seq = self.seq.wrapping_add(1);
        self.window_frames += 1;
        let t = now_ms();
        let shown = shared.pipeline.lock().unwrap().process(raw, self.seq, t);
        // Nobody listening is fine; the frame is simply dropped.
        let _ = shared.frames.send(Arc::new(wire::encode(&shown, self.seq, t)));
        let elapsed = self.window_start.elapsed();
        let fps = if elapsed >= Duration::from_secs(1) {
            let fps = self.window_frames as f32 / elapsed.as_secs_f32();
            self.window_start = Instant::now();
            self.window_frames = 0;
            Some(fps)
        } else {
            None
        };
        shared.set_status(|s| {
            s.frames += 1;
            if let Some(fps) = fps {
                s.fps = fps;
            }
        });
    }
}

pub fn spawn(source: Source, shared: Shared) {
    std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || match source {
            Source::Demo => run_demo(&shared),
            Source::Replay(dir) => run_replay(&dir, &shared),
            src => run_camera(src, &shared),
        })
        .expect("spawn capture thread");
}

fn run_demo(shared: &Shared) {
    shared.set_status(|s| {
        s.connected = true;
        s.device = Some("demo".into());
        s.card = Some("synthetic".into());
    });
    let mut counter = Counter::new();
    let start = Instant::now();
    loop {
        let frame = synth::frame(start.elapsed().as_secs_f32());
        counter.publish(shared, &frame);
        std::thread::sleep(Duration::from_millis(40));
    }
}

/// Loops over a raw UVC dump (`v4l2-ctl --stream-to`, concatenated frames) at 25 fps.
fn run_raw_dump(path: &std::path::Path, shared: &Shared) {
    let frames: Vec<ThermalFrame> = match std::fs::read(path) {
        Ok(b) => b.chunks_exact(isotherm_core::UVC_FRAME_BYTES).filter_map(|c| ThermalFrame::from_uvc(c).ok()).collect(),
        Err(e) => {
            shared.set_status(|s| s.error = Some(format!("{}: {e}", path.display())));
            return;
        }
    };
    if frames.is_empty() {
        shared.set_status(|s| s.error = Some(format!("{}: no complete 256x384 frame", path.display())));
        return;
    }
    shared.set_status(|s| {
        s.connected = true;
        s.device = Some(format!("replay:{}", path.display()));
        s.card = Some("raw dump".into());
    });
    let mut counter = Counter::new();
    for f in frames.iter().cycle() {
        counter.publish(shared, f);
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn run_replay(dir: &std::path::Path, shared: &Shared) {
    if dir.is_file() {
        return run_raw_dump(dir, shared);
    }
    let path = dir.join("frames.isr");
    shared.set_status(|s| {
        s.connected = true;
        s.device = Some(format!("replay:{}", dir.display()));
        s.card = Some("recording".into());
    });
    let mut counter = Counter::new();
    loop {
        let reader = match std::fs::File::open(&path)
            .and_then(|f| record::Reader::new(std::io::BufReader::new(f)))
        {
            Ok(r) => r,
            Err(e) => {
                shared.set_status(|s| s.error = Some(format!("{}: {e}", path.display())));
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let mut prev: Option<u64> = None;
        let mut any = false;
        for rec in reader {
            let Ok(rec) = rec else { break };
            any = true;
            if let Some(p) = prev {
                let gap = rec.time_ms.saturating_sub(p).min(1000);
                std::thread::sleep(Duration::from_millis(gap));
            }
            prev = Some(rec.time_ms);
            counter.publish(shared, &rec.frame);
        }
        if !any {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

fn candidates(source: &Source) -> Vec<PathBuf> {
    match source {
        Source::Device(p) => vec![p.clone()],
        _ => {
            let mut v: Vec<PathBuf> = std::fs::read_dir("/dev")
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("video")))
                .collect();
            v.sort_by_key(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n[5..].parse::<u32>().ok())
                    .unwrap_or(u32::MAX)
            });
            v
        }
    }
}

fn open_any(source: &Source) -> Result<(PathBuf, Device), String> {
    let mut errors = Vec::new();
    for path in candidates(source) {
        match Device::open(&path, WIDTH as u32, UVC_HEIGHT as u32, v4l2::YUYV) {
            Ok(dev) => return Ok((path, dev)),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    if errors.is_empty() {
        Err("no /dev/video* device found".into())
    } else {
        Err(errors.join("; "))
    }
}

fn run_camera(source: Source, shared: &Shared) {
    let mut counter = Counter::new();
    let mut last_error = String::new();
    loop {
        let (path, mut dev) = match open_any(&source) {
            Ok(x) => x,
            Err(e) => {
                if e != last_error {
                    tracing::warn!("camera not available: {e}");
                    last_error = e.clone();
                }
                shared.set_status(|s| {
                    *s = Status { frames: s.frames, error: Some(e), ..Default::default() };
                });
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        last_error.clear();
        tracing::info!("streaming from {} ({}, {}, driver {})", path.display(), dev.info.card, dev.info.bus, dev.info.driver);
        shared.set_status(|s| {
            s.connected = true;
            s.device = Some(path.display().to_string());
            s.card = Some(dev.info.card.clone());
            s.bus = Some(dev.info.bus.clone());
            s.error = None;
        });

        let mut timeouts = 0;
        let err = loop {
            match dev.next_frame(Duration::from_secs(1), ThermalFrame::from_uvc) {
                Ok(Some(Ok(frame))) => {
                    timeouts = 0;
                    counter.publish(shared, &frame);
                }
                // Short or partial frames happen now and then on USB; skip them.
                Ok(Some(Err(e))) => tracing::debug!("skipping frame: {e}"),
                Ok(None) => {
                    timeouts += 1;
                    if timeouts >= 3 {
                        break "no frames for 3 s".to_string();
                    }
                }
                Err(e) => break e.to_string(),
            }
        };
        tracing::warn!("camera stream ended: {err}");
        drop(dev);
        shared.set_status(|s| {
            *s = Status { frames: s.frames, error: Some(err), ..Default::default() };
        });
        std::thread::sleep(Duration::from_secs(1));
    }
}
