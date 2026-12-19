//! Remote control: the view of this device (the host, usually the phone with
//! the camera) is opened to other devices in the same network, as a second
//! listener that is off until the user switches it on.
//!
//! The page on the host does the measuring: it has the phone's camera,
//! microphone and sensors. Pages on other devices (clients) show the same
//! thermal stream, get the host's state and camera picture from here, and send
//! commands that the host carries out. This module only passes them on.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, OnceLock};

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, watch};

/// First choice for the address to type in; the next ones if it is taken.
const PORTS: std::ops::RangeInclusive<u16> = 8081..=8089;
/// Closing code for a host page that another one has replaced.
const REPLACED: u16 = 4000;

/// Ends the connections of remote devices when sharing is switched off.
#[derive(Clone)]
pub struct Cut(watch::Receiver<bool>);

impl Cut {
    /// Completes when sharing ends.
    pub async fn wait(mut self) {
        let _ = self.0.wait_for(|off| *off).await;
    }
}

struct Running {
    port: u16,
    off: watch::Sender<bool>,
}

pub struct Remote {
    /// Only where the normal address is private to this device.
    available: bool,
    app: OnceLock<Router>,
    running: Mutex<Option<Running>>,
    /// The page that carries out commands; the latest one counts.
    host: Mutex<(u64, Option<mpsc::UnboundedSender<Utf8Bytes>>)>,
    /// Last state of the host ("null": no host page there).
    state: watch::Sender<Utf8Bytes>,
    /// Last camera picture of the host (JSON header and JPEG); empty: none.
    picture: watch::Sender<Bytes>,
    viewers: watch::Sender<usize>,
}

const NO_HOST: Utf8Bytes = Utf8Bytes::from_static("null");

impl Remote {
    pub fn new(available: bool) -> Arc<Self> {
        Arc::new(Self {
            available,
            app: OnceLock::new(),
            running: Mutex::new(None),
            host: Mutex::new((0, None)),
            state: watch::Sender::new(NO_HOST),
            picture: watch::Sender::new(Bytes::new()),
            viewers: watch::Sender::new(0),
        })
    }

    /// Adds the routes for this device to `app`, and keeps `app` for the others.
    pub fn attach(self: &Arc<Self>, app: Router) -> Router {
        let client = Router::new()
            .route("/api/remote", get(|| async { Json(json!({ "role": "client" })) }))
            .route("/api/remote/ws", get(client_ws))
            .with_state(self.clone());
        let _ = self.app.set(app.clone().merge(client).layer(middleware::from_fn(guard)));
        app.merge(
            Router::new()
                .route("/api/remote", get(info).post(switch))
                .route("/api/remote/host", get(host_ws))
                .with_state(self.clone()),
        )
    }

    async fn start(&self) -> anyhow::Result<()> {
        if self.running.lock().unwrap().is_some() {
            return Ok(());
        }
        let mut listener = None;
        for port in PORTS.chain([0]) {
            match tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
                Ok(l) => {
                    listener = Some(l);
                    break;
                }
                Err(e) if port == 0 => return Err(e.into()),
                Err(_) => {}
            }
        }
        let listener = listener.expect("bound or returned");
        let port = listener.local_addr()?.port();
        let (off, rx) = watch::channel(false);
        {
            let mut running = self.running.lock().unwrap();
            if running.is_some() {
                return Ok(()); // switched on twice at once
            }
            *running = Some(Running { port, off });
        }
        let cut = Cut(rx);
        let app = self.app.get().expect("attached").clone().layer(Extension(cut.clone()));
        tracing::info!("remote control on port {port}");
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).with_graceful_shutdown(cut.wait()).await {
                tracing::error!("remote control: {e}");
            }
        });
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(r) = self.running.lock().unwrap().take() {
            let _ = r.off.send(true);
            tracing::info!("remote control off");
        }
    }

    fn info(&self) -> serde_json::Value {
        let port = self.running.lock().unwrap().as_ref().map(|r| r.port);
        json!({
            "role": "host",
            "available": self.available,
            "port": port,
            "addresses": if port.is_some() { addresses() } else { vec![] },
        })
    }
}

async fn info(State(r): State<Arc<Remote>>) -> Json<serde_json::Value> {
    Json(r.info())
}

#[derive(Deserialize)]
struct Switch {
    on: bool,
}

async fn switch(State(r): State<Arc<Remote>>, Json(req): Json<Switch>) -> Response {
    if !req.on {
        r.stop();
    } else if !r.available {
        return error(StatusCode::CONFLICT, "Dieser Server ist schon im Netzwerk erreichbar");
    } else if let Err(e) = r.start().await {
        return error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }
    Json(r.info()).into_response()
}

fn error(code: StatusCode, text: &str) -> Response {
    (code, Json(json!({ "error": text }))).into_response()
}

/// The request comes from our own page, not from some other web site.
fn same_origin(h: &HeaderMap) -> bool {
    let get = |name| h.get(name).and_then(|v: &header::HeaderValue| v.to_str().ok());
    match (get(header::ORIGIN), get(header::HOST)) {
        (None, _) => true, // not a browser
        (Some(o), Some(host)) => o.split_once("://").is_some_and(|(_, o)| o == host),
        _ => false,
    }
}

/// Whoever is in the network may watch and control, but: no foreign web site
/// through the browser of someone in it (it would come with its own origin or
/// host name), and nothing is deleted from a distance.
async fn guard(req: Request, next: Next) -> Response {
    let h = req.headers();
    let by_address = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.rsplit_once(':').map_or(v, |(a, _)| a))
        .is_some_and(|a| a.parse::<Ipv4Addr>().is_ok());
    let reads = matches!(*req.method(), Method::GET | Method::HEAD) && !h.contains_key(header::UPGRADE);
    if !by_address || !(reads || same_origin(h)) {
        return error(StatusCode::FORBIDDEN, "Nur über die angezeigte Adresse erreichbar");
    }
    if req.method() == Method::DELETE {
        return error(StatusCode::FORBIDDEN, "Löschen geht nur am Gerät selbst, nicht über die Fernsteuerung");
    }
    next.run(req).await
}

async fn host_ws(ws: WebSocketUpgrade, headers: HeaderMap, State(r): State<Arc<Remote>>) -> Response {
    if !same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(8 << 20).on_upgrade(move |s| host(s, r))
}

async fn host(mut socket: WebSocket, r: Arc<Remote>) {
    let (tx, mut commands) = mpsc::unbounded_channel();
    let id = {
        let mut h = r.host.lock().unwrap();
        *h = (h.0 + 1, Some(tx));
        h.0
    };
    let mut viewers = r.viewers.subscribe();
    viewers.mark_changed();
    loop {
        let out = tokio::select! {
            c = commands.recv() => match c {
                Some(c) => Message::Text(c),
                None => {
                    let close = CloseFrame { code: REPLACED, reason: "replaced".into() };
                    let _ = socket.send(Message::Close(Some(close))).await;
                    return;
                }
            },
            _ = viewers.changed() => {
                let n = *viewers.borrow_and_update();
                Message::Text(json!({ "viewers": n }).to_string().into())
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Text(t))) => { r.state.send_replace(t); continue }
                Some(Ok(Message::Binary(b))) => { r.picture.send_replace(b); continue }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => continue,
            },
        };
        if socket.send(out).await.is_err() {
            break;
        }
    }
    let mut h = r.host.lock().unwrap();
    if h.0 == id {
        h.1 = None;
        r.state.send_replace(NO_HOST);
        r.picture.send_replace(Bytes::new());
    }
}

async fn client_ws(
    ws: WebSocketUpgrade,
    Extension(cut): Extension<Cut>,
    State(r): State<Arc<Remote>>,
) -> Response {
    ws.max_message_size(256 << 10).on_upgrade(move |s| client(s, r, cut))
}

async fn client(mut socket: WebSocket, r: Arc<Remote>, cut: Cut) {
    struct Counted(Arc<Remote>);
    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.viewers.send_modify(|n| *n -= 1);
        }
    }
    r.viewers.send_modify(|n| *n += 1);
    let _counted = Counted(r.clone());
    // Only the latest of each: a slow device skips instead of lagging behind.
    let (mut state, mut picture) = (r.state.subscribe(), r.picture.subscribe());
    state.mark_changed();
    picture.mark_changed();
    let cut = cut.wait();
    tokio::pin!(cut);
    loop {
        let out = tokio::select! {
            _ = &mut cut => break,
            _ = state.changed() => Message::Text(state.borrow_and_update().clone()),
            _ = picture.changed() => {
                let p = picture.borrow_and_update().clone();
                if p.is_empty() { continue }
                Message::Binary(p)
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Text(t))) => {
                    if let Some(tx) = &r.host.lock().unwrap().1 {
                        let _ = tx.send(t);
                    }
                    continue
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => continue,
            },
        };
        if socket.send(out).await.is_err() {
            break;
        }
    }
}

/// Addresses of this device in its networks (WLAN, own hotspot, cable), not
/// those of the mobile network or of virtual networks.
#[cfg(unix)]
fn addresses() -> Vec<String> {
    const SKIP: [&str; 12] = [
        "lo", "rmnet", "ccmni", "pdp", "v4-", "clat", "dummy", "docker", "podman", "veth", "virbr", "br-",
    ];
    let mut found: Vec<(bool, String)> = vec![];
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return vec![];
        }
        let mut p = list;
        while let Some(i) = p.as_ref() {
            p = i.ifa_next;
            if i.ifa_addr.is_null() || (*i.ifa_addr).sa_family as i32 != libc::AF_INET {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(i.ifa_name).to_string_lossy();
            let a = &*(i.ifa_addr as *const libc::sockaddr_in);
            let ip = Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr));
            let up = i.ifa_flags as i64 & libc::IFF_UP as i64 != 0;
            if up && !ip.is_loopback() && !ip.is_link_local() && !SKIP.iter().any(|s| name.starts_with(s)) {
                // WLAN and hotspot first.
                let wlan = ["wl", "ap", "swlan"].iter().any(|s| name.starts_with(s));
                found.push((!wlan, ip.to_string()));
            }
        }
        libc::freeifaddrs(list);
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

/// The address used towards the network (nothing is sent for this).
#[cfg(not(unix))]
fn addresses() -> Vec<String> {
    let ip = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.connect("192.0.2.1:9")?;
        s.local_addr()
    });
    ip.ok().map(|a| a.ip().to_string()).filter(|a| a != "0.0.0.0").into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    fn req(method: &str, path: &str, host: &str, origin: Option<&str>) -> Request {
        let mut b = Request::builder().method(method).uri(path).header("host", host);
        if let Some(o) = origin {
            b = b.header("origin", o);
        }
        b.body(Body::empty()).unwrap()
    }

    #[tokio::test]
    async fn only_own_pages_and_no_deleting() {
        let app = Router::new().route("/x", get(|| async { "a" }).post(|| async { "b" }).delete(|| async { "c" }));
        let r = Remote::new(true);
        let local = r.attach(app);
        let remote = r.app.get().unwrap().clone();
        let ask = |app: &Router, q: Request| {
            let app = app.clone();
            async move { app.oneshot(q).await.unwrap().status().as_u16() }
        };
        let me = "192.168.1.5:8081";
        assert_eq!(ask(&remote, req("GET", "/x", me, None)).await, 200);
        assert_eq!(ask(&remote, req("POST", "/x", me, Some("http://192.168.1.5:8081"))).await, 200);
        assert_eq!(ask(&remote, req("POST", "/x", me, Some("http://example.org"))).await, 403);
        assert_eq!(ask(&remote, req("GET", "/x", "example.org:8081", None)).await, 403);
        assert_eq!(ask(&remote, req("DELETE", "/x", me, None)).await, 403);
        assert_eq!(ask(&local, req("DELETE", "/x", "127.0.0.1:8080", None)).await, 200);
        // Switching it on or off, and being the host, is for the device itself.
        assert_eq!(ask(&remote, req("POST", "/api/remote", me, None)).await, 405);
        assert_eq!(ask(&remote, req("GET", "/api/remote/host", me, None)).await, 404);
    }
}
