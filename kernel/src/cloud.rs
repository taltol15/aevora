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

use crate::{fs, net};

/// The public Aevora Cloud; `cloud link <code> <url>` picks another.
pub const DEFAULT_SERVER: &str = "https://aevora-production-c9e4a873.up.railway.app";
const SESSION_FILE: &str = ".cloud";
/// Where the kernel's files live in the account.
pub const FOLDER: &str = "/Kernel";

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
}

fn session() -> Result<Session, Error> {
    let raw = fs::read(SESSION_FILE).map_err(|_| Error::NotLinked)?;
    let text = String::from_utf8(raw).map_err(|_| Error::NotLinked)?;
    let mut lines = text.lines();
    let (server, token, name) = (lines.next(), lines.next(), lines.next().unwrap_or(""));
    match (server, token) {
        (Some(s), Some(t)) if !s.is_empty() && !t.is_empty() => Ok(Session { server: s.into(), token: t.into(), name: name.into() }),
        _ => Err(Error::NotLinked),
    }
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
    fs::write(SESSION_FILE, format!("{server}\n{token}\n{name}\n").as_bytes())?;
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
    Ok(format!("signed in as {name} on {} ({devices} devices on this account)", s.server))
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
    let mut report = SyncReport::default();
    let prefix = format!("{FOLDER}/");
    let remote: Vec<RemoteFile> = list().await?.into_iter().filter(|f| f.path.starts_with(&prefix)).collect();
    let local = fs::list()?;
    for f in &local {
        let path = format!("{prefix}{}", f.name);
        let data = fs::read(&f.name)?;
        if core::str::from_utf8(&data).is_err() {
            report.skipped.push(f.name.clone());
            continue;
        }
        match remote.iter().find(|r| r.path == path) {
            None => {
                upload(&path, &data).await?;
                report.uploaded.push(f.name.clone());
            }
            Some(r) => {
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
    for r in &remote {
        let name = &r.path[prefix.len()..];
        if local.iter().any(|f| f.name == name) {
            continue;
        }
        if !fs::valid_name(name) || fs::is_private(name) {
            report.skipped.push(name.to_string());
            continue;
        }
        let data = download(&r.path).await?;
        fs::write(name, &data)?;
        report.downloaded.push(name.to_string());
    }
    Ok(report)
}

/// The server this machine is linked to, if any.
pub fn linked_server() -> Option<String> {
    session().ok().map(|s| s.server)
}
