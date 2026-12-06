    .section .text.entry, "ax"
    .globl _start
_start:
    # Configure hardware Direct Mapping Windows (DMW) before enabling paging:
    # - DMWIN0 (0x180) = 0x8000_0000_0000_0001 (VSEG=0x8, MAT=0 Uncached, PLV0=1) -> MMIO
    # - DMWIN1 (0x181) = 0x9000_0000_0000_0011 (VSEG=0x9, MAT=1 Cached,   PLV0=1) -> Kernel/RAM
    # - DMWIN2 (0x182) = 0x0000_0000_0000_0011 (VSEG=0x0, MAT=1 Cached,   PLV0=1) -> Temporary boot identity window
    ori     $t0, $zero, 0x1
    lu52i.d $t0, $t0, -0x800
    csrwr   $t0, 0x180

    ori     $t0, $zero, 0x11
    lu52i.d $t0, $t0, -0x700
    csrwr   $t0, 0x181

    ori     $t0, $zero, 0x11
    csrwr   $t0, 0x182

    # Switch CSR.CRMD (0x0) from DA=1, PG=0 to DA=0, PG=1.
    # DMWIN2 keeps the current physical PC valid until we jump into DMWIN1.
    csrrd   $t0, 0x0
    ori     $t1, $zero, 0x8
    andn    $t0, $t0, $t1
    ori     $t0, $t0, 0x10
    csrwr   $t0, 0x0

    # Jump to label 1: inside DMWIN1 (0x9000_0000_9000_xxxx).
    la.local $t0, 1f
    bstrins.d $t0, $zero, 63, 48
    lu52i.d $t0, $t0, -0x700
    jirl    $zero, $t0, 0

1:
    # Disable temporary identity window DMWIN2 so low user VAs use PGDL.
    csrwr   $zero, 0x182

    # Now PC is in DMWIN1; PC-relative la.local yields the DMWIN1 boot stack.
    la.local $sp, boot_stack_top
    bl      rust_main

2:
    idle    0
    b       2b

    .section .bss.stack, "aw", @nobits
    .balign 16
    .globl boot_stack_lower_bound
boot_stack_lower_bound:
    .space 4096 * 16
    .globl boot_stack_top
boot_stack_top:
