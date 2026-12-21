//! The command line, for `isotherm` and for the game as a program of its own.

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use crate::ui::Ui;
use crate::{bind, export, serve, Options, Source};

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
    /// Run the server (default), reachable from other devices.
    Serve(ServeArgs),
    /// Desktop: start and open the measuring app in its own window.
    App(LaunchArgs),
    /// Desktop: start and open the game full screen (kiosk).
    Game(LaunchArgs),
    /// Export a recorded session to NumPy/CSV.
    Export(export::ExportArgs),
}

#[derive(clap::Args, Debug)]
struct SourceArgs {
    /// V4L2 device; by default the first /dev/video* that accepts 256x384 YUYV.
    #[arg(short, long)]
    device: Option<PathBuf>,

    /// Use synthetic frames instead of a camera.
    #[arg(long, conflicts_with_all = ["device", "replay"])]
    demo: bool,

    /// Replay a session directory, a raw UVC dump file (v4l2-ctl --stream-to) or a
    /// FLIR ONE dump (bulk data of endpoint 0x85), in a loop.
    #[arg(long, conflicts_with = "device")]
    replay: Option<PathBuf>,

    /// Read the camera directly over USB instead of V4L2 (as the Android app
    /// does). Optionally the device node, e.g. /dev/bus/usb/001/007.
    #[arg(long, num_args = 0..=1, default_missing_value = "", conflicts_with_all = ["device", "replay", "demo"])]
    usb: Option<PathBuf>,
}

impl SourceArgs {
    fn source(self) -> Source {
        if let Some(p) = self.usb {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            return Source::Usb(Some(p).filter(|p| !p.as_os_str().is_empty()));
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            {
                let _ = p;
                eprintln!("--usb is only available on Linux; using the camera driver instead");
            }
        }
        match (self.demo, self.replay, self.device) {
            (true, _, _) => Source::Demo,
            (_, Some(r), _) => Source::Replay(r),
            (_, _, Some(p)) => Source::Device(p),
            _ => Source::Auto,
        }
    }
}

#[derive(clap::Args, Debug)]
struct ServeArgs {
    #[command(flatten)]
    source: SourceArgs,

    /// Address to listen on.
    #[arg(short, long, default_value = "0.0.0.0:8080")]
    listen: SocketAddr,

    /// Directory with the built web UI (default: built in, or web/dist).
    #[arg(long)]
    web: Option<PathBuf>,

    /// Which UI to serve.
    #[arg(long, value_enum, default_value_t = Ui::App)]
    ui: Ui,

    /// Where calibration and sessions are stored.
    #[arg(long, default_value = "data")]
    data: PathBuf,
}

#[derive(clap::Args, Debug)]
struct LaunchArgs {
    #[command(flatten)]
    source: SourceArgs,

    /// Address to listen on; port 0 picks a free one. Use 0.0.0.0:8080 to
    /// also reach the app from a phone or tablet.
    #[arg(short, long, default_value = "127.0.0.1:0")]
    listen: SocketAddr,

    /// Directory with the built web UI (default: built in).
    #[arg(long)]
    web: Option<PathBuf>,

    /// Where calibration and sessions are stored (default ~/.local/share/isotherm).
    #[arg(long)]
    data: Option<PathBuf>,

    /// Do not open a window; just print the address.
    #[arg(long)]
    no_window: bool,
}

/// The game as a program of its own: starts it right away.
#[derive(Parser, Debug)]
#[command(name = "waermespiel", version, about = "Wärmespiel: movement games in front of a thermal camera")]
struct GameCli {
    #[command(flatten)]
    launch: LaunchArgs,
}

fn start() {
    #[cfg(windows)]
    attach_console();
    tracing_subscriber::fmt()
        .with_writer(|| crate::logbuf::Tee(std::io::stderr()))
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
}

#[tokio::main]
pub async fn game() -> anyhow::Result<()> {
    start();
    launch(GameCli::parse().launch, Ui::Game).await
}

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    start();
    // Started without arguments from a desktop (Windows double-click, Flatpak
    // with its own window): open the measuring app.
    let cli = if (cfg!(windows) || cfg!(feature = "window")) && std::env::args_os().len() <= 1 {
        Cli::parse_from(["isotherm", "app"])
    } else {
        Cli::parse()
    };
    match cli.cmd {
        Some(Cmd::Export(a)) => export::run(a),
        Some(Cmd::App(a)) => launch(a, Ui::App).await,
        Some(Cmd::Game(a)) => launch(a, Ui::Game).await,
        Some(Cmd::Serve(a)) => run_server(a).await,
        None => run_server(cli.serve).await,
    }
}

async fn run_server(a: ServeArgs) -> anyhow::Result<()> {
    let listener = bind(a.listen).await?;
    let opts = Options {
        source: a.source.source(),
        listen: a.listen,
        web: a.web,
        ui: a.ui,
        data: a.data,
        private: None,
        save_dir: None,
    };
    serve(opts, listener, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}

async fn launch(a: LaunchArgs, ui: Ui) -> anyhow::Result<()> {
    use crate::launch;

    let data = a.data.unwrap_or_else(launch::default_data_dir);
    let listener = bind(a.listen).await?;
    let addr = listener.local_addr()?;
    let host = if addr.ip().is_unspecified() {
        "127.0.0.1".to_string()
    } else {
        addr.ip().to_string()
    };
    let url = format!("http://{host}:{}/", addr.port());
    println!("Isotherm läuft: {url}   (Daten: {})", data.display());
    let opts = Options {
        source: a.source.source(),
        listen: addr,
        web: a.web,
        ui,
        data: data.clone(),
        private: None,
        // Own window: it has no download bar, so the server saves and reports.
        save_dir: if cfg!(feature = "window") && !a.no_window { Some(crate::launch::download_dir()) } else { None },
    };

    // Own window: the server runs in the background and stops when the window
    // is closed (a running recording is finished cleanly first).
    #[cfg(feature = "window")]
    if !a.no_window {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(serve(opts, listener, async move {
            let _ = stopped.await;
        }));
        // GTK and WebView2 need the main thread, which is this one.
        let shown = crate::window::run(&url, ui, &data);
        let _ = stop.send(());
        server.await??;
        return shown;
    }

    let window = if a.no_window {
        None
    } else {
        let profile = data.join(match ui {
            Ui::App => "browser-app",
            Ui::Game => "browser-game",
        });
        match launch::open(&url, ui, &profile) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("Konnte kein Browserfenster öffnen ({e}); bitte {url} selbst öffnen.");
                None
            }
        }
    };
    serve(opts, listener, async move {
        match window {
            // Stop together with the window we opened.
            Some(mut child) => {
                let wait = tokio::task::spawn_blocking(move || child.wait());
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = wait => tracing::info!("window closed, stopping"),
                }
            }
            None => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    })
    .await
}

/// With `windows_subsystem = "windows"` there is no console; when started from
/// a terminal, write to that one.
#[cfg(windows)]
fn attach_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
