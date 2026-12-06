.altmacro
.option arch, +f, +d
.macro SAVE_GP n
    sd x\n, \n*8(sp)
.endm
.macro LOAD_GP n
    ld x\n, \n*8(sp)
.endm
.macro SAVE_FP n
    fsd f\n, (37+\n)*8(sp)
.endm
.macro LOAD_FP n
    fld f\n, (37+\n)*8(sp)
.endm

    .section .text
    .globl __alltraps
    .globl __restore
    .align 2
__alltraps:
    # Higher-half kernel with shared top-level L2[256..512]:
    # sscratch holds the higher-half kernel VA of the current task's TrapContext
    # (U = 0 in shared L2[258]). No satp switch or sfence.vma is needed on entry.
    csrrw sp, sscratch, sp
    sd x1, 1*8(sp)
    # skip sp(x2), saved below from sscratch
    sd x3, 3*8(sp)
    sd x4, 4*8(sp)
    .set n, 5
    .rept 27
        SAVE_GP %n
        .set n, n+1
    .endr
    csrr t0, sstatus
    csrr t1, sepc
    sd t0, 32*8(sp)
    sd t1, 33*8(sp)
    # enable FPU access in S-mode before touching f-registers
    li t2, 3 << 13
    csrs sstatus, t2
    .set n, 0
    .rept 32
        SAVE_FP %n
        .set n, n+1
    .endr
    frcsr t2
    sd t2, 69*8(sp)
    # read user stack from sscratch and save it in TrapContext
    csrr t2, sscratch
    sd t2, 2*8(sp)
    # load trap_handler into t1 and switch to kernel_sp (mapped in shared L2[511])
    ld t1, 36*8(sp)
    ld sp, 35*8(sp)
    jr t1

__restore:
    # a0: higher-half kernel VA of *TrapContext (valid in shared L2[258])
    # a1: target user satp token (shares kernel L2[256..512])
    # Only switch satp and flush TLB when moving to a different address space.
    csrr t0, satp
    beq t0, a1, 1f
    csrw satp, a1
    sfence.vma
1:
    csrw sscratch, a0
    mv sp, a0
    # restore sepc and FPU registers before restoring user sstatus
    ld t0, 32*8(sp)
    ld t1, 33*8(sp)
    csrw sepc, t1
    li t2, 3 << 13
    csrs sstatus, t2
    .set n, 0
    .rept 32
        LOAD_FP %n
        .set n, n+1
    .endr
    ld t2, 69*8(sp)
    fscsr t2
    csrw sstatus, t0
    # restore general purpose registers except x0/sp
    ld x1, 1*8(sp)
    ld x3, 3*8(sp)
    ld x4, 4*8(sp)
    .set n, 5
    .rept 27
        LOAD_GP %n
        .set n, n+1
    .endr
    # back to user stack
    ld sp, 2*8(sp)
    sret

    .section .data
    # emergency stack for kernel trap
    # in order to print trap info even if the kernel stack is corrupted.
__emergency:
    .align 4
    .space 1024 * 4
__emergency_end:

    .section .text
    .globl __trap_from_kernel
    # 2^2=4 bytes aligned for stvec
    .align 2
__trap_from_kernel:
    la sp, __emergency_end
    j trap_from_kernel
