    .section .text.entry
    .globl _start
_start:
    # OpenSBI enters S-mode at physical 0x8020_0000 with satp = 0.
    # Because code is compiled with medany (PC-relative auipc), `la` resolves
    # physical addresses while PC is still physical.
    la t0, boot_page_table
    srli t0, t0, 12
    li t1, 8 << 60
    or t0, t0, t1
    csrw satp, t0
    sfence.vma

    # Pivot stack pointer and PC into the higher-half linear mapping
    # (`KERNEL_VIRT_OFFSET = 0xffff_ffc0_0000_0000`).
    li t2, 0xffffffc000000000
    la sp, boot_stack_top
    add sp, sp, t2
    la t0, rust_main
    add t0, t0, t2
    jr t0

    .section .data.boot_pt, "aw"
    .balign 4096
boot_page_table:
    # L2[0..1]: unmapped
    .quad 0
    .quad 0
    # L2[2]: identity 1 GiB gigapage [0x8000_0000, 0xc000_0000) -> PA 0x8000_0000
    # Keeps the instructions immediately following `csrw satp` valid before `jr`.
    .quad (0x80000 << 10) | 0xcf
    # L2[3..255]: unmapped (253 entries)
    .zero 253 * 8
    # L2[256]: higher-half 1 GiB gigapage [0xffffffc0_0000_0000, +1GiB) -> PA 0x0
    # Covers early UART0 (0x1000_0000) and VIRT_TEST (0x0010_0000) MMIO.
    .quad (0x00000 << 10) | 0xcf
    # L2[257]: unmapped
    .quad 0
    # L2[258]: higher-half 1 GiB gigapage [0xffffffc0_8000_0000, +1GiB) -> PA 0x8000_0000
    # Covers higher-half kernel image and physical RAM.
    .quad (0x80000 << 10) | 0xcf
    # L2[259..511]: unmapped (253 entries)
    .zero 253 * 8

    .section .bss.stack
    .globl boot_stack_lower_bound
boot_stack_lower_bound:
    .space 4096 * 16
    .globl boot_stack_top
boot_stack_top:
