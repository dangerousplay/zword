@ One site per Arm relocation type the layout applies, with a non-zero
@ implicit addend where the type has one. Built by build.sh.
    .syntax unified
    .arm
    .text
    .global caller
    .type caller, %function
caller:
    bl      ext_call                        @ R_ARM_CALL
    b       ext_jump                        @ R_ARM_JUMP24
    .reloc  ., R_ARM_PC24, ext_call
    .word   0xebfffffe                      @ bl (PC24, addend -8)
    .reloc  ., R_ARM_V4BX, 0
    bx      lr                              @ R_ARM_V4BX
    movw    r0, #:lower16:table + 0x1234    @ R_ARM_MOVW_ABS_NC
    movt    r0, #:upper16:table + 0x1234    @ R_ARM_MOVT_ABS
    bl      local_helper                    @ R_ARM_CALL to a local
local_helper:
    bx      lr
    .size caller, . - caller
    .word   ext_data + 8                    @ R_ARM_ABS32
    .word   ext_data + 8 - .                @ R_ARM_REL32
    .reloc  ., R_ARM_TARGET1, table
    .word   4                               @ R_ARM_TARGET1
    .reloc  ., R_ARM_PREL31, caller
    .word   0x80000010                      @ R_ARM_PREL31, top bit kept
    .reloc  ., R_ARM_NONE, 0
    .word   0x12345678                      @ R_ARM_NONE
    .reloc  ., R_ARM_THM_CALL, ext_call
    .word   0xf7fffffe                      @ R_ARM_THM_CALL: not applied

    .data
    .global table
table:
    .word   1, 2, 3, 4
