@ Run one A32 instruction word from a chosen register and NZCV state.
@
@ tramp_start..tramp_end is copied to CODE_BASE. The copy is position
@ independent: it addresses its own slots PC-relative. Layout at CODE_BASE:
@   +0   ldm r0, {r0-r14}     load the input state (r0 points at it)
@   +4   <instruction word>   patched per case
@   +8   save r0..r14 and CPSR to the output state, restore the host, return
@
@ run_case(in, out): in and out are struct state { u32 r[15]; u32 cpsr; }.
@ The test instruction must not branch, and must leave PC alone.

    .syntax unified
    .arm
    .equ CODE_BASE, 0x00a00000

    .text
    .global run_case
run_case:
    push    {r4-r11, lr}
    ldr     r2, =CODE_BASE
    str     r1, [r2, #(slot_out - tramp_start)]
    str     sp, [r2, #(slot_sp - tramp_start)]
    adr     r3, 1f
    str     r3, [r2, #(slot_ret - tramp_start)]
    ldr     r3, [r0, #60]
    msr     cpsr_f, r3
    ldr     pc, =CODE_BASE
1:  pop     {r4-r11, pc}
    .ltorg

    .data
    .global tramp_start, tramp_end, tramp_slot
tramp_start:
    ldm     r0, {r0-r14}
tramp_slot:
    .word   0xe1a00000          @ patched: the instruction under test
    str     r0, slot_r0
    ldr     r0, slot_out
    stmib   r0, {r1-r14}
    mrs     r1, cpsr
    str     r1, [r0, #60]
    ldr     r1, slot_r0
    str     r1, [r0]
    ldr     sp, slot_sp
    ldr     pc, slot_ret
slot_r0:  .word 0
slot_out: .word 0
slot_sp:  .word 0
slot_ret: .word 0
tramp_end:
