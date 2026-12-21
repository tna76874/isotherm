//! HTTP API: status, flat-field calibration, measurement sessions and markers.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use isotherm_core::{HEIGHT, WIDTH};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::analysis::{self, TrackReq};
use crate::capture::{now_ms, Shared};
use crate::archive::{Archive, MAX_PARTS, MIN_PART};
use crate::session::{self, local_time, Marker, Recorder};
use crate::storage::{disk_space, reserve};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/status", get(status))
        .route("/api/diagnostics", get(diagnostics))
        .route("/api/device", get(get_device).post(set_device))
        .route("/api/calibrate", post(calibrate))
        .route(
            "/api/correction",
            post(set_correction).delete(clear_correction),
        )
        .route("/api/session/start", post(start_session))
        .route("/api/session/stop", post(stop_session))
        .route("/api/session/marker", post(add_marker))
        .route("/api/session/sensors", post(add_sensors))
        .route("/api/session/now", get(session_now))
        .route(
            "/api/sessions/{id}/voice",
            // A sound track over a whole measurement: opus is ~15 MB per hour.
            post(add_voice).layer(axum::extract::DefaultBodyLimit::max(1 << 30)),
        )
        .route(
            "/api/sessions/{id}/files/{name}",
            get(get_media)
                .put(put_file)
                .delete(delete_file)
                .layer(axum::extract::DefaultBodyLimit::max(256 << 20)),
        )
        .route("/api/session/orientation", post(set_orientation))
        .route("/api/camera/view", post(set_picture_view))
        .route("/api/session/motion", post(add_motion))
        .route("/api/session/motion-info", post(set_motion_info))
        .route(
            "/api/session/camera",
            post(add_camera).layer(axum::extract::DefaultBodyLimit::max(32 << 20)),
        )
        .route("/api/sessions", get(list_sessions))
        // A measurement can be gigabytes: no body limit.
        .route(
            "/api/sessions/import",
            post(import_session).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route(
            "/api/sessions/{id}",
            get(get_session).patch(patch_session).delete(delete_session),
        )
        .route("/api/sessions/{id}/timeline", get(session_timeline))
        .route("/api/sessions/{id}/frames/{index}", get(session_frame))
        .route("/api/sessions/{id}/track", post(session_track))
        .route(
            "/api/sessions/{id}/analysis",
            get(get_analysis).put(put_analysis),
        )
        .route("/api/sessions/{id}/archive", get(archive_info))
        .route("/api/sessions/{id}/download", get(download_session))
        .route("/api/sessions/{id}/excerpt", post(make_excerpt))
        .route("/api/excerpts/{key}/archive", get(excerpt_info))
        .route("/api/excerpts/{key}/download", get(download_excerpt))
        .route("/api/save", get(save_state).post(save_start).delete(save_cancel))
}

pub(crate) fn recording_id(s: &Shared) -> Option<String> {
    s.pipeline
        .lock()
        .unwrap()
        .recorder
        .as_ref()
        .map(|r| r.meta.id.clone())
}

pub(crate) fn err(code: StatusCode, msg: impl ToString) -> Response {
    (code, Json(json!({ "error": msg.to_string() }))).into_response()
}

/// For error reports: version, platform and the last log lines.
async fn diagnostics() -> Json<serde_json::Value> {
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "log": crate::logbuf::tail(120),
    }))
}

/// Size of the camera's thermal image (the 256×192 cameras until a frame came).
fn frame_size(s: &Shared) -> (usize, usize) {
    let st = s.status.lock().unwrap();
    if st.width > 0 && st.height > 0 {
        (st.width, st.height)
    } else {
        (WIDTH, HEIGHT)
    }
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
            "markers": m.markers, "record_every": m.record_every, "first_seq": r.first_seq(), "error": err,
        })
    });
    drop(p);
    let storage = s.storage.lock().unwrap().clone();
    let disk = disk_space(&s.data_dir).map(|(free, total)| json!({ "free": free, "total": total }));
    Json(
        json!({ "camera": camera, "correction": correction, "recording": recording, "disk": disk, "storage": storage }),
    )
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
    let (w, h) = frame_size(&s);
    let rx = match s.pipeline.lock().unwrap().start_calibration(
        w,
        h,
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

fn device_json(d: &crate::device::Device) -> Value {
    json!({
        "id": d.id,
        "name": d.name,
        "default_name": crate::device::default_name(),
        "operator": d.operator,
        "projects": d.projects,
        "info": d.info(),
    })
}

async fn get_device(State(s): State<Shared>) -> Json<Value> {
    Json(device_json(&s.device.get()))
}

#[derive(Deserialize)]
struct DeviceReq {
    name: Option<String>,
    operator: Option<String>,
    /// For new measurements.
    projects: Option<Vec<session::ProjectRef>>,
}

async fn set_device(State(s): State<Shared>, Json(q): Json<DeviceReq>) -> Response {
    let res = s.device.update(|d| {
        if let Some(n) = q.name {
            d.name = n.trim().chars().take(80).collect();
        }
        if let Some(o) = q.operator {
            d.operator = o.trim().chars().take(80).collect();
        }
        if let Some(p) = q.projects {
            d.projects = p;
        }
    });
    match res {
        Ok(d) => Json(device_json(&d)).into_response(),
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
    /// How the image is shown now: `{turn, flip}`.
    orientation: Option<session::Orientation>,
    /// Projects of the new measurement; missing: those chosen for this device.
    projects: Option<Vec<session::ProjectRef>>,
}

async fn start_session(State(s): State<Shared>, Json(req): Json<StartReq>) -> Response {
    let camera = s.camera();
    // Enough that it does not end again at once.
    if disk_space(&s.data_dir).is_some_and(|(free, total)| free < reserve(total) * 6 / 5) {
        return err(StatusCode::INSUFFICIENT_STORAGE, "Der Speicher ist fast voll. Bitte erst Platz schaffen, z. B. alte Messungen löschen.");
    }
    let size = frame_size(&s);
    let mut p = s.pipeline.lock().unwrap();
    if p.recorder.is_some() {
        return err(StatusCode::CONFLICT, "a session is already recording");
    }
    let ff = p
        .flatfield
        .as_ref()
        .filter(|f| p.correction_enabled && (f.width, f.height) == size)
        .map(|f| f.to_bytes());
    let from = p.last_seq.wrapping_add(1);
    match Recorder::start(
        &s.data_dir,
        &req.name,
        &req.notes,
        req.every.unwrap_or(1),
        camera,
        size,
        now_ms(),
        ff.as_deref().map(|b| (b, from)),
    ) {
        Ok(mut rec) => {
            let device = s.device.get();
            rec.meta.device = Some(device.info());
            rec.meta.projects = session::clean_projects(&req.projects.unwrap_or(device.projects));
            if let Err(e) = rec.write_meta() {
                return err(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
            if let Some(o) = req.orientation.filter(|o| o.turn < 4) {
                let o = session::Orientation { from_seq: from, ..o };
                if let Err(e) = rec.set_orientation(o) {
                    return err(StatusCode::INTERNAL_SERVER_ERROR, e);
                }
            }
            let meta = rec.meta.clone();
            p.recorder = Some(rec);
            s.storage.lock().unwrap().stopped = None;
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
    #[serde(default)]
    sensors: Option<serde_json::Value>,
}

async fn add_marker(State(s): State<Shared>, Json(req): Json<MarkerReq>) -> Response {
    let mut p = s.pipeline.lock().unwrap();
    let seq = p.last_seq;
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    let t = now_ms();
    let m = Marker {
        time_ms: t,
        time: local_time(t),
        seq,
        label: req.label,
        note: req.note,
        kind: req.kind,
        sensors: req.sensors,
        audio: None,
        duration_ms: None,
    };
    match rec.add_marker(&m) {
        Ok(()) => Json(m).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Server time and the last frame: where a voice note begins (the client asks
/// when it starts recording and sends both back with the audio).
async fn session_now(State(s): State<Shared>) -> Json<serde_json::Value> {
    let seq = s.pipeline.lock().unwrap().last_seq;
    Json(json!({ "time_ms": now_ms(), "seq": seq }))
}

#[derive(Deserialize)]
struct VoiceReq {
    /// Server time when speaking began (from /api/session/now).
    start_ms: u64,
    seq: u32,
    duration_ms: u64,
    /// File type the browser recorded: webm, ogg, m4a, mp4, wav.
    ext: String,
    #[serde(default)]
    sensors: Option<String>,
}

/// Stores a voice note in a session (also just after it ended) and marks
/// where it began, so it belongs to the frames recorded meanwhile.
async fn add_voice(
    State(s): State<Shared>,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<VoiceReq>,
    body: axum::body::Bytes,
) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    let name = format!("voice-{}.{}", q.start_ms, q.ext);
    if !name.starts_with("voice-") || session::media_mime(&name).is_none() {
        return err(StatusCode::BAD_REQUEST, "unknown audio type");
    }
    if body.is_empty() {
        // The Android app records natively straight into the session folder
        // (keeps running with the screen off) and only registers the file.
        if !dir.join(&name).is_file() {
            return err(StatusCode::BAD_REQUEST, "empty recording");
        }
    } else if let Err(e) = std::fs::write(dir.join(&name), &body) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let m = Marker {
        time_ms: q.start_ms,
        time: local_time(q.start_ms),
        seq: q.seq,
        label: "Tonspur".into(),
        note: String::new(),
        kind: "voice".into(),
        sensors: q.sensors.and_then(|t| serde_json::from_str(&t).ok()),
        audio: Some(name),
        duration_ms: Some(q.duration_ms),
    };
    let mut p = s.pipeline.lock().unwrap();
    let res = match p.recorder.as_mut() {
        Some(rec) if rec.meta.id == id => rec.add_marker(&m),
        _ => {
            drop(p);
            session::append_marker(&dir, &m)
        }
    };
    match res {
        Ok(()) => Json(m).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Sensor readings from the page: motion.csv rows `time_ms,sensor,v0..v4,accuracy`.
async fn add_motion(State(s): State<Shared>, body: String) -> Response {
    let ok = |l: &str| {
        let mut f = l.split(',');
        f.next().is_some_and(|t| t.parse::<u64>().is_ok())
            && f.next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            && l.split(',').count() == 8
    };
    let mut rows = String::with_capacity(body.len());
    for l in body.lines().filter(|l| ok(l)) {
        rows.push_str(l);
        rows.push('\n');
    }
    let mut p = s.pipeline.lock().unwrap();
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    match rec.add_motion(&rows) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn set_motion_info(State(s): State<Shared>, Json(v): Json<serde_json::Value>) -> Response {
    let mut p = s.pipeline.lock().unwrap();
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    match rec.set_motion_info(&v) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// The view was turned or mirrored during the recording; applies from the
/// next frame on.
async fn set_orientation(State(s): State<Shared>, Json(o): Json<session::Orientation>) -> Response {
    if o.turn > 3 {
        return err(StatusCode::BAD_REQUEST, "turn: 0 to 3");
    }
    let mut p = s.pipeline.lock().unwrap();
    let from_seq = p.last_seq.wrapping_add(1);
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    match rec.set_orientation(session::Orientation { from_seq, ..o }) {
        Ok(()) => Json(json!({ "from_seq": from_seq })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct CameraReq {
    /// Thermal frame shown when the picture was taken.
    seq: u32,
    width: u32,
    height: u32,
    /// A (4, column-major) and b (2), comma-separated: see session::CameraPic.
    t: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    strength: f32,
    /// "phone": a picture of the phone camera besides the camera's own
    /// (FLIR ONE), stored in phone.mjpg; otherwise camera.mjpg.
    #[serde(default)]
    stream: String,
}

/// How the camera's own picture (FLIR ONE) lies under the thermal image,
/// sent by the live view whenever it changes; goes with every stored picture.
async fn set_picture_view(State(s): State<Shared>, Json(v): Json<session::PictureView>) -> Response {
    if v.a.iter().chain(&v.b).any(|x| !x.is_finite()) {
        return err(StatusCode::BAD_REQUEST, "a and b must be numbers");
    }
    let v = session::PictureView {
        mode: if v.mode == "edges" { "edges".into() } else { "blend".into() },
        strength: v.strength.clamp(0.0, 1.0),
        ..v
    };
    s.pipeline.lock().unwrap().picture_view = Some(v);
    Json(json!({ "ok": true })).into_response()
}

/// Camera picture (JPEG, full size) taken together with thermal frame `seq`
/// of the running recording.
async fn add_camera(
    State(s): State<Shared>,
    axum::extract::Query(q): axum::extract::Query<CameraReq>,
    body: axum::body::Bytes,
) -> Response {
    let t: Vec<f32> = q.t.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    if t.len() != 6 || t.iter().any(|v| !v.is_finite()) || !body.starts_with(&[0xff, 0xd8]) {
        return err(StatusCode::BAD_REQUEST, "expected a JPEG and t=a0,a1,a2,a3,b0,b1");
    }
    let pic = session::CameraPic {
        seq: q.seq,
        time_ms: 0,
        off: 0,
        len: 0,
        width: q.width,
        height: q.height,
        a: [t[0], t[1], t[2], t[3]],
        b: [t[4], t[5]],
        mode: if q.mode == "edges" { "edges".into() } else { "blend".into() },
        strength: q.strength.clamp(0.0, 1.0),
        dt_ms: 0,
    };
    let mut p = s.pipeline.lock().unwrap();
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    let stream = if q.stream == "phone" { session::PicStream::Phone } else { session::PicStream::Camera };
    match rec.add_picture(stream, &body, pic) {
        Ok(stored) => Json(json!({ "stored": stored.is_some() })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// A media file of a session (with Range requests, so playback can start
/// anywhere in a long track).
/// Writes a file of a stored session afterwards (session::writable), then
/// renews frames.csv / README.md.
async fn put_file(State(s): State<Shared>, Path((id, name)): Path<(String, String)>, body: axum::body::Bytes) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    if !session::writable(&name) {
        return err(StatusCode::FORBIDDEN, "file not writable");
    }
    if name.ends_with(".json") && serde_json::from_slice::<serde_json::Value>(&body).is_err() {
        return err(StatusCode::BAD_REQUEST, "invalid JSON");
    }
    let res = tokio::task::spawn_blocking(move || {
        let written = session::write_file(&dir, &name, &body)?;
        if written && name != "camera.orig.jsonl" {
            if let Err(e) = crate::derive::write(&dir) {
                tracing::warn!("frames.csv: {e}");
            }
        }
        Ok::<_, std::io::Error>(written)
    })
    .await;
    match res {
        Ok(Ok(written)) => Json(serde_json::json!({ "written": written })).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Deletes a sound track of a stored session (session::delete_voice).
async fn delete_file(State(s): State<Shared>, Path((id, name)): Path<(String, String)>) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    {
        let p = s.pipeline.lock().unwrap();
        if p.recorder.as_ref().is_some_and(|r| r.meta.id == id) {
            return err(StatusCode::CONFLICT, "measurement still running");
        }
    }
    let res = tokio::task::spawn_blocking(move || {
        session::delete_voice(&dir, &name)?;
        if let Err(e) = crate::derive::write(&dir) {
            tracing::warn!("frames.csv: {e}");
        }
        Ok::<_, std::io::Error>(())
    })
    .await;
    match res {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => err(StatusCode::FORBIDDEN, e),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn get_media(
    State(s): State<Shared>,
    Path((id, name)): Path<(String, String)>,
    req: axum::extract::Request,
) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    let Some(mime) = session::media_mime(&name) else {
        return err(StatusCode::NOT_FOUND, "no such file");
    };
    use tower::ServiceExt;
    let file = tower_http::services::ServeFile::new_with_mime(dir.join(&name), &mime.parse().unwrap());
    // ServeFile cannot fail (Infallible); errors are already responses.
    let Ok(r) = file.oneshot(req).await;
    r.into_response()
}

/// Phone sensor data during a recording: stored with the sequence number of
/// the last frame and the server time, so it lines up with the frames.
async fn add_sensors(State(s): State<Shared>, Json(mut body): Json<serde_json::Value>) -> Response {
    let Some(obj) = body.as_object_mut() else {
        return err(StatusCode::BAD_REQUEST, "expected a JSON object");
    };
    let mut p = s.pipeline.lock().unwrap();
    let seq = p.last_seq;
    let Some(rec) = p.recorder.as_mut() else {
        return err(StatusCode::CONFLICT, "not recording");
    };
    obj.insert("seq".into(), seq.into());
    obj.insert("server_ms".into(), now_ms().into());
    match rec.add_sensors(&body) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_sessions(State(s): State<Shared>) -> Response {
    let data = s.data_dir.clone();
    Json(
        tokio::task::spawn_blocking(move || session::list(&data))
            .await
            .unwrap_or_default(),
    )
    .into_response()
}

async fn get_session(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    match (session::read_meta(&dir), session::read_markers(&dir)) {
        (Ok(meta), Ok(markers)) => {
            Json(json!({ "session": meta, "markers": markers })).into_response()
        }
        (Err(e), _) | (_, Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct PatchReq {
    name: Option<String>,
    notes: Option<String>,
    projects: Option<Vec<session::ProjectRef>>,
}

async fn patch_session(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Json(req): Json<PatchReq>,
) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    {
        let mut p = s.pipeline.lock().unwrap();
        if let Some(rec) = p.recorder.as_mut().filter(|r| r.meta.id == id) {
            // The running recorder owns session.json; change it there.
            if let Some(n) = &req.name {
                rec.meta.name = n.trim().to_string();
            }
            if let Some(n) = &req.notes {
                rec.meta.notes = n.clone();
            }
            if let Some(p) = &req.projects {
                rec.meta.projects = session::clean_projects(p);
            }
            return match rec.write_meta() {
                Ok(()) => Json(rec.meta.clone()).into_response(),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
            };
        }
    }
    match session::update_meta(&dir, req.name.as_deref(), req.notes.as_deref(), req.projects.as_deref()) {
        Ok(m) => Json(m).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn delete_session(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    if recording_id(&s).as_deref() == Some(id.as_str()) {
        return err(StatusCode::CONFLICT, "session is still recording");
    }
    s.analysis.forget(&id);
    match tokio::task::spawn_blocking(move || std::fs::remove_dir_all(dir)).await {
        Ok(Ok(())) => {
            tracing::info!("deleted session {id}");
            Json(json!({ "deleted": id })).into_response()
        }
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Reads a request body as a blocking stream (for unpacking while it arrives).
struct BodyReader {
    rx: tokio::sync::mpsc::Receiver<Result<axum::body::Bytes, std::io::Error>>,
    buf: axum::body::Bytes,
}

impl std::io::Read for BodyReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.buf.is_empty() {
            match self.rx.blocking_recv() {
                Some(Ok(b)) => self.buf = b,
                Some(Err(e)) => return Err(e),
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf.split_to(n));
        Ok(n)
    }
}

/// Imports a measurement archive (.tar from "Rohdaten"), e.g. from the phone onto the PC.
async fn import_session(State(s): State<Shared>, headers: axum::http::HeaderMap, body: axum::body::Body) -> Response {
    use tokio_stream::StreamExt;
    let size = headers.get(axum::http::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if let (Some(size), Some((free, _))) = (size, disk_space(&s.data_dir)) {
        if size > free {
            let text = format!("Zu wenig Speicher frei: gebraucht werden {:.1} GB, frei sind {:.1} GB", size as f64 / 1e9, free as f64 / 1e9);
            return err(StatusCode::INSUFFICIENT_STORAGE, text);
        }
    }
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    let data = s.data_dir.clone();
    let job = tokio::task::spawn_blocking(move || {
        let mut r = std::io::BufReader::with_capacity(256 << 10, BodyReader { rx, buf: Default::default() });
        let res = session::import_tar(&data, &mut r);
        // Read to the end so the client is not cut off while still sending.
        let _ = std::io::copy(&mut r, &mut std::io::sink());
        res
    });
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let item = chunk.map_err(std::io::Error::other);
        let failed = item.is_err();
        if tx.send(item).await.is_err() || failed {
            break;
        }
    }
    drop(tx);
    match job.await {
        Ok(Ok(id)) => {
            tracing::info!("imported session {id}");
            Json(json!({ "id": id })).into_response()
        }
        Ok(Err(e @ session::ImportError::Exists(_))) => err(StatusCode::CONFLICT, e),
        Ok(Err(e @ session::ImportError::Invalid(_))) => err(StatusCode::BAD_REQUEST, e),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn io_err(e: std::io::Error) -> Response {
    let code = if e.kind() == std::io::ErrorKind::NotFound {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    err(code, e)
}

#[derive(Deserialize)]
struct TimelineQuery {
    max: Option<usize>,
}

async fn session_timeline(
    State(s): State<Shared>,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<TimelineQuery>,
) -> Response {
    let r = tokio::task::spawn_blocking(move || {
        let idx = s.analysis.get(&s.data_dir, &id)?;
        let idx = idx.lock().unwrap();
        Ok::<_, std::io::Error>(analysis::timeline(
            &idx,
            q.max.unwrap_or(1500).clamp(10, 20_000),
        ))
    })
    .await;
    match r {
        Ok(Ok(t)) => Json(t).into_response(),
        Ok(Err(e)) => io_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct FrameQuery {
    /// `raw=1`: without halo correction.
    #[serde(default)]
    raw: u8,
}

async fn session_frame(
    State(s): State<Shared>,
    Path((id, index)): Path<(String, usize)>,
    axum::extract::Query(q): axum::extract::Query<FrameQuery>,
) -> Response {
    let r = tokio::task::spawn_blocking(move || {
        let idx = s.analysis.get(&s.data_dir, &id)?;
        let idx = idx.lock().unwrap();
        let (e, f) = idx.frame(index, q.raw == 0)?;
        Ok::<_, std::io::Error>(isotherm_core::wire::encode(&f, e.seq, e.time_ms))
    })
    .await;
    match r {
        Ok(Ok(pkt)) => (
            [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
            pkt,
        )
            .into_response(),
        Ok(Err(e)) => io_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn session_track(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Json(req): Json<TrackReq>,
) -> Response {
    if req.rois.is_empty() || req.rois.len() > 32 {
        return err(StatusCode::BAD_REQUEST, "1 to 32 regions");
    }
    let r = tokio::task::spawn_blocking(move || {
        let idx = s.analysis.get(&s.data_dir, &id)?;
        let idx = idx.lock().unwrap();
        analysis::track(&idx, &req)
    })
    .await;
    match r {
        Ok(Ok(t)) => Json(t).into_response(),
        Ok(Err(e)) => io_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn get_analysis(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    match std::fs::read(dir.join("analysis.json")) {
        Ok(b) => ([(axum::http::header::CONTENT_TYPE, "application/json")], b).into_response(),
        Err(_) => Json(json!({})).into_response(),
    }
}

async fn put_analysis(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Json(v): Json<serde_json::Value>,
) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    let bytes = serde_json::to_vec_pretty(&v).unwrap_or_default();
    if bytes.len() > 1 << 20 {
        return err(StatusCode::PAYLOAD_TOO_LARGE, "analysis too large");
    }
    // Nothing new: the file keeps its time, so it is not synchronised again.
    if std::fs::read(dir.join("analysis.json")).is_ok_and(|b| b == bytes) {
        return Json(v).into_response();
    }
    let tmp = dir.join("analysis.json.tmp");
    match std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, dir.join("analysis.json")))
    {
        Ok(()) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct ArchiveQuery {
    /// Bytes per part; without it the archive is one file.
    size: Option<u64>,
    /// Which part, from 1.
    part: Option<u64>,
    /// From /archive: refuses parts of an archive that has changed since.
    tag: Option<String>,
}

/// What is handed out: a stored measurement, or an excerpt made of one.
enum Src {
    Session(String),
    Excerpt(String),
}

impl Src {
    /// Its folder and the id it goes by (the folder's name).
    fn dir(&self, s: &Shared) -> Result<(std::path::PathBuf, String), Response> {
        let dir = match self {
            Src::Session(id) => session::session_dir(&s.data_dir, id),
            Src::Excerpt(key) => crate::excerpt::dir(&s.data_dir, key),
        };
        let dir = dir.ok_or_else(|| match self {
            Src::Session(_) => err(StatusCode::NOT_FOUND, "no such session"),
            Src::Excerpt(_) => err(StatusCode::NOT_FOUND, "Der Ausschnitt ist nicht mehr da (er wird nach einem Tag gelöscht). Bitte neu erstellen."),
        })?;
        let id = dir.file_name().and_then(|n| n.to_str()).unwrap_or("session").to_string();
        Ok((dir, id))
    }
}

/// Plans the archive, or says why it cannot be had; with the id it goes by.
async fn plan(s: &Shared, src: &Src, size: Option<u64>) -> Result<(Archive, String), Response> {
    let (dir, id) = src.dir(s)?;
    if let Src::Session(sid) = src {
        if size.is_some() && recording_id(s).as_deref() == Some(sid.as_str()) {
            return Err(err(StatusCode::CONFLICT, "Die Messung läuft noch. In Teilen geht es erst, wenn sie beendet ist."));
        }
    }
    let a = match tokio::task::spawn_blocking(move || Archive::plan(&dir)).await {
        Ok(Ok(a)) => a,
        Ok(Err(e)) => return Err(io_err(e)),
        Err(e) => return Err(err(StatusCode::INTERNAL_SERVER_ERROR, e)),
    };
    if let Some(size) = size {
        if size < MIN_PART || a.parts(size) > MAX_PARTS {
            return Err(err(StatusCode::BAD_REQUEST, "Die Teile sind zu klein gewählt (es wären mehr als 999)"));
        }
    }
    Ok((a, id))
}

/// Size, number of parts and tag of the archive.
async fn archive_info(State(s): State<Shared>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<ArchiveQuery>) -> Response {
    info(&s, Src::Session(id), q).await
}

async fn excerpt_info(State(s): State<Shared>, Path(key): Path<String>, axum::extract::Query(q): axum::extract::Query<ArchiveQuery>) -> Response {
    info(&s, Src::Excerpt(key), q).await
}

async fn info(s: &Shared, src: Src, q: ArchiveQuery) -> Response {
    match plan(s, &src, q.size).await {
        Ok((a, id)) => Json(json!({ "bytes": a.len, "parts": q.size.map_or(1, |n| a.parts(n)), "tag": a.tag, "id": id })).into_response(),
        Err(r) => r,
    }
}

/// Streams the session as a tar archive, or one part of it.
async fn download_session(State(s): State<Shared>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<ArchiveQuery>) -> Response {
    download(&s, Src::Session(id), q).await
}

async fn download_excerpt(State(s): State<Shared>, Path(key): Path<String>, axum::extract::Query(q): axum::extract::Query<ArchiveQuery>) -> Response {
    download(&s, Src::Excerpt(key), q).await
}

/// Makes an excerpt of a stored measurement (excerpt.rs); it is then had
/// like a measurement under /api/excerpts/{key}/….
async fn make_excerpt(State(s): State<Shared>, Path(id): Path<String>, Json(o): Json<crate::excerpt::Options>) -> Response {
    let Some(dir) = session::session_dir(&s.data_dir, &id) else {
        return err(StatusCode::NOT_FOUND, "no such session");
    };
    let data = s.data_dir.clone();
    match tokio::task::spawn_blocking(move || {
        let (key, out) = crate::excerpt::create(&data, &dir, &o)?;
        Ok::<_, std::io::Error>((key, session::read_meta(&out)?))
    })
    .await
    {
        Ok(Ok((key, m))) => Json(json!({ "key": key, "session": m })).into_response(),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::InvalidInput => err(StatusCode::BAD_REQUEST, e),
        Ok(Err(e)) => io_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Part `part` (from 1) of `size` bytes, or all: byte range and file name.
fn piece(a: &Archive, id: &str, size: Option<u64>, part: Option<u64>) -> Option<(u64, u64, String)> {
    match size {
        None => Some((0, a.len, format!("isotherm-{id}.tar"))),
        Some(size) => {
            let part = part.unwrap_or(1);
            if part < 1 || part > a.parts(size) {
                return None;
            }
            Some(((part - 1) * size, (part * size).min(a.len), format!("isotherm-{id}.tar.{part:03}")))
        }
    }
}

async fn download(s: &Shared, src: Src, q: ArchiveQuery) -> Response {
    let (a, id) = match plan(s, &src, q.size).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    if q.tag.is_some_and(|t| t != a.tag) {
        return err(StatusCode::CONFLICT, "Die Messung wurde inzwischen geändert. Bitte alle Teile noch einmal laden.");
    }
    let Some((from, to, name)) = piece(&a, &id, q.size, q.part) else {
        return err(StatusCode::NOT_FOUND, "no such part");
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(8);

    struct ChanWriter(tokio::sync::mpsc::Sender<Result<axum::body::Bytes, std::io::Error>>);
    impl std::io::Write for ChanWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .blocking_send(Ok(axum::body::Bytes::copy_from_slice(buf)))
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "client gone"))?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    tokio::task::spawn_blocking(move || {
        let mut w = std::io::BufWriter::with_capacity(256 << 10, ChanWriter(tx.clone()));
        let res = a.write(from, to, &mut w).and_then(|_| std::io::Write::flush(&mut w));
        if let Err(e) = res {
            if e.kind() != std::io::ErrorKind::BrokenPipe {
                tracing::error!("download: {e}");
            }
            let _ = tx.blocking_send(Err(e));
        }
    });
    // With the length announced, a download that breaks off counts as failed.
    (
        [
            (axum::http::header::CONTENT_TYPE, "application/x-tar".to_string()),
            (axum::http::header::CONTENT_LENGTH, (to - from).to_string()),
            (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx)),
    )
        .into_response()
}

// --- Saving on this computer (desktop window) ---------------------------------
//
// The app's own window has no download bar: a large download there gave no
// sign of life. So the server writes the archive into the downloads folder
// itself (where the window would have put it) and reports how far it is.

/// How far saving is; one job at a time.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct SaveState {
    pub active: bool,
    /// Bytes written and to write, over all files of the job.
    pub done: u64,
    pub total: u64,
    /// File being written.
    pub current: String,
    /// Files finished.
    pub files: Vec<String>,
    pub error: Option<String>,
    pub dir: String,
    #[serde(skip)]
    cancel: bool,
}

#[derive(Deserialize)]
struct SaveReq {
    /// A stored measurement, or an excerpt (key from /excerpt).
    session: Option<String>,
    excerpt: Option<String>,
    size: Option<u64>,
    /// Parts to save (from 1); default all.
    parts: Option<Vec<u64>>,
    tag: Option<String>,
}

/// Only for the window on this computer, not for other devices.
fn local_save(s: &Shared, cut: &Option<axum::extract::Extension<crate::remote::Cut>>) -> Option<std::path::PathBuf> {
    if cut.is_some() {
        return None;
    }
    s.save_dir.clone()
}

async fn save_state(State(s): State<Shared>, cut: Option<axum::extract::Extension<crate::remote::Cut>>) -> Json<Value> {
    let Some(dir) = local_save(&s, &cut) else {
        return Json(json!({ "available": false }));
    };
    let st = s.saving.lock().unwrap().clone();
    let mut v = serde_json::to_value(st).unwrap_or_default();
    v["available"] = true.into();
    v["dir"] = dir.display().to_string().into();
    Json(v)
}

async fn save_cancel(State(s): State<Shared>, cut: Option<axum::extract::Extension<crate::remote::Cut>>) -> Response {
    if local_save(&s, &cut).is_none() {
        return err(StatusCode::FORBIDDEN, "not here");
    }
    s.saving.lock().unwrap().cancel = true;
    Json(json!({})).into_response()
}

/// A stem `isotherm-<id>`, or with " (2)" etc. when one of the files is there.
fn free_stem(dir: &std::path::Path, id: &str, names: &[String]) -> String {
    let base = format!("isotherm-{id}");
    (1..1000)
        .map(|i| if i == 1 { base.clone() } else { format!("{base} ({i})") })
        .find(|stem| names.iter().all(|n| !dir.join(n.replacen(&base, stem, 1)).exists()))
        .unwrap_or(base)
}

async fn save_start(State(s): State<Shared>, cut: Option<axum::extract::Extension<crate::remote::Cut>>, Json(req): Json<SaveReq>) -> Response {
    let Some(dir) = local_save(&s, &cut) else {
        return err(StatusCode::FORBIDDEN, "Speichern auf dem Rechner geht nur im Fenster der App.");
    };
    let src = match (req.session, req.excerpt) {
        (_, Some(key)) => Src::Excerpt(key),
        (Some(id), None) => Src::Session(id),
        (None, None) => return err(StatusCode::BAD_REQUEST, "session or excerpt"),
    };
    let (a, id) = match plan(&s, &src, req.size).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    if req.tag.is_some_and(|t| t != a.tag) {
        return err(StatusCode::CONFLICT, "Die Messung wurde inzwischen geändert. Bitte alle Teile noch einmal laden.");
    }
    let parts: Vec<Option<u64>> = match (req.size, req.parts) {
        (None, _) => vec![None],
        (Some(size), None) => (1..=a.parts(size)).map(Some).collect(),
        (Some(_), Some(p)) => p.into_iter().map(Some).collect(),
    };
    let mut pieces = Vec::new();
    for p in parts {
        match piece(&a, &id, req.size, p) {
            Some(x) => pieces.push(x),
            None => return err(StatusCode::NOT_FOUND, "no such part"),
        }
    }
    {
        let mut st = s.saving.lock().unwrap();
        if st.active {
            return err(StatusCode::CONFLICT, "Es wird gerade schon gespeichert.");
        }
        *st = SaveState { active: true, total: pieces.iter().map(|p| p.1 - p.0).sum(), dir: dir.display().to_string(), ..Default::default() };
    }
    if let Err(e) = std::fs::create_dir_all(&dir) {
        let mut st = s.saving.lock().unwrap();
        st.active = false;
        st.error = Some(format!("{}: {e}", dir.display()));
        return err(StatusCode::INTERNAL_SERVER_ERROR, st.error.clone().unwrap());
    }
    let names: Vec<String> = pieces.iter().map(|p| p.2.clone()).collect();
    let stem = free_stem(&dir, &id, &names);
    let state = s.saving.clone();
    let base = format!("isotherm-{id}");
    let shown = dir.display().to_string();
    std::thread::spawn(move || {
        /// Counts what is written into the state; stops when cancelled.
        struct Counting<'a> {
            file: std::fs::File,
            state: &'a std::sync::Mutex<SaveState>,
        }
        impl std::io::Write for Counting<'_> {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let n = self.file.write(buf)?;
                let mut st = self.state.lock().unwrap();
                if st.cancel {
                    return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "abgebrochen"));
                }
                st.done += n as u64;
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.file.flush()
            }
        }
        for (from, to, name) in pieces {
            let name = name.replacen(&base, &stem, 1);
            let path = dir.join(&name);
            let tmp = dir.join(format!("{name}.part"));
            state.lock().unwrap().current = name.clone();
            let res = std::fs::File::create(&tmp).and_then(|file| {
                let mut w = std::io::BufWriter::with_capacity(1 << 20, Counting { file, state: &state });
                a.write(from, to, &mut w)?;
                let c = w.into_inner().map_err(|e| e.into_error())?;
                c.file.sync_all()?;
                drop(c);
                std::fs::rename(&tmp, &path)
            });
            let mut st = state.lock().unwrap();
            match res {
                Ok(()) => st.files.push(name),
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    tracing::warn!("save {}: {e}", path.display());
                    st.error = Some(format!("{name}: {e}"));
                    break;
                }
            }
        }
        let mut st = state.lock().unwrap();
        st.active = false;
        st.cancel = false;
        st.current.clear();
        tracing::info!("saved {} file(s) to {}", st.files.len(), st.dir);
    });
    Json(json!({ "started": true, "dir": shown })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body.map_or(Body::empty(), |b| Body::from(b.to_string())))
            .unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        let code = r.status();
        let bytes = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
        (code, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn saves_into_the_download_folder_with_progress() {
        let tmp = std::env::temp_dir().join(format!("isotherm-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("sessions/m1");
        std::fs::create_dir_all(&dir).unwrap();
        let meta = json!({
            "format": "isotherm-session/1", "id": "m1", "name": "Messung", "started": "", "started_ms": 1u64,
            "ended": null, "ended_ms": null, "camera": {}, "width": 4, "height": 2, "raw_to_celsius": "",
            "record_every": 1, "frames": 0, "bytes": 0, "dropped": 0, "markers": 0, "flatfields": [],
        });
        std::fs::write(dir.join("session.json"), meta.to_string()).unwrap();
        std::fs::write(dir.join("frames.isr"), vec![7u8; 300_000]).unwrap();

        let mut s = Shared::new(tmp.clone());
        s.save_dir = Some(tmp.join("Downloads"));
        let app = routes().with_state(s);
        let wait = || async {
            for _ in 0..200 {
                let (_, st) = call(&app, "GET", "/api/save", None).await;
                if st["active"] == false {
                    return st;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("still saving");
        };

        let (code, _) = call(&app, "POST", "/api/save", Some(json!({ "session": "m1" }))).await;
        assert_eq!(code, StatusCode::OK);
        let st = wait().await;
        assert_eq!(st["error"], Value::Null);
        assert_eq!(st["done"], st["total"]);
        let tar = std::fs::read(tmp.join("Downloads/isotherm-m1.tar")).unwrap();
        let a = Archive::plan(&dir).unwrap();
        assert_eq!(tar.len() as u64, a.len);

        // In parts, twice: the second time the names are taken, so " (2)".
        for stem in ["isotherm-m1", "isotherm-m1 (2)"] {
            let (code, _) = call(&app, "POST", "/api/save", Some(json!({ "session": "m1", "size": 100_000 }))).await;
            assert_eq!(code, StatusCode::OK);
            let st = wait().await;
            assert_eq!(st["files"].as_array().unwrap().len() as u64, a.parts(100_000));
            let mut joined = Vec::new();
            for n in 1..=a.parts(100_000) {
                joined.extend(std::fs::read(tmp.join(format!("Downloads/{stem}.tar.{n:03}"))).unwrap());
            }
            assert_eq!(joined, tar);
        }
        assert!(!std::fs::read_dir(tmp.join("Downloads")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
