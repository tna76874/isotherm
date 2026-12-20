//! Nextcloud: the measurements of this device and a folder there are kept the
//! same by themselves.
//!
//! - Connecting: in the browser (Login Flow v2: the user allows Isotherm in
//!   the Nextcloud, which shows up there under "Devices & sessions"), or with
//!   the QR code of an app password (`nc://login/…`).
//! - In the cloud a measurement is a folder with the same files as here. The
//!   raw recording never changes, so it goes over the net once; afterwards
//!   only the small files that changed (name, analysis, transcript). Files are
//!   read straight from the measurement's folder: no extra space.
//! - `checksums.sha256` in each folder there has the SHA-256 of its files. An
//!   upload counts when the server has computed the same from what it stored, a
//!   download when its content matches; before anything is deleted here, the
//!   copy there is proven to be the same.
//! - Interrupted transfers go on where they stopped, in both directions.
//! - Deleted on this device: stays in the cloud, listed as such, and can be
//!   fetched again. Deleted in the cloud: stays here. Only a sound track that
//!   is deleted here (after transcribing) is deleted there too.
//!
//! Several accounts ("hosts", on one or more servers) and several folders in
//! them ("endpoints") can be set up. A measurement goes to the endpoints of
//! its projects (each project has exactly one); a measurement in no project
//! goes to the default endpoint. Once a measurement came from an endpoint, it
//! is kept in step with it as well. Projects of measurements that come from
//! another device are taken over with the endpoint they were found in.
//!
//! The logins, endpoints and projects are kept in `nextcloud.json`, readable
//! for this user only; what has been uploaded in `nextcloud-sync.json`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use ring::digest::{Context as Sha, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use ureq::http;

use crate::api::{err, recording_id};
use crate::archive;
use crate::capture::{now_ms, Shared};
use crate::session::{self, ProjectRef};

/// Larger files go in pieces of this size (Nextcloud: 5 MB to 5 GB, at most 10000).
const CHUNK: u64 = 10 << 20;
const MAX_CHUNKS: u64 = 9_900;
/// A file this young may still be written (sound track after the end, …).
const QUIET: Duration = Duration::from_secs(8);
const CHECK_EVERY: Duration = Duration::from_secs(20);
/// How often to ask whether something has changed there.
const LOOK_EVERY: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 60 });
/// Unfinished downloads: hidden, so they are not listed.
const FETCH: &str = ".cloud-";
/// The checksums of a folder there, as `sha256sum -c` reads them.
pub const SUMS: &str = "checksums.sha256";
/// Larger downloads are asked for in pieces, as a request has a time limit.
const RANGE: u64 = if cfg!(test) { 3000 } else { 32 << 20 };
const LOGIN_TIME: Duration = Duration::from_secs(20 * 60);
const AGENT: &str = concat!("Isotherm/", env!("CARGO_PKG_VERSION"));

/// The device's connection costs (mobile data); `None`: not known here.
static METERED: Mutex<Option<bool>> = Mutex::new(None);
/// Wakes the uploader when the network changes.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// From the app: what kind of network there is now.
pub fn set_metered(metered: bool) {
    *METERED.lock().unwrap() = Some(metered);
    CHANGED.store(true, Ordering::Relaxed);
}

// --- errors -------------------------------------------------------------------------

#[derive(Debug)]
pub enum Fail {
    /// The app password is no longer valid.
    Auth,
    /// No space left there.
    Quota,
    /// Switched off, network changed, …: not an error.
    Cancelled,
    /// The file changed while it was uploaded: next time.
    Changed,
    /// The content is not what it should be.
    Damaged(String),
    Http(u16, String),
    Net(String),
    Local(String),
    Input(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Auth => write!(f, "Die Nextcloud lässt Isotherm nicht mehr hinein. Bitte neu verbinden."),
            Fail::Quota => write!(f, "In der Nextcloud ist kein Speicherplatz mehr frei."),
            Fail::Cancelled => write!(f, "unterbrochen"),
            Fail::Changed => write!(f, "Datei wurde gerade geändert"),
            Fail::Damaged(e) => write!(f, "Prüfsumme stimmt nicht: {e}"),
            Fail::Http(403, what) => write!(f, "Die Nextcloud erlaubt das nicht ({what}). Darf dieses Konto in den Ordner schreiben?"),
            Fail::Http(423, _) => write!(f, "Die Datei ist in der Nextcloud gerade gesperrt."),
            Fail::Http(503, _) => write!(f, "Die Nextcloud ist gerade nicht verfügbar (Wartung?)."),
            Fail::Http(code, what) => write!(f, "Die Nextcloud antwortet mit Fehler {code} ({what})."),
            Fail::Net(e) => write!(f, "Nextcloud nicht erreichbar: {e}"),
            Fail::Local(e) => write!(f, "Lesen der Messung: {e}"),
            Fail::Input(e) => write!(f, "{e}"),
        }
    }
}

type Res<T> = Result<T, Fail>;

fn check(r: http::Response<ureq::Body>, what: &str) -> Res<http::Response<ureq::Body>> {
    match r.status().as_u16() {
        200..=299 => Ok(r),
        401 => Err(Fail::Auth),
        507 => Err(Fail::Quota),
        c @ 300..=399 => {
            let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("?");
            Err(Fail::Http(c, format!("{what}: weitergeleitet nach {to}; bitte diese Adresse angeben")))
        }
        c => Err(Fail::Http(c, what.to_string())),
    }
}

// --- addresses ----------------------------------------------------------------------

/// What the user typed or copied from the browser, as the server's base address.
fn server_url(input: &str) -> Res<String> {
    let s = input.trim();
    let s = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    let (scheme, rest) = s.split_once("://").unwrap();
    let mut rest = rest.split(['?', '#']).next().unwrap().to_string();
    for page in ["/index.php", "/apps/", "/login", "/settings/", "/remote.php", "/s/", "/f/"] {
        if let Some(i) = rest.find(page) {
            rest.truncate(i);
        }
    }
    let url = format!("{}://{}", scheme.to_ascii_lowercase(), rest.trim_end_matches('/'));
    let ok = url.parse::<http::Uri>().is_ok_and(|u| u.host().is_some_and(|h| !h.is_empty()));
    if !ok || rest.contains('@') {
        return Err(Fail::Input("Das ist keine gültige Adresse. Beispiel: cloud.example.org".into()));
    }
    safe(url)
}

fn host(url: &str) -> Option<String> {
    Some(url.parse::<http::Uri>().ok()?.host()?.to_ascii_lowercase())
}

/// Only encrypted: the password goes along with every request.
fn safe(url: String) -> Res<String> {
    let local = matches!(host(&url).as_deref(), Some("127.0.0.1" | "localhost"));
    if url.starts_with("https://") || (url.starts_with("http://") && local) {
        return Ok(url);
    }
    Err(Fail::Input("Die Nextcloud muss über https:// erreichbar sein, sonst ginge das Passwort unverschlüsselt durchs Netz.".into()))
}

/// An address the server names for itself. Behind a proxy it often says http
/// although it is reached by https: then as the user reached it.
fn own_url(url: &str, base: &str) -> Res<String> {
    let same = host(url) == host(base);
    if let (true, true, Some(rest)) = (same, base.starts_with("https://"), url.strip_prefix("http://")) {
        return Ok(format!("https://{rest}"));
    }
    safe(url.to_string())
}

/// Percent-encodes one path segment.
fn enc(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            _ => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A folder as given by the user: segments joined by '/', without '..'.
fn folder_path(s: &str) -> Res<String> {
    let parts: Vec<&str> = s.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| matches!(*p, "." | "..") || p.contains(['\\', '\0', '\n'])) {
        return Err(Fail::Input("Ungültiger Ordnername".into()));
    }
    Ok(parts.join("/"))
}

#[derive(Debug, PartialEq)]
struct Code {
    server: String,
    user: String,
    password: String,
    /// Only good for getting an app password once.
    once: bool,
}

/// `nc://login/user:…&password:…&server:…` (any order), as in the QR code the
/// Nextcloud shows for a new app password.
fn parse_code(text: &str) -> Res<Code> {
    let bad = || Fail::Input("Das ist kein QR-Code für die Nextcloud-Anmeldung.".into());
    let rest = text.trim().strip_prefix("nc://").ok_or_else(bad)?;
    let (kind, rest) = rest.split_once('/').ok_or_else(bad)?;
    let once = match kind {
        "login" => false,
        "onetime-login" => true,
        _ => return Err(bad()),
    };
    let mut f: HashMap<&str, String> = HashMap::new();
    for p in rest.split('&') {
        if let Some(i) = p.find([':', '=']) {
            f.insert(&p[..i], dec(&p[i + 1..]));
        }
    }
    let mut take = |k: &str| f.remove(k).filter(|v| !v.is_empty()).ok_or_else(bad);
    Ok(Code { server: server_url(&take("server")?)?, user: take("user")?, password: take("password")?, once })
}

// --- the server ---------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
struct Account {
    server: String,
    /// What the user logs in with; may be a mail address.
    login: String,
    /// The account's name in WebDAV paths.
    uid: String,
    password: String,
}

/// An account in a Nextcloud.
#[derive(Clone, Serialize, Deserialize)]
struct Host {
    id: String,
    #[serde(flatten)]
    acc: Account,
}

/// A folder in one account, where measurements are kept.
#[derive(Clone, Serialize, Deserialize)]
struct Endpoint {
    id: String,
    name: String,
    host: String,
    folder: String,
}

/// Measurements that belong together; they go to the project's endpoint.
#[derive(Clone, Serialize, Deserialize)]
struct Project {
    id: String,
    name: String,
    /// Empty: none any more (its endpoint was removed).
    #[serde(default)]
    endpoint: String,
}

/// One entry of a folder listing.
#[derive(Debug, Clone)]
struct Entry {
    name: String,
    folder: bool,
    size: u64,
    mtime_s: u64,
    etag: String,
}

// Deprecated only for lacking post-quantum key exchange; aws-lc is hard to build for Android and Windows.
#[allow(deprecated)]
fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(AGENT)
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        // One chunk, also over a slow connection.
        .timeout_send_body(Some(Duration::from_secs(30 * 60)))
        .timeout_recv_response(Some(Duration::from_secs(5 * 60)))
        .timeout_recv_body(Some(Duration::from_secs(5 * 60)))
        .build()
        .into()
}

fn net(e: ureq::Error) -> Fail {
    Fail::Net(match e {
        ureq::Error::Timeout(_) => "keine Antwort".into(),
        ureq::Error::HostNotFound => "Adresse nicht gefunden (Internetverbindung?)".into(),
        ureq::Error::ConnectionFailed => "keine Verbindung".into(),
        e => e.to_string(),
    })
}

/// File name → SHA-256.
type Sums = BTreeMap<String, String>;

fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn hex(s: Sha) -> String {
    s.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn file_sha(path: &Path) -> io::Result<String> {
    let (mut f, mut sum) = (File::open(path)?, Sha::new(&SHA256));
    let mut buf = vec![0u8; 256 << 10];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(hex(sum)),
            n => sum.update(&buf[..n]),
        }
    }
}

/// The raw recordings never change once written.
fn is_raw(name: &str) -> bool {
    matches!(name, "frames.isr" | "camera.mjpg" | "phone.mjpg" | "flirone.isr")
}

/// Requests as one user.
#[derive(Clone)]
struct Client {
    agent: ureq::Agent,
    acc: Account,
}

impl Client {
    fn new(acc: Account) -> Self {
        Self { agent: agent(), acc }
    }

    fn request(&self, method: &str, url: &str) -> http::request::Builder {
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.acc.login, self.acc.password));
        http::Request::builder()
            .method(method)
            .uri(url)
            .header("Authorization", format!("Basic {auth}"))
            .header("OCS-APIRequest", "true")
    }

    fn send(&self, b: http::request::Builder, body: impl ureq::AsSendBody) -> Res<http::Response<ureq::Body>> {
        let req = b.body(body).map_err(|e| Fail::Input(format!("Ungültige Adresse: {e}")))?;
        self.agent.run(req).map_err(net)
    }

    /// WebDAV address of a path in the user's files.
    fn file(&self, path: &str) -> String {
        let p: String = path.split('/').filter(|s| !s.is_empty()).map(|s| format!("/{}", enc(s))).collect();
        format!("{}/remote.php/dav/files/{}{p}", self.acc.server, enc(&self.acc.uid))
    }

    fn upload_dir(&self, id: &str) -> String {
        format!("{}/remote.php/dav/uploads/{}/{id}", self.acc.server, enc(&self.acc.uid))
    }

    fn ocs(&self, method: &str, path: &str) -> Res<Value> {
        let url = format!("{}/ocs/v2.php/{path}?format=json", self.acc.server);
        let mut r = check(self.send(self.request(method, &url), ())?, "Anmeldung")?;
        let v: Value = serde_json::from_str(&r.body_mut().read_to_string().map_err(net)?)
            .map_err(|_| Fail::Input("Unter dieser Adresse antwortet keine Nextcloud.".into()))?;
        Ok(v["ocs"]["data"].clone())
    }

    /// Lists a folder (without itself); `None`: not there.
    fn list(&self, url: &str, depth: &str) -> Res<Option<Vec<Entry>>> {
        const ASK: &str = r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:getetag/></d:prop></d:propfind>"#;
        let b = self.request("PROPFIND", url).header("Depth", depth).header("Content-Type", "application/xml");
        let r = self.send(b, ASK)?;
        if r.status() == 404 {
            return Ok(None);
        }
        let text = check(r, "Ordner lesen")?.into_body().into_with_config().limit(64 << 20).read_to_string().map_err(net)?;
        parse_list(&text).map(Some)
    }

    /// SHA-256 of a file there, computed by the server from what it stored;
    /// `None`: it does not say.
    fn server_sha(&self, path: &str) -> Res<Option<String>> {
        match self.send(self.request("PATCH", &self.file(path)).header("X-Recalculate-Hash", "sha256"), ()) {
            Ok(r) if r.status() == 401 => Err(Fail::Auth),
            Ok(r) if r.status().is_success() => {
                let sum = r.headers().get("oc-checksum").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("SHA256:"));
                Ok(sum.map(str::to_lowercase).filter(|s| is_sha(s)))
            }
            // A proxy that does not wait that long, an old server, …
            _ => Ok(None),
        }
    }

    /// The content of a file there from `at` on, or a piece of it. `true`: it
    /// does start at `at`, otherwise at the beginning.
    fn get(&self, path: &str, at: u64, size: u64) -> Res<(bool, impl Read)> {
        let mut b = self.request("GET", &self.file(path));
        if at > 0 || size > RANGE {
            b = b.header("Range", format!("bytes={at}-{}", (at + RANGE).min(size) - 1));
        }
        let r = self.send(b, ())?;
        if r.status() == 404 {
            return Err(Fail::Changed);
        }
        let r = check(r, path)?;
        let partial = r.status() == 206;
        // Never more than announced: the disk was checked for that.
        let left = if partial { size - at } else { size };
        Ok((partial, r.into_body().into_with_config().limit(u64::MAX).reader().take(left + 1)))
    }

    /// The same by fetching it, for servers that do not compute it.
    fn fetched_sha(&self, path: &str, size: u64) -> Res<String> {
        let (mut sum, mut at) = (Sha::new(&SHA256), 0);
        let mut buf = vec![0u8; 128 << 10];
        while at < size {
            let (partial, mut body) = self.get(path, at, size)?;
            if !partial && at > 0 {
                return Err(Fail::Changed);
            }
            let before = at;
            loop {
                let n = body.read(&mut buf).map_err(|e| Fail::Net(e.to_string()))?;
                if n == 0 {
                    break;
                }
                sum.update(&buf[..n]);
                at += n as u64;
            }
            if at == before {
                return Err(Fail::Net("Übertragung abgebrochen".into()));
            }
        }
        Ok(hex(sum))
    }

    /// The checksums noted in a folder there.
    fn sums(&self, base: &str) -> Res<Sums> {
        let r = self.send(self.request("GET", &self.file(&format!("{base}/{SUMS}"))), ())?;
        if r.status() == 404 {
            return Ok(Sums::new());
        }
        let text = check(r, SUMS)?.into_body().into_with_config().limit(1 << 20).read_to_string().map_err(net)?;
        let line = |l: &str| {
            let (sum, name) = l.split_once([' ', '\t'])?;
            let (sum, name) = (sum.to_lowercase(), name.trim_start_matches([' ', '*']).trim_end());
            (is_sha(&sum) && session::plain_name(name)).then(|| (name.to_string(), sum))
        };
        Ok(text.lines().filter_map(line).collect())
    }

    fn put_sums(&self, base: &str, sums: &Sums) -> Res<()> {
        let text: String = sums.iter().map(|(n, s)| format!("{s}  {n}\n")).collect();
        let r = self.send(self.request("PUT", &self.file(&format!("{base}/{SUMS}"))).header("Content-Length", text.len().to_string()), text.as_str())?;
        check(r, SUMS).map(|_| ())
    }

    /// Size and time of one file; `None`: not there.
    fn stat(&self, path: &str) -> Res<Option<Entry>> {
        Ok(self.list(&self.file(path), "0")?.and_then(|v| v.into_iter().next()))
    }

    /// Makes a folder and those above it.
    fn make_folder(&self, path: &str) -> Res<()> {
        let mut at = String::new();
        for p in path.split('/').filter(|p| !p.is_empty()) {
            at = format!("{at}/{p}");
            let r = self.send(self.request("MKCOL", &self.file(&at)), ())?;
            // 405: is there already. Some shares say 403 for that.
            if r.status() == 405 || (r.status() == 403 && self.stat(&at)?.is_some()) {
                continue;
            }
            check(r, "Ordner anlegen")?;
        }
        Ok(())
    }
}

/// A multistatus answer. The folder itself is an entry too (first).
fn parse_list(xml: &str) -> Res<Vec<Entry>> {
    let doc = roxmltree::Document::parse(xml).map_err(|_| Fail::Input("Unverständliche Antwort der Nextcloud".into()))?;
    let dav = |n: &roxmltree::Node, name: &str| n.tag_name().namespace() == Some("DAV:") && n.tag_name().name() == name;
    let mut out = Vec::new();
    for r in doc.descendants().filter(|n| dav(n, "response")) {
        let text = |name: &str| r.descendants().find(|n| dav(n, name)).and_then(|n| n.text()).unwrap_or("").trim();
        let href = text("href");
        let name = dec(href.trim_end_matches('/').rsplit('/').next().unwrap_or(""));
        let mtime = chrono::DateTime::parse_from_rfc2822(text("getlastmodified")).map_or(0, |t| t.timestamp().max(0) as u64);
        out.push(Entry {
            name,
            folder: r.descendants().any(|n| dav(&n, "collection")),
            size: text("getcontentlength").parse().unwrap_or(0),
            mtime_s: mtime,
            etag: text("getetag").trim_matches('"').to_string(),
        });
    }
    Ok(out)
}

// --- state --------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    hosts: Vec<Host>,
    endpoints: Vec<Endpoint>,
    projects: Vec<Project>,
    /// For measurements in no project.
    default: Option<String>,
    auto: bool,
    /// Not over mobile data.
    wifi_only: bool,
    /// New measurements in the cloud come to this device by themselves.
    download: bool,
    /// Up to version 0.2.5: one account and one folder.
    #[serde(skip_serializing)]
    account: Option<Account>,
    #[serde(skip_serializing)]
    folder: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { hosts: Vec::new(), endpoints: Vec::new(), projects: Vec::new(), default: None, auto: true, wifi_only: true, download: true, account: None, folder: None }
    }
}

impl Settings {
    /// The one account and folder of earlier versions as host and default
    /// endpoint; the endpoint's id, if there was one.
    fn migrate(&mut self) -> Option<String> {
        let acc = self.account.take()?;
        let host = new_id("h");
        self.hosts.push(Host { id: host.clone(), acc });
        let folder = self.folder.take()?;
        let id = new_id("e");
        let name = folder.rsplit('/').next().unwrap_or("Nextcloud").to_string();
        self.endpoints.push(Endpoint { id: id.clone(), name, host, folder });
        self.default = Some(id.clone());
        Some(id)
    }

    fn host(&self, id: &str) -> Option<&Host> {
        self.hosts.iter().find(|h| h.id == id)
    }

    fn endpoint(&self, id: &str) -> Option<&Endpoint> {
        self.endpoints.iter().find(|e| e.id == id)
    }

    /// The endpoints a measurement belongs in: those of its projects, those
    /// it came from, else the default one.
    fn wants(&self, synced: &BTreeMap<String, Synced>, id: &str, projects: &[ProjectRef]) -> BTreeSet<String> {
        let mut t: BTreeSet<String> = projects
            .iter()
            .filter_map(|p| self.projects.iter().find(|q| q.id == p.id))
            .filter(|q| self.endpoint(&q.endpoint).is_some())
            .map(|q| q.endpoint.clone())
            .collect();
        let origin = synced.iter().filter(|(e, s)| self.endpoint(e).is_some() && s.sessions.get(id).is_some_and(|x| x.origin)).map(|(e, _)| e.clone());
        let origin: Vec<String> = origin.collect();
        if t.is_empty() && origin.is_empty() {
            t.extend(self.default.iter().filter(|d| self.endpoint(d).is_some()).cloned());
        }
        t.extend(origin);
        t
    }
}

/// `h-1a2b3c4d`, different every time.
fn new_id(kind: &str) -> String {
    format!("{kind}-{}", &crate::device::new_id()[..8])
}

/// nextcloud-sync.json: by endpoint.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SyncFile {
    endpoints: BTreeMap<String, Synced>,
}

/// What is known of both sides, for one account and folder.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Synced {
    target: String,
    /// Of the folder there, when everything was compared last.
    etag: String,
    sessions: BTreeMap<String, SyncedSession>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Place {
    #[default]
    Here,
    /// Only in the cloud; stays there until the user wants it here.
    Away,
    /// To be fetched.
    Wanted,
}

/// For the list, also when the measurement is not on this device.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct CloudMeta {
    name: String,
    started_ms: u64,
    ended_ms: Option<u64>,
    frames: u64,
    markers: u64,
    bytes: u64,
    projects: Vec<ProjectRef>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct SyncedSession {
    /// Folder name there.
    remote: String,
    /// Of that folder: changes with anything in it.
    etag: String,
    files: BTreeMap<String, Stamp>,
    /// Everything was there once.
    done: bool,
    /// Deleted in the cloud.
    gone: bool,
    place: Place,
    meta: CloudMeta,
    /// The etag of the folder there when its content turned out to be damaged:
    /// not fetched again and again.
    bad: String,
    /// It was there before this device brought it: kept in step with it,
    /// whatever its projects are.
    origin: bool,
}

/// What to do with a file that looks the same on both sides.
enum Same {
    Yes(Stamp),
    Up,
    /// `true`: keep a copy of the one here.
    Down(bool),
}

/// A file when both sides were the same: as it was here, and its etag there.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    mtime_ms: u64,
    etag: String,
    /// SHA-256 of the content there.
    #[serde(default)]
    sha: String,
    /// Content there and checksum were compared.
    #[serde(default)]
    verified: bool,
}

impl Stamp {
    fn same(&self, o: &Stamp) -> bool {
        (self.size, self.mtime_ms) == (o.size, o.mtime_ms)
    }
}

#[derive(Clone, Serialize)]
struct Login {
    /// To open in the browser.
    url: String,
    #[serde(skip)]
    nr: u64,
}

#[derive(Clone, Serialize)]
struct Current {
    id: String,
    /// The endpoint's name.
    endpoint: String,
    session: String,
    file: String,
    /// From the cloud to this device.
    down: bool,
    /// Bytes of the whole measurement: transferred, to transfer.
    done: u64,
    total: u64,
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    /// By endpoint.
    synced: BTreeMap<String, Synced>,
    login: Option<Login>,
    login_error: Option<String>,
    current: Option<Current>,
    /// By endpoint.
    errors: BTreeMap<String, String>,
    /// Hosts whose password was refused: wait for a new one.
    locked: BTreeSet<String>,
    /// Asked for by hand: also without `auto`.
    now: bool,
    /// By endpoint.
    pending: BTreeMap<String, usize>,
    /// Measurements that are not fetched because the disk is too full, by endpoint.
    no_space: BTreeMap<String, usize>,
    /// Projects of the measurements here, and when they were read.
    here: BTreeMap<String, Vec<ProjectRef>>,
    here_at: Option<Instant>,
}

/// One endpoint to compare, with all that is needed for it.
#[derive(Clone)]
struct Job {
    ep: String,
    name: String,
    host: String,
    client: Client,
    folder: String,
}

pub struct Cloud {
    shared: Shared,
    dir: PathBuf,
    inner: Mutex<Inner>,
    wake: Condvar,
    /// Counts up with every change that a running upload must notice.
    epoch: AtomicU64,
    stopped: AtomicBool,
    /// Serial number of login attempts; only the latest counts.
    logins: AtomicU64,
    /// When the folder of an endpoint was looked at last.
    looked: Mutex<HashMap<String, Instant>>,
    chunk: u64,
}

/// Writes a file readable for this user only, whole or not at all.
fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(tmp, path)
}

fn load<T: for<'a> Deserialize<'a> + Default>(path: &Path) -> T {
    let Ok(b) = fs::read(path) else { return T::default() };
    serde_json::from_slice(&b).unwrap_or_else(|e| {
        tracing::warn!("{}: {e}", path.display());
        T::default()
    })
}

impl Cloud {
    /// Reads the settings and starts the uploader.
    pub fn start(shared: Shared, dir: PathBuf) -> Arc<Self> {
        let c = Arc::new(Self::new(shared, dir, CHUNK));
        let worker = c.clone();
        if let Err(e) = std::thread::Builder::new().name("nextcloud".into()).spawn(move || worker.run()) {
            tracing::error!("nextcloud: {e}");
        }
        c
    }

    fn new(shared: Shared, dir: PathBuf, chunk: u64) -> Self {
        let mut settings: Settings = load(&dir.join("nextcloud.json"));
        let mut file: SyncFile = load(&dir.join("nextcloud-sync.json"));
        let migrated = settings.account.is_some();
        let old = settings.migrate();
        if let (Some(ep), true) = (old, file.endpoints.is_empty()) {
            // What was uploaded before stays uploaded.
            let one: Synced = load(&dir.join("nextcloud-sync.json"));
            if !one.target.is_empty() {
                file.endpoints.insert(ep, one);
            }
        }
        let me = Self {
            shared,
            dir,
            inner: Mutex::new(Inner { settings, synced: file.endpoints, ..Default::default() }),
            wake: Condvar::new(),
            epoch: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            logins: AtomicU64::new(0),
            looked: Mutex::new(HashMap::new()),
            chunk,
        };
        if migrated {
            let i = me.inner.lock().unwrap();
            if let Err(e) = me.save_settings(&i.settings) {
                tracing::warn!("nextcloud: {e}");
            }
            me.save_synced(&i.synced);
        }
        me
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.logins.fetch_add(1, Ordering::Relaxed);
        self.poke();
    }

    /// Settings changed: a running upload stops, and the uploader looks again.
    fn poke(&self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.wake.notify_all();
    }

    fn save_settings(&self, s: &Settings) -> Res<()> {
        let path = self.dir.join("nextcloud.json");
        fs::create_dir_all(&self.dir)
            .and_then(|_| write_private(&path, &serde_json::to_vec_pretty(s).map_err(io::Error::other)?))
            .map_err(|e| Fail::Input(format!("Einstellungen nicht gespeichert: {e}")))
    }

    fn client(&self, host: &str) -> Res<Client> {
        let i = self.inner.lock().unwrap();
        let h = i.settings.host(host).ok_or_else(|| Fail::Input("Dieses Nextcloud-Konto gibt es nicht (mehr).".into()))?;
        Ok(Client::new(h.acc.clone()))
    }

    /// An endpoint ready to compare, whether or not now is the time.
    fn job_for(s: &Settings, ep: &Endpoint) -> Option<Job> {
        let h = s.host(&ep.host)?;
        Some(Job { ep: ep.id.clone(), name: ep.name.clone(), host: h.id.clone(), client: Client::new(h.acc.clone()), folder: ep.folder.clone() })
    }

    /// Projects of the measurements here, read again now and then.
    fn here_projects(&self) -> BTreeMap<String, Vec<ProjectRef>> {
        {
            let i = self.inner.lock().unwrap();
            if i.here_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                return i.here.clone();
            }
        }
        let sessions = session::sessions_dir(&self.shared.data_dir);
        let here: BTreeMap<String, Vec<ProjectRef>> = fs::read_dir(&sessions)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_string();
                (!name.starts_with('.')).then_some(())?;
                Some((name, session::read_meta(&e.path()).ok()?.projects))
            })
            .collect();
        let mut i = self.inner.lock().unwrap();
        i.here = here.clone();
        i.here_at = Some(Instant::now());
        here
    }

    fn info(&self) -> Value {
        let metered = *METERED.lock().unwrap();
        let here = self.here_projects();
        let i = self.inner.lock().unwrap();
        let s = &i.settings;
        let synced_in = |ep: &str, id: &str| i.synced.get(ep).and_then(|x| x.sessions.get(id)).is_some_and(|x| x.done && !x.gone && x.place == Place::Here);
        // Here and in every endpoint it belongs in.
        let synced: Vec<&String> = here.iter().filter(|(id, p)| {
            let w = s.wants(&i.synced, id, p);
            !w.is_empty() && w.iter().all(|ep| synced_in(ep, id))
        }).map(|(id, _)| id).collect();
        // Where each measurement here is.
        let places: BTreeMap<&String, Vec<&String>> = here.keys().map(|id| (id, s.endpoints.iter().filter(|e| synced_in(&e.id, id)).map(|e| &e.id).collect::<Vec<_>>())).filter(|(_, v)| !v.is_empty()).collect();
        // Only in the cloud: once, also if it is in several endpoints.
        let mut cloud: BTreeMap<String, Value> = BTreeMap::new();
        for e in &s.endpoints {
            for (id, x) in i.synced.get(&e.id).map(|x| &x.sessions).into_iter().flatten() {
                if x.place == Place::Here || !x.done || x.gone || here.contains_key(id) {
                    continue;
                }
                let c = cloud.entry(id.clone()).or_insert_with(|| json!({
                    "id": id, "name": x.meta.name, "started_ms": x.meta.started_ms, "ended_ms": x.meta.ended_ms,
                    "frames": x.meta.frames, "markers": x.meta.markers, "bytes": x.meta.bytes, "projects": x.meta.projects,
                    "wanted": false, "endpoints": [],
                }));
                c["endpoints"].as_array_mut().unwrap().push(e.id.clone().into());
                if x.place == Place::Wanted {
                    c["wanted"] = true.into();
                }
            }
        }
        // An account that lets Isotherm in no more: its endpoints are not
        // compared until it is logged in again, and say so.
        let errors: BTreeMap<&String, String> = s
            .endpoints
            .iter()
            .filter_map(|e| match i.errors.get(&e.id) {
                Some(x) => Some((&e.id, x.clone())),
                None if i.locked.contains(&e.host) => Some((&e.id, Fail::Auth.to_string())),
                None => None,
            })
            .collect();
        let error = s.endpoints.iter().find_map(|e| {
            let x = errors.get(&e.id)?;
            Some(if s.endpoints.len() > 1 { format!("{}: {x}", e.name) } else { x.clone() })
        });
        json!({
            "hosts": s.hosts.iter().map(|h| json!({ "id": h.id, "server": h.acc.server, "user": h.acc.login, "locked": i.locked.contains(&h.id) })).collect::<Vec<_>>(),
            "endpoints": s.endpoints.iter().map(|e| json!({
                "id": e.id, "name": e.name, "host": e.host, "folder": e.folder,
                "default": s.default.as_ref() == Some(&e.id),
                "error": errors.get(&e.id),
                "pending": i.pending.get(&e.id).copied().unwrap_or(0),
            })).collect::<Vec<_>>(),
            "projects": s.projects.iter().map(|p| json!({ "id": p.id, "name": p.name, "endpoint": p.endpoint })).collect::<Vec<_>>(),
            "default": s.default,
            "auto": s.auto,
            "wifi_only": s.wifi_only,
            "download": s.download,
            "no_space": i.no_space.values().sum::<usize>(),
            "metered": metered,
            "login": i.login,
            "login_error": i.login_error,
            "current": i.current,
            "error": error,
            "locked_out": s.hosts.iter().any(|h| i.locked.contains(&h.id)),
            "pending": i.pending.values().sum::<usize>(),
            "waiting_wifi": s.wifi_only && metered == Some(true),
            "synced": synced,
            "places": places,
            "cloud": cloud.into_values().collect::<Vec<_>>(),
        })
    }

    // --- connecting ---------------------------------------------------------------

    /// Starts the login in the browser; resolves with the address to open.
    fn begin_login(self: &Arc<Self>, server: &str) -> Res<Login> {
        let server = server_url(server)?;
        let a = agent();
        let r = a.post(format!("{server}/index.php/login/v2")).send_empty().map_err(net)?;
        if r.status() == 404 {
            return Err(Fail::Input("Unter dieser Adresse antwortet keine Nextcloud.".into()));
        }
        let text = check(r, "Anmeldung")?.body_mut().read_to_string().map_err(net)?;
        let v: Value = serde_json::from_str(&text).map_err(|_| Fail::Input("Unter dieser Adresse antwortet keine Nextcloud.".into()))?;
        let (Some(url), Some(token), Some(endpoint)) = (v["login"].as_str(), v["poll"]["token"].as_str(), v["poll"]["endpoint"].as_str()) else {
            return Err(Fail::Input("Unter dieser Adresse antwortet keine Nextcloud.".into()));
        };
        let (token, endpoint) = (token.to_string(), own_url(endpoint, &server)?);
        let nr = self.logins.fetch_add(1, Ordering::Relaxed) + 1;
        let login = Login { url: own_url(url, &server)?, nr };
        {
            let mut i = self.inner.lock().unwrap();
            i.login = Some(login.clone());
            i.login_error = None;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("nextcloud-login".into())
            .spawn(move || {
                let res = me.wait_login(&a, nr, &server, &endpoint, &token);
                let mut i = me.inner.lock().unwrap();
                if i.login.as_ref().is_some_and(|l| l.nr == nr) {
                    i.login = None;
                    if let Err(e) = res {
                        i.login_error = Some(e.to_string());
                    }
                }
            })
            .map_err(|e| Fail::Input(e.to_string()))?;
        Ok(login)
    }

    /// Asks until the user has allowed it in the browser.
    fn wait_login(&self, a: &ureq::Agent, nr: u64, server: &str, endpoint: &str, token: &str) -> Res<()> {
        let start = Instant::now();
        while start.elapsed() < LOGIN_TIME {
            std::thread::sleep(Duration::from_millis(1500));
            if self.logins.load(Ordering::Relaxed) != nr {
                return Ok(());
            }
            // Offline for a moment (phone in the browser): keep asking.
            let Ok(mut r) = a.post(endpoint).send_form([("token", token)]) else { continue };
            if r.status() != 200 {
                continue;
            }
            let v: Value = r.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            let (Some(user), Some(pw)) = (v["loginName"].as_str(), v["appPassword"].as_str()) else {
                return Err(Fail::Input("Unverständliche Antwort der Nextcloud".into()));
            };
            let server = v["server"].as_str().and_then(|s| own_url(s.trim_end_matches('/'), server).ok()).unwrap_or(server.to_string());
            return self.link(Code { server, user: user.into(), password: pw.into(), once: false }).map(|_| ());
        }
        Err(Fail::Input("Die Anmeldung ist abgelaufen. Bitte noch einmal versuchen.".into()))
    }

    /// Tries the login and keeps it; the host's id.
    fn link(&self, code: Code) -> Res<String> {
        let Code { server, user, password, once } = code;
        let mut c = Client::new(Account { server, login: user, uid: String::new(), password });
        let refused = |e| match e {
            Fail::Auth => Fail::Input("Die Nextcloud nimmt diese Zugangsdaten nicht an. Ist der QR-Code noch gültig?".into()),
            e => e,
        };
        if once {
            let v = c.ocs("GET", "core/getapppassword-onetime").map_err(refused)?;
            c.acc.password = v["apppassword"].as_str().ok_or_else(|| Fail::Input("Kein App-Passwort erhalten".into()))?.to_string();
        }
        let v = c.ocs("GET", "cloud/user").map_err(refused)?;
        c.acc.uid = v["id"].as_str().ok_or_else(|| Fail::Input("Unverständliche Antwort der Nextcloud".into()))?.to_string();
        let mut i = self.inner.lock().unwrap();
        let mut s = i.settings.clone();
        tracing::info!("nextcloud: connected to {}", c.acc.server);
        // Connected again to the same account: its endpoints stay.
        let id = match s.hosts.iter_mut().find(|h| (&h.acc.server, &h.acc.uid) == (&c.acc.server, &c.acc.uid)) {
            Some(h) => {
                h.acc = c.acc;
                h.id.clone()
            }
            None => {
                let id = new_id("h");
                s.hosts.push(Host { id: id.clone(), acc: c.acc });
                id
            }
        };
        self.save_settings(&s)?;
        let eps: Vec<String> = s.endpoints.iter().filter(|e| e.host == id).map(|e| e.id.clone()).collect();
        i.settings = s;
        i.login = None;
        i.login_error = None;
        i.errors.retain(|e, _| !eps.contains(e));
        i.locked.remove(&id);
        drop(i);
        self.poke();
        Ok(id)
    }

    /// Changes the settings and keeps them; a running comparison starts anew.
    fn change(&self, f: impl FnOnce(&mut Settings, &mut Inner) -> Res<()>) -> Res<()> {
        {
            let mut i = self.inner.lock().unwrap();
            let mut s = i.settings.clone();
            f(&mut s, &mut i)?;
            // Projects without their endpoint go to the default one.
            let mut eps: BTreeSet<String> = s.endpoints.iter().map(|e| e.id.clone()).collect();
            if s.default.as_ref().is_none_or(|d| !eps.contains(d)) {
                s.default = s.endpoints.first().map(|e| e.id.clone());
            }
            for p in &mut s.projects {
                if !eps.contains(&p.endpoint) {
                    p.endpoint = s.default.clone().unwrap_or_default();
                }
            }
            let hosts: BTreeSet<&String> = s.hosts.iter().map(|h| &h.id).collect();
            eps.retain(|e| s.endpoint(e).is_some_and(|e| hosts.contains(&e.host)));
            self.save_settings(&s)?;
            i.synced.retain(|e, _| eps.contains(e));
            i.errors.retain(|e, _| eps.contains(e));
            i.pending.retain(|e, _| eps.contains(e));
            i.no_space.retain(|e, _| eps.contains(e));
            i.locked.retain(|h| hosts.contains(h));
            i.settings = s;
            self.save_synced(&i.synced);
        }
        self.looked.lock().unwrap().clear();
        self.poke();
        Ok(())
    }

    /// Removes an account with its endpoints. Its projects go to the default
    /// endpoint.
    fn remove_host(&self, id: &str) -> Res<()> {
        self.logins.fetch_add(1, Ordering::Relaxed);
        let c = self.client(id);
        self.change(|s, _| {
            s.hosts.retain(|h| h.id != id);
            s.endpoints.retain(|e| e.host != id);
            Ok(())
        })?;
        // Best effort: also remove it from the list of devices there, unless
        // another host uses the same login.
        if let Ok(c) = c {
            if let Err(e) = c.ocs("DELETE", "core/apppassword") {
                tracing::warn!("nextcloud: app password not withdrawn: {e}");
            }
        }
        Ok(())
    }

    /// New (`id` empty) or changed endpoint; the folder is made if needed.
    fn save_endpoint(&self, id: &str, name: &str, host: &str, folder: &str) -> Res<String> {
        let folder = folder_path(folder)?;
        if folder.is_empty() {
            return Err(Fail::Input("Bitte einen Ordner wählen.".into()));
        }
        self.client(host)?.make_folder(&folder)?;
        let name = match name.trim() {
            "" => folder.rsplit('/').next().unwrap_or("Nextcloud").to_string(),
            n => n.chars().take(80).collect(),
        };
        let mut out = id.to_string();
        self.change(|s, _| {
            if s.endpoints.iter().any(|e| e.id != id && e.host == host && e.folder == folder) {
                return Err(Fail::Input("Diesen Ordner gibt es schon als Speicherort.".into()));
            }
            match s.endpoints.iter_mut().find(|e| e.id == id && !id.is_empty()) {
                Some(e) => {
                    e.name = name;
                    e.host = host.into();
                    e.folder = folder;
                }
                None if id.is_empty() => {
                    out = new_id("e");
                    s.endpoints.push(Endpoint { id: out.clone(), name, host: host.into(), folder });
                }
                None => return Err(Fail::Input("Diesen Speicherort gibt es nicht (mehr).".into())),
            }
            Ok(())
        })?;
        Ok(out)
    }

    fn remove_endpoint(&self, id: &str) -> Res<()> {
        self.change(|s, _| {
            s.endpoints.retain(|e| e.id != id);
            Ok(())
        })
    }

    fn set_default(&self, id: &str) -> Res<()> {
        self.change(|s, _| {
            s.endpoint(id).ok_or_else(|| Fail::Input("Diesen Speicherort gibt es nicht (mehr).".into()))?;
            s.default = Some(id.into());
            Ok(())
        })
    }

    /// New (`id` empty) or changed project.
    fn save_project(&self, id: &str, name: &str, endpoint: &str) -> Res<String> {
        let name: String = name.trim().chars().take(80).collect();
        if name.is_empty() {
            return Err(Fail::Input("Bitte einen Namen für das Projekt angeben.".into()));
        }
        let mut out = id.to_string();
        self.change(|s, _| {
            s.endpoint(endpoint).ok_or_else(|| Fail::Input("Bitte einen Speicherort für das Projekt wählen.".into()))?;
            match s.projects.iter_mut().find(|p| p.id == id && !id.is_empty()) {
                Some(p) => {
                    p.name = name.clone();
                    p.endpoint = endpoint.into();
                }
                None if id.is_empty() => {
                    let slug: String = session::slug(&name).chars().take(40).collect();
                    out = new_id(if slug.is_empty() { "p" } else { &slug });
                    s.projects.push(Project { id: out.clone(), name: name.clone(), endpoint: endpoint.into() });
                }
                None => return Err(Fail::Input("Dieses Projekt gibt es nicht (mehr).".into())),
            }
            Ok(())
        })?;
        // New measurements get the new name.
        let _ = self.shared.device.update(|d| d.projects.iter_mut().filter(|p| p.id == out).for_each(|p| p.name = name.clone()));
        Ok(out)
    }

    /// Measurements keep it, and go to the default endpoint unless they are in
    /// another project.
    fn remove_project(&self, id: &str) -> Res<()> {
        self.change(|s, _| {
            s.projects.retain(|p| p.id != id);
            Ok(())
        })?;
        let _ = self.shared.device.update(|d| d.projects.retain(|p| p.id != id));
        Ok(())
    }

    /// Projects of measurements from elsewhere that this device does not
    /// know yet: with the endpoint they were found in.
    fn adopt(&self, i: &mut Inner, projects: &[ProjectRef], ep: &str) {
        let new: Vec<&ProjectRef> = projects.iter().filter(|p| !p.id.is_empty() && i.settings.projects.iter().all(|q| q.id != p.id)).collect();
        if new.is_empty() {
            return;
        }
        let mut s = i.settings.clone();
        for p in new {
            tracing::info!("nextcloud: project {} from {ep}", p.id);
            let name = if p.name.is_empty() { p.id.clone() } else { p.name.clone() };
            s.projects.push(Project { id: p.id.clone(), name, endpoint: ep.into() });
        }
        if self.save_settings(&s).is_ok() {
            i.settings = s;
        }
    }

    // --- uploading ------------------------------------------------------------------

    fn run(&self) {
        let mut fails = 0u32;
        let mut retry = Instant::now();
        loop {
            if self.stopped.load(Ordering::Relaxed) {
                return;
            }
            let network = CHANGED.swap(false, Ordering::Relaxed);
            let epoch = self.epoch.load(Ordering::Relaxed);
            let jobs = self.jobs();
            if network {
                retry = Instant::now();
            }
            if !jobs.is_empty() && Instant::now() >= retry {
                let mut failed = false;
                // One endpoint after the other; one that fails does not hold up the others.
                for job in jobs {
                    if self.epoch.load(Ordering::Relaxed) != epoch || self.stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let res = self.pass(&job, epoch);
                    let mut i = self.inner.lock().unwrap();
                    i.current = None;
                    // Settings changed meanwhile: whatever happened is about the old ones.
                    let current = self.epoch.load(Ordering::Relaxed) == epoch;
                    match res {
                        Ok(()) if current => {
                            i.errors.remove(&job.ep);
                        }
                        Err(Fail::Cancelled | Fail::Changed) => {}
                        Err(e) if current => {
                            failed = true;
                            tracing::warn!("nextcloud: {}: {e}", job.name);
                            if matches!(e, Fail::Auth) {
                                i.locked.insert(job.host.clone());
                            }
                            i.errors.insert(job.ep.clone(), e.to_string());
                        }
                        _ => {}
                    }
                }
                let mut i = self.inner.lock().unwrap();
                if failed {
                    fails += 1;
                    // 30 s, 1 min, 2 min, … up to 15 min.
                    let wait = Duration::from_secs((15u64 << fails.min(6)).min(900));
                    retry = Instant::now() + wait;
                } else {
                    fails = 0;
                    if self.epoch.load(Ordering::Relaxed) == epoch {
                        i.now = false;
                    }
                }
            }
            let i = self.inner.lock().unwrap();
            if self.epoch.load(Ordering::Relaxed) == epoch {
                // In short steps: the network may change without a notification.
                let woken = |_: &mut Inner| self.epoch.load(Ordering::Relaxed) == epoch && !CHANGED.load(Ordering::Relaxed);
                let end = Instant::now() + CHECK_EVERY;
                let mut i = i;
                while Instant::now() < end && woken(&mut i) {
                    i = self.wake.wait_timeout(i, Duration::from_secs(2)).unwrap().0;
                }
            }
            if self.epoch.load(Ordering::Relaxed) != epoch {
                (fails, retry) = (0, Instant::now());
            }
        }
    }

    /// The endpoints to compare, if it may be done now.
    fn jobs(&self) -> Vec<Job> {
        let metered = *METERED.lock().unwrap() == Some(true);
        let i = self.inner.lock().unwrap();
        let s = &i.settings;
        if !(s.auto || i.now) || (s.wifi_only && metered) {
            return Vec::new();
        }
        s.endpoints.iter().filter(|e| !i.locked.contains(&e.host)).filter_map(|e| Self::job_for(s, e)).collect()
    }

    fn cancelled(&self, epoch: u64) -> bool {
        self.epoch.load(Ordering::Relaxed) != epoch || (*METERED.lock().unwrap() == Some(true) && self.inner.lock().unwrap().settings.wifi_only)
    }

    /// Compares both sides of one endpoint and brings them together.
    fn pass(&self, j: &Job, epoch: u64) -> Res<()> {
        let (c, folder, ep) = (&j.client, j.folder.as_str(), j.ep.as_str());
        let target = format!("{}|{}|{folder}", c.acc.server, c.acc.uid);
        let sessions = session::sessions_dir(&self.shared.data_dir);
        let here: BTreeMap<String, session::SessionMeta> = session::list(&self.shared.data_dir)
            .into_iter()
            // Another id inside than the folder's name: not ours to guess.
            .filter(|m| session::session_dir(&self.shared.data_dir, &m.id).is_some())
            .map(|m| (m.id.clone(), m))
            .collect();
        let known = {
            let mut guard = self.inner.lock().unwrap();
            let i = guard.synced.entry(ep.to_string()).or_default();
            if i.target != target {
                *i = Synced { target, ..Default::default() };
            }
            // A new measurement under the name of one that is only in the cloud
            // by now: two different ones, the old one gets another name here.
            let other: Vec<String> = i.sessions.iter().filter(|(id, s)| s.meta.started_ms != 0 && here.get(*id).is_some_and(|m| m.started_ms != s.meta.started_ms)).map(|(id, _)| id.clone()).collect();
            for id in other {
                let s = i.sessions.remove(&id).unwrap();
                let free = (2..).map(|n| format!("{id}-{n}")).find(|f| !here.contains_key(f) && !i.sessions.contains_key(f)).unwrap();
                i.sessions.insert(free, SyncedSession { place: if s.place == Place::Wanted { Place::Wanted } else { Place::Away }, ..s });
            }
            for (id, s) in &mut i.sessions {
                match (here.contains_key(id), s.place) {
                    // Deleted on this device: stays in the cloud, and is not fetched again.
                    (false, Place::Here) => s.place = Place::Away,
                    (true, _) => s.place = Place::Here,
                    _ => {}
                }
            }
            i.sessions.clone()
        };

        // The etag of a folder changes with anything below it: usually one
        // small question is enough to know that nothing has happened there.
        let mut root = None;
        let due = self.looked.lock().unwrap().get(ep).is_none_or(|t| t.elapsed() >= LOOK_EVERY);
        if due {
            let url = c.file(folder);
            let missing = || Fail::Input(format!("Den Ordner „{folder}“ gibt es in der Nextcloud nicht mehr. Bitte neu wählen."));
            let me = c.list(&url, "0")?.and_then(|v| v.into_iter().next()).ok_or_else(missing)?;
            if me.etag.is_empty() || me.etag != self.inner.lock().unwrap().synced.get(ep).map(|s| s.etag.clone()).unwrap_or_default() {
                root = Some(c.list(&url, "1")?.ok_or_else(missing)?);
            }
        }
        let mut look: Vec<String> = Vec::new();
        if let Some(list) = &root {
            let there: HashMap<&str, &Entry> = list.iter().skip(1).filter(|e| e.folder).map(|e| (e.name.as_str(), e)).collect();
            {
                let mut i = self.inner.lock().unwrap();
                for (id, s) in &mut i.synced.entry(ep.to_string()).or_default().sessions {
                    let e = there.get(s.remote.as_str());
                    // Deleted there: what is on this device stays, and is not uploaded again.
                    s.gone = e.is_none() && s.done;
                    if e.is_some_and(|e| e.etag != s.etag) {
                        look.push(id.clone());
                    }
                }
            }
            for e in there.values() {
                if known.values().all(|s| s.remote != e.name) && session::plain_name(&e.name) {
                    self.discover(j, e, &here, epoch)?;
                }
            }
        }

        // This device → there, and changes of either side; oldest first.
        let mut local = None;
        let recording = recording_id(&self.shared);
        let mut todo = Vec::new();
        // Only what belongs in this endpoint.
        let mine: BTreeSet<String> = {
            let i = self.inner.lock().unwrap();
            here.values().filter(|m| i.settings.wants(&i.synced, &m.id, &m.projects).contains(ep)).map(|m| m.id.clone()).collect()
        };
        for m in here.values().filter(|m| recording.as_deref() != Some(&m.id) && mine.contains(&m.id)) {
            let s = self.inner.lock().unwrap().synced.get(ep).and_then(|x| x.sessions.get(&m.id)).cloned().unwrap_or_default();
            let files = match local_files(&sessions.join(&m.id)) {
                Ok(f) => f,
                Err(e) => {
                    local = Some(Fail::Local(format!("{}: {e}", m.name)));
                    continue;
                }
            };
            let changed = !s.done || files.iter().any(|(n, f)| s.files.get(n).is_none_or(|k| !k.same(f))) || s.files.keys().any(|n| n.starts_with("voice-") && !files.contains_key(n));
            if !s.gone && (changed || look.contains(&m.id)) {
                todo.push((m, s, files));
            }
        }
        self.inner.lock().unwrap().pending.insert(ep.to_string(), todo.len());
        let mut all = true;
        for (m, s, files) in todo {
            if self.cancelled(epoch) {
                return Err(Fail::Cancelled);
            }
            // Still being written: next time.
            let now = now_ms();
            if !cfg!(test) && files.values().any(|f| now.saturating_sub(f.mtime_ms) < QUIET.as_millis() as u64) {
                all = false;
                continue;
            }
            match self.sync_session(j, m, &sessions.join(&m.id), s, files, epoch) {
                Ok(()) => {
                    if let Some(n) = self.inner.lock().unwrap().pending.get_mut(ep) {
                        *n = n.saturating_sub(1);
                    }
                }
                Err(Fail::Changed) => all = false,
                // One unreadable measurement does not hold up the others.
                Err(e @ (Fail::Local(_) | Fail::Damaged(_))) => {
                    tracing::warn!("nextcloud: {}: {e}", m.id);
                    local = Some(e);
                }
                Err(e) => return Err(e),
            }
        }

        // There → this device; newest first.
        let (mut wanted, all_wanted) = {
            let i = self.inner.lock().unwrap();
            let want = |x: &Synced| x.sessions.iter().filter(|(_, s)| s.place == Place::Wanted && !s.gone).map(|(i, s)| (i.clone(), s.clone())).collect::<Vec<_>>();
            let all: BTreeSet<String> = i.synced.values().flat_map(|x| want(x).into_iter().map(|w| w.0)).collect();
            (i.synced.get(ep).map(want).unwrap_or_default(), all)
        };
        wanted.sort_by_key(|(_, s)| std::cmp::Reverse(s.meta.started_ms));
        self.clean_up(&sessions, &all_wanted);
        let mut no_space = 0;
        for (id, s) in wanted {
            if self.cancelled(epoch) {
                return Err(Fail::Cancelled);
            }
            match self.fetch(j, &id, s, &sessions, epoch) {
                Ok(true) => {}
                Ok(false) => no_space += 1,
                Err(Fail::Changed) => all = false,
                Err(e @ Fail::Damaged(_)) => {
                    tracing::warn!("nextcloud: {id}: {e}");
                    local = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        {
            let mut i = self.inner.lock().unwrap();
            i.no_space.insert(ep.to_string(), no_space);
            if let (Some(list), true, None) = (&root, all, &local) {
                i.synced.entry(ep.to_string()).or_default().etag = list.first().map(|e| e.etag.clone()).unwrap_or_default();
            }
            if self.epoch.load(Ordering::Relaxed) == epoch && root.is_some() {
                self.save_synced(&i.synced);
            }
        }
        if due && all {
            self.looked.lock().unwrap().insert(ep.to_string(), Instant::now());
        }
        local.map_or(Ok(()), Err)
    }

    /// A folder there that this device does not know yet.
    fn discover(&self, j: &Job, e: &Entry, here: &BTreeMap<String, session::SessionMeta>, epoch: u64) -> Res<()> {
        let (c, ep) = (&j.client, j.ep.as_str());
        let path = format!("{}/{}", j.folder, e.name);
        let Some(list) = c.list(&c.file(&path), "1")? else { return Ok(()) };
        // Without it: no measurement, or another device is not done uploading.
        if !list.iter().any(|f| f.name == "session.json" && !f.folder) {
            return Ok(());
        }
        let Some(meta) = self.read_meta(c, &path)? else { return Ok(()) };
        let mut i = self.inner.lock().unwrap();
        if self.epoch.load(Ordering::Relaxed) != epoch {
            return Err(Fail::Cancelled);
        }
        self.adopt(&mut i, &meta.projects, ep);
        let known = &mut i.synced.entry(ep.to_string()).or_default().sessions;
        // This device has it itself (brought there by another device, or by
        // this one for another endpoint): kept in step from now on.
        if let Some(m) = here.values().find(|m| m.started_ms == meta.started_ms && (m.id == e.name || e.name.starts_with(&format!("{}-", m.id)))) {
            known.entry(m.id.clone()).or_insert_with(|| SyncedSession { remote: e.name.clone(), origin: true, ..Default::default() });
            return Ok(());
        }
        let id = (1..).map(|n| if n == 1 { e.name.clone() } else { format!("{}-{n}", e.name) }).find(|id| !here.contains_key(id) && !known.contains_key(id)).unwrap();
        let place = if i.settings.download { Place::Wanted } else { Place::Away };
        let bytes = list.iter().filter(|f| !f.folder).map(|f| f.size).sum();
        tracing::info!("nextcloud: found {id} in {}", j.name);
        let known = &mut i.synced.entry(ep.to_string()).or_default().sessions;
        known.insert(id, SyncedSession { remote: e.name.clone(), place, done: true, origin: true, meta: CloudMeta { bytes, ..meta }, ..Default::default() });
        Ok(())
    }

    /// session.json there, as far as it is needed for the list; `None`: not ours.
    fn read_meta(&self, c: &Client, path: &str) -> Res<Option<CloudMeta>> {
        let r = c.send(c.request("GET", &c.file(&format!("{path}/session.json"))), ())?;
        if r.status() == 404 {
            return Ok(None);
        }
        let text = check(r, "Messung lesen")?.body_mut().read_to_string().map_err(net)?;
        Ok(serde_json::from_str::<session::SessionMeta>(&text).ok().map(|m| CloudMeta {
            name: m.name,
            started_ms: m.started_ms,
            ended_ms: m.ended_ms,
            frames: m.frames,
            markers: m.markers,
            bytes: 0,
            projects: m.projects,
        }))
    }

    /// Brings one measurement that is on this device up to date on both sides.
    /// What changed on one side goes to the other; changed on both, the newer
    /// file wins (the older one stays: there as a version, here as `.name.bak`).
    #[allow(clippy::too_many_arguments)]
    fn sync_session(&self, j: &Job, m: &session::SessionMeta, dir: &Path, mut s: SyncedSession, files: BTreeMap<String, Stamp>, epoch: u64) -> Res<()> {
        let (c, folder, ep) = (&j.client, j.folder.as_str(), j.ep.as_str());
        if s.remote.is_empty() {
            s.remote = self.find_place(c, folder, m)?;
        }
        let base = format!("{folder}/{}", s.remote);
        let list = c.list(&c.file(&base), "1")?.unwrap_or_default();
        let noted = if list.iter().any(|e| e.name == SUMS) { c.sums(&base)? } else { Sums::new() };
        let mut there = remote_files(list);
        let (mut up, mut down) = (Vec::new(), Vec::new());
        let names: std::collections::BTreeSet<&String> = files.keys().chain(there.keys()).chain(s.files.keys()).collect();
        for name in names.into_iter().cloned().collect::<Vec<_>>() {
            let known = s.files.get(&name);
            let l_changed = |l: &Stamp| known.is_none_or(|k| !k.same(l));
            let r_changed = |r: &Entry| known.is_none_or(|k| k.etag != r.etag);
            match (files.get(&name), there.get(&name)) {
                (Some(l), None) if l_changed(l) => up.push(name),
                (Some(l), Some(r)) => {
                    let same = r.size == l.size && (is_raw(&name) || r.mtime_s == l.mtime_ms / 1000);
                    match (l_changed(l), r_changed(r)) {
                        (false, false) => {}
                        _ if same => match self.compare(c, &base, dir, &name, l, r, known, noted.get(&name))? {
                            Same::Yes(k) => {
                                s.files.insert(name, k);
                            }
                            Same::Up => up.push(name),
                            Same::Down(keep) => down.push((name, keep)),
                        },
                        (true, false) => up.push(name),
                        (false, true) => down.push((name, false)),
                        (true, true) if l.mtime_ms / 1000 >= r.mtime_s => up.push(name),
                        (true, true) => down.push((name, true)),
                    }
                }
                // Sound deleted on this device (after transcribing): there as well.
                (None, Some(_)) if known.is_some() && name.starts_with("voice-") => {
                    let r = c.send(c.request("DELETE", &c.file(&format!("{base}/{name}"))), ())?;
                    if r.status() != 404 {
                        check(r, &name)?;
                    }
                    s.files.remove(&name);
                    there.remove(&name);
                }
                (None, Some(r)) if r_changed(r) => down.push((name, false)),
                (None, None) => {
                    s.files.remove(&name);
                }
                _ => {}
            }
        }
        // Last: a folder with a session.json is complete.
        up.sort_by_key(|n| n == "session.json");
        let total = up.iter().map(|n| files[n].size).sum::<u64>() + down.iter().map(|(n, _)| there[n].size).sum::<u64>();
        self.show(j, &m.id, &m.name, total);
        for (name, both) in &down {
            self.step(name, true, epoch)?;
            if *both {
                let _ = fs::copy(dir.join(name), dir.join(format!(".{name}.bak")));
            }
            let stamp = self.download(c, &format!("{base}/{name}"), dir, name, &there[name], noted.get(name), &m.id, epoch)?;
            s.files.insert(name.clone(), stamp);
            self.shared.analysis.forget(&m.id);
            self.remember(ep, &m.id, &s, epoch)?;
        }
        if !up.is_empty() {
            c.make_folder(&base)?;
        }
        // What is there when this is done; written before session.json, which
        // tells others that the folder is complete.
        let mut sums = noted.clone();
        sums.retain(|n, _| there.contains_key(n) || up.contains(n));
        sums.extend(s.files.iter().filter(|(n, k)| !k.sha.is_empty() && there.contains_key(*n)).map(|(n, k)| (n.clone(), k.sha.clone())));
        let mut written = noted;
        for name in &up {
            self.step(name, false, epoch)?;
            let (f, path) = (&files[name], format!("{base}/{name}"));
            let sha = file_sha(&dir.join(name)).map_err(|e| Fail::Local(format!("{name}: {e}")))?;
            sums.insert(name.clone(), sha.clone());
            if name == "session.json" && sums != written {
                c.put_sums(&base, &sums)?;
                written = sums.clone();
            }
            self.upload(c, &dir.join(name), &path, name, f, epoch)?;
            let stored = c.server_sha(&path)?;
            if stored.as_ref().is_some_and(|x| *x != sha) {
                // Noted, so that nobody takes the wrong copy; next time it goes up again.
                c.put_sums(&base, &sums)?;
                return Err(Fail::Damaged(format!("{name} kam nicht richtig in der Nextcloud an und wird noch einmal übertragen.")));
            }
            s.files.insert(name.clone(), Stamp { sha, verified: stored.is_some(), ..f.clone() });
            self.remember(ep, &m.id, &s, epoch)?;
        }
        if sums != written {
            c.put_sums(&base, &sums)?;
        }
        // The etags of what is there now.
        let list = c.list(&c.file(&base), "1")?.unwrap_or_default();
        s.etag = list.first().map(|e| e.etag.clone()).unwrap_or_default();
        for (name, e) in remote_files(list) {
            if let Some(k) = s.files.get_mut(&name).filter(|k| up.contains(&name) && k.size == e.size) {
                k.etag = e.etag;
            }
        }
        s.done = true;
        s.place = Place::Here;
        s.meta = CloudMeta {
            name: m.name.clone(),
            started_ms: m.started_ms,
            ended_ms: m.ended_ms,
            frames: m.frames,
            markers: m.markers,
            bytes: files.values().map(|f| f.size).sum(),
            projects: m.projects.clone(),
        };
        self.remember(ep, &m.id, &s, epoch)?;
        if !up.is_empty() || !down.is_empty() {
            tracing::info!("nextcloud: {} ({}): {} up, {} down", m.id, j.name, up.len(), down.len());
        }
        Ok(())
    }

    /// A file with the same size (and time) on both sides: the same content?
    #[allow(clippy::too_many_arguments)]
    fn compare(&self, c: &Client, base: &str, dir: &Path, name: &str, l: &Stamp, r: &Entry, known: Option<&Stamp>, noted: Option<&String>) -> Res<Same> {
        let sha = match known.filter(|k| k.same(l) && !k.sha.is_empty()) {
            Some(k) => k.sha.clone(),
            None => file_sha(&dir.join(name)).map_err(|e| Fail::Local(format!("{name}: {e}")))?,
        };
        let stored = c.server_sha(&format!("{base}/{name}"))?;
        let here_is_right = noted == Some(&sha);
        Ok(match &stored {
            Some(x) if *x != sha && here_is_right => Same::Up,
            Some(x) if *x != sha && is_raw(name) && noted != Some(x) => {
                return Err(Fail::Damaged(format!("{name} ist hier und in der Nextcloud verschieden. Beide bleiben, wie sie sind.")))
            }
            Some(x) if *x != sha => Same::Down(!is_raw(name)),
            None if noted.is_some() && !here_is_right => Same::Down(!is_raw(name)),
            _ => Same::Yes(Stamp { etag: r.etag.clone(), sha, verified: stored.is_some(), ..l.clone() }),
        })
    }

    /// Fetches a whole measurement. It appears when all of it is there.
    /// `false`: not enough space on this device.
    fn fetch(&self, j: &Job, id: &str, mut s: SyncedSession, sessions: &Path, epoch: u64) -> Res<bool> {
        let (c, ep) = (&j.client, j.ep.as_str());
        let base = format!("{}/{}", j.folder, s.remote);
        let Some(list) = c.list(&c.file(&base), "1")? else { return Err(Fail::Changed) };
        s.etag = list.first().map(|e| e.etag.clone()).unwrap_or_default();
        if !s.bad.is_empty() && s.bad == s.etag {
            return Err(Fail::Damaged(format!("„{}“ ist in der Nextcloud beschädigt und wurde nicht geladen.", s.meta.name)));
        }
        let noted = if list.iter().any(|e| e.name == SUMS) { c.sums(&base)? } else { Sums::new() };
        let there = remote_files(list);
        if !there.contains_key("session.json") {
            return Err(Fail::Changed);
        }
        let tmp = sessions.join(format!("{FETCH}{id}"));
        let total = there.values().map(|e| e.size).sum::<u64>();
        let have = session::dir_size(&tmp);
        if let Some((free, disk)) = crate::storage::disk_space(&self.shared.data_dir) {
            // Room for measuring stays.
            if free < total.saturating_sub(have) + 4 * crate::storage::reserve(disk) {
                return Ok(false);
            }
        }
        fs::create_dir_all(&tmp).map_err(|e| Fail::Local(e.to_string()))?;
        self.show(j, id, &s.meta.name, total);
        s.files.clear();
        for (name, e) in &there {
            self.step(name, true, epoch)?;
            match self.download(c, &format!("{base}/{name}"), &tmp, name, e, noted.get(name), id, epoch) {
                Ok(stamp) => s.files.insert(name.clone(), stamp),
                Err(e) => {
                    if matches!(e, Fail::Damaged(_)) {
                        s.bad = s.etag.clone();
                        self.remember(ep, id, &s, epoch)?;
                    }
                    return Err(e);
                }
            };
        }
        // Files of an earlier attempt that are no longer there.
        for f in fs::read_dir(&tmp).into_iter().flatten().flatten() {
            if !f.file_name().to_str().is_some_and(|n| there.contains_key(n)) {
                let _ = fs::remove_file(f.path());
            }
        }
        if self.cancelled(epoch) {
            return Err(Fail::Cancelled);
        }
        fs::rename(&tmp, sessions.join(id)).map_err(|e| Fail::Local(e.to_string()))?;
        s.place = Place::Here;
        s.done = true;
        s.bad.clear();
        self.remember(ep, id, &s, epoch)?;
        tracing::info!("nextcloud: fetched {id} from {}", j.name);
        Ok(true)
    }

    /// Fetches one file into `dir`; goes on where an earlier attempt stopped.
    /// It only counts with the right content.
    #[allow(clippy::too_many_arguments)]
    fn download(&self, c: &Client, from: &str, dir: &Path, name: &str, e: &Entry, noted: Option<&String>, id: &str, epoch: u64) -> Res<Stamp> {
        let local = |x: io::Error| Fail::Local(format!("{name}: {x}"));
        let target = dir.join(name);
        let in_fetch = dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(FETCH));
        let stamp = |p: &Path, sha: String, verified: bool| -> Res<Stamp> {
            let m = fs::metadata(p).map_err(local)?;
            Ok(Stamp { size: m.len(), mtime_ms: mtime_ms(&m), etag: e.etag.clone(), sha, verified })
        };
        let right = match noted {
            Some(s) => Some(s.clone()),
            None => c.server_sha(from)?,
        };
        // Done in an earlier attempt (session.json gets another size, below).
        if in_fetch && name != "session.json" && fs::metadata(&target).is_ok_and(|m| m.len() == e.size && mtime_ms(&m) / 1000 == e.mtime_s) {
            let sha = file_sha(&target).map_err(local)?;
            if right.as_ref().is_none_or(|r| *r == sha) {
                self.add(e.size);
                return stamp(&target, sha, right.is_some());
            }
        }
        // The etag in the name: never goes on with another version.
        let part = dir.join(format!(".{name}.{}.part", archive::hash(&[e.etag.as_bytes()])));
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&part).map_err(local)?;
        let mut first: Option<String> = None;
        let (sha, verified) = loop {
            self.receive(c, from, &mut f, name, e.size, epoch)?;
            let sha = file_sha(&part).map_err(local)?;
            if right.as_ref().is_none_or(|r| *r == sha) {
                break (sha, right.is_some());
            }
            // Twice the same from the server: edited there, or its checksum is
            // not noted yet. The raw recording is never edited.
            if first.as_ref() == Some(&sha) && !is_raw(name) {
                break (sha, true);
            }
            f.set_len(0).map_err(local)?;
            if first.replace(sha).is_some() {
                drop(f);
                let _ = fs::remove_file(&part);
                return Err(Fail::Damaged(format!("{name} ist in der Nextcloud beschädigt und wurde nicht übernommen.")));
            }
        };
        if name == "session.json" {
            // Its id is the folder's name on this device.
            let text = fs::read(&part).map_err(local)?;
            let mut v: Value = serde_json::from_slice(&text).map_err(|x| Fail::Local(format!("session.json: {x}")))?;
            if v["id"] != id {
                v["id"] = id.into();
                f.set_len(0).map_err(local)?;
                f.write_all(&serde_json::to_vec_pretty(&v).unwrap_or_default()).map_err(local)?;
            }
        }
        // Some file systems do not take a time: then it counts by its own.
        let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(e.mtime_s));
        f.sync_all().map_err(local)?;
        drop(f);
        fs::rename(&part, &target).map_err(local)?;
        stamp(&target, sha, verified)
    }

    /// Appends what is still missing of a file.
    fn receive(&self, c: &Client, from: &str, f: &mut File, name: &str, size: u64, epoch: u64) -> Res<()> {
        let local = |x: io::Error| Fail::Local(format!("{name}: {x}"));
        let mut at = f.metadata().map_err(local)?.len();
        if at > size {
            f.set_len(0).map_err(local)?;
            at = 0;
        }
        self.add(at);
        let mut buf = vec![0u8; 128 << 10];
        while at < size {
            let (partial, mut body) = c.get(from, at, size)?;
            if !partial && at > 0 {
                f.set_len(0).map_err(local)?;
                at = 0;
            }
            let before = at;
            loop {
                if self.cancelled(epoch) {
                    return Err(Fail::Cancelled);
                }
                let n = body.read(&mut buf).map_err(|x| Fail::Net(x.to_string()))?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n]).map_err(local)?;
                at += n as u64;
                self.add(n as u64);
            }
            if at > size {
                f.set_len(0).map_err(local)?;
                return Err(Fail::Changed);
            }
            if at == before {
                return Err(Fail::Net("Übertragung abgebrochen".into()));
            }
        }
        Ok(())
    }

    /// Removes what is left of downloads nobody wants any more.
    fn clean_up(&self, sessions: &Path, wanted: &BTreeSet<String>) {
        for e in fs::read_dir(sessions).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.strip_prefix(FETCH).is_some_and(|id| !wanted.contains(id)) {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }

    /// Folder name for a measurement there. Another measurement with the same
    /// name (from another device) is left alone.
    fn find_place(&self, c: &Client, folder: &str, m: &session::SessionMeta) -> Res<String> {
        for n in 1.. {
            let name = if n == 1 { m.id.clone() } else { format!("{}-{n}", m.id) };
            let path = format!("{folder}/{name}");
            if c.stat(&path)?.is_none() {
                return Ok(name);
            }
            match self.read_meta(c, &path)? {
                // Begun before, or the same measurement.
                None => return Ok(name),
                Some(o) if o.started_ms == m.started_ms => return Ok(name),
                _ => {}
            }
        }
        unreachable!()
    }

    /// Deletes a measurement on this device, after making sure that all of it
    /// is in every endpoint it belongs in.
    fn evict(&self, id: &str) -> Res<()> {
        let dir = session::session_dir(&self.shared.data_dir, id).ok_or_else(|| Fail::Input("Messung nicht gefunden".into()))?;
        if recording_id(&self.shared).as_deref() == Some(id) {
            return Err(Fail::Input("Die Messung läuft noch.".into()));
        }
        let meta = session::read_meta(&dir).map_err(|e| Fail::Local(e.to_string()))?;
        let not_yet = || Fail::Input("Die letzten Änderungen dieser Messung sind noch nicht in der Nextcloud. Bitte warten, bis der Abgleich fertig ist.".into());
        let jobs: Vec<(Job, Option<SyncedSession>)> = {
            let i = self.inner.lock().unwrap();
            let s = &i.settings;
            let eps = s.wants(&i.synced, id, &meta.projects);
            if eps.is_empty() {
                return Err(Fail::Input("Diese Messung gehört zu keinem Speicherort in der Nextcloud.".into()));
            }
            eps.iter().map(|ep| {
                let job = s.endpoint(ep).and_then(|e| Self::job_for(s, e)).ok_or_else(not_yet)?;
                Ok((job, i.synced.get(ep).and_then(|x| x.sessions.get(id)).cloned()))
            }).collect::<Res<_>>()?
        };
        let local = local_files(&dir).map_err(|e| Fail::Local(e.to_string()))?;
        for (j, s) in &jobs {
            let c = &j.client;
            let Some(s) = s.as_ref().filter(|s| s.done && !s.gone) else { return Err(not_yet()) };
            let there = remote_files(c.list(&c.file(&format!("{}/{}", j.folder, s.remote)), "1")?.ok_or_else(not_yet)?);
            for (name, f) in &local {
                let uploaded = s.files.get(name).is_some_and(|k| k.same(f) && there.get(name).is_some_and(|r| r.etag == k.etag));
                if !uploaded {
                    return Err(not_yet());
                }
                // The last chance to notice: is what lies there really this file?
                let k = &s.files[name];
                if !k.verified {
                    let path = format!("{}/{}/{name}", j.folder, s.remote);
                    let sha = match c.server_sha(&path)? {
                        Some(x) => x,
                        None => c.fetched_sha(&path, there[name].size)?,
                    };
                    if sha != k.sha {
                        return Err(Fail::Damaged(format!("{name} ist in „{}“ nicht dieselbe Datei. Die Messung bleibt auf diesem Gerät.", j.name)));
                    }
                }
            }
        }
        self.shared.analysis.forget(id);
        fs::remove_dir_all(&dir).map_err(|e| Fail::Local(e.to_string()))?;
        let mut i = self.inner.lock().unwrap();
        for x in i.synced.values_mut() {
            if let Some(s) = x.sessions.get_mut(id) {
                s.place = Place::Away;
            }
        }
        i.here_at = None;
        self.save_synced(&i.synced);
        tracing::info!("nextcloud: {id} now only in the cloud");
        Ok(())
    }

    // --- progress -----------------------------------------------------------------

    fn show(&self, j: &Job, id: &str, session: &str, total: u64) {
        self.inner.lock().unwrap().current = Some(Current { id: id.into(), endpoint: j.name.clone(), session: session.into(), file: String::new(), down: false, done: 0, total });
    }

    fn step(&self, file: &str, down: bool, epoch: u64) -> Res<()> {
        if self.cancelled(epoch) {
            return Err(Fail::Cancelled);
        }
        if let Some(c) = &mut self.inner.lock().unwrap().current {
            c.file = file.into();
            c.down = down;
        }
        Ok(())
    }

    fn add(&self, bytes: u64) {
        if let Some(c) = &mut self.inner.lock().unwrap().current {
            c.done = (c.done + bytes).min(c.total);
        }
    }

    fn remember(&self, ep: &str, id: &str, s: &SyncedSession, epoch: u64) -> Res<()> {
        let mut i = self.inner.lock().unwrap();
        // Another account or folder by now.
        if self.epoch.load(Ordering::Relaxed) != epoch {
            return Err(Fail::Cancelled);
        }
        i.synced.entry(ep.to_string()).or_default().sessions.insert(id.to_string(), s.clone());
        i.here_at = None;
        self.save_synced(&i.synced);
        Ok(())
    }

    /// Without this file everything is compared again, nothing is lost.
    fn save_synced(&self, s: &BTreeMap<String, Synced>) {
        #[derive(Serialize)]
        struct Out<'a> {
            endpoints: &'a BTreeMap<String, Synced>,
        }
        let data = serde_json::to_vec(&Out { endpoints: s }).unwrap_or_default();
        if let Err(e) = write_private(&self.dir.join("nextcloud-sync.json"), &data) {
            tracing::warn!("nextcloud-sync.json: {e}");
        }
    }

    fn upload(&self, c: &Client, path: &Path, to: &str, name: &str, f: &Stamp, epoch: u64) -> Res<()> {
        let local = |e: io::Error| Fail::Local(format!("{name}: {e}"));
        let file = File::open(path).map_err(local)?;
        let piece = |at: u64, len: u64| -> Res<Piece> {
            let mut file = file.try_clone().map_err(local)?;
            file.seek(SeekFrom::Start(at)).map_err(local)?;
            Ok(Piece { cloud: self, file: file.take(len), epoch, short: false })
        };
        // Sends one piece; what went wrong on this side is told apart.
        let put = |b: http::request::Builder, at: u64, len: u64| -> Res<()> {
            let mut p = piece(at, len)?;
            let r = c.send(b.header("Content-Length", len.to_string()), ureq::SendBody::from_reader(&mut p));
            if p.short {
                return Err(Fail::Changed);
            }
            if self.cancelled(epoch) && r.is_err() {
                return Err(Fail::Cancelled);
            }
            check(r?, &name).map(|_| ())
        };
        let unchanged = || fs::metadata(path).is_ok_and(|m| (m.len(), mtime_ms(&m)) == (f.size, f.mtime_ms));
        let url = c.file(to);
        let mtime = (f.mtime_ms / 1000).to_string();

        if f.size <= self.chunk {
            put(c.request("PUT", &url).header("X-OC-Mtime", &mtime), 0, f.size)?;
            return if unchanged() { Ok(()) } else { Err(Fail::Changed) };
        }

        // The same file gets the same upload folder: an interrupted upload goes on.
        let chunk = self.chunk.max(f.size.div_ceil(MAX_CHUNKS));
        let id = format!("isotherm-{}", archive::hash(&[to.as_bytes(), &f.size.to_le_bytes(), &f.mtime_ms.to_le_bytes(), &chunk.to_le_bytes()]));
        let dir = c.upload_dir(&id);
        let total = f.size.to_string();
        let have: HashMap<String, u64> = match c.list(&dir, "1")? {
            Some(l) => l.into_iter().filter(|e| !e.folder).map(|e| (e.name, e.size)).collect(),
            None => {
                check(c.send(c.request("MKCOL", &dir).header("Destination", &url), ())?, &name)?;
                HashMap::new()
            }
        };
        for n in 0..f.size.div_ceil(chunk) {
            let (at, nr) = (n * chunk, format!("{:05}", n + 1));
            let len = chunk.min(f.size - at);
            if have.get(&nr) == Some(&len) {
                self.add(len);
                continue;
            }
            put(c.request("PUT", &format!("{dir}/{nr}")).header("Destination", &url).header("OC-Total-Length", &total), at, len)?;
        }
        if !unchanged() {
            let _ = c.send(c.request("DELETE", &dir), ());
            return Err(Fail::Changed);
        }
        let b = c.request("MOVE", &format!("{dir}/.file")).header("Destination", &url).header("OC-Total-Length", &total).header("X-OC-Mtime", &mtime);
        let r = c.send(b, ()).and_then(|r| check(r, &name).map(|_| ()));
        match r {
            // Putting gigabytes together takes a while; a proxy may have given
            // up waiting although the server goes on.
            Err(e @ (Fail::Net(_) | Fail::Http(500.., _))) => {
                for _ in 0..30 {
                    if c.stat(to).ok().flatten().is_some_and(|s| s.size == f.size && s.mtime_s == f.mtime_ms / 1000) {
                        return Ok(());
                    }
                    if self.cancelled(epoch) {
                        return Err(Fail::Cancelled);
                    }
                    std::thread::sleep(Duration::from_secs(if cfg!(test) { 0 } else { 10 }));
                }
                Err(e)
            }
            r => r,
        }
    }
}

/// Part of a file on its way: counts, and stops when it should.
struct Piece<'a> {
    cloud: &'a Cloud,
    file: io::Take<File>,
    epoch: u64,
    /// The file ended early.
    short: bool,
}

impl Read for Piece<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cloud.cancelled(self.epoch) {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.file.read(buf)?;
        if n == 0 && self.file.limit() > 0 && !buf.is_empty() {
            self.short = true;
            return Err(io::Error::other("file became shorter"));
        }
        self.cloud.add(n as u64);
        Ok(n)
    }
}

fn mtime_ms(m: &fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)
}

fn local_files(dir: &Path) -> io::Result<BTreeMap<String, Stamp>> {
    let files = archive::files(dir)?.into_iter();
    Ok(files.filter_map(|n| fs::metadata(dir.join(&n)).ok().map(|m| (n, Stamp { size: m.len(), mtime_ms: mtime_ms(&m), ..Default::default() }))).collect())
}

/// Files of a measurement's folder there, without what does not belong to it.
fn remote_files(list: Vec<Entry>) -> BTreeMap<String, Entry> {
    let ok = |e: &Entry| !e.folder && session::plain_name(&e.name) && !e.name.ends_with(".tmp") && e.name != "index.bin" && e.name != SUMS;
    list.into_iter().filter(ok).map(|e| (e.name.clone(), e)).collect()
}

// --- HTTP API -----------------------------------------------------------------------

type Api = Arc<Cloud>;

/// For the device itself only, see `remote.rs`.
pub fn routes(cloud: Arc<Cloud>) -> Router {
    Router::new()
        // Reads the measurements' projects now and then: not on the async threads.
        .route("/api/nextcloud", get(|State(c): State<Api>| ask(c, |c| Ok(c.info()))))
        .route("/api/nextcloud/login", post(login))
        .route("/api/nextcloud/cancel", post(cancel))
        .route("/api/nextcloud/link", post(link))
        .route("/api/nextcloud/settings", post(settings))
        .route("/api/nextcloud/folders", get(folders).post(new_folder))
        .route("/api/nextcloud/hosts/remove", post(remove_host))
        .route("/api/nextcloud/endpoints", post(save_endpoint))
        .route("/api/nextcloud/endpoints/remove", post(remove_endpoint))
        .route("/api/nextcloud/endpoints/default", post(set_default))
        .route("/api/nextcloud/projects", post(save_project))
        .route("/api/nextcloud/projects/remove", post(remove_project))
        .route("/api/nextcloud/sync", post(sync))
        .route("/api/nextcloud/fetch", post(fetch))
        .route("/api/nextcloud/evict", post(evict))
        .layer(middleware::from_fn(own_page))
        .with_state(cloud)
}

/// No other web site may use this through the user's browser.
async fn own_page(req: Request, next: Next) -> Response {
    if !crate::remote::same_origin(req.headers()) {
        return err(StatusCode::FORBIDDEN, "foreign origin");
    }
    next.run(req).await
}

/// Runs something that talks to the server; answers with `f`'s JSON.
async fn ask(c: Api, f: impl FnOnce(&Api) -> Res<Value> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(move || f(&c)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(if matches!(e, Fail::Input(_)) { StatusCode::BAD_REQUEST } else { StatusCode::BAD_GATEWAY }, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct LoginReq {
    server: String,
}

async fn login(State(c): State<Api>, Json(q): Json<LoginReq>) -> Response {
    ask(c, move |c| c.begin_login(&q.server).map(|l| json!({ "url": l.url }))).await
}

async fn cancel(State(c): State<Api>) -> Response {
    c.logins.fetch_add(1, Ordering::Relaxed);
    {
        let mut i = c.inner.lock().unwrap();
        i.login = None;
        i.login_error = None;
    }
    ask(c, |c| Ok(c.info())).await
}

#[derive(Deserialize)]
struct LinkReq {
    code: String,
}

async fn link(State(c): State<Api>, Json(q): Json<LinkReq>) -> Response {
    ask(c, move |c| {
        c.link(parse_code(&q.code)?)?;
        c.logins.fetch_add(1, Ordering::Relaxed);
        Ok(c.info())
    })
    .await
}

#[derive(Deserialize)]
struct SettingsReq {
    auto: Option<bool>,
    wifi_only: Option<bool>,
    download: Option<bool>,
}

async fn settings(State(c): State<Api>, Json(q): Json<SettingsReq>) -> Response {
    ask(c, move |c| {
        c.change(|s, i| {
            s.auto = q.auto.unwrap_or(s.auto);
            s.wifi_only = q.wifi_only.unwrap_or(s.wifi_only);
            s.download = q.download.unwrap_or(s.download);
            i.errors.clear();
            i.no_space.clear();
            if q.download == Some(false) {
                // Also what was found already and is not here yet.
                for x in i.synced.values_mut() {
                    for s in x.sessions.values_mut().filter(|s| s.place == Place::Wanted) {
                        s.place = Place::Away;
                    }
                }
            }
            Ok(())
        })?;
        Ok(c.info())
    })
    .await
}

#[derive(Deserialize)]
struct FolderReq {
    host: String,
    #[serde(default)]
    path: String,
}

async fn folders(State(c): State<Api>, Query(q): Query<FolderReq>) -> Response {
    ask(c, move |c| list_folders(&c.client(&q.host)?, &folder_path(&q.path)?)).await
}

async fn new_folder(State(c): State<Api>, Json(q): Json<FolderReq>) -> Response {
    ask(c, move |c| {
        let (client, path) = (c.client(&q.host)?, folder_path(&q.path)?);
        client.make_folder(&path)?;
        list_folders(&client, &path)
    })
    .await
}

fn list_folders(c: &Client, path: &str) -> Res<Value> {
    let list = c.list(&c.file(path), "1")?.ok_or_else(|| Fail::Input("Diesen Ordner gibt es nicht (mehr).".into()))?;
    // The first entry is the folder itself.
    let mut names: Vec<String> = list.into_iter().skip(1).filter(|e| e.folder && !e.name.starts_with('.')).map(|e| e.name).collect();
    names.sort_by_key(|n| n.to_lowercase());
    Ok(json!({ "path": path, "folders": names }))
}

#[derive(Deserialize)]
struct EndpointReq {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    host: String,
    folder: String,
}

async fn save_endpoint(State(c): State<Api>, Json(q): Json<EndpointReq>) -> Response {
    ask(c, move |c| {
        let id = c.save_endpoint(&q.id, &q.name, &q.host, &q.folder)?;
        Ok(json!({ "id": id, "state": c.info() }))
    })
    .await
}

#[derive(Deserialize)]
struct ProjectReq {
    #[serde(default)]
    id: String,
    name: String,
    endpoint: String,
}

async fn save_project(State(c): State<Api>, Json(q): Json<ProjectReq>) -> Response {
    ask(c, move |c| {
        let id = c.save_project(&q.id, &q.name, &q.endpoint)?;
        Ok(json!({ "id": id, "state": c.info() }))
    })
    .await
}

#[derive(Deserialize)]
struct IdReq {
    id: String,
}

async fn remove_host(State(c): State<Api>, Json(q): Json<IdReq>) -> Response {
    ask(c, move |c| c.remove_host(&q.id).map(|_| c.info())).await
}

async fn remove_endpoint(State(c): State<Api>, Json(q): Json<IdReq>) -> Response {
    ask(c, move |c| c.remove_endpoint(&q.id).map(|_| c.info())).await
}

async fn set_default(State(c): State<Api>, Json(q): Json<IdReq>) -> Response {
    ask(c, move |c| c.set_default(&q.id).map(|_| c.info())).await
}

async fn remove_project(State(c): State<Api>, Json(q): Json<IdReq>) -> Response {
    ask(c, move |c| c.remove_project(&q.id).map(|_| c.info())).await
}

#[derive(Deserialize)]
struct SyncReq {
    /// Compare everything again, also what counts as uploaded.
    #[serde(default)]
    full: bool,
}

async fn sync(State(c): State<Api>, Json(q): Json<SyncReq>) -> Response {
    {
        let mut i = c.inner.lock().unwrap();
        i.now = true;
        i.errors.clear();
        i.here_at = None;
        if q.full {
            // Where measurements are to be stays as the user decided.
            for x in i.synced.values_mut() {
                x.etag.clear();
                for s in x.sessions.values_mut() {
                    s.files.clear();
                    s.etag.clear();
                    s.done &= s.place != Place::Here;
                    s.gone = false;
                    s.bad.clear();
                }
            }
            c.save_synced(&i.synced);
        }
    }
    c.looked.lock().unwrap().clear();
    c.poke();
    ask(c, |c| Ok(c.info())).await
}

/// Brings a measurement from the cloud to this device, from the first
/// endpoint that has it (the default one first).
async fn fetch(State(c): State<Api>, Json(q): Json<IdReq>) -> Response {
    {
        let mut guard = c.inner.lock().unwrap();
        let i = &mut *guard;
        let mut order: Vec<String> = i.settings.default.iter().cloned().collect();
        order.extend(i.settings.endpoints.iter().map(|e| e.id.clone()));
        let ok = |s: &SyncedSession| s.place != Place::Here && s.done && !s.gone;
        let found = order.into_iter().find(|ep| i.synced.get(ep).and_then(|x| x.sessions.get(&q.id)).is_some_and(ok));
        let Some(s) = found.and_then(|ep| i.synced.get_mut(&ep)?.sessions.get_mut(&q.id)) else {
            return err(StatusCode::NOT_FOUND, "Messung nicht gefunden");
        };
        s.place = Place::Wanted;
        s.bad.clear();
        i.now = true;
        i.errors.clear();
        c.save_synced(&i.synced);
    }
    c.poke();
    ask(c, |c| Ok(c.info())).await
}

/// Deletes a measurement here that is safely in the cloud.
async fn evict(State(c): State<Api>, Json(q): Json<IdReq>) -> Response {
    ask(c, move |c| c.evict(&q.id).map(|_| c.info())).await
}

#[cfg(test)]
#[path = "nextcloud_tests.rs"]
mod tests;
