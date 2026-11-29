; dual_core.s: both cores share the work of adding up 1 + 2 + ... + 1000.
;
; Core 0 wakes core 1, then each core sums half of the range. Both add their
; result into one shared `total` using compare-and-swap (cas), the same tool
; real multi-core code uses so that two cores never overwrite each other's
; work. Core 1 then raises a flag, and core 0 waits for it before printing.

.equ CONSOLE,     0xF0000000
.equ CORE1_START, 0xF0000008

start:
    li   r10, CONSOLE

    ; Wake core 1 at core1_main.
    li   r1, CORE1_START
    la   r2, core1_main
    sd   r2, [r1]

    ; Core 0's half: 1..=500.
    li   r1, 1
    li   r2, 500
    call sum_range
    call add_to_total

    ; Wait until core 1 says it's finished.
wait_for_core1:
    la   r1, core1_done
    ld   r2, [r1]
    beqz r2, wait_for_core1

    la   r1, s_result
    call print_str
    la   r1, total
    ld   r1, [r1]
    call print_u64
    li   r1, '\n'
    sb   r1, [r10]
    halt

core1_main:
    ; Core 1's half: 501..=1000.
    li   r1, 501
    li   r2, 1000
    call sum_range
    call add_to_total
    la   r1, core1_done     ; tell core 0 we're done
    li   r2, 1
    sd   r2, [r1]
    halt

; sum_range: r3 = r1 + (r1 + 1) + ... + r2. Uses r1, r3.
sum_range:
    li   r3, 0
sr_loop:
    add  r3, r3, r1
    addi r1, r1, 1
    bge  r2, r1, sr_loop    ; keep going while r1 <= r2
    ret

; add_to_total: atomically adds r3 to `total`. Uses r4-r7.
add_to_total:
    la   r4, total
at_retry:
    ld   r5, [r4]           ; the value we expect to find
    add  r6, r5, r3         ; the value we want to store
    mov  r7, r5
    cas  r7, [r4], r6       ; store r6 only if total still equals r7
    bne  r7, r5, at_retry   ; the other core got there first: try again
    ret

; print_str: prints the zero-terminated string at r1. Uses r1, r2.
print_str:
    lbu  r2, [r1]
    beqz r2, ps_done
    sb   r2, [r10]
    addi r1, r1, 1
    j    print_str
ps_done:
    ret

; print_u64: prints r1 in decimal. Uses r1-r3, r8, r9.
print_u64:
    la   r8, digits_end
    li   r9, 10
pu_digit:
    remu r2, r1, r9
    addi r2, r2, '0'
    addi r8, r8, -1
    sb   r2, [r8]
    divu r1, r1, r9
    bnez r1, pu_digit
    la   r3, digits_end
pu_print:
    lbu  r2, [r8]
    sb   r2, [r10]
    addi r8, r8, 1
    bne  r8, r3, pu_print
    ret

s_result:   .asciz "Both cores together: 1 + 2 + ... + 1000 = "
digits:     .space 24
digits_end:

.align 8
total:      .dword 0
core1_done: .dword 0
