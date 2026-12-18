//! HTTP API: status, flat-field calibration, measurement sessions and markers.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use isotherm_core::{HEIGHT, WIDTH};
use serde::Deserialize;
use serde_json::json;

use crate::capture::{now_ms, Shared};
use crate::session::{self, local_time, Marker, Recorder};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/status", get(status))
        .route("/api/calibrate", post(calibrate))
        .route("/api/correction", post(set_correction).delete(clear_correction))
        .route("/api/session/start", post(start_session))
        .route("/api/session/stop", post(stop_session))
        .route("/api/session/marker", post(add_marker))
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/{id}", get(get_session))
}

fn err(code: StatusCode, msg: impl ToString) -> Response {
    (code, Json(json!({ "error": msg.to_string() }))).into_response()
}

async fn status(State(s): State<Shared>) -> Json<serde_json::Value> {
    let camera = s.status.lock().unwrap().clone();
    let mut p = s.pipeline.lock().unwrap();
    let correction = p.correction_status();
    let recording = p.recorder.as_mut().map(|r| {
        let m = r.snapshot();
        let err = r.counters.lock().unwrap().error.clone();
        json!({
            "id": m.id, "name": m.name, "started_ms": m.started_ms,
            "frames": m.frames, "bytes": m.bytes, "dropped": m.dropped,
            "markers": m.markers, "record_every": m.record_every, "error": err,
        })
    });
    Json(json!({ "camera": camera, "correction": correction, "recording": recording }))
}

#[derive(Deserialize)]
struct CalibrateReq {
    frames: Option<u32>,
    radius: Option<usize>,
}

async fn calibrate(State(s): State<Shared>, Json(req): Json<CalibrateReq>) -> Response {
    if !s.status.lock().unwrap().connected {
        return err(StatusCode::CONFLICT, "no camera");
    }
    let rx = match s.pipeline.lock().unwrap().start_calibration(
        WIDTH,
        HEIGHT,
        req.frames.unwrap_or(100),
        req.radius.unwrap_or(6),
    ) {
        Ok(rx) => rx,
        Err(e) => return err(StatusCode::CONFLICT, e),
    };
    match tokio::time::timeout(Duration::from_secs(60), rx).await {
        Ok(Ok(Ok(report))) => Json(json!({
            "frames": report.frames,
            "scene_celsius": report.scene_celsius,
            "halo_span_celsius": report.halo_span_celsius,
            "residual_std_celsius": report.residual_std_celsius,
            "temporal_std_celsius": report.temporal_std_celsius,
            "problems": report.problems(),
        }))
        .into_response(),
        Ok(Ok(Err(e))) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        _ => {
            s.pipeline.lock().unwrap().calibration = None;
            err(StatusCode::GATEWAY_TIMEOUT, "calibration got no frames")
        }
    }
}

#[derive(Deserialize)]
struct CorrectionReq {
    enabled: bool,
}

async fn set_correction(State(s): State<Shared>, Json(req): Json<CorrectionReq>) -> Response {
    let mut p = s.pipeline.lock().unwrap();
    if req.enabled && p.flatfield.is_none() {
        return err(StatusCode::CONFLICT, "not calibrated");
    }
    p.correction_enabled = req.enabled;
    Json(p.correction_status()).into_response()
}

async fn clear_correction(State(s): State<Shared>) -> Response {
    let mut p = s.pipeline.lock().unwrap();
    match p.clear_flatfield() {
        Ok(()) => Json(p.correction_status()).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct StartReq {
    #[serde(default)]
    name: String,
    #[serde(default)]
    notes: String,
    /// Record every n-th frame (1 = all 25 fps).
    every: Option<u32>,
}

async fn start_session(State(s): State<Shared>, Json(req): Json<StartReq>) -> Response {
    let camera = s.camera();
    let mut p = s.pipeline.lock().unwrap();
    if p.recorder.is_some() {
        return err(StatusCode::CONFLICT, "a session is already recording");
    }
    let ff = p.flatfield.as_ref().filter(|_| p.correction_enabled).map(|f| f.to_bytes());
    let from = p.last_seq.wrapping_add(1);
    match Recorder::start(
        &s.data_dir,
        &req.name,
        &req.notes,
        req.every.unwrap_or(1),
        camera,
        now_ms(),
        ff.as_deref().map(|b| (b, from)),
    ) {
        Ok(rec) => {
            let meta = rec.meta.clone();
            p.recorder = Some(rec);
            Json(meta).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn stop_session(State(s): State<Shared>) -> Response {
    let rec = s.pipeline.lock().unwrap().recorder.take();
    let Some(rec) = rec else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    // Joining the writer thread may block on disk I/O.
    match tokio::task::spawn_blocking(move || rec.stop(now_ms())).await {
        Ok(Ok(meta)) => Json(meta).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct MarkerReq {
    label: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    kind: String,
}

async fn add_marker(State(s): State<Shared>, Json(req): Json<MarkerReq>) -> Response {
    let mut p = s.pipeline.lock().unwrap();
    let seq = p.last_seq;
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    let t = now_ms();
    let m = Marker { time_ms: t, time: local_time(t), seq, label: req.label, note: req.note, kind: req.kind };
    match rec.add_marker(&m) {
        Ok(()) => Json(m).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_sessions(State(s): State<Shared>) -> Response {
    let data = s.data_dir.clone();
    Json(tokio::task::spawn_blocking(move || session::list(&data)).await.unwrap_or_default()).into_response()
}

async fn get_session(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    match (session::read_meta(&dir), session::read_markers(&dir)) {
        (Ok(meta), Ok(markers)) => Json(json!({ "session": meta, "markers": markers })).into_response(),
        (Err(e), _) | (_, Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
