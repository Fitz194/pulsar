; hello.s: the classic first program, running on the Pulsar D.
;
; Walks through a string one byte at a time and writes each byte to the
; console register until it reaches the terminating zero.

.equ CONSOLE, 0xF0000000

start:
    li   r1, CONSOLE        ; r1 = address of the console register
    la   r2, message        ; r2 = pointer to the next character
loop:
    lbu  r3, [r2]           ; load one character
    beqz r3, done           ; a zero byte marks the end of the string
    sb   r3, [r1]           ; print it
    addi r2, r2, 1          ; move to the next character
    j    loop
done:
    halt

message:
    .asciz "Hello from the Pulsar D!\n"
