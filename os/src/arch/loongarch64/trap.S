    .section .text.sigtramp, "ax"
    .align 12
    .globl loongarch_sigreturn_trampoline
loongarch_sigreturn_trampoline:
    ori $a7, $zero, 139
    syscall 0
    .space 4088

    .section .text.trap, "ax"
    .globl loongarch_trap_entry
loongarch_trap_entry:
    csrwr $t0, 0x31
    csrwr $t1, 0x32
    csrrd $t0, 0x1
    andi $t0, $t0, 0x3
    ori $t1, $zero, 0x3
    bne $t0, $t1, 1f
    move $t1, $sp
    csrrd $sp, 0x30
    addi.d $sp, $sp, -320
    st.d $t1, $sp, 24
    b 2f
1:
    addi.d $sp, $sp, -320
    addi.d $t1, $sp, 320
    st.d $t1, $sp, 24
2:
    st.d $zero, $sp, 0
    st.d $ra, $sp, 8
    st.d $tp, $sp, 16
    st.d $a0, $sp, 32
    st.d $a1, $sp, 40
    st.d $a2, $sp, 48
    st.d $a3, $sp, 56
    st.d $a4, $sp, 64
    st.d $a5, $sp, 72
    st.d $a6, $sp, 80
    st.d $a7, $sp, 88
    csrrd $t0, 0x31
    st.d $t0, $sp, 96
    csrrd $t0, 0x32
    st.d $t0, $sp, 104
    st.d $t2, $sp, 112
    st.d $t3, $sp, 120
    st.d $t4, $sp, 128
    st.d $t5, $sp, 136
    st.d $t6, $sp, 144
    st.d $t7, $sp, 152
    st.d $t8, $sp, 160
    st.d $r21, $sp, 168
    st.d $fp, $sp, 176
    st.d $s0, $sp, 184
    st.d $s1, $sp, 192
    st.d $s2, $sp, 200
    st.d $s3, $sp, 208
    st.d $s4, $sp, 216
    st.d $s5, $sp, 224
    st.d $s6, $sp, 232
    st.d $s7, $sp, 240
    st.d $s8, $sp, 248

    csrrd $t0, 0x6
    csrrd $t1, 0x1
    csrrd $t2, 0x5
    csrrd $t3, 0x7
    st.d $t0, $sp, 256
    st.d $t1, $sp, 264
    st.d $t2, $sp, 272
    st.d $t3, $sp, 280

    move $a0, $sp
    bl loongarch_trap_handler

    ld.d $t0, $sp, 264
    csrwr $t0, 0x1
    ld.d $t0, $sp, 256
    csrwr $t0, 0x6

    ld.d $ra, $sp, 8
    ld.d $tp, $sp, 16
    ld.d $a0, $sp, 32
    ld.d $a1, $sp, 40
    ld.d $a2, $sp, 48
    ld.d $a3, $sp, 56
    ld.d $a4, $sp, 64
    ld.d $a5, $sp, 72
    ld.d $a6, $sp, 80
    ld.d $a7, $sp, 88
    ld.d $t0, $sp, 96
    ld.d $t1, $sp, 104
    ld.d $t2, $sp, 112
    ld.d $t3, $sp, 120
    ld.d $t4, $sp, 128
    ld.d $t5, $sp, 136
    ld.d $t6, $sp, 144
    ld.d $t7, $sp, 152
    ld.d $t8, $sp, 160
    ld.d $r21, $sp, 168
    ld.d $fp, $sp, 176
    ld.d $s0, $sp, 184
    ld.d $s1, $sp, 192
    ld.d $s2, $sp, 200
    ld.d $s3, $sp, 208
    ld.d $s4, $sp, 216
    ld.d $s5, $sp, 224
    ld.d $s6, $sp, 232
    ld.d $s7, $sp, 240
    ld.d $s8, $sp, 248
    ld.d $sp, $sp, 24
    ertn

    .globl loongarch_restore_from_trap_context
loongarch_restore_from_trap_context:
    move $t0, $a0
    ld.d $t1, $t0, 296
    csrwr $t1, 0x30
    ld.d $t1, $t0, 264
    csrwr $t1, 0x1
    ld.d $t1, $t0, 256
    csrwr $t1, 0x6

    ld.d $ra, $t0, 8
    ld.d $tp, $t0, 16
    ld.d $a0, $t0, 32
    ld.d $a1, $t0, 40
    ld.d $a2, $t0, 48
    ld.d $a3, $t0, 56
    ld.d $a4, $t0, 64
    ld.d $a5, $t0, 72
    ld.d $a6, $t0, 80
    ld.d $a7, $t0, 88
    ld.d $t1, $t0, 104
    ld.d $t2, $t0, 112
    ld.d $t3, $t0, 120
    ld.d $t4, $t0, 128
    ld.d $t5, $t0, 136
    ld.d $t6, $t0, 144
    ld.d $t7, $t0, 152
    ld.d $t8, $t0, 160
    ld.d $r21, $t0, 168
    ld.d $fp, $t0, 176
    ld.d $s0, $t0, 184
    ld.d $s1, $t0, 192
    ld.d $s2, $t0, 200
    ld.d $s3, $t0, 208
    ld.d $s4, $t0, 216
    ld.d $s5, $t0, 224
    ld.d $s6, $t0, 232
    ld.d $s7, $t0, 240
    ld.d $s8, $t0, 248
    ld.d $sp, $t0, 24
    ld.d $t0, $t0, 96
    ertn

    .globl loongarch_break_probe
loongarch_break_probe:
    break 0
    jirl $zero, $ra, 0

    .globl loongarch_syscall_probe
loongarch_syscall_probe:
    ori $a0, $zero, 0x11
    ori $a7, $zero, 0x5d
    syscall 0
    jirl $zero, $ra, 0

    .globl loongarch_user_probe_enter
loongarch_user_probe_enter:
    la.local $t0, LOONGARCH_USER_PROBE_KERNEL_SP
    st.d $sp, $t0, 0
    la.local $t0, LOONGARCH_USER_PROBE_KERNEL_RA
    st.d $ra, $t0, 0

    la.local $sp, LOONGARCH_USER_PROBE_STACK_END
    csrwr $sp, 0x30
    csrrd $t0, 0x1
    ori $t1, $zero, 3
    bstrins.d $t0, $t1, 1, 0
    bstrins.d $t0, $zero, 2, 2
    csrwr $t0, 0x1
    la.local $t0, loongarch_user_probe_entry
    csrwr $t0, 0x6
    ertn

    .globl loongarch_user_probe_resume
loongarch_user_probe_resume:
    la.local $t0, LOONGARCH_USER_PROBE_EXIT_CODE
    ld.d $a0, $t0, 0
    la.local $t0, LOONGARCH_USER_PROBE_KERNEL_RA
    ld.d $ra, $t0, 0
    la.local $t0, LOONGARCH_USER_PROBE_KERNEL_SP
    ld.d $sp, $t0, 0
    jirl $zero, $ra, 0

    .globl loongarch_user_probe_entry
loongarch_user_probe_entry:
    ori $a0, $zero, 1
    la.local $a1, loongarch_user_probe_message
    ori $a2, $zero, 29
    ori $a7, $zero, 64
    syscall 0
    ori $a0, $zero, 7
    ori $a7, $zero, 93
    syscall 0
    break 0

    .globl loongarch_trap_return_probe_user_entry
loongarch_trap_return_probe_user_entry:
    syscall 0
    ori $a0, $zero, 9
    ori $a7, $zero, 93
    syscall 0
    break 0

    .globl loongarch_trap_return_probe_resume
loongarch_trap_return_probe_resume:
    b loongarch_finish_trap_return_probe

    .section .rodata.user_probe, "a"
    .globl loongarch_user_probe_message
loongarch_user_probe_message:
    .ascii "[kernel-la] user probe write\n"
    .globl loongarch_user_probe_message_end
loongarch_user_probe_message_end:
    .globl loongarch_trap_return_probe_message
loongarch_trap_return_probe_message:
    .ascii "[kernel-la] trap-return probe write\n"
    .globl loongarch_trap_return_probe_message_end
loongarch_trap_return_probe_message_end:

    .section .bss.user_probe, "aw", @nobits
    .align 3
    .globl LOONGARCH_USER_PROBE_KERNEL_SP
LOONGARCH_USER_PROBE_KERNEL_SP:
    .dword 0
    .globl LOONGARCH_USER_PROBE_KERNEL_RA
LOONGARCH_USER_PROBE_KERNEL_RA:
    .dword 0
    .globl LOONGARCH_USER_PROBE_EXIT_CODE
LOONGARCH_USER_PROBE_EXIT_CODE:
    .dword 0
    .align 12
    .space 16384
    .globl LOONGARCH_USER_PROBE_STACK_END
LOONGARCH_USER_PROBE_STACK_END:
    .align 12
    .space 16384
    .globl loongarch_trap_return_probe_stack_end
loongarch_trap_return_probe_stack_end:
    .align 12
    .space 4096
    .globl LOONGARCH_TLB_REFILL_STACK_TOP
LOONGARCH_TLB_REFILL_STACK_TOP:

    .section .text.trap, "ax"
    .align 6
    .globl loongarch_tlb_refill_entry
loongarch_tlb_refill_entry:
    /*
     * Save the interrupted `$sp` into CSR.TLBRSAVE (0x8b) and switch to a
     * dedicated physical refill stack (clearing DMW bits for DA=1 mode).
     */
    csrwr $sp, 0x8b
    la.local $sp, LOONGARCH_TLB_REFILL_STACK_TOP
    bstrins.d $sp, $zero, 63, 48
    addi.d $sp, $sp, -128
    st.d $ra, $sp, 0
    st.d $t0, $sp, 8
    st.d $t1, $sp, 16
    st.d $t2, $sp, 24
    st.d $t3, $sp, 32
    st.d $t4, $sp, 40
    st.d $t5, $sp, 48
    st.d $t7, $sp, 56
    st.d $t8, $sp, 64
    st.d $t6, $sp, 72

    csrrd $t0, 0x89
    la.local $t1, LOONGARCH_TLB_REFILL_COUNT
    bstrins.d $t1, $zero, 63, 48
    ld.d $t2, $t1, 0
    addi.d $t2, $t2, 1
    st.d $t2, $t1, 0
    la.local $t1, LOONGARCH_TLB_REFILL_BADV
    bstrins.d $t1, $zero, 63, 48
    st.d $t0, $t1, 0

    /* Software walk of the currently installed 4-level root table. */
    bstrins.d $t0, $zero, 12, 0
    csrrd $t6, 0x19
    bstrpick.d $t5, $t0, 47, 47
    beqz $t5, 3f
    csrrd $t6, 0x1a
3:
    csrrd $t8, 0x88
    bstrins.d $t8, $zero, 47, 0
    add.d $t8, $t8, $t6
    csrrd $t7, 0x88
    bstrins.d $t7, $zero, 47, 0

    move $t1, $t0
    bl 1f
    st.d $t2, $sp, 80

    lu12i.w $t1, 0x1
    add.d $t1, $t0, $t1
    bl 1f
    st.d $t2, $sp, 88

    ori $t1, $t0, 12
    csrwr $t1, 0x8e
    ld.d $t2, $sp, 80
    csrwr $t2, 0x8c
    ld.d $t2, $sp, 88
    csrwr $t2, 0x8d
    tlbfill

    ld.d $ra, $sp, 0
    ld.d $t0, $sp, 8
    ld.d $t1, $sp, 16
    ld.d $t2, $sp, 24
    ld.d $t3, $sp, 32
    ld.d $t4, $sp, 40
    ld.d $t5, $sp, 48
    ld.d $t7, $sp, 56
    ld.d $t8, $sp, 64
    ld.d $t6, $sp, 72
    csrrd $sp, 0x8b
    ertn

1:
    srli.d $t3, $t1, 36
    andi $t3, $t3, 0xff8
    add.d $t4, $t8, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    beqz $t5, 2f

    bstrpick.d $t3, $t2, 47, 12
    slli.d $t3, $t3, 12
    add.d $t4, $t7, $t3
    srli.d $t3, $t1, 27
    andi $t3, $t3, 0xff8
    add.d $t4, $t4, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    beqz $t5, 2f

    bstrpick.d $t3, $t2, 47, 12
    slli.d $t3, $t3, 12
    add.d $t4, $t7, $t3
    srli.d $t3, $t1, 18
    andi $t3, $t3, 0xff8
    add.d $t4, $t4, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    beqz $t5, 2f

    bstrpick.d $t3, $t2, 47, 12
    slli.d $t3, $t3, 12
    add.d $t4, $t7, $t3
    srli.d $t3, $t1, 9
    andi $t3, $t3, 0xff8
    add.d $t4, $t4, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    maskeqz $t2, $t2, $t5
    jirl $zero, $ra, 0

2:
    move $t2, $zero
    jirl $zero, $ra, 0
