//! Remote control: the view of this device (the host, usually the phone with
//! the camera) is opened to other devices in the same network, as a second
//! listener that is off until the user switches it on. Unless the user wants
//! it open to everyone, a device needs the code once: the QR code carries it,
//! whoever types the address is asked for it.
//!
//! The page on the host does the measuring: it has the phone's camera,
//! microphone and sensors. Pages on other devices (clients) show the same
//! thermal stream, get the host's state and camera picture from here, and send
//! commands that the host carries out. This module only passes them on.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, watch};

/// First choice for the address to type in; the next ones if it is taken.
const PORTS: std::ops::RangeInclusive<u16> = 8081..=8089;
/// Closing code for a host page that another one has replaced.
const REPLACED: u16 = 4000;

/// Wrong codes per minute before nobody gets in by code for the rest of it.
const MAX_WRONG: u32 = 20;
const COOKIE: &str = "isotherm";

/// What lets a device in.
#[derive(Clone)]
struct Key {
    /// Short, to type in; in the QR code.
    code: String,
    /// What the browser keeps once the code was right.
    token: String,
}

impl Key {
    fn new() -> anyhow::Result<Self> {
        let mut r = [0u8; 24];
        getrandom::fill(&mut r).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
        let n = u64::from_le_bytes(r[..8].try_into().unwrap()) % 1_000_000;
        Ok(Self {
            code: format!("{n:06}"),
            token: r[8..].iter().map(|b| format!("{b:02x}")).collect(),
        })
    }
}

/// Ends the connections of remote devices when sharing is switched off, or
/// when they now need a code.
#[derive(Clone)]
pub struct Cut {
    off: watch::Receiver<bool>,
    key: watch::Receiver<Option<Key>>,
}

impl Cut {
    pub async fn wait(mut self) {
        // Only a change from now on counts.
        self.key.mark_unchanged();
        tokio::select! {
            _ = self.off.wait_for(|off| *off) => {}
            _ = self.key.changed() => {}
        }
    }
}

struct Running {
    port: u16,
    off: watch::Sender<bool>,
    /// `None`: open to everyone in the network.
    key: watch::Sender<Option<Key>>,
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

    async fn start(&self, protect: bool) -> anyhow::Result<()> {
        let key = if protect { Some(Key::new()?) } else { None };
        if let Some(r) = self.running.lock().unwrap().as_ref() {
            if r.key.borrow().is_some() != protect {
                r.key.send_replace(key);
            }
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
        let (off, mut ended) = watch::channel(false);
        let (key, key_rx) = watch::channel(key);
        let cut = Cut { off: ended.clone(), key: key_rx.clone() };
        {
            let mut running = self.running.lock().unwrap();
            if running.is_some() {
                return Ok(()); // switched on twice at once
            }
            *running = Some(Running { port, off, key });
        }
        let gate = Arc::new(Gate { key: key_rx, wrong: Mutex::new((Instant::now(), 0)) });
        let app = self.app.get().expect("attached").clone();
        let app = app.layer(Extension(cut)).layer(middleware::from_fn_with_state(gate, enter));
        tracing::info!("remote control on port {port}");
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = ended.wait_for(|off| *off).await;
                })
                .await
            {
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
        let (port, code) = match self.running.lock().unwrap().as_ref() {
            Some(r) => (Some(r.port), r.key.borrow().as_ref().map(|k| k.code.clone())),
            None => (None, None),
        };
        json!({
            "role": "host",
            "available": self.available,
            "port": port,
            "code": code,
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
    /// Ask for a code (default).
    protect: Option<bool>,
}

async fn switch(State(r): State<Arc<Remote>>, Json(req): Json<Switch>) -> Response {
    if !req.on {
        r.stop();
    } else if !r.available {
        return error(StatusCode::CONFLICT, "Dieser Server ist schon im Netzwerk erreichbar");
    } else if let Err(e) = r.start(req.protect.unwrap_or(true)).await {
        return error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }
    Json(r.info()).into_response()
}

fn error(code: StatusCode, text: &str) -> Response {
    (code, Json(json!({ "error": text }))).into_response()
}

/// The request comes from our own page, not from some other web site.
pub(crate) fn same_origin(h: &HeaderMap) -> bool {
    let get = |name| h.get(name).and_then(|v: &header::HeaderValue| v.to_str().ok());
    match (get(header::ORIGIN), get(header::HOST)) {
        (None, _) => true, // not a browser
        (Some(o), Some(host)) => o.split_once("://").is_some_and(|(_, o)| o == host),
        _ => false,
    }
}

/// Whoever is let in may watch and control, but: no foreign web site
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

/// Who may come in: everybody, or those with the code.
struct Gate {
    key: watch::Receiver<Option<Key>>,
    /// Wrong codes since then, so the code cannot be found by trying.
    wrong: Mutex<(Instant, u32)>,
}

impl Gate {
    /// Checks a code; `None`: too many wrong ones, wait.
    fn check(&self, key: &Key, code: &str) -> Option<bool> {
        let mut w = self.wrong.lock().unwrap();
        if w.0.elapsed() > Duration::from_secs(60) {
            *w = (Instant::now(), 0);
        }
        if w.1 >= MAX_WRONG {
            return None;
        }
        let digits: String = code.chars().filter(char::is_ascii_digit).collect();
        let right = digits == key.code;
        if !right {
            w.1 += 1;
        }
        Some(right)
    }
}

async fn enter(State(gate): State<Arc<Gate>>, req: Request, next: Next) -> Response {
    let Some(key) = gate.key.borrow().clone() else {
        return next.run(req).await;
    };
    let path = req.uri().path();
    let code = req.uri().query().and_then(|q| q.split('&').find_map(|p| p.strip_prefix("code=")));
    // From the QR code or typed in: the browser gets its cookie and the plain
    // address, also when it has an older cookie.
    let mut problem = "";
    if let Some(code) = code.filter(|_| path == "/") {
        match gate.check(&key, code) {
            Some(true) => {
                let cookie = format!("{COOKIE}={}; Path=/; HttpOnly; SameSite=Lax", key.token);
                return ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response();
            }
            Some(false) => problem = "Der Code stimmt nicht.",
            None => problem = "Zu viele falsche Codes. Bitte eine Minute warten.",
        }
    }
    let known = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .any(|(n, v)| n == COOKIE && v == key.token);
    if known && problem.is_empty() {
        return next.run(req).await;
    }
    if path.starts_with("/api/") || path == "/ws" {
        return error(StatusCode::UNAUTHORIZED, "Zugangscode fehlt");
    }
    let page = include_str!("remote.html").replace("{problem}", problem);
    (StatusCode::UNAUTHORIZED, [(header::CACHE_CONTROL, "no-store")], Html(page)).into_response()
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

#[derive(serde::Serialize, Debug, PartialEq)]
struct Address {
    ip: Ipv4Addr,
    /// The network it belongs to, for the user.
    net: String,
}

/// What kind of network an interface is, and where to list it; `None`: not
/// reachable from other devices (this device itself, the mobile network).
fn network(name: &str) -> Option<(u8, String)> {
    let is = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
    let (order, label) = match name {
        _ if is(&["lo", "rmnet", "ccmni", "pdp", "v4-", "clat", "dummy"]) => return None,
        _ if is(&["wl", "swlan", "softap", "ap"]) => (0, "WLAN"),
        _ if is(&["eth", "en"]) => (1, "Kabel"),
        _ if is(&["rndis", "usb", "ncm"]) => (2, "USB"),
        _ if is(&["bt-pan", "bnep"]) => (3, "Bluetooth"),
        _ if is(&["tun", "tap", "wg", "ppp", "ipsec", "tailscale", "zt", "utun"]) => (4, "VPN"),
        _ => (5, name),
    };
    Some((order, label.to_string()))
}

/// All addresses other devices may reach this one at: WLAN, hotspot, cable, VPN, …
fn addresses() -> Vec<Address> {
    let mut found: Vec<(u8, Address)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| {
            let std::net::IpAddr::V4(ip) = i.ip() else { return None };
            let (order, net) = network(&i.name)?;
            Some((order, Address { ip, net }))
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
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

    #[tokio::test]
    async fn code_lets_in() {
        let key = Key::new().unwrap();
        assert!(key.code.len() == 6 && key.token.len() == 32);
        let (tx, rx) = watch::channel(Some(key.clone()));
        let gate = Arc::new(Gate { key: rx, wrong: Mutex::new((Instant::now(), 0)) });
        let app = Router::new()
            .route("/", get(|| async { "page" }))
            .route("/api/x", get(|| async { "x" }))
            .layer(middleware::from_fn_with_state(gate, enter));
        let ask = |path: String, cookie: Option<String>| {
            let mut q = req("GET", &path, "192.168.1.5:8081", None);
            if let Some(c) = cookie {
                q.headers_mut().insert("cookie", c.parse().unwrap());
            }
            let app = app.clone();
            async move { app.oneshot(q).await.unwrap() }
        };
        let wrong = if key.code == "000000" { "/?code=000001" } else { "/?code=000000" };
        assert_eq!(ask("/".into(), None).await.status(), 401);
        assert_eq!(ask("/api/x".into(), Some("isotherm=".into())).await.status(), 401);
        assert_eq!(ask(wrong.into(), None).await.status(), 401);
        let r = ask(format!("/?code={}", key.code), None).await;
        assert_eq!(r.status(), 303);
        let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
        assert_eq!(ask("/api/x".into(), Some(format!("a=b; {cookie}"))).await.status(), 200);
        // Trying codes: soon even the right one does not help; who is in stays in.
        for _ in 0..MAX_WRONG {
            ask(wrong.into(), None).await;
        }
        assert_eq!(ask(format!("/?code={}", key.code), None).await.status(), 401);
        assert_eq!(ask("/api/x".into(), Some(cookie)).await.status(), 200);
        tx.send_replace(None);
        assert_eq!(ask("/".into(), None).await.status(), 200);
    }

    #[test]
    fn networks() {
        let label = |n| network(n).map(|x| x.1);
        assert_eq!(label("wlan0").as_deref(), Some("WLAN"));
        assert_eq!(label("tun0").as_deref(), Some("VPN"));
        assert_eq!(label("docker0").as_deref(), Some("docker0"));
        assert_eq!(label("rmnet_data0"), None);
    }
}
