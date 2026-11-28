//! Kernel self-tests. They run inside the real kernel, on the real (virtual)
//! hardware: boot with `aevora.selftest` (or type `selftest` in the shell).
//! Under QEMU the result becomes the emulator's exit code, which CI checks.
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use spin::Mutex;

use crate::cap::{self, CapError, CapSpace, Capability, Object, Rights};
use crate::console::color;
use crate::keyboard::{Decoder, Key};
use crate::task::{Executor, Task};
use crate::{arch, kcolor, memory, services};

type TestResult = Result<(), String>;

macro_rules! check {
    ($cond:expr, $($msg:tt)*) => {
        if !$cond {
            return Err(format!($($msg)*));
        }
    };
}

fn heap() -> TestResult {
    let mut v: Vec<u64> = (0..10_000).collect();
    v.retain(|x| x % 3 == 0);
    check!(v.len() == 3334, "vector length {}", v.len());
    let b = Box::new([7u8; 4096]);
    check!(b.iter().all(|&x| x == 7), "box contents");
    let mut m = BTreeMap::new();
    for i in 0..500 {
        m.insert(format!("key{i}"), i);
    }
    check!(m["key499"] == 499, "map lookup");
    let before = memory::stats().heap_used;
    drop((v, b, m));
    check!(memory::stats().heap_used < before, "heap memory is returned");
    Ok(())
}

fn frames() -> TestResult {
    let mut got = Vec::new();
    for i in 0..64u8 {
        let f = memory::allocate_frame().ok_or("out of frames")?;
        check!(f.phys % memory::PAGE_SIZE == 0, "frame not page-aligned");
        unsafe {
            check!(*f.as_mut_ptr() == 0, "frames are handed out zeroed");
            core::ptr::write_bytes(f.as_mut_ptr(), i, memory::PAGE_SIZE as usize);
        }
        got.push((f, i));
    }
    let mut addrs: Vec<u64> = got.iter().map(|(f, _)| f.phys).collect();
    addrs.sort();
    addrs.dedup();
    check!(addrs.len() == 64, "frames are unique");
    for (f, i) in &got {
        let last = unsafe { *f.as_mut_ptr().add(memory::PAGE_SIZE as usize - 1) };
        check!(last == *i, "frame contents survive");
    }
    let last_freed = got[got.len() - 1].0;
    for (f, _) in got {
        memory::free_frame(f);
    }
    let again = memory::allocate_frame().ok_or("out of frames")?;
    check!(again == last_freed, "freed frames are reused first");
    memory::free_frame(again);
    Ok(())
}

fn interrupts() -> TestResult {
    let before = arch::breakpoints();
    x86_64::instructions::interrupts::int3();
    check!(arch::breakpoints() == before + 1, "breakpoint exception handled and returned");
    let t0 = arch::ticks();
    while arch::ticks() < t0 + 3 {
        arch::wait_for_interrupt();
    }
    check!(arch::ticks() >= t0 + 3, "timer interrupts arrive");
    Ok(())
}

fn keyboard() -> TestResult {
    let mut d = Decoder::new();
    check!(d.feed(0x1E) == Some(Key::Char('a')), "a");
    check!(d.feed(0x9E).is_none(), "key release is ignored");
    d.feed(0x2A); // shift down
    check!(d.feed(0x1E) == Some(Key::Char('A')), "shift+a");
    check!(d.feed(0x02) == Some(Key::Char('!')), "shift+1");
    d.feed(0xAA); // shift up
    check!(d.feed(0x1C) == Some(Key::Enter), "enter");
    check!(d.feed(0x0E) == Some(Key::Backspace), "backspace");
    d.feed(0xE0);
    check!(d.feed(0x48) == Some(Key::Up), "extended up arrow");
    Ok(())
}

fn capabilities() -> TestResult {
    let mut a = CapSpace::new();
    let ch = cap::create_channel(&mut a, "test");

    // Narrowing works; widening and unknown handles don't.
    let read_only = a.duplicate(ch, Rights::READ).map_err(|e| format!("{e}"))?;
    check!(a.rights(read_only) == Some(Rights::READ), "duplicate carries only the asked rights");
    check!(a.duplicate(read_only, Rights::READ) == Err(CapError::MissingRights { needed: Rights::DUPLICATE, held: Rights::READ }), "no duplicate right, no duplicate");
    let rw = a.duplicate(ch, Rights::READ | Rights::WRITE | Rights::DUPLICATE).map_err(|e| format!("{e}"))?;
    check!(a.duplicate(rw, Rights::ALL) == Err(CapError::RightsEscalation), "rights can't grow");
    check!(a.send(999, b"x", &[]) == Err(CapError::InvalidHandle), "unknown handle refused");

    // Read-only can't send; write-only can't receive.
    check!(matches!(a.send(read_only, b"x", &[]), Err(CapError::MissingRights { .. })), "read-only handle can't send");
    let write_only = a.duplicate(ch, Rights::WRITE).map_err(|e| format!("{e}"))?;
    check!(matches!(a.recv(write_only), Err(CapError::MissingRights { .. })), "write-only handle can't receive");

    // Messages flow; empty is reported.
    a.send(write_only, b"hello", &[]).map_err(|e| format!("{e}"))?;
    let (data, _) = a.recv(read_only).map_err(|e| format!("{e}"))?;
    check!(data == b"hello", "message delivered");
    check!(a.recv(read_only).err() == Some(CapError::Empty), "empty channel reported");

    // Capacity is enforced.
    for _ in 0..64 {
        a.send(ch, b".", &[]).map_err(|e| format!("{e}"))?;
    }
    check!(a.send(ch, b".", &[]) == Err(CapError::Full), "full channel refused");
    while a.recv(ch).is_ok() {}

    // Transfer: needs the TRANSFER right, moves the handle, keeps rights.
    let mut b = CapSpace::new();
    let inbox = cap::Channel::new("inbox", 8);
    let a_to_b = a.insert(Capability { object: Object::Channel(inbox.clone()), rights: Rights::WRITE });
    let b_inbox = b.insert(Capability { object: Object::Channel(inbox), rights: Rights::READ });
    let secret = cap::create_channel(&mut a, "secret");
    let no_transfer = a.duplicate(secret, Rights::READ).map_err(|e| format!("{e}"))?;
    check!(matches!(a.send(a_to_b, b"take", &[no_transfer]), Err(CapError::MissingRights { .. })), "can't transfer without TRANSFER");
    let gift = a.duplicate(secret, Rights::READ | Rights::TRANSFER).map_err(|e| format!("{e}"))?;
    a.send(a_to_b, b"take", &[gift]).map_err(|e| format!("{e}"))?;
    check!(a.rights(gift).is_none(), "transferred handle leaves the sender");
    let (_, received) = b.recv(b_inbox).map_err(|e| format!("{e}"))?;
    check!(received.len() == 1 && b.rights(received[0]) == Some(Rights::READ | Rights::TRANSFER), "receiver gets the handle with the same rights");
    a.send(secret, b"for b", &[]).map_err(|e| format!("{e}"))?;
    let (msg, _) = b.recv(received[0]).map_err(|e| format!("{e}"))?;
    check!(msg == b"for b", "received handle works");
    check!(b.close(received[0]).is_ok() && b.close(received[0]).is_err(), "close, then the handle is gone");
    Ok(())
}

fn ipc_between_tasks() -> TestResult {
    // A real service task and a client task, connected only by capabilities.
    let service_caps = Arc::new(Mutex::new(CapSpace::new()));
    let client_caps = Arc::new(Mutex::new(CapSpace::new()));
    let requests = cap::Channel::new("clock", 16);
    let svc_handle = service_caps.lock().insert(Capability { object: Object::Channel(requests.clone()), rights: Rights::READ });
    let cli_handle = client_caps.lock().insert(Capability { object: Object::Channel(requests), rights: Rights::WRITE });

    let answer: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let out = answer.clone();
    let cc = client_caps.clone();
    let mut ex = Executor::new();
    ex.add(Task::new("clock", service_caps.clone(), services::clock_service(service_caps.clone(), svc_handle)));
    ex.add(Task::new("client", client_caps.clone(), async move {
        let a = services::request(&cc, cli_handle, b"uptime").await;
        *out.lock() = Some(match a {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => format!("error: {e}"),
        });
    }));
    // The service runs forever; we only wait for the client to finish.
    let deadline = arch::ticks() + 200;
    while answer.lock().is_none() && arch::ticks() < deadline {
        ex.run_until_done(1);
    }
    let got = answer.lock().clone().ok_or("no answer within 2 seconds")?;
    check!(got.starts_with("up "), "service answered over IPC: {got}");
    check!(client_caps.lock().list().count() == 1, "the reply channel was cleaned up");
    check!(service_caps.lock().list().count() == 1, "the service dropped the reply handle");
    Ok(())
}

fn console() -> TestResult {
    match crate::console::with(|c| c.size()) {
        Some((cols, rows)) => {
            check!(cols >= 40 && rows >= 10, "console is {cols}x{rows}");
            Ok(())
        }
        None => Ok(()), // no screen (e.g. serial-only): nothing to check
    }
}

const TESTS: &[(&str, fn() -> TestResult)] = &[
    ("heap allocations", heap),
    ("physical frames", frames),
    ("interrupts and timer", interrupts),
    ("keyboard decoding", keyboard),
    ("capability rights", capabilities),
    ("IPC between tasks", ipc_between_tasks),
    ("graphical console", console),
];

/// Run every test, print one line each. Returns (passed, failed).
pub fn run_all() -> (usize, usize) {
    let (mut passed, mut failed) = (0, 0);
    for (name, test) in TESTS {
        match test() {
            Ok(()) => {
                passed += 1;
                kcolor!(color::GOOD, "  [ok]   ");
                kcolor!(color::TEXT, "{name}\n");
            }
            Err(why) => {
                failed += 1;
                kcolor!(color::BAD, "  [FAIL] {name}: {why}\n");
            }
        }
    }
    (passed, failed)
}
