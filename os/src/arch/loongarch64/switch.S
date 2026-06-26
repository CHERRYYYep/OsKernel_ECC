    .section .text
    .globl __switch
__switch:
    # __switch(
    #     current_task_cx_ptr: *mut TaskContext,
    #     next_task_cx_ptr: *const TaskContext
    # )
    # LoongArch64 LP64 calling convention:
    #   $r4 = a0, $r5 = a1
    #   callee-saved registers are $r22(fp) and $r23..$r31.
    st.d $r1,  $r4, 0
    st.d $r3,  $r4, 8
    st.d $r22, $r4, 16
    st.d $r23, $r4, 24
    st.d $r24, $r4, 32
    st.d $r25, $r4, 40
    st.d $r26, $r4, 48
    st.d $r27, $r4, 56
    st.d $r28, $r4, 64
    st.d $r29, $r4, 72
    st.d $r30, $r4, 80
    st.d $r31, $r4, 88

    ld.d $r1,  $r5, 0
    ld.d $r3,  $r5, 8
    ld.d $r22, $r5, 16
    ld.d $r23, $r5, 24
    ld.d $r24, $r5, 32
    ld.d $r25, $r5, 40
    ld.d $r26, $r5, 48
    ld.d $r27, $r5, 56
    ld.d $r28, $r5, 64
    ld.d $r29, $r5, 72
    ld.d $r30, $r5, 80
    ld.d $r31, $r5, 88
    jirl $r0, $r1, 0
