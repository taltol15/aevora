//! System services: ordinary tasks reached only through capabilities.
use alloc::format;
use alloc::sync::Arc;
use spin::{Lazy, Mutex};

use crate::cap::{CapSpace, Capability, Channel, Handle, Object, Rights};
use crate::task::Task;
use crate::{arch, memory, task};

/// The clock service's request channel. Whoever holds a WRITE handle to it can ask.
pub static CLOCK: Lazy<Arc<Channel>> = Lazy::new(|| Channel::new("clock", 32));

/// A task running the clock service on [`CLOCK`].
pub fn clock_task() -> Task {
    let caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = caps.lock().insert(Capability { object: Object::Channel(CLOCK.clone()), rights: Rights::READ });
    Task::new("clock", caps.clone(), clock_service(caps, requests))
}

/// The clock service. Each request carries a reply channel (a transferred
/// capability); the service answers on it and then drops it.
///
/// Request: b"uptime" | b"mem". Reply: a line of text.
pub async fn clock_service(caps: Arc<Mutex<CapSpace>>, requests: Handle) {
    loop {
        let (data, handles) = task::until_ok(|| caps.lock().recv(requests)).await;
        let Some(&reply) = handles.first() else { continue };
        let answer = match data.as_slice() {
            b"uptime" => {
                let ms = arch::uptime_ms();
                format!("up {}.{:02}s, {} timer ticks", ms / 1000, (ms % 1000) / 10, arch::ticks())
            }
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
