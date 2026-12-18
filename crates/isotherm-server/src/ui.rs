//! Serving the web UI: from a directory, or built into the binary
//! (feature `embed`), for the measuring app or the game.

use std::path::PathBuf;

use axum::Router;
use tower_http::services::{ServeDir, ServeFile};

use crate::Shared;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Ui {
    /// Measuring app (live view, recording, analysis).
    #[default]
    App,
    /// Full-screen game for people in front of the camera.
    Game,
}

impl Ui {
    fn default_dir(self) -> &'static str {
        match self {
            Ui::App => "web/dist",
            Ui::Game => "web/dist-game",
        }
    }
}

/// Where the UI comes from: an explicit directory wins; otherwise the
/// built-in copy if there is one; otherwise the default build directory.
pub fn attach(router: Router<Shared>, ui: Ui, web: Option<PathBuf>) -> Router<Shared> {
    #[cfg(any(feature = "embed-app", feature = "embed-game"))]
    if web.is_none() && embedded::available(ui) {
        tracing::info!("serving built-in {ui:?} UI");
        return router.fallback(move |uri: axum::http::Uri| embedded::serve(ui, uri));
    }
    let dir = web.unwrap_or_else(|| ui.default_dir().into());
    if !dir.join("index.html").exists() {
        tracing::warn!("no web UI at {} (run `make build`)", dir.display());
    }
    router.fallback_service(
        ServeDir::new(&dir).not_found_service(ServeFile::new(dir.join("index.html"))),
    )
}

#[cfg(any(feature = "embed-app", feature = "embed-game"))]
mod embedded {
    use axum::http::{header, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use rust_embed::Embed;

    use super::Ui;

    #[cfg(feature = "embed-app")]
    #[derive(Embed)]
    #[folder = "../../web/dist"]
    struct App;

    #[cfg(feature = "embed-game")]
    #[derive(Embed)]
    #[folder = "../../web/dist-game"]
    struct Game;

    fn get(ui: Ui, path: &str) -> Option<rust_embed::EmbeddedFile> {
        match ui {
            #[cfg(feature = "embed-app")]
            Ui::App => App::get(path),
            #[cfg(feature = "embed-game")]
            Ui::Game => Game::get(path),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    pub fn available(ui: Ui) -> bool {
        get(ui, "index.html").is_some()
    }

    pub async fn serve(ui: Ui, uri: Uri) -> Response {
        let path = uri.path().trim_start_matches('/');
        let (path, file) = match get(ui, path).filter(|_| !path.is_empty()) {
            Some(f) => (path, f),
            None => match get(ui, "index.html") {
                Some(f) => ("index.html", f),
                None => return StatusCode::NOT_FOUND.into_response(),
            },
        };
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        // Hashed asset names never change; index.html must not be cached.
        let cache = if path.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        (
            [
                (header::CONTENT_TYPE, mime.as_ref().to_string()),
                (header::CACHE_CONTROL, cache.to_string()),
            ],
            file.data,
        )
            .into_response()
    }
}
