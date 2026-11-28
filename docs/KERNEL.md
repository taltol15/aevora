# Aevora Kernel

The bottom layer of Aevora OS: a small x86_64 kernel written from scratch in Rust (stable toolchain, `no_std`). It boots on real PC firmware (BIOS and UEFI) through the Limine bootloader. It runs programs in user mode, each in its own address space, schedules them preemptively, keeps files on a disk, talks to the network, and reaches hardware through drivers that are ordinary services. Today it runs in QEMU with a graphical console, a shell and self-tests.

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
| `programs` | User programs loaded from the boot disk (`/bin`) |
| `run <program>` | Start a program in ring 3. Waits up to 3 s, then leaves it in the background; `run <program> &` doesn't wait |
| `ps` | Processes: CPU time, system calls, memory pages, handles, state |
| `kill <pid>` | Stop a process; its memory and handles are released |
| `date` | Date and time from the real-time clock (asks the clock service) |
| `lspci` | Devices on the PCI bus |
| `random [n]` | Random bytes from the **entropy service** (virtio-rng driver) |
| `ls`, `cat <f>`, `write <f> <text>`, `rm <f>` | Files on the disk, through the **file service** (AevFS) |
| `net` | Network card, address, gateway and DNS server (from DHCP) |
| `ping <host>` | Four echo requests |
| `host <name>` | Look a name up with DNS |
| `fetch <url>` | Download a web page over TCP (`http://` only) and show it |
| `disk`, `disk read <s>`, `disk write <s> <text>` | The raw **disk service** (virtio-blk driver): size, or one 512-byte sector |
| `mem` | Heap and physical memory use |
| `uptime` | Asks the **clock service** over IPC, using a reply channel the shell creates and passes as a capability |
| `tasks` | Kernel tasks, their poll counts and handle counts |
| `caps` | The shell's own capability table: handles, rights, objects |
| `grant <h> <rwdt>` | Duplicate a handle with fewer rights; the kernel refuses more rights |
| `drop <h>` | Close a handle |
| `selftest` | Run all self-tests live |
| `clear`, `echo`, `reboot`, `halt` | The usual |

### Programs that come with it

| Program | Shows |
|---|---|
| `hello` | Prints through its console handle and asks the clock service the time over IPC |
| `dice` | Rolls two dice with bytes from the hardware entropy driver, reached through handle 3 |
| `files` | Lists the disk and reads `welcome.txt` through handle 4, then tries to write a file. Handle 4 is read-only, so the file service refuses |
| `spinner` | Computes forever and never yields. The shell stays responsive anyway: that's preemption |
| `crash` | Writes to address 0. The kernel stops it; nothing else notices |
| `snoop` | Started with **no capabilities**. It tries to print, to guess handle numbers, to make the kernel copy kernel memory for it, and to read kernel memory itself. All four fail, and the last one stops it |

## Design

```
 ring 3   hello  dice  files  spinner  crash  snoop        one address space each,
          {1 console, 2 clock, 3 random, 4 files read-only}  snoop: {} (nothing)
 ─────────────── int 0x80 system calls, checked against the caller's handles ───────────────
 ring 0   ┌──────────── kernel tasks (async) ─────────────────────────────┐
          │ shell  clock  random  disk  files  files-ro  net  status bar  │
          └───────┬───────────────────────┬───────────────┬───────────────┘
                  │ channels (bytes + capabilities)        │
          sched.rs   processes, syscalls, round-robin preemption (10 ms)
          paging.rs  per-process page tables    elf.rs  program loader
          fs.rs      AevFS on the disk          net.rs  ARP, IPv4, ICMP, UDP, DHCP, DNS, TCP
          virtio.rs  virtqueues, rng + blk + net    pci.rs  bus scan    rtc.rs  CMOS clock
          cap.rs     capabilities, rights, channels, transfer
          task.rs    executor: poll, lend the CPU to processes, else hlt
          memory.rs  frames + 16 MiB heap       arch.rs GDT/TSS/IDT, PIC, PIT
                  Limine (BIOS / UEFI) → kmain, programs loaded as modules
```

### Capabilities

Nothing is reachable by name. A task or process can only use an object through a **handle** in its own capability space, and only with that handle's **rights**:

| Right | Allows |
|---|---|
| `r` read | Receiving from a channel |
| `w` write | Sending to a channel, or printing to the console |
| `d` duplicate | Making another handle to the same object, with **equal or fewer** rights |
| `t` transfer | Giving the handle to another task inside a message (it leaves the sender) |

When the shell (or a program) asks for the time, it:

1. creates a private reply channel;
2. duplicates it as write+transfer only;
3. sends that handle inside the request.

The clock service answers on it and drops it. The service never gets read access to the caller's reply, and the caller never gets read access to the service's requests. This is the same principle as app permissions in Aevora OS, enforced at the lowest level.

### User mode

Each process gets its own 4-level page table. The upper half (kernel code, heap, all physical memory) is shared but mapped **without the user bit**, so ring 3 can't touch it. The lower half holds the program (loaded from a static ELF64 file at 0x400000) and a 64 KiB stack. The ELF loader treats the file as untrusted: every offset and size is checked, segments must stay in user space, and the entry point must be inside the program.

Programs are built in `kernel/user/` (a separate Rust workspace with a tiny runtime, `aevora-rt`) and handed to the kernel by the bootloader as modules. A normal program starts with four handles: 1 the console, 2 the clock service, 3 the entropy service, 4 the files (read-only).

### System calls

`int 0x80`: number in `rax`, arguments in `rdi`, `rsi`, `rdx`, `r10`, result in `rax` (negative = error).

| # | Call | Needs |
|---|---|---|
| 0 | `exit(code)` | — |
| 1 | `write(handle, buf, len)` | a console handle with `w` |
| 2 | `yield()` | — |
| 3 | `sleep(ms)` | — |
| 4 | `pid()` | — |
| 5 | `send(handle, buf, len, transfer)` | `w` on the channel; `t` on the handle being sent |
| 6 | `recv(handle, buf, len)` → length, received handle in `rdx` | `r` on the channel. Blocks until a message arrives |
| 7 | `channel()` → handle | — (at most 256 handles) |
| 8 | `dup(handle, rights)` → handle | `d`, and no new rights |
| 9 | `close(handle)` | — |
| 10 | `uptime()` → ms | — |

Errors: −1 no such handle, −2 missing rights, −3 bad address, −4 full, −5 no such call, −6 wrong kind of object. Every buffer is checked against the process's page table before the kernel copies it (at most 4 KiB per call), so a process can't make the kernel read or write memory the process itself can't reach.

### Scheduling

Two levels. Kernel tasks (the shell, services, drivers) are Rust futures on an async executor. When none can make progress and a process is ready, the kernel lends the CPU with `int 0x81`. The next timer tick (10 ms), keyboard interrupt, blocking call, exit or fault brings it back, and the kernel picks the next process round-robin. A context switch is a copy of the saved register frame plus a CR3 switch. User traps arrive on their own kernel stack, taken from the TSS.

A CPU exception in ring 3 (page fault, invalid opcode, general protection…) stops only that process and frees its memory. The kernel keeps running.

### Drivers as services

| Driver | Hardware | Reached through |
|---|---|---|
| `pci.rs` | PCI configuration space (ports 0xCF8/0xCFC) | `lspci` |
| `virtio.rs` entropy | virtio-rng: random bytes from the host | the **entropy service** channel: `"<n>"` → n bytes |
| `virtio.rs` block | virtio-blk: a disk | the **disk service** channel: `info`, `read <s>`, `write <s> <text>`; and AevFS |
| `virtio.rs` network | virtio-net: an Ethernet card | the network stack and the **net service** |
| `rtc.rs` | CMOS real-time clock | the clock service: `date` |

The virtio drivers share virtqueues with the device in physically contiguous memory. The disk and entropy drivers submit one request at a time and wait for it; the network driver keeps 16 receive buffers posted and collects frames as they arrive. Each driver sits behind a service task. Clients only ever hold a write handle to the service's channel: a program that wasn't given handle 3 can't get random bytes, and no program can reach the raw disk or the network.

`scripts/run.sh` starts QEMU with an entropy source, a virtio disk (`target/disk.img`, 16 MiB, kept between runs) and a virtio network card on QEMU's user-mode network.

### Files: AevFS

A small, flat file system on the virtio disk, in 4 KiB blocks:

```
block 0      superblock: "AEVORAFS", version, size
block 1      allocation bitmap
blocks 2–5   directory: 128 entries (name ≤ 47 bytes, size, modified time, 16 block numbers)
blocks 6…    file data (files up to 64 KiB)
```

A blank disk is formatted at boot and gets a `welcome.txt`. Writes go to fresh blocks first and only then switch the directory entry, so an interrupted write leaves the old file intact. Entries that point outside the data area are ignored rather than trusted.

The **file service** answers `list`, `read`, `write`, `delete` and `df`. It listens on two channels: the shell holds a handle to the full one, and every program gets handle 4 to a **read-only** one, where `write` and `delete` are refused. Same service, different capability, different power.

### Network

The stack is in `net.rs`: Ethernet, ARP (it answers and resolves), IPv4 with checksums, ICMP echo (it answers pings and sends them), UDP, a **DHCP** client that runs at boot, a **DNS** resolver, and a **TCP** client with retransmission, used by `fetch` for HTTP/1.0. Waiting operations are `async`: the net service checks the card each time the executor polls it, so waiting for an answer never blocks the shell or other programs.

Under QEMU's user networking the kernel gets `10.0.2.15`, the gateway `10.0.2.2` answers pings, and DNS goes through `10.0.2.3` to the host's resolver. For the self-test, QEMU forwards `10.0.2.100:80` to `scripts/test-http.sh`, a tiny HTTP responder, so the TCP test needs no internet.

### Interrupts without nightly Rust

Rust's `x86-interrupt` ABI is nightly-only. To stay on stable Rust, the kernel builds its own IDT. Each vector points at a 3-instruction assembly stub. A shared routine saves all registers into a `TrapFrame`, calls one Rust dispatcher, restores them and runs `iretq`. Double faults run on a separate stack (IST) from the TSS.

## Write a program

```rust
// kernel/user/programs/src/bin/greet.rs
#![no_std]
#![no_main]
use aevora_rt::println;

fn main() -> i32 {
    println!("hi from process {}", aevora_rt::pid());
    0
}
aevora_rt::entry!(main);
```

Add a `[[bin]]` entry for it in `kernel/user/programs/Cargo.toml` and its name to `PROGRAMS` in `scripts/build-iso.sh`, then `scripts/run.sh` and type `run greet`.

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
| user mode program and syscalls | `hello` runs in ring 3, prints, asks the clock service over IPC, exits 0; every page is given back |
| faulting program is isolated | `crash` is stopped by a page fault at 0; the kernel carries on |
| no capability, no access | `snoop` prints nothing and is stopped reading kernel memory |
| preemptive scheduling | Two never-yielding `spinner`s both get CPU time; killing them frees their memory |
| PCI bus scan | Devices found, including the host bridge |
| real-time clock | A plausible date and time |
| virtio entropy driver | Random bytes differ between reads; `dice` gets them from user mode |
| virtio block driver | Disk size, the file system's superblock in sector 0, raw sectors written and read back, reads past the end refused |
| file system (AevFS) | 10 000 bytes read back, replacing frees old blocks, survives a remount from disk, bad names and oversized files refused, delete gives the space back |
| files from user mode, read-only | `files` lists and reads; its write is refused and nothing reaches the disk |
| network: DHCP, ping, TCP + HTTP | DHCP gives 10.0.2.15 via 10.0.2.2, the gateway answers ping, a page is fetched over TCP |
| DNS answer parsing | An A record after a CNAME with name compression, NXDOMAIN, foreign answers ignored, truncated answers rejected |

## What's next

1. **Interrupt-driven drivers**, a block cache, and directories in AevFS.
2. **TCP server side and TLS**, so the kernel can talk to Aevora Cloud.
3. **virtio-gpu** and a compositor service, so programs get windows instead of a text console.
4. **SMP:** use every CPU core.
5. **Aevora on Aevora:** run the OS shell on the kernel, with the same Core API the web version uses.
