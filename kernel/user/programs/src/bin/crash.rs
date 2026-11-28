//! Crashes on purpose: writes through a null pointer. The kernel stops this
//! process and everything else keeps running.
#![no_std]
#![no_main]
use aevora_rt::println;

fn main() -> i32 {
    println!("crash: about to write to address 0…");
    unsafe { core::ptr::write_volatile(core::ptr::null_mut::<u64>(), 42) };
    println!("crash: this line never prints");
    0
}
aevora_rt::entry!(main);
