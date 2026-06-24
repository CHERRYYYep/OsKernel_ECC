use super::File;
use crate::mm::UserBuffer;
use crate::sbi::console_getchar;
use crate::sbi::console_putchar;
use crate::task::suspend_current_and_run_next;
use alloc::string::{String, ToString};

/// stdin file for getting chars from console
pub struct Stdin;

/// stdout file for putting chars to console
pub struct Stdout;

fn read_console_char() -> u8 {
    loop {
        let c = console_getchar();
        if c == 0 || c == usize::MAX {
            suspend_current_and_run_next();
            continue;
        }
        return c as u8;
    }
}

impl File for Stdin {
    fn readable(&self) -> bool {
        true
    }
    fn writable(&self) -> bool {
        false
    }
    fn read(&self, user_buf: UserBuffer) -> usize {
        if user_buf.len() == 0 {
            return 0;
        }
        let mut user_buf = user_buf.into_iter();
        let mut read = 0usize;
        while let Some(byte_ref) = user_buf.next() {
            let ch = read_console_char();
            let ch = if ch == b'\r' { b'\n' } else { ch };
            unsafe {
                *byte_ref = ch;
            }
            read += 1;
            if ch == b'\n' {
                break;
            }
        }
        read
    }
    fn write(&self, _user_buf: UserBuffer) -> usize {
        panic!("Cannot write to stdin!");
    }
    fn path(&self) -> Option<String> {
        Some("/dev/stdin".to_string())
    }
}

impl File for Stdout {
    fn readable(&self) -> bool {
        false
    }
    fn writable(&self) -> bool {
        true
    }
    fn read(&self, _user_buf: UserBuffer) -> usize {
        panic!("Cannot read from stdout!");
    }
    fn write(&self, user_buf: UserBuffer) -> usize {
        for buffer in user_buf.buffers.iter() {
            for &byte in buffer.iter() {
                console_putchar(byte as usize);
            }
        }
        user_buf.len()
    }
    fn path(&self) -> Option<String> {
        Some("/dev/stdout".to_string())
    }
}
