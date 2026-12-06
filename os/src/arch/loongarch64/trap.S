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
    addi.d $sp, $sp, -592
    st.d $t1, $sp, 24
    b 2f
1:
    addi.d $sp, $sp, -592
    addi.d $t1, $sp, 592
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

    /* Ensure scalar FPU is enabled before saving $f0..$f31, $fcsr0 and $fcc0..$fcc7. */
    csrrd $t0, 0x2
    ori $t0, $t0, 1
    csrwr $t0, 0x2
    fst.d $f0, $sp, 312
    fst.d $f1, $sp, 320
    fst.d $f2, $sp, 328
    fst.d $f3, $sp, 336
    fst.d $f4, $sp, 344
    fst.d $f5, $sp, 352
    fst.d $f6, $sp, 360
    fst.d $f7, $sp, 368
    fst.d $f8, $sp, 376
    fst.d $f9, $sp, 384
    fst.d $f10, $sp, 392
    fst.d $f11, $sp, 400
    fst.d $f12, $sp, 408
    fst.d $f13, $sp, 416
    fst.d $f14, $sp, 424
    fst.d $f15, $sp, 432
    fst.d $f16, $sp, 440
    fst.d $f17, $sp, 448
    fst.d $f18, $sp, 456
    fst.d $f19, $sp, 464
    fst.d $f20, $sp, 472
    fst.d $f21, $sp, 480
    fst.d $f22, $sp, 488
    fst.d $f23, $sp, 496
    fst.d $f24, $sp, 504
    fst.d $f25, $sp, 512
    fst.d $f26, $sp, 520
    fst.d $f27, $sp, 528
    fst.d $f28, $sp, 536
    fst.d $f29, $sp, 544
    fst.d $f30, $sp, 552
    fst.d $f31, $sp, 560
    movfcsr2gr $t0, $fcsr0
    st.d $t0, $sp, 568
    movcf2gr $t0, $fcc7
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc6
    or $t0, $t0, $t1
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc5
    or $t0, $t0, $t1
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc4
    or $t0, $t0, $t1
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc3
    or $t0, $t0, $t1
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc2
    or $t0, $t0, $t1
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc1
    or $t0, $t0, $t1
    slli.d $t0, $t0, 1
    movcf2gr $t1, $fcc0
    or $t0, $t0, $t1
    st.d $t0, $sp, 576

    move $a0, $sp
    bl loongarch_trap_handler

    /* Restore FPU state before returning to the interrupted kernel context. */
    fld.d $f0, $sp, 312
    fld.d $f1, $sp, 320
    fld.d $f2, $sp, 328
    fld.d $f3, $sp, 336
    fld.d $f4, $sp, 344
    fld.d $f5, $sp, 352
    fld.d $f6, $sp, 360
    fld.d $f7, $sp, 368
    fld.d $f8, $sp, 376
    fld.d $f9, $sp, 384
    fld.d $f10, $sp, 392
    fld.d $f11, $sp, 400
    fld.d $f12, $sp, 408
    fld.d $f13, $sp, 416
    fld.d $f14, $sp, 424
    fld.d $f15, $sp, 432
    fld.d $f16, $sp, 440
    fld.d $f17, $sp, 448
    fld.d $f18, $sp, 456
    fld.d $f19, $sp, 464
    fld.d $f20, $sp, 472
    fld.d $f21, $sp, 480
    fld.d $f22, $sp, 488
    fld.d $f23, $sp, 496
    fld.d $f24, $sp, 504
    fld.d $f25, $sp, 512
    fld.d $f26, $sp, 520
    fld.d $f27, $sp, 528
    fld.d $f28, $sp, 536
    fld.d $f29, $sp, 544
    fld.d $f30, $sp, 552
    fld.d $f31, $sp, 560
    ld.d $t0, $sp, 568
    movgr2fcsr $fcsr0, $t0
    ld.d $t0, $sp, 576
    movgr2cf $fcc0, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc1, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc2, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc3, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc4, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc5, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc6, $t0
    srli.d $t0, $t0, 1
    movgr2cf $fcc7, $t0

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

    /* Restore per-task scalar FPU state ($f0..$f31, $fcsr0, $fcc0..$fcc7). */
    csrrd $t1, 0x2
    ori $t1, $t1, 1
    csrwr $t1, 0x2
    fld.d $f0, $t0, 312
    fld.d $f1, $t0, 320
    fld.d $f2, $t0, 328
    fld.d $f3, $t0, 336
    fld.d $f4, $t0, 344
    fld.d $f5, $t0, 352
    fld.d $f6, $t0, 360
    fld.d $f7, $t0, 368
    fld.d $f8, $t0, 376
    fld.d $f9, $t0, 384
    fld.d $f10, $t0, 392
    fld.d $f11, $t0, 400
    fld.d $f12, $t0, 408
    fld.d $f13, $t0, 416
    fld.d $f14, $t0, 424
    fld.d $f15, $t0, 432
    fld.d $f16, $t0, 440
    fld.d $f17, $t0, 448
    fld.d $f18, $t0, 456
    fld.d $f19, $t0, 464
    fld.d $f20, $t0, 472
    fld.d $f21, $t0, 480
    fld.d $f22, $t0, 488
    fld.d $f23, $t0, 496
    fld.d $f24, $t0, 504
    fld.d $f25, $t0, 512
    fld.d $f26, $t0, 520
    fld.d $f27, $t0, 528
    fld.d $f28, $t0, 536
    fld.d $f29, $t0, 544
    fld.d $f30, $t0, 552
    fld.d $f31, $t0, 560
    ld.d $t1, $t0, 568
    movgr2fcsr $fcsr0, $t1
    ld.d $t1, $t0, 576
    movgr2cf $fcc0, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc1, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc2, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc3, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc4, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc5, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc6, $t1
    srli.d $t1, $t1, 1
    movgr2cf $fcc7, $t1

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

    .section .bss.tlb_refill, "aw", @nobits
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
    bstrins.d $t2, $zero, 11, 7
    csrwr $t2, 0x8c
    ld.d $t2, $sp, 88
    bstrins.d $t2, $zero, 11, 7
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
    beqz $t6, 2f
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
