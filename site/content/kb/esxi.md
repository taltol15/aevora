---
title: Run the Aevora Kernel on VMware ESXi
description: Boot the kernel's ISO in an ESXi virtual machine, with a disk that keeps your files and a network that reaches Aevora Cloud.
category: Kernel
---
# Run the Aevora Kernel on VMware ESXi

The kernel's ISO boots on ESXi, with BIOS or UEFI firmware. It has drivers for the hardware a VMware VM offers: a SATA (AHCI) disk, the E1000 and E1000E network cards, the VMware display and the PS/2 keyboard and mouse.

## 1. Upload the ISO

In the ESXi Host Client, open **Storage → Datastore browser**, pick a datastore and **Upload** `aevora.iso`.

## 2. Create the virtual machine

**Create / Register VM → Create a new virtual machine**, then:

| Setting | Choose |
|---|---|
| Guest OS family | **Other** |
| Guest OS version | **Other (64-bit)** |
| CPU | 1 or 2 |
| Memory | 1 GB (256 MB is enough) |
| Network adapter | **E1000** or **E1000E**, on a network with DHCP. Not VMXNET 3, which the kernel can't drive yet. |
| CD/DVD drive | **Datastore ISO file** → `aevora.iso`, with **Connect at power on** ticked |

**To keep your files**, the disk must be on a **SATA controller**:

1. **Add other device → SATA controller**.
2. On the hard disk, set **Controller location** to that SATA controller.

On the default SCSI controller, the kernel finds no disk it can drive. It still works, but it keeps its files in 8 MiB of memory until you switch it off, and says so when it starts.

**Firmware.** Under **VM Options → Boot Options**, BIOS and EFI both work. With EFI, turn **Secure Boot** off: the kernel isn't signed.

## 3. Power on

Open the **console**. The boot menu starts **Aevora Kernel** after a second; ignore the self-test entry, which is for QEMU. Click inside the console to use the mouse, and press **Ctrl+Alt** to get the pointer back.

The first lines tell you what the kernel found:

```
pci: 31 devices · drivers: ahci (2048 MiB SATA disk), e1000 (82545EM)
cpu: interrupts via APIC (virtual wire) · random numbers from RDRAND · ACPI power off
fs: formatted a blank disk · 1 files, … KiB free
net: 192.168.1.57 via DHCP · gateway 192.168.1.1 · mac 00:0c:29:…
```

Then try `net`, `ping 1.1.1.1`, `fetch https://example.com/`, or link it to your account with `cloud link <code>` and press **Ctrl+K** to ask Aevora AI. `halt` switches the VM off.

## If something's missing

- **"no disk this kernel can drive"**: the disk is on a SCSI or NVMe controller. Move it to a SATA controller (above).
- **No network (`net` says no address)**: use an **E1000** or **E1000E** adapter, and check that the port group gives out addresses by DHCP. The boot log says "network cable unplugged?" when the adapter isn't connected.
- **"random numbers from CPU timing jitter"**: the virtual CPU doesn't offer RDRAND, which can happen in an EVC cluster set to an old CPU generation. Everything still works, with a weaker random source. Raise the EVC mode, or turn it off, to give the VM RDRAND.
- **The mouse doesn't move**: click inside the console first. The kernel uses the PS/2 mouse, which the console drives while it has the pointer.
