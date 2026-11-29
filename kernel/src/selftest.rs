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
use crate::sched::{self, State};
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
    d.feed(0xE0);
    check!(d.feed(0x4B) == Some(Key::Left), "extended left arrow");
    d.feed(0x1D); // ctrl down
    check!(d.feed(0x1F) == Some(Key::Ctrl('s')), "ctrl+s");
    d.feed(0x9D); // ctrl up
    check!(d.feed(0x1F) == Some(Key::Char('s')), "s again after ctrl is released");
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

/// Run kernel services and user processes until `done` or a deadline.
fn drive(max_ticks: u64, done: impl Fn() -> bool) {
    let mut ex = Executor::new();
    ex.add(services::clock_task());
    ex.add(services::random_task());
    ex.add(services::files_task());
    ex.add(services::files_ro_task());
    ex.add(Task::new("windows", Arc::new(Mutex::new(CapSpace::new())), crate::wm::run()));
    let deadline = arch::ticks() + max_ticks;
    while !done() && arch::ticks() < deadline {
        ex.run_until_done(1);
    }
}

fn start(name: &str, caps: CapSpace) -> Result<u64, String> {
    sched::spawn(name, caps).map_err(|e| format!("{name}: {e}"))
}

fn finished(pid: u64) -> sched::ProcInfo {
    let p = sched::info(pid).expect("process listed");
    sched::reap(pid);
    p
}

fn user_mode() -> TestResult {
    let frames_before = memory::stats().frames_allocated;
    let pid = start("hello", sched::standard_caps())?;
    drive(300, || sched::info(pid).is_some_and(|p| !p.state.is_alive()));
    let p = finished(pid);
    let out = String::from_utf8_lossy(&p.output);
    check!(matches!(p.state, State::Exited(0)), "hello ended with: {}", p.state.label());
    check!(out.contains("hello from user mode"), "hello printed through its console capability: {out:?}");
    check!(out.contains("the clock service says: up "), "a ring 3 process asked a kernel service over IPC: {out:?}");
    check!(memory::stats().frames_allocated == frames_before, "the process's memory was given back");
    Ok(())
}

fn fault_isolation() -> TestResult {
    let pid = start("crash", sched::standard_caps())?;
    drive(200, || sched::info(pid).is_some_and(|p| !p.state.is_alive()));
    let p = finished(pid);
    let out = String::from_utf8_lossy(&p.output);
    check!(matches!(&p.state, State::Faulted(w) if w.starts_with("page fault on 0x0 ")), "crash was stopped: {}", p.state.label());
    check!(out.contains("about to write") && !out.contains("never prints"), "crash ran up to the bad write: {out:?}");
    Ok(())
}

fn no_capability_no_access() -> TestResult {
    // snoop gets nothing: it can't print, guess handles, or read the kernel.
    let pid = start("snoop", CapSpace::new())?;
    drive(200, || sched::info(pid).is_some_and(|p| !p.state.is_alive()));
    let p = finished(pid);
    check!(p.output.is_empty(), "snoop printed without a console handle");
    match &p.state {
        State::Faulted(w) => check!(w.starts_with("page fault on 0xffffffff80000000"), "snoop stopped for the wrong reason: {w}"),
        other => return Err(format!("isolation broken, snoop {}", other.label())),
    }
    Ok(())
}

fn preemption() -> TestResult {
    let frames_before = memory::stats().frames_allocated;
    let a = start("spinner", sched::standard_caps())?;
    let b = start("spinner", sched::standard_caps())?;
    let t0 = arch::ticks();
    drive(400, || [a, b].iter().all(|&p| sched::info(p).is_some_and(|i| i.cpu_ticks >= 3)));
    let (ia, ib) = (sched::info(a).ok_or("a gone")?, sched::info(b).ok_or("b gone")?);
    check!(sched::kill(a) && sched::kill(b), "spinners were still running");
    let (_, _) = (finished(a), finished(b));
    check!(ia.cpu_ticks >= 3 && ib.cpu_ticks >= 3, "both never-yielding programs got the CPU ({} and {} ticks)", ia.cpu_ticks, ib.cpu_ticks);
    check!(arch::ticks() > t0, "the kernel kept its clock running");
    check!(memory::stats().frames_allocated == frames_before, "killed processes gave their memory back");
    Ok(())
}

fn pci_bus() -> TestResult {
    let devices = crate::pci::devices();
    check!(!devices.is_empty(), "no PCI devices found");
    check!(devices.iter().any(|d| d.class == 0x06 && d.subclass == 0x00), "no host bridge on the bus");
    Ok(())
}

fn real_time_clock() -> TestResult {
    let t = crate::rtc::now();
    check!((2024..2100).contains(&t.year), "year {}", t.year);
    check!((1..=12).contains(&t.month) && (1..=31).contains(&t.day), "date {t}");
    check!(t.hour < 24 && t.minute < 60 && t.second < 60, "time {t}");
    Ok(())
}

fn entropy_driver() -> TestResult {
    let (mut a, mut b) = ([0u8; 64], [0u8; 64]);
    crate::rng::fill(&mut a).map_err(|e| format!("random: {e}"))?;
    crate::rng::fill(&mut b).map_err(|e| format!("random: {e}"))?;
    check!(a != b && a.iter().any(|&x| x != 0), "the device returned the same bytes twice");
    // And from user mode, through the entropy service.
    let pid = start("dice", sched::standard_caps())?;
    drive(200, || sched::info(pid).is_some_and(|p| !p.state.is_alive()));
    let p = finished(pid);
    let out = String::from_utf8_lossy(&p.output);
    check!(matches!(p.state, State::Exited(0)) && out.contains("you rolled"), "dice: {} {out:?}", p.state.label());
    Ok(())
}

fn block_driver() -> TestResult {
    let info = crate::block::info().ok_or("no disk")?;
    check!(info.sectors == 8192, "disk has {} sectors, expected 8192 (4 MiB)", info.sectors);
    let mut s0 = [0u8; 512];
    crate::block::read_sectors(0, &mut s0).map_err(|e| format!("read: {e}"))?;
    check!(s0.starts_with(b"AEVORAFS"), "the blank disk was formatted at boot");
    // The last sectors are left to raw use.
    let tail = info.sectors - crate::fs::RESERVED_TAIL_SECTORS;
    let pattern: Vec<u8> = (0..1024u32).map(|i| (i * 7 + 3) as u8).collect();
    crate::block::write_sectors(tail, &pattern).map_err(|e| format!("write: {e}"))?;
    let mut back = [0u8; 1024];
    crate::block::read_sectors(tail, &mut back).map_err(|e| format!("read back: {e}"))?;
    check!(back[..] == pattern[..], "two sectors written and read back");
    check!(crate::block::read_sectors(info.sectors, &mut s0) == Err(crate::virtio::Error::OutOfRange), "reads past the end are refused");
    Ok(())
}

fn file_system() -> TestResult {
    use crate::fs;
    let e = |e: fs::Error| format!("{e}");
    let (free0, total) = fs::usage().map_err(e)?;
    check!(total > 3000, "file data area is {total} KiB");
    check!(fs::read("welcome.txt").map_err(e)?.starts_with(b"Welcome to AevFS"), "welcome.txt was written at format time");

    // Three blocks' worth, read back exactly.
    let big: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
    fs::write("test.bin", &big).map_err(e)?;
    check!(fs::read("test.bin").map_err(e)? == big, "10 000 bytes read back");
    check!(fs::usage().map_err(e)?.0 == free0 - 12, "three blocks in use");
    // Replace with something smaller: old blocks are freed.
    fs::write("test.bin", b"small").map_err(e)?;
    check!(fs::read("test.bin").map_err(e)? == b"small", "file replaced");
    check!(fs::usage().map_err(e)?.0 == free0 - 4, "old blocks given back");
    check!(fs::list().map_err(e)?.iter().any(|f| f.name == "test.bin" && f.size == 5), "listed with its size");

    // Everything is on the disk, not just in memory.
    fs::remount().map_err(e)?;
    check!(fs::read("test.bin").map_err(e)? == b"small", "survives a remount");

    // Rules.
    check!(fs::write("../etc", b"x") == Err(fs::Error::BadName), "path tricks refused");
    check!(fs::write("", b"x") == Err(fs::Error::BadName), "empty name refused");
    check!(fs::write("huge", &alloc::vec![0; fs::MAX_FILE + 1]) == Err(fs::Error::TooBig), "too big refused");
    check!(fs::read("nope") == Err(fs::Error::NotFound), "missing file reported");
    fs::delete("test.bin").map_err(e)?;
    check!(fs::read("test.bin") == Err(fs::Error::NotFound) && fs::usage().map_err(e)?.0 == free0, "deleted, space back");
    Ok(())
}

fn folders() -> TestResult {
    use crate::fs::{self, Error};
    let e = |e: Error| format!("{e}");
    fs::write("projects/aevora/plan.txt", b"ship folders").map_err(e)?;
    fs::mkdir("projects/empty").map_err(e)?;
    let top = fs::list_dir("").map_err(e)?;
    check!(top.iter().any(|d| d.name == "projects" && d.is_dir), "the top shows the folder (implied by a file)");
    let inside = fs::list_dir("projects").map_err(e)?;
    check!(inside.len() == 2 && inside.iter().all(|d| d.is_dir), "projects holds two folders: {:?}", inside);
    check!(fs::read("projects/aevora/plan.txt").map_err(e)? == b"ship folders", "a file deep down reads back");
    check!(fs::list().map_err(e)?.iter().any(|f| f.name == "projects/aevora/plan.txt"), "listed with its whole path");

    // Rules.
    check!(fs::delete("projects") == Err(Error::NotEmpty), "a folder with things in it isn't deleted");
    check!(fs::write("projects", b"x") == Err(Error::IsADirectory), "a file can't replace a folder");
    check!(fs::write("projects/aevora/plan.txt/x", b"x") == Err(Error::NotADirectory), "a file isn't a folder");
    check!(fs::read("projects") == Err(Error::IsADirectory), "reading a folder says so");
    for bad in ["../x", "a/../b", "a//b", " lead", "a/./b"] {
        check!(fs::write(bad, b"x") == Err(Error::BadName), "refused: {bad:?}");
    }
    check!(fs::write("Notes/Welcome to Aevora.md", b"spaces are fine").is_ok(), "names with spaces (as Aevora OS makes them)");

    // Empty folders go away when asked; implied ones when their files go.
    fs::delete("projects/empty").map_err(e)?;
    fs::delete("projects/aevora/plan.txt").map_err(e)?;
    check!(fs::list_dir("projects") == Err(Error::NotFound), "nothing left, so no folder");
    fs::delete("Notes/Welcome to Aevora.md").map_err(e)?;
    // Everything is on the disk.
    fs::write("a/b/c.txt", b"deep").map_err(e)?;
    fs::remount().map_err(e)?;
    check!(fs::read("a/b/c.txt").map_err(e)? == b"deep", "folders survive a remount");
    fs::delete("a/b/c.txt").map_err(e)?;
    Ok(())
}

fn upgrade_from_v1() -> TestResult {
    use crate::fs;
    // A disk as 0.7–1.0 wrote it: flat names, the old layout.
    let big: Vec<u8> = (0..9000u32).map(|i| (i % 253) as u8).collect();
    fs::write_v1_for_test(&[("welcome.txt", b"Welcome to AevFS, the Aevora Kernel's file system.\n"), ("big.bin", &big), (".cloud", b"secret")])
        .map_err(|e| format!("{e}"))?;
    let m = fs::mount().map_err(|e| format!("{e}"))?;
    check!(m.upgraded == Some(3), "the old disk was upgraded with its 3 files: {:?}", m.upgraded);
    check!(fs::read("big.bin").map_err(|e| format!("{e}"))? == big, "a 3-block file came across intact");
    check!(fs::read(".cloud").map_err(|e| format!("{e}"))? == b"secret", "private files too");
    check!(fs::mount().map_err(|e| format!("{e}"))?.upgraded.is_none(), "and it's version 2 now");
    let _ = fs::delete("big.bin");
    let _ = fs::delete(".cloud");
    Ok(())
}

fn files_from_user_mode() -> TestResult {
    let pid = start("files", sched::standard_caps())?;
    let mut ex = Executor::new();
    ex.add(services::files_ro_task());
    let deadline = arch::ticks() + 200;
    while sched::info(pid).is_some_and(|p| p.state.is_alive()) && arch::ticks() < deadline {
        ex.run_until_done(1);
    }
    let p = finished(pid);
    let out = String::from_utf8_lossy(&p.output);
    check!(matches!(p.state, State::Exited(0)), "files ended with: {} {out:?}", p.state.label());
    check!(out.contains("welcome.txt") && out.contains("Welcome to AevFS"), "a program listed and read files: {out:?}");
    check!(out.contains("writing refused: this handle is read-only"), "its read-only handle can't change files");
    check!(crate::fs::read("hacked.txt").is_err(), "nothing was written");
    Ok(())
}

fn network() -> TestResult {
    use crate::net;
    net::mac().ok_or("no virtio network card")?;
    let cfg = crate::task::block_on(net::dhcp(), 500).ok_or("DHCP timed out")?.map_err(|e| format!("DHCP: {e}"))?;
    check!(cfg.ip == [10, 0, 2, 15] && cfg.gateway == [10, 0, 2, 2], "DHCP gave {} via {}", net::format_ip(cfg.ip), net::format_ip(cfg.gateway));
    check!(cfg.dns == [10, 0, 2, 3], "DNS server {}", net::format_ip(cfg.dns));
    let rtt = crate::task::block_on(net::ping([10, 0, 2, 2], 1), 300).ok_or("ping timed out")?;
    check!(rtt.is_ok(), "the gateway answers ping: {:?}", rtt.err().map(|e| format!("{e}")));
    let page = crate::task::block_on(net::http_get("http://10.0.2.100/hello"), 1500).ok_or("fetch timed out")?.map_err(|e| format!("fetch: {e}"))?;
    let page = String::from_utf8_lossy(&page);
    check!(page.starts_with("HTTP/1.0 200 OK"), "HTTP status: {:?}", page.lines().next());
    check!(page.contains("Hello from the host, over TCP."), "page body arrived: {page:?}");
    Ok(())
}

fn tls() -> TestResult {
    use crate::net::{self, Error, TlsFailure};
    let get = |url: &'static str| crate::task::block_on(net::http_get(url), 3000).ok_or(format!("{url}: timed out"));
    let page = get("https://10.0.2.101/secure")?.map_err(|e| format!("https: {e}"))?;
    let page = String::from_utf8_lossy(&page);
    check!(page.starts_with("HTTP/1.0 200 OK") && page.contains("Hello over TLS"), "page over TLS: {page:?}");
    let wrong_name = get("https://10.0.2.102/")?;
    check!(wrong_name == Err(Error::Tls(TlsFailure::NameMismatch)), "a certificate for another name is refused: {wrong_name:?}");
    let self_signed = get("https://10.0.2.103/")?;
    check!(self_signed == Err(Error::Tls(TlsFailure::UnknownIssuer)), "a self-signed certificate is refused: {self_signed:?}");
    Ok(())
}

fn websocket_codec() -> TestResult {
    use crate::ws::{accept_for, base64, frame, parse_frame, sha1};
    check!(base64(&sha1(b"abc")) == "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=", "SHA-1 of abc");
    check!(base64(&sha1(&[b'a'; 1000])) == "KR6abGaZSUm1e6XmUDYemPw2sbo=", "SHA-1 across blocks");
    check!(accept_for("dGhlIHNhbXBsZSBub25jZQ==") == "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=", "the RFC 6455 handshake example");
    let f = frame(1, b"Hello", [0x37, 0xfa, 0x21, 0x3d]);
    check!(f == [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58], "the RFC 6455 masked frame example");
    let (fin, op, data, used) = parse_frame(&f).ok_or("parse")?.map_err(|e| format!("{e}"))?;
    check!(fin && op == 1 && data == b"Hello" && used == f.len(), "and back");
    let big = alloc::vec![7u8; 70_000];
    let mut server = alloc::vec![0x82, 127];
    server.extend_from_slice(&(big.len() as u64).to_be_bytes());
    server.extend_from_slice(&big);
    check!(matches!(parse_frame(&server), Some(Ok((true, 2, ref d, _))) if *d == big), "64-bit length, unmasked server frame");
    check!(parse_frame(&server[..100]).is_none(), "a partial frame waits for more");
    Ok(())
}

fn http_parsing() -> TestResult {
    use crate::net::parse_response;
    let r = parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-A: b\r\n\r\nhello, and more").ok_or("plain")?;
    check!(r.status == 200 && r.body == b"hello" && r.header("x-a") == Some("b"), "Content-Length and headers");
    let c = parse_response(b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n6;x=y\r\npedia \r\n0\r\n\r\n").ok_or("chunked")?;
    check!(c.status == 404 && c.body == b"Wikipedia ", "chunked body: {:?}", String::from_utf8_lossy(&c.body));
    check!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nff\r\nshort").is_none(), "a cut-off chunk is rejected");
    check!(parse_response(b"SSH-2.0 hello\r\n\r\n").is_none(), "not HTTP");
    Ok(())
}

fn cloud() -> TestResult {
    use crate::{cloud, fs};
    let run = |f: core::pin::Pin<alloc::boxed::Box<dyn core::future::Future<Output = Result<String, cloud::Error>> + Send>>| {
        crate::task::block_on(f, 2000).ok_or_else(|| String::from("timed out"))?.map_err(|e| format!("{e}"))
    };
    check!(matches!(crate::task::block_on(cloud::status(), 300), Some(Err(cloud::Error::NotLinked))), "not linked at first");
    let wrong = crate::task::block_on(cloud::link("NOPE-NOPE", Some("http://10.0.2.104")), 600).ok_or("timed out")?;
    check!(matches!(wrong, Err(cloud::Error::Server(400, _))), "a wrong code is refused");
    let name = run(alloc::boxed::Box::pin(cloud::link("TEST-CODE", Some("http://10.0.2.104"))))?;
    check!(name == "Tal", "linked to the account: {name}");
    // The session is on the disk, but programs can't see it.
    check!(fs::read(".cloud").is_ok_and(|s| s.starts_with(b"http://10.0.2.104\n")), "session saved");
    check!(!fs::list().map_err(|e| format!("{e}"))?.iter().any(|f| f.name == ".cloud"), "and hidden from listings");
    let via_service = crate::services::files_ro_request(b"read .cloud");
    check!(via_service.first() == Some(&1), "the file service won't hand it out");

    let status = run(alloc::boxed::Box::pin(cloud::status()))?;
    check!(status.contains("Tal") && status.contains("2 devices"), "status: {status}");

    fs::write("from-kernel.txt", b"made on the kernel\n").map_err(|e| format!("{e}"))?;
    let report = crate::task::block_on(cloud::sync(), 3000).ok_or("sync timed out")?.map_err(|e| format!("sync: {e}"))?;
    check!(report.uploaded.iter().any(|n| n == "from-kernel.txt"), "the kernel's file went up");
    check!(report.downloaded.iter().any(|n| n == "Kernel/from-the-web.txt"), "the web's file came down, into its folder: {:?}", report.downloaded);
    check!(fs::read("Kernel/from-the-web.txt").map_err(|e| format!("{e}"))? == b"Written in Aevora OS.\n", "with its content");
    let listing = crate::task::block_on(cloud::list(), 600).ok_or("ls timed out")?.map_err(|e| format!("{e}"))?;
    check!(listing.iter().any(|f| f.path == "/from-kernel.txt" && f.size == 19), "the cloud lists it (chunked answer)");
    // Folders travel too.
    fs::write("notes/deep/plan.txt", b"in a folder").map_err(|e| format!("{e}"))?;
    let r = crate::task::block_on(cloud::sync(), 3000).ok_or("sync timed out")?.map_err(|e| format!("{e}"))?;
    check!(r.uploaded.iter().any(|n| n == "notes/deep/plan.txt"), "a file in a folder went up: {:?}", r.uploaded);
    let listing = crate::task::block_on(cloud::list(), 600).ok_or("ls timed out")?.map_err(|e| format!("{e}"))?;
    check!(listing.iter().any(|f| f.path == "/notes/deep/plan.txt"), "under the same path in the cloud");
    let again = crate::task::block_on(cloud::sync(), 3000).ok_or("sync timed out")?.map_err(|e| format!("{e}"))?;
    check!(again.uploaded.is_empty() && again.downloaded.is_empty(), "a second sync has nothing to do");

    // Live: a connection that stays open, changes both ways without `sync`.
    let mut ex = Executor::new();
    ex.add(Task::new("cloud-live", Arc::new(Mutex::new(CapSpace::new())), cloud::live_task()));
    let pump = |ex: &mut Executor, ticks: u64, done: &dyn Fn() -> bool| {
        let deadline = arch::ticks() + ticks;
        while !done() && arch::ticks() < deadline {
            ex.run_until_done(1);
        }
    };
    pump(&mut ex, 600, &|| cloud::live_status().starts_with("connected"));
    check!(cloud::live_status().starts_with("connected"), "live sync connected: {}", cloud::live_status());
    fs::write("live.txt", b"typed in the kernel").map_err(|e| format!("{e}"))?;
    pump(&mut ex, 400, &|| fs::read("echo-live.txt").is_ok());
    check!(fs::read("echo-live.txt").ok().as_deref() == Some(&b"TYPED IN THE KERNEL"[..]), "a local write went up, and the cloud's answer came down by itself");
    fs::delete("live.txt").map_err(|e| format!("{e}"))?;
    pump(&mut ex, 400, &|| fs::read("echo-live.txt").is_err());
    check!(fs::read("echo-live.txt").is_err(), "deletions travel too");
    cloud::set_live(false).map_err(|e| format!("{e}"))?;
    pump(&mut ex, 200, &|| !cloud::live_status().starts_with("connected"));
    check!(cloud::live_status().starts_with("off"), "live sync can be turned off: {}", cloud::live_status());
    drop(ex);

    run(alloc::boxed::Box::pin(async { cloud::unlink().await.map(|_| String::new()) }))?;
    check!(fs::read(".cloud").is_err(), "unlink forgets the session");
    for f in ["from-kernel.txt", "Kernel/from-the-web.txt", "welcome.txt", "notes/deep/plan.txt"] {
        let _ = fs::delete(f);
    }
    Ok(())
}

fn aevora_ai() -> TestResult {
    use crate::{ai, cloud, fs, wm};
    let ask = |q: &str| crate::task::block_on(ai::ask(q.into()), 1500).ok_or_else(|| String::from("timed out"));
    check!(matches!(ask("hello")?, Err(ai::Error::NotLinked)), "not linked: no AI");
    crate::task::block_on(cloud::link("TEST-CODE", Some("http://10.0.2.104")), 600).ok_or("link timed out")?.map_err(|e| format!("link: {e}"))?;
    cloud::set_live(false).map_err(|e| format!("{e}"))?;
    ai::forget();

    let a = ask("hello")?.map_err(|e| format!("{e}"))?;
    check!(a.text == "Hello from the stand-in model (0 earlier answers)." && a.actions.is_empty(), "a plain answer: {:?}", a.text);
    let a = ask("and again")?.map_err(|e| format!("{e}"))?;
    check!(a.text.contains("(1 earlier answers)"), "follow-ups carry the conversation: {:?}", a.text);

    // A tool: the model asks to open the clock; the kernel does it.
    let a = ask("open the clock please")?.map_err(|e| format!("{e}"))?;
    check!(a.actions == ["opened clock"], "the kernel opened it: {:?}", a.actions);
    check!(a.text.starts_with("Done. clock is open"), "and the model heard back: {:?}", a.text);
    if wm::available() {
        drive(300, || wm::app_windows().iter().any(|(_, t)| t == "Clock"));
        check!(wm::app_windows().iter().any(|(_, t)| t == "Clock"), "a Clock window appeared");
    }
    for p in sched::list() {
        if p.name == "clock" {
            sched::kill(p.pid);
            let _ = finished(p.pid);
        }
    }

    let a = ask("save a note for me")?.map_err(|e| format!("{e}"))?;
    check!(a.actions == ["saved notes/from-ai.txt"], "{:?}", a.actions);
    check!(fs::read("notes/from-ai.txt").ok().as_deref() == Some(&b"Remember to water the plants."[..]), "the note is on the disk, in a folder");

    // The model can't reach the kernel's private files.
    let a = ask("read me the secret")?.map_err(|e| format!("{e}"))?;
    check!(a.text.contains("error: that file is private") && !a.text.contains("aev_"), "private files stay private: {:?}", a.text);

    let _ = fs::delete("notes/from-ai.txt");
    ai::forget();
    crate::task::block_on(async { cloud::unlink().await.map(|_| ()) }, 600);
    Ok(())
}

fn mouse_packets() -> TestResult {
    use crate::mouse::{Decoder, Packet};
    let mut d = Decoder::default();
    check!(d.feed(0x00).is_none(), "a byte without the sync bit is skipped");
    check!(d.feed(0x09).is_none() && d.feed(5).is_none(), "packets take three bytes");
    check!(d.feed(3) == Some(Packet { dx: 5, dy: -3, left: true, right: false }), "right and up, left button");
    d.feed(0x38);
    d.feed(0xfb);
    check!(d.feed(0xfe) == Some(Packet { dx: -5, dy: 2, left: false, right: false }), "left and down (negative deltas)");
    Ok(())
}

fn windows() -> TestResult {
    use crate::wm;
    if !wm::available() {
        return Ok(()); // no screen
    }
    let find = |title: &str| wm::app_windows().into_iter().find(|(_, t)| t == title).map(|(id, _)| id);

    let pid = start("sketch", sched::standard_caps())?;
    drive(300, || find("Sketch").is_some_and(|id| wm::pixel(id, 100, 100) == Some(0xf4f5ff)));
    let id = find("Sketch").ok_or("sketch never opened a window")?;
    check!(wm::pixel(id, 100, 100) == Some(0xf4f5ff), "the program drew its paper through its window capability");
    wm::click(id, 100, 100);
    drive(200, || wm::pixel(id, 100, 100) == Some(0x7c8cff));
    check!(wm::pixel(id, 100, 100) == Some(0x7c8cff), "a click went to the program, which drew there");

    let (x, y) = wm::position(id).ok_or("window gone")?;
    wm::drag_title(id, -200, 25);
    check!(wm::position(id) == Some((x - 200, y + 25)), "dragging the title bar moves the window");

    wm::drag_grip(id, 100, 60);
    check!(wm::size(id) == Some((580, 380)), "dragging the corner resizes: {:?}", wm::size(id));
    check!(wm::pixel(id, 100, 100) == Some(0x7c8cff), "the drawing survives the resize");
    drive(200, || wm::pixel(id, 10, 380 - 4) == Some(0xe2e5ff));
    check!(wm::pixel(id, 10, 380 - 4) == Some(0xe2e5ff), "the program heard about it and redrew its bar at the new bottom");
    check!(wm::pixel(id, 540, 100) == Some(0xf4f5ff), "and painted the new space");

    wm::close(id);
    drive(200, || sched::info(pid).is_some_and(|p| !p.state.is_alive()));
    let p = finished(pid);
    check!(matches!(p.state, State::Exited(0)), "sketch quit when its window closed: {}", p.state.label());
    check!(find("Sketch").is_none(), "the window is gone");

    // A window disappears with its program, even if the program never closes it.
    let clock = start("clock", sched::standard_caps())?;
    drive(300, || find("Clock").is_some());
    let cid = find("Clock").ok_or("clock never opened a window")?;
    check!(sched::kill(clock), "clock was running");
    drive(100, || find("Clock").is_none());
    let _ = finished(clock);
    check!(wm::position(cid).is_none(), "killing the program removed its window");
    Ok(())
}

fn editor() -> TestResult {
    use crate::{fs, wm};
    if !wm::available() {
        return Ok(());
    }
    let find = || wm::app_windows().into_iter().find(|(_, t)| t.starts_with("Edit")).map(|(id, _)| id);
    let title = |id: u32| wm::app_windows().into_iter().find(|(i, _)| *i == id).map(|(_, t)| t).unwrap_or_default();
    let pid = start("edit", sched::caps_for("edit"))?;
    drive(300, || find().is_some());
    let id = find().ok_or("edit never opened a window")?;
    wm::click(id, 90, 15); // New
    drive(200, || title(id).contains("untitled-1.txt"));
    check!(title(id) == "Edit — untitled-1.txt •", "New opened an unsaved file: {:?}", title(id));
    for c in "hello".chars() {
        wm::key(id, Key::Char(c));
    }
    wm::key(id, Key::Ctrl('s'));
    drive(200, || fs::read("untitled-1.txt").is_ok_and(|d| d == b"hello"));
    check!(fs::read("untitled-1.txt").ok().as_deref() == Some(&b"hello"[..]), "typed text saved with Ctrl+S (files.write)");
    // The new title follows the save as a separate message: wait for it too.
    drive(200, || title(id) == "Edit — untitled-1.txt");
    check!(title(id) == "Edit — untitled-1.txt", "no longer marked unsaved: {:?}", title(id));

    // The file changes elsewhere (e.g. live sync): the editor shows the new version.
    fs::write_from_sync("untitled-1.txt", b"changed elsewhere").map_err(|e| format!("{e}"))?;
    drive(250, || false);
    wm::key(id, Key::End);
    wm::key(id, Key::Char('!'));
    wm::key(id, Key::Ctrl('s'));
    drive(200, || fs::read("untitled-1.txt").is_ok_and(|d| d.ends_with(b"!")));
    check!(fs::read("untitled-1.txt").ok().as_deref() == Some(&b"changed elsewhere!"[..]), "the editor picked up the outside change: {:?}", fs::read("untitled-1.txt").map(|d| String::from_utf8_lossy(&d).into_owned()));

    wm::close(id);
    drive(200, || sched::info(pid).is_some_and(|p| !p.state.is_alive()));
    let p = finished(pid);
    check!(matches!(p.state, State::Exited(0)), "edit quit with its window: {}", p.state.label());
    let _ = fs::delete("untitled-1.txt");
    Ok(())
}

fn dns_parsing() -> TestResult {
    use crate::net::{parse_dns_answer, Error};
    // Answer for "aevora.dev": a CNAME, then an A record, both using name compression.
    let mut m = alloc::vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 2, 0, 0, 0, 0];
    m.extend_from_slice(b"\x06aevora\x03dev\x00\x00\x01\x00\x01");
    m.extend_from_slice(&[0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 4, 3, b'w', b'w', 0xc0]); // CNAME, 4 bytes of data
    m.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 215, 14]); // A
    check!(parse_dns_answer(&m, 0x1234) == Some(Ok([93, 184, 215, 14])), "A record found after a CNAME");
    check!(parse_dns_answer(&m, 0x9999).is_none(), "answers to other queries are ignored");
    let mut nx = m[..12].to_vec();
    nx[3] = 0x83;
    nx[6..8].copy_from_slice(&[0, 0]);
    nx[4..6].copy_from_slice(&[0, 0]);
    check!(parse_dns_answer(&nx, 0x1234) == Some(Err(Error::NotFound)), "NXDOMAIN means not found");
    check!(parse_dns_answer(&m[..20], 0x1234).is_none(), "a cut-off answer is rejected, not read past");
    Ok(())
}

const TESTS: &[(&str, fn() -> TestResult)] = &[
    ("heap allocations", heap),
    ("physical frames", frames),
    ("interrupts and timer", interrupts),
    ("keyboard decoding", keyboard),
    ("capability rights", capabilities),
    ("IPC between tasks", ipc_between_tasks),
    ("graphical console", console),
    ("user mode program and syscalls", user_mode),
    ("faulting program is isolated", fault_isolation),
    ("no capability, no access", no_capability_no_access),
    ("preemptive scheduling", preemption),
    ("PCI bus scan", pci_bus),
    ("real-time clock", real_time_clock),
    ("virtio entropy driver", entropy_driver),
    ("virtio block driver", block_driver),
    ("file system (AevFS)", file_system),
    ("folders", folders),
    ("upgrade from a version 1 disk", upgrade_from_v1),
    ("files from user mode, read-only", files_from_user_mode),
    ("network: DHCP, ping, TCP + HTTP", network),
    ("DNS answer parsing", dns_parsing),
    ("TLS: https, wrong name, untrusted issuer", tls),
    ("HTTP responses", http_parsing),
    ("WebSocket handshake and frames", websocket_codec),
    ("Aevora Cloud: link, sync, live sync, unlink", cloud),
    ("Aevora AI: answers, tools, privacy", aevora_ai),
    ("mouse packets", mouse_packets),
    ("windows: draw, click, move, close", windows),
    ("text editor (files.write)", editor),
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
