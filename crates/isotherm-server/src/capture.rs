//! Capture thread: reads frames from the camera (or the synthetic source),
//! encodes them in the wire format and broadcasts them to all clients.
//! Reconnects on its own when the camera is unplugged and plugged back in.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use isotherm_core::{flirone, record, synth, wire, ThermalFrame};
#[cfg(any(target_os = "linux", target_os = "android"))]
use isotherm_core::{UVC_HEIGHT, WIDTH};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::pipeline::Pipeline;
use crate::session::Camera;
#[cfg(any(target_os = "linux", target_os = "android"))]
use crate::v4l2::{self, Device};

pub type Packet = Arc<Vec<u8>>;

#[derive(Clone, Debug)]
pub enum Source {
    /// A specific V4L2 node (Linux), or part of the camera name (Windows).
    Device(PathBuf),
    /// Probe /dev/video* for the first node that accepts 256x384 YUYV
    /// (Windows: the 0bda:5830 camera, else any camera with that format).
    Auto,
    /// Synthetic frames, no hardware needed.
    Demo,
    /// Loop over a recorded session at its original pace.
    Replay(PathBuf),
    /// Direct USB access (usbdevfs) to the camera: a device node, or the
    /// first 0bda:5830 found.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    Usb(Option<PathBuf>),
    /// USB file descriptors handed over by the host app (Android), see [`usb_attach`].
    #[cfg(any(target_os = "linux", target_os = "android"))]
    UsbFd,
}

/// USB id of the thermal cameras.
pub const USB_VID: u16 = 0x0bda;
pub const USB_PID: u16 = 0x5830;

#[cfg(any(target_os = "linux", target_os = "android"))]
mod usb_slot {
    use std::os::fd::OwnedFd;
    use std::sync::{Condvar, Mutex};

    pub static SLOT: Mutex<(Option<OwnedFd>, u64)> = Mutex::new((None, 0));
    pub static CHANGED: Condvar = Condvar::new();
}

/// Hands a usbdevfs file descriptor of the camera to the capture thread
/// (the descriptor is duplicated; the caller keeps its own).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn usb_attach(fd: std::os::fd::RawFd) -> std::io::Result<()> {
    use std::os::fd::{BorrowedFd, OwnedFd};
    let owned: OwnedFd = unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
    let mut s = usb_slot::SLOT.lock().unwrap();
    s.0 = Some(owned);
    s.1 += 1;
    usb_slot::CHANGED.notify_all();
    Ok(())
}

/// The camera was unplugged or access was revoked.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn usb_detach() {
    let mut s = usb_slot::SLOT.lock().unwrap();
    s.0 = None;
    s.1 += 1;
    usb_slot::CHANGED.notify_all();
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub connected: bool,
    /// The camera brings its own picture of the visual scene (FLIR ONE): it
    /// comes as `ISJ1` packets on the WebSocket and is stored as camera.mjpg.
    pub picture: bool,
    /// How raw values were obtained, when not given by the camera itself.
    pub radiometry: Option<String>,
    /// Size of the thermal image (0 until the first frame).
    pub width: usize,
    pub height: usize,
    pub device: Option<String>,
    pub card: Option<String>,
    pub bus: Option<String>,
    /// USB identity of the camera, as it reports itself.
    pub usb: Option<crate::cameras::UsbInfo>,
    /// Which model it is (id of cameras.rs), if known.
    #[serde(skip)]
    pub kind: Option<crate::cameras::Kind>,
    /// What an InfiRay module says about itself and its measuring settings
    /// (infiray.rs), read once when it connects.
    pub module: Option<serde_json::Value>,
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
    pub analysis: Arc<crate::analysis::Cache>,
    pub storage: Arc<Mutex<crate::storage::Storage>>,
    /// Who records (see device.rs); in memory only until `serve` loads it.
    pub device: Arc<crate::device::Store>,
    /// Where the server saves downloads itself (desktop window), and how far.
    pub save_dir: Option<PathBuf>,
    pub saving: Arc<Mutex<crate::api::SaveState>>,
}

impl Shared {
    pub fn new(data_dir: PathBuf) -> Self {
        let (frames, _) = broadcast::channel(8);
        Self {
            frames,
            status: Arc::default(),
            pipeline: Arc::new(Mutex::new(Pipeline::new(&data_dir))),
            data_dir,
            analysis: Arc::default(),
            storage: Arc::default(),
            device: Arc::default(),
            save_dir: None,
            saving: Arc::default(),
        }
    }

    pub fn camera(&self) -> Camera {
        let s = self.status.lock().unwrap();
        Camera {
            device: s.device.clone(),
            card: s.card.clone(),
            bus: s.bus.clone(),
            radiometry: s.radiometry.clone(),
            usb: s.usb.clone(),
            model: s.kind.and_then(|k| crate::cameras::model(s.usb.as_ref(), k)),
            module: s.module.clone(),
        }
    }

    pub(crate) fn set_status(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) struct Counter {
    seq: u32,
    window_start: Instant,
    window_frames: u32,
}

impl Counter {
    pub(crate) fn new() -> Self {
        Self {
            seq: 0,
            window_start: Instant::now(),
            window_frames: 0,
        }
    }

    /// Sends a frame to all clients and the recording; returns its sequence
    /// number and time.
    pub(crate) fn publish(&mut self, shared: &Shared, raw: &ThermalFrame) -> (u32, u64) {
        self.seq = self.seq.wrapping_add(1);
        self.window_frames += 1;
        let t = now_ms();
        let shown = shared.pipeline.lock().unwrap().process(raw, self.seq, t);
        // Nobody listening is fine; the frame is simply dropped.
        let _ = shared
            .frames
            .send(Arc::new(wire::encode(&shown, self.seq, t)));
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
            (s.width, s.height) = (raw.width, raw.height);
            if let Some(fps) = fps {
                s.fps = fps;
            }
        });
        (self.seq, t)
    }

    /// A FLIR ONE frame: temperature to all clients and the recording, its
    /// picture after it (`ISJ1`, see [`picture_packet`]) and into the recording.
    pub(crate) fn publish_flir(&mut self, shared: &Shared, f: &flirone::Frame, r: &mut flirone::Radiometry) {
        let conv = r.update(f);
        // During the flat-field correction the image is the closed shutter.
        if !f.status.valid() {
            return;
        }
        let frame = r.convert(f);
        let (seq, t) = self.publish(shared, &frame);
        let mut p = shared.pipeline.lock().unwrap();
        let view = p.picture_view.clone();
        if let Some(rec) = p.recorder.as_mut() {
            rec.add_flir(seq, f, &conv, view.as_ref());
        }
        drop(p);
        if !f.jpeg.is_empty() {
            let _ = shared.frames.send(Arc::new(picture_packet(seq, t, &f.jpeg)));
        }
    }
}

/// Picture of a camera with its own visual camera, sent after the thermal
/// frame it belongs to: magic `ISJ1`, u32 sequence number, u64 time (ms),
/// then the JPEG (all little-endian).
pub fn picture_packet(seq: u32, time_ms: u64, jpeg: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + jpeg.len());
    out.extend_from_slice(b"ISJ1");
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&time_ms.to_le_bytes());
    out.extend_from_slice(jpeg);
    out
}

/// Streams from a FLIR ONE on a usbdevfs descriptor until it ends or `go_on`
/// says stop; returns why it ended.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn run_flir(fd: std::os::fd::OwnedFd, name: &str, shared: &Shared, counter: &mut Counter, go_on: &dyn Fn() -> bool) -> String {
    let usb = crate::uvc::usb_info(std::os::fd::AsRawFd::as_raw_fd(&fd));
    let mut cam = match crate::flirone::FlirOne::open(fd) {
        Ok(c) => c,
        Err(e) => return format!("FLIR ONE: {e}"),
    };
    tracing::info!("streaming from FLIR ONE at {name}");
    shared.set_status(|s| {
        s.connected = true;
        s.picture = true;
        s.radiometry = Some(flirone::DESCRIPTION.into());
        s.device = Some(name.to_string());
        s.card = Some("FLIR ONE".into());
        s.bus = None;
        s.usb = usb;
        s.kind = Some(crate::cameras::Kind::FlirOne);
        s.error = None;
    });
    let mut r = flirone::Radiometry::default();
    // The flat-field correction takes a moment; FLIR's own timeout is longer.
    let res = cam.stream(Duration::from_secs(5), |f| {
        counter.publish_flir(shared, &f, &mut r);
        go_on()
    });
    match res {
        Ok(()) => "camera changed".into(),
        Err(e) => e.to_string(),
    }
}

pub fn spawn(source: Source, shared: Shared) {
    std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || match source {
            Source::Demo => run_demo(&shared),
            Source::Replay(dir) => run_replay(&dir, &shared),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            Source::Usb(path) => run_usb(UsbFrom::Path(path), &shared),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            Source::UsbFd => run_usb(UsbFrom::Slot, &shared),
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
        Ok(b) => b
            .chunks_exact(isotherm_core::UVC_FRAME_BYTES)
            .filter_map(|c| ThermalFrame::from_uvc(c).ok())
            .collect(),
        Err(e) => {
            shared.set_status(|s| s.error = Some(format!("{}: {e}", path.display())));
            return;
        }
    };
    if frames.is_empty() {
        shared.set_status(|s| {
            s.error = Some(format!("{}: no complete 256x384 frame", path.display()))
        });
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

/// Loops over a FLIR ONE dump (bulk data of endpoint 0x85 as read) at about 9 fps.
fn run_flir_dump(data: &[u8], path: &std::path::Path, shared: &Shared) {
    let frames = flirone::Parser::new().push(data);
    if frames.is_empty() {
        shared.set_status(|s| s.error = Some(format!("{}: no complete FLIR ONE frame", path.display())));
        return;
    }
    shared.set_status(|s| {
        s.connected = true;
        s.picture = true;
        s.radiometry = Some(flirone::DESCRIPTION.into());
        s.device = Some(format!("replay:{}", path.display()));
        s.card = Some("FLIR ONE (Aufzeichnung)".into());
    });
    let mut counter = Counter::new();
    let mut r = flirone::Radiometry::default();
    for f in frames.iter().cycle() {
        counter.publish_flir(shared, f, &mut r);
        std::thread::sleep(Duration::from_millis(115));
    }
}

fn run_replay(dir: &std::path::Path, shared: &Shared) {
    if dir.is_file() {
        if let Ok(data) = std::fs::read(dir) {
            if data.windows(4).take(1 << 20).any(|w| w == flirone::MAGIC) && data.len() % isotherm_core::UVC_FRAME_BYTES != 0 {
                return run_flir_dump(&data, dir, shared);
            }
        }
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

#[cfg(any(target_os = "linux", target_os = "android"))]
fn candidates(source: &Source) -> Vec<PathBuf> {
    match source {
        Source::Device(p) => vec![p.clone()],
        _ => {
            let mut v: Vec<PathBuf> = std::fs::read_dir("/dev")
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("video"))
                })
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

#[cfg(any(target_os = "linux", target_os = "android"))]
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

#[cfg(windows)]
fn run_camera(source: Source, shared: &Shared) {
    let filter = match source {
        Source::Device(p) => Some(p.to_string_lossy().into_owned()),
        _ => None,
    };
    crate::msmf::run(filter, shared)
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn run_camera(_: Source, shared: &Shared) {
    shared.set_status(|s| s.error = Some("camera access is not supported on this system".into()));
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn run_camera(source: Source, shared: &Shared) {
    let mut counter = Counter::new();
    let mut last_error = String::new();
    loop {
        // The FLIR ONE is no video device: read it over USB when it is there.
        if matches!(source, Source::Auto) {
            if let Some(path) = crate::uvc::find_device(flirone::VID, flirone::PID) {
                let err = match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                    Ok(f) => run_flir(f.into(), &path.display().to_string(), shared, &mut counter, &|| true),
                    Err(e) => format!("FLIR ONE {}: {e} (udev-Regel installiert?)", path.display()),
                };
                if err != last_error {
                    tracing::warn!("FLIR ONE: {err}");
                    last_error = err.clone();
                }
                shared.set_status(|s| *s = Status { frames: s.frames, error: Some(err), ..Default::default() });
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        }
        let (path, mut dev) = match open_any(&source) {
            Ok(x) => x,
            Err(e) => {
                if e != last_error {
                    tracing::warn!("camera not available: {e}");
                    last_error = e.clone();
                }
                shared.set_status(|s| {
                    *s = Status {
                        frames: s.frames,
                        error: Some(e),
                        ..Default::default()
                    };
                });
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        last_error.clear();
        tracing::info!(
            "streaming from {} ({}, {}, driver {})",
            path.display(),
            dev.info.card,
            dev.info.bus,
            dev.info.driver
        );
        shared.set_status(|s| {
            s.connected = true;
            s.device = Some(path.display().to_string());
            s.card = Some(dev.info.card.clone());
            s.bus = Some(dev.info.bus.clone());
            s.usb = crate::uvc::usb_info_sysfs(&path);
            s.kind = Some(crate::cameras::Kind::Uvc256);
            s.module = None;
            s.error = None;
        });
        let module = crate::infiray::read_v4l2(shared.status.lock().unwrap().usb.as_ref());
        shared.set_status(|s| s.module = module);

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
            *s = Status {
                frames: s.frames,
                error: Some(err),
                ..Default::default()
            };
        });
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
enum UsbFrom {
    Path(Option<PathBuf>),
    Slot,
}

/// Streams via usbdevfs; waits for the camera and reconnects on its own.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn run_usb(from: UsbFrom, shared: &Shared) {
    use crate::uvc;
    use std::os::fd::OwnedFd;

    let mut counter = Counter::new();
    let mut seen_gen = 0u64;
    loop {
        let (fd, name): (OwnedFd, String) = match &from {
            UsbFrom::Path(p) => {
                let path = p
                    .clone()
                    .or_else(|| uvc::find_device(USB_VID, USB_PID))
                    .or_else(|| uvc::find_device(flirone::VID, flirone::PID));
                let Some(path) = path else {
                    shared.set_status(|s| {
                        *s = Status {
                            frames: s.frames,
                            error: Some("camera 0bda:5830 or FLIR ONE 09cb:1996 not found".into()),
                            ..Default::default()
                        }
                    });
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                };
                match std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&path)
                {
                    Ok(f) => (f.into(), path.display().to_string()),
                    Err(e) => {
                        shared.set_status(|s| {
                            *s = Status {
                                frames: s.frames,
                                error: Some(format!(
                                    "{}: {e} (udev rule installed?)",
                                    path.display()
                                )),
                                ..Default::default()
                            }
                        });
                        std::thread::sleep(Duration::from_secs(2));
                        continue;
                    }
                }
            }
            UsbFrom::Slot => {
                let mut s = usb_slot::SLOT.lock().unwrap();
                while s.0.is_none() || s.1 == seen_gen {
                    if s.0.is_none() {
                        drop(s);
                        shared.set_status(|st| {
                            *st = Status {
                                frames: st.frames,
                                error: Some("Kamera anstecken und Zugriff erlauben".into()),
                                ..Default::default()
                            }
                        });
                        s = usb_slot::SLOT.lock().unwrap();
                    }
                    s = usb_slot::CHANGED
                        .wait_timeout(s, Duration::from_secs(1))
                        .unwrap()
                        .0;
                }
                seen_gen = s.1;
                match s.0.as_ref().map(|f| f.try_clone()) {
                    Some(Ok(f)) => (f, "usb".into()),
                    _ => continue,
                }
            }
        };

        if crate::flirone::usb_id(std::os::fd::AsRawFd::as_raw_fd(&fd)) == Some((flirone::VID, flirone::PID)) {
            let slot = matches!(from, UsbFrom::Slot);
            let go_on = || !slot || usb_slot::SLOT.lock().unwrap().1 == seen_gen;
            let err = run_flir(fd, &name, shared, &mut counter, &go_on);
            tracing::warn!("FLIR ONE stream ended: {err}");
            shared.set_status(|s| *s = Status { frames: s.frames, error: Some(err), ..Default::default() });
            std::thread::sleep(Duration::from_millis(500));
            if slot {
                let s = usb_slot::SLOT.lock().unwrap();
                if s.0.is_some() && s.1 == seen_gen {
                    seen_gen = seen_gen.wrapping_sub(1);
                }
            }
            continue;
        }
        let usb = uvc::usb_info(std::os::fd::AsRawFd::as_raw_fd(&fd));
        // Only reading; before streaming, so it cannot disturb the pictures.
        let module = crate::infiray::read_fd(std::os::fd::AsRawFd::as_raw_fd(&fd), usb.as_ref());
        let mut cam = match uvc::Camera::open(fd, WIDTH as u16, UVC_HEIGHT as u16) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("USB camera: {e}");
                shared.set_status(|s| {
                    *s = Status {
                        frames: s.frames,
                        error: Some(format!("USB: {e}")),
                        ..Default::default()
                    }
                });
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        shared.set_status(|s| {
            s.connected = true;
            s.device = Some(name.clone());
            s.card = Some("USB-Wärmebildkamera".into());
            s.bus = None;
            s.usb = usb.clone();
            s.kind = Some(crate::cameras::Kind::Uvc256);
            s.module = module.clone();
            s.error = None;
        });
        let res = cam.stream(Duration::from_secs(3), |buf| {
            match ThermalFrame::from_uvc(buf) {
                Ok(f) => {
                    counter.publish(shared, &f);
                }
                Err(e) => tracing::debug!("skipping frame: {e}"),
            }
            // Stop when the host app handed over a new descriptor.
            !matches!(from, UsbFrom::Slot) || usb_slot::SLOT.lock().unwrap().1 == seen_gen
        });
        drop(cam);
        let err = match res {
            Ok(()) => "camera changed".to_string(),
            Err(e) => e.to_string(),
        };
        tracing::warn!("USB stream ended: {err}");
        shared.set_status(|s| {
            *s = Status {
                frames: s.frames,
                error: Some(err),
                ..Default::default()
            }
        });
        std::thread::sleep(Duration::from_millis(500));
        if let UsbFrom::Slot = from {
            // Retry with the same descriptor (e.g. after a hiccup) unless it was revoked.
            let s = usb_slot::SLOT.lock().unwrap();
            if s.0.is_some() && s.1 == seen_gen {
                seen_gen = seen_gen.wrapping_sub(1);
            }
        }
    }
}
