//! A friendly user program: prints, and asks the clock service the time over IPC.
#![no_std]
#![no_main]
use aevora_rt::{handles, println, request};

fn main() -> i32 {
    println!("hello from user mode! I'm process {}.", aevora_rt::pid());
    let mut answer = [0u8; 128];
    match request(handles::CLOCK, b"uptime", &mut answer) {
        Ok(n) => println!("the clock service says: {}", core::str::from_utf8(&answer[..n]).unwrap_or("?")),
        Err(e) => println!("couldn't reach the clock service: {e:?}"),
    }
    0
}
aevora_rt::entry!(main);
