//! Signal flags and function for convert signal flag to integer & string

use bitflags::*;

bitflags! {
    /// Signal flags
    pub struct SignalFlags: u32 {
        /// Interrupt
        const SIGINT    = 1 << 2;
        /// Illegal instruction
        const SIGILL    = 1 << 4;
        /// Abort
        const SIGABRT   = 1 << 6;
        /// Floating point exception
        const SIGFPE    = 1 << 8;
        /// Segmentation fault
        const SIGSEGV   = 1 << 11;
        /// All standard Linux signal bits that fit in this compact mask.
        const SUPPORTED = 0xffff_fffe;
    }
}

impl SignalFlags {
    /// Build a pending signal flag from a Linux signal number.
    pub fn from_signal(signal: u32) -> Option<Self> {
        if signal == 0 || signal >= 32 {
            None
        } else {
            Some(Self::from_bits_truncate(1u32 << signal))
        }
    }

    /// convert signal flag to integer & string
    pub fn check_error(&self) -> Option<(i32, &'static str)> {
        let bits = self.bits();
        if bits != 0 {
            let signal = bits.trailing_zeros() as i32;
            Some((-signal, "Killed by signal"))
        } else {
            None
        }
    }
}
