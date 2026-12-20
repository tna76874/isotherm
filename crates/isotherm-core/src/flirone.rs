//! FLIR ONE (USB id 09cb:1996): frame stream, Lepton telemetry and the
//! radiometric conversion of its raw values to temperature.
//!
//! # Stream
//!
//! The camera sends on bulk endpoint 0x85 one record per frame:
//!
//! | offset | size | field                                            |
//! |--------|------|--------------------------------------------------|
//! | 0      | 4    | magic `EF BE 00 00`                              |
//! | 4      | 4    | version (1)                                      |
//! | 8      | 4    | frame size = thermal + jpeg + status             |
//! | 12     | 4    | thermal size (63 rows of 164 bytes)              |
//! | 16     | 4    | jpeg size                                        |
//! | 20     | 4    | status size                                      |
//! | 24     | 4    | checksum (not checked)                           |
//! | 28     | ...  | thermal, then the JPEG of the visual camera, then |
//! |        |      | a JSON status (shutter state and temperature)    |
//!
//! The thermal part is the Lepton's VoSPI output: rows of 82 little-endian
//! words, 2 header words (row id, CRC) and 80 values. Rows 0–59 are the image
//! (80×60), rows 60–62 the Lepton telemetry rows A, B and C.
//!
//! # Temperature
//!
//! The values are not temperatures but 14-bit radiometric counts of a Lepton
//! in radiometry mode (`ffcState: FFC_VALID_RAD`): proportional to the
//! radiance in the camera's band, with the camera's own temperature already
//! compensated. FLIR converts such counts with the Planck curve fitted to its
//! black-body calibration of the camera (the constants FLIR writes into every
//! radiometric picture as PlanckR1, PlanckB, PlanckF, PlanckO, PlanckR2):
//!
//! ```text
//! S = 4 · counts                         (14-bit counts → FLIR's 16-bit raw scale)
//! T = B / ln(R1 / (R2 · (S + O)) + F)    in Kelvin
//! S(T) = R1 / (R2 · (exp(B / T) − F)) − O
//! ```
//!
//! This is Planck's law of a black body, integrated over the camera's band
//! and condensed into the form `R / (exp(B/T) − F)` (B ≈ c₂/λ with the second
//! radiation constant c₂ = h·c/k = 14388 µm·K; B = 1427 K ↔ λ ≈ 10 µm); O is
//! the offset of the sensor signal, R1/R2 its gain.
//!
//! The constants are per camera. Without the camera's calibration file the
//! defaults are those of a FLIR ONE Gen 3 ([`Planck::FLIR_ONE_GEN3`]). The
//! Lepton however measures itself as well: its spot meter (telemetry row C)
//! gives the temperature of a 2×2 pixel area, computed with the Lepton's own
//! factory calibration. [`Radiometry`] uses it to anchor the offset of the
//! curve per frame. With the recording the module was tested on, the
//! curve's shape matches the spot meter to 0.03 K over 25–36 °C.
//!
//! The result is the apparent (black-body) temperature, emissivity 1, as the
//! spot meter's own settings in telemetry row B say (emissivity 8192 = 1.0).
//! [`Planck::object_signal`] gives the correction for another emissivity.

use crate::{celsius_to_raw, ThermalFrame};

pub const VID: u16 = 0x09cb;
pub const PID: u16 = 0x1996;
pub const WIDTH: usize = 80;
pub const HEIGHT: usize = 60;

pub const MAGIC: [u8; 4] = [0xef, 0xbe, 0x00, 0x00];
pub const HEADER_LEN: usize = 28;
/// Words per VoSPI row: id, CRC, 80 values.
const ROW_WORDS: usize = 82;
const ROW_BYTES: usize = ROW_WORDS * 2;
/// Image rows plus the three telemetry rows.
const ROWS: usize = HEIGHT + 3;

/// Lepton telemetry (rows A, B, C; 80 words each, without row headers).
#[derive(Clone, Debug, PartialEq)]
pub struct Telemetry {
    pub words: Vec<u16>,
}

/// Where the Lepton's spot meter measured and what it found (Kelvin).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotMeter {
    pub mean_k: f32,
    pub max_k: f32,
    pub min_k: f32,
    /// Inclusive pixel rectangle.
    pub row0: usize,
    pub col0: usize,
    pub row1: usize,
    pub col1: usize,
}

impl Telemetry {
    fn row(&self, r: usize) -> &[u16] {
        &self.words[r * 80..(r + 1) * 80]
    }

    fn kelvin(v: u16) -> Option<f32> {
        // 0 or nonsense: telemetry not filled in.
        (v > 10000 && v < 60000).then_some(v as f32 / 100.0)
    }

    /// Frame counter of the Lepton.
    pub fn frame_counter(&self) -> u32 {
        let a = self.row(0);
        a[20] as u32 | (a[21] as u32) << 16
    }

    /// Temperature of the sensor chip (focal plane array).
    pub fn fpa_k(&self) -> Option<f32> {
        Self::kelvin(self.row(0)[24])
    }

    /// Temperature of the Lepton's housing.
    pub fn housing_k(&self) -> Option<f32> {
        Self::kelvin(self.row(0)[26])
    }

    /// Sensor temperature at the last flat-field correction (shutter closed).
    pub fn fpa_at_ffc_k(&self) -> Option<f32> {
        Self::kelvin(self.row(0)[29])
    }

    /// Emissivity the Lepton's radiometry is set to (8192 = 1.0).
    pub fn emissivity(&self) -> f32 {
        self.row(1)[19] as f32 / 8192.0
    }

    /// The Lepton's own measurement of a small area, if valid.
    pub fn spot(&self) -> Option<SpotMeter> {
        let c = self.row(2);
        let (mean_k, max_k, min_k) = (Self::kelvin(c[50])?, Self::kelvin(c[51])?, Self::kelvin(c[52])?);
        let [row0, col0, row1, col1] = [c[54], c[55], c[56], c[57]].map(|v| v as usize);
        let ok = c[53] > 0 && row0 <= row1 && col0 <= col1 && row1 < HEIGHT && col1 < WIDTH && min_k <= mean_k && mean_k <= max_k;
        ok.then_some(SpotMeter { mean_k, max_k, min_k, row0, col0, row1, col1 })
    }
}

/// The JSON status after every frame, as far as needed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// "ON": image valid; "FFC": shutter closed or moving.
    pub shutter_state: String,
    /// Kelvin.
    pub shutter_temperature: Option<f32>,
    pub ffc_state: String,
}

impl Status {
    pub fn parse(text: &str) -> Self {
        Status {
            shutter_state: json_str(text, "shutterState").unwrap_or_default(),
            shutter_temperature: json_num(text, "shutterTemperature"),
            ffc_state: json_str(text, "ffcState").unwrap_or_default(),
        }
    }

    /// The image shows the scene (not the closed shutter).
    pub fn valid(&self) -> bool {
        self.shutter_state == "ON"
    }
}

fn json_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start();
    Some(rest)
}

fn json_str(text: &str, key: &str) -> Option<String> {
    let v = json_value(text, key)?.strip_prefix('"')?;
    Some(v[..v.find('"')?].to_string())
}

fn json_num(text: &str, key: &str) -> Option<f32> {
    let v = json_value(text, key)?;
    let end = v.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(v.len());
    v[..end].parse().ok()
}

/// One frame of the camera.
#[derive(Clone, Debug)]
pub struct Frame {
    /// 80×60 radiometric counts, row-major.
    pub counts: Vec<u16>,
    pub telemetry: Telemetry,
    /// Picture of the visual camera (JPEG, 1440×1080 on a Gen 3).
    pub jpeg: Vec<u8>,
    pub status: Status,
}

impl Frame {
    /// The counts as a frame (for storing them unchanged).
    pub fn counts_frame(&self) -> ThermalFrame {
        ThermalFrame { width: WIDTH, height: HEIGHT, raw: self.counts.clone() }
    }
}

/// Puts the bulk transfers of endpoint 0x85 together into frames.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    /// Bytes thrown away to find the next frame.
    pub skipped: u64,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some(i) = self.buf.windows(4).position(|w| w == MAGIC) else {
                let keep = self.buf.len().min(3);
                self.skipped += (self.buf.len() - keep) as u64;
                self.buf.drain(..self.buf.len() - keep);
                return out;
            };
            if i > 0 {
                self.skipped += i as u64;
                self.buf.drain(..i);
            }
            if self.buf.len() < HEADER_LEN {
                return out;
            }
            let h = |k: usize| u32::from_le_bytes(self.buf[4 * k..4 * k + 4].try_into().unwrap()) as usize;
            let (version, size, thermal, jpeg, status) = (h(1), h(2), h(3), h(4), h(5));
            let plausible = version == 1
                && size == thermal + jpeg + status
                && thermal % ROW_BYTES == 0
                && thermal >= ROWS * ROW_BYTES
                && jpeg < 4 << 20
                && status < 16 << 10;
            if !plausible {
                // The magic by chance inside other data.
                self.skipped += 1;
                self.buf.drain(..1);
                continue;
            }
            if self.buf.len() < HEADER_LEN + size {
                return out;
            }
            let body: Vec<u8> = self.buf.drain(..HEADER_LEN + size).skip(HEADER_LEN).collect();
            out.push(decode(&body, thermal, jpeg));
        }
    }
}

fn decode(body: &[u8], thermal: usize, jpeg: usize) -> Frame {
    let word = |row: usize, col: usize| {
        let o = row * ROW_BYTES + col * 2;
        u16::from_le_bytes([body[o], body[o + 1]])
    };
    let mut counts = Vec::with_capacity(WIDTH * HEIGHT);
    for y in 0..HEIGHT {
        counts.extend((0..WIDTH).map(|x| word(y, x + 2)));
    }
    let mut tele = Vec::with_capacity(3 * 80);
    for r in HEIGHT..ROWS {
        tele.extend((0..80).map(|x| word(r, x + 2)));
    }
    let text = String::from_utf8_lossy(&body[thermal + jpeg..]);
    Frame {
        counts,
        telemetry: Telemetry { words: tele },
        jpeg: body[thermal..thermal + jpeg].to_vec(),
        status: Status::parse(text.trim_end_matches(['\0', ' ', '\n', '\r'])),
    }
}

/// Planck constants of a FLIR calibration, in FLIR's 16-bit raw scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planck {
    pub r1: f64,
    pub b: f64,
    pub f: f64,
    pub o: f64,
    pub r2: f64,
}

impl Planck {
    /// From the metadata of a FLIR ONE Gen 3 picture (ExifTool forum,
    /// topic 16514): PlanckR1 16495.186, PlanckB 1426.9, PlanckF 1,
    /// PlanckO −1835, PlanckR2 0.011747577.
    pub const FLIR_ONE_GEN3: Planck = Planck { r1: 16495.186, b: 1426.9, f: 1.0, o: -1835.0, r2: 0.011747577 };

    /// Counts of the stream to FLIR's raw scale (14 → 16 bit).
    pub const COUNT_SCALE: f64 = 4.0;

    /// Signal of a black body at `kelvin`.
    pub fn signal(&self, kelvin: f64) -> f64 {
        self.r1 / (self.r2 * ((self.b / kelvin).exp() - self.f)) - self.o
    }

    /// Black-body temperature of a signal, in Kelvin (NaN outside the curve).
    pub fn kelvin(&self, signal: f64) -> f64 {
        self.b / (self.r1 / (self.r2 * (signal + self.o)) + self.f).ln()
    }

    /// Signal of the object alone, when it has emissivity `e` and reflects
    /// surroundings at `reflected_k` (FLIR's correction; atmosphere neglected).
    pub fn object_signal(&self, signal: f64, e: f64, reflected_k: f64) -> f64 {
        (signal - (1.0 - e) * self.signal(reflected_k)) / e
    }
}

/// Description of the conversion, for session.json.
pub const DESCRIPTION: &str = "FLIR ONE: T[K] = B / ln(R1 / (R2·(4·counts + O + dO)) + F), Planck constants of a FLIR ONE Gen 3 \
     (R1 16495.186, B 1426.9, F 1, O −1835, R2 0.011747577); dO per frame from the Lepton's own spot meter (telemetry), \
     see flirone.jsonl; emissivity 1. Stored as raw = T[K]·64.";

/// Converts frames to temperature, with the curve's offset anchored to the
/// Lepton's spot meter (smoothed over frames).
#[derive(Clone, Debug)]
pub struct Radiometry {
    pub planck: Planck,
    /// Offset of the signal (FLIR raw scale) on top of `planck.o`; None until
    /// the first frame with a spot meter reading.
    pub offset: Option<f64>,
    /// Weight of a new reading.
    pub smoothing: f64,
}

impl Default for Radiometry {
    fn default() -> Self {
        Self { planck: Planck::FLIR_ONE_GEN3, offset: None, smoothing: 0.1 }
    }
}

/// What a frame's conversion was based on (one line of flirone.jsonl).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Conversion {
    /// Offset used (FLIR raw scale).
    pub offset: f64,
    /// Spot meter of this frame, °C, and what the conversion gives there.
    pub spot_c: Option<f32>,
    pub spot_conv_c: Option<f32>,
    pub fpa_c: Option<f32>,
    pub housing_c: Option<f32>,
    pub shutter_c: Option<f32>,
}

impl Radiometry {
    /// Offset that makes the curve meet the spot meter of this frame.
    pub fn spot_offset(&self, f: &Frame) -> Option<f64> {
        let s = f.telemetry.spot()?;
        if !f.status.valid() || !(150.0..600.0).contains(&s.mean_k) {
            return None;
        }
        let (mut sum, mut n) = (0f64, 0f64);
        for y in s.row0..=s.row1 {
            for x in s.col0..=s.col1 {
                sum += f.counts[y * WIDTH + x] as f64;
                n += 1.0;
            }
        }
        let measured = Planck::COUNT_SCALE * sum / n;
        let d = self.planck.signal(s.mean_k as f64) - measured;
        // More than ~10 K away: not this curve, keep the constants alone.
        (d.abs() < 2500.0).then_some(d)
    }

    /// Takes the frame's spot meter into the offset; returns what the
    /// conversion of this frame is based on.
    pub fn update(&mut self, f: &Frame) -> Conversion {
        if let Some(d) = self.spot_offset(f) {
            self.offset = Some(match self.offset {
                Some(o) => o + (d - o) * self.smoothing,
                None => d,
            });
        }
        let offset = self.offset.unwrap_or(0.0);
        let t = &f.telemetry;
        let c = |k: f32| k - 273.15;
        let spot = t.spot();
        Conversion {
            offset,
            spot_c: spot.map(|s| c(s.mean_k)),
            spot_conv_c: spot.map(|s| {
                let (mut sum, mut n) = (0f64, 0f64);
                for y in s.row0..=s.row1 {
                    for x in s.col0..=s.col1 {
                        sum += f.counts[y * WIDTH + x] as f64;
                        n += 1.0;
                    }
                }
                self.celsius(sum / n, offset) as f32
            }),
            fpa_c: t.fpa_k().map(c),
            housing_c: t.housing_k().map(c),
            shutter_c: f.status.shutter_temperature.map(c),
        }
    }

    /// Temperature of a count value, °C.
    pub fn celsius(&self, counts: f64, offset: f64) -> f64 {
        self.planck.kelvin(Planck::COUNT_SCALE * counts + offset) - 273.15
    }

    /// The frame in Isotherm's raw format (1/64 K), with the current offset.
    pub fn convert(&self, f: &Frame) -> ThermalFrame {
        let offset = self.offset.unwrap_or(0.0);
        // Counts are 14 bit: a table is quicker than a logarithm per pixel.
        let (lo, hi) = f.counts.iter().fold((u16::MAX, 0), |(a, b), &v| (a.min(v), b.max(v)));
        let table: Vec<u16> = (lo..=hi.max(lo))
            .map(|v| {
                let c = self.celsius(v as f64, offset);
                if c.is_finite() { celsius_to_raw(c as f32) } else { 0 }
            })
            .collect();
        ThermalFrame { width: WIDTH, height: HEIGHT, raw: f.counts.iter().map(|&v| table[(v - lo) as usize]).collect() }
    }
}

/// Width and height of a JPEG (from its frame header).
pub fn jpeg_size(j: &[u8]) -> Option<(u32, u32)> {
    if !j.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut i = 2;
    while i + 9 < j.len() {
        if j[i] != 0xff {
            return None;
        }
        let m = j[i + 1];
        if m == 0xff {
            i += 1;
            continue;
        }
        let len = u16::from_be_bytes([j[i + 2], j[i + 3]]) as usize;
        // SOF0..SOF15 except DHT (C4), JPG (C8), DAC (CC).
        if (0xc0..=0xcf).contains(&m) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
            let h = u16::from_be_bytes([j[i + 5], j[i + 6]]) as u32;
            let w = u16::from_be_bytes([j[i + 7], j[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw_to_celsius;

    /// Four synthetic frames in the format of a FLIR ONE Gen 3, a ceiling with
    /// noise (the first one during the flat-field correction), behind a few
    /// bytes of rubbish. Made by tests/data/make-flirone-sample.ts.
    const SAMPLE: &[u8] = include_bytes!("../tests/data/flirone-4frames.bin");

    fn frames() -> Vec<Frame> {
        let mut p = Parser::new();
        // In uneven pieces, like bulk transfers.
        let mut out = Vec::new();
        for c in SAMPLE.chunks(16384 - 7) {
            out.extend(p.push(c));
        }
        assert_eq!(p.skipped, 9);
        out
    }

    #[test]
    fn parses_frames_status_and_telemetry() {
        let f = frames();
        assert_eq!(f.len(), 4);
        assert_eq!(f[0].status.shutter_state, "FFC");
        assert!(!f[0].status.valid());
        let g = &f[2];
        assert!(g.status.valid());
        assert_eq!(g.status.ffc_state, "FFC_VALID_RAD");
        assert!((g.status.shutter_temperature.unwrap() - 300.22).abs() < 0.01);
        assert_eq!(g.counts.len(), WIDTH * HEIGHT);
        assert_eq!(jpeg_size(&g.jpeg), Some((1440, 1080)));
        let t = &g.telemetry;
        // The Lepton's frame mean equals the mean of the image.
        let mean = g.counts.iter().map(|&v| v as f64).sum::<f64>() / g.counts.len() as f64;
        assert!((mean - t.row(0)[22] as f64).abs() < 10.0, "{mean} vs {}", t.row(0)[22]);
        assert!((t.fpa_at_ffc_k().unwrap() - 300.38).abs() < 0.01);
        assert_eq!(t.emissivity(), 1.0);
        let s = t.spot().unwrap();
        assert_eq!((s.row0, s.col0, s.row1, s.col1), (29, 39, 30, 40));
        assert!((s.mean_k - 273.15 - 25.9).abs() < 0.3);
    }

    #[test]
    fn planck_curve_is_invertible() {
        let p = Planck::FLIR_ONE_GEN3;
        for c in [-20.0, 0.0, 21.0, 36.6, 100.0, 300.0] {
            let k = c + 273.15;
            assert!((p.kelvin(p.signal(k)) - k).abs() < 1e-6);
        }
        // Emissivity 1: unchanged; lower: the object is warmer than it looks
        // (when warmer than its surroundings).
        let s = p.signal(320.0);
        assert!((p.object_signal(s, 1.0, 293.0) - s).abs() < 1e-9);
        assert!(p.kelvin(p.object_signal(s, 0.9, 293.0)) > 320.0);
    }

    #[test]
    fn constants_alone_match_the_lepton_within_a_kelvin() {
        // Without anchoring, FLIR's Gen 3 constants give within 1 K what the
        // Lepton itself measures (the shape of the curve is right).
        let r = Radiometry::default();
        for f in frames().iter().filter(|f| f.status.valid()) {
            let s = f.telemetry.spot().unwrap();
            let d = r.spot_offset(f).unwrap();
            let k = r.planck.signal(s.mean_k as f64);
            let dt = r.planck.kelvin(k) - r.planck.kelvin(k - d);
            assert!(dt.abs() < 1.0, "{dt}");
        }
    }

    #[test]
    fn converted_frame_agrees_with_the_spot_meter() {
        let mut r = Radiometry::default();
        for f in frames() {
            let c = r.update(&f);
            if !f.status.valid() {
                continue;
            }
            let t = r.convert(&f);
            let s = f.telemetry.spot().unwrap();
            let mean: f32 = [(s.col0, s.row0), (s.col1, s.row0), (s.col0, s.row1), (s.col1, s.row1)]
                .iter()
                .map(|&(x, y)| raw_to_celsius(t.get(x, y)))
                .sum::<f32>()
                / 4.0;
            // Smoothed offset: within 0.1 K of the Lepton.
            assert!((mean - (s.mean_k - 273.15)).abs() < 0.1, "{mean} vs {}", s.mean_k - 273.15);
            assert!((c.spot_conv_c.unwrap() - mean).abs() < 0.05);
            // The ceiling of the sample: a uniform scene.
            let (lo, hi) = t.raw.iter().fold((u16::MAX, 0), |(a, b), &v| (a.min(v), b.max(v)));
            assert!(raw_to_celsius(hi) - raw_to_celsius(lo) < 3.0);
        }
    }

    #[test]
    fn reads_json_status() {
        let s = Status::parse(r#"{"shutterState":"ON","shutterTemperature":300.380004882812,"usbNotifiedTimestamp":1.5,"ffcState":"FFC_VALID_RAD"}"#);
        assert_eq!((s.shutter_state.as_str(), s.ffc_state.as_str()), ("ON", "FFC_VALID_RAD"));
        assert!((s.shutter_temperature.unwrap() - 300.38).abs() < 1e-3);
        assert_eq!(Status::parse("garbage"), Status::default());
    }
}
