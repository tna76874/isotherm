//! Per-frame processing between capture and clients: flat-field calibration,
//! correction and hand-off to the session recorder.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use isotherm_core::flatfield::{Accumulator, FlatField, Report};
use isotherm_core::ThermalFrame;
use serde::Serialize;
use tokio::sync::oneshot;

use crate::session::Recorder;

pub struct Calibration {
    acc: Accumulator,
    target: u32,
    radius: usize,
    done: Option<oneshot::Sender<Result<Report, String>>>,
}

pub struct Pipeline {
    flatfield_path: PathBuf,
    pub flatfield: Option<Arc<FlatField>>,
    pub report: Option<Report>,
    pub correction_enabled: bool,
    pub calibration: Option<Calibration>,
    pub recorder: Option<Recorder>,
    pub last_seq: u32,
    /// How the camera's own picture (FLIR ONE) lies under the thermal image,
    /// as last set by the live view; stored with each picture.
    pub picture_view: Option<crate::session::PictureView>,
}

#[derive(Serialize)]
pub struct CorrectionStatus {
    pub available: bool,
    pub enabled: bool,
    pub created_ms: Option<u64>,
    pub frames: Option<u32>,
    pub smooth_radius: Option<u16>,
    pub halo_span_celsius: Option<f32>,
    pub residual_std_celsius: Option<f32>,
    pub scene_celsius: Option<f32>,
    pub calibrating: Option<(u32, u32)>,
}

impl Pipeline {
    pub fn new(data_dir: &Path) -> Self {
        let flatfield_path = data_dir.join("flatfield.bin");
        let flatfield = std::fs::read(&flatfield_path)
            .ok()
            .and_then(|b| FlatField::from_bytes(&b));
        if flatfield.is_some() {
            tracing::info!(
                "loaded flat-field correction from {}",
                flatfield_path.display()
            );
        }
        Self {
            flatfield_path,
            correction_enabled: flatfield.is_some(),
            flatfield: flatfield.map(Arc::new),
            report: None,
            calibration: None,
            recorder: None,
            last_seq: 0,
            picture_view: None,
        }
    }

    /// Feeds one raw frame through calibration and recording; returns the
    /// frame to show to clients.
    pub fn process(&mut self, raw: &ThermalFrame, seq: u32, time_ms: u64) -> ThermalFrame {
        self.last_seq = seq;
        if let Some(rec) = &mut self.recorder {
            rec.push(raw, seq, time_ms);
        }
        if let Some(cal) = &mut self.calibration {
            cal.acc.add(raw);
            if cal.acc.frames >= cal.target {
                let cal = self.calibration.take().unwrap();
                let result = self.finish_calibration(cal.acc, cal.radius, time_ms, seq);
                if let Some(tx) = cal.done {
                    let _ = tx.send(result);
                }
            }
        }
        match (&self.flatfield, self.correction_enabled) {
            (Some(ff), true) => ff.apply(raw),
            _ => raw.clone(),
        }
    }

    fn finish_calibration(
        &mut self,
        acc: Accumulator,
        radius: usize,
        time_ms: u64,
        seq: u32,
    ) -> Result<Report, String> {
        let (ff, report) = acc.finish(radius, time_ms).ok_or("no frames")?;
        let bytes = ff.to_bytes();
        if let Some(dir) = self.flatfield_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.flatfield_path, &bytes).map_err(|e| e.to_string())?;
        if let Some(rec) = &mut self.recorder {
            rec.add_flatfield(&bytes, seq);
        }
        tracing::info!(
            "flat-field calibrated: halo span {:.2} °C, residual {:.2} °C",
            report.halo_span_celsius,
            report.residual_std_celsius
        );
        self.flatfield = Some(Arc::new(ff));
        self.report = Some(report);
        self.correction_enabled = true;
        Ok(report)
    }

    pub fn start_calibration(
        &mut self,
        width: usize,
        height: usize,
        frames: u32,
        radius: usize,
    ) -> Result<oneshot::Receiver<Result<Report, String>>, String> {
        if self.calibration.is_some() {
            return Err("calibration already running".into());
        }
        let (tx, rx) = oneshot::channel();
        self.calibration = Some(Calibration {
            acc: Accumulator::new(width, height),
            target: frames.clamp(1, 1000),
            radius,
            done: Some(tx),
        });
        Ok(rx)
    }

    pub fn clear_flatfield(&mut self) -> std::io::Result<()> {
        self.flatfield = None;
        self.report = None;
        self.correction_enabled = false;
        match std::fs::remove_file(&self.flatfield_path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn correction_status(&self) -> CorrectionStatus {
        let ff = self.flatfield.as_deref();
        CorrectionStatus {
            available: ff.is_some(),
            enabled: self.correction_enabled && ff.is_some(),
            created_ms: ff.map(|f| f.created_ms),
            frames: ff.map(|f| f.frames),
            smooth_radius: ff.map(|f| f.smooth_radius),
            halo_span_celsius: self.report.map(|r| r.halo_span_celsius),
            residual_std_celsius: self.report.map(|r| r.residual_std_celsius),
            scene_celsius: self.report.map(|r| r.scene_celsius),
            calibrating: self.calibration.as_ref().map(|c| (c.acc.frames, c.target)),
        }
    }
}
