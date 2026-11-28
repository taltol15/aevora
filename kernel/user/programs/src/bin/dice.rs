//! Rolls two dice with randomness from the virtio entropy driver, a kernel
//! service it reaches only through its handle.
#![no_std]
#![no_main]
use aevora_rt::{handles, println, request};

fn main() -> i32 {
    let mut bytes = [0u8; 2];
    match request(handles::RANDOM, b"2", &mut bytes) {
        Ok(2) => {
            let roll = |b: u8| b % 6 + 1;
            println!("dice: you rolled {} and {}", roll(bytes[0]), roll(bytes[1]));
            0
        }
        Ok(_) => {
            println!("dice: no entropy device");
            1
        }
        Err(e) => {
            println!("dice: couldn't reach the entropy service: {e:?}");
            2
        }
    }
}
aevora_rt::entry!(main);
