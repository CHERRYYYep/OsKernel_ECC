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
    addi.d $sp, $sp, -848
    st.d $t1, $sp, 24
    b 2f
1:
    addi.d $sp, $sp, -848
    addi.d $t1, $sp, 848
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

    /* Ensure scalar FPU + 128-bit LSX SIMD are enabled before saving $vr0..$vr31, $fcsr0 and $fcc0..$fcc7. */
    csrrd $t0, 0x2
    ori $t0, $t0, 3
    csrwr $t0, 0x2
    vst $vr0, $sp, 320
    vst $vr1, $sp, 336
    vst $vr2, $sp, 352
    vst $vr3, $sp, 368
    vst $vr4, $sp, 384
    vst $vr5, $sp, 400
    vst $vr6, $sp, 416
    vst $vr7, $sp, 432
    vst $vr8, $sp, 448
    vst $vr9, $sp, 464
    vst $vr10, $sp, 480
    vst $vr11, $sp, 496
    vst $vr12, $sp, 512
    vst $vr13, $sp, 528
    vst $vr14, $sp, 544
    vst $vr15, $sp, 560
    vst $vr16, $sp, 576
    vst $vr17, $sp, 592
    vst $vr18, $sp, 608
    vst $vr19, $sp, 624
    vst $vr20, $sp, 640
    vst $vr21, $sp, 656
    vst $vr22, $sp, 672
    vst $vr23, $sp, 688
    vst $vr24, $sp, 704
    vst $vr25, $sp, 720
    vst $vr26, $sp, 736
    vst $vr27, $sp, 752
    vst $vr28, $sp, 768
    vst $vr29, $sp, 784
    vst $vr30, $sp, 800
    vst $vr31, $sp, 816
    movfcsr2gr $t0, $fcsr0
    st.d $t0, $sp, 832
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
    st.d $t0, $sp, 840

    move $a0, $sp
    bl loongarch_trap_handler

    /* Restore FPU + LSX state before returning to the interrupted kernel context. */
    vld $vr0, $sp, 320
    vld $vr1, $sp, 336
    vld $vr2, $sp, 352
    vld $vr3, $sp, 368
    vld $vr4, $sp, 384
    vld $vr5, $sp, 400
    vld $vr6, $sp, 416
    vld $vr7, $sp, 432
    vld $vr8, $sp, 448
    vld $vr9, $sp, 464
    vld $vr10, $sp, 480
    vld $vr11, $sp, 496
    vld $vr12, $sp, 512
    vld $vr13, $sp, 528
    vld $vr14, $sp, 544
    vld $vr15, $sp, 560
    vld $vr16, $sp, 576
    vld $vr17, $sp, 592
    vld $vr18, $sp, 608
    vld $vr19, $sp, 624
    vld $vr20, $sp, 640
    vld $vr21, $sp, 656
    vld $vr22, $sp, 672
    vld $vr23, $sp, 688
    vld $vr24, $sp, 704
    vld $vr25, $sp, 720
    vld $vr26, $sp, 736
    vld $vr27, $sp, 752
    vld $vr28, $sp, 768
    vld $vr29, $sp, 784
    vld $vr30, $sp, 800
    vld $vr31, $sp, 816
    ld.d $t0, $sp, 832
    movgr2fcsr $fcsr0, $t0
    ld.d $t0, $sp, 840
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

    /* Restore per-task FPU + LSX SIMD state ($vr0..$vr31, $fcsr0, $fcc0..$fcc7). */
    csrrd $t1, 0x2
    ori $t1, $t1, 3
    csrwr $t1, 0x2
    vld $vr0, $t0, 320
    vld $vr1, $t0, 336
    vld $vr2, $t0, 352
    vld $vr3, $t0, 368
    vld $vr4, $t0, 384
    vld $vr5, $t0, 400
    vld $vr6, $t0, 416
    vld $vr7, $t0, 432
    vld $vr8, $t0, 448
    vld $vr9, $t0, 464
    vld $vr10, $t0, 480
    vld $vr11, $t0, 496
    vld $vr12, $t0, 512
    vld $vr13, $t0, 528
    vld $vr14, $t0, 544
    vld $vr15, $t0, 560
    vld $vr16, $t0, 576
    vld $vr17, $t0, 592
    vld $vr18, $t0, 608
    vld $vr19, $t0, 624
    vld $vr20, $t0, 640
    vld $vr21, $t0, 656
    vld $vr22, $t0, 672
    vld $vr23, $t0, 688
    vld $vr24, $t0, 704
    vld $vr25, $t0, 720
    vld $vr26, $t0, 736
    vld $vr27, $t0, 752
    vld $vr28, $t0, 768
    vld $vr29, $t0, 784
    vld $vr30, $t0, 800
    vld $vr31, $t0, 816
    ld.d $t1, $t0, 832
    movgr2fcsr $fcsr0, $t1
    ld.d $t1, $t0, 840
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
