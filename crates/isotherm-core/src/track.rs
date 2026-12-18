//! Measuring regions over time: spots and rectangles whose temperature is
//! read from every frame, optionally following the object when it moves in
//! the image (handheld camera, moving part).
//!
//! Following works by template matching on the temperature pattern around the
//! region. The pattern is compared with its mean removed, so an object that
//! warms up or cools down as a whole (which is what is being measured) is
//! still found. The template adapts slowly to changes in shape.

use crate::{raw_to_celsius, ThermalFrame};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Disc around `(x, y)` with radius `r` (0 = single pixel).
    Spot { x: f32, y: f32, r: f32 },
    /// Axis-aligned rectangle, top-left corner and size in pixels.
    Rect { x: f32, y: f32, w: f32, h: f32 },
}

impl Shape {
    pub fn center(&self) -> (f32, f32) {
        match *self {
            Shape::Spot { x, y, .. } => (x, y),
            Shape::Rect { x, y, w, h } => (x + w / 2.0, y + h / 2.0),
        }
    }

    fn moved(&self, dx: f32, dy: f32) -> Shape {
        match *self {
            Shape::Spot { x, y, r } => Shape::Spot {
                x: x + dx,
                y: y + dy,
                r,
            },
            Shape::Rect { x, y, w, h } => Shape::Rect {
                x: x + dx,
                y: y + dy,
                w,
                h,
            },
        }
    }

    /// Half extent of the pattern used for following.
    fn half_extent(&self) -> (i32, i32) {
        match *self {
            Shape::Spot { r, .. } => {
                let e = (r.ceil() as i32 + 3).max(5);
                (e, e)
            }
            Shape::Rect { w, h, .. } => (
                ((w / 2.0).ceil() as i32).max(4),
                ((h / 2.0).ceil() as i32).max(4),
            ),
        }
    }
}

/// Temperatures of one region in one frame, in °C, and where it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
    pub x: f32,
    pub y: f32,
}

/// Reads a shape's statistics from a frame. Pixels outside the frame are
/// ignored; a shape entirely outside yields `None`.
pub fn measure(frame: &ThermalFrame, shape: &Shape) -> Option<Sample> {
    let (w, h) = (frame.width as i32, frame.height as i32);
    let (mut min, mut max, mut sum, mut n) = (u16::MAX, 0u16, 0u64, 0u32);
    let mut add = |x: i32, y: i32| {
        if x >= 0 && y >= 0 && x < w && y < h {
            let v = frame.raw[(y * w + x) as usize];
            min = min.min(v);
            max = max.max(v);
            sum += v as u64;
            n += 1;
        }
    };
    match *shape {
        Shape::Spot { x, y, r } => {
            let (cx, cy) = (x.floor() as i32, y.floor() as i32);
            let ri = r.max(0.0).ceil() as i32;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    if (dx * dx + dy * dy) as f32 <= r * r + 0.01 {
                        add(cx + dx, cy + dy);
                    }
                }
            }
        }
        Shape::Rect { x, y, w: rw, h: rh } => {
            let (x0, y0) = (x.round() as i32, y.round() as i32);
            let (x1, y1) = ((x + rw).round() as i32, (y + rh).round() as i32);
            for yy in y0..y1.max(y0 + 1) {
                for xx in x0..x1.max(x0 + 1) {
                    add(xx, yy);
                }
            }
        }
    }
    if n == 0 {
        return None;
    }
    let (cx, cy) = shape.center();
    Some(Sample {
        min: raw_to_celsius(min),
        max: raw_to_celsius(max),
        mean: (sum as f64 / n as f64 / crate::RAW_PER_KELVIN as f64 - 273.15) as f32,
        x: cx,
        y: cy,
    })
}

/// Search window per frame, in pixels, when following.
const SEARCH: i32 = 8;
/// At most this many template samples per axis; larger regions are subsampled.
const MAX_SAMPLES: i32 = 24;
/// How fast the template follows changes of the object's appearance.
const ADAPT: f32 = 0.08;
/// Minimum contrast (standard deviation, raw units = 1/64 K) a pattern needs
/// to be followed; flat surfaces would make the region wander off.
const MIN_TEXTURE: f32 = 0.3 * 64.0;

struct Follower {
    /// Offsets of the template samples relative to the region centre.
    offsets: Vec<(i32, i32)>,
    /// Template values, mean removed, in raw units.
    template: Vec<f32>,
    scratch: Vec<f32>,
}

fn sample_at(frame: &ThermalFrame, x: i32, y: i32) -> f32 {
    let xc = x.clamp(0, frame.width as i32 - 1) as usize;
    let yc = y.clamp(0, frame.height as i32 - 1) as usize;
    frame.raw[yc * frame.width + xc] as f32
}

impl Follower {
    fn new(frame: &ThermalFrame, shape: &Shape) -> Self {
        let (ex, ey) = shape.half_extent();
        let sx = ((2 * ex + 1) / MAX_SAMPLES).max(1) as usize;
        let sy = ((2 * ey + 1) / MAX_SAMPLES).max(1) as usize;
        let offsets: Vec<(i32, i32)> = (-ey..=ey)
            .step_by(sy)
            .flat_map(|dy| (-ex..=ex).step_by(sx).map(move |dx| (dx, dy)))
            .collect();
        let (cx, cy) = shape.center();
        let mut f = Self {
            template: Vec::new(),
            scratch: vec![0.0; offsets.len()],
            offsets,
        };
        f.template = f
            .patch(frame, cx.round() as i32, cy.round() as i32)
            .to_vec();
        f
    }

    /// The mean-free pattern around `(cx, cy)`.
    fn patch(&mut self, frame: &ThermalFrame, cx: i32, cy: i32) -> &[f32] {
        let mut mean = 0.0;
        for (v, &(dx, dy)) in self.scratch.iter_mut().zip(&self.offsets) {
            *v = sample_at(frame, cx + dx, cy + dy);
            mean += *v;
        }
        mean /= self.scratch.len() as f32;
        self.scratch.iter_mut().for_each(|v| *v -= mean);
        &self.scratch
    }

    fn cost(&mut self, frame: &ThermalFrame, cx: i32, cy: i32) -> f32 {
        let mut mean = 0.0;
        for (v, &(dx, dy)) in self.scratch.iter_mut().zip(&self.offsets) {
            *v = sample_at(frame, cx + dx, cy + dy);
            mean += *v;
        }
        mean /= self.scratch.len() as f32;
        self.scratch
            .iter()
            .zip(&self.template)
            .map(|(v, t)| (v - mean - t).powi(2))
            .sum()
    }

    /// Finds the best position near `(cx, cy)`; returns the new centre.
    /// Exhaustive search: a coarse grid misses small objects with sharp edges.
    fn step(&mut self, frame: &ThermalFrame, cx: i32, cy: i32) -> (i32, i32) {
        let var = self.template.iter().map(|t| t * t).sum::<f32>() / self.template.len() as f32;
        if var < MIN_TEXTURE * MIN_TEXTURE {
            self.patch(frame, cx, cy);
            for (t, v) in self.template.iter_mut().zip(&self.scratch) {
                *t += (v - *t) * ADAPT;
            }
            return (cx, cy);
        }
        let mut best = (cx, cy, self.cost(frame, cx, cy));
        for dy in -SEARCH..=SEARCH {
            for dx in -SEARCH..=SEARCH {
                let c = self.cost(frame, cx + dx, cy + dy);
                // Prefer staying put on ties (flat surroundings).
                if c < best.2 * 0.999 {
                    best = (cx + dx, cy + dy, c);
                }
            }
        }
        let (nx, ny) = (
            best.0.clamp(0, frame.width as i32 - 1),
            best.1.clamp(0, frame.height as i32 - 1),
        );
        self.patch(frame, nx, ny);
        for (t, v) in self.template.iter_mut().zip(&self.scratch) {
            *t += (v - *t) * ADAPT;
        }
        (nx, ny)
    }
}

/// A region being measured.
pub struct Region {
    shape: Shape,
    follower: Option<Follower>,
    pending_follow: bool,
}

impl Region {
    pub fn new(shape: Shape, follow: bool) -> Self {
        Self {
            shape,
            follower: None,
            pending_follow: follow,
        }
    }

    /// Measures the region in the next frame (moving it first if it follows).
    pub fn step(&mut self, frame: &ThermalFrame) -> Option<Sample> {
        if self.pending_follow {
            self.follower = Some(Follower::new(frame, &self.shape));
            self.pending_follow = false;
        } else if let Some(f) = &mut self.follower {
            let (cx, cy) = self.shape.center();
            let (ox, oy) = (cx.round() as i32, cy.round() as i32);
            let (nx, ny) = f.step(frame, ox, oy);
            self.shape = self.shape.moved((nx - ox) as f32, (ny - oy) as f32);
        }
        measure(frame, &self.shape)
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{celsius_to_raw, HEIGHT, WIDTH};

    /// Room at 20 °C with a warm 9x9 square at (bx, by) of temperature `t`.
    fn scene(bx: usize, by: usize, t: f32) -> ThermalFrame {
        let mut raw = vec![celsius_to_raw(20.0); WIDTH * HEIGHT];
        for y in by..by + 9 {
            for x in bx..bx + 9 {
                // A gradient inside the object gives the tracker structure to lock on.
                raw[y * WIDTH + x] = celsius_to_raw(t + (x - bx) as f32 * 0.3);
            }
        }
        ThermalFrame {
            width: WIDTH,
            height: HEIGHT,
            raw,
        }
    }

    #[test]
    fn spot_and_rect_statistics() {
        let f = scene(100, 50, 40.0);
        let s = measure(
            &f,
            &Shape::Spot {
                x: 100.0,
                y: 50.0,
                r: 0.0,
            },
        )
        .unwrap();
        assert!((s.mean - 40.0).abs() < 0.02);
        let r = measure(
            &f,
            &Shape::Rect {
                x: 95.0,
                y: 45.0,
                w: 20.0,
                h: 20.0,
            },
        )
        .unwrap();
        assert!((r.min - 20.0).abs() < 0.02);
        assert!((r.max - 42.4).abs() < 0.02);
        assert!(measure(
            &f,
            &Shape::Spot {
                x: -50.0,
                y: -50.0,
                r: 2.0
            }
        )
        .is_none());
    }

    #[test]
    fn flat_surface_does_not_wander() {
        let flat = ThermalFrame {
            width: WIDTH,
            height: HEIGHT,
            raw: vec![celsius_to_raw(20.0); WIDTH * HEIGHT],
        };
        let mut reg = Region::new(
            Shape::Spot {
                x: 50.0,
                y: 50.0,
                r: 1.0,
            },
            true,
        );
        for _ in 0..10 {
            reg.step(&flat);
        }
        assert_eq!(
            reg.shape(),
            Shape::Spot {
                x: 50.0,
                y: 50.0,
                r: 1.0
            }
        );
    }

    #[test]
    fn fixed_region_stays() {
        let mut reg = Region::new(
            Shape::Spot {
                x: 104.0,
                y: 54.0,
                r: 1.0,
            },
            false,
        );
        reg.step(&scene(100, 50, 40.0));
        let s = reg.step(&scene(110, 50, 40.0)).unwrap();
        assert_eq!((s.x, s.y), (104.0, 54.0));
        assert!(
            (s.mean - 20.0).abs() < 0.02,
            "object moved away, spot sees background"
        );
    }

    #[test]
    fn follows_moving_object_while_it_warms() {
        let mut reg = Region::new(
            Shape::Spot {
                x: 104.0,
                y: 54.0,
                r: 1.0,
            },
            true,
        );
        let first = reg.step(&scene(100, 50, 40.0)).unwrap();
        let mut last = first;
        for i in 1..=20 {
            // Moves 3 px right and 1 px down per frame and warms by 0.5 K per frame.
            last = reg
                .step(&scene(100 + 3 * i, 50 + i, 40.0 + 0.5 * i as f32))
                .unwrap();
        }
        assert_eq!((last.x, last.y), (164.0, 74.0));
        assert!(
            (last.mean - (first.mean + 10.0)).abs() < 0.05,
            "{} vs {}",
            last.mean,
            first.mean
        );
    }
}
