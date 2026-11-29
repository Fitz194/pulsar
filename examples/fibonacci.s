; fibonacci.s: prints the first 20 Fibonacci numbers.
;
; Shows loops, a subroutine call (call/ret) and converting a number to decimal
; text with divide and remainder.

.equ CONSOLE, 0xF0000000
.equ COUNT,   20

start:
    li   r10, CONSOLE
    li   r4, 0              ; a = 0
    li   r5, 1              ; b = 1
    li   r6, COUNT          ; how many numbers are left to print
next:
    mov  r1, r4
    call print_u64          ; print a
    li   r1, '\n'
    sb   r1, [r10]
    add  r7, r4, r5         ; (a, b) = (b, a + b)
    mov  r4, r5
    mov  r5, r7
    addi r6, r6, -1
    bnez r6, next
    halt

; print_u64: prints r1 as an unsigned decimal number.
; Uses r1-r3, r8, r9; expects r10 = CONSOLE.
print_u64:
    la   r8, digits_end     ; digits are produced backwards, last digit first
    li   r9, 10
pu_digit:
    remu r2, r1, r9         ; r2 = r1 % 10
    addi r2, r2, '0'        ; turn 0-9 into the characters '0'-'9'
    addi r8, r8, -1
    sb   r2, [r8]
    divu r1, r1, r9         ; r1 = r1 / 10
    bnez r1, pu_digit
    la   r3, digits_end
pu_print:
    lbu  r2, [r8]
    sb   r2, [r10]
    addi r8, r8, 1
    bne  r8, r3, pu_print
    ret

digits:
    .space 24               ; enough for the largest 64-bit number
digits_end:
