//! System services: ordinary tasks reached only through capabilities.
use alloc::format;
use alloc::string::ToString;
use alloc::sync::Arc;
use spin::{Lazy, Mutex};

use crate::cap::{CapSpace, Capability, Channel, Handle, Object, Rights};
use crate::task::Task;
use crate::{arch, memory, task};

/// The clock service's request channel. Whoever holds a WRITE handle to it can ask.
pub static CLOCK: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("clock", 32));

/// The entropy driver's request channel. Request: the number of bytes, as text.
pub static RANDOM: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("random", 32));
/// The file service, full access. Replies start with a status byte: 0 = ok, 1 = error.
/// Requests: `list`, `read <name>`, `write <name>\n<bytes>`, `delete <name>`, `df`.
pub static FILES: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("files", 32));
/// The same file service, read-only: `list`, `read`, `df`. Programs get this one.
pub static FILES_RO: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("files (read-only)", 32));

/// The network service. Requests: `info`, `ping <host> <seq>`, `resolve <name>`,
/// `fetch <url>`. Replies start with a status byte (0 ok, 1 error).
pub static NET: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("net", 16));

/// The cloud service: `link <code> [server]`, `unlink`, `status`, `ls`,
/// `get <path> [name]`, `put <name> [path]`, `sync`. Only the shell holds it.
pub static CLOUD: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("cloud", 8));

/// Aevora AI: a question in, `> action` lines and the answer out (status byte first).
pub static AI: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("ai", 8));

/// The disk driver's request channel. Requests: `info`, `read <sector>`, `write <sector> <text>`.
pub static DISK: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("disk", 32));

fn serve(name: &'static str, channel: &Arc<Channel>, f: fn(&[u8]) -> alloc::vec::Vec<u8>) -> Task {
    let caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = caps.lock().insert(Capability { object: Object::Channel(channel.clone()), rights: Rights::READ });
    let space = caps.clone();
    Task::new(name, caps, async move {
        loop {
            let (data, handles) = task::until_ok(|| space.lock().recv(requests)).await;
            let Some(&reply) = handles.first() else { continue };
            let answer = f(&data);
            let mut s = space.lock();
            let _ = s.send(reply, &answer, &[]);
            let _ = s.close(reply);
        }
    })
}

/// A task running the clock service on [`CLOCK`].
pub fn clock_task() -> Task {
    let caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = caps.lock().insert(Capability { object: Object::Channel(CLOCK.clone()), rights: Rights::READ });
    Task::new("clock", caps.clone(), clock_service(caps, requests))
}

/// The entropy service: wraps the virtio-rng driver.
pub fn random_task() -> Task {
    serve("random", &RANDOM, |req| {
        let n = core::str::from_utf8(req).ok().and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(0).min(256);
        let mut out = alloc::vec![0; n];
        match crate::virtio::random(&mut out) {
            Ok(()) => out,
            Err(_) => alloc::vec::Vec::new(),
        }
    })
}

fn file_request(req: &[u8], writable: bool) -> alloc::vec::Vec<u8> {
    use crate::fs;
    let (head, body) = match req.iter().position(|&b| b == b'\n') {
        Some(i) => (&req[..i], &req[i + 1..]),
        None => (req, &[][..]),
    };
    let head = core::str::from_utf8(head).unwrap_or("");
    let (cmd, name) = head.split_once(' ').unwrap_or((head, ""));
    // The kernel's private files ('.' names) are not reachable through the service at all.
    if crate::fs::is_private(name) {
        let mut out = alloc::vec![1u8];
        out.extend_from_slice(b"no such file");
        return out;
    }
    let result: Result<alloc::vec::Vec<u8>, alloc::string::String> = match cmd {
        "list" => fs::list().map_err(|e| format!("{e}")).map(|files| {
            let mut out = alloc::string::String::new();
            for f in files {
                out += &format!("{}\t{}\t{}\n", f.name, f.size, f.modified);
            }
            out.into_bytes()
        }),
        "read" => fs::read(name).map_err(|e| format!("{e}")),
        // What's directly in a folder: name, "dir" or "file", size, modified.
        "ls" => fs::list_dir(name.trim_matches('/')).map_err(|e| format!("{e}")).map(|items| {
            let mut out = alloc::string::String::new();
            for d in items {
                out += &format!("{}\t{}\t{}\t{}\n", d.name, if d.is_dir { "dir" } else { "file" }, d.size, d.modified);
            }
            out.into_bytes()
        }),
        "df" => fs::usage().map(|(free, total)| format!("{free} {total}").into_bytes()).map_err(|e| format!("{e}")),
        "write" | "delete" | "mkdir" if !writable => Err("this handle is read-only".into()),
        "mkdir" => fs::mkdir(name).map(|_| b"ok".to_vec()).map_err(|e| format!("{e}")),
        "write" => fs::write(name, body).map(|_| b"ok".to_vec()).map_err(|e| format!("{e}")),
        "delete" => fs::delete(name).map(|_| b"ok".to_vec()).map_err(|e| format!("{e}")),
        _ => Err("requests: list, ls <folder>, read <path>, write <path>\\n<data>, delete <path>, mkdir <path>, df".into()),
    };
    let (status, payload) = match result {
        Ok(p) => (0u8, p),
        Err(e) => (1u8, e.into_bytes()),
    };
    let mut out = alloc::vec![status];
    out.extend_from_slice(&payload);
    out
}

/// A request to the read-only file service, answered directly (for tests).
pub fn files_ro_request(req: &[u8]) -> alloc::vec::Vec<u8> {
    file_request(req, false)
}

/// The file service with full access (for the shell).
pub fn files_task() -> Task {
    serve("files", &FILES, |req| file_request(req, true))
}

/// The read-only file service (what programs get).
pub fn files_ro_task() -> Task {
    serve("files-ro", &FILES_RO, |req| file_request(req, false))
}

async fn net_request(req: alloc::vec::Vec<u8>) -> alloc::vec::Vec<u8> {
    use crate::net;
    let text = alloc::string::String::from_utf8_lossy(&req).into_owned();
    let mut parts = text.split_whitespace();
    let cmd = parts.next().unwrap_or("");
    let arg = parts.next().unwrap_or("").to_string();
    let result: Result<alloc::vec::Vec<u8>, net::Error> = match cmd {
        "info" => match (net::mac(), net::config()) {
            (None, _) => Err(net::Error::NoCard),
            (Some(mac), cfg) => {
                let (tx, rx) = crate::virtio::net_counters();
                let mut s = format!("mac {}\n", net::format_mac(mac));
                if let Some(c) = cfg {
                    s += &format!("ip {}\nmask {}\ngateway {}\ndns {}\n", net::format_ip(c.ip), net::format_ip(c.mask), net::format_ip(c.gateway), net::format_ip(c.dns));
                }
                s += &format!("frames {tx} sent, {rx} received, {} TCP connections open\n", net::tcp_connections());
                s += &format!("tls trusts {} root certificates\n", crate::tls::root_count());
                Ok(s.into_bytes())
            }
        },
        "ping" => {
            let seq = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
            match net::resolve(&arg).await {
                Ok(ip) => net::ping(ip, seq).await.map(|ms| format!("{} {ms}", net::format_ip(ip)).into_bytes()),
                Err(e) => Err(e),
            }
        }
        "resolve" => net::resolve(&arg).await.map(|ip| net::format_ip(ip).into_bytes()),
        "fetch" => net::http_get(&arg).await,
        _ => Ok(b"requests: info, ping <host> <seq>, resolve <name>, fetch <url>".to_vec()),
    };
    let (status, payload) = match result {
        Ok(p) => (0u8, p),
        Err(e) => (1u8, format!("{e}").into_bytes()),
    };
    let mut out = alloc::vec![status];
    out.extend_from_slice(&payload);
    out
}

async fn cloud_request(req: alloc::vec::Vec<u8>) -> alloc::vec::Vec<u8> {
    use crate::cloud;
    let text = alloc::string::String::from_utf8_lossy(&req).into_owned();
    let mut parts = text.split_whitespace();
    let cmd = parts.next().unwrap_or("");
    let (a, b) = (parts.next(), parts.next());
    let result: Result<alloc::string::String, cloud::Error> = match cmd {
        "link" => match a {
            Some(code) => cloud::link(code, b).await.map(|name| {
                let server = cloud::linked_server().unwrap_or_default();
                let warning = if server.starts_with("http://") { "\nwarning: this server doesn't use https, so the session travels unencrypted" } else { "" };
                format!("linked to {name}'s Aevora ID on {server}{warning}")
            }),
            None => Ok("usage: cloud link <code> [server]".into()),
        },
        "unlink" => cloud::unlink().await.map(|_| "signed out; this machine is no longer linked".into()),
        "folder" => match a {
            Some(f) => cloud::set_folder(f).map(|f| format!("this disk now mirrors {f} (live sync reconnects)")),
            None => Ok(format!("mirroring {}", cloud::folder().unwrap_or_else(|| "nothing (not linked)".into()))),
        },
        "live" => match a {
            Some("on") => cloud::set_live(true).map(|_| "live sync on: files flow both ways as they change".into()),
            Some("off") => cloud::set_live(false).map(|_| "live sync off (cloud sync still works)".into()),
            _ => Ok(format!("live sync: {}", cloud::live_status())),
        },
        "status" => cloud::status().await,
        "ls" => cloud::list().await.map(|files| {
            let mut s = alloc::string::String::new();
            for f in files {
                s += &format!("{}\t{}\n", f.path, f.size);
            }
            s
        }),
        "get" => match a {
            Some(path) => {
                let name = b.map(alloc::string::String::from).unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).into());
                cloud::get(path, &name).await.map(|n| format!("saved {path} as {name} ({n} bytes)"))
            }
            None => Ok("usage: cloud get <path> [name]".into()),
        },
        "put" => match a {
            Some(name) => {
                let folder = cloud::folder().unwrap_or_else(|| cloud::DEFAULT_FOLDER.into());
                let path = b.map(alloc::string::String::from).unwrap_or_else(|| cloud::remote_path(&folder, name));
                cloud::put(name, &path).await.map(|n| format!("uploaded {name} to {path} ({n} bytes)"))
            }
            None => Ok("usage: cloud put <name> [path]".into()),
        },
        "sync" => cloud::sync().await.map(|r| {
            let mut s = format!("{} up, {} down, {} already the same", r.uploaded.len(), r.downloaded.len(), r.same);
            for n in &r.uploaded {
                s += &format!("\n  ↑ {n}");
            }
            for n in &r.downloaded {
                s += &format!("\n  ↓ {n}");
            }
            for n in &r.skipped {
                s += &format!("\n  skipped {n} (not text, or not a valid disk name)");
            }
            s
        }),
        _ => Ok("cloud link <code> [server] · status · folder [/path] · live [on|off] · ls · get <path> [name] · put <name> [path] · sync · unlink".into()),
    };
    let (status, payload) = match result {
        Ok(p) => (0u8, p),
        Err(e) => (1u8, format!("{e}")),
    };
    let mut out = alloc::vec![status];
    out.extend_from_slice(payload.as_bytes());
    out
}

/// The cloud service.
pub fn cloud_task() -> Task {
    let caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = caps.lock().insert(Capability { object: Object::Channel(CLOUD.clone()), rights: Rights::READ });
    let space = caps.clone();
    Task::new("cloud", caps, async move {
        loop {
            let (data, handles) = task::until_ok(|| space.lock().recv(requests)).await;
            let Some(&reply) = handles.first() else { continue };
            let answer = cloud_request(data).await;
            let mut s = space.lock();
            let _ = s.send(reply, &answer, &[]);
            let _ = s.close(reply);
        }
    })
}

/// The Aevora AI service.
pub fn ai_task() -> Task {
    let caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = caps.lock().insert(Capability { object: Object::Channel(AI.clone()), rights: Rights::READ });
    let space = caps.clone();
    Task::new("ai", caps, async move {
        loop {
            let (data, handles) = task::until_ok(|| space.lock().recv(requests)).await;
            let Some(&reply) = handles.first() else { continue };
            let question = alloc::string::String::from_utf8_lossy(&data).trim().to_string();
            let mut out = alloc::vec![0u8];
            if question == "/new" {
                crate::ai::forget();
                out.extend_from_slice(b"starting a new conversation");
            } else {
                match crate::ai::ask(question).await {
                    Ok(a) => {
                        for act in a.actions {
                            out.extend_from_slice(format!("> {act}\n").as_bytes());
                        }
                        out.extend_from_slice(a.text.as_bytes());
                    }
                    Err(e) => {
                        out[0] = 1;
                        out.extend_from_slice(format!("{e}").as_bytes());
                    }
                }
            }
            let mut s = space.lock();
            let _ = s.send(reply, &out, &[]);
            let _ = s.close(reply);
        }
    })
}

/// The network service: wraps the network stack.
pub fn net_task() -> Task {
    let caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = caps.lock().insert(Capability { object: Object::Channel(NET.clone()), rights: Rights::READ });
    let space = caps.clone();
    Task::new("net", caps, async move {
        loop {
            let (data, handles) = task::until_ok(|| space.lock().recv(requests)).await;
            let Some(&reply) = handles.first() else { continue };
            let answer = net_request(data).await;
            let mut s = space.lock();
            let _ = s.send(reply, &answer, &[]);
            let _ = s.close(reply);
        }
    })
}

/// The disk service: wraps the virtio-blk driver.
pub fn disk_task() -> Task {
    serve("disk", &DISK, |req| {
        let text = core::str::from_utf8(req).unwrap_or("");
        let mut parts = text.splitn(3, ' ');
        let cmd = parts.next().unwrap_or("");
        let sector = parts.next().and_then(|s| s.parse::<u64>().ok());
        let result: Result<alloc::vec::Vec<u8>, crate::virtio::Error> = match (cmd, sector) {
            ("info", _) => match crate::virtio::disk_info() {
                Some(d) => Ok(format!("{} sectors ({} KiB){}", d.sectors, d.sectors / 2, if d.read_only { ", read-only" } else { "" }).into_bytes()),
                None => Err(crate::virtio::Error::NoDevice),
            },
            ("read", Some(s)) => {
                let mut buf = alloc::vec![0; crate::virtio::SECTOR];
                crate::virtio::read_sectors(s, &mut buf).map(|_| buf)
            }
            ("write", Some(s)) => {
                let mut buf = alloc::vec![0; crate::virtio::SECTOR];
                let body = parts.next().unwrap_or("").as_bytes();
                let n = body.len().min(buf.len());
                buf[..n].copy_from_slice(&body[..n]);
                crate::virtio::write_sectors(s, &buf).map(|_| b"ok".to_vec())
            }
            _ => Ok(b"error: requests are info, read <sector>, write <sector> <text>".to_vec()),
        };
        result.unwrap_or_else(|e| format!("error: {e}").into_bytes())
    })
}

/// The clock service. Each request carries a reply channel (a transferred
/// capability); the service answers on it and then drops it.
///
/// Request: b"uptime" | b"date" | b"mem". Reply: a line of text.
pub async fn clock_service(caps: Arc<Mutex<CapSpace>>, requests: Handle) {
    loop {
        let (data, handles) = task::until_ok(|| caps.lock().recv(requests)).await;
        let Some(&reply) = handles.first() else { continue };
        let answer = match data.as_slice() {
            b"uptime" => {
                let ms = arch::uptime_ms();
                format!("up {}.{:02}s, {} timer ticks", ms / 1000, (ms % 1000) / 10, arch::ticks())
            }
            b"date" => format!("{}", crate::rtc::now()),
            b"mem" => {
                let m = memory::stats();
                format!("{} KiB heap in use of {} KiB", m.heap_used / 1024, m.heap_size / 1024)
            }
            other => format!("unknown request {:?}", core::str::from_utf8(other).unwrap_or("?")),
        };
        let mut space = caps.lock();
        let _ = space.send(reply, answer.as_bytes(), &[]);
        let _ = space.close(reply);
    }
}

/// Ask a service a question over IPC: create a private reply channel, send
/// the request with a write-only copy of it, and wait for the answer.
pub async fn request(caps: &Arc<Mutex<CapSpace>>, service: Handle, question: &[u8]) -> Result<alloc::vec::Vec<u8>, crate::cap::CapError> {
    let reply = {
        let mut space = caps.lock();
        let reply = crate::cap::create_channel(&mut space, "reply");
        let for_service = space.duplicate(reply, crate::cap::Rights::WRITE | crate::cap::Rights::TRANSFER)?;
        space.send(service, question, &[for_service])?;
        reply
    };
    let (answer, _) = task::until_ok(|| caps.lock().recv(reply)).await;
    let _ = caps.lock().close(reply);
    Ok(answer)
}
