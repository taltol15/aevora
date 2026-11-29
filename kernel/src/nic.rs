//! The network card, whichever driver found one: virtio-net (QEMU) or e1000
//! (VMware, many real machines).
use alloc::vec::Vec;

use crate::virtio::{self, Error};
use crate::e1000;

pub fn mac() -> Option<[u8; 6]> {
    virtio::net_mac().or_else(e1000::mac)
}

pub fn send(frame: &[u8]) -> Result<(), Error> {
    if virtio::net_mac().is_some() { virtio::net_send(frame) } else { e1000::send(frame) }
}

pub fn recv() -> Option<Vec<u8>> {
    if virtio::net_mac().is_some() { virtio::net_recv() } else { e1000::recv() }
}

pub fn counters() -> (u64, u64) {
    if virtio::net_mac().is_some() { virtio::net_counters() } else { e1000::counters() }
}
