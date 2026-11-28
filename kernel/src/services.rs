//! System services: ordinary tasks reached only through capabilities.
use alloc::format;
use alloc::sync::Arc;
use spin::{Lazy, Mutex};

use crate::cap::{CapSpace, Capability, Channel, Handle, Object, Rights};
use crate::task::Task;
use crate::{arch, memory, task};

/// The clock service's request channel. Whoever holds a WRITE handle to it can ask.
pub static CLOCK: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("clock", 32));

/// The entropy driver's request channel. Request: the number of bytes, as text.
pub static RANDOM: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("random", 32));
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
