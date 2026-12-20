//! Against a small imitation of a Nextcloud: WebDAV with chunked upload, the
//! login flow and the account API, as far as this client uses them.

use super::*;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, Uri};

const PW: &str = "app-pw";

#[derive(Default)]
struct Fake {
    /// Path below files/ → content (`None`: folder), time and version.
    files: BTreeMap<String, (Option<Vec<u8>>, u64, u64)>,
    version: u64,
    /// The next download with this in its path breaks off half way.
    cut: Option<&'static str>,
    /// Upload folder → chunks.
    uploads: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    log: Vec<String>,
    /// Allows the login in the browser after this many questions.
    polls: u32,
    revoked: bool,
    /// Fail with this status: method, part of the path, how often.
    fail: Option<(&'static str, &'static str, u16, u32)>,
    /// MOVE does its work but answers with a timeout of the proxy.
    slow_move: bool,
    /// Too old to compute checksums.
    no_sha: bool,
    /// Stores / sends these files with a wrong byte: part of the path, how often.
    bad_store: Option<(&'static str, u32)>,
    bad_send: Option<(&'static str, u32)>,
}

/// A copy with one wrong byte, if it is its turn.
fn spoil(rule: &mut Option<(&'static str, u32)>, path: &str, mut b: Vec<u8>) -> Vec<u8> {
    if let Some((part, n)) = rule.as_mut().filter(|(p, n)| *n > 0 && path.ends_with(*p)) {
        let _ = part;
        *n -= 1;
        b[0] ^= 1;
    }
    b
}

type F = Arc<Mutex<Fake>>;

impl Fake {
    fn put(&mut self, path: String, content: Option<Vec<u8>>, mtime: u64) {
        self.version += 1;
        self.files.insert(path, (content, mtime, self.version));
    }
    /// As in a Nextcloud: a folder's etag changes with anything below it.
    fn etag(&self, path: &str) -> String {
        let below = format!("{path}/");
        let all = self.files.iter().filter(|(k, _)| path.is_empty() || *k == path || k.starts_with(&below));
        let (n, v) = all.fold((0, 0), |(n, v), (_, f)| (n + 1, v.max(f.2)));
        format!("{n}-{v}")
    }
}

/// The kind of network is the same for the whole process.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn multistatus(items: Vec<(String, Option<u64>, u64, String)>) -> Response {
    let mut x = String::from(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">"#);
    for (href, size, t, etag) in items {
        let t = chrono::DateTime::from_timestamp(t as i64, 0).unwrap().format("%a, %d %b %Y %H:%M:%S GMT");
        let kind = match size {
            Some(n) => format!("<d:resourcetype/><d:getcontentlength>{n}</d:getcontentlength>"),
            None => "<d:resourcetype><d:collection/></d:resourcetype>".into(),
        };
        x += &format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop>{kind}<d:getlastmodified>{t}</d:getlastmodified><d:getetag>&quot;{etag}&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
    }
    (StatusCode::MULTI_STATUS, x + "</d:multistatus>").into_response()
}

async fn serve(State(f): State<F>, method: Method, uri: Uri, h: HeaderMap, body: Bytes) -> Response {
    let mut f = f.lock().unwrap();
    let path = uri.path().to_string();
    let head = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let code = |c: u16| StatusCode::from_u16(c).unwrap().into_response();
    f.log.push(format!("{method} {path}"));
    assert!(head("user-agent").starts_with("Isotherm/"));
    let base = format!("http://{}", head("host"));
    if path.ends_with("/index.php/login/v2") {
        return Json(json!({ "login": format!("{base}/login/v2/flow/x"), "poll": { "token": "tok", "endpoint": format!("{base}/login/v2/poll") } })).into_response();
    }
    if path.ends_with("/login/v2/poll") {
        assert_eq!(body, "token=tok");
        if f.polls > 0 {
            f.polls -= 1;
            return code(404);
        }
        return Json(json!({ "server": base, "loginName": "anna@example.org", "appPassword": PW })).into_response();
    }
    let auth = |pw: &str| format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("anna@example.org:{pw}")));
    if path.ends_with("getapppassword-onetime") && head("authorization") == auth("once") {
        return Json(json!({ "ocs": { "data": { "apppassword": PW } } })).into_response();
    }
    if f.revoked || head("authorization") != auth(PW) {
        return code(401);
    }
    if path.ends_with("/cloud/user") {
        return Json(json!({ "ocs": { "data": { "id": "anna k" } } })).into_response();
    }
    if path.ends_with("/core/apppassword") {
        f.revoked = true;
        return Json(json!({ "ocs": { "data": [] } })).into_response();
    }
    if let Some((m, part, status, n)) = &mut f.fail {
        if *n > 0 && method.as_str() == *m && path.contains(*part) {
            *n -= 1;
            return code(*status);
        }
    }
    let now = now_ms() / 1000;
    let mtime = head("x-oc-mtime").parse().unwrap_or(now);
    let parent = |p: &str| p.rsplit_once('/').map_or(String::new(), |x| x.0.to_string());
    if let Some(rest) = path.strip_prefix("/remote.php/dav/files/anna%20k") {
        let p = dec(rest.trim_matches('/'));
        let is_folder = |f: &Fake, p: &str| p.is_empty() || matches!(f.files.get(p), Some((None, ..)));
        return match method.as_str() {
            "MKCOL" if f.files.contains_key(&p) => code(405),
            "MKCOL" if !is_folder(&f, &parent(&p)) => code(409),
            "MKCOL" => {
                f.put(p, None, now);
                code(201)
            }
            "PUT" => {
                assert_eq!(head("content-length"), body.len().to_string(), "no chunked transfer encoding");
                if !is_folder(&f, &parent(&p)) {
                    return code(409);
                }
                let b = spoil(&mut f.bad_store, &p, body.to_vec());
                f.put(p, Some(b), mtime);
                code(201)
            }
            "PATCH" if f.no_sha => code(501),
            "PATCH" => {
                assert_eq!(head("x-recalculate-hash"), "sha256");
                let Some(b) = f.files.get(&p).and_then(|x| x.0.clone()) else { return code(404) };
                let mut sum = Sha::new(&SHA256);
                sum.update(&b);
                (StatusCode::NO_CONTENT, [("OC-Checksum", format!("SHA256:{}", hex(sum)))]).into_response()
            }
            "GET" => {
                let Some(b) = f.files.get(&p).and_then(|x| x.0.clone()) else { return code(404) };
                let range = head("range");
                let range = range.strip_prefix("bytes=").and_then(|r| r.split_once('-')).map(|(a, e)| (a.parse::<usize>().unwrap(), e.parse::<usize>().unwrap()));
                let b = range.map_or(b.clone(), |(a, e)| b[a..=e].to_vec());
                let b = spoil(&mut f.bad_send, &p, b);
                let status = if range.is_some() { 206 } else { 200 };
                if f.cut.take_if(|c| p.contains(*c)).is_some() {
                    let half = b[..b.len() / 2].to_vec();
                    let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Vec<u8>>>(2);
                    tokio::spawn(async move {
                        let _ = tx.send(Ok(half)).await;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        let _ = tx.send(Err(io::Error::other("broken"))).await;
                    });
                    let body = axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
                    return Response::builder().header("content-length", b.len()).body(body).unwrap();
                }
                (StatusCode::from_u16(status).unwrap(), b).into_response()
            }
            "DELETE" => {
                f.version += 1;
                let below = format!("{p}/");
                f.files.retain(|k, _| *k != p && !k.starts_with(&below));
                code(204)
            }
            "PROPFIND" => {
                let item = |p: &str, e: &(Option<Vec<u8>>, u64, u64)| {
                    let href: String = p.split('/').map(|s| format!("/{}", enc(s))).collect();
                    (format!("/remote.php/dav/files/anna%20k{href}"), e.0.as_ref().map(|b| b.len() as u64), e.1, f.etag(p))
                };
                let me = if p.is_empty() { (None, now, 0) } else if let Some(e) = f.files.get(&p) { e.clone() } else { return code(404) };
                let mut v = vec![item(&p, &me)];
                if head("depth") == "1" {
                    v.extend(f.files.iter().filter(|(k, _)| parent(k) == p).map(|(k, e)| item(k, e)));
                }
                multistatus(v)
            }
            _ => code(405),
        };
    }
    let rest = path.strip_prefix("/remote.php/dav/uploads/anna%20k/").expect("known path");
    let (id, name) = rest.split_once('/').unwrap_or((rest, ""));
    let dest = head("destination").split_once("/remote.php/dav/files/anna%20k/").map(|x| dec(x.1));
    match method.as_str() {
        "PROPFIND" => match f.uploads.get(id) {
            Some(u) => multistatus(std::iter::once((path.clone(), None, now, "x".into())).chain(u.iter().map(|(k, b)| (format!("{path}/{k}"), Some(b.len() as u64), now, k.clone()))).collect()),
            None => code(404),
        },
        "MKCOL" => {
            assert!(dest.is_some());
            f.uploads.insert(id.into(), BTreeMap::new());
            code(201)
        }
        "PUT" => {
            assert!(dest.is_some() && (1..=10000).contains(&name.parse::<u32>().unwrap()));
            assert_eq!(head("content-length"), body.len().to_string());
            f.uploads.get_mut(id).unwrap().insert(name.into(), body.to_vec());
            code(201)
        }
        "MOVE" => {
            assert_eq!(name, ".file");
            let all = f.uploads.remove(id).unwrap().into_values().collect::<Vec<_>>().concat();
            assert_eq!(head("oc-total-length"), all.len().to_string());
            let dest = dest.unwrap();
            let all = spoil(&mut f.bad_store, &dest, all);
            f.put(dest, Some(all), mtime);
            code(if f.slow_move { 504 } else { 201 })
        }
        "DELETE" => {
            f.uploads.remove(id);
            code(204)
        }
        _ => code(405),
    }
}

struct Setup {
    fake: F,
    cloud: Arc<Cloud>,
    data: PathBuf,
    url: String,
    _one: Option<std::sync::MutexGuard<'static, ()>>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.data);
    }
}

fn setup(tag: &str) -> Setup {
    let one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    *METERED.lock().unwrap() = None;
    let data = std::env::temp_dir().join(format!("isotherm-nc-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&data);
    fs::create_dir_all(session::sessions_dir(&data)).unwrap();
    let (fake, url) = fake_server();
    let cloud = Arc::new(Cloud::new(Shared::new(data.clone()), data.clone(), 1000));
    Setup { fake, cloud, data, url, _one: Some(one) }
}

/// Another imitated Nextcloud.
fn fake_server() -> (F, String) {
    let fake: F = Arc::default();
    let app = Router::new().fallback(serve).layer(axum::extract::DefaultBodyLimit::disable()).with_state(fake.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            axum::serve(l, app).await.unwrap();
        })
    });
    (fake, format!("http://{}", rx.recv().unwrap()))
}

impl Setup {
    fn link(&self) {
        let host = self.cloud.link(parse_code(&format!("nc://login/user:anna@example.org&password:{PW}&server:{}", self.url)).unwrap()).unwrap();
        self.cloud.save_endpoint("", "", &host, "Messungen/Haus ä").unwrap();
        self.log();
    }
    /// The first account.
    fn client(&self) -> Client {
        let host = self.cloud.inner.lock().unwrap().settings.hosts[0].id.clone();
        self.cloud.client(&host).unwrap()
    }
    /// What is known of a measurement in the first endpoint.
    fn known(&self, id: &str, f: impl FnOnce(&mut SyncedSession)) {
        let mut i = self.cloud.inner.lock().unwrap();
        f(i.synced.values_mut().next().unwrap().sessions.get_mut(id).unwrap());
    }
    /// Another device with the same folder.
    fn second(&self, tag: &str) -> Setup {
        let data = std::env::temp_dir().join(format!("isotherm-nc-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(session::sessions_dir(&data)).unwrap();
        let cloud = Arc::new(Cloud::new(Shared::new(data.clone()), data.clone(), 1000));
        let s = Setup { fake: self.fake.clone(), cloud, data, url: self.url.clone(), _one: None };
        s.link();
        s
    }
    fn dir(&self, id: &str) -> PathBuf {
        session::sessions_dir(&self.data).join(id)
    }
    fn list(&self) -> Vec<String> {
        session::list(&self.data).into_iter().map(|m| m.id).collect()
    }
    /// Writes a file with a time `s` seconds from now, as if edited then.
    fn edit(&self, id: &str, name: &str, text: &str, s: i64) {
        fs::write(self.dir(id).join(name), text).unwrap();
        let t = UNIX_EPOCH + Duration::from_secs((now_ms() as i64 / 1000 + s) as u64);
        File::options().append(true).open(self.dir(id).join(name)).unwrap().set_modified(t).unwrap();
    }
    fn text(&self, id: &str, name: &str) -> String {
        fs::read_to_string(self.dir(id).join(name)).unwrap_or_default()
    }
    fn session(&self, id: &str, started: u64, frames: usize) -> PathBuf {
        let d = session::sessions_dir(&self.data).join(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("session.json"), format!(r#"{{"format":"isotherm-session/1","id":"{id}","name":"Küche","started":"x","started_ms":{started},"ended":null,"ended_ms":null,"camera":{{}},"width":256,"height":192,"raw_to_celsius":"","record_every":1,"frames":0,"bytes":0,"dropped":0,"markers":0,"flatfields":[]}}"#)).unwrap();
        fs::write(d.join("frames.isr"), (0..frames).map(|i| (i * 7) as u8).collect::<Vec<_>>()).unwrap();
        fs::write(d.join("index.bin"), "cache").unwrap();
        fs::write(d.join("leer.txt"), "").unwrap();
        d
    }
    /// Compares every endpoint; the first error.
    fn pass(&self) -> Res<()> {
        let jobs = self.cloud.jobs();
        assert!(!jobs.is_empty(), "ready");
        let mut res = Ok(());
        for j in jobs {
            let r = self.cloud.pass(&j, self.cloud.epoch.load(Ordering::Relaxed));
            if res.is_ok() {
                res = r;
            }
        }
        res
    }
    fn there(&self, path: &str) -> Option<Vec<u8>> {
        self.fake.lock().unwrap().files.get(&format!("Messungen/Haus ä/{path}")).and_then(|f| f.0.clone())
    }
    fn log(&self) -> Vec<String> {
        std::mem::take(&mut self.fake.lock().unwrap().log)
    }
    fn puts(&self) -> usize {
        self.log().iter().filter(|l| l.starts_with("PUT")).count()
    }
    fn complete(&self, id: &str) {
        let d = session::sessions_dir(&self.data).join(id);
        for n in archive::files(&d).unwrap() {
            assert!(self.there(&format!("{id}/{n}")) == Some(fs::read(d.join(&n)).unwrap()), "{n}");
        }
    }
}

#[test]
fn uploads_once_and_then_only_changes() {
    let s = setup("basic");
    s.link();
    let d = s.session("2026-01-01_120000", 1, 4321);
    s.pass().unwrap();
    s.complete("2026-01-01_120000");
    assert!(s.there("2026-01-01_120000/index.bin").is_none());
    assert_eq!(s.cloud.info()["synced"], json!(["2026-01-01_120000"]));
    assert_eq!(s.puts(), 5 + 3, "five chunks, two small files, checksums");
    s.pass().unwrap();
    assert_eq!(s.puts(), 0);
    s.pass().unwrap();
    assert_eq!(s.log().len(), 1, "nothing to do: one question");
    fs::write(d.join("analysis.json"), "{}").unwrap();
    s.pass().unwrap();
    assert_eq!(s.puts(), 2, "the file and the checksums");
    s.complete("2026-01-01_120000");
    // What was uploaded is lost (or everything is compared again): nothing goes twice.
    s.cloud.inner.lock().unwrap().synced.clear();
    s.pass().unwrap();
    assert_eq!(s.puts(), 0);
}

#[test]
fn goes_on_after_an_interruption() {
    let s = setup("resume");
    s.link();
    s.session("a", 1, 9500);
    s.fake.lock().unwrap().fail = Some(("PUT", "/00006", 502, 1));
    assert!(matches!(s.pass(), Err(Fail::Http(502, _))));
    assert!(s.there("a/frames.isr").is_none(), "nothing half finished to be seen");
    s.log();
    s.pass().unwrap();
    s.complete("a");
    assert_eq!(s.log().iter().filter(|l| l.starts_with("PUT") && l.contains("uploads")).count(), 5, "only the missing chunks");
    // The server finishes although the proxy gave up.
    s.session("b", 2, 5000);
    s.fake.lock().unwrap().slow_move = true;
    s.pass().unwrap();
    s.complete("b");
}

#[test]
fn another_measurement_with_the_same_name_stays() {
    let s = setup("clash");
    s.link();
    s.session("a", 1, 10);
    s.pass().unwrap();
    let before = s.there("a/session.json");
    fs::remove_dir_all(session::sessions_dir(&s.data).join("a")).unwrap();
    s.pass().unwrap();
    assert!(before.is_some() && s.there("a/session.json") == before, "deleting here deletes nothing there");
    assert!(s.list().is_empty(), "and it does not come back by itself");
    s.session("a", 2, 20);
    s.pass().unwrap();
    assert_eq!(s.there("a/session.json"), before);
    assert_eq!(s.there("a-2/frames.isr").unwrap().len(), 20);
    assert_eq!(s.there("a/frames.isr").unwrap().len(), 10);
    assert_eq!(s.cloud.info()["cloud"][0]["id"], "a-2", "the old one is still listed");
}

#[test]
fn problems_are_told_apart() {
    let s = setup("fail");
    s.link();
    s.session("a", 1, 10);
    s.fake.lock().unwrap().fail = Some(("PUT", "", 507, 1));
    assert!(matches!(s.pass(), Err(Fail::Quota)));
    s.fake.lock().unwrap().revoked = true;
    assert!(matches!(s.pass(), Err(Fail::Auth)));
    s.fake.lock().unwrap().revoked = false;
    // Changed settings stop a running upload.
    let j = s.cloud.jobs().remove(0);
    s.cloud.poke();
    assert!(matches!(s.cloud.pass(&j, 0), Err(Fail::Cancelled)));
    s.pass().unwrap();
    s.complete("a");
}

#[test]
fn login_in_the_browser_and_by_code() {
    let s = setup("login");
    s.fake.lock().unwrap().polls = 1;
    let l = s.cloud.begin_login(&format!("{}/index.php/apps/files/?dir=/", s.url)).unwrap();
    assert!(l.url.contains("/login/v2/flow/"));
    let end = Instant::now() + Duration::from_secs(15);
    while s.cloud.info()["hosts"] == json!([]) {
        assert!(Instant::now() < end, "{}", s.cloud.info());
        std::thread::sleep(Duration::from_millis(50));
    }
    let info = s.cloud.info();
    assert_eq!(info["hosts"][0]["user"], "anna@example.org");
    assert!(!info.to_string().contains(PW), "the password stays here");
    assert!(info["endpoints"] == json!([]) && s.cloud.jobs().is_empty(), "nothing happens without a folder");
    assert_eq!(s.client().acc.uid, "anna k");
    // Kept over a restart, for this user only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(s.data.join("nextcloud.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(Cloud::new(Shared::new(s.data.clone()), s.data.clone(), 1).info()["hosts"][0]["user"], "anna@example.org");
    let c = s.client();
    c.make_folder("Haus/EG").unwrap();
    c.make_folder("Haus/EG").unwrap();
    assert_eq!(list_folders(&c, "").unwrap(), json!({ "path": "", "folders": ["Haus"] }));
    assert_eq!(list_folders(&c, "Haus").unwrap()["folders"], json!(["EG"]));
    let host = s.cloud.inner.lock().unwrap().settings.hosts[0].id.clone();
    s.cloud.remove_host(&host).unwrap();
    assert!(s.fake.lock().unwrap().revoked && s.cloud.client(&host).is_err());
    s.fake.lock().unwrap().revoked = false;
    s.cloud.link(parse_code(&format!("nc://onetime-login/user:anna@example.org&password:once&server:{}", s.url)).unwrap()).unwrap();
    assert_eq!(s.client().acc.password, PW);
    assert!(s.cloud.link(parse_code(&format!("nc://login/user:x&password:y&server:{}", s.url)).unwrap()).is_err());
}

#[test]
fn the_uploader_runs_by_itself_and_not_over_mobile_data() {
    let s = setup("run");
    s.link();
    s.session("a", 1, 3000);
    set_metered(true);
    assert!(s.cloud.jobs().is_empty());
    s.cloud.inner.lock().unwrap().now = true;
    assert!(s.cloud.jobs().is_empty(), "not by hand either");
    let c = s.cloud.clone();
    let t = std::thread::spawn(move || c.run());
    std::thread::sleep(Duration::from_millis(300));
    assert!(s.log().iter().all(|l| !l.starts_with("PUT")));
    set_metered(false);
    let end = Instant::now() + Duration::from_secs(10);
    while s.cloud.info()["synced"] != json!(["a"]) {
        assert!(Instant::now() < end, "{}", s.cloud.info());
        std::thread::sleep(Duration::from_millis(50));
    }
    s.complete("a");
    s.cloud.stop();
    t.join().unwrap();
}

#[test]
fn codes_and_addresses() {
    let c = parse_code("nc://login/user:a+b@c.de&password:x-y&server:https://cloud.example.org/nc/").unwrap();
    assert_eq!(c, Code { server: "https://cloud.example.org/nc".into(), user: "a+b@c.de".into(), password: "x-y".into(), once: false });
    assert_eq!(parse_code("nc://login/server:https://x.de:8443&user:a%20b&password:p").unwrap().user, "a b");
    for bad in ["", "https://x.de", "nc://login/user:a&password:b", "nc://other/user:a&password:b&server:https://x.de", "nc://login/user:a&password:b&server:http://x.de"] {
        assert!(parse_code(bad).is_err(), "{bad}");
    }
    assert_eq!(server_url(" cloud.x.de/index.php/apps/files?dir=/ ").unwrap(), "https://cloud.x.de");
    assert_eq!(server_url("HTTPS://x.de/nc/login").unwrap(), "https://x.de/nc");
    assert!(server_url("http://x.de").is_err() && server_url("").is_err() && server_url("https://u:p@x.de").is_err());
    assert_eq!(own_url("http://x.de/login/v2/poll", "https://x.de").unwrap(), "https://x.de/login/v2/poll");
    assert!(own_url("http://y.de/a", "https://x.de").is_err());
    assert_eq!(folder_path("/A/ b /").unwrap(), "A/b");
    assert!(folder_path("a/../b").is_err());
    assert_eq!(dec(&enc("Haus ä/%")), "Haus ä/%");
}

#[test]
fn two_devices_have_the_same() {
    let a = setup("dev-a");
    a.link();
    a.session("m1", 1, 5000);
    a.edit("m1", "voice-5.ogg", "sound", -50);
    a.pass().unwrap();
    let b = a.second("dev-b");
    // What somebody else keeps in that folder is no measurement.
    a.fake.lock().unwrap().put("Messungen/Haus ä/Fotos".into(), None, 1);
    a.fake.lock().unwrap().put("Messungen/Haus ä/Fotos/x.jpg".into(), Some(vec![1]), 1);
    b.session("m2", 2, 2000);
    b.pass().unwrap();
    assert_eq!(b.list(), ["m2", "m1"]);
    b.complete("m1");
    a.pass().unwrap();
    assert_eq!(a.list(), ["m2", "m1"]);
    a.complete("m2");
    // Both know that nothing is to be done.
    for d in [&a, &b] {
        d.pass().unwrap();
        d.log();
        d.pass().unwrap();
        assert_eq!(d.log().len(), 1);
    }
    // A change here arrives there, the big file does not move.
    b.edit("m1", "analysis.json", "from b", 0);
    b.pass().unwrap();
    assert_eq!(b.puts(), 2);
    a.pass().unwrap();
    assert_eq!(a.text("m1", "analysis.json"), "from b");
    assert!(a.log().iter().all(|l| !l.starts_with("PUT") && !l.contains("frames.isr")));
    // Changed on both: the newer one, and the other is kept.
    a.edit("m1", "analysis.json", "older, a", 100);
    b.edit("m1", "analysis.json", "newer, b", 200);
    b.pass().unwrap();
    a.pass().unwrap();
    assert_eq!((a.text("m1", "analysis.json").as_str(), a.text("m1", ".analysis.json.bak").as_str()), ("newer, b", "older, a"));
    a.edit("m1", "analysis.json", "newest, a", 400);
    b.edit("m1", "analysis.json", "b again", 300);
    b.pass().unwrap();
    a.pass().unwrap();
    b.pass().unwrap();
    assert_eq!(b.text("m1", "analysis.json"), "newest, a");
    assert!(a.there("m1/.analysis.json.bak").is_none());
    // A sound track deleted after transcribing is gone there too, and does not come back.
    fs::remove_file(b.dir("m1").join("voice-5.ogg")).unwrap();
    b.pass().unwrap();
    assert!(b.there("m1/voice-5.ogg").is_none());
    a.pass().unwrap();
    b.pass().unwrap();
    assert!(b.there("m1/voice-5.ogg").is_none() && a.text("m1", "voice-5.ogg") == "sound");
}

#[test]
fn only_in_the_cloud_and_back() {
    let s = setup("evict");
    s.link();
    s.session("m", 1, 5000);
    assert!(s.cloud.evict("m").is_err(), "not uploaded yet");
    s.pass().unwrap();
    let frames = fs::read(s.dir("m").join("frames.isr")).unwrap();
    s.edit("m", "analysis.json", "new", 0);
    assert!(s.cloud.evict("m").is_err(), "a change is not uploaded yet");
    s.pass().unwrap();
    s.fake.lock().unwrap().files.get_mut("Messungen/Haus ä/m/analysis.json").unwrap().2 += 100;
    assert!(s.cloud.evict("m").is_err(), "something else lies there by now");
    s.pass().unwrap();
    s.fake.lock().unwrap().revoked = true;
    assert!(s.cloud.evict("m").is_err(), "cannot be checked");
    s.fake.lock().unwrap().revoked = false;
    assert!(s.dir("m").is_dir());
    s.cloud.evict("m").unwrap();
    assert!(!s.dir("m").exists());
    s.pass().unwrap();
    assert!(s.list().is_empty(), "stays away");
    let c = &s.cloud.info()["cloud"][0];
    assert_eq!((c["id"].as_str(), c["name"].as_str(), c["wanted"].as_bool()), (Some("m"), Some("Küche"), Some(false)));
    // Comparing everything again keeps that decision.
    s.known("m", |k| k.files.clear());
    s.pass().unwrap();
    assert!(s.list().is_empty());
    // Wanted again; the download breaks off and goes on where it was.
    s.known("m", |k| k.place = Place::Wanted);
    s.fake.lock().unwrap().cut = Some("frames.isr");
    assert!(matches!(s.pass(), Err(Fail::Net(_))));
    assert!(s.list().is_empty(), "nothing half finished in the list");
    let part = fs::read_dir(s.dir(".cloud-m")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().contains("frames.isr")).unwrap();
    assert!(part.metadata().unwrap().len() > 1000, "kept for the next attempt");
    s.pass().unwrap();
    assert_eq!(s.list(), ["m"]);
    assert_eq!(fs::read(s.dir("m").join("frames.isr")).unwrap(), frames);
    assert_eq!(fs::read_dir(s.dir("m")).unwrap().count(), 4, "no leftovers");
    s.log();
    s.pass().unwrap();
    assert_eq!(s.puts(), 0, "nothing goes back up");
}

#[test]
fn deleted_in_the_cloud_stays_here() {
    let s = setup("gone");
    s.link();
    s.session("m", 1, 50);
    s.pass().unwrap();
    s.fake.lock().unwrap().version += 1;
    s.fake.lock().unwrap().files.retain(|k, _| !k.contains("/m"));
    s.edit("m", "analysis.json", "x", 0);
    s.pass().unwrap();
    s.pass().unwrap();
    assert!(s.list() == ["m"] && s.there("m/session.json").is_none());
    assert!(s.cloud.evict("m").is_err() && s.dir("m").is_dir(), "the only copy");
    // The whole folder is gone (renamed, storage not mounted): nothing happens here.
    s.fake.lock().unwrap().files.clear();
    assert!(matches!(s.pass(), Err(Fail::Input(_))));
    assert_eq!(s.list(), ["m"]);
}

#[test]
fn same_folder_name_for_different_measurements() {
    let a = setup("clash-a");
    a.link();
    a.session("m", 1, 30);
    a.pass().unwrap();
    let b = a.second("clash-b");
    b.session("m", 2, 60);
    b.pass().unwrap();
    a.pass().unwrap();
    for d in [&a, &b] {
        d.pass().unwrap();
        assert_eq!(d.list().len(), 2);
        for m in session::list(&d.data) {
            let n = fs::metadata(d.dir(&m.id).join("frames.isr")).unwrap().len();
            assert_eq!(n, m.started_ms * 30, "{}", m.id);
        }
    }
    assert_eq!(a.fake.lock().unwrap().files.keys().filter(|k| k.ends_with("session.json")).count(), 2);
}

#[test]
fn hostile_names_stay_outside() {
    let s = setup("names");
    s.link();
    let meta = br#"{"format":"isotherm-session/1","id":"../../evil","name":"x","started":"","started_ms":9,"ended":null,"ended_ms":null,"camera":{},"width":256,"height":192,"raw_to_celsius":"","record_every":1,"frames":0,"bytes":0,"dropped":0,"markers":0,"flatfields":[]}"#;
    {
        let mut f = s.fake.lock().unwrap();
        f.put("Messungen/Haus ä/n".into(), None, 1);
        f.put("Messungen/Haus ä/n/session.json".into(), Some(meta.to_vec()), 1);
        f.put("Messungen/Haus ä/n/a\\b".into(), Some(b"x".to_vec()), 1);
        f.put("Messungen/Haus ä/n/.hidden".into(), Some(b"x".to_vec()), 1);
    }
    s.pass().unwrap();
    assert_eq!(s.list(), ["n"]);
    assert_eq!(fs::read_dir(s.dir("n")).unwrap().count(), 1);
}

/// The checksums there are those of the files there.
fn sums_fit(s: &Setup, id: &str) {
    let c = s.client();
    let sums = c.sums(&format!("Messungen/Haus ä/{id}")).unwrap();
    let prefix = format!("Messungen/Haus ä/{id}/");
    let f = s.fake.lock().unwrap();
    let real: Sums = f.files.iter().filter_map(|(k, v)| Some((k.strip_prefix(&prefix)?.to_string(), v.0.clone()?))).filter(|(n, _)| n != SUMS)
        .map(|(n, b)| {
            let mut sum = Sha::new(&SHA256);
            sum.update(&b);
            (n, hex(sum))
        })
        .collect();
    assert_eq!(sums, real);
}

#[test]
fn a_damaged_upload_is_noticed_and_repeated() {
    let s = setup("sha-up");
    s.link();
    s.session("m", 1, 5000);
    s.session("n", 2, 10);
    s.fake.lock().unwrap().bad_store = Some(("m/frames.isr", 1));
    assert!(matches!(s.pass(), Err(Fail::Damaged(_))));
    s.complete("n");
    assert!(s.cloud.evict("m").is_err() && s.there("m/session.json").is_none());
    s.pass().unwrap();
    s.complete("m");
    sums_fit(&s, "m");
    // A damaged copy that is found when everything is compared again: the good one goes up.
    s.fake.lock().unwrap().files.get_mut("Messungen/Haus ä/m/frames.isr").unwrap().0.as_mut().unwrap()[7] ^= 1;
    s.cloud.inner.lock().unwrap().synced.clear();
    s.pass().unwrap();
    s.complete("m");
    // The other way round: the one here is damaged.
    let good = fs::read(s.dir("m").join("frames.isr")).unwrap();
    let mut bad = good.clone();
    bad[9] ^= 1;
    fs::write(s.dir("m").join("frames.isr"), bad).unwrap();
    s.pass().unwrap();
    assert_eq!(fs::read(s.dir("m").join("frames.isr")).unwrap(), good);
    s.complete("m");
    sums_fit(&s, "m");
}

#[test]
fn a_damaged_download_is_not_taken() {
    let a = setup("sha-down");
    a.link();
    a.session("m", 1, 7000);
    a.pass().unwrap();
    let b = a.second("sha-down-b");
    // Once wrong on the way: fetched again by itself.
    a.fake.lock().unwrap().bad_send = Some(("m/frames.isr", 1));
    b.pass().unwrap();
    b.complete("m");
    // Damaged there: not taken, and not fetched over and over.
    b.cloud.evict("m").unwrap();
    a.fake.lock().unwrap().files.get_mut("Messungen/Haus ä/m/frames.isr").unwrap().0.as_mut().unwrap()[7] ^= 1;
    b.known("m", |k| k.place = Place::Wanted);
    assert!(matches!(b.pass(), Err(Fail::Damaged(_))));
    assert!(b.list().is_empty());
    b.log();
    assert!(matches!(b.pass(), Err(Fail::Damaged(_))));
    assert!(b.log().iter().all(|l| !l.contains("frames.isr")));
    // A text edited in the Nextcloud itself is fine, and gets its checksum.
    a.edit("m", "analysis.json", "x", 0);
    a.pass().unwrap();
    {
        let mut f = a.fake.lock().unwrap();
        f.put("Messungen/Haus ä/m/analysis.json".into(), Some(b"edited there".to_vec()), now_ms() / 1000 + 50);
    }
    a.pass().unwrap();
    assert_eq!(a.text("m", "analysis.json"), "edited there");
}

#[test]
fn proves_the_copy_before_deleting_also_with_an_old_server() {
    let s = setup("sha-old");
    s.fake.lock().unwrap().no_sha = true;
    s.link();
    s.session("m", 1, 7000);
    s.fake.lock().unwrap().bad_store = Some(("m/frames.isr", 1));
    s.pass().unwrap();
    assert!(matches!(s.cloud.evict("m"), Err(Fail::Damaged(_))));
    assert!(s.dir("m").is_dir());
    s.fake.lock().unwrap().files.get_mut("Messungen/Haus ä/m/frames.isr").unwrap().0.as_mut().unwrap()[0] ^= 1;
    s.cloud.evict("m").unwrap();
    assert!(!s.dir("m").exists());
}

impl Setup {
    fn host(&self) -> String {
        self.cloud.inner.lock().unwrap().settings.hosts[0].id.clone()
    }
    fn in_projects(&self, id: &str, projects: &[&str]) {
        let p: Vec<ProjectRef> = projects.iter().map(|p| ProjectRef { id: p.to_string(), name: format!("Projekt {p}") }).collect();
        // Later than the upload before, as when edited by hand.
        session::update_meta(&self.dir(id), None, None, Some(&p)).unwrap();
        let t = UNIX_EPOCH + Duration::from_secs(now_ms() / 1000 + 5);
        File::options().append(true).open(self.dir(id).join("session.json")).unwrap().set_modified(t).unwrap();
    }
    fn at(&self, path: &str) -> Option<Vec<u8>> {
        self.fake.lock().unwrap().files.get(path).and_then(|f| f.0.clone())
    }
    /// A project with a fixed id, as if made on another device.
    fn project(&self, id: &str, endpoint: &str) {
        self.cloud.change(|s, _| {
            s.projects.push(Project { id: id.into(), name: format!("Projekt {id}"), endpoint: endpoint.into() });
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn projects_go_to_their_endpoints() {
    let s = setup("projects");
    s.link();
    let host = s.host();
    let a = s.cloud.inner.lock().unwrap().settings.default.clone().unwrap();
    let b = s.cloud.save_endpoint("", "Kunde B", &host, "Kunden/B").unwrap();
    s.project("p", &b);
    s.project("q", &a);
    s.session("m1", 1, 10);
    s.session("m2", 2, 20);
    s.in_projects("m2", &["p"]);
    s.session("m3", 3, 30);
    s.in_projects("m3", &["p", "q"]);
    s.pass().unwrap();
    assert!(s.there("m1/frames.isr").is_some() && s.at("Kunden/B/m1/session.json").is_none(), "no project: the default endpoint");
    assert!(s.at("Kunden/B/m2/frames.isr").is_some() && s.there("m2/session.json").is_none(), "only where its project is");
    assert!(s.at("Kunden/B/m3/frames.isr").is_some() && s.there("m3/frames.isr").is_some(), "in both");
    let info = s.cloud.info();
    assert_eq!(info["synced"], json!(["m1", "m2", "m3"]));
    assert_eq!(info["places"]["m3"].as_array().unwrap().len(), 2);
    // Another project now: it goes there as well; the copy where it was stays.
    s.in_projects("m1", &["p"]);
    s.pass().unwrap();
    assert!(s.at("Kunden/B/m1/frames.isr").is_some() && s.there("m1/frames.isr").is_some());
    // Safe in every place it belongs in, then it may go from here.
    s.edit("m3", "analysis.json", "x", 0);
    assert!(s.cloud.evict("m3").is_err());
    s.pass().unwrap();
    s.cloud.evict("m3").unwrap();
    s.pass().unwrap();
    let c = &s.cloud.info()["cloud"][0];
    assert_eq!((c["id"].as_str(), c["endpoints"].as_array().unwrap().len()), (Some("m3"), 2), "listed once");
    // An endpoint goes away: its projects go to the default one.
    s.cloud.remove_endpoint(&b).unwrap();
    assert!(s.cloud.inner.lock().unwrap().settings.projects.iter().all(|p| p.endpoint == a));
    assert_eq!(s.cloud.jobs().len(), 1);
}

#[test]
fn another_device_takes_over_the_projects() {
    let a = setup("adopt-a");
    a.link();
    let b_ep = a.cloud.save_endpoint("", "", &a.host(), "Kunden/B").unwrap();
    a.project("haus-mueller-1234", &b_ep);
    a.session("m", 1, 40);
    a.in_projects("m", &["haus-mueller-1234"]);
    a.pass().unwrap();
    // The other device knows the folder, not the project.
    let b = a.second("adopt-b");
    let ep = b.cloud.save_endpoint("", "Kunde B", &b.host(), "Kunden/B").unwrap();
    b.pass().unwrap();
    assert_eq!(b.list(), ["m"]);
    let p = b.cloud.info()["projects"].clone();
    assert_eq!(p, json!([{ "id": "haus-mueller-1234", "name": "Projekt haus-mueller-1234", "endpoint": ep }]));
    // Changes there go back to where it came from.
    b.edit("m", "analysis.json", "from b", 0);
    b.pass().unwrap();
    assert_eq!(b.at("Kunden/B/m/analysis.json").unwrap(), b"from b");
}

#[test]
fn several_servers() {
    let one = setup("servers-1");
    one.link();
    let (fake2, url2) = fake_server();
    let at2 = |p: &str| fake2.lock().unwrap().files.get(p).and_then(|f| f.0.clone());
    let host2 = one.cloud.link(parse_code(&format!("nc://login/user:anna@example.org&password:{PW}&server:{url2}")).unwrap()).unwrap();
    assert_eq!(one.cloud.info()["hosts"].as_array().unwrap().len(), 2, "same user, other server: another account");
    let ep2 = one.cloud.save_endpoint("", "", &host2, "Firma").unwrap();
    one.project("p", &ep2);
    one.session("m", 1, 10);
    one.in_projects("m", &["p"]);
    one.session("n", 2, 10);
    one.pass().unwrap();
    assert!(at2("Firma/m/frames.isr").is_some() && one.there("m/session.json").is_none());
    assert!(one.there("n/frames.isr").is_some() && at2("Firma/n/session.json").is_none());
    // One server refuses: the other goes on, and the account is marked.
    fake2.lock().unwrap().revoked = true;
    one.edit("m", "analysis.json", "x", 0);
    one.edit("n", "analysis.json", "y", 0);
    assert!(matches!(one.pass(), Err(Fail::Auth)));
    assert_eq!(one.there("n/analysis.json").unwrap(), b"y");
    let c = one.cloud.clone();
    c.inner.lock().unwrap().locked.insert(host2.clone());
    let info = c.info();
    assert!(info["locked_out"] == true && info["hosts"][1]["locked"] == true);
    // Also once the error is cleared (by "sync now"), it says so until logged in again.
    c.inner.lock().unwrap().errors.clear();
    let info = c.info();
    assert!(info["error"].as_str().unwrap().contains("nicht mehr hinein"), "{}", info["error"]);
    assert!(info["endpoints"][1]["error"].is_string() && info["endpoints"][0]["error"].is_null());
    assert_eq!(c.jobs().len(), 1);
    // Removing the account takes its endpoints along; the project goes to the default one.
    c.remove_host(&host2).unwrap();
    let info = c.info();
    assert_eq!((info["hosts"].as_array().unwrap().len(), info["endpoints"].as_array().unwrap().len()), (1, 1));
    assert_eq!(info["projects"][0]["endpoint"], info["default"]);
}

#[test]
fn settings_of_earlier_versions() {
    let s = setup("migrate");
    s.link();
    s.session("m", 1, 3000);
    s.pass().unwrap();
    // As version 0.2.5 kept it.
    let (host, synced) = {
        let i = s.cloud.inner.lock().unwrap();
        (i.settings.hosts[0].acc.clone(), i.synced.values().next().unwrap().clone())
    };
    fs::write(s.data.join("nextcloud.json"), serde_json::to_vec(&json!({ "account": host, "folder": "Messungen/Haus ä", "auto": true, "wifi_only": false, "download": true })).unwrap()).unwrap();
    fs::write(s.data.join("nextcloud-sync.json"), serde_json::to_vec(&synced).unwrap()).unwrap();
    let c = Arc::new(Cloud::new(Shared::new(s.data.clone()), s.data.clone(), 1000));
    let info = c.info();
    assert_eq!(info["endpoints"][0]["folder"], "Messungen/Haus ä");
    assert_eq!(info["default"], info["endpoints"][0]["id"]);
    assert_eq!(info["wifi_only"], false);
    assert_eq!(info["synced"], json!(["m"]), "what was uploaded stays uploaded");
    let mut s = s;
    s.cloud = c;
    s.log();
    s.pass().unwrap();
    assert_eq!(s.puts(), 0);
    // Kept in the new form.
    let saved: Value = serde_json::from_slice(&fs::read(s.data.join("nextcloud.json")).unwrap()).unwrap();
    assert!(saved.get("account").is_none() && saved["hosts"][0]["uid"] == "anna k");
}

#[test]
fn the_device_and_its_projects_in_the_measurement() {
    let s = setup("device");
    s.link();
    let ep = s.cloud.inner.lock().unwrap().settings.default.clone().unwrap();
    let p = s.cloud.save_project("", "Haus Müller", &ep).unwrap();
    assert!(p.starts_with("haus-mueller-"), "{p}");
    s.cloud.shared.device.update(|d| d.projects = vec![ProjectRef { id: p.clone(), name: "Haus Müller".into() }]).unwrap();
    s.cloud.save_project(&p, "Haus Müller-Lüdenscheidt", &ep).unwrap();
    assert_eq!(s.cloud.shared.device.get().projects[0].name, "Haus Müller-Lüdenscheidt", "renamed for new measurements too");
    assert!(s.cloud.save_project("", " ", &ep).is_err() && s.cloud.save_project("", "x", "nowhere").is_err());
    s.cloud.remove_project(&p).unwrap();
    assert!(s.cloud.shared.device.get().projects.is_empty());
}
