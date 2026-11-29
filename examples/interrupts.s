; interrupts.s: a timer interrupt every 10 ms.
;
; The core sets up an interrupt handler, starts the timer, then goes to sleep
; with `wfi`. Each time the timer fires, the core wakes, runs the handler (which
; prints a star and counts), and goes back to sleep. After 5 interrupts it
; reports how much chip time passed, read from the cycle counter.

.equ CONSOLE,        0xF0000000
.equ TIMER_INTERVAL, 0xF0000010
.equ TIMER_IRQ,      2              ; bit 1 in ipend / imask
.equ IE,             1              ; status bit 0: interrupts enabled
.equ TEN_MS,         1000000        ; ticks in 10 ms at 100 MHz

start:
    li   sp, 0x00100000
    li   r10, CONSOLE

    la   r1, handler
    csrw ivec, r1               ; where to go when an interrupt arrives
    li   r1, TIMER_IRQ
    csrw imask, r1              ; listen to the timer only
    li   r2, TIMER_INTERVAL
    li   r1, TEN_MS
    sd   r1, [r2]               ; start the timer
    li   r1, IE
    csrw status, r1             ; and switch interrupts on

wait:
    wfi                         ; sleep until an interrupt
    la   r1, count
    ld   r1, [r1]
    li   r2, 5
    blt  r1, r2, wait

    csrw status, r0             ; interrupts off
    li   r2, TIMER_INTERVAL
    sd   r0, [r2]               ; timer off

    la   r1, s_report
    call print_str
    rdcyc r1                    ; ticks since reset...
    li   r2, 100000
    divu r1, r1, r2             ; ...in milliseconds
    call print_u64
    la   r1, s_ms
    call print_str
    halt

; The interrupt handler. It must leave every register as it found it,
; because the interrupted code doesn't know it ran.
handler:
    push r1
    push r2
    la   r1, count
    ld   r2, [r1]
    addi r2, r2, 1
    sd   r2, [r1]
    li   r2, '*'
    sb   r2, [r10]
    li   r2, TIMER_IRQ
    csrw ipend, r2              ; acknowledge, or it would fire again at once
    pop  r2
    pop  r1
    iret                        ; back to where we were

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

s_report:   .asciz "\nThe timer fired 5 times in "
s_ms:       .asciz " ms of chip time\n"
digits:     .space 24
digits_end:

.align 8
count:      .dword 0
