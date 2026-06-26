    .section .text.entry, "ax"
    .globl _start
_start:
    la.local $sp, boot_stack_top
    bl rust_main_la

1:
    idle 0
    b 1b

    .section .bss.stack, "aw", @nobits
    .balign 16
    .globl boot_stack_lower_bound
boot_stack_lower_bound:
    .space 4096 * 16
    .globl boot_stack_top
boot_stack_top:
