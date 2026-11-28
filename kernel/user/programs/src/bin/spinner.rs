//! Computes forever without ever yielding. Only preemption lets anything else
//! run. Reports progress every two seconds.
#![no_std]
#![no_main]
use aevora_rt::println;

fn main() -> i32 {
    let me = aevora_rt::pid();
    let mut x: u64 = me;
    let mut rounds = 0u64;
    let mut next_report = aevora_rt::uptime_ms() + 2000;
    loop {
        for _ in 0..1_000_000u64 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        }
        rounds += 1;
        if aevora_rt::uptime_ms() >= next_report {
            next_report += 2000;
            println!("spinner {me}: {rounds} rounds so far (checksum {:x})", x >> 48);
        }
    }
}
aevora_rt::entry!(main);
