mod api;
mod capture;
mod export;
mod pipeline;
mod session;
mod v4l2;

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use clap::{Parser, Subcommand};
use tokio::sync::broadcast::error::RecvError;
use tower_http::services::{ServeDir, ServeFile};

use capture::{Shared, Source};

/// Isotherm: thermal camera in the browser, measurement recording and export.
#[derive(Parser, Debug)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    #[command(flatten)]
    serve: ServeArgs,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run the server (default).
    Serve(ServeArgs),
    /// Export a recorded session to NumPy/CSV.
    Export(export::ExportArgs),
}

#[derive(clap::Args, Debug)]
struct ServeArgs {
    /// V4L2 device; by default the first /dev/video* that accepts 256x384 YUYV.
    #[arg(short, long)]
    device: Option<PathBuf>,

    /// Use synthetic frames instead of a camera.
    #[arg(long, conflicts_with_all = ["device", "replay"])]
    demo: bool,

    /// Replay a session directory, or a raw UVC dump file (v4l2-ctl --stream-to), in a loop.
    #[arg(long, conflicts_with = "device")]
    replay: Option<PathBuf>,

    /// Address to listen on.
    #[arg(short, long, default_value = "0.0.0.0:8080")]
    listen: SocketAddr,

    /// Directory with the built web UI.
    #[arg(long, default_value = "web/dist")]
    web: PathBuf,

    /// Where calibration and sessions are stored.
    #[arg(long, default_value = "data")]
    data: PathBuf,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    match cli.cmd {
        Some(Cmd::Export(a)) => export::run(a),
        Some(Cmd::Serve(a)) => serve(a).await,
        None => serve(cli.serve).await,
    }
}

async fn serve(args: ServeArgs) -> anyhow::Result<()> {
    let source = match (args.demo, args.replay, args.device) {
        (true, _, _) => Source::Demo,
        (_, Some(r), _) => Source::Replay(r),
        (_, _, Some(p)) => Source::Device(p),
        _ => Source::Auto,
    };
    std::fs::create_dir_all(session::sessions_dir(&args.data))?;
    let shared = Shared::new(args.data.clone());
    capture::spawn(source, shared.clone());

    if !args.web.join("index.html").exists() {
        tracing::warn!("no web UI at {} (run `npm run build` in web/)", args.web.display());
    }
    let static_files =
        ServeDir::new(&args.web).not_found_service(ServeFile::new(args.web.join("index.html")));

    let app = Router::new()
        .route("/ws", get(ws_handler))
        .merge(api::routes())
        .fallback_service(static_files)
        .with_state(shared.clone());

    let listener = tokio::net::TcpListener::bind(args.listen).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            anyhow::anyhow!(
                "port {} is already in use (is Isotherm already running?); pick another one, e.g. `make run PORT=9000`",
                args.listen.port()
            )
        } else {
            anyhow::anyhow!("cannot listen on {}: {e}", args.listen)
        }
    })?;
    tracing::info!("listening on http://{}", args.listen);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;

    // Close a running session cleanly so session.json has its end time.
    let rec = shared.pipeline.lock().unwrap().recorder.take();
    if let Some(rec) = rec {
        rec.stop(capture::now_ms())?;
    }
    Ok(())
}

async fn ws_handler(ws: WebSocketUpgrade, State(shared): State<Shared>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_frames(socket, shared))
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
