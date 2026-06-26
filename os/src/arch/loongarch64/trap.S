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
    addi.d $sp, $sp, -32
    st.d $t0, $sp, 0
    st.d $t1, $sp, 8
    st.d $t2, $sp, 16

    csrrd $t0, 0x89
    la.local $t1, LOONGARCH_TLB_REFILL_COUNT
    ld.d $t2, $t1, 0
    addi.d $t2, $t2, 1
    st.d $t2, $t1, 0
    la.local $t1, LOONGARCH_TLB_REFILL_BADV
    st.d $t0, $t1, 0

    /* Early probe only: install the UART MMIO 8 KiB pair on demand. */
    lu12i.w $t1, 0x1fe00
    ori $t1, $t1, 12
    csrwr $t1, 0x8e
    lu12i.w $t2, 0x1fe00
    ori $t2, $t2, 0x63
    csrwr $t2, 0x8c
    lu12i.w $t2, 0x1fe01
    ori $t2, $t2, 0x63
    csrwr $t2, 0x8d
    tlbfill
    ld.d $t0, $sp, 0
    ld.d $t1, $sp, 8
    ld.d $t2, $sp, 16
    addi.d $sp, $sp, 32
    ertn
