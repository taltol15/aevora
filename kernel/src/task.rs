//! Tasks: cooperative, async, each with its own capability space.
//!
//! A task is a Rust future. The executor polls tasks round-robin; when none
//! can make progress it halts the CPU until the next interrupt (timer or
//! keyboard), then polls again. Simple, and it uses no CPU while idle.
//! User processes (see [`crate::sched`]) get the CPU when no task can run.
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

use spin::Mutex;

use crate::arch;
use crate::cap::CapSpace;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// Set by any waker: some task asked to be polled again right away.
static WOKEN: AtomicBool = AtomicBool::new(false);

pub struct Task {
    pub id: u64,
    pub name: &'static str,
    pub caps: Arc<Mutex<CapSpace>>,
    future: Pin<Box<dyn Future<Output = ()> + Send>>,
    polls: u64,
}

impl Task {
    pub fn new(name: &'static str, caps: Arc<Mutex<CapSpace>>, future: impl Future<Output = ()> + Send + 'static) -> Task {
        Task { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), name, caps, future: Box::pin(future), polls: 0 }
    }
}

#[derive(Clone)]
pub struct TaskInfo {
    pub id: u64,
    pub name: &'static str,
    pub polls: u64,
    pub handles: usize,
}

/// Snapshot for the `tasks` command.
pub static TASKS: Mutex<Vec<TaskInfo>> = Mutex::new(Vec::new());
static SPAWN_QUEUE: Mutex<Vec<Task>> = Mutex::new(Vec::new());

/// Start a task from inside another task.
#[allow(dead_code)]
pub fn spawn(task: Task) {
    SPAWN_QUEUE.lock().push(task);
}

fn waker() -> Waker {
    fn clone(_: *const ()) -> RawWaker {
        RawWaker::new(core::ptr::null(), &VTABLE)
    }
    fn wake(_: *const ()) {
        WOKEN.store(true, Ordering::Release);
    }
    fn drop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake, drop);
    unsafe { Waker::from_raw(RawWaker::new(core::ptr::null(), &VTABLE)) }
}

pub struct Executor {
    tasks: Vec<Task>,
}

impl Executor {
    pub fn new() -> Self {
        Executor { tasks: Vec::new() }
    }

    pub fn add(&mut self, task: Task) {
        self.tasks.push(task);
    }

    fn poll_all(&mut self) {
        self.tasks.append(&mut SPAWN_QUEUE.lock());
        let waker = waker();
        let mut cx = Context::from_waker(&waker);
        self.tasks.retain_mut(|t| {
            t.polls += 1;
            t.future.as_mut().poll(&mut cx).is_pending()
        });
        let mut info = TASKS.lock();
        info.clear();
        info.extend(self.tasks.iter().map(|t| TaskInfo { id: t.id, name: t.name, polls: t.polls, handles: t.caps.lock().list().count() }));
    }

    /// Run until every task has finished, or `max_ticks` timer ticks pass.
    /// Returns true if all tasks finished.
    pub fn run_until_done(&mut self, max_ticks: u64) -> bool {
        let deadline = arch::ticks() + max_ticks;
        loop {
            self.idle_step();
            if self.tasks.is_empty() && SPAWN_QUEUE.lock().is_empty() {
                return true;
            }
            if arch::ticks() > deadline {
                return false;
            }
        }
    }

    /// Run forever.
    pub fn run(&mut self) -> ! {
        loop {
            self.idle_step();
        }
    }

    fn idle_step(&mut self) {
        let seen = arch::EVENTS.load(Ordering::Acquire);
        WOKEN.store(false, Ordering::Release);
        self.poll_all();
        if WOKEN.load(Ordering::Acquire) {
            return;
        }
        if crate::sched::has_runnable() {
            // Lend the CPU to user processes until the next interrupt.
            crate::sched::run_processes();
            return;
        }
        // Nothing to do: sleep until an interrupt, unless one already arrived.
        x86_64::instructions::interrupts::disable();
        if arch::EVENTS.load(Ordering::Acquire) == seen {
            arch::wait_for_interrupt(); // re-enables interrupts atomically with hlt
        } else {
            x86_64::instructions::interrupts::enable();
        }
    }
}

/// Run one future to completion on a private executor (at boot, in tests).
/// Gives up after `max_ticks` timer ticks.
pub fn block_on<T: Send + 'static>(future: impl Future<Output = T> + Send + 'static, max_ticks: u64) -> Option<T> {
    let out: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
    let slot = out.clone();
    let mut ex = Executor::new();
    ex.add(Task::new("block_on", Arc::new(Mutex::new(CapSpace::new())), async move {
        let v = future.await;
        *slot.lock() = Some(v);
    }));
    ex.run_until_done(max_ticks);
    let v = out.lock().take();
    v
}

/// Wait at least `ms` milliseconds.
pub async fn sleep_ms(ms: u64) {
    let until = arch::ticks() + (ms * arch::TIMER_HZ).div_ceil(1000);
    core::future::poll_fn(|_| if arch::ticks() >= until { Poll::Ready(()) } else { Poll::Pending }).await
}

/// Something happened that a waiting task may care about (e.g. a message was
/// sent): poll everyone again instead of sleeping.
pub fn notify() {
    WOKEN.store(true, Ordering::Release);
}

/// Retry a fallible operation (e.g. a channel receive) until it succeeds.
/// While it fails, the task waits without using the CPU: it is polled again
/// after the next interrupt or `notify()`.
pub async fn until_ok<T, E>(mut f: impl FnMut() -> Result<T, E>) -> T {
    core::future::poll_fn(|_| match f() {
        Ok(v) => Poll::Ready(v),
        Err(_) => Poll::Pending,
    })
    .await
}
