//! Flat-field (offset) correction against the halo/vignetting ring.
//!
//! Calibration: aim the camera at a large surface of uniform temperature (a
//! wall, a door, a sheet of cardboard, the lens cap) and pan it slowly while
//! a few seconds of frames are averaged. Panning washes out whatever structure
//! the surface has; the halo, which is fixed to the sensor, stays. Each pixel's
//! deviation from the median is the correction. Because the halo is a
//! low-frequency pattern, the map is smoothed so sensor noise is not baked in.
//! Correction subtracts the map from every following frame.
//!
//! This is a one-point (offset) correction. It removes the ring well near the
//! calibration temperature; with large scene temperature differences a
//! residual gain error remains. The pattern also drifts with the camera's
//! own temperature, so calibrate after the camera has warmed up.

use crate::{ThermalFrame, RAW_PER_KELVIN};

const MAGIC: &[u8; 4] = b"ISOF";

/// Sums raw frames for a calibration.
#[derive(Clone, Debug)]
pub struct Accumulator {
    width: usize,
    height: usize,
    sum: Vec<u64>,
    sum_sq: Vec<u64>,
    pub frames: u32,
}

impl Accumulator {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            sum: vec![0; width * height],
            sum_sq: vec![0; width * height],
            frames: 0,
        }
    }

    pub fn add(&mut self, f: &ThermalFrame) {
        if f.width != self.width || f.height != self.height {
            return;
        }
        for ((s, q), &v) in self.sum.iter_mut().zip(self.sum_sq.iter_mut()).zip(&f.raw) {
            *s += v as u64;
            *q += v as u64 * v as u64;
        }
        self.frames += 1;
    }

    /// Builds the correction. `smooth_radius` is the box-blur radius in pixels
    /// (blurred three times, roughly a Gaussian with sigma ≈ radius); 0 keeps a
    /// per-pixel map that also includes the surface texture.
    pub fn finish(&self, smooth_radius: usize, created_ms: u64) -> Option<(FlatField, Report)> {
        if self.frames == 0 {
            return None;
        }
        let n = self.frames as f32;
        let mean: Vec<f32> = self.sum.iter().map(|&s| s as f32 / n).collect();
        let median = median(&mean);
        let dev: Vec<f32> = mean.iter().map(|&m| m - median).collect();
        let mut offset = dev.clone();
        for _ in 0..3 {
            box_blur(&mut offset, self.width, self.height, smooth_radius);
        }
        let residual: Vec<f32> = dev.iter().zip(&offset).map(|(d, o)| d - o).collect();
        // Temporal standard deviation per pixel, averaged: noise plus motion.
        let motion = self
            .sum_sq
            .iter()
            .zip(&mean)
            .map(|(&q, &m)| (q as f64 / n as f64 - (m as f64).powi(2)).max(0.0).sqrt() as f32)
            .sum::<f32>()
            / mean.len() as f32;
        let (lo, hi) = offset
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        let report = Report {
            frames: self.frames,
            scene_celsius: median / RAW_PER_KELVIN - 273.15,
            halo_span_celsius: (hi - lo) / RAW_PER_KELVIN,
            residual_std_celsius: std_dev(&residual) / RAW_PER_KELVIN,
            temporal_std_celsius: motion / RAW_PER_KELVIN,
        };
        let ff = FlatField {
            width: self.width,
            height: self.height,
            frames: self.frames,
            created_ms,
            smooth_radius: smooth_radius as u16,
            offset,
        };
        Some((ff, report))
    }
}

/// Quality figures of a calibration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub frames: u32,
    /// Median temperature of the calibration surface.
    pub scene_celsius: f32,
    /// Peak-to-peak of the correction map: how strong the halo was.
    pub halo_span_celsius: f32,
    /// What the smoothing left out (noise + surface texture). Values well
    /// above ~0.3 °C mean the surface was not uniform or the camera moved.
    pub residual_std_celsius: f32,
    /// Mean per-pixel standard deviation over time: sensor noise plus panning.
    /// Informational; panning is wanted.
    pub temporal_std_celsius: f32,
}

impl Report {
    /// Plausibility problems that make the calibration suspect.
    pub fn problems(&self) -> Vec<&'static str> {
        let mut p = Vec::new();
        if self.residual_std_celsius > 0.3 {
            p.push("Fläche nicht gleichmäßig (feine Struktur im Bild)");
        }
        if self.halo_span_celsius > 5.0 {
            p.push("Korrektur ungewöhnlich stark: wahrscheinlich warme/kalte Objekte im Bild");
        }
        p
    }
}

/// An offset map in raw units, subtracted from each frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatField {
    pub width: usize,
    pub height: usize,
    pub frames: u32,
    pub created_ms: u64,
    pub smooth_radius: u16,
    pub offset: Vec<f32>,
}

impl FlatField {
    pub fn apply(&self, f: &ThermalFrame) -> ThermalFrame {
        if f.width != self.width || f.height != self.height {
            return f.clone();
        }
        let raw = f
            .raw
            .iter()
            .zip(&self.offset)
            .map(|(&v, &o)| (v as f32 - o).round().clamp(0.0, u16::MAX as f32) as u16)
            .collect();
        ThermalFrame {
            width: f.width,
            height: f.height,
            raw,
        }
    }

    /// Serialises as `ISOF`, u16 width, u16 height, u32 frames, u64 created_ms,
    /// u16 smooth_radius, u16 reserved, then width*height f32 (all little-endian).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24 + self.offset.len() * 4);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.width as u16).to_le_bytes());
        out.extend_from_slice(&(self.height as u16).to_le_bytes());
        out.extend_from_slice(&self.frames.to_le_bytes());
        out.extend_from_slice(&self.created_ms.to_le_bytes());
        out.extend_from_slice(&self.smooth_radius.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        for o in &self.offset {
            out.extend_from_slice(&o.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 24 || &b[0..4] != MAGIC {
            return None;
        }
        let width = u16::from_le_bytes([b[4], b[5]]) as usize;
        let height = u16::from_le_bytes([b[6], b[7]]) as usize;
        let frames = u32::from_le_bytes(b[8..12].try_into().ok()?);
        let created_ms = u64::from_le_bytes(b[12..20].try_into().ok()?);
        let smooth_radius = u16::from_le_bytes([b[20], b[21]]);
        let body = &b[24..];
        if body.len() != width * height * 4 {
            return None;
        }
        let offset = body
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        Some(Self {
            width,
            height,
            frames,
            created_ms,
            smooth_radius,
            offset,
        })
    }
}

fn median(v: &[f32]) -> f32 {
    let mut s = v.to_vec();
    let mid = s.len() / 2;
    s.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    s[mid]
}

fn std_dev(v: &[f32]) -> f32 {
    let n = v.len().max(1) as f32;
    let m = v.iter().sum::<f32>() / n;
    (v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / n).sqrt()
}

/// In-place separable box blur with edge clamping.
fn box_blur(data: &mut [f32], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut line = Vec::new();
    let blur_line = |get: &dyn Fn(usize) -> f32, len: usize, out: &mut Vec<f32>| {
        out.clear();
        let at = |i: isize| get(i.clamp(0, len as isize - 1) as usize);
        let r = r as isize;
        let mut acc: f32 = (-r..=r).map(at).sum();
        let k = (2 * r + 1) as f32;
        for i in 0..len as isize {
            out.push(acc / k);
            acc += at(i + r + 1) - at(i - r);
        }
    };
    for y in 0..h {
        let row: Vec<f32> = data[y * w..(y + 1) * w].to_vec();
        blur_line(&|i| row[i], w, &mut line);
        data[y * w..(y + 1) * w].copy_from_slice(&line);
    }
    for x in 0..w {
        let col: Vec<f32> = (0..h).map(|y| data[y * w + x]).collect();
        blur_line(&|i| col[i], h, &mut line);
        for (y, v) in line.iter().enumerate() {
            data[y * w + x] = *v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{celsius_to_raw, HEIGHT, WIDTH};

    /// A uniform 22 °C scene seen through a lens with a ring-shaped halo.
    fn halo(x: usize, y: usize) -> f32 {
        let r = ((x as f32 - 128.0).powi(2) + (y as f32 - 96.0).powi(2)).sqrt();
        2.0 * (-(r - 80.0).powi(2) / 300.0).exp()
    }

    fn scene(base: impl Fn(usize, usize) -> f32, noise_seed: usize) -> ThermalFrame {
        let mut raw = Vec::new();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let noise = (((x * 31 + y * 17 + noise_seed * 7) % 11) as f32 - 5.0) * 0.02;
                raw.push(celsius_to_raw(base(x, y) + halo(x, y) + noise));
            }
        }
        ThermalFrame {
            width: WIDTH,
            height: HEIGHT,
            raw,
        }
    }

    #[test]
    fn removes_ring_from_uniform_scene() {
        let mut acc = Accumulator::new(WIDTH, HEIGHT);
        for i in 0..30 {
            acc.add(&scene(|_, _| 22.0, i));
        }
        let (ff, rep) = acc.finish(4, 0).unwrap();
        assert!(rep.halo_span_celsius > 1.5, "{rep:?}");
        assert!(rep.residual_std_celsius < 0.1, "{rep:?}");
        assert!(rep.problems().is_empty(), "{rep:?}");

        // A new scene with a hot object: ring gone, object kept.
        let hot = |x: usize, y: usize| {
            if (40..60).contains(&x) && (40..60).contains(&y) {
                35.0
            } else {
                22.0
            }
        };
        let fixed = ff.apply(&scene(hot, 99));
        let s = fixed.stats();
        // Offset correction is relative: compare the ring with the centre.
        let patch = |cx: usize, cy: usize| {
            let v: Vec<f32> = (cy - 2..=cy + 2)
                .flat_map(|y| (cx - 2..=cx + 2).map(move |x| (x, y)))
                .map(|(x, y)| fixed.celsius(x, y))
                .collect();
            v.iter().sum::<f32>() / v.len() as f32
        };
        let (ring, centre) = (patch(128 + 80, 96), patch(128, 96));
        let uncorrected = 2.0; // ring height before correction
        assert!(
            (ring - centre).abs() < 0.15 * uncorrected,
            "ring {ring} vs centre {centre}"
        );
        assert!(
            (s.max.celsius() - centre - 13.0).abs() < 0.5,
            "hot spot {}",
            s.max.celsius()
        );
    }

    #[test]
    fn flags_hot_object_in_calibration() {
        // A 16 °C warmer blob that stays put cannot be told apart from a halo.
        let mut acc = Accumulator::new(WIDTH, HEIGHT);
        for _ in 0..20 {
            acc.add(&crate::synth::frame(0.0));
        }
        let (_, rep) = acc.finish(6, 0).unwrap();
        assert!(!rep.problems().is_empty(), "{rep:?}");
    }

    #[test]
    fn serialises() {
        let mut acc = Accumulator::new(WIDTH, HEIGHT);
        acc.add(&scene(|_, _| 20.0, 0));
        let (ff, _) = acc.finish(2, 123).unwrap();
        assert_eq!(FlatField::from_bytes(&ff.to_bytes()).unwrap(), ff);
    }
}
