//! Lists the files on the disk and shows welcome.txt, through the read-only
//! file handle every program gets. Then tries to change a file, which that
//! handle doesn't allow.
#![no_std]
#![no_main]
use aevora_rt::{handles, println, request};

fn ask<'a>(question: &[u8], buf: &'a mut [u8]) -> Result<&'a [u8], &'a [u8]> {
    match request(handles::FILES, question, buf) {
        Ok(n) if n > 0 && buf[0] == 0 => Ok(&buf[1..n]),
        Ok(n) if n > 0 => Err(&buf[1..n]),
        _ => Err(b"no file service"),
    }
}

fn text(b: &[u8]) -> &str {
    core::str::from_utf8(b).unwrap_or("?")
}

fn main() -> i32 {
    let mut buf = [0u8; 4096];
    match ask(b"list", &mut buf) {
        Ok(list) => {
            println!("files: what's on the disk");
            for line in text(list).lines() {
                let mut f = line.split('\t');
                println!("  {:<24} {:>6} bytes", f.next().unwrap_or(""), f.next().unwrap_or(""));
            }
        }
        Err(e) => {
            println!("files: can't list: {}", text(e));
            return 1;
        }
    }
    if let Ok(body) = ask(b"read welcome.txt", &mut buf) {
        println!("files: welcome.txt starts with \"{}\"", text(body).lines().next().unwrap_or(""));
    }
    match ask(b"write hacked.txt\nI was here", &mut buf) {
        Ok(_) => {
            println!("files: I changed the disk (that should not happen)");
            2
        }
        Err(e) => {
            println!("files: writing refused: {}", text(e));
            0
        }
    }
}
aevora_rt::entry!(main);
