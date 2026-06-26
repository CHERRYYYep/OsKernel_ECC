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
