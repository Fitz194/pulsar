; =============================================================================
;  CRASH TEST: a program that misbehaves on purpose
; =============================================================================
;
;  It shows a warning, waits three seconds, then tries to overwrite memory at
;  0x1000, which is where MaiaOS lives. Run from MaiaOS, it runs in user mode:
;  the store is a protection fault, MaiaOS stops the program and says what it
;  tried to do, and nothing is harmed.
;
;  Run on its own (cargo run -p maia -- examples/crashtest.s) there's no
;  MaiaOS to stop it. The memory it overwrites is just its own start-up code,
;  which has already run, so it says it got away with it and stops.

.equ VIDEO,       0xF0001000
.equ BLT_X,       0x40
.equ BLT_Y,       0x48
.equ BLT_W,       0x50
.equ BLT_H,       0x58
.equ BLT_COLOR,   0x60
.equ BLT_SRC,     0x68
.equ BLT_CMD,     0x78
.equ BLT_FILL,    1
.equ BLT_TEXT,    4
.equ VBLANK,      1

start:
    li   sp, 0x00F00000

    ; A dark red screen.
    li   r7, VIDEO
    sd   r0, [r7 + BLT_X]
    sd   r0, [r7 + BLT_Y]
    li   r8, 640
    sd   r8, [r7 + BLT_W]
    li   r8, 360
    sd   r8, [r7 + BLT_H]
    li   r8, 52                 ; a dark red in the default palette
    sd   r8, [r7 + BLT_COLOR]
    li   r8, BLT_FILL
    sd   r8, [r7 + BLT_CMD]

    li   r1, 60
    li   r2, 110
    la   r3, title
    li   r4, 15
    li   r5, 4
    call text
    li   r1, 60
    li   r2, 160
    la   r3, line1
    li   r4, 14
    li   r5, 2
    call text
    li   r1, 60
    li   r2, 180
    la   r3, line2
    li   r4, 14
    li   r5, 2
    call text

    ; Wait three seconds.
    li   r1, VBLANK
    csrw imask, r1
    li   r6, 180
wait:
    wfi
    csrw ipend, r1
    addi r6, r6, -1
    bnez r6, wait

    ; The bad deed: overwrite the memory where MaiaOS lives.
    li   r2, 0x1000
    li   r3, -1
    sd   r3, [r2]

    ; Still here? Then nothing protected that memory.
    li   r1, 60
    li   r2, 230
    la   r3, line3
    li   r4, 10
    li   r5, 2
    call text
    halt

; Draws the string at r3 at (r1, r2) in colour r4, r5 pixels per font dot.
text:
    li   r7, VIDEO
    sd   r1, [r7 + BLT_X]
    sd   r2, [r7 + BLT_Y]
    sd   r5, [r7 + BLT_W]
    sd   r4, [r7 + BLT_COLOR]
    sd   r3, [r7 + BLT_SRC]
    li   r8, BLT_TEXT
    sd   r8, [r7 + BLT_CMD]
    ret

title: .asciz "CRASH TEST"
line1: .asciz "IN THREE SECONDS I WILL TRY TO OVERWRITE"
line2: .asciz "MAIAOS IN MEMORY..."
line3: .asciz "NOTHING STOPPED ME. (NO MAIAOS HERE!)"
