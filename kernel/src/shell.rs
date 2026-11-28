//! The kernel shell (`aevora$`). Works on the screen and over the serial port.
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use spin::Mutex;

use crate::cap::{CapSpace, Handle, Rights};
use crate::console::{self, color};
use crate::keyboard::Key;
use crate::{arch, input, kcolor, kprint, kprintln, memory, qemu, selftest, services, task};

const HELP: &[(&str, &str)] = &[
    ("help", "this list"),
    ("about", "what Aevora Kernel is"),
    ("mem", "memory: heap and physical frames"),
    ("uptime", "time since boot (asks the clock service over IPC)"),
    ("tasks", "running tasks"),
    ("caps", "this shell's capabilities (handles and rights)"),
    ("grant <h> <rwdt>", "duplicate handle h with fewer rights, e.g. grant 1 w"),
    ("drop <h>", "close a handle"),
    ("selftest", "run the kernel self-tests"),
    ("echo <text>", "print text"),
    ("clear", "clear the screen"),
    ("reboot", "restart the machine"),
    ("halt", "power off (under QEMU)"),
];

fn prompt() {
    kcolor!(color::ACCENT, "aevora");
    kcolor!(color::DIM, "$ ");
}

pub async fn run(caps: Arc<Mutex<CapSpace>>, clock: Handle) {
    banner();
    prompt();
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
                    execute(&cmd, &caps, clock).await;
                    last = cmd;
                }
                line.clear();
                prompt();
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

async fn execute(cmd: &str, caps: &Arc<Mutex<CapSpace>>, clock: Handle) {
    let mut parts = cmd.split_whitespace();
    let name = parts.next().unwrap_or("");
    let args: Vec<&str> = parts.collect();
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
            kcolor!(color::DIM, "  tasks     async cooperative tasks, each with its own capability space\n");
            kcolor!(color::DIM, "  ipc       channels that carry bytes and capabilities\n");
            kcolor!(color::DIM, "  next      user mode, preemption, virtio drivers, running Aevora apps\n");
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
