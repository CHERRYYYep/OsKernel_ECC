    .section .text.trap, "ax"
    .globl loongarch_trap_entry
loongarch_trap_entry:
    addi.d $sp, $sp, -16
    st.d $ra, $sp, 0

    csrrd $a0, 0x5
    csrrd $a1, 0x6
    csrrd $a2, 0x7
    bl loongarch_trap_handler

1:
    idle 0
    b 1b

    .align 6
    .globl loongarch_tlb_refill_entry
loongarch_tlb_refill_entry:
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

    csrrd $t0, 0x89
    la.local $t1, LOONGARCH_TLB_REFILL_COUNT
    ld.d $t2, $t1, 0
    addi.d $t2, $t2, 1
    st.d $t2, $t1, 0
    la.local $t1, LOONGARCH_TLB_REFILL_BADV
    st.d $t0, $t1, 0

    /* Early software walk of the private 4-level root table. */
    bstrins.d $t0, $zero, 12, 0
    la.local $t8, EARLY_PAGE_TABLES
    bstrpick.d $t7, $t8, 47, 12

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
    addi.d $sp, $sp, 128
    ertn

1:
    srli.d $t3, $t1, 36
    andi $t3, $t3, 0xff8
    add.d $t4, $t8, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    beqz $t5, 2f

    srli.d $t3, $t2, 12
    sub.d $t3, $t3, $t7
    slli.d $t3, $t3, 12
    add.d $t4, $t8, $t3
    srli.d $t3, $t1, 27
    andi $t3, $t3, 0xff8
    add.d $t4, $t4, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    beqz $t5, 2f

    srli.d $t3, $t2, 12
    sub.d $t3, $t3, $t7
    slli.d $t3, $t3, 12
    add.d $t4, $t8, $t3
    srli.d $t3, $t1, 18
    andi $t3, $t3, 0xff8
    add.d $t4, $t4, $t3
    ld.d $t2, $t4, 0
    andi $t5, $t2, 1
    beqz $t5, 2f

    srli.d $t3, $t2, 12
    sub.d $t3, $t3, $t7
    slli.d $t3, $t3, 12
    add.d $t4, $t8, $t3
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
