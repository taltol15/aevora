//! Computes forever without ever yielding. Only preemption lets anything else run.
#![no_std]
#![no_main]
use aevora_rt::println;

fn main() -> i32 {
    let me = aevora_rt::pid();
    let mut x: u64 = me;
    let mut rounds = 0u64;
    loop {
        for _ in 0..20_000_000u64 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        }
        rounds += 1;
        println!("spinner {me}: round {rounds} (checksum {:x})", x >> 48);
    }
}
aevora_rt::entry!(main);
