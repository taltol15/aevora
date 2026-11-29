//! User processes, system calls and the preemptive scheduler.
//!
//! A process is a program running in ring 3 in its own address space, with
//! its own capability space. It reaches the rest of the system only through
//! `int 0x80` system calls, and every call that touches an object goes
//! through a handle: no handle, no access.
//!
//! Scheduling is two-level. Kernel tasks (the shell, services, drivers) run
//! on the async executor. When the executor has nothing to do and a process
//! is ready, the kernel hands over the CPU (`int 0x81`). The next timer tick,
//! keyboard interrupt, blocking call or fault brings the CPU back to the
//! kernel, which then picks the next process round-robin. A process that never
//! yields still gets at most one tick (10 ms) at a time.
//!
//! Context switches are copies of [`TrapFrame`]s: every trap saves all
//! registers on a stack, and returning from the trap restores whichever frame
//! is in that slot when the handler finishes. User and kernel code use only
//! general-purpose registers (soft-float targets), so that is the whole state.
use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

use spin::Mutex;

use crate::arch::{self, TrapFrame};
use crate::cap::{self, CapError, CapSpace, Capability, Channel, Object, Rights};
use crate::paging::{self, AddressSpace};
use crate::{elf, kprint, services};

/// Largest buffer one system call may pass.
const MAX_IO: u64 = 68 * 1024;
/// Most handles one process may hold.
const MAX_HANDLES: usize = 256;
/// Output kept per process (the end of it), for `ps` and the self-tests.
const OUTPUT_KEEP: usize = 4096;
/// Finished processes kept around for `ps`.
const KEEP_DEAD: usize = 16;

// System call numbers (see kernel/user/rt).
const SYS_EXIT: u64 = 0;
const SYS_WRITE: u64 = 1;
const SYS_YIELD: u64 = 2;
const SYS_SLEEP: u64 = 3;
const SYS_PID: u64 = 4;
const SYS_SEND: u64 = 5;
const SYS_RECV: u64 = 6;
const SYS_CHANNEL: u64 = 7;
const SYS_DUP: u64 = 8;
const SYS_CLOSE: u64 = 9;
const SYS_UPTIME: u64 = 10;
const SYS_TRY_RECV: u64 = 11;

// Error results (negative).
const E_INVALID_HANDLE: i64 = -1;
const E_MISSING_RIGHTS: i64 = -2;
const E_BAD_ADDRESS: i64 = -3;
const E_FULL: i64 = -4;
const E_NO_SUCH_CALL: i64 = -5;
const E_WRONG_TYPE: i64 = -6;
const E_EMPTY: i64 = -7;

fn error_code(e: CapError) -> i64 {
    match e {
        CapError::InvalidHandle => E_INVALID_HANDLE,
        CapError::MissingRights { .. } | CapError::RightsEscalation => E_MISSING_RIGHTS,
        CapError::Full => E_FULL,
        CapError::WrongType | CapError::Empty => E_WRONG_TYPE,
    }
}

#[derive(Clone)]
pub enum State {
    Ready,
    Sleeping { until: u64 },
    Waiting(Arc<Channel>),
    Exited(i64),
    Faulted(String),
    Killed,
}

impl State {
    pub fn is_alive(&self) -> bool {
        matches!(self, State::Ready | State::Sleeping { .. } | State::Waiting(_))
    }

    pub fn label(&self) -> String {
        match self {
            State::Ready => "running".into(),
            State::Sleeping { .. } => "sleeping".into(),
            State::Waiting(c) => alloc::format!("waiting on \"{}\"", c.name),
            State::Exited(code) => alloc::format!("exited ({code})"),
            State::Faulted(why) => alloc::format!("stopped: {why}"),
            State::Killed => "killed".into(),
        }
    }

    /// One short phrase, for tables.
    pub fn short(&self) -> String {
        match self {
            State::Waiting(_) => "waiting".into(),
            State::Faulted(why) => alloc::format!("stopped ({})", why.split(" on ").next().unwrap_or(why).split(" (").next().unwrap_or(why)),
            other => other.label(),
        }
    }
}

struct Process {
    pid: u64,
    name: String,
    state: State,
    frame: TrapFrame,
    space: Option<AddressSpace>,
    caps: CapSpace,
    cpu_ticks: u64,
    syscalls: u64,
    output: Vec<u8>,
}

impl Process {
    fn runnable(&mut self, now: u64) -> bool {
        match &self.state {
            State::Ready => true,
            State::Sleeping { until } if *until <= now => {
                self.state = State::Ready;
                true
            }
            State::Waiting(c) if c.pending() > 0 => {
                self.state = State::Ready;
                true
            }
            _ => false,
        }
    }

    /// Stop for good: release memory and handles. Never called on the
    /// address space the CPU is using.
    fn end(&mut self, state: State) {
        self.state = state;
        self.space = None;
        self.caps = CapSpace::new();
    }
}

struct Scheduler {
    procs: BTreeMap<u64, Process>,
    /// The process on the CPU, or None while the kernel runs.
    current: Option<u64>,
    /// The kernel's registers while a process runs.
    kernel: Option<TrapFrame>,
    last: u64,
}

static SCHED: Mutex<Scheduler> = Mutex::new(Scheduler { procs: BTreeMap::new(), current: None, kernel: None, last: 0 });
static NEXT_PID: AtomicU64 = AtomicU64::new(1);
static PROGRAMS: Mutex<Vec<(String, &'static [u8])>> = Mutex::new(Vec::new());

/// Kernel code must hold the scheduler lock only with interrupts off.
fn with<R>(f: impl FnOnce(&mut Scheduler) -> R) -> R {
    x86_64::instructions::interrupts::without_interrupts(|| f(&mut SCHED.lock()))
}

// ── Programs and processes (called by kernel code) ─────────────────────────

pub fn register_program(name: &str, image: &'static [u8]) {
    PROGRAMS.lock().push((name.into(), image));
}

pub fn programs() -> Vec<(String, usize)> {
    PROGRAMS.lock().iter().map(|(n, i)| (n.clone(), i.len())).collect()
}

/// The handles a normal program starts with: 1 = console (write),
/// 2 = the clock service, 3 = the entropy service, 4 = the files, read-only,
/// 5 = the window service
/// (write, transfer, duplicate on each service channel).
pub fn standard_caps() -> CapSpace {
    let mut caps = CapSpace::new();
    caps.insert(Capability { object: Object::Console, rights: Rights::WRITE });
    caps.insert(Capability {
        object: Object::Channel(services::CLOCK.clone()),
        rights: Rights::WRITE | Rights::TRANSFER | Rights::DUPLICATE,
    });
    caps.insert(Capability {
        object: Object::Channel(services::RANDOM.clone()),
        rights: Rights::WRITE | Rights::TRANSFER | Rights::DUPLICATE,
    });
    caps.insert(Capability {
        object: Object::Channel(services::FILES_RO.clone()),
        rights: Rights::WRITE | Rights::TRANSFER | Rights::DUPLICATE,
    });
    caps.insert(Capability {
        object: Object::Channel(crate::wm::WINDOWS.clone()),
        rights: Rights::WRITE | Rights::TRANSFER | Rights::DUPLICATE,
    });
    caps
}

/// Extra permissions some programs get, like app permissions in Aevora OS.
/// Everything else gets the standard handles, and `snoop` gets none.
pub const PERMISSIONS: &[(&str, &str)] = &[
    ("edit", "files.write: handle 6, read and write files"),
    ("ask", "ai: handle 7, Aevora AI (it can open programs and write files for you)"),
    ("snoop", "none at all (the untrusted demo)"),
];

/// The handles a program starts with, by the table above.
pub fn caps_for(program: &str) -> CapSpace {
    match program {
        "snoop" => CapSpace::new(),
        "edit" => {
            let mut caps = standard_caps();
            caps.insert(Capability {
                object: Object::Channel(services::FILES.clone()),
                rights: Rights::WRITE | Rights::TRANSFER | Rights::DUPLICATE,
            });
            caps
        }
        "ask" => {
            let mut caps = standard_caps();
            caps.insert_at(
                7,
                Capability { object: Object::Channel(services::AI.clone()), rights: Rights::WRITE | Rights::TRANSFER | Rights::DUPLICATE },
            );
            caps
        }
        _ => standard_caps(),
    }
}

#[derive(Debug)]
pub enum SpawnError {
    NoSuchProgram,
    Load(elf::LoadError),
}

impl core::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            SpawnError::NoSuchProgram => write!(f, "no such program"),
            SpawnError::Load(e) => write!(f, "can't load it: {e:?}"),
        }
    }
}

/// Start a program with the given capabilities. Returns its pid.
pub fn spawn(name: &str, caps: CapSpace) -> Result<u64, SpawnError> {
    let image = PROGRAMS.lock().iter().find(|(n, _)| n == name).map(|(_, i)| *i).ok_or(SpawnError::NoSuchProgram)?;
    let (space, entry) = elf::load(image).map_err(SpawnError::Load)?;
    let (cs, ss) = arch::user_selectors();
    let frame = TrapFrame {
        rip: entry,
        cs,
        rflags: 0x202, // interrupts on
        // As if `_start` had been called: rsp ≡ 8 (mod 16).
        rsp: elf::STACK_TOP - 8,
        ss,
        ..TrapFrame::default()
    };
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    let process = Process { pid, name: name.into(), state: State::Ready, frame, space: Some(space), caps, cpu_ticks: 0, syscalls: 0, output: Vec::new() };
    with(|s| {
        // Forget the oldest finished processes.
        let dead: Vec<u64> = s.procs.values().filter(|p| !p.state.is_alive()).map(|p| p.pid).collect();
        for pid in dead.iter().take(dead.len().saturating_sub(KEEP_DEAD)) {
            s.procs.remove(pid);
        }
        s.procs.insert(pid, process);
    });
    crate::task::notify();
    Ok(pid)
}

pub fn kill(pid: u64) -> bool {
    with(|s| match s.procs.get_mut(&pid) {
        Some(p) if p.state.is_alive() => {
            p.end(State::Killed);
            true
        }
        _ => false,
    })
}

#[derive(Clone)]
pub struct ProcInfo {
    pub pid: u64,
    pub name: String,
    pub state: State,
    pub cpu_ticks: u64,
    pub syscalls: u64,
    pub pages: usize,
    pub handles: usize,
    pub output: Vec<u8>,
}

fn info_of(p: &Process) -> ProcInfo {
    ProcInfo {
        pid: p.pid,
        name: p.name.clone(),
        state: p.state.clone(),
        cpu_ticks: p.cpu_ticks,
        syscalls: p.syscalls,
        pages: p.space.as_ref().map_or(0, |s| s.pages()),
        handles: p.caps.len(),
        output: p.output.clone(),
    }
}

pub fn list() -> Vec<ProcInfo> {
    with(|s| s.procs.values().map(info_of).collect())
}

pub fn info(pid: u64) -> Option<ProcInfo> {
    with(|s| s.procs.get(&pid).map(info_of))
}

/// Forget a finished process.
pub fn reap(pid: u64) {
    with(|s| {
        if s.procs.get(&pid).is_some_and(|p| !p.state.is_alive()) {
            s.procs.remove(&pid);
        }
    })
}

/// Is any process able to run now?
pub fn has_runnable() -> bool {
    let now = arch::ticks();
    with(|s| s.procs.values_mut().any(|p| p.runnable(now)))
}

/// Called by the idle kernel: let processes use the CPU until the next
/// interrupt brings it back.
pub fn run_processes() {
    if has_runnable() {
        unsafe { asm!("int 0x81") };
    }
}

// ── Trap handlers (interrupts are off) ─────────────────────────────────────

/// `int 0x81` from the kernel: switch to the next runnable process, if any.
pub fn kernel_yield(frame: &mut TrapFrame) {
    let mut s = SCHED.lock();
    if s.current.is_some() {
        return;
    }
    let now = arch::ticks();
    let last = s.last;
    let next = {
        let mut ids = s.procs.keys().copied().filter(|&p| p > last).chain(s.procs.keys().copied().filter(|&p| p <= last)).collect::<Vec<_>>();
        ids.retain(|pid| s.procs.get_mut(pid).is_some_and(|p| p.runnable(now)));
        ids.first().copied()
    };
    let Some(pid) = next else { return };
    s.kernel = Some(*frame);
    s.last = pid;
    s.current = Some(pid);
    let p = s.procs.get_mut(&pid).expect("picked");
    *frame = p.frame;
    unsafe { paging::write_cr3(p.space.as_ref().expect("live process has memory").pml4) };
}

/// Save the running process and resume the kernel. If the process is no
/// longer alive, free its memory (after leaving its page tables).
fn switch_to_kernel(s: &mut Scheduler, frame: &mut TrapFrame) {
    let Some(pid) = s.current.take() else { return };
    let kernel = s.kernel.take().expect("kernel frame saved on entry");
    unsafe { paging::write_cr3(paging::kernel_pml4()) };
    if let Some(p) = s.procs.get_mut(&pid) {
        p.frame = *frame;
        if !p.state.is_alive() {
            let state = p.state.clone();
            p.end(state);
        }
    }
    *frame = kernel;
}

/// Timer or keyboard interrupt while a process ran: back to the kernel.
pub fn preempt(frame: &mut TrapFrame) {
    let mut s = SCHED.lock();
    let Some(pid) = s.current else { return };
    if frame.vector == arch::VECTOR_TIMER {
        if let Some(p) = s.procs.get_mut(&pid) {
            p.cpu_ticks += 1;
        }
    }
    switch_to_kernel(&mut s, frame);
}

/// A process caused a CPU exception: stop it.
pub fn fault(frame: &mut TrapFrame, why: String) {
    let mut s = SCHED.lock();
    let Some(pid) = s.current else { return };
    if let Some(p) = s.procs.get_mut(&pid) {
        crate::kcolor!(crate::console::color::WARN, "{} ({}) stopped: {}\n", p.name, p.pid, why);
        p.state = State::Faulted(why);
    }
    switch_to_kernel(&mut s, frame);
}

/// What the system call handler does after a call.
enum After {
    Return(i64),
    /// Leave the CPU; the result (if any) is already in the frame.
    Switch,
}

pub fn syscall(frame: &mut TrapFrame) {
    let mut s = SCHED.lock();
    let Some(pid) = s.current else { return };
    let after = {
        let p = s.procs.get_mut(&pid).expect("current process exists");
        p.syscalls += 1;
        handle(p, frame)
    };
    match after {
        After::Return(v) => frame.rax = v as u64,
        After::Switch => switch_to_kernel(&mut s, frame),
    }
}

fn handle(p: &mut Process, frame: &mut TrapFrame) -> After {
    let (a, b, c, d) = (frame.rdi, frame.rsi, frame.rdx, frame.r10);
    let space = p.space.as_ref().expect("running process has memory");
    let ret = |r: Result<u64, CapError>| After::Return(r.map_or_else(error_code, |v| v as i64));
    match frame.rax {
        SYS_EXIT => {
            p.state = State::Exited(a as i32 as i64);
            After::Switch
        }
        SYS_WRITE => {
            if let Err(e) = p.caps.console(a as u32) {
                return ret(Err(e));
            }
            let Some(bytes) = (c <= MAX_IO).then(|| space.read(b, c as usize)).flatten() else {
                return After::Return(E_BAD_ADDRESS);
            };
            let text = String::from_utf8_lossy(&bytes);
            kprint!("{text}");
            p.output.extend_from_slice(&bytes);
            if p.output.len() > OUTPUT_KEEP {
                p.output.drain(..p.output.len() - OUTPUT_KEEP);
            }
            After::Return(bytes.len() as i64)
        }
        SYS_YIELD => {
            frame.rax = 0;
            After::Switch
        }
        SYS_SLEEP => {
            frame.rax = 0;
            p.state = State::Sleeping { until: arch::ticks() + (a.min(3_600_000) * arch::TIMER_HZ).div_ceil(1000) };
            After::Switch
        }
        SYS_PID => After::Return(p.pid as i64),
        SYS_UPTIME => After::Return(arch::uptime_ms() as i64),
        SYS_SEND => {
            let Some(bytes) = (c <= MAX_IO).then(|| space.read(b, c as usize)).flatten() else {
                return After::Return(E_BAD_ADDRESS);
            };
            let transfer: &[u32] = if d == 0 { &[] } else { &[d as u32] };
            ret(p.caps.send(a as u32, &bytes, transfer).map(|_| 0))
        }
        SYS_RECV | SYS_TRY_RECV => {
            let channel = match p.caps.readable_channel(a as u32) {
                Ok(ch) => ch,
                Err(e) => return ret(Err(e)),
            };
            if c > MAX_IO || !space.write(b, &alloc::vec![0; c as usize]) {
                return After::Return(E_BAD_ADDRESS);
            }
            if channel.pending() == 0 {
                if frame.rax == SYS_TRY_RECV {
                    return After::Return(E_EMPTY);
                }
                // Block, then run `int 0x80` again when a message is there.
                frame.rip -= 2;
                p.state = State::Waiting(channel);
                return After::Switch;
            }
            match p.caps.recv(a as u32) {
                Ok((data, handles)) => {
                    let n = data.len().min(c as usize);
                    space.write(b, &data[..n]);
                    frame.rdx = handles.first().copied().unwrap_or(0) as u64;
                    // Only one handle fits in a reply; close any others.
                    for &h in handles.iter().skip(1) {
                        let _ = p.caps.close(h);
                    }
                    After::Return(n as i64)
                }
                Err(e) => ret(Err(e)),
            }
        }
        SYS_CHANNEL => {
            if p.caps.len() >= MAX_HANDLES {
                return After::Return(E_FULL);
            }
            After::Return(cap::create_channel(&mut p.caps, "user") as i64)
        }
        SYS_DUP => {
            if p.caps.len() >= MAX_HANDLES {
                return After::Return(E_FULL);
            }
            ret(p.caps.duplicate(a as u32, Rights::from_bits(b)).map(|h| h as u64))
        }
        SYS_CLOSE => ret(p.caps.close(a as u32).map(|_| 0)),
        _ => After::Return(E_NO_SUCH_CALL),
    }
}

/// For `ps`: the program's name without a path.
pub fn short_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}
