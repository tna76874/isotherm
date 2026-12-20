//! Isotherm core: decoding of the dual-half UVC frame the 256x192 thermal
//! cameras (USB id 0bda:5830) emit, temperature math, and the binary wire
//! format the server streams to clients.
//!
//! The camera delivers a 256x384 YUYV frame. The top half is an 8-bit visual
//! image with automatic gain; the bottom half carries the raw sensor data as
//! little-endian `u16` per pixel, in 1/64 Kelvin.

/// Sensor width in pixels.
pub const WIDTH: usize = 256;
/// Sensor height in pixels (one half of the UVC frame).
pub const HEIGHT: usize = 192;
/// Height of the full UVC frame (visual + thermal half).
pub const UVC_HEIGHT: usize = HEIGHT * 2;
/// Bytes per full UVC frame (YUYV = 2 bytes per pixel).
pub const UVC_FRAME_BYTES: usize = WIDTH * UVC_HEIGHT * 2;
/// Raw units per Kelvin.
pub const RAW_PER_KELVIN: f32 = 64.0;

/// Converts a raw sensor value to degrees Celsius.
#[inline]
pub fn raw_to_celsius(raw: u16) -> f32 {
    raw as f32 / RAW_PER_KELVIN - 273.15
}

/// Converts degrees Celsius to the nearest raw sensor value.
#[inline]
pub fn celsius_to_raw(c: f32) -> u16 {
    ((c + 273.15) * RAW_PER_KELVIN)
        .round()
        .clamp(0.0, u16::MAX as f32) as u16
}

#[derive(Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The buffer is not the size of a full UVC frame.
    WrongSize { expected: usize, got: usize },
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::WrongSize { expected, got } => {
                write!(f, "frame has {got} bytes, expected {expected}")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

/// One thermal frame: raw sensor values in row-major order.
#[derive(Clone, Debug)]
pub struct ThermalFrame {
    pub width: usize,
    pub height: usize,
    pub raw: Vec<u16>,
}

impl ThermalFrame {
    /// Extracts the thermal half of a full 256x384 YUYV UVC frame.
    pub fn from_uvc(buf: &[u8]) -> Result<Self, DecodeError> {
        if buf.len() != UVC_FRAME_BYTES {
            return Err(DecodeError::WrongSize {
                expected: UVC_FRAME_BYTES,
                got: buf.len(),
            });
        }
        let half = &buf[UVC_FRAME_BYTES / 2..];
        let raw = half
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        Ok(Self {
            width: WIDTH,
            height: HEIGHT,
            raw,
        })
    }

    /// Raw value at `(x, y)`.
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> u16 {
        self.raw[y * self.width + x]
    }

    /// Temperature in °C at `(x, y)`.
    #[inline]
    pub fn celsius(&self, x: usize, y: usize) -> f32 {
        raw_to_celsius(self.get(x, y))
    }

    pub fn stats(&self) -> Stats {
        Stats::of(self)
    }
}

/// A point in the frame with its raw value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: u16,
    pub y: u16,
    pub raw: u16,
}

impl Spot {
    pub fn celsius(&self) -> f32 {
        raw_to_celsius(self.raw)
    }
}

/// Summary statistics of a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub min: Spot,
    pub max: Spot,
    pub center: Spot,
    /// Mean in raw units.
    pub mean_raw: f32,
}

impl Stats {
    pub fn of(frame: &ThermalFrame) -> Self {
        let w = frame.width;
        let mut min = (u16::MAX, 0usize);
        let mut max = (0u16, 0usize);
        let mut sum = 0u64;
        for (i, &v) in frame.raw.iter().enumerate() {
            if v < min.0 {
                min = (v, i);
            }
            if v > max.0 {
                max = (v, i);
            }
            sum += v as u64;
        }
        let spot = |(raw, i): (u16, usize)| Spot {
            x: (i % w) as u16,
            y: (i / w) as u16,
            raw,
        };
        let (cx, cy) = (frame.width / 2, frame.height / 2);
        Stats {
            min: spot(min),
            max: spot(max),
            center: Spot {
                x: cx as u16,
                y: cy as u16,
                raw: frame.get(cx, cy),
            },
            mean_raw: sum as f32 / frame.raw.len().max(1) as f32,
        }
    }

    pub fn mean_celsius(&self) -> f32 {
        self.mean_raw / RAW_PER_KELVIN - 273.15
    }
}

/// Binary wire format, version 1 (all little-endian):
///
/// | offset | size | field                              |
/// |--------|------|------------------------------------|
/// | 0      | 4    | magic `ISO1`                       |
/// | 4      | 2    | width                              |
/// | 6      | 2    | height                             |
/// | 8      | 4    | sequence number                    |
/// | 12     | 4    | reserved (0)                       |
/// | 16     | 8    | capture time, ms since Unix epoch  |
/// | 24     | w*h*2| raw values, row-major `u16`        |
pub mod analysis;
pub mod flatfield;
pub mod flirone;
pub mod record;
pub mod track;

pub mod wire {
    use super::ThermalFrame;

    pub const MAGIC: &[u8; 4] = b"ISO1";
    pub const HEADER_LEN: usize = 24;

    pub fn encode(frame: &ThermalFrame, seq: u32, time_ms: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + frame.raw.len() * 2);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(frame.width as u16).to_le_bytes());
        out.extend_from_slice(&(frame.height as u16).to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&time_ms.to_le_bytes());
        for v in &frame.raw {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Decodes a packet; returns `(frame, seq, time_ms)`.
    pub fn decode(buf: &[u8]) -> Option<(ThermalFrame, u32, u64)> {
        if buf.len() < HEADER_LEN || &buf[0..4] != MAGIC {
            return None;
        }
        let width = u16::from_le_bytes([buf[4], buf[5]]) as usize;
        let height = u16::from_le_bytes([buf[6], buf[7]]) as usize;
        let seq = u32::from_le_bytes(buf[8..12].try_into().ok()?);
        let time_ms = u64::from_le_bytes(buf[16..24].try_into().ok()?);
        let body = &buf[HEADER_LEN..];
        if body.len() != width * height * 2 {
            return None;
        }
        let raw = body
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        Some((ThermalFrame { width, height, raw }, seq, time_ms))
    }
}

/// Synthetic frames for development without a camera.
pub mod synth {
    use super::*;

    /// A room-temperature scene with a warm blob orbiting the centre.
    pub fn frame(t: f32) -> ThermalFrame {
        let (bx, by) = (
            WIDTH as f32 / 2.0 + 70.0 * t.cos(),
            HEIGHT as f32 / 2.0 + 45.0 * (t * 1.3).sin(),
        );
        let mut raw = Vec::with_capacity(WIDTH * HEIGHT);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let gradient = 20.0 + 3.0 * (y as f32 / HEIGHT as f32);
                let d2 = (x as f32 - bx).powi(2) + (y as f32 - by).powi(2);
                let blob = 16.0 * (-d2 / 400.0).exp();
                let noise = ((x * 7919 + y * 104729) % 17) as f32 * 0.01;
                raw.push(celsius_to_raw(gradient + blob + noise));
            }
        }
        ThermalFrame {
            width: WIDTH,
            height: HEIGHT,
            raw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uvc_with_thermal(f: impl Fn(usize, usize) -> u16) -> Vec<u8> {
        let mut buf = vec![0u8; UVC_FRAME_BYTES / 2];
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                buf.extend_from_slice(&f(x, y).to_le_bytes());
            }
        }
        buf
    }

    #[test]
    fn conversion_roundtrip() {
        assert!((raw_to_celsius(celsius_to_raw(36.6)) - 36.6).abs() < 0.01);
        assert_eq!(celsius_to_raw(0.0), 17482); // 273.15 * 64 = 17481.6
    }

    #[test]
    fn decodes_bottom_half() {
        let buf = uvc_with_thermal(|x, y| (x + y * 1000) as u16);
        let f = ThermalFrame::from_uvc(&buf).unwrap();
        assert_eq!(f.get(5, 0), 5);
        assert_eq!(f.get(3, 2), 2003);
    }

    #[test]
    fn rejects_wrong_size() {
        assert!(matches!(
            ThermalFrame::from_uvc(&[0; 10]),
            Err(DecodeError::WrongSize { got: 10, .. })
        ));
    }

    #[test]
    fn stats_find_extremes() {
        let buf = uvc_with_thermal(|x, y| match (x, y) {
            (10, 20) => 30000,
            (200, 100) => 100,
            _ => 19000,
        });
        let s = ThermalFrame::from_uvc(&buf).unwrap().stats();
        assert_eq!(
            s.max,
            Spot {
                x: 10,
                y: 20,
                raw: 30000
            }
        );
        assert_eq!(
            s.min,
            Spot {
                x: 200,
                y: 100,
                raw: 100
            }
        );
        assert_eq!(
            s.center,
            Spot {
                x: 128,
                y: 96,
                raw: 19000
            }
        );
    }

    #[test]
    fn wire_roundtrip() {
        let f = synth::frame(1.0);
        let pkt = wire::encode(&f, 42, 1234567);
        assert_eq!(pkt.len(), wire::HEADER_LEN + WIDTH * HEIGHT * 2);
        let (g, seq, t) = wire::decode(&pkt).unwrap();
        assert_eq!((seq, t), (42, 1234567));
        assert_eq!(g.raw, f.raw);
    }
}
