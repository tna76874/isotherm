//! Own app window with a web view (feature `window`): WebView2 on Windows,
//! WebKitGTK on Linux (also inside the Flatpak, where no browser of the host
//! can be started). Blocks until the window is closed.

use std::path::{Path, PathBuf};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::window::{Fullscreen, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

use crate::ui::Ui;

/// Where downloads (CSV, photos, raw data) go: ~/Downloads/Isotherm.
fn download_dir() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let downloads = std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."));
    downloads.join("Isotherm")
}

/// Forwards uncaught errors, rejected promises and console.error/warn to the
/// IPC handler (and so to the log).
const PAGE_LOG: &str = r#"(() => {
  const send = (kind, args) => {
    try {
      const text = args.map((a) => (a instanceof Error ? a.stack || a.message : typeof a === 'string' ? a : JSON.stringify(a))).join(' ')
      window.ipc.postMessage(kind + ': ' + text)
    } catch (_) {}
  }
  window.addEventListener('error', (e) => send('error', [e.error || e.message + ' (' + e.filename + ':' + e.lineno + ')']))
  window.addEventListener('unhandledrejection', (e) => send('unhandledrejection', [e.reason]))
  for (const k of ['error', 'warn']) {
    const orig = console[k].bind(console)
    console[k] = (...a) => { send('console.' + k, a); orig(...a) }
  }
  // One line when the page is there: shows whether it loaded and how it is laid out.
  window.addEventListener('load', () => setTimeout(() => {
    const css = [...document.styleSheets].map((s) => { try { return s.cssRules.length } catch (_) { return 'x' } })
    const app = document.getElementById('app')
    send('geladen', [`${innerWidth}x${innerHeight} dpr ${devicePixelRatio}, Stylesheets ${JSON.stringify(css)}, #app ${app ? app.offsetWidth + 'x' + app.offsetHeight : 'fehlt'}, Schrift ${getComputedStyle(document.body).fontSize}, ${navigator.userAgent}`])
  }, 1500))
})()"#;

/// WebKitGTK scales pages by the screen DPI from the desktop (Xft.dpi via
/// XSETTINGS or the settings portal). Without it (inside the Flatpak on some
/// desktops, other X11 window managers) GTK reports −1, and WebKit lays the
/// page out at −1/96 of its size: an empty window. Then use 96 DPI.
#[cfg(target_os = "linux")]
fn fix_dpi() {
    use gtk::prelude::*;
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let dpi = settings.gtk_xft_dpi();
    if dpi <= 0 {
        tracing::info!("no screen DPI from the desktop ({dpi}), using 96");
        settings.set_gtk_xft_dpi(96 * 1024);
    }
}

pub fn run(url: &str, ui: Ui, data: &Path) -> anyhow::Result<()> {
    let mut event_loop = EventLoop::new();
    #[cfg(target_os = "linux")]
    fix_dpi();
    let title = match ui {
        Ui::App => "Isotherm",
        Ui::Game => "Wärmespiel",
    };
    let mut wb = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(1400.0, 900.0));
    if ui == Ui::Game {
        wb = wb.with_fullscreen(Some(Fullscreen::Borderless(None)));
    }
    let window = wb.build(&event_loop)?;

    // Browser data (local storage: view settings, regions) next to the measurements.
    let mut context = WebContext::new(Some(data.join(match ui {
        Ui::App => "webview-app",
        Ui::Game => "webview-game",
    })));
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_autoplay(true)
        // Errors and warnings of the page go to the terminal: the window has
        // no developer tools, and a blank window says nothing by itself.
        .with_initialization_script(PAGE_LOG)
        // Right click → "Inspect Element": the page's console, for finding faults.
        .with_devtools(true)
        // Links that leave the app (logging in to the Nextcloud).
        .with_new_window_req_handler(|url, _| {
            if url.starts_with("https://") {
                crate::launch::open_external(&url);
            }
            wry::NewWindowResponse::Deny
        })
        .with_ipc_handler(|req| tracing::warn!("Seite: {}", req.body()))
        .with_download_started_handler(|url, path| {
            let dir = download_dir();
            let _ = std::fs::create_dir_all(&dir);
            let name = path
                .file_name()
                .map(|n| n.to_owned())
                .unwrap_or_else(|| "isotherm-download".into());
            *path = dir.join(name);
            tracing::info!("download {url} -> {}", path.display());
            true
        });

    #[cfg(target_os = "linux")]
    let _webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .ok_or_else(|| anyhow::anyhow!("no GTK container"))?;
        builder.build_gtk(vbox)?
    };
    #[cfg(not(target_os = "linux"))]
    let _webview = builder.build(&window)?;

    event_loop.run_return(|event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *flow = ControlFlow::Exit;
        }
    });
    Ok(())
}
