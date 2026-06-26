//! LoongArch64 minimal trap entry setup.

use core::arch::{asm, global_asm};

use super::platform;

global_asm!(include_str!("trap.S"));

extern "C" {
    fn loongarch_trap_entry();
}

/// Install the LoongArch64 exception entry.
pub fn init() {
    let entry = loongarch_trap_entry as *const () as usize;
    unsafe {
        // SAFETY: This writes CSR.EENTRY to the address of the assembly trap
        // entry linked in the current kernel image. The early LoongArch64 path
        // runs without paging, so the linked address is the execution address.
        asm!("csrwr {entry}, 0xc", entry = in(reg) entry);
    }
}

/// Trigger a test exception to verify the early trap path.
pub fn trigger_test_exception() -> ! {
    unsafe {
        // SAFETY: This is an intentional bring-up exception used only after
        // `init()` installs `loongarch_trap_entry`. The trap handler is fatal.
        asm!("break 0");
    }
    platform::halt();
}

#[no_mangle]
extern "C" fn loongarch_trap_handler(estat: usize, era: usize, badv: usize) -> ! {
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap estat={estat:#x} era={era:#x} badv={badv:#x}\n"
    ));
    platform::halt();
}
