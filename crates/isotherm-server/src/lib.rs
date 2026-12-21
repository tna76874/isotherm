//! Isotherm server as a library: the `isotherm` binary and the Android app
//! both run [`serve`].

pub mod analysis;
pub mod api;
pub mod archive;
pub mod cameras;
pub mod capture;
pub mod cli;
pub mod derive;
pub mod excerpt;
pub mod device;
pub mod export;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub mod infiray;
pub mod launch;
pub mod logbuf;
pub mod nextcloud;
pub mod pipeline;
pub mod remote;
pub mod session;
pub mod storage;
pub mod ui;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub mod uvc;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub mod flirone;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub mod v4l2;
#[cfg(windows)]
mod msmf;
#[cfg(feature = "window")]
pub mod window;

use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, State};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use tokio::sync::broadcast::error::RecvError;

pub use capture::{Shared, Source};

pub struct Options {
    pub source: Source,
    pub listen: SocketAddr,
    /// Directory with the built web UI; `None`: built-in or default directory.
    pub web: Option<PathBuf>,
    pub ui: ui::Ui,
    /// Where calibration and sessions are stored.
    pub data: PathBuf,
    /// Where the Nextcloud login is kept; `None`: in `data`. On Android a place
    /// no other app can read.
    pub private: Option<PathBuf>,
    /// Desktop window: the server itself saves downloads here (see
    /// api::save), with progress; `None`: the browser or the app does it.
    pub save_dir: Option<PathBuf>,
}

/// Binds the listening socket (port 0 picks a free one).
pub async fn bind(addr: SocketAddr) -> anyhow::Result<tokio::net::TcpListener> {
    tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            anyhow::anyhow!(
                "port {} is already in use (is Isotherm already running?); pick another one, e.g. `make run PORT=9000`",
                addr.port()
            )
        } else {
            anyhow::anyhow!("cannot listen on {addr}: {e}")
        }
    })
}

/// Runs capture and HTTP server on `listener` until `shutdown` completes,
/// then closes a running recording cleanly.
pub async fn serve(
    opts: Options,
    listener: tokio::net::TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(session::sessions_dir(&opts.data))?;
    let private = opts.private.clone().unwrap_or(opts.data.clone());
    let mut shared = Shared::new(opts.data.clone());
    shared.save_dir = opts.save_dir.clone();
    excerpt::cleanup(&opts.data, 0);
    shared.device = std::sync::Arc::new(device::Store::load(&private));
    capture::spawn(opts.source, shared.clone());

    let app = Router::new()
        .route("/ws", get(ws_handler))
        .merge(api::routes());
    let app = ui::attach(app, opts.ui, opts.web).with_state(shared.clone());
    let remote = remote::Remote::new(listener.local_addr()?.ip().is_loopback());
    let app = remote.attach(app);
    // After that: other devices in the network do not get at the Nextcloud.
    let cloud = nextcloud::Cloud::start(shared.clone(), private);
    let app = app.merge(nextcloud::routes(cloud.clone()));
    let watch = tokio::spawn(storage::watch(shared.clone()));

    tracing::info!("listening on http://{}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    remote.stop();
    cloud.stop();
    watch.abort();

    // Close a running session cleanly so session.json has its end time.
    let rec = shared.pipeline.lock().unwrap().recorder.take();
    if let Some(rec) = rec {
        rec.stop(capture::now_ms())?;
    }
    Ok(())
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    cut: Option<Extension<remote::Cut>>,
    State(shared): State<Shared>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| async move {
        match cut {
            // Another device: until remote control is switched off.
            Some(Extension(cut)) => tokio::select! {
                _ = stream_frames(socket, shared) => {}
                _ = cut.wait() => {}
            },
            None => stream_frames(socket, shared).await,
        }
    })
}

async fn stream_frames(mut socket: WebSocket, shared: Shared) {
    let mut rx = shared.frames.subscribe();
    loop {
        tokio::select! {
            frame = rx.recv() => match frame {
                Ok(pkt) => {
                    if socket.send(Message::Binary(pkt.as_ref().clone().into())).await.is_err() {
                        break;
                    }
                }
                // A slow client misses frames instead of building a backlog.
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}
