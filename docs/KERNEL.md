# Aevora Kernel

The bottom layer of Aevora OS: a small x86_64 kernel written from scratch in Rust (stable toolchain, `no_std`). It boots on real PC firmware (BIOS and UEFI) through the Limine bootloader. It runs programs in user mode, each in its own address space, schedules them preemptively, keeps files in folders on a disk, talks to the network over TCP and TLS, syncs files live with your Aevora ID, has Aevora AI built in (Ctrl+K), has a text editor, shows programs in windows you move and resize with the mouse, and reaches hardware through drivers that are ordinary services. Today it runs in QEMU, with a shell in a Terminal window and self-tests.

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

`scripts/build-iso.sh` produces `target/aevora.iso` (about 8 MB), a hybrid BIOS + UEFI image. CI builds it on every change too: download **aevora-kernel-iso** from the run's artifacts.

### On VMware ESXi, and other hardware

The ISO boots in a VMware ESXi virtual machine. Step by step: [Run the Aevora Kernel on VMware ESXi](https://aevora-site-production.up.railway.app/kb/esxi/). In short: Guest OS **Other (64-bit)**, an **E1000** or **E1000E** network adapter, the disk on a **SATA** controller, Secure Boot off.

Besides virtio (QEMU), the kernel drives what VMware and most PCs have:

| Hardware | Driver |
|---|---|
| SATA disks on an AHCI controller | `ahci.rs` (no disk at all: an 8 MiB RAM disk until power-off) |
| Intel E1000 (82540EM, 82545EM) and E1000E (82574L) network cards | `e1000.rs` |
| Random numbers without virtio-rng | the CPU's RDRAND, or else timing jitter (weaker; the boot log says so) |
| Interrupts under any firmware | the local APIC set to "virtual wire" |
| Device registers above RAM | mapped uncached at boot (`paging::map_mmio`) |
| Switching off (`halt`) | ACPI S5, from the FADT and the DSDT's `\_S5` |

`AEVORA_HW=vmware scripts/run.sh` runs QEMU with hardware like an ESXi VM (a q35 machine, AHCI, an e1000 card, the VMware display adapter, no virtio), and CI runs every self-test that way too, plus E1000E under UEFI.

A real PC is likely to work too, as long as it still offers a PS/2 keyboard (most firmware emulates one for USB keyboards) and has a SATA disk and an Intel network card. VMXNET 3, NVMe and SCSI controllers are next.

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
| `ls [folder]`, `cd <folder>`, `pwd`, `mkdir <folder>` | Folders on the disk (AevFS). Paths are relative to the current folder; `..` goes up; `"quotes"` keep spaces |
| `cat <f>`, `write <f> <text>`, `rm <path>` | Files, through the **file service**. `rm` removes a file or an empty folder |
| `ask <anything>` | **Aevora AI**: answers, and can open programs and write files for you (`ask /new` starts over) |
| `net` | Network card, address, gateway and DNS server (from DHCP) |
| `ping <host>` | Four echo requests |
| `host <name>` | Look a name up with DNS |
| `fetch <url>` | Download a web page over TCP, `http://` or `https://` (TLS, certificate checked) |
| `cloud link <code> [server]` | Link this machine to your Aevora ID with a one-time code from Aevora OS (Account → Link a device) |
| `cloud status`, `cloud ls` | Who you're signed in as; the files in your account |
| `cloud live [on\|off]` | Live sync (on after linking): changes flow both ways as they happen |
| `cloud sync` | A one-off two-way sync between the disk and the account |
| `cloud folder [/path]` | Which account folder the disk mirrors: the whole account (`/`) for new links |
| `cloud get <path> [name]`, `cloud put <name> [path]` | Copy one file down or up |
| `cloud unlink` | Sign this machine out |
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
| `clock` | A window with the time, from the real-time clock. Click **Clock** in the top bar |
| `sketch` | A window to draw in with the mouse; keys `r g b y w` pick colors, `c` clears. Click **Sketch** in the top bar |
| `edit` | A text editor in a window. Click **Edit** in the top bar. It's the one program with the `files.write` permission |
| `ask` | Aevora AI in a window. Press **Ctrl+K** anywhere, or click **Ask** in the top bar. It's the one program with the `ai` permission |

### Permissions

Like app permissions in Aevora OS, each program starts with the handles its entry in a table allows (`programs` shows them):

| Program | Gets |
|---|---|
| most | 1 console, 2 clock, 3 random, 4 files (read-only), 5 windows |
| `edit` | the same, plus **6: files, read and write** |
| `ask` | the same, plus **7: Aevora AI** (which can open programs and write files for you) |
| `snoop` | nothing at all |
| `spinner` | Computes forever and never yields. The shell stays responsive anyway: that's preemption |
| `crash` | Writes to address 0. The kernel stops it; nothing else notices |
| `snoop` | Started with **no capabilities**. It tries to print, to guess handle numbers, to make the kernel copy kernel memory for it, and to read kernel memory itself. All four fail, and the last one stops it |

## Design

```
 ring 3   hello  dice  files  clock  sketch  spinner  crash  snoop     one address space each,
          {1 console, 2 clock, 3 random, 4 files read-only, 5 windows}  snoop: {} (nothing)
 ─────────────── int 0x80 system calls, checked against the caller's handles ───────────────
 ring 0   ┌──────────── kernel tasks (async) ─────────────────────────────┐
          │ shell  clock  random  disk  files  files-ro  net  windows  bar │
          └───────┬───────────────────────┬───────────────┬───────────────┘
                  │ channels (bytes + capabilities)        │
          sched.rs   processes, syscalls, round-robin preemption (10 ms)
          paging.rs  per-process page tables    elf.rs  program loader
          wm.rs      compositor + window service    mouse.rs  PS/2 mouse
          fs.rs      AevFS on the disk          net.rs  ARP, IPv4, ICMP, UDP, DHCP, DNS, TCP
          tls.rs     TLS 1.3/1.2 (rustls, no_std) over the kernel's TCP
          cloud.rs   Aevora ID link, sync, live sync  font.rs  Inter + JetBrains Mono (fontdue)
          ws.rs      WebSocket client (RFC 6455)     tls.rs  persistent TLS streams
          ai.rs      Aevora AI: relay requests + kernel tools
          virtio.rs  virtqueues, rng + blk + net    pci.rs  bus scan    rtc.rs  CMOS clock
          cap.rs     capabilities, rights, channels, transfer
          task.rs    executor: poll, lend the CPU to processes, else hlt
          memory.rs  frames + 64 MiB heap       arch.rs GDT/TSS/IDT, PIC, PIT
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

Programs are built in `kernel/user/` (a separate Rust workspace with a tiny runtime, `aevora-rt`) and handed to the kernel by the bootloader as modules. A normal program starts with five handles: 1 the console, 2 the clock service, 3 the entropy service, 4 the files (read-only), 5 the window service.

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
| 11 | `try_recv(handle, buf, len)` | like `recv`, but returns −7 (empty) instead of waiting |

Buffers are at most 68 KiB, so a whole file fits in one message.

Errors: −1 no such handle, −2 missing rights, −3 bad address, −4 full, −5 no such call, −6 wrong kind of object, −7 nothing waiting. Every buffer is checked against the process's page table before the kernel copies it (at most 4 KiB per call), so a process can't make the kernel read or write memory the process itself can't reach.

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
| `mouse.rs` | PS/2 mouse (IRQ 12) | the window manager |

The virtio drivers share virtqueues with the device in physically contiguous memory. The disk and entropy drivers submit one request at a time and wait for it; the network driver keeps 16 receive buffers posted and collects frames as they arrive. Each driver sits behind a service task. Clients only ever hold a write handle to the service's channel: a program that wasn't given handle 3 can't get random bytes, and no program can reach the raw disk or the network.

`scripts/run.sh` starts QEMU with an entropy source, a virtio disk (`target/disk.img`, 16 MiB, kept between runs) and a virtio network card on QEMU's user-mode network.

### Files: AevFS

A small file system with folders on the virtio disk, in 4 KiB blocks (version 2):

```
block 0       superblock: "AEVORAFS", version, size
block 1       allocation bitmap
blocks 2–17   directory: 256 entries (path ≤ 160 bytes, folder flag, size, modified time, 16 block numbers)
blocks 18…    file data (files up to 64 KiB)
```

Each entry holds a whole path, like `notes/todo.txt`, the same way Aevora Sync keeps a flat map of paths. A folder exists because files are in it, or because `mkdir` made an entry for an empty one. Names can have spaces, so files from Aevora OS ("Welcome to Aevora.md") fit as they are. Paths can't have empty, `.` or `..` parts; a file can't stand where a folder is, or the other way round; only empty folders can be removed.

A blank disk is formatted at boot and gets a `welcome.txt`. A **version 1 disk** (from Aevora 0.7 to 1.0, without folders) is upgraded when it's mounted: its files are read into memory, the disk is reformatted, and they're written back, so nothing is lost. Writes go to fresh blocks first and only then switch the directory entry, so an interrupted write leaves the old file intact. Entries that point outside the data area are ignored rather than trusted.

The **file service** answers `list`, `ls <folder>`, `read`, `write`, `delete`, `mkdir` and `df`. It listens on two channels: the shell holds a handle to the full one, and every program gets handle 4 to a **read-only** one, where `write`, `delete` and `mkdir` are refused. Same service, different capability, different power.

### Network

The stack is in `net.rs`: Ethernet, ARP (it answers and resolves), IPv4 with checksums, ICMP echo (it answers pings and sends them), UDP, a **DHCP** client that runs at boot, a **DNS** resolver, and a **TCP** client with retransmission, used by `fetch` for HTTP/1.0. Waiting operations are `async`: the net service checks the card each time the executor polls it, so waiting for an answer never blocks the shell or other programs.

Under QEMU's user networking the kernel gets `10.0.2.15`, the gateway `10.0.2.2` answers pings, and DNS goes through `10.0.2.3` to the host's resolver. For the self-test, QEMU forwards `10.0.2.100:80` to `scripts/test-http.sh`, a tiny HTTP responder, so the TCP test needs no internet.

### TLS

`fetch https://…` runs TLS over the kernel's own TCP. The protocol is [rustls](https://github.com/rustls/rustls) in `no_std` mode, with the portable RustCrypto primitives (the kernel is built without SSE, so the crypto crates are told to use their plain-integer code paths). The kernel provides the rest:

- **Trust:** Mozilla's root certificates (`webpki-roots`), compiled in. `net` shows how many.
- **Time:** certificates are checked against the real-time clock.
- **Randomness:** keys come from the virtio entropy driver, with the CPU's RDRAND as a fallback.

rustls's "unbuffered" API leaves all I/O to the caller, which fits a kernel: rustls says what to send and when it needs more bytes, and the network service moves them.

The self-test boots with a throwaway certificate authority made by `scripts/make-test-certs.sh`. That CA is a boot module of the **self-test ISO only**, never of the normal one. QEMU forwards three addresses to `scripts/test-https.py`, a TLS server that runs over stdin/stdout. `10.0.2.101` must work, `10.0.2.102` presents a certificate for another name and must be refused, and `10.0.2.103` is self-signed and must be refused.

### Aevora Cloud

The kernel is a device on your Aevora ID, like a laptop or a phone.

1. In Aevora OS, open **Account → Link a device** and get a code.
2. In the kernel: `cloud link ABCD-1234`. The kernel trades the code for a session of its own (`/api/id/link/claim`) and shows up in your device list as "Aevora Kernel".
3. **Live sync** starts by itself. The kernel keeps a WebSocket open to the cloud (`/api/files/live`, over TLS). Every write and delete on the disk goes up as it happens, and every change made on another device comes down, deletions included. `cloud status` says what it's doing, and `cloud live off` stops it. If the connection drops, it reconnects, waiting 2 seconds at first and up to a minute.

**What it mirrors.** A new link mirrors the whole account: the disk's folders are the account's folders, so the kernel sees everything, and a file the kernel writes in `notes/` appears in `/notes` on every device. `cloud folder /Kernel` limits it to one folder (machines linked before folders existed keep `/Kernel`). Empty folders aren't synced; the account only has files.

When the connection opens, the cloud sends a snapshot of the mirrored folder, and the kernel merges it with the disk. Files on one side only are copied over; files on both sides that differ go the way of the newer one. `cloud sync` does the same merge on demand. Only text files go up.

The cloud side is a thin layer over the account's live sync document, the same one every device shares through Aevora Sync. A file the kernel writes appears at once in the Files app of every signed-in device, and edits from there show up in the kernel's editor:

![The kernel's editor and Aevora OS in the browser, showing the same file](screenshots/kernel-cloud.png)

The live protocol is JSON over the WebSocket: the server sends `{"type":"snapshot","files":[…]}` and then `put` / `delete` messages, and the kernel sends `put` and `delete`. The server never echoes a change back to the device that made it. Files written because of a message from the cloud aren't logged as local changes, so nothing loops.

**Where the session lives.** The token is kept on the disk in `.cloud`. Names starting with `.` are the kernel's own: the file service never lists, reads or changes them, so no program can read the token, even through its file handle. Linking to an `http://` server works, for a cloud on your own network, with a warning, since the token then travels unencrypted.

The default server is the public Aevora Cloud; `cloud link <code> https://your-server` picks another. The self-test uses `scripts/test-cloud.py`, a stand-in that speaks just enough of the API, at `10.0.2.104` over QEMU's guestfwd, including the live protocol. It echoes each file the kernel sends back as `echo-<name>`, so the test can see both directions.

### Aevora AI

Press **Ctrl+K** anywhere (or click **Ask**) and type, or use `ask` in the shell. The kernel sends the question to the **Aevora AI relay** of the cloud it's linked to (`/api/ai/aevora/v1/messages`, the shape of Anthropic's Messages API). The relay holds the provider key, picks the real model for the `aevora-smart` tier, and counts the person's allowance; the kernel only ever has its own session.

The model can act through five tools, and nothing else:

| Tool | Does |
|---|---|
| `open_program` | Open edit, clock, sketch, hello, dice or files |
| `list_files`, `read_file` | Look at the disk |
| `write_file` | Create or replace a text file (folders as needed); with live sync, it reaches the other devices |
| `system_info` | Date, uptime, memory, processes, network, cloud, disk |

Paths that are private to the kernel (like the cloud session in `.cloud`) are refused, whatever the model asks for, and there's no tool that runs commands. Whatever the kernel did is listed with the answer (`✓ saved notes/plants.txt`).

Requests are plain Messages API calls: the kernel's tools, `output_config.effort: "low"` for quick answers, no streaming. When the model uses tools, the kernel runs them, sends every result back in one message, and passes the model's turn back unchanged, thinking blocks included. A refusal is reported as one. The last few questions and answers go along for follow-ups; `ask /new` starts over.

![Aevora AI in the kernel](screenshots/kernel-ai.png)

The self-test uses a scripted stand-in model in `scripts/test-cloud.py`, which checks each request the way the API would (an Aevora tier, no streaming, the kernel's tools, the thinking block passed back).

### Edit

A text editor in a window, and an example of a program with more permission than the rest. It lists the files on the disk; click one to open it, or **New**. Type, move with the arrows, Home and End, or click to place the cursor. **Ctrl+S** saves, and **Esc** saves and goes back to the list.

While a file is open with no unsaved changes, the editor checks the disk every second. Combined with live sync, an edit made in Aevora OS in the browser shows up in the kernel's editor within a moment.

### Windows

The screen is composed in RAM: wallpaper, windows back to front, the top bar, the pointer. Only the changed area is copied to the framebuffer. The shell runs in the **Terminal** window, and the top bar has launchers for Clock and Sketch.

Text uses real fonts, rasterized with anti-aliasing by [fontdue](https://github.com/mooman219/fontdue) and cached per size: **Inter** for the interface and **JetBrains Mono** for the terminal. Both are compiled into the kernel; their licenses are in `kernel/fonts/`.

- **Mouse:** click a window to bring it forward and give it the keyboard. Drag a title bar to move the window; the × closes a program's window. Drag the grip in the bottom-right corner to resize: the Terminal keeps its text, and programs get a `resize` event to redraw.
- **A window is a capability.** A program sends `create W H title` to the **window service** (handle 5), along with a write handle to its own event channel. The answer carries a write handle to a new, private **draw channel**. Holding that handle is the only way to draw in that window. The program's keys and clicks come back on its event channel.
- **Lifetime:** when a program ends, its handle to the draw channel goes away, and the window manager removes the window.

Drawing is lines of text, many per message:

```
clear RRGGBB
rect X Y W H RRGGBB
text X Y RRGGBB SCALE some text      (SCALE 1–6: 12 to 52 px)
ctext CX Y RRGGBB SCALE some text    (centred on CX)
mtext X Y RRGGBB some text           (monospace, on a 9 × 20 px grid)
title some title
```

Events: `key <char>` (or `key enter`, `key backspace`, `key escape`, `key left`/`right`/`up`/`down`, `key home`/`end`/`delete`, `key ctrl+s`…), `click X Y`, `drag X Y` (the mouse moving with the button down), `resize W H`, `close`. In Rust, `aevora_rt::gui::Window` wraps all of this:

```rust
let win = Window::create(320, 200, "Hello")?;
win.draw(b"clear 12142a\ntext 20 20 eef0ff 3 Hi!\n")?;
while let Some(event) = win.wait_event() {
    if event == Event::Close { break; }
}
```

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
| keyboard decoding | Letters, Shift, symbols, Enter, Backspace, extended arrows, Ctrl+letter |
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
| TLS: https, wrong name, untrusted issuer | A page over TLS from a server signed by the test CA; a certificate for another name and a self-signed one are both refused |
| HTTP responses | Content-Length, headers, chunked bodies, cut-off chunks and non-HTTP rejected |
| WebSocket handshake and frames | SHA-1 and Base64; the handshake and masked-frame examples from RFC 6455; 64-bit lengths; partial frames wait |
| Aevora Cloud: link, sync, live sync, unlink | A wrong code is refused; linking saves a session no program can read; sync sends the kernel's file up and brings the web's file down; a second sync has nothing to do; live sync connects, a local write goes up and the answer comes down by itself, deletions travel, it can be turned off; unlink forgets the session |
| mouse packets | Sync bit, three-byte packets, negative movement, buttons |
| folders | Implied and empty folders, deep paths, listings, every rule (no `..`, file vs folder, non-empty folders stay), names with spaces, remount |
| upgrade from a version 1 disk | A disk written the 0.7–1.0 way is upgraded with every file, a private one included |
| Aevora AI: answers, tools, privacy | Not linked: no AI; an answer; a follow-up carries the conversation; the model opens the clock and writes a note through tools; it can't read the kernel's private files |
| text editor (files.write) | `edit` makes a new file, types, saves with Ctrl+S, picks up a change made elsewhere, and quits with its window |
| windows: draw, click, move, resize, close | `sketch` draws through its window capability, a click reaches it and it draws there, dragging the title bar moves the window, resizing keeps the drawing and the program repaints, closing it ends the program, and killing `clock` removes its window |

## What's next

1. **Interrupt-driven drivers** and a block cache.
2. **SMP:** use every CPU core.
3. **Bigger files** (indirect blocks) and binary files in sync.
4. **Aevora on Aevora:** run the OS shell on the kernel, with the same Core API the web version uses.
