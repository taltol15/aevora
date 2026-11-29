//! Aevora Cloud from the kernel: link this machine to an Aevora ID with a
//! one-time code, and sync files with the account over HTTPS.
//!
//! - `link`: the user makes a code in Aevora OS (Account → Link a device);
//!   the kernel trades it for a session of its own (`/api/id/link/claim`).
//! - The session token is kept in `.cloud` on the disk: a private file that
//!   the file service never shows to programs.
//! - Files live in the account's `/Kernel` folder, through the cloud's files
//!   API, which writes into the same live document as Aevora Sync: a file
//!   pushed here appears at once on every signed-in device.
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use serde_json::Value;

use crate::ws::{Message, WebSocket};
use crate::{fs, net};

/// The public Aevora Cloud; `cloud link <code> <url>` picks another.
pub const DEFAULT_SERVER: &str = "https://aevora-production-c9e4a873.up.railway.app";
const SESSION_FILE: &str = ".cloud";
/// What new links mirror: the whole account. (Links made before folders
/// existed keep mirroring "/Kernel".)
pub const DEFAULT_FOLDER: &str = "/";
const OLD_FOLDER: &str = "/Kernel";

/// The cloud path of a disk path, for the mirrored `folder`.
pub fn remote_path(folder: &str, local: &str) -> String {
    if folder == "/" { format!("/{local}") } else { format!("{folder}/{local}") }
}

/// The disk path of a cloud path, if it's inside `folder` and fits on the disk.
pub fn local_path(folder: &str, remote: &str) -> Option<String> {
    let rest = if folder == "/" { remote.strip_prefix('/')? } else { remote.strip_prefix(folder)?.strip_prefix('/')? };
    let p = fs::clean_path(rest)?;
    (!fs::is_private(&p)).then_some(p)
}

#[derive(Debug)]
pub enum Error {
    NotLinked,
    Net(net::Error),
    Server(u16, String),
    BadAnswer,
    Fs(fs::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotLinked => write!(f, "not linked to an Aevora ID. Use: cloud link <code>"),
            Error::Net(e) => write!(f, "can't reach Aevora Cloud: {e}"),
            Error::Server(401, _) => write!(f, "the cloud doesn't know this session any more (signed out?). Link again"),
            Error::Server(status, msg) => write!(f, "the cloud said {status}: {msg}"),
            Error::BadAnswer => write!(f, "the cloud's answer didn't make sense"),
            Error::Fs(e) => write!(f, "{e}"),
        }
    }
}

impl From<net::Error> for Error {
    fn from(e: net::Error) -> Self {
        Error::Net(e)
    }
}

impl From<fs::Error> for Error {
    fn from(e: fs::Error) -> Self {
        Error::Fs(e)
    }
}

struct Session {
    server: String,
    token: String,
    name: String,
    live: bool,
    /// The account folder this disk mirrors ("/" = everything).
    folder: String,
}

fn session() -> Result<Session, Error> {
    let raw = fs::read(SESSION_FILE).map_err(|_| Error::NotLinked)?;
    let text = String::from_utf8(raw).map_err(|_| Error::NotLinked)?;
    let mut lines = text.lines();
    let (server, token, name) = (lines.next(), lines.next(), lines.next().unwrap_or(""));
    let live = lines.next() != Some("live=off");
    let folder = lines.next().and_then(|l| l.strip_prefix("folder=")).unwrap_or(OLD_FOLDER);
    match (server, token) {
        (Some(s), Some(t)) if !s.is_empty() && !t.is_empty() => {
            Ok(Session { server: s.into(), token: t.into(), name: name.into(), live, folder: folder.into() })
        }
        _ => Err(Error::NotLinked),
    }
}

fn save_session(s: &Session) -> Result<(), Error> {
    let live = if s.live { "live=on" } else { "live=off" };
    fs::write(SESSION_FILE, format!("{}\n{}\n{}\n{live}\nfolder={}\n", s.server, s.token, s.name, s.folder).as_bytes())?;
    Ok(())
}

/// The error message in a JSON answer, or the status text.
fn server_error(r: &net::Response) -> Error {
    let msg = serde_json::from_slice::<Value>(&r.body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| r.text().chars().take(120).collect());
    Error::Server(r.status, msg)
}

async fn call(s: &Session, method: &str, path: &str, body: &[u8], content_type: &str) -> Result<net::Response, Error> {
    let auth = format!("Bearer {}", s.token);
    let url = format!("{}{}", s.server, path);
    let r = net::http_request(method, &url, &[("Authorization", &auth), ("Content-Type", content_type)], body).await?;
    if !(200..300).contains(&r.status) {
        return Err(server_error(&r));
    }
    Ok(r)
}

fn json(r: &net::Response) -> Result<Value, Error> {
    serde_json::from_slice(&r.body).map_err(|_| Error::BadAnswer)
}

/// Trade a one-time code for a session. Returns the account's name.
pub async fn link(code: &str, server: Option<&str>) -> Result<String, Error> {
    let server = server.unwrap_or(DEFAULT_SERVER).trim_end_matches('/');
    if !(server.starts_with("https://") || server.starts_with("http://")) {
        return Err(Error::Net(net::Error::BadAddress));
    }
    let body = serde_json::json!({ "code": code, "device": "Aevora Kernel" }).to_string();
    let r = net::http_request("POST", &format!("{server}/api/id/link/claim"), &[("Content-Type", "application/json")], body.as_bytes()).await?;
    if r.status != 200 {
        return Err(server_error(&r));
    }
    let v = json(&r)?;
    let token = v.get("token").and_then(Value::as_str).ok_or(Error::BadAnswer)?;
    let name = v.pointer("/user/name").and_then(Value::as_str).unwrap_or("you");
    if token.contains(['\r', '\n']) || name.contains(['\r', '\n']) {
        return Err(Error::BadAnswer);
    }
    save_session(&Session { server: server.into(), token: token.into(), name: name.into(), live: true, folder: DEFAULT_FOLDER.into() })?;
    Ok(name.into())
}

/// Sign this machine out (the cloud forgets the session too).
pub async fn unlink() -> Result<(), Error> {
    let s = session()?;
    let _ = call(&s, "POST", "/api/id/logout", b"{}", "application/json").await;
    fs::delete(SESSION_FILE)?;
    Ok(())
}

/// Who we are and on which server.
pub async fn status() -> Result<String, Error> {
    let s = session()?;
    let v = json(&call(&s, "GET", "/api/id/me", &[], "application/json").await?)?;
    let name = v.pointer("/user/name").and_then(Value::as_str).unwrap_or(&s.name);
    let devices = v.get("devices").and_then(Value::as_array).map_or(0, |d| d.len());
    Ok(format!(
        "signed in as {name} on {} ({devices} devices on this account)\nmirroring: {}\nlive sync: {}",
        s.server,
        if s.folder == "/" { String::from("the whole account") } else { s.folder.clone() },
        live_status()
    ))
}

pub struct RemoteFile {
    pub path: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
}

pub async fn list() -> Result<Vec<RemoteFile>, Error> {
    let s = session()?;
    let v = json(&call(&s, "GET", "/api/files", &[], "application/json").await?)?;
    let files = v.get("files").and_then(Value::as_array).ok_or(Error::BadAnswer)?;
    Ok(files
        .iter()
        .filter_map(|f| {
            Some(RemoteFile {
                path: f.get("path")?.as_str()?.into(),
                size: f.get("size").and_then(Value::as_u64).unwrap_or(0),
                modified: f.get("modified").and_then(Value::as_u64).unwrap_or(0),
            })
        })
        .collect())
}

pub async fn download(path: &str) -> Result<Vec<u8>, Error> {
    let s = session()?;
    Ok(call(&s, "GET", &format!("/api/files/content?path={}", net::url_encode(path)), &[], "text/plain").await?.body)
}

pub async fn upload(path: &str, data: &[u8]) -> Result<(), Error> {
    let s = session()?;
    call(&s, "PUT", &format!("/api/files/content?path={}", net::url_encode(path)), data, "text/plain; charset=utf-8").await?;
    Ok(())
}

/// Copy a cloud file to the disk.
pub async fn get(path: &str, name: &str) -> Result<usize, Error> {
    let data = download(path).await?;
    fs::write(name, &data)?;
    Ok(data.len())
}

/// Copy a file from the disk to the cloud (text files only).
pub async fn put(name: &str, path: &str) -> Result<usize, Error> {
    let data = fs::read(name)?;
    if core::str::from_utf8(&data).is_err() {
        return Err(Error::Server(0, "only text files can go to the cloud".into()));
    }
    upload(path, &data).await?;
    Ok(data.len())
}

#[derive(Default)]
pub struct SyncReport {
    pub uploaded: Vec<String>,
    pub downloaded: Vec<String>,
    pub same: usize,
    pub skipped: Vec<String>,
}

/// Two-way sync between the disk and `/Kernel` in the account: files only on
/// one side are copied over; files on both sides that differ go the way of
/// the newer one. (Deletions aren't synced.)
pub async fn sync() -> Result<SyncReport, Error> {
    let folder = session()?.folder;
    let mut report = SyncReport::default();
    let remote: Vec<(String, RemoteFile)> =
        list().await?.into_iter().filter_map(|f| Some((local_path(&folder, &f.path)?, f))).collect();
    let local = fs::list()?;
    for f in &local {
        let path = remote_path(&folder, &f.name);
        let data = fs::read(&f.name)?;
        if core::str::from_utf8(&data).is_err() {
            report.skipped.push(f.name.clone());
            continue;
        }
        match remote.iter().find(|(n, _)| *n == f.name) {
            None => {
                upload(&path, &data).await?;
                report.uploaded.push(f.name.clone());
            }
            Some((_, r)) => {
                let theirs = download(&path).await?;
                if theirs == data {
                    report.same += 1;
                } else if f.modified * 1000 > r.modified {
                    upload(&path, &data).await?;
                    report.uploaded.push(f.name.clone());
                } else {
                    fs::write(&f.name, &theirs)?;
                    report.downloaded.push(f.name.clone());
                }
            }
        }
    }
    for (name, r) in &remote {
        if local.iter().any(|f| f.name == *name) {
            continue;
        }
        let data = download(&r.path).await?;
        match fs::write(name, &data) {
            Ok(()) => report.downloaded.push(name.clone()),
            Err(_) => report.skipped.push(name.clone()),
        }
    }
    Ok(report)
}

// ── Live sync ──────────────────────────────────────────────────────────────

static LIVE_STATUS: spin::Mutex<String> = spin::Mutex::new(String::new());

fn set_status(s: &str) {
    *LIVE_STATUS.lock() = s.into();
}

/// What live sync is doing, for `cloud status`.
pub fn live_status() -> String {
    match session() {
        Err(_) => "off (not linked)".into(),
        Ok(s) if !s.live => "off (cloud live on to start)".into(),
        Ok(_) => {
            let st = LIVE_STATUS.lock().clone();
            if st.is_empty() { "starting".into() } else { st }
        }
    }
}

/// Turn live sync on or off (remembered on the disk).
pub fn set_live(on: bool) -> Result<(), Error> {
    let mut s = session()?;
    s.live = on;
    save_session(&s)
}

/// Change which account folder this disk mirrors.
pub fn set_folder(folder: &str) -> Result<String, Error> {
    let folder = if folder.trim_matches('/').is_empty() {
        String::from("/")
    } else {
        format!("/{}", fs::clean_path(folder).ok_or(Error::Fs(fs::Error::BadName))?)
    };
    let mut s = session()?;
    s.folder = folder.clone();
    save_session(&s)?;
    Ok(folder)
}

pub fn folder() -> Option<String> {
    session().ok().map(|s| s.folder)
}

async fn sleep(ms: u64) {
    crate::task::sleep_ms(ms).await;
}

fn put_message(folder: &str, name: &str, content: &str) -> String {
    serde_json::json!({ "type": "put", "path": remote_path(folder, name), "content": content }).to_string()
}

/// Merge the cloud's snapshot with the disk: files on one side only are
/// copied over; files on both that differ go the way of the newer one.
async fn reconcile(ws: &mut WebSocket, folder: &str, snapshot: &Value) -> Result<(usize, usize), net::Error> {
    let (mut up, mut down) = (0, 0);
    let remote: Vec<(String, &str, u64)> = snapshot
        .get("files")
        .and_then(Value::as_array)
        .map(|files| {
            files
                .iter()
                .filter_map(|f| {
                    let name = local_path(folder, f.get("path")?.as_str()?)?;
                    Some((name, f.get("content")?.as_str()?, f.get("modified").and_then(Value::as_u64).unwrap_or(0)))
                })
                .collect()
        })
        .unwrap_or_default();
    let local = fs::list().unwrap_or_default();
    for (name, content, modified) in &remote {
        match local.iter().find(|f| f.name == *name) {
            None => {
                if fs::write_from_sync(name, content.as_bytes()).is_ok() {
                    down += 1;
                }
            }
            Some(f) => {
                let mine = fs::read(name).unwrap_or_default();
                if mine == content.as_bytes() {
                    continue;
                }
                if f.modified * 1000 > *modified {
                    if let Ok(text) = core::str::from_utf8(&mine) {
                        ws.send_text(&put_message(folder, name, text)).await?;
                        up += 1;
                    }
                } else {
                    let _ = fs::write_from_sync(name, content.as_bytes());
                    down += 1;
                }
            }
        }
    }
    for f in &local {
        if remote.iter().any(|(n, _, _)| *n == f.name) {
            continue;
        }
        if let Ok(data) = fs::read(&f.name) {
            if let Ok(text) = core::str::from_utf8(&data) {
                ws.send_text(&put_message(folder, &f.name, text)).await?;
                up += 1;
            }
        }
    }
    Ok((up, down))
}

/// One live connection, until it ends. Returns why it ended.
async fn live_session(s: &Session) -> String {
    let base = s.server.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    let url = format!("{base}/api/files/live?folder={}", net::url_encode(&s.folder));
    let auth = format!("Bearer {}", s.token);
    set_status("connecting");
    let mut ws = match WebSocket::connect(&url, &[("Authorization", &auth)]).await {
        Ok(ws) => ws,
        Err(e) => return format!("{e}"),
    };
    // Changes made before the snapshot are covered by the merge.
    fs::take_changes();
    let snapshot = match ws.recv(10_000).await {
        Ok(Message::Text(t)) => serde_json::from_str::<Value>(&t).unwrap_or(Value::Null),
        _ => {
            ws.close().await;
            return "no snapshot from the cloud".into();
        }
    };
    match reconcile(&mut ws, &s.folder, &snapshot).await {
        Ok((up, down)) => {
            if up + down > 0 {
                crate::serial_println!("cloud: live sync connected ({up} up, {down} down)");
            }
        }
        Err(e) => return format!("{e}"),
    }
    set_status("connected: changes flow both ways as they happen");
    loop {
        // Ours → cloud.
        for c in fs::take_changes() {
            let msg = if c.deleted {
                serde_json::json!({ "type": "delete", "path": remote_path(&s.folder, &c.name) }).to_string()
            } else {
                match fs::read(&c.name).ok().and_then(|d| String::from_utf8(d).ok()) {
                    Some(text) => put_message(&s.folder, &c.name, &text),
                    None => continue, // not text: stays local
                }
            };
            if let Err(e) = ws.send_text(&msg).await {
                return format!("{e}");
            }
        }
        // Cloud → ours.
        match ws.recv(200).await {
            Ok(Message::Text(t)) => {
                let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                let name = v.get("path").and_then(Value::as_str).and_then(|p| local_path(&s.folder, p));
                match (v.get("type").and_then(Value::as_str), name) {
                    (Some("put"), Some(name)) => {
                        if let Some(content) = v.get("content").and_then(Value::as_str) {
                            let _ = fs::write_from_sync(&name, content.as_bytes());
                        }
                    }
                    (Some("delete"), Some(name)) => {
                        let _ = fs::delete_from_sync(&name);
                    }
                    (Some("error"), _) => crate::serial_println!("cloud: {}", v.get("error").and_then(Value::as_str).unwrap_or("?")),
                    _ => {}
                }
            }
            Ok(Message::Binary(_)) => {}
            Ok(Message::Close) => return "the cloud closed the connection".into(),
            Err(net::Error::NoAnswer) => {}
            Err(e) => return format!("{e}"),
        }
        // Stop if live sync was turned off or the machine was unlinked.
        match session() {
            Ok(now) if now.live && now.token == s.token && now.folder == s.folder => {}
            _ => {
                ws.close().await;
                return "stopped".into();
            }
        }
    }
}

/// The live sync task: keeps a connection open while linked and turned on,
/// and reconnects (waiting longer each time, up to a minute) when it drops.
pub async fn live_task() {
    let mut backoff = 2_000;
    loop {
        let s = match session() {
            Ok(s) if s.live && crate::net::config().is_some() => s,
            _ => {
                sleep(1000).await;
                continue;
            }
        };
        let why = live_session(&s).await;
        // A connection that worked starts the waiting over.
        if LIVE_STATUS.lock().starts_with("connected") {
            backoff = 2_000;
        }
        if why == "stopped" {
            set_status("");
            continue;
        }
        set_status(&format!("offline ({why}); retrying in {} s", backoff / 1000));
        sleep(backoff).await;
        backoff = (backoff * 2).min(60_000);
    }
}

/// The server and session token, for other kernel services (Aevora AI).
pub fn credentials() -> Option<(String, String)> {
    session().ok().map(|s| (s.server, s.token))
}

/// The server this machine is linked to, if any.
pub fn linked_server() -> Option<String> {
    session().ok().map(|s| s.server)
}
