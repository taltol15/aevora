//! The kernel shell (`aevora$`). Works on the screen and over the serial port.
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use spin::Mutex;

use crate::cap::{CapSpace, Handle, Rights};
use crate::console::{self, color};
use crate::keyboard::Key;
use crate::{arch, input, kcolor, kprint, kprintln, memory, qemu, sched, selftest, services, task};

const HELP: &[(&str, &str)] = &[
    ("help", "this list"),
    ("about", "what Aevora Kernel is"),
    ("mem", "memory: heap and physical frames"),
    ("uptime", "time since boot (asks the clock service over IPC)"),
    ("tasks", "kernel tasks"),
    ("programs", "user programs on the boot disk"),
    ("run <program>", "start a program in user mode (add & to not wait)"),
    ("ps", "user processes"),
    ("kill <pid>", "stop a process"),
    ("caps", "this shell's capabilities (handles and rights)"),
    ("grant <h> <rwdt>", "duplicate handle h with fewer rights, e.g. grant 1 w"),
    ("drop <h>", "close a handle"),
    ("date", "date and time from the real-time clock"),
    ("lspci", "devices on the PCI bus"),
    ("random [n]", "n random bytes from the entropy driver"),
    ("ls [folder]", "files and folders on the disk (AevFS)"),
    ("cd <folder>, pwd", "change or show the current folder (.. goes up)"),
    ("mkdir <folder>", "make a folder"),
    ("cat <file>", "show a file (\"quote\" names with spaces)"),
    ("write <file> <text>", "create or replace a file"),
    ("rm <path>", "delete a file or an empty folder"),
    ("ask <anything>", "Aevora AI: answers, opens programs, writes files (ask /new forgets)"),
    ("cloud …", "Aevora Cloud: link <code>, status, live on|off, ls, get, put, sync, unlink"),
    ("disk [read|write <s> <text>]", "the raw disk: info, or one sector"),
    ("net", "network card and address"),
    ("ping <host>", "send 4 echo requests"),
    ("host <name>", "look up a name with DNS"),
    ("fetch <url>", "download a web page (http:// or https://)"),
    ("selftest", "run the kernel self-tests"),
    ("echo <text>", "print text"),
    ("clear", "clear the screen"),
    ("reboot", "restart the machine"),
    ("halt", "power off (under QEMU)"),
];

fn prompt(cwd: &str) {
    kcolor!(color::ACCENT, "aevora");
    if !cwd.is_empty() {
        kcolor!(color::DIM, ":");
        kcolor!(color::TEXT, "{cwd}");
    }
    kcolor!(color::DIM, "$ ");
}

/// Split a command line into words; "double quotes" keep spaces together.
pub fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(core::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A path typed in the shell, against the current folder. "" is the top.
/// None if it climbs above the top.
pub fn resolve(cwd: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = if path.starts_with('/') { Vec::new() } else { cwd.split('/').filter(|s| !s.is_empty()).collect() };
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// The shell's handles to the system services.
#[derive(Clone, Copy)]
pub struct Services {
    pub clock: Handle,
    pub random: Handle,
    pub disk: Handle,
    pub files: Handle,
    pub net: Handle,
    pub cloud: Handle,
    pub ai: Handle,
}

pub async fn run(caps: Arc<Mutex<CapSpace>>, svc: Services) {
    banner();
    let mut cwd = String::new();
    prompt(&cwd);
    let mut line = String::new();
    let mut last = String::new();
    loop {
        console::with(|c| c.cursor(true));
        let key = input::next_key().await;
        console::with(|c| c.cursor(false));
        match key {
            Key::Char(ch) if line.len() < 200 => {
                line.push(ch);
                kprint!("{ch}");
            }
            Key::Backspace if !line.is_empty() => {
                line.pop();
                console::with(|c| c.backspace());
                crate::serial::_print(format_args!("\x08 \x08"));
            }
            Key::Up if !last.is_empty() => {
                for _ in 0..line.len() {
                    console::with(|c| c.backspace());
                }
                line = last.clone();
                kprint!("{line}");
            }
            Key::Escape => {
                for _ in 0..line.len() {
                    console::with(|c| c.backspace());
                }
                line.clear();
            }
            Key::Enter => {
                kprintln!();
                let cmd = line.trim().to_string();
                if !cmd.is_empty() {
                    execute(&cmd, &caps, svc, &mut cwd).await;
                    last = cmd;
                }
                line.clear();
                prompt(&cwd);
            }
            _ => {}
        }
    }
}

pub fn banner() {
    kcolor!(color::ACCENT, "◆ Aevora Kernel {}\n", env!("CARGO_PKG_VERSION"));
    kcolor!(color::DIM, "A small capability-based kernel in Rust. Type ");
    kcolor!(color::TEXT, "help");
    kcolor!(color::DIM, " to see what it can do.\n\n");
}

fn parse_rights(s: &str) -> Option<Rights> {
    let mut r = Rights::NONE;
    for c in s.chars() {
        r = r | match c {
            'r' => Rights::READ,
            'w' => Rights::WRITE,
            'd' => Rights::DUPLICATE,
            't' => Rights::TRANSFER,
            '-' => Rights::NONE,
            _ => return None,
        };
    }
    Some(r)
}

async fn ask(caps: &Arc<Mutex<CapSpace>>, service: Handle, question: &[u8]) -> Option<Vec<u8>> {
    match services::request(caps, service, question).await {
        Ok(a) => Some(a),
        Err(e) => {
            kcolor!(color::BAD, "  {e}\n");
            None
        }
    }
}

async fn execute(cmd: &str, caps: &Arc<Mutex<CapSpace>>, svc: Services, cwd: &mut String) {
    let clock = svc.clock;
    let words = split_args(cmd);
    let name = words.first().map(String::as_str).unwrap_or("");
    let args: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    match name {
        "help" => {
            for (c, d) in HELP {
                kcolor!(color::TEXT, "  {c:<18}");
                kcolor!(color::DIM, "{d}\n");
            }
        }
        "about" => {
            kprintln!("The bottom layer of Aevora OS, written from scratch in Rust.");
            kcolor!(color::DIM, "  boot      Limine (BIOS + UEFI), 64-bit higher-half kernel\n");
            kcolor!(color::DIM, "  security  capabilities: no global names, rights only narrow\n");
            kcolor!(color::DIM, "  tasks     async kernel tasks, each with its own capability space\n");
            kcolor!(color::DIM, "  programs  ring 3 processes with their own page tables, preempted every 10 ms\n");
            kcolor!(color::DIM, "  ipc       channels that carry bytes and capabilities, also from user mode\n");
            kcolor!(color::DIM, "  drivers   PCI, virtio entropy, disk and network, real-time clock: all services\n");
            kcolor!(color::DIM, "  files     AevFS on the virtio disk; programs get a read-only handle\n");
            kcolor!(color::DIM, "  network   ARP, IPv4, ICMP, UDP, DHCP, DNS, TCP and TLS (fetch https://…)\n");
            kcolor!(color::DIM, "  windows   a compositor and a mouse; each window is a capability\n");
        }
        "mem" => {
            let m = memory::stats();
            kprintln!("  RAM usable    {} MiB", m.usable_bytes / (1024 * 1024));
            kprintln!("  heap          {} KiB used of {} KiB", m.heap_used / 1024, m.heap_size / 1024);
            kprintln!("  frames        {} of {} in use (4 KiB each)", m.frames_allocated, m.frames_total);
        }
        "uptime" => match services::request(caps, clock, b"uptime").await {
            Ok(answer) => kprintln!("  {}  (answered by the clock service over IPC)", String::from_utf8_lossy(&answer)),
            Err(e) => kcolor!(color::BAD, "  {e}\n"),
        },
        "tasks" => {
            for t in task::TASKS.lock().iter() {
                kprintln!("  #{:<3} {:<12} {:>8} polls  {} handles", t.id, t.name, t.polls, t.handles);
            }
        }
        "date" => {
            if let Some(a) = ask(caps, clock, b"date").await {
                kprintln!("  {}", String::from_utf8_lossy(&a));
            }
        }
        "lspci" => {
            kcolor!(color::DIM, "  address  vendor:device  what\n");
            for d in crate::pci::devices() {
                kprintln!("  {:02x}:{:02x}.{}  {:04x}:{:04x}      {}", d.bus, d.slot, d.func, d.vendor, d.device, d.describe());
            }
        }
        "random" => {
            let n = args.first().and_then(|s| s.parse::<usize>().ok()).unwrap_or(16).clamp(1, 256);
            match ask(caps, svc.random, alloc::format!("{n}").as_bytes()).await {
                Some(bytes) if !bytes.is_empty() => {
                    let hex: String = bytes.iter().map(|b| alloc::format!("{b:02x}")).collect();
                    for chunk in hex.as_bytes().chunks(64) {
                        kprintln!("  {}", core::str::from_utf8(chunk).unwrap_or(""));
                    }
                    kcolor!(color::DIM, "  ({n} bytes from the virtio entropy driver, over IPC)\n");
                }
                Some(_) => kcolor!(color::WARN, "  no entropy device (start QEMU with -device virtio-rng-pci)\n"),
                None => {}
            }
        }
        "disk" => {
            let question = match args.first().copied() {
                None => "info".into(),
                Some("read") => alloc::format!("read {}", args.get(1).unwrap_or(&"0")),
                Some("write") if args.len() >= 3 => alloc::format!("write {} {}", args[1], args[2..].join(" ")),
                _ => {
                    kcolor!(color::WARN, "  usage: disk | disk read <sector> | disk write <sector> <text>\n");
                    return;
                }
            };
            let Some(a) = ask(caps, svc.disk, question.as_bytes()).await else { return };
            if args.first() == Some(&"read") && a.len() == crate::virtio::SECTOR {
                let end = a.iter().position(|&b| b == 0).unwrap_or(a.len());
                let text = String::from_utf8_lossy(&a[..end]);
                if text.is_empty() {
                    kcolor!(color::DIM, "  (empty sector)\n");
                }
                for line in text.lines() {
                    kprintln!("  {line}");
                }
            } else {
                kprintln!("  {}", String::from_utf8_lossy(&a));
            }
        }
        "pwd" => kprintln!("  /{cwd}"),
        "cd" | "ls" | "cat" | "write" | "rm" | "mkdir" => {
            let target = match args.first() {
                Some(a) => resolve(cwd, a),
                None if name == "cd" => Some(String::new()),
                None if name == "ls" => Some(cwd.clone()),
                None => {
                    kcolor!(color::WARN, "  usage: {name} <path>{}\n", if name == "write" { " <text>" } else { "" });
                    return;
                }
            };
            let Some(path) = target else {
                kcolor!(color::BAD, "  that goes above the top folder\n");
                return;
            };
            let request: Vec<u8> = match name {
                "cd" | "ls" => alloc::format!("ls {path}").into_bytes(),
                "cat" => alloc::format!("read {path}").into_bytes(),
                "rm" => alloc::format!("delete {path}").into_bytes(),
                "mkdir" => alloc::format!("mkdir {path}").into_bytes(),
                _ => {
                    let mut r = alloc::format!("write {path}\n").into_bytes();
                    r.extend_from_slice(args[1..].join(" ").as_bytes());
                    r.push(b'\n');
                    r
                }
            };
            let Some(reply) = ask(caps, svc.files, &request).await else { return };
            let (status, body) = reply.split_first().unwrap_or((&1, &[]));
            if *status != 0 {
                kcolor!(color::BAD, "  {}\n", String::from_utf8_lossy(body));
                return;
            }
            match name {
                "cd" => *cwd = path,
                "ls" => {
                    let text = String::from_utf8_lossy(body);
                    if text.is_empty() {
                        kcolor!(color::DIM, "  (empty)\n");
                    }
                    for line in text.lines() {
                        let mut f = line.split('\t');
                        let (n, kind, size, t) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or("0"), f.next().and_then(|t| t.parse().ok()).unwrap_or(0));
                        if kind == "dir" {
                            kcolor!(color::ACCENT, "  {n}/\n");
                        } else {
                            let d = crate::rtc::DateTime::from_unix(t);
                            kprintln!("  {n:<30} {size:>6} bytes  {:04}-{:02}-{:02} {:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute);
                        }
                    }
                    if path.is_empty() {
                        if let Some(df) = ask(caps, svc.files, b"df").await {
                            let df = String::from_utf8_lossy(&df[1..]).into_owned();
                            let mut p = df.split(' ');
                            kcolor!(color::DIM, "  {} KiB free of {} KiB\n", p.next().unwrap_or("?"), p.next().unwrap_or("?"));
                        }
                    }
                }
                "cat" => {
                    let text = String::from_utf8_lossy(body);
                    for line in text.lines() {
                        kprintln!("  {line}");
                    }
                }
                _ => kcolor!(color::DIM, "  done\n"),
            }
        }
        "ask" => {
            if args.is_empty() {
                kcolor!(color::WARN, "  usage: ask <anything>, e.g. ask open the clock\n");
                return;
            }
            kcolor!(color::DIM, "  ◆ thinking…\n");
            let Some(reply) = ask(caps, svc.ai, args.join(" ").as_bytes()).await else { return };
            let (status, body) = reply.split_first().unwrap_or((&1, &[]));
            let text = String::from_utf8_lossy(body);
            if *status != 0 {
                kcolor!(color::BAD, "  {text}\n");
                return;
            }
            for line in text.lines() {
                match line.strip_prefix("> ") {
                    Some(action) => kcolor!(color::GOOD, "  ✓ {action}\n"),
                    None => kcolor!(color::ACCENT, "  {line}\n"),
                }
            }
        }
        "cloud" => {
            let request = if args.is_empty() { String::from("help") } else { args.join(" ") };
            if args.first() == Some(&"link") || args.first() == Some(&"sync") {
                kcolor!(color::DIM, "  talking to Aevora Cloud…\n");
            }
            let Some(reply) = ask(caps, svc.cloud, request.as_bytes()).await else { return };
            let (status, body) = reply.split_first().unwrap_or((&1, &[]));
            let text = String::from_utf8_lossy(body);
            if *status != 0 {
                kcolor!(color::BAD, "  {text}\n");
                return;
            }
            for line in text.lines() {
                if let Some((path, size)) = line.split_once('\t') {
                    kprintln!("  {path:<40} {size:>7} bytes");
                } else if line.starts_with("warning") {
                    kcolor!(color::WARN, "  {line}\n");
                } else {
                    kcolor!(color::GOOD, "  {line}\n");
                }
            }
        }
        "net" | "ping" | "host" | "fetch" => {
            let target = args.first().copied().unwrap_or("");
            if name != "net" && target.is_empty() {
                kcolor!(color::WARN, "  usage: {name} <{}>\n", if name == "fetch" { "url" } else { "host" });
                return;
            }
            let rounds = if name == "ping" { 4 } else { 1 };
            for seq in 1..=rounds {
                let q = match name {
                    "net" => "info".into(),
                    "ping" => alloc::format!("ping {target} {seq}"),
                    "host" => alloc::format!("resolve {target}"),
                    _ => alloc::format!("fetch {target}"),
                };
                let Some(reply) = ask(caps, svc.net, q.as_bytes()).await else { return };
                let (status, body) = reply.split_first().unwrap_or((&1, &[]));
                let text = String::from_utf8_lossy(body);
                if *status != 0 {
                    kcolor!(color::BAD, "  {text}\n");
                    if name != "ping" {
                        return;
                    }
                    continue;
                }
                match name {
                    "ping" => {
                        let (ip, ms) = text.split_once(' ').unwrap_or((&text, "?"));
                        // The clock ticks every 10 ms, so that's the finest time we can tell.
                        let time = if ms == "0" { "< 10".into() } else { String::from(ms) };
                        kprintln!("  reply from {ip}: seq {seq}, time {time} ms");
                        task::sleep_ms(500).await;
                    }
                    "host" => kprintln!("  {target} is {text}"),
                    "fetch" => {
                        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                        for (i, line) in head.lines().enumerate() {
                            if i == 0 {
                                kcolor!(color::GOOD, "  {line}\n");
                            } else {
                                kcolor!(color::DIM, "  {line}\n");
                            }
                        }
                        let lines: Vec<&str> = body.lines().collect();
                        for line in lines.iter().take(30) {
                            kprintln!("  {}", line.chars().take(90).collect::<String>());
                        }
                        if lines.len() > 30 {
                            kcolor!(color::DIM, "  … {} more lines ({} bytes in all)\n", lines.len() - 30, body.len());
                        }
                    }
                    _ => {
                        for line in text.lines() {
                            kprintln!("  {line}");
                        }
                    }
                }
            }
        }
        "programs" => {
            let list = sched::programs();
            if list.is_empty() {
                kcolor!(color::DIM, "  no programs were loaded with the kernel\n");
            }
            for (name, size) in list {
                let extra = sched::PERMISSIONS.iter().find(|(n, _)| *n == name).map_or("standard handles 1–5", |(_, p)| *p);
                kprintln!("  {name:<10} {:>6} bytes   {extra}", size);
            }
        }
        "run" => {
            let Some(&name) = args.first() else {
                kcolor!(color::WARN, "  usage: run <program> [&]\n");
                return;
            };
            // Each program gets the handles its permissions allow (see `programs`).
            let caps = sched::caps_for(name);
            let pid = match sched::spawn(name, caps) {
                Ok(pid) => pid,
                Err(e) => {
                    kcolor!(color::BAD, "  {name}: {e}\n");
                    return;
                }
            };
            kcolor!(color::DIM, "  started {name} as process {pid}\n");
            if args.get(1) == Some(&"&") {
                return;
            }
            // Wait up to 3 seconds, then leave it running in the background.
            let deadline = arch::ticks() + 3 * arch::TIMER_HZ;
            loop {
                match sched::info(pid) {
                    Some(p) if p.state.is_alive() => {}
                    Some(p) => {
                        // A fault was already reported when it happened.
                        if !matches!(p.state, sched::State::Faulted(_)) {
                            kcolor!(color::DIM, "  process {pid} {}\n", p.state.label());
                        }
                        return;
                    }
                    None => return,
                }
                if arch::ticks() > deadline {
                    kcolor!(color::DIM, "  {name} keeps running in the background (ps, kill {pid})\n");
                    return;
                }
                task::sleep_ms(20).await;
            }
        }
        "ps" => {
            let list = sched::list();
            if list.is_empty() {
                kcolor!(color::DIM, "  no processes. Try: run hello\n");
                return;
            }
            kcolor!(color::DIM, "  pid  program        cpu  calls  pages handles  state\n");
            for p in list {
                kprintln!(
                    "  {:<4} {:<10} {:>5}ms {:>6} {:>6} {:>7}  {}",
                    p.pid, p.name, p.cpu_ticks * 1000 / arch::TIMER_HZ, p.syscalls, p.pages, p.handles, p.state.short()
                );
            }
        }
        "kill" => match args.first().and_then(|s| s.parse().ok()) {
            Some(pid) if sched::kill(pid) => kprintln!("  killed process {pid}"),
            Some(pid) => kcolor!(color::WARN, "  no running process {pid}\n"),
            None => kcolor!(color::WARN, "  usage: kill <pid>\n"),
        },
        "caps" => {
            kcolor!(color::DIM, "  handle  rights  object\n");
            for (h, c) in caps.lock().list() {
                kprintln!("  {:<7} {:?}    {}", h, c.rights, c.object.describe());
            }
            kcolor!(color::DIM, "  rights: r=read w=write d=duplicate t=transfer\n");
        }
        "grant" => {
            let (Some(h), Some(r)) = (args.first().and_then(|s| s.parse().ok()), args.get(1).and_then(|s| parse_rights(s))) else {
                kcolor!(color::WARN, "  usage: grant <handle> <rights>, e.g. grant 1 w\n");
                return;
            };
            match caps.lock().duplicate(h, r) {
                Ok(new) => kcolor!(color::GOOD, "  new handle {new} with rights {r:?}\n"),
                Err(e) => kcolor!(color::BAD, "  refused: {e}\n"),
            }
        }
        "drop" => match args.first().and_then(|s| s.parse().ok()) {
            Some(h) => match caps.lock().close(h) {
                Ok(()) => kprintln!("  closed handle {h}"),
                Err(e) => kcolor!(color::BAD, "  {e}\n"),
            },
            None => kcolor!(color::WARN, "  usage: drop <handle>\n"),
        },
        "selftest" => {
            let (passed, failed) = selftest::run_all();
            if failed == 0 {
                kcolor!(color::GOOD, "  all {passed} tests passed\n");
            } else {
                kcolor!(color::BAD, "  {failed} of {} tests failed\n", passed + failed);
            }
        }
        "echo" => kprintln!("{}", args.join(" ")),
        "clear" => {
            console::with(|c| c.clear());
        }
        "reboot" => arch::reboot(),
        "halt" => {
            kprintln!("  powering off");
            qemu::exit(qemu::ExitCode::Success)
        }
        other => kcolor!(color::WARN, "  unknown command '{other}'. Type help.\n"),
    }
}
