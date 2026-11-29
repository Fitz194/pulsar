; cpuid.s: asks the chip who it is.
;
; Real x86 programs use the CPUID instruction to discover what processor
; they're running on. The Pulsar D has its own version.

.equ CONSOLE, 0xF0000000

start:
    li    r10, CONSOLE

    la    r1, s_vendor
    call  print_str
    li    r1, 0
    cpuid r2, r1            ; leaf 0: vendor string, 8 characters packed in r2
    li    r3, 8
vendor_char:
    andi  r4, r2, 0xFF      ; lowest byte is the next character
    sb    r4, [r10]
    shri  r2, r2, 8
    addi  r3, r3, -1
    bnez  r3, vendor_char

    la    r1, s_model
    call  print_str
    li    r1, 1
    cpuid r2, r1            ; leaf 1: model number
    li    r3, 12            ; print 4 hex digits, starting with the top one
hex_digit:
    shr   r4, r2, r3
    andi  r4, r4, 0xF
    la    r5, hex_chars
    add   r5, r5, r4
    lbu   r4, [r5]
    sb    r4, [r10]
    addi  r3, r3, -4
    bge   r3, r0, hex_digit

    la    r1, s_cores
    call  print_str
    li    r1, 3
    cpuid r2, r1            ; leaf 3: number of cores (a single digit)
    addi  r2, r2, '0'
    sb    r2, [r10]
    li    r1, '\n'
    sb    r1, [r10]
    halt

; print_str: prints the zero-terminated string at r1. Uses r1, r2.
print_str:
    lbu   r2, [r1]
    beqz  r2, ps_done
    sb    r2, [r10]
    addi  r1, r1, 1
    j     print_str
ps_done:
    ret

s_vendor:  .asciz "Vendor: "
s_model:   .asciz "\nModel:  0x"
s_cores:   .asciz "\nCores:  "
hex_chars: .ascii "0123456789ABCDEF"
