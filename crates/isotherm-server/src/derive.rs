//! Files for people and agents who did not record the measurement: written
//! when a measurement ends (and when one is imported).
//!
//! - `frames.csv`: one row per thermal frame with everything known about that
//!   moment: temperatures, which way the image was shown, where the camera
//!   looked, tilt, movement, steps, height change and floor, light, GPS,
//!   camera picture.
//! - `README.md`: what is in the folder, units, axes, how to join the files.
//!
//! Inputs: frames.isr, session.json, motion.csv (sensor readings, see
//! SensorLogger.kt / motion.svelte.ts), sensors.jsonl, camera.jsonl,
//! markers.jsonl, sensors.json.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use crate::analysis;
use crate::session::{self, SessionMeta};

/// Metres per floor for the floor estimate.
const FLOOR_M: f64 = 3.0;

/// Readings of one sensor, in time order.
#[derive(Default)]
struct Series {
    t: Vec<u64>,
    v: Vec<[f64; 5]>,
}

impl Series {
    /// Index of the last reading at or before `t`.
    fn at(&self, t: u64) -> Option<usize> {
        let i = self.t.partition_point(|&x| x <= t);
        i.checked_sub(1)
    }
    /// The last reading at most `max_age` ms before `t`.
    fn recent(&self, t: u64, max_age: u64) -> Option<&[f64; 5]> {
        self.at(t).filter(|&i| t - self.t[i] <= max_age).map(|i| &self.v[i])
    }
    fn window(&self, from: u64, to: u64) -> &[[f64; 5]] {
        let a = self.t.partition_point(|&x| x < from);
        let b = self.t.partition_point(|&x| x <= to);
        &self.v[a..b]
    }
}

fn read_motion(dir: &Path) -> HashMap<String, Series> {
    let mut m: HashMap<String, Series> = HashMap::new();
    let Ok(text) = fs::read_to_string(dir.join("motion.csv")) else {
        return m;
    };
    let mut rows: Vec<(u64, &str, [f64; 5])> = Vec::new();
    for line in text.lines() {
        let mut f = line.split(',');
        let (Some(t), Some(name)) = (f.next().and_then(|t| t.parse::<u64>().ok()), f.next()) else {
            continue; // header or cut off
        };
        let mut v = [f64::NAN; 5];
        for (i, x) in f.take(5).enumerate() {
            v[i] = x.parse().unwrap_or(f64::NAN);
        }
        rows.push((t, name, v));
    }
    rows.sort_by_key(|r| r.0);
    for (t, name, v) in rows {
        let s = m.entry(name.to_string()).or_default();
        s.t.push(t);
        s.v.push(v);
    }
    m
}

/// Rotation matrix (row-major, device → earth: x east, y north, z up) of a
/// rotation-vector quaternion x, y, z[, w].
fn matrix(q: &[f64; 5]) -> Option<[f64; 9]> {
    let (x, y, z) = (q[0], q[1], q[2]);
    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
        return None;
    }
    let w = if q[3].is_finite() { q[3] } else { (1.0 - x * x - y * y - z * z).max(0.0).sqrt() };
    Some([
        1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w),
        2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w),
        2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y),
    ])
}

fn deg(r: f64) -> f64 {
    r.to_degrees()
}

fn compass(d: f64) -> f64 {
    (d % 360.0 + 360.0) % 360.0
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(v[v.len() / 2])
}

/// Number with up to `d` decimals, empty when unknown.
fn n(v: Option<f64>, d: usize) -> String {
    match v {
        Some(x) if x.is_finite() => {
            let s = format!("{x:.d$}");
            if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
        }
        _ => String::new(),
    }
}

struct Fix {
    t: u64,
    lat: f64,
    lon: f64,
    acc: Option<f64>,
}

fn read_jsonl(dir: &Path, name: &str) -> Vec<serde_json::Value> {
    fs::read_to_string(dir.join(name))
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// What `derive` found, for the README.
#[derive(Default)]
struct Summary {
    frames: usize,
    sensors: Vec<String>,
    floors: Option<(i64, i64)>,
    height: Option<(f64, f64)>,
    steps: Option<f64>,
    moving_share: Option<f64>,
    gps: bool,
    camera: usize,
    speech: usize,
    texts: Vec<String>,
}

fn frames_csv(dir: &Path, meta: &SessionMeta) -> io::Result<(String, Summary)> {
    let mut idx = analysis::Index::open(dir)?;
    idx.refresh()?;
    let entries = &idx.entries;
    let motion = read_motion(dir);
    let mut sum = Summary { frames: entries.len(), ..Default::default() };
    let mut names: Vec<String> = motion.keys().cloned().collect();
    names.sort();
    sum.sensors = names;

    let get = |k: &str| motion.get(k).filter(|s| !s.t.is_empty());
    let rot = get("rotation_vector").or_else(|| get("game_rotation_vector")).or_else(|| get("geomagnetic_rotation_vector"));
    let rot_absolute = get("rotation_vector").is_some() || get("geomagnetic_rotation_vector").is_some();
    let lin = get("linear_acceleration");
    let acc = get("accelerometer");
    let grav = get("gravity");
    let steps_det = get("step_detector");
    let steps_cnt = get("step_counter");
    let pressure = get("pressure");
    let light = get("light");
    let prox = get("proximity");
    let temp = get("ambient_temperature");
    let hum = get("relative_humidity");

    let start = meta.started_ms;
    let p0 = pressure.and_then(|p| median(p.window(start.saturating_sub(2000), start + 1500).iter().map(|v| v[0]).collect()))
        .or_else(|| pressure.and_then(|p| p.v.first().map(|v| v[0])));
    let steps0 = steps_cnt.and_then(|s| s.v.first().map(|v| v[0]));

    // GPS and screen angle from the page's log (about once a second).
    let mut fixes: Vec<Fix> = Vec::new();
    let mut angles: Vec<(u64, f64)> = Vec::new();
    for v in read_jsonl(dir, "sensors.jsonl") {
        let t = v["server_ms"].as_u64().or(v["time_ms"].as_u64()).unwrap_or(0);
        if let (Some(lat), Some(lon)) = (v["gps"]["lat"].as_f64(), v["gps"]["lon"].as_f64()) {
            fixes.push(Fix { t, lat, lon, acc: v["gps"]["accuracy"].as_f64() });
        }
        if let Some(a) = v["screen_angle"].as_f64() {
            angles.push((t, a));
        }
    }
    sum.gps = !fixes.is_empty();
    let cams: HashMap<u64, serde_json::Value> = read_jsonl(dir, "camera.jsonl")
        .into_iter()
        .filter_map(|v| Some((v["seq"].as_u64()?, v)))
        .collect();
    sum.camera = cams.len();

    // What was said (transcript.json) and text read in the camera pictures (ocr.json).
    let mut speech: Vec<(u64, u64, String)> = Vec::new();
    if let Ok(t) = fs::read_to_string(dir.join("transcript.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
            for tr in v["tracks"].as_array().into_iter().flatten() {
                for sg in tr["segments"].as_array().into_iter().flatten() {
                    if let (Some(a), Some(b), Some(x)) = (sg["start_ms"].as_u64(), sg["end_ms"].as_u64(), sg["text"].as_str()) {
                        speech.push((a, b.max(a), x.to_string()));
                    }
                }
            }
        }
    }
    speech.sort_by_key(|x| x.0);
    sum.speech = speech.len();
    let mut ocr_at: HashMap<u64, Vec<String>> = HashMap::new();
    if let Ok(t) = fs::read_to_string(dir.join("ocr.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
            for l in v["lines"].as_array().into_iter().flatten() {
                if let (Some(seq), Some(x)) = (l["seq"].as_u64(), l["text"].as_str()) {
                    ocr_at.entry(seq).or_default().push(x.to_string());
                }
            }
            sum.texts = v["texts"].as_array().into_iter().flatten().filter_map(|t| t["text"].as_str().map(str::to_string)).collect();
        }
    }
    let csv_text = |s: &str| {
        let s = s.replace(['\n', '\r'], " ");
        if s.contains([',', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
    };

    let mut out = String::from(
        "seq,time_ms,t_s,min_c,mean_c,max_c,view_turn,view_flip,screen_angle,\
         camera_heading_deg,camera_elevation_deg,azimuth_deg,pitch_deg,roll_deg,heading_absolute,\
         moving,motion_rms_ms2,steps,pressure_hpa,rel_height_m,floor_est,\
         light_lx,proximity_cm,air_temp_c,humidity_pct,lat,lon,gps_accuracy_m,camera_pic,speech,text_in_picture\n",
    );
    let mut floor = 0i64;
    let (mut fmin, mut fmax) = (0i64, 0i64);
    let (mut hmin, mut hmax) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut moving_frames = 0usize;
    let mut steps_last = None;
    for e in entries {
        let t = e.time_ms;
        let c = |raw: f64| raw / 64.0 - 273.15;
        let o = meta.orientation.iter().rev().find(|o| o.from_seq <= e.seq).or(meta.orientation.first());
        let angle = angles.iter().rev().find(|a| a.0 <= t).map(|a| a.1);

        // Where the device points (Android's conventions, see README).
        let r = rot.and_then(|s| s.recent(t, 1000)).and_then(matrix);
        let (mut az, mut pitch, mut roll, mut ch, mut ce) = (None, None, None, None, None);
        if let Some(r) = r {
            pitch = Some(deg((-r[7]).clamp(-1.0, 1.0).asin()));
            // Upright the top edge points up: no compass direction.
            if pitch.unwrap().abs() < 80.0 {
                az = Some(compass(deg(r[1].atan2(r[4]))));
            }
            roll = Some(deg((-r[6]).atan2(r[8])));
            // Back camera: along −z of the device.
            let (east, north, up) = (-r[2], -r[5], -r[8]);
            ch = Some(compass(deg(east.atan2(north))));
            ce = Some(deg(up.clamp(-1.0, 1.0).asin()));
        }

        // Movement: acceleration without gravity, RMS over the last second.
        let rms = if let Some(l) = lin {
            let w = l.window(t.saturating_sub(1000), t);
            (!w.is_empty()).then(|| (w.iter().map(|v| v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sum::<f64>() / w.len() as f64).sqrt())
        } else if let Some(a) = acc {
            let w = a.window(t.saturating_sub(1000), t);
            let g = grav.and_then(|g| g.recent(t, 1000)).copied();
            (w.len() > 2).then(|| {
                let mean = |i: usize| w.iter().map(|v| v[i]).sum::<f64>() / w.len() as f64;
                let m = g.unwrap_or([mean(0), mean(1), mean(2), 0.0, 0.0]);
                (w.iter().map(|v| (0..3).map(|i| (v[i] - m[i]).powi(2)).sum::<f64>()).sum::<f64>() / w.len() as f64).sqrt()
            })
        } else {
            None
        };
        let steps = if let Some(s) = steps_det {
            Some(s.t.partition_point(|&x| x <= t) as f64)
        } else {
            steps_cnt.and_then(|s| s.recent(t, u64::MAX)).zip(steps0).map(|(v, s0)| v[0] - s0)
        };
        let stepped = steps.is_some() && steps != steps_last && steps_last.is_some();
        steps_last = steps;
        let moving = match (rms, steps) {
            (None, None) => None,
            _ => Some(rms.unwrap_or(0.0) > 0.35 || stepped),
        };
        if moving == Some(true) {
            moving_frames += 1;
        }

        // Height from air pressure, smoothed over 4 s; floors with hysteresis.
        let p = pressure.and_then(|s| median(s.window(t.saturating_sub(2000), t + 2000).iter().map(|v| v[0]).collect()));
        let h = p.zip(p0).map(|(p, p0)| 44330.0 * (1.0 - (p / p0).powf(0.190_263)));
        if let Some(h) = h {
            let target = (h / FLOOR_M).round() as i64;
            if target != floor && (h - target as f64 * FLOOR_M).abs() < FLOOR_M * 0.35 {
                floor = target;
            }
            fmin = fmin.min(floor);
            fmax = fmax.max(floor);
            hmin = hmin.min(h);
            hmax = hmax.max(h);
        }

        let one = |s: Option<&Series>, age: u64| s.and_then(|s| s.recent(t, age)).map(|v| v[0]);
        let fix = fixes.iter().rev().find(|f| f.t <= t && t - f.t <= 30_000);
        let cam = cams.get(&(e.seq as u64)).map(|v| {
            let dt = v["dt_ms"].as_i64().unwrap_or(0);
            let size = format!("{}x{}", v["width"], v["height"]);
            if dt == 0 { size } else { format!("{size}@{dt:+}ms") }
        });
        let said = speech.iter().rev().find(|x| x.0 <= t && t <= x.1).map(|x| csv_text(&x.2)).unwrap_or_default();
        let read = ocr_at.get(&(e.seq as u64)).map(|v| csv_text(&v.join(" | "))).unwrap_or_default();

        let _ = writeln!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            e.seq,
            t,
            n(Some((t as f64 - start as f64) / 1000.0), 3),
            n(Some(c(e.min as f64)), 2),
            n(Some(c(e.mean as f64)), 2),
            n(Some(c(e.max as f64)), 2),
            o.map(|o| o.turn.to_string()).unwrap_or_default(),
            o.map(|o| (o.flip as u8).to_string()).unwrap_or_default(),
            n(angle, 0),
            n(ch, 1),
            n(ce, 1),
            n(az, 1),
            n(pitch, 1),
            n(roll, 1),
            if r.is_some() { (rot_absolute as u8).to_string() } else { String::new() },
            moving.map(|m| (m as u8).to_string()).unwrap_or_default(),
            n(rms, 3),
            n(steps, 0),
            n(p, 2),
            n(h, 2),
            if h.is_some() { floor.to_string() } else { String::new() },
            n(one(light, 5000), 1),
            n(one(prox, 5000), 1),
            n(one(temp, 10_000), 1),
            n(one(hum, 10_000), 1),
            n(fix.map(|f| f.lat), 7),
            n(fix.map(|f| f.lon), 7),
            n(fix.and_then(|f| f.acc), 1),
            cam.unwrap_or_default(),
            said,
            read,
        );
    }
    if hmin.is_finite() {
        sum.floors = Some((fmin, fmax));
        sum.height = Some((hmin, hmax));
    }
    sum.steps = steps_last;
    if lin.is_some() || acc.is_some() || steps_det.is_some() || steps_cnt.is_some() {
        sum.moving_share = (!entries.is_empty()).then(|| moving_frames as f64 / entries.len() as f64);
    }
    Ok((out, sum))
}

fn readme(meta: &SessionMeta, dir: &Path, sum: &Summary) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "# Messung „{}“\n", meta.name);
    let _ = writeln!(s, "Thermal camera recording (256×192, Isotherm). Start {}, end {}.", meta.started, meta.ended.as_deref().unwrap_or("(not ended)"));
    let _ = writeln!(s, "{} frames, every {}. frame of the camera's 25 fps.", sum.frames, meta.record_every);
    if !meta.notes.trim().is_empty() {
        let _ = writeln!(s, "\nNotes: {}", meta.notes.trim());
    }
    if let Some(d) = &meta.device {
        let by = if d.operator.is_empty() { String::new() } else { format!(" by {}", d.operator) };
        let model = d.model.as_deref().map(|m| format!(", {m}")).unwrap_or_default();
        let _ = writeln!(s, "\nRecorded{by} on device „{}“ ({}{model}, Isotherm {}, device id {}).", d.name, d.os, d.app, d.id);
    }
    if !meta.projects.is_empty() {
        let names: Vec<&str> = meta.projects.iter().map(|p| if p.name.is_empty() { p.id.as_str() } else { p.name.as_str() }).collect();
        let _ = writeln!(s, "\nProjects: {}.", names.join(", "));
    }
    let mut facts = Vec::new();
    if let Some((lo, hi)) = sum.floors {
        facts.push(if lo == hi { "stayed on one floor (from air pressure)".to_string() } else { format!("floors {lo} to {hi} relative to the start (from air pressure)") });
    }
    if let Some((lo, hi)) = sum.height {
        facts.push(format!("height change {:.1} m to {:+.1} m", lo, hi));
    }
    if let Some(st) = sum.steps {
        facts.push(format!("{st:.0} steps"));
    }
    if let Some(m) = sum.moving_share {
        facts.push(format!("moving during {:.0} % of the frames", m * 100.0));
    }
    if sum.gps {
        facts.push("GPS positions recorded".into());
    }
    if sum.camera > 0 {
        facts.push(format!("camera picture for {} frames", sum.camera));
    }
    if sum.speech > 0 {
        facts.push(format!("{} transcribed speech segments", sum.speech));
    }
    if !sum.texts.is_empty() {
        facts.push(format!("{} texts read in the camera pictures", sum.texts.len()));
    }
    if !facts.is_empty() {
        let _ = writeln!(s, "\nAt a glance: {}.", facts.join("; "));
    }
    if !sum.sensors.is_empty() {
        let _ = writeln!(s, "\nSensors recorded: {}.", sum.sensors.join(", "));
    }
    let has = |f: &str| dir.join(f).exists();
    s.push_str("\n## Files\n\n");
    let files: &[(&str, &str)] = &[
        ("summary.md", "**The short version** (German): what was said, read and marked, in order of time, with temperatures."),
        ("frames.csv", "**Start here.** One row per thermal frame with everything known about that moment (columns below). Join with other files by `seq` or `time_ms`."),
        ("session.json", "Metadata: name, notes, start/end, recording `device` (id, name, person, system, app version), `projects`, `record_every`, halo corrections (`flatfields`), `orientation` (how the image was shown, from frame `from_seq` on), `camera` (`usb`: the camera's USB identity as it reports itself, serial number included; `model`: data sheet values, how temperatures come about, sources; `module`: firmware and measuring settings read from the camera itself, TC001 on Linux/Android), `excerpt` (if this is part of another measurement)."),
        ("frames.isr", "The thermal frames: raw 16-bit values, °C = raw / 64 − 273.15. Read with `isotherm export` (NumPy/CSV) or the Isotherm viewer."),
        ("markers.jsonl", "Markers set while measuring: places (`kind` \"location\"), marks, photos, sound tracks (`kind` \"voice\" with `audio`, `duration_ms`). `seq` = last frame before it."),
        ("motion.csv", "Every sensor reading: `time_ms,sensor,v0..v4,accuracy`. Sensors, units and value meaning: `sensors.json`."),
        ("sensors.json", "Which sensors the device has (name, vendor, range, resolution, unit, what v0..v4 mean) and the device axes."),
        ("sensors.jsonl", "About once a second from the page: `screen_angle`, `pose` (browser orientation), `gps`, `view_turn`, `camera` (alignment)."),
        ("camera.jsonl", "One line per frame: its camera picture in `camera.mjpg` (`off`, `len`), size, transform `a`,`b` (cam_uv = A·sensor_uv + b, A column-major, uv 0..1, sensor image unturned), `dt_ms` if it is the picture of a neighbouring frame."),
        ("camera.mjpg", "The camera pictures: JPEG files one after another. With a FLIR ONE these come from its own visual camera, taken together with each thermal frame."),
        ("phone.jsonl", "With a FLIR ONE: the phone camera's pictures besides (same fields as camera.jsonl; the transform is only a rough guess)."),
        ("phone.mjpg", "With a FLIR ONE: pictures of the phone camera in full resolution, for a closer look."),
        ("flirone.isr", "With a FLIR ONE: its 80×60 values as delivered (14-bit radiometric counts, same file format as frames.isr). Temperatures in frames.isr were computed from them, see `camera.radiometry` in session.json."),
        ("flirone.jsonl", "With a FLIR ONE, one line per frame: `offset` of the Planck curve used, the Lepton's own spot meter (`spot_c`) and the conversion there (`spot_conv_c`), sensor (`fpa_c`), housing and shutter temperatures, `ffc_state`."),
        ("frames.npy", "All frames of frames.isr in °C (NumPy float32, (N, height, width), halo correction applied), same order as frames.csv."),
        ("markers.csv", "Markers with `frame_index` into frames.npy."),
        ("analysis.json", "Spots and areas placed in the analysis."),
        ("transcript.json", "What was said, transcribed automatically (Whisper): `tracks[].segments[]` with `start_ms`, `end_ms` (absolute) and `text`. May contain mishearings."),
        ("ocr.json", "Text read automatically in the camera pictures (OCR): `lines[]` per picture (`seq`, `text`, `conf` %, `box` 0..1 of the picture; `source: \"phone\"` when read in phone.mjpg) and `texts[]` (each text once, with all frames it was seen on). May contain misreadings."),
        ("camera.orig.jsonl", "camera.jsonl as recorded, before the overlay was adjusted in the analysis."),
    ];
    for (f, what) in files {
        if has(f) || *f == "frames.csv" {
            let _ = writeln!(s, "- `{f}`: {what}");
        }
    }
    if fs::read_dir(dir).map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("voice-"))).unwrap_or(false) {
        s.push_str("- `voice-<ms>.*`: sound tracks (what was said while measuring), starting at server time <ms>.\n");
    }
    let sound = fs::read_dir(dir).map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("voice-"))).unwrap_or(false);
    if (sound && !has("transcript.json")) || ((has("camera.mjpg") || has("phone.mjpg")) && !has("ocr.json")) {
        s.push_str(
            r#"
## Not processed yet

Sound not transcribed or pictures not searched for text. This does it for a whole folder of measurements, locally, and writes `summary.md` (it deletes the sound tracks afterwards; add `--ton-behalten` to keep them):

```sh
curl -fsSL https://raw.githubusercontent.com/tna76874/isotherm/main/packaging/nachbereiten.sh | sh -s -- FOLDER
```
"#,
        );
    }
    s.push_str(
        r#"
## frames.csv

Empty cells: not known (sensor missing or no reading at that time).

| column | meaning |
|---|---|
| seq, time_ms | frame number and time (ms since 1970, same clock as all files) |
| t_s | seconds since the start of the measurement |
| min_c, mean_c, max_c | temperatures of the whole frame, °C (without halo correction) |
| view_turn, view_flip | how the frame was shown upright: mirror first if view_flip, then turn view_turn × 90° clockwise |
| screen_angle | how far the screen was turned (0, 90, 180, 270, counter-clockwise) |
| camera_heading_deg | compass direction the back camera (and the thermal camera next to it) looked at, 0 = north, 90 = east |
| camera_elevation_deg | how far the camera looked up (+) or down (−) from horizontal |
| azimuth_deg, pitch_deg, roll_deg | device orientation as Android reports it: azimuth of the device's top edge (empty when the device is nearly upright), pitch (−90 = upright) (tilt forward/back), roll (tilt sideways) |
| heading_absolute | 1: headings are relative to north (compass); 0: relative to where the measurement began (no compass) |
| moving | 1: the device moved (acceleration or a step in the last second) |
| motion_rms_ms2 | strength of the movement: RMS acceleration without gravity over the last second, m/s² |
| steps | steps counted since the start |
| pressure_hpa | air pressure, smoothed over 4 s |
| rel_height_m | height above the start, from air pressure (±0.5 m; weather changes slowly add drift) |
| floor_est | floor relative to the start (3 m per floor, changes only when clearly on another floor) |
| light_lx | ambient light at the front of the device |
| proximity_cm | something close to the front (often only near/far) |
| air_temp_c, humidity_pct | air temperature and humidity, if the device has sensors for it |
| lat, lon, gps_accuracy_m | last GPS position of the last 30 s |
| camera_pic | size of this frame's camera picture; `@+40ms`: picture of the frame taken 40 ms later |
| speech | what was being said at that moment (transcript.json) |
| text_in_picture | text read in this frame's camera picture (ocr.json), lines separated by ` \| ` |

## Axes and conventions

- Device axes (motion.csv): x to the right, y to the top, z out of the screen, phone held upright. The back camera looks along −z.
- `rotation_vector`: quaternion (x, y, z, w) turning device axes into earth axes x east, y north, z up.
- Thermal frames are stored as the sensor delivers them; `orientation` in session.json / view_turn in frames.csv say how to turn them upright.
- Typical questions: what was said / which labels were seen → speech, text_in_picture (or transcript.json, ocr.json); where was the camera pointing → camera_heading_deg/camera_elevation_deg; which room/floor → floor_est, markers.jsonl (places), steps; was the device held still → moving.
"#,
    );
    s
}

/// Writes frames.csv and README.md for a stored session.
pub fn write(dir: &Path) -> io::Result<()> {
    let meta = session::read_meta(dir)?;
    let (csv, sum) = frames_csv(dir, &meta)?;
    let tmp = dir.join("frames.csv.tmp");
    fs::write(&tmp, csv)?;
    fs::rename(&tmp, dir.join("frames.csv"))?;
    fs::write(dir.join("README.md"), readme(&meta, dir, &sum))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_from_quaternion() {
        // Phone upright, back camera looking north: device y up, z south.
        // That is a 90° turn about the east axis: q = (sin45°, 0, 0, cos45°).
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let r = matrix(&[s, 0.0, 0.0, s, f64::NAN]).unwrap();
        let (east, north, up) = (-r[2], -r[5], -r[8]);
        assert!((compass(deg(east.atan2(north))) - 0.0).abs() < 1e-6);
        assert!(deg(up.asin()).abs() < 1e-6);
        // Lying flat, screen up: camera looks down.
        let r = matrix(&[0.0, 0.0, 0.0, 1.0, f64::NAN]).unwrap();
        assert!((deg((-r[8]).asin()) + 90.0).abs() < 1e-6);
        // w left out (older phones): derived.
        assert!(matrix(&[s, 0.0, 0.0, f64::NAN, f64::NAN]).unwrap()[4].abs() < 1e-6);
    }
}
