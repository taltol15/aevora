# Aevora Kernel

The bottom layer of Aevora OS: a small x86_64 kernel written from scratch in Rust (stable toolchain, `no_std`). It boots on real PC firmware (BIOS and UEFI) through the Limine bootloader. Today it runs in QEMU with a graphical console, a shell, services and the self-tests.

![Aevora Kernel](screenshots/kernel.png)

## Try it

```bash
cd kernel
rustup target add x86_64-unknown-none
sudo apt install qemu-system-x86 xorriso ovmf     # or your OS's equivalents

scripts/run.sh               # boot in a QEMU window (the shell also answers on this terminal)
scripts/run.sh headless      # serial console only
scripts/run.sh selftest      # run the self-tests; exit code 0 = all passed
AEVORA_UEFI=1 scripts/run.sh selftest   # same, booting through UEFI firmware
```

`scripts/build-iso.sh` produces `target/aevora.iso`, a hybrid BIOS + UEFI image. You can also write it to a USB stick and boot a PC with it. That's experimental: the kernel uses the legacy PS/2 keyboard and PIC, which many modern machines emulate but not all.

## The shell

| Command | Does |
|---|---|
| `help`, `about` | What's available, what this is |
| `mem` | Heap and physical memory use |
| `uptime` | Asks the **clock service** over IPC, using a reply channel the shell creates and passes as a capability |
| `tasks` | Running tasks, their poll counts and handle counts |
| `caps` | The shell's own capability table: handles, rights, objects |
| `grant <h> <rwdt>` | Duplicate a handle with fewer rights; the kernel refuses more rights |
| `drop <h>` | Close a handle |
| `selftest` | Run all self-tests live |
| `clear`, `echo`, `reboot`, `halt` | The usual |

## Design

```
 ┌──────────── tasks (async, cooperative) ────────────┐
 │  shell          clock service        status bar    │   each task owns a CapSpace:
 │  caps: {1: clock -wdt}   caps: {1: clock r---}     │   handle → (object, rights)
 └───────────────┬───────────────────────┬────────────┘
                 │  channels (bytes + capabilities)
 ┌───────────────┴───────────────────────┴────────────┐
 │ cap.rs     capabilities, rights, channels, transfer │
 │ task.rs    executor: poll, then hlt until interrupt │
 │ memory.rs  frame allocator + 16 MiB heap (via HHDM) │
 │ arch.rs    GDT/TSS, IDT + asm stubs, PIC, PIT 100Hz │
 │ console.rs framebuffer UI   serial.rs  COM1         │
 └─────────────────────────────────────────────────────┘
                 Limine (BIOS / UEFI) → kmain
```

### Capabilities

Nothing is reachable by name. A task can only use an object through a **handle** in its own capability space, and only with that handle's **rights**:

| Right | Allows |
|---|---|
| `r` read | Receiving from a channel |
| `w` write | Sending to a channel |
| `d` duplicate | Making another handle to the same object, with **equal or fewer** rights |
| `t` transfer | Giving the handle to another task inside a message (it leaves the sender) |

When the shell asks for the time, it:

1. creates a private reply channel;
2. duplicates it as write+transfer only;
3. sends that handle inside the request.

The clock service answers on it and drops it. The service never gets read access to the shell's reply, and the shell never gets read access to the service's requests. This is the same principle as app permissions in Aevora OS, enforced at the lowest level.

### Interrupts without nightly Rust

Rust's `x86-interrupt` ABI is nightly-only. To stay on stable Rust, the kernel builds its own IDT. Each vector points at a 3-instruction assembly stub. A shared routine saves all registers into a `TrapFrame`, calls one Rust dispatcher, restores them and runs `iretq`. Double faults run on a separate stack (IST) from the TSS.

### Tasks

Tasks are Rust futures. The executor polls them. When nothing can make progress it runs `hlt`, so the CPU sleeps until the next timer or keyboard interrupt. Sending a message wakes waiting tasks immediately.

### Self-tests

`aevora.selftest` on the kernel command line runs the tests on the real (virtual) machine and reports through QEMU's `isa-debug-exit` device. CI runs them on every push, under both BIOS and UEFI:

| Test | Checks |
|---|---|
| heap allocations | Vec, Box, BTreeMap; memory is returned |
| physical frames | Unique, page-aligned, zeroed, contents survive, freed frames reused |
| interrupts and timer | `int3` is handled and returns; timer ticks arrive |
| keyboard decoding | Letters, Shift, symbols, Enter, Backspace, extended arrows |
| capability rights | No escalation, read-only can't send, write-only can't receive, capacity, transfer needs `t` and moves the handle |
| IPC between tasks | A real service task answers a client over a transferred reply channel; handles are cleaned up |
| graphical console | The console initialised with a usable size |

## What's next

1. **User mode:** ring 3 tasks in their own address spaces (page tables per task), and system calls for the capability operations.
2. **Preemption:** a timer-driven scheduler with saved register contexts.
3. **Drivers as services:** virtio-net, virtio-blk and virtio-gpu, each a task that holds only the capabilities its device needs.
4. **Aevora on Aevora:** run the OS shell (a browser engine, or a native port of the shell's rendering) on the kernel, with the same Core API the web version uses.
