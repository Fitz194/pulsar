; =============================================================================
;  PONG for the Maia games system, powered by the Pulsar D
; =============================================================================
;
;  Controls:   player 1: W / S        player 2: Up / Down arrows
;              press 1 for one player (against core 1), 2 for two players
;
;  How it uses the hardware:
;   * Core 0 runs the game: input, ball physics, scoring, drawing, sound.
;   * Core 1 is the computer opponent in one-player mode. It runs its own
;     loop, reads the ball's position from shared memory and moves the
;     right-hand paddle.
;   * Both cores sleep with `wfi` until the video chip's VBLANK interrupt
;     starts each new frame, 60 times a second.
;   * All drawing is done by the blitter: one command fills a rectangle.
;   * Sound effects come from voice 0 of the sound chip (a square wave).
;
;  Positions of the ball are kept in fixed point: 256 units = 1 pixel, so the
;  ball can move at fractional speeds and bounce off at many angles.

; ---- hardware ---------------------------------------------------------------
.equ CORE1_START, 0xF0000008
.equ VIDEO,       0xF0001000
.equ BLT_X,       0x40
.equ BLT_Y,       0x48
.equ BLT_W,       0x50
.equ BLT_H,       0x58
.equ BLT_COLOR,   0x60
.equ BLT_CMD,     0x78
.equ BLT_FILL,    1
.equ PALETTE,     0x400
.equ SOUND,       0xF0002000
.equ S_FREQ,      0x00
.equ S_VOLUME,    0x08
.equ S_WAVE,      0x10
.equ S_DURATION,  0x18
.equ INPUT,       0xF0003000
.equ VBLANK,      1
.equ BTN_UP,      1
.equ BTN_DOWN,    2
.equ BTN_START,   64

; ---- the court ----------------------------------------------------------------
.equ SCREEN_W,     640
.equ SCREEN_H,     360
.equ WALL,         8                 ; thickness of the top and bottom walls
.equ PADDLE_W,     10
.equ PADDLE_H,     64
.equ PADDLE_HALF,  32
.equ P1_X,         24
.equ P2_X,         606
.equ PADDLE_MIN,   8                 ; = WALL
.equ PADDLE_MAX,   288               ; = SCREEN_H - WALL - PADDLE_H
.equ PADDLE_START, 148               ; centred
.equ PADDLE_SPEED, 6                 ; pixels per frame
.equ BALL,         10
.equ BALL_HALF,    5

; ---- ball physics (fixed point, 256 = 1 pixel) -----------------------------
.equ BALL_START_X, 80640             ; (320 - 5) * 256
.equ BALL_START_Y, 44800             ; (180 - 5) * 256
.equ Y_MIN_FP,     2048              ; WALL * 256
.equ Y_MAX_FP,     87552             ; (SCREEN_H - WALL - BALL) * 256
.equ P1_BOUNCE_FP, 8704              ; (P1_X + PADDLE_W) * 256
.equ P2_BOUNCE_FP, 152576            ; (P2_X - BALL) * 256
.equ SERVE_SPEED,  768               ; 3 pixels per frame
.equ SPEEDUP,      40                ; added on every paddle hit
.equ MAX_SPEED,    1792              ; 7 pixels per frame
.equ ANGLE,        24                ; how much the hit position steers the ball

; ---- game rules -------------------------------------------------------------
.equ WIN_SCORE,    9
.equ SERVE_DELAY,  60                ; frames before each serve
.equ OVER_DELAY,   90                ; frames before a new game can start
.equ AI_SPEED,     3                 ; the computer's paddle is slower than yours
.equ AI_REACT_X,   400               ; it only chases the ball past this x

.equ MODE_TITLE,   0
.equ MODE_PLAY,    1
.equ MODE_OVER,    2

; ---- colours (palette entries we set up ourselves) ---------------------------
.equ C_BG,   16
.equ C_FG,   17
.equ C_NET,  18
.equ C_P1,   19
.equ C_P2,   20
.equ C_BALL, 21
.equ C_DIM,  22

; ---- font glyph numbers -----------------------------------------------------
.equ G_P, 10
.equ G_O, 11
.equ G_N, 12
.equ G_G, 13
.equ G_W, 14
.equ G_I, 15
.equ G_S, 16
.equ G_A, 17
.equ G_M, 18
.equ G_C, 19
.equ G_U, 20
.equ G_L, 21
.equ G_R, 22
.equ G_D, 23
.equ G_V, 24
.equ G_SPACE, 25
.equ END, 255

; =============================================================================
;  Core 0: the game
; =============================================================================
start:
    li   sp, 0x00F00000
    li   r12, VIDEO              ; r12 always points at the video chip
    call setup

    li   r1, CORE1_START         ; wake core 1: it becomes the computer player
    la   r2, core1_main
    sd   r2, [r1]

    li   r1, VBLANK              ; wake from wfi on every new frame
    csrw imask, r1

main_loop:
    wfi                          ; sleep until the next frame
    li   r1, VBLANK
    csrw ipend, r1               ; acknowledge it
    call read_input
    la   r6, frame_count
    ld   r1, [r6]
    addi r1, r1, 1
    sd   r1, [r6]

    la   r6, mode
    ld   r1, [r6]
    li   r2, MODE_PLAY
    beq  r1, r2, do_play
    li   r2, MODE_OVER
    beq  r1, r2, do_over
do_title:
    call title_update
    call title_draw
    j    main_loop
do_play:
    call play_update
    call play_draw
    j    main_loop
do_over:
    call over_update
    call over_draw
    j    main_loop

; ---- set up colours and sound -------------------------------------------------
setup:
    la   r6, palette_table
sp_loop:
    ld   r1, [r6]                ; palette index (-1 ends the table)
    blt  r1, r0, sp_sound
    ld   r2, [r6 + 8]            ; colour 0x00RRGGBB
    shli r1, r1, 2
    add  r1, r1, r12
    sw   r2, [r1 + PALETTE]
    addi r6, r6, 16
    j    sp_loop
sp_sound:
    li   r11, SOUND
    li   r1, 80
    sd   r1, [r11 + S_VOLUME]    ; voice 0: square wave, moderate volume
    sd   r0, [r11 + S_WAVE]
    ret

; ---- input --------------------------------------------------------------------
; Stores the buttons held now, and the ones newly pressed this frame.
read_input:
    li   r6, INPUT
    ld   r1, [r6]                ; player 1
    ld   r2, [r6 + 8]            ; player 2
    la   r6, held1
    ld   r3, [r6]                ; last frame's buttons
    ld   r4, [r6 + 8]
    sd   r1, [r6]
    sd   r2, [r6 + 8]
    xor  r3, r3, r1              ; pressed = changed AND held now
    and  r3, r3, r1
    xor  r4, r4, r2
    and  r4, r4, r2
    sd   r3, [r6 + 16]           ; press1
    sd   r4, [r6 + 24]           ; press2
    ret

; ---- title screen ---------------------------------------------------------------
title_update:
    la   r6, press1
    ld   r1, [r6]
    ld   r2, [r6 + 8]
    andi r1, r1, BTN_START
    bnez r1, one_player
    andi r2, r2, BTN_START
    bnez r2, two_players
    ret
one_player:
    li   r1, 1
    j    start_game
two_players:
    li   r1, 2
    j    start_game

title_draw:
    push lr
    li   r1, 0
    li   r2, 0
    li   r3, SCREEN_W
    li   r4, SCREEN_H
    li   r5, C_BG
    call fill_rect
    li   r4, WALL
    li   r5, C_FG
    call fill_rect               ; top wall
    li   r2, SCREEN_H - WALL
    call fill_rect               ; bottom wall

    li   r1, 275
    li   r2, 40
    la   r3, txt_maia
    li   r4, 6
    li   r5, C_DIM
    call draw_text
    li   r1, 140
    li   r2, 90
    la   r3, txt_pong
    li   r4, 24
    li   r5, C_FG
    call draw_text

    la   r6, frame_count         ; blink the prompts
    ld   r6, [r6]
    andi r6, r6, 32
    bnez r6, td_hints
    li   r1, 220
    li   r2, 240
    la   r3, txt_1p
    li   r4, 8
    li   r5, C_P1
    call draw_text
    li   r1, 364
    li   r2, 240
    la   r3, txt_2p
    li   r4, 8
    li   r5, C_P2
    call draw_text
td_hints:
    li   r1, 214
    li   r2, 292
    la   r3, txt_vs_cpu
    li   r4, 3
    li   r5, C_DIM
    call draw_text
    li   r1, 364
    li   r2, 292
    la   r3, txt_vs_p2
    li   r4, 3
    li   r5, C_DIM
    call draw_text
    li   r1, 273
    li   r2, 326
    la   r3, txt_credit
    li   r4, 3
    li   r5, C_NET
    call draw_text
    pop  lr
    ret

; ---- starting a game ----------------------------------------------------------------
; r1 = number of players
start_game:
    push lr
    la   r6, players
    sd   r1, [r6]
    la   r6, score1
    sd   r0, [r6]
    sd   r0, [r6 + 8]            ; score2
    li   r1, PADDLE_START
    la   r6, p1_y
    sd   r1, [r6]
    sd   r1, [r6 + 8]            ; p2_y
    li   r1, 1
    la   r6, serve_dir
    sd   r1, [r6]
    call reset_ball
    li   r1, MODE_PLAY
    la   r6, mode
    sd   r1, [r6]
    li   r9, 660
    li   r10, 120
    call beep
    pop  lr
    ret

reset_ball:
    la   r6, ball_x
    li   r1, BALL_START_X
    sd   r1, [r6]
    li   r1, BALL_START_Y
    sd   r1, [r6 + 8]            ; ball_y
    sd   r0, [r6 + 16]           ; ball_vx
    sd   r0, [r6 + 24]           ; ball_vy
    li   r1, SERVE_DELAY
    la   r6, serve_timer
    sd   r1, [r6]
    ret

launch_ball:
    la   r6, serve_dir
    ld   r1, [r6]
    li   r2, SERVE_SPEED
    mul  r1, r1, r2              ; towards the player who conceded
    la   r6, ball_vx
    sd   r1, [r6]
    la   r6, frame_count         ; a pseudo-random slope from the frame count
    ld   r2, [r6]
    li   r3, 37
    mul  r2, r2, r3
    andi r2, r2, 0x1FF
    addi r2, r2, -256            ; -1 to +1 pixels per frame
    la   r6, ball_vy
    sd   r2, [r6]
    ret

; ---- playing --------------------------------------------------------------------------
play_update:
    push lr
    la   r6, held1
    ld   r1, [r6]
    la   r7, p1_y
    call move_paddle
    la   r6, players             ; in two-player mode player 2 steers too;
    ld   r2, [r6]                ; otherwise core 1 moves that paddle
    li   r3, 2
    bne  r2, r3, pu_ball
    la   r6, held2
    ld   r1, [r6]
    la   r7, p2_y
    call move_paddle
pu_ball:
    la   r6, serve_timer
    ld   r1, [r6]
    beqz r1, pu_move
    addi r1, r1, -1              ; counting down to the serve
    sd   r1, [r6]
    bnez r1, pu_done
    call launch_ball
    j    pu_done
pu_move:
    call move_ball
pu_done:
    pop  lr
    ret

; r1 = buttons, r7 = address of the paddle's y position
move_paddle:
    ld   r2, [r7]
    andi r3, r1, BTN_UP
    beqz r3, mp_down
    addi r2, r2, -PADDLE_SPEED
mp_down:
    andi r3, r1, BTN_DOWN
    beqz r3, mp_clamp
    addi r2, r2, PADDLE_SPEED
mp_clamp:
    li   r3, PADDLE_MIN
    bge  r2, r3, mp_max
    mov  r2, r3
mp_max:
    li   r3, PADDLE_MAX
    ble  r2, r3, mp_store
    mov  r2, r3
mp_store:
    sd   r2, [r7]
    ret

move_ball:
    push lr
    la   r13, ball_x             ; r13 -> ball_x, ball_y, ball_vx, ball_vy

    ; --- up and down, bouncing off the walls
    ld   r1, [r13 + 8]
    ld   r2, [r13 + 24]
    add  r1, r1, r2
    li   r3, Y_MIN_FP
    bge  r1, r3, mb_bottom
    mov  r1, r3
    neg  r2, r2
    li   r9, 245
    li   r10, 40
    call beep
    j    mb_store_y
mb_bottom:
    li   r3, Y_MAX_FP
    ble  r1, r3, mb_store_y
    mov  r1, r3
    neg  r2, r2
    li   r9, 245
    li   r10, 40
    call beep
mb_store_y:
    sd   r1, [r13 + 8]
    sd   r2, [r13 + 24]

    ; --- left and right
    ld   r1, [r13]
    ld   r2, [r13 + 16]
    add  r1, r1, r2
    sd   r1, [r13]
    sari r4, r1, 8               ; r4 = ball x in pixels
    ld   r5, [r13 + 8]
    sari r5, r5, 8               ; r5 = ball y in pixels
    blt  r2, r0, mb_left

    ; moving right: has it reached player 2's paddle?
    li   r3, P2_X - BALL
    blt  r4, r3, mb_edges
    li   r3, P2_X + PADDLE_W
    bgt  r4, r3, mb_edges
    la   r6, p2_y
    ld   r6, [r6]
    call paddle_hit
    beqz r7, mb_edges
    li   r3, P2_BOUNCE_FP
    sd   r3, [r13]
    ld   r2, [r13 + 16]
    call speed_up
    neg  r2, r2                  ; now heading left
    sd   r2, [r13 + 16]
    sd   r8, [r13 + 24]
    j    mb_hit

mb_left:
    ; moving left: has it reached player 1's paddle?
    li   r3, P1_X + PADDLE_W
    bgt  r4, r3, mb_edges
    li   r3, P1_X - BALL
    blt  r4, r3, mb_edges
    la   r6, p1_y
    ld   r6, [r6]
    call paddle_hit
    beqz r7, mb_edges
    li   r3, P1_BOUNCE_FP
    sd   r3, [r13]
    ld   r2, [r13 + 16]
    neg  r2, r2                  ; now heading right
    call speed_up
    sd   r2, [r13 + 16]
    sd   r8, [r13 + 24]
    la   r6, frame_count         ; the computer misjudges each return by a
    ld   r1, [r6]                ; different amount (-20 to +19 pixels)
    li   r3, 29
    mul  r1, r1, r3
    andi r1, r1, 0x3F
    li   r3, 40
    remu r1, r1, r3
    addi r1, r1, -20
    la   r6, ai_error
    sd   r1, [r6]
mb_hit:
    li   r9, 490
    li   r10, 50
    call beep
    j    mb_done

mb_edges:
    ; past a paddle and off the screen: a point is scored
    li   r3, -BALL - 4
    blt  r4, r3, mb_p2_scores
    li   r3, SCREEN_W + 4
    bgt  r4, r3, mb_p1_scores
    j    mb_done
mb_p1_scores:
    la   r6, score1
    li   r1, 1                   ; next serve goes towards player 2
    j    mb_score
mb_p2_scores:
    la   r6, score2
    li   r1, -1                  ; next serve goes towards player 1
mb_score:
    la   r7, serve_dir
    sd   r1, [r7]
    ld   r2, [r6]
    addi r2, r2, 1
    sd   r2, [r6]
    li   r9, 120
    li   r10, 300
    call beep
    li   r3, WIN_SCORE
    blt  r2, r3, mb_reset
    ; somebody has won
    la   r7, score1
    ld   r7, [r7]
    li   r8, 1
    beq  r7, r3, mb_winner
    li   r8, 2
mb_winner:
    la   r7, winner
    sd   r8, [r7]
    li   r1, MODE_OVER
    la   r7, mode
    sd   r1, [r7]
    li   r1, OVER_DELAY
    la   r7, over_timer
    sd   r1, [r7]
    li   r9, 330
    li   r10, 600
    call beep
    j    mb_done
mb_reset:
    call reset_ball
mb_done:
    pop  lr
    ret

; r5 = ball y, r6 = paddle y.  Returns r7 = 1 if they overlap, and
; r8 = the new vertical speed: hits near the paddle's ends bounce off steeply.
paddle_hit:
    li   r7, 0
    addi r3, r5, BALL
    blt  r3, r6, ph_done         ; ball is above the paddle
    addi r3, r6, PADDLE_H
    bgt  r5, r3, ph_done         ; ball is below the paddle
    li   r7, 1
    addi r8, r5, BALL_HALF       ; offset from the paddle's centre
    sub  r8, r8, r6
    addi r8, r8, -PADDLE_HALF
    li   r3, ANGLE
    mul  r8, r8, r3
ph_done:
    ret

; r2 = speed (positive): a little faster after every hit, up to a limit
speed_up:
    addi r2, r2, SPEEDUP
    li   r3, MAX_SPEED
    ble  r2, r3, su_done
    mov  r2, r3
su_done:
    ret

play_draw:
    push lr
    call draw_court
    call draw_scores
    li   r1, P1_X
    la   r6, p1_y
    ld   r2, [r6]
    li   r3, PADDLE_W
    li   r4, PADDLE_H
    li   r5, C_P1
    call fill_rect
    li   r1, P2_X
    la   r6, p2_y
    ld   r2, [r6]
    li   r5, C_P2
    call fill_rect
    la   r6, serve_timer         ; the ball blinks while waiting to serve
    ld   r6, [r6]
    beqz r6, pd_ball
    la   r7, frame_count
    ld   r7, [r7]
    andi r7, r7, 8
    bnez r7, pd_done
pd_ball:
    la   r6, ball_x
    ld   r1, [r6]
    sari r1, r1, 8
    ld   r2, [r6 + 8]
    sari r2, r2, 8
    li   r3, BALL
    li   r4, BALL
    li   r5, C_BALL
    call fill_rect
pd_done:
    pop  lr
    ret

draw_court:
    push lr
    li   r1, 0
    li   r2, 0
    li   r3, SCREEN_W
    li   r4, SCREEN_H
    li   r5, C_BG
    call fill_rect               ; clear the screen
    li   r4, WALL
    li   r5, C_FG
    call fill_rect               ; top wall
    li   r2, SCREEN_H - WALL
    call fill_rect               ; bottom wall
    li   r1, 316                 ; the net: a dashed line down the middle
    li   r2, 16
    li   r3, 8
    li   r4, 12
    li   r5, C_NET
dc_net:
    call fill_rect
    addi r2, r2, 24
    li   r6, SCREEN_H - 16
    blt  r2, r6, dc_net
    pop  lr
    ret

draw_scores:
    push lr
    la   r6, score1
    ld   r3, [r6]
    li   r1, 236
    li   r2, 28
    li   r4, 12
    li   r5, C_P1
    call draw_glyph
    la   r6, score2
    ld   r3, [r6]
    li   r1, 368
    li   r2, 28
    li   r4, 12
    li   r5, C_P2
    call draw_glyph
    pop  lr
    ret

; ---- game over --------------------------------------------------------------------------
over_update:
    la   r6, over_timer
    ld   r1, [r6]
    beqz r1, ou_ready
    addi r1, r1, -1
    sd   r1, [r6]
    ret
ou_ready:
    la   r6, press1
    ld   r1, [r6]
    ld   r2, [r6 + 8]
    andi r1, r1, BTN_START
    bnez r1, one_player
    andi r2, r2, BTN_START
    bnez r2, two_players
    ret

over_draw:
    push lr
    call draw_court
    call draw_scores
    li   r1, 150                 ; a clear panel behind the message
    li   r2, 130
    li   r3, 340
    li   r4, 90
    li   r5, C_BG
    call fill_rect
    la   r6, winner
    ld   r6, [r6]
    li   r7, 1
    beq  r6, r7, od_p1
    la   r6, players
    ld   r6, [r6]
    beq  r6, r7, od_cpu
    la   r3, txt_p2_wins
    li   r5, C_P2
    li   r1, 185
    j    od_draw
od_cpu:
    la   r3, txt_cpu_wins
    li   r5, C_P2
    li   r1, 165
    j    od_draw
od_p1:
    la   r3, txt_p1_wins
    li   r5, C_P1
    li   r1, 185
od_draw:
    li   r2, 150
    li   r4, 10
    call draw_text
    la   r6, over_timer          ; then offer a new game
    ld   r6, [r6]
    bnez r6, od_done
    la   r6, frame_count
    ld   r6, [r6]
    andi r6, r6, 32
    bnez r6, od_done
    li   r1, 220
    li   r2, 256
    la   r3, txt_1p
    li   r4, 8
    li   r5, C_P1
    call draw_text
    li   r1, 364
    li   r2, 256
    la   r3, txt_2p
    li   r4, 8
    li   r5, C_P2
    call draw_text
od_done:
    pop  lr
    ret

; ---- drawing helpers ---------------------------------------------------------------------

; fill_rect: r1 = x, r2 = y, r3 = width, r4 = height, r5 = colour.
; One blitter command. Leaves r1-r5 unchanged; uses r11.
fill_rect:
    sd   r1, [r12 + BLT_X]
    sd   r2, [r12 + BLT_Y]
    sd   r3, [r12 + BLT_W]
    sd   r4, [r12 + BLT_H]
    sd   r5, [r12 + BLT_COLOR]
    li   r11, BLT_FILL
    sd   r11, [r12 + BLT_CMD]
    ret

; beep: r9 = pitch in Hz, r10 = length in ms (voice 0). Uses r11.
beep:
    li   r11, SOUND
    sd   r9, [r11 + S_FREQ]
    sd   r10, [r11 + S_DURATION]  ; writing the duration starts the note
    ret

; draw_glyph: r1 = x, r2 = y, r3 = glyph number, r4 = cell size, r5 = colour.
; Glyphs are 3x5 cells; each cell that's set is drawn as a filled square.
; Uses r1-r3 and r6-r11.
draw_glyph:
    push lr
    la   r11, font
    shli r3, r3, 1               ; 2 bytes per glyph
    add  r11, r11, r3
    lhu  r6, [r11]               ; r6 = the glyph's 15 bits
    mov  r3, r4                  ; each cell is r4 x r4
    mov  r8, r1                  ; remember the left edge
    li   r7, 14                  ; bit 14 is the top-left cell
    li   r10, 0                  ; column (0-2)
dg_cell:
    shr  r11, r6, r7
    andi r11, r11, 1
    beqz r11, dg_next_cell
    call fill_rect
dg_next_cell:
    add  r1, r1, r4
    addi r10, r10, 1
    li   r11, 3
    bne  r10, r11, dg_next_bit
    li   r10, 0                  ; end of a row: back to the left edge
    mov  r1, r8
    add  r2, r2, r4
dg_next_bit:
    addi r7, r7, -1
    bge  r7, r0, dg_cell
    pop  lr
    ret

; draw_text: r1 = x, r2 = y, r3 = address of glyph numbers ending with END,
; r4 = cell size, r5 = colour. Uses r1-r3, r6-r11 and r13.
draw_text:
    push lr
    mov  r13, r3
dt_loop:
    lbu  r3, [r13]
    li   r11, END
    beq  r3, r11, dt_done
    push r1
    push r2
    call draw_glyph
    pop  r2
    pop  r1
    shli r11, r4, 2              ; next glyph: 3 cells plus a 1-cell gap
    add  r1, r1, r11
    addi r13, r13, 1
    j    dt_loop
dt_done:
    pop  lr
    ret

; =============================================================================
;  Core 1: the computer player
; =============================================================================
core1_main:
    li   sp, 0x00E00000
    li   r1, VBLANK
    csrw imask, r1
ai_loop:
    wfi                          ; one decision per frame, like core 0
    li   r1, VBLANK
    csrw ipend, r1
    la   r6, mode
    ld   r1, [r6]
    li   r2, MODE_PLAY
    bne  r1, r2, ai_loop         ; nothing to do unless a game is on
    la   r6, players
    ld   r1, [r6]
    li   r2, 1
    bne  r1, r2, ai_loop         ; and only in one-player mode

    la   r6, ball_x
    ld   r1, [r6]
    ld   r3, [r6 + 16]           ; ball_vx
    li   r4, PADDLE_START        ; default: drift back to the middle
    ble  r3, r0, ai_move         ; ball heading away (or waiting to serve)
    sari r1, r1, 8
    li   r2, AI_REACT_X
    blt  r1, r2, ai_move         ; not close enough to worry about yet
    ld   r4, [r6 + 8]            ; aim the paddle's centre at the ball...
    sari r4, r4, 8
    addi r4, r4, BALL_HALF - PADDLE_HALF
    la   r6, ai_error            ; ...give or take a misjudgement
    ld   r6, [r6]
    add  r4, r4, r6
ai_move:
    la   r7, p2_y
    ld   r5, [r7]
    sub  r2, r4, r5              ; how far to go...
    li   r3, AI_SPEED            ; ...but no faster than AI_SPEED
    ble  r2, r3, ai_min
    mov  r2, r3
ai_min:
    neg  r3, r3
    bge  r2, r3, ai_apply
    mov  r2, r3
ai_apply:
    add  r5, r5, r2
    li   r3, PADDLE_MIN
    bge  r5, r3, ai_max
    mov  r5, r3
ai_max:
    li   r3, PADDLE_MAX
    ble  r5, r3, ai_store
    mov  r5, r3
ai_store:
    sd   r5, [r7]
    j    ai_loop

; =============================================================================
;  Data
; =============================================================================
palette_table:                   ; index, colour 0x00RRGGBB
    .dword C_BG,   0x0B1020      ; deep navy
    .dword C_FG,   0xE8E8F0      ; off-white
    .dword C_NET,  0x3A4266      ; dim blue
    .dword C_P1,   0x7FD4FF      ; sky blue
    .dword C_P2,   0xFF8FB0      ; pink
    .dword C_BALL, 0xFFD166      ; amber
    .dword C_DIM,  0x8890B0      ; grey-blue
    .dword -1

txt_maia:     .byte G_M, G_A, G_I, G_A, END
txt_pong:     .byte G_P, G_O, G_N, G_G, END
txt_1p:       .byte 1, G_P, END
txt_2p:       .byte 2, G_P, END
txt_vs_cpu:   .byte G_V, G_S, G_SPACE, G_C, G_P, G_U, END
txt_vs_p2:    .byte G_V, G_S, G_SPACE, G_P, 2, END
txt_p1_wins:  .byte G_P, 1, G_SPACE, G_W, G_I, G_N, G_S, END
txt_p2_wins:  .byte G_P, 2, G_SPACE, G_W, G_I, G_N, G_S, END
txt_cpu_wins: .byte G_C, G_P, G_U, G_SPACE, G_W, G_I, G_N, G_S, END
txt_credit:   .byte G_P, G_U, G_L, G_S, G_A, G_R, G_SPACE, G_D, END

.align 2
font:                            ; 3x5 glyphs: 3 bits per row, top row first
    .half 0x7b6f          ;  0 0      111 101 101 101 111
    .half 0x2c97          ;  1 1      010 110 010 010 111
    .half 0x73e7          ;  2 2      111 001 111 100 111
    .half 0x73cf          ;  3 3      111 001 111 001 111
    .half 0x5bc9          ;  4 4      101 101 111 001 001
    .half 0x79cf          ;  5 5      111 100 111 001 111
    .half 0x79ef          ;  6 6      111 100 111 101 111
    .half 0x7249          ;  7 7      111 001 001 001 001
    .half 0x7bef          ;  8 8      111 101 111 101 111
    .half 0x7bcf          ;  9 9      111 101 111 001 111
    .half 0x7be4          ; 10 P      111 101 111 100 100
    .half 0x7b6f          ; 11 O      111 101 101 101 111
    .half 0x6b6d          ; 12 N      110 101 101 101 101
    .half 0x796f          ; 13 G      111 100 101 101 111
    .half 0x5bfd          ; 14 W      101 101 111 111 101
    .half 0x7497          ; 15 I      111 010 010 010 111
    .half 0x79cf          ; 16 S      111 100 111 001 111
    .half 0x7bed          ; 17 A      111 101 111 101 101
    .half 0x5fed          ; 18 M      101 111 111 101 101
    .half 0x7927          ; 19 C      111 100 100 100 111
    .half 0x5b6f          ; 20 U      101 101 101 101 111
    .half 0x4927          ; 21 L      100 100 100 100 111
    .half 0x6bad          ; 22 R      110 101 110 101 101
    .half 0x6b6e          ; 23 D      110 101 101 101 110
    .half 0x5b6a          ; 24 V      101 101 101 101 010
    .half 0x0000          ; 25 SPACE  000 000 000 000 000

.align 8
mode:        .dword 0
players:     .dword 1
held1:       .dword 0            ; buttons held (player 1, player 2)...
held2:       .dword 0
press1:      .dword 0            ; ...and newly pressed this frame
press2:      .dword 0
p1_y:        .dword 148
p2_y:        .dword 148
ball_x:      .dword 0
ball_y:      .dword 0
ball_vx:     .dword 0
ball_vy:     .dword 0
score1:      .dword 0
score2:      .dword 0
serve_timer: .dword 0
serve_dir:   .dword 1
winner:      .dword 0
over_timer:  .dword 0
frame_count: .dword 0
ai_error:    .dword 0            ; how far off the computer aims this rally
