//! The PCI bus, through the legacy configuration ports (0xCF8/0xCFC).
//! Enumerated once at boot; drivers pick their devices from the list.
use alloc::vec::Vec;
use spin::Mutex;
use x86_64::instructions::port::Port;

#[derive(Clone, Copy, Debug)]
pub struct Device {
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
    pub bars: [u32; 6],
}

impl Device {
    pub fn read(&self, offset: u8) -> u32 {
        read(self.bus, self.slot, self.func, offset)
    }

    /// The I/O port base of a port-I/O BAR, if it is one.
    pub fn io_bar(&self, i: usize) -> Option<u16> {
        let bar = self.bars[i];
        (bar & 1 == 1).then_some((bar & !3) as u16)
    }

    /// Turn on port I/O, memory and bus mastering (DMA).
    pub fn enable(&self) {
        let cmd = self.read(0x04) & 0xffff;
        write(self.bus, self.slot, self.func, 0x04, cmd | 0b111);
    }

    pub fn describe(&self) -> &'static str {
        match (self.vendor, self.device) {
            (0x1af4, 0x1000 | 0x1041) => "virtio network",
            (0x1af4, 0x1001 | 0x1042) => "virtio block storage",
            (0x1af4, 0x1005 | 0x1044) => "virtio entropy source",
            (0x1af4, _) => "virtio device",
            (0x15ad, 0x0405) => "VMware SVGA display",
            (0x15ad, 0x07b0) => "VMware VMXNET 3 network (no driver yet: use E1000/E1000E)",
            (0x15ad, 0x07c0) => "VMware PVSCSI storage (no driver yet: use SATA)",
            (0x15ad, 0x0740) => "VMware VMCI",
            (0x15ad, 0x0790 | 0x07a0) => "VMware PCI bridge",
            (0x1000, 0x0030 | 0x0054) => "LSI Logic SCSI (no driver yet: use SATA)",
            (0x8086, 0x100e | 0x100f | 0x1004) => "Intel E1000 network",
            (0x8086, 0x10d3) => "Intel E1000E network",
            (_, _) if self.class == 0x01 && self.subclass == 0x06 => "SATA (AHCI) controller",
            (_, _) if self.class == 0x01 && self.subclass == 0x08 => "NVMe storage (no driver yet: use SATA)",
            _ => match (self.class, self.subclass) {
                (0x01, 0x01) => "IDE controller",
                (0x01, 0x06) => "SATA controller",
                (0x01, _) => "storage controller",
                (0x02, _) => "network controller",
                (0x03, _) => "display controller",
                (0x04, _) => "multimedia controller",
                (0x06, 0x00) => "host bridge",
                (0x06, 0x01) => "ISA bridge",
                (0x06, 0x80) => "system bridge",
                (0x06, _) => "bridge",
                (0x0c, 0x03) => "USB controller",
                (0x0c, _) => "serial bus controller",
                _ => "device",
            },
        }
    }
}

fn address(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    0x8000_0000 | (bus as u32) << 16 | (slot as u32) << 11 | (func as u32) << 8 | (offset as u32 & 0xfc)
}

pub fn read(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    unsafe {
        Port::<u32>::new(0xCF8).write(address(bus, slot, func, offset));
        Port::<u32>::new(0xCFC).read()
    }
}

pub fn write(bus: u8, slot: u8, func: u8, offset: u8, value: u32) {
    unsafe {
        Port::<u32>::new(0xCF8).write(address(bus, slot, func, offset));
        Port::<u32>::new(0xCFC).write(value);
    }
}

pub static DEVICES: Mutex<Vec<Device>> = Mutex::new(Vec::new());

fn probe(bus: u8, slot: u8, func: u8) -> Option<Device> {
    let id = read(bus, slot, func, 0);
    if id & 0xffff == 0xffff {
        return None;
    }
    let class = read(bus, slot, func, 0x08);
    let mut bars = [0; 6];
    for (i, b) in bars.iter_mut().enumerate() {
        *b = read(bus, slot, func, 0x10 + 4 * i as u8);
    }
    Some(Device {
        bus,
        slot,
        func,
        vendor: id as u16,
        device: (id >> 16) as u16,
        class: (class >> 24) as u8,
        subclass: (class >> 16) as u8,
        bars,
    })
}

/// Scan every bus, slot and function.
pub fn init() {
    let mut found = Vec::new();
    for bus in 0..=255u8 {
        for slot in 0..32u8 {
            let Some(dev) = probe(bus, slot, 0) else { continue };
            found.push(dev);
            let header = (read(bus, slot, 0, 0x0C) >> 16) as u8;
            if header & 0x80 != 0 {
                found.extend((1..8).filter_map(|f| probe(bus, slot, f)));
            }
        }
    }
    *DEVICES.lock() = found;
}

pub fn devices() -> Vec<Device> {
    DEVICES.lock().clone()
}

pub fn find(vendor: u16, ids: &[u16]) -> Option<Device> {
    DEVICES.lock().iter().copied().find(|d| d.vendor == vendor && ids.contains(&d.device))
}
