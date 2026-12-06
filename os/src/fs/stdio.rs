//! Controlling console TTY (`Stdin`, `Stdout`, `/dev/tty`, `/dev/console`)
//! with Linux `asm-generic` `termios`, `winsize`, software RX ring buffer,
//! canonical/raw read modes, and non-blocking `poll(2)` readiness.

use super::{File, POLLIN, POLLOUT};
use crate::arch::platform::{console_getchar, console_putchar};
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use crate::task::suspend_current_and_run_next;
use crate::timer::get_time_us;
use alloc::collections::VecDeque;
use alloc::string::{String, ToString};
use lazy_static::*;

const TTY_RX_CAP: usize = 4096;

/// Linux `asm-generic/termbits.h` input flag: map CR (`\r`) to NL (`\n`).
pub const TERMIOS_ICRNL: u32 = 0x0100;
/// Linux `asm-generic/termbits.h` local flag: enable canonical line mode.
pub const TERMIOS_ICANON: u32 = 0x0002;
/// Linux `asm-generic/termbits.h` local flag: echo input characters.
pub const TERMIOS_ECHO: u32 = 0x0008;
/// Linux `asm-generic/termbits.h` local flag: enable signal characters.
pub const TERMIOS_ISIG: u32 = 0x0001;

const VTIME_IDX: usize = 5;
const VMIN_IDX: usize = 6;
const VINTR_IDX: usize = 0;
const VERASE_IDX: usize = 2;
const VEOF_IDX: usize = 4;

/// Linux `asm-generic` kernel `struct termios` (36 bytes, `NCCS = 19`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct KernelTermios {
    /// Input mode flags (`c_iflag`).
    pub c_iflag: u32,
    /// Output mode flags (`c_oflag`).
    pub c_oflag: u32,
    /// Control mode flags (`c_cflag`).
    pub c_cflag: u32,
    /// Local mode flags (`c_lflag`).
    pub c_lflag: u32,
    /// Line discipline (`c_line`).
    pub c_line: u8,
    /// Control characters (`c_cc`, `NCCS = 19`).
    pub c_cc: [u8; 19],
}

impl Default for KernelTermios {
    fn default() -> Self {
        let mut c_cc = [0u8; 19];
        c_cc[VINTR_IDX] = 0x03; // Ctrl-C
        c_cc[VERASE_IDX] = 0x7f; // DEL
        c_cc[VEOF_IDX] = 0x04; // Ctrl-D
        c_cc[VTIME_IDX] = 0;
        c_cc[VMIN_IDX] = 1;
        Self {
            c_iflag: TERMIOS_ICRNL,
            c_oflag: 0,
            c_cflag: 0o000_060, // CS8
            c_lflag: TERMIOS_ICANON | TERMIOS_ECHO | TERMIOS_ISIG,
            c_line: 0,
            c_cc,
        }
    }
}

/// Linux `struct winsize` (8 bytes) for `TIOCGWINSZ` / `TIOCSWINSZ`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct Winsize {
    /// Terminal rows.
    pub ws_row: u16,
    /// Terminal columns.
    pub ws_col: u16,
    /// Horizontal pixel size (unused).
    pub ws_xpixel: u16,
    /// Vertical pixel size (unused).
    pub ws_ypixel: u16,
}

impl Default for Winsize {
    fn default() -> Self {
        Self {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        }
    }
}

struct TtyState {
    termios: KernelTermios,
    winsize: Winsize,
    rx_buf: VecDeque<u8>,
}

lazy_static! {
    static ref TTY_STATE: UPSafeCell<TtyState> = unsafe {
        // SAFETY: `UPSafeCell` enforces single-hart interior mutability for
        // the controlling console TTY state.
        UPSafeCell::new(TtyState {
            termios: KernelTermios::default(),
            winsize: Winsize::default(),
            rx_buf: VecDeque::new(),
        })
    };
}

fn drain_uart_locked(state: &mut TtyState) {
    for _ in 0..64 {
        if state.rx_buf.len() >= TTY_RX_CAP {
            break;
        }
        let c = console_getchar();
        if c == 0 || c == usize::MAX {
            break;
        }
        state.rx_buf.push_back(c as u8);
    }
}

/// Return a snapshot of the controlling TTY `termios`.
pub fn tty_get_termios() -> KernelTermios {
    TTY_STATE.exclusive_access().termios
}

/// Update the controlling TTY `termios`, optionally discarding queued input.
pub fn tty_set_termios(termios: KernelTermios, flush_input: bool) {
    let mut state = TTY_STATE.exclusive_access();
    state.termios = termios;
    if flush_input {
        drain_uart_locked(&mut state);
        state.rx_buf.clear();
    }
}

/// Return the controlling TTY window size.
pub fn tty_get_winsize() -> Winsize {
    TTY_STATE.exclusive_access().winsize
}

/// Update the controlling TTY window size.
pub fn tty_set_winsize(winsize: Winsize) {
    TTY_STATE.exclusive_access().winsize = winsize;
}

/// Drain hardware UART into the TTY RX queue and return whether input is ready.
pub fn tty_poll_readable() -> bool {
    let mut state = TTY_STATE.exclusive_access();
    drain_uart_locked(&mut state);
    !state.rx_buf.is_empty()
}

fn pop_tty_byte_blocking() -> u8 {
    loop {
        {
            let mut state = TTY_STATE.exclusive_access();
            drain_uart_locked(&mut state);
            if let Some(ch) = state.rx_buf.pop_front() {
                return ch;
            }
        }
        suspend_current_and_run_next();
    }
}

fn pop_tty_byte_nonblocking() -> Option<u8> {
    let mut state = TTY_STATE.exclusive_access();
    drain_uart_locked(&mut state);
    state.rx_buf.pop_front()
}

/// Read from the controlling TTY into `user_buf` respecting `termios`
/// canonical (`ICANON`) vs raw (`!ICANON`, `VMIN`/`VTIME`) semantics.
pub fn tty_read_user(user_buf: UserBuffer) -> usize {
    let want = user_buf.len();
    if want == 0 {
        return 0;
    }
    let termios = tty_get_termios();
    let icrnl = (termios.c_iflag & TERMIOS_ICRNL) != 0;
    let icanon = (termios.c_lflag & TERMIOS_ICANON) != 0;

    if icanon {
        let mut user_iter = user_buf.into_iter();
        let mut read = 0usize;
        while let Some(byte_ref) = user_iter.next() {
            let mut ch = pop_tty_byte_blocking();
            if icrnl && ch == b'\r' {
                ch = b'\n';
            }
            // SAFETY: `UserBufferIterator` yields valid writable kernel direct-map
            // pointers into the user process's mapped buffer.
            unsafe {
                *byte_ref = ch;
            }
            read += 1;
            if ch == b'\n' {
                break;
            }
        }
        return read;
    }

    // Non-canonical (raw) mode: honor VMIN / VTIME and return immediately once
    // minimum bytes are available without waiting for a newline.
    let vmin = (termios.c_cc[VMIN_IDX] as usize).min(want);
    let vtime_us = (termios.c_cc[VTIME_IDX] as usize).saturating_mul(100_000);
    let mut user_iter = user_buf.into_iter();
    let mut read = 0usize;

    if vmin == 0 {
        let deadline = if vtime_us > 0 {
            Some(get_time_us().saturating_add(vtime_us))
        } else {
            None
        };
        loop {
            if let Some(mut ch) = pop_tty_byte_nonblocking() {
                if icrnl && ch == b'\r' {
                    ch = b'\n';
                }
                if let Some(byte_ref) = user_iter.next() {
                    // SAFETY: `byte_ref` points to a writable user buffer byte.
                    unsafe {
                        *byte_ref = ch;
                    }
                    read += 1;
                }
                break;
            }
            match deadline {
                Some(dl) if get_time_us() < dl => suspend_current_and_run_next(),
                _ => return 0,
            }
        }
    } else {
        while read < vmin {
            let mut ch = pop_tty_byte_blocking();
            if icrnl && ch == b'\r' {
                ch = b'\n';
            }
            if let Some(byte_ref) = user_iter.next() {
                // SAFETY: `byte_ref` points to a writable user buffer byte.
                unsafe {
                    *byte_ref = ch;
                }
                read += 1;
            } else {
                break;
            }
        }
    }

    // Drain any already-buffered extra bytes up to `want` without blocking.
    while read < want {
        let Some(mut ch) = pop_tty_byte_nonblocking() else {
            break;
        };
        if icrnl && ch == b'\r' {
            ch = b'\n';
        }
        if let Some(byte_ref) = user_iter.next() {
            // SAFETY: `byte_ref` points to a writable user buffer byte.
            unsafe {
                *byte_ref = ch;
            }
            read += 1;
        } else {
            break;
        }
    }
    read
}

/// stdin file for getting chars from console
pub struct Stdin;

/// stdout file for putting chars to console
pub struct Stdout;

impl File for Stdin {
    fn readable(&self) -> bool {
        true
    }
    fn writable(&self) -> bool {
        false
    }
    fn read(&self, user_buf: UserBuffer) -> usize {
        tty_read_user(user_buf)
    }
    fn write(&self, _user_buf: UserBuffer) -> usize {
        panic!("Cannot write to stdin!");
    }
    fn poll_events(&self) -> i16 {
        if tty_poll_readable() {
            POLLIN
        } else {
            0
        }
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
    fn poll_events(&self) -> i16 {
        POLLOUT
    }
    fn path(&self) -> Option<String> {
        Some("/dev/stdout".to_string())
    }
}
