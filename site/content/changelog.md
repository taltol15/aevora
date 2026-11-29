---
title: Changelog
description: What's new in each version of Aevora.
---
# Changelog

## 1.2 “Metal”
- **Runs on VMware ESXi.** New drivers for the hardware VMs and most PCs have: SATA disks (AHCI), Intel E1000 and E1000E network cards, and the VMware display. See [Run the Aevora Kernel on VMware ESXi](/kb/esxi/).
- **Works on more firmware.** Interrupts are set up through the local APIC, so they arrive even when the firmware leaves things differently than QEMU does.
- **`halt` switches the machine off** through ACPI, on VMware, real PCs and QEMU.
- **Random numbers without virtio**: from the CPU's RDRAND, or as a last resort from timing jitter (the kernel says when).
- No disk it can drive? The kernel uses 8 MiB of memory instead, so files, the cloud link and Aevora AI still work until it's switched off.
- A smaller ISO (about 8 MB), built by CI on every change.
- The self-tests now also run on VMware-like hardware and with an E1000E card under UEFI: 29 tests in four setups.

## 1.1 “Ask”
- **Aevora AI in the kernel.** Press Ctrl+K anywhere and ask. It answers, and it can do things for you: open a program, save a note, look through your files, check the system. Whatever it did is listed with the answer. It uses your Aevora ID's AI allowance; no key needed.
- **Folders.** The kernel's disk has folders now: `cd`, `mkdir`, `ls`, and names with spaces. Disks from earlier versions are upgraded automatically, with every file kept.
- **Your whole account.** New links mirror all your files, folders included, instead of only one folder.
- AI is a permission too: only the Ask window has it.
- 29 kernel self-tests on every change, on BIOS and UEFI.

## 1.0 “Live”
- **Live sync.** Once linked, the kernel keeps a live connection to Aevora Cloud. A file you write in the kernel appears on your other devices as you save it, and changes from them, deletions too, arrive in the kernel by themselves. No sync command needed.
- **Edit, a text editor.** Open it from the kernel's top bar. Type, move around with the arrows, and save with Ctrl+S. If the file changes on another device while it's open, the editor shows the new version.
- **Permissions for programs.** Like apps in Aevora OS, each program gets only what it needs. Edit is the one program allowed to change files, and `programs` lists who gets what.
- Under the hood: several network connections at once, long-lived TLS connections, and a WebSocket client.
- 26 kernel self-tests on every change, on BIOS and UEFI, and new cloud tests for the live protocol.

## 0.9 “Together”
- **The kernel joins your Aevora ID.** Make a code in Aevora OS (Account → Link a device), type `cloud link <code>` in the kernel, and it becomes one of your devices. `cloud sync` moves files both ways, and they show up in the Files app on your other devices right away.
- **The session stays private.** The kernel keeps it in a file no program can read.
- **Real fonts.** The kernel now draws text with Inter and JetBrains Mono, smooth instead of blocky, and fits more in the terminal.
- **Resizable windows.** Drag a window's corner. The terminal keeps its text, and the clock grows with its window.
- Aevora Cloud has a files API, so devices that don't speak Aevora Sync can still reach your files.
- 24 kernel self-tests on every change, on BIOS and UEFI.

## 0.8 “Windows”
- **Windows and a mouse.** The kernel now has a desktop. The shell runs in a Terminal window, programs open their own windows, and you can move, focus and close them with the mouse. Two new programs show it off: a live **Clock** and **Sketch**, for drawing. Start them from the top bar.
- **Each window is a permission.** A program can draw only in windows it was given, and its window disappears when it ends.
- **Secure downloads.** `fetch` opens `https://` pages. The kernel checks the site's certificate against the same trusted authorities as web browsers, using its own clock and random-number source.
- 22 kernel self-tests on every change, on BIOS and UEFI, including TLS and windows.

## 0.7 “Connected”
- **Files that stay.** The kernel has its own file system, AevFS, on a virtual disk. Files survive reboots. Programs can read them through a read-only handle, and only the shell can change them.
- **Networking.** A network driver and a new network stack: the kernel gets its address by DHCP, answers and sends pings, looks up names, and downloads web pages over TCP.
- New shell commands: `ls`, `cat`, `write`, `rm`, `net`, `ping`, `host`, `fetch`.
- A new program, `files`, shows least privilege at work: it can read the disk but is refused when it tries to write.
- 19 kernel self-tests on every change, on BIOS and UEFI.

## 0.6 “Ring 3”
- **Aevora Kernel runs programs.** Each program runs in user mode in its own address space, and the kernel switches between them every 10 ms, so one that never stops can't freeze the system. A program that crashes is stopped on its own.
- **System calls checked by capabilities.** A program can print, ask services and send messages only through the handles it was given. One started with none can do nothing, and the self-tests prove it.
- **First drivers:** PCI bus scan, a hardware random-number source, a virtual disk, and the real-time clock. Each runs as a service that programs reach through a handle.
- New shell commands: `programs`, `run`, `ps`, `kill`, `date`, `lspci`, `random`, `disk`.
- Fifteen kernel self-tests now run on every change, on BIOS and UEFI.

## 0.5 “Foundation”
- **Aevora Kernel:** a new kernel written from scratch in Rust. It boots on BIOS and UEFI and has a graphical console, a shell, capability-based security, IPC between tasks, and self-tests that run on every change.
- The intent bar shortcut (Ctrl/⌘ K) now works while an app has focus.
- The dock no longer wraps the **Ask Aevora** label when many apps are installed.
- This website: guide, developer docs, help center and screenshots.

## 0.4 “Intelligence”
- **Aevora AI:** AI included with your Aevora ID. No key needed, a fast model for quick tasks and a stronger one for the intent bar, and daily and monthly budgets.
- Invite-only sign-up, with an owner role for the first account.
- Usage you can see under Settings → AI.
- Fixed: the offline cache could show stale lists (devices, Store, usage).

## 0.3 “Ecosystem”
- **Aevora Store and app SDK:** sandboxed apps, permissions shown before install and changeable later, signed packages, publishing from the Store's Developer tab.
- Six apps to start: Calculator, Focus, Habits, Translator, Markdown Reader and Weather.
- Installed apps and their data sync across devices.
- **⊞ All apps** on the dock.

## 0.2 “Continuity”
- **Aevora ID:** passkeys instead of passwords, device linking with one-time codes, remote sign-out.
- **Aevora Sync:** files, themes, spaces and AI preferences sync live and merge after offline edits.
- **Aevora Cloud:** your own server with PostgreSQL. One-command Docker setup, and an encrypted vault for AI keys.
- A design of Aevora's own: floating top bar, window controls on the right.

## 0.1 “Genesis”
- The first Aevora: windows, dock and the **intent bar**.
- Generated surfaces, themes you describe in words, spaces.
- Notes, Files, Terminal and Settings.
- Works offline. Bring your own AI key (Anthropic, OpenAI or Ollama).
