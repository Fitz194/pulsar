; =============================================================================
;  AETHORI: THE VAREK ASSAULT
;  A space shooter for the Maia games system, powered by the Pulsar D
; =============================================================================
;
;  The Varek have come in force. They only know how to attack: they dive
;  straight at you, they ram, and they never retreat. Hold the line through
;  four waves and the Varek heavy that follows them. Ilith, the ship's mind,
;  keeps you company over the comms.
;
;  Controls:  move with W A S D (or the arrow keys), fire with Space.
;             Press 1 (or Space) on the title screen to launch.
;
;  How it uses the hardware:
;   * Core 0 flies the Aethori side: your fighter, your shots, collisions,
;     scoring, waves, Ilith's messages and all the drawing.
;   * Core 1 *is* the Varek. Every frame it moves the formation, picks ships
;     to dive at you, aims their shots and flies the heavy.
;     The two cores share the game state in RAM. To stay out of each other's
;     way, each field has one owner: core 1 moves ships and plasma, core 0
;     decides when they are hit (it sets E_HP and EB_HIT).
;   * The background (space and a scrolling starfield) is drawn into the
;     framebuffer; every ship, shot and explosion is a hardware sprite.
;   * Both cores sleep in `wfi` between frames.

; ---- hardware -----------------------------------------------------------------
.equ CORE1_START, 0xF0000008
.equ VIDEO,       0xF0001000
.equ BLT_X,       0x40
.equ BLT_Y,       0x48
.equ BLT_W,       0x50
.equ BLT_H,       0x58
.equ BLT_COLOR,   0x60
.equ BLT_CMD,     0x78
.equ BLT_FILL,    1
.equ SPR_TABLE_R, 0x80
.equ SPR_COUNT_R, 0x88
.equ SPR_SHEET_R, 0x90
.equ PALETTE,     0x400
.equ FB,          0x01000000
.equ SOUND,       0xF0002000
.equ S_FREQ,      0x00
.equ S_VOLUME,    0x08
.equ S_WAVE,      0x10
.equ S_DURATION,  0x18
.equ V_SHOT,      0x00              ; voice 0: your cannons
.equ V_BOOM,      0x20              ; voice 1: explosions (noise)
.equ V_ENEMY,     0x40              ; voice 2: Varek guns (core 1 plays this one)
.equ V_ILITH,     0x60              ; voice 3: Ilith's chime
.equ INPUT,       0xF0003000
.equ VBLANK,      1
.equ BTN_UP,      1
.equ BTN_DOWN,    2
.equ BTN_LEFT,    4
.equ BTN_RIGHT,   8
.equ BTN_A,       16
.equ BTN_GO,      80                ; A or START

; ---- sprites ----------------------------------------------------------------------
.equ SPR_ON,      1
.equ SPR_FLIPX,   2
.equ SPR_DOUBLE,  8
.equ FLASH_PAL,   0x1000            ; palette offset 16 (in the entry's top byte): white flash
.equ T_PLAYER,    0
.equ T_BOLT,      1
.equ T_LANCER,    2
.equ T_RAVAGER,   3
.equ T_PLASMA,    4
.equ T_EXPLODE,   5                 ; four frames: 5-8
.equ T_POWER,     9
.equ T_BOSS_TOP,  10
.equ T_BOSS_LOW,  11

; ---- colours ------------------------------------------------------------------------
.equ C_SPACE,     0
.equ C_STAR_DIM,  32
.equ C_TEXT,      35
.equ C_ILITH,     36
.equ C_PANEL,     37
.equ C_DIM,       38
.equ C_TITLE,     39
.equ C_RED,       40

.equ SCREEN_W,    640
.equ SCREEN_H,    360

; ---- game rules ------------------------------------------------------------------------
.equ ST_TITLE,    0
.equ ST_PLAY,     1
.equ ST_OVER,     2
.equ ST_WIN,      3
.equ WS_INTRO,    0                 ; Ilith announces the wave
.equ WS_ACTIVE,   1                 ; the Varek are attacking
.equ WS_CLEAR,    2                 ; wave broken, a breather
.equ LAST_WAVE,   5
.equ LIVES,       3
.equ PLAYER_SPEED, 4
.equ PX_MIN,      8
.equ PX_MAX,      616
.equ PY_MIN,      240
.equ PY_MAX,      306
.equ FIRE_DELAY,  9
.equ SHOT_SPEED,  9
.equ RESPAWN_TIME, 100
.equ INVULN_TIME, 120
.equ POWER_TIME,  900               ; 15 seconds of twin cannons
.equ EXPLODE_TIME, 20
.equ BOSS_HP_MAX, 80
.equ BOSS_HALF,   40

; ---- object tables (each entry is a run of 8-byte fields) ----------------------
.equ PS_MAX,  10                    ; your bolts
.equ PS_SIZE, 24
.equ PS_ON,   0
.equ PS_X,    8
.equ PS_Y,    16

.equ EN_MAX,  24                    ; Varek ships
.equ EN_SIZE, 80
.equ E_HP,    0                     ; core 0 owns: 0 = destroyed
.equ E_X,     8                     ; core 1 owns the movement fields
.equ E_Y,     16
.equ E_MODE,  24
.equ E_SX,    32                    ; formation slot
.equ E_SY,    40
.equ E_TYPE,  48                    ; 0 lancer, 1 ravager
.equ E_T,     56
.equ E_FLASH, 64                    ; core 0: frames of white hit-flash left
.equ E_FIRED, 72                    ; core 1: has it fired on this dive?
.equ M_FORM,   0
.equ M_DIVE,   1
.equ M_RETURN, 2
.equ M_ENTER,  3

.equ EB_MAX,  24                    ; Varek plasma
.equ EB_SIZE, 48
.equ EB_ON,   0
.equ EB_X,    8
.equ EB_Y,    16
.equ EB_VX,   24
.equ EB_VY,   32
.equ EB_HIT,  40                    ; core 0 sets this when the plasma hits you

.equ EX_MAX,  16                    ; explosions
.equ EX_SIZE, 32
.equ EX_T,    0
.equ EX_X,    8
.equ EX_Y,    16
.equ EX_BIG,  24

.equ PW_MAX,  2                     ; captured Varek power cells
.equ PW_SIZE, 24
.equ PW_ON,   0
.equ PW_X,    8
.equ PW_Y,    16

.equ STARS,   48
.equ STAR_SIZE, 24
.equ STAR_X,  0
.equ STAR_Y,  8
.equ STAR_SPD, 16

; =============================================================================
;  Core 0: the Aethori
; =============================================================================
start:
    li   sp, 0x00F00000
    li   r12, VIDEO                 ; r12 always points at the video chip
    call setup
    li   r1, CORE1_START            ; wake core 1: it becomes the Varek
    la   r2, core1_main
    sd   r2, [r1]
    li   r1, VBLANK
    csrw imask, r1

main_loop:
    wfi
    li   r1, VBLANK
    csrw ipend, r1
    call read_input
    la   r6, frame
    ld   r1, [r6]
    addi r1, r1, 1
    sd   r1, [r6]
    la   r6, state
    ld   r1, [r6]
    beqz r1, m_title
    li   r2, ST_PLAY
    beq  r1, r2, m_play
    call end_update
    call end_draw
    j    main_loop
m_title:
    call title_update
    call title_draw
    j    main_loop
m_play:
    call play_update
    call play_draw
    j    main_loop

; ---- setup ------------------------------------------------------------------------
setup:
    push lr
    la   r6, palette_table
su_pal:
    ld   r1, [r6]                   ; index, or -1 at the end
    blt  r1, r0, su_flash
    ld   r2, [r6 + 8]
    shli r1, r1, 2
    add  r1, r1, r12
    sw   r2, [r1 + PALETTE]
    addi r6, r6, 16
    j    su_pal
su_flash:
    li   r1, 17                     ; entries 17-31: the hit-flash colours
    li   r2, 0xFFF4F4
su_flash_loop:
    shli r3, r1, 2
    add  r3, r3, r12
    sw   r2, [r3 + PALETTE]
    addi r1, r1, 1
    li   r3, 32
    blt  r1, r3, su_flash_loop

    la   r1, sheet                  ; tell the video chip where the sprites are
    sd   r1, [r12 + SPR_SHEET_R]
    la   r1, sprite_table
    sd   r1, [r12 + SPR_TABLE_R]
    sd   r0, [r12 + SPR_COUNT_R]

    li   r11, SOUND
    li   r1, 40
    sd   r1, [r11 + V_SHOT + S_VOLUME]
    sd   r0, [r11 + V_SHOT + S_WAVE]        ; square
    li   r1, 110
    sd   r1, [r11 + V_BOOM + S_VOLUME]
    li   r1, 3
    sd   r1, [r11 + V_BOOM + S_WAVE]        ; noise
    li   r1, 55
    sd   r1, [r11 + V_ENEMY + S_VOLUME]
    li   r1, 1
    sd   r1, [r11 + V_ENEMY + S_WAVE]       ; triangle
    li   r1, 70
    sd   r1, [r11 + V_ILITH + S_VOLUME]
    li   r1, 1
    sd   r1, [r11 + V_ILITH + S_WAVE]
    call init_stars
    pop  lr
    ret

init_stars:
    push lr
    la   r13, stars
    li   r7, 0
is_loop:
    la   r10, rng0
    li   r1, SCREEN_W
    call rand
    sd   r1, [r13 + STAR_X]
    li   r1, SCREEN_H
    call rand
    sd   r1, [r13 + STAR_Y]
    li   r2, 3
    remu r1, r7, r2
    addi r1, r1, 1                  ; speeds 1-3: near stars move faster
    sd   r1, [r13 + STAR_SPD]
    addi r13, r13, STAR_SIZE
    addi r7, r7, 1
    li   r2, STARS
    blt  r7, r2, is_loop
    pop  lr
    ret

; ---- input ------------------------------------------------------------------------
; Both gamepads steer the same fighter, so WASD and the arrow keys both work.
read_input:
    li   r6, INPUT
    ld   r1, [r6]
    ld   r2, [r6 + 8]
    or   r1, r1, r2
    la   r6, held
    ld   r3, [r6]
    sd   r1, [r6]
    xor  r3, r3, r1                 ; newly pressed = changed AND held now
    and  r3, r3, r1
    sd   r3, [r6 + 8]               ; press
    ret

; ---- title screen --------------------------------------------------------------
title_update:
    la   r6, press
    ld   r1, [r6]
    andi r1, r1, BTN_GO
    bnez r1, new_game
    ret

title_draw:
    push lr
    call draw_background
    la   r13, sprite_table          ; a Varek line-up, and an Aethori fighter
    li   r1, 236
    li   r2, 158
    li   r3, T_LANCER
    li   r4, SPR_ON + SPR_DOUBLE
    call add_sprite
    li   r1, 304
    li   r3, T_RAVAGER
    call add_sprite
    li   r1, 372
    li   r3, T_LANCER
    call add_sprite
    li   r1, 304
    li   r2, 210
    li   r3, T_PLAYER
    call add_sprite
    call finish_sprites

    li   r2, 64
    la   r3, s_title
    li   r4, 10
    li   r5, C_TITLE
    call draw_centered
    li   r2, 126
    la   r3, s_subtitle
    li   r4, 3
    li   r5, C_RED
    call draw_centered
    la   r6, frame                  ; the prompt blinks
    ld   r6, [r6]
    andi r6, r6, 32
    bnez r6, td_rest
    li   r2, 262
    la   r3, s_press
    li   r4, 3
    li   r5, C_TEXT
    call draw_centered
td_rest:
    li   r2, 290
    la   r3, s_controls
    li   r4, 2
    li   r5, C_DIM
    call draw_centered
    li   r2, 312
    la   r3, s_title_ilith
    li   r4, 2
    li   r5, C_ILITH
    call draw_centered
    li   r2, 340
    la   r3, s_credit
    li   r4, 2
    li   r5, C_STAR_DIM
    call draw_centered
    pop  lr
    ret

; ---- starting a game -----------------------------------------------------------------
new_game:
    push lr
    la   r1, objects_start          ; wipe every ship, shot and counter
    la   r2, objects_end
ng_clear:
    sd   r0, [r1]
    addi r1, r1, 8
    bltu r1, r2, ng_clear
    li   r1, LIVES
    la   r6, lives
    sd   r1, [r6]
    li   r1, 1
    la   r6, wave
    sd   r1, [r6]
    la   r6, form_dir
    sd   r1, [r6]
    call reset_player
    call start_wave_intro
    li   r1, ST_PLAY                ; publish last: core 1 joins in now
    la   r6, state
    sd   r1, [r6]
    pop  lr
    ret

reset_player:
    li   r1, 312
    la   r6, player_x
    sd   r1, [r6]
    li   r1, PY_MAX
    la   r6, player_y
    sd   r1, [r6]
    li   r1, 1
    la   r6, player_alive
    sd   r1, [r6]
    li   r1, INVULN_TIME
    la   r6, invuln
    sd   r1, [r6]
    ret

start_wave_intro:
    push lr
    la   r6, wave_state
    sd   r0, [r6]                   ; WS_INTRO
    li   r1, 150
    la   r6, wave_timer
    sd   r1, [r6]
    la   r6, wave
    ld   r1, [r6]
    addi r1, r1, -1
    shli r1, r1, 3
    la   r6, wave_msgs
    add  r6, r6, r1
    ld   r3, [r6]
    call say
    pop  lr
    ret

; say: shows Ilith's message at r3 for four seconds, with a chime.
say:
    la   r6, msg_ptr
    sd   r3, [r6]
    li   r1, 240
    la   r6, msg_timer
    sd   r1, [r6]
    li   r9, V_ILITH
    li   r10, 740
    li   r11, 70
    j    sound

; ---- playing -----------------------------------------------------------------------
play_update:
    push lr
    call update_player
    call update_shots
    call collide_shots
    call collide_player
    call update_effects
    call update_wave
    la   r6, msg_timer
    ld   r1, [r6]
    beqz r1, pu_done
    addi r1, r1, -1
    sd   r1, [r6]
pu_done:
    pop  lr
    ret

update_player:
    push lr
    la   r6, power_timer            ; twin cannons wear off
    ld   r1, [r6]
    beqz r1, up_invuln
    addi r1, r1, -1
    sd   r1, [r6]
up_invuln:
    la   r6, invuln
    ld   r1, [r6]
    beqz r1, up_alive
    addi r1, r1, -1
    sd   r1, [r6]
up_alive:
    la   r6, player_alive
    ld   r1, [r6]
    bnez r1, up_move
    la   r6, respawn_timer          ; shot down: wait, then a new fighter
    ld   r1, [r6]
    addi r1, r1, -1
    sd   r1, [r6]
    bnez r1, up_done
    la   r6, lives
    ld   r1, [r6]
    beqz r1, up_game_over
    call reset_player
    la   r3, msg_respawn
    call say
    j    up_done
up_game_over:
    li   r1, ST_OVER
    la   r6, state
    sd   r1, [r6]
    li   r1, 120
    la   r6, end_timer
    sd   r1, [r6]
    la   r3, msg_lost
    call say
    j    up_done

up_move:
    la   r6, held
    ld   r5, [r6]                   ; r5 = buttons
    la   r6, player_x
    ld   r1, [r6]
    andi r2, r5, BTN_LEFT
    beqz r2, up_right
    addi r1, r1, -PLAYER_SPEED
up_right:
    andi r2, r5, BTN_RIGHT
    beqz r2, up_xclamp
    addi r1, r1, PLAYER_SPEED
up_xclamp:
    li   r2, PX_MIN
    bge  r1, r2, up_xmax
    mov  r1, r2
up_xmax:
    li   r2, PX_MAX
    ble  r1, r2, up_xstore
    mov  r1, r2
up_xstore:
    sd   r1, [r6]
    la   r6, player_y
    ld   r1, [r6]
    andi r2, r5, BTN_UP
    beqz r2, up_down
    addi r1, r1, -PLAYER_SPEED
up_down:
    andi r2, r5, BTN_DOWN
    beqz r2, up_yclamp
    addi r1, r1, PLAYER_SPEED
up_yclamp:
    li   r2, PY_MIN
    bge  r1, r2, up_ymax
    mov  r1, r2
up_ymax:
    li   r2, PY_MAX
    ble  r1, r2, up_ystore
    mov  r1, r2
up_ystore:
    sd   r1, [r6]

    la   r6, fire_cool              ; cannons
    ld   r1, [r6]
    beqz r1, up_fire
    addi r1, r1, -1
    sd   r1, [r6]
    j    up_done
up_fire:
    andi r2, r5, BTN_A
    beqz r2, up_done
    li   r1, FIRE_DELAY
    sd   r1, [r6]
    la   r6, player_x
    ld   r1, [r6]
    la   r6, player_y
    ld   r2, [r6]
    addi r2, r2, -8
    la   r6, power_timer
    ld   r3, [r6]
    bnez r3, up_twin
    call spawn_shot
    j    up_fire_sound
up_twin:
    addi r1, r1, -6
    call spawn_shot
    addi r1, r1, 12
    call spawn_shot
up_fire_sound:
    li   r9, V_SHOT
    li   r10, 1250
    li   r11, 25
    call sound
up_done:
    pop  lr
    ret

; spawn_shot: a bolt at (r1, r2). Keeps r1 and r2; uses r3, r6, r7.
spawn_shot:
    la   r6, pshots
    li   r7, PS_MAX
ss_loop:
    ld   r3, [r6 + PS_ON]
    beqz r3, ss_found
    addi r6, r6, PS_SIZE
    addi r7, r7, -1
    bnez r7, ss_loop
    ret
ss_found:
    sd   r1, [r6 + PS_X]
    sd   r2, [r6 + PS_Y]
    li   r3, 1
    sd   r3, [r6 + PS_ON]
    ret

update_shots:
    la   r6, pshots
    li   r7, PS_MAX
us_loop:
    ld   r1, [r6 + PS_ON]
    beqz r1, us_next
    ld   r2, [r6 + PS_Y]
    addi r2, r2, -SHOT_SPEED
    sd   r2, [r6 + PS_Y]
    li   r3, -16
    bge  r2, r3, us_next
    sd   r0, [r6 + PS_ON]
us_next:
    addi r6, r6, PS_SIZE
    addi r7, r7, -1
    bnez r7, us_loop
    ret

; Every bolt against every Varek ship, and the heavy.
collide_shots:
    push lr
    la   r13, pshots
    li   r7, PS_MAX
cs_shot:
    ld   r1, [r13 + PS_ON]
    beqz r1, cs_next_shot
    ld   r1, [r13 + PS_X]
    addi r1, r1, 8                  ; the bolt's tip
    ld   r2, [r13 + PS_Y]
    addi r2, r2, 3
    la   r6, enemies
    li   r5, EN_MAX
cs_enemy:
    ld   r3, [r6 + E_HP]
    beqz r3, cs_next_enemy
    ld   r3, [r6 + E_X]
    blt  r1, r3, cs_next_enemy
    addi r3, r3, 16
    bge  r1, r3, cs_next_enemy
    ld   r3, [r6 + E_Y]
    blt  r2, r3, cs_next_enemy
    addi r3, r3, 16
    bge  r2, r3, cs_next_enemy
    sd   r0, [r13 + PS_ON]          ; hit: the bolt is spent
    call hit_enemy
    j    cs_next_shot
cs_next_enemy:
    addi r6, r6, EN_SIZE
    addi r5, r5, -1
    bnez r5, cs_enemy
    la   r6, boss_hp
    ld   r3, [r6]
    beqz r3, cs_next_shot
    la   r6, boss_x
    ld   r3, [r6]
    addi r4, r3, 4
    blt  r1, r4, cs_next_shot
    addi r4, r3, 60
    bge  r1, r4, cs_next_shot
    la   r6, boss_y
    ld   r3, [r6]
    blt  r2, r3, cs_next_shot
    addi r4, r3, 56
    bge  r2, r4, cs_next_shot
    sd   r0, [r13 + PS_ON]
    call hit_boss
cs_next_shot:
    addi r13, r13, PS_SIZE
    addi r7, r7, -1
    bnez r7, cs_shot
    pop  lr
    ret

; hit_enemy: the ship at r6 takes a hit. Keeps r6, r7 and r13.
hit_enemy:
    push lr
    ld   r1, [r6 + E_HP]
    addi r1, r1, -1
    sd   r1, [r6 + E_HP]
    li   r2, 6
    sd   r2, [r6 + E_FLASH]
    bnez r1, he_tink
    ld   r1, [r6 + E_X]             ; destroyed
    ld   r2, [r6 + E_Y]
    li   r3, 0
    call spawn_explosion
    ld   r3, [r6 + E_TYPE]          ; 100 for a lancer, 300 for a ravager...
    li   r1, 100
    beqz r3, he_mode
    li   r1, 300
he_mode:
    ld   r3, [r6 + E_MODE]          ; ...double if you caught it mid-dive
    li   r4, M_DIVE
    bne  r3, r4, he_add
    shli r1, r1, 1
he_add:
    call add_score
    ld   r3, [r6 + E_TYPE]          ; sometimes it drops its power cell
    li   r1, 20
    beqz r3, he_roll
    li   r1, 2
he_roll:
    la   r10, rng0
    call rand
    bnez r1, he_boom
    ld   r1, [r6 + E_X]
    ld   r2, [r6 + E_Y]
    call spawn_power
he_boom:
    li   r9, V_BOOM
    li   r10, 1800
    li   r11, 160
    call sound
    pop  lr
    ret
he_tink:
    li   r9, V_BOOM
    li   r10, 4000
    li   r11, 30
    call sound
    pop  lr
    ret

hit_boss:
    push lr
    li   r1, 4
    la   r6, boss_flash
    sd   r1, [r6]
    la   r6, boss_hp
    ld   r1, [r6]
    addi r1, r1, -1
    sd   r1, [r6]
    li   r2, BOSS_HALF
    bne  r1, r2, hb_dead
    la   r3, msg_boss_half
    call say
    la   r6, boss_hp
    ld   r1, [r6]
hb_dead:
    bnez r1, hb_tink
    la   r6, boss_x                 ; destroyed: a chain of explosions
    ld   r1, [r6]
    la   r6, boss_y
    ld   r2, [r6]
    li   r3, 1
    call spawn_explosion
    addi r1, r1, 32
    call spawn_explosion
    addi r2, r2, 28
    call spawn_explosion
    addi r1, r1, -32
    call spawn_explosion
    addi r1, r1, 16
    addi r2, r2, -14
    call spawn_explosion
    li   r1, 5000
    call add_score
    li   r9, V_BOOM
    li   r10, 600
    li   r11, 900
    call sound
    pop  lr
    ret
hb_tink:
    li   r9, V_BOOM
    li   r10, 3000
    li   r11, 25
    call sound
    pop  lr
    ret

; add_score: score += r1. Uses r2, r3.
add_score:
    la   r2, score
    ld   r3, [r2]
    add  r3, r3, r1
    sd   r3, [r2]
    ret

; spawn_explosion: at (r1, r2), big if r3 = 1. Keeps r1-r3, r5-r7, r13.
spawn_explosion:
    la   r4, explosions
    li   r8, EX_MAX
se_loop:
    ld   r11, [r4 + EX_T]
    beqz r11, se_found
    addi r4, r4, EX_SIZE
    addi r8, r8, -1
    bnez r8, se_loop
    ret
se_found:
    sd   r1, [r4 + EX_X]
    sd   r2, [r4 + EX_Y]
    sd   r3, [r4 + EX_BIG]
    li   r11, EXPLODE_TIME
    sd   r11, [r4 + EX_T]
    ret

; spawn_power: a power cell at (r1, r2). Keeps r1-r3, r5-r7, r13.
spawn_power:
    la   r4, powerups
    li   r8, PW_MAX
sw_find:
    ld   r11, [r4 + PW_ON]
    beqz r11, sw_found
    addi r4, r4, PW_SIZE
    addi r8, r8, -1
    bnez r8, sw_find
    ret
sw_found:
    sd   r1, [r4 + PW_X]
    sd   r2, [r4 + PW_Y]
    li   r11, 1
    sd   r11, [r4 + PW_ON]
    ret

; Power cells, Varek plasma and ramming Varek ships against the fighter.
collide_player:
    push lr
    la   r6, player_alive
    ld   r1, [r6]
    beqz r1, cp_done
    la   r6, player_x
    ld   r1, [r6]
    addi r1, r1, 8                  ; r1, r2 = the fighter's centre
    la   r6, player_y
    ld   r2, [r6]
    addi r2, r2, 8
    li   r13, 0                     ; r13 = 1 if we got hit

    la   r6, powerups
    li   r5, PW_MAX
cp_power:
    ld   r3, [r6 + PW_ON]
    beqz r3, cp_power_next
    li   r4, 28                     ; |dx| < 14 and |dy| < 14
    ld   r3, [r6 + PW_X]
    addi r3, r3, 8
    sub  r3, r3, r1
    addi r3, r3, 14
    bgeu r3, r4, cp_power_next
    ld   r3, [r6 + PW_Y]
    addi r3, r3, 8
    sub  r3, r3, r2
    addi r3, r3, 14
    bgeu r3, r4, cp_power_next
    sd   r0, [r6 + PW_ON]
    li   r3, POWER_TIME
    la   r4, power_timer
    sd   r3, [r4]
    li   r3, 1
    la   r4, got_power
    sd   r3, [r4]
cp_power_next:
    addi r6, r6, PW_SIZE
    addi r5, r5, -1
    bnez r5, cp_power

    la   r6, invuln                 ; just respawned: nothing can touch you
    ld   r3, [r6]
    bnez r3, cp_after

    la   r6, ebullets
    li   r5, EB_MAX
cp_bullet:
    ld   r3, [r6 + EB_ON]
    beqz r3, cp_bullet_next
    ld   r3, [r6 + EB_HIT]
    bnez r3, cp_bullet_next
    li   r4, 14                     ; |dx| < 7 and |dy| < 7: a small hitbox
    ld   r3, [r6 + EB_X]
    addi r3, r3, 8
    sub  r3, r3, r1
    addi r3, r3, 7
    bgeu r3, r4, cp_bullet_next
    ld   r3, [r6 + EB_Y]
    addi r3, r3, 8
    sub  r3, r3, r2
    addi r3, r3, 7
    bgeu r3, r4, cp_bullet_next
    li   r3, 1
    sd   r3, [r6 + EB_HIT]          ; core 1 will retire this plasma
    li   r13, 1
cp_bullet_next:
    addi r6, r6, EB_SIZE
    addi r5, r5, -1
    bnez r5, cp_bullet

    la   r6, enemies
    li   r5, EN_MAX
cp_ram:
    ld   r3, [r6 + E_HP]
    beqz r3, cp_ram_next
    li   r4, 24                     ; |dx| < 12 and |dy| < 12
    ld   r3, [r6 + E_X]
    addi r3, r3, 8
    sub  r3, r3, r1
    addi r3, r3, 12
    bgeu r3, r4, cp_ram_next
    ld   r3, [r6 + E_Y]
    addi r3, r3, 8
    sub  r3, r3, r2
    addi r3, r3, 12
    bgeu r3, r4, cp_ram_next
    sd   r0, [r6 + E_HP]            ; the rammer dies too
    push r1
    push r2
    ld   r1, [r6 + E_X]
    ld   r2, [r6 + E_Y]
    li   r3, 0
    call spawn_explosion
    pop  r2
    pop  r1
    li   r13, 1
cp_ram_next:
    addi r6, r6, EN_SIZE
    addi r5, r5, -1
    bnez r5, cp_ram
cp_after:
    beqz r13, cp_power_msg
    call kill_player
cp_power_msg:
    la   r6, got_power
    ld   r3, [r6]
    beqz r3, cp_done
    sd   r0, [r6]
    la   r3, msg_power
    call say
cp_done:
    pop  lr
    ret

kill_player:
    push lr
    la   r6, player_alive
    sd   r0, [r6]
    li   r1, RESPAWN_TIME
    la   r6, respawn_timer
    sd   r1, [r6]
    la   r6, lives
    ld   r1, [r6]
    addi r1, r1, -1
    sd   r1, [r6]
    la   r6, power_timer
    sd   r0, [r6]
    la   r6, player_x
    ld   r1, [r6]
    addi r1, r1, -8
    la   r6, player_y
    ld   r2, [r6]
    addi r2, r2, -8
    li   r3, 1
    call spawn_explosion
    li   r9, V_BOOM
    li   r10, 500
    li   r11, 600
    call sound
    pop  lr
    ret

update_effects:
    la   r6, explosions
    li   r5, EX_MAX
ue_loop:
    ld   r1, [r6 + EX_T]
    beqz r1, ue_next
    addi r1, r1, -1
    sd   r1, [r6 + EX_T]
ue_next:
    addi r6, r6, EX_SIZE
    addi r5, r5, -1
    bnez r5, ue_loop
    la   r6, powerups
    li   r5, PW_MAX
ue_power:
    ld   r1, [r6 + PW_ON]
    beqz r1, ue_power_next
    ld   r2, [r6 + PW_Y]
    addi r2, r2, 1                  ; power cells drift down
    sd   r2, [r6 + PW_Y]
    li   r3, SCREEN_H
    blt  r2, r3, ue_power_next
    sd   r0, [r6 + PW_ON]
ue_power_next:
    addi r6, r6, PW_SIZE
    addi r5, r5, -1
    bnez r5, ue_power
    ret

update_wave:
    push lr
    la   r6, wave_state
    ld   r1, [r6]
    li   r2, WS_ACTIVE
    beq  r1, r2, uw_active
    la   r6, wave_timer
    ld   r2, [r6]
    addi r2, r2, -1
    sd   r2, [r6]
    bnez r2, uw_done
    beqz r1, uw_spawn               ; intro over: here they come
    la   r6, wave                   ; breather over: next wave, or victory
    ld   r1, [r6]
    addi r1, r1, 1
    sd   r1, [r6]
    li   r2, LAST_WAVE
    bgt  r1, r2, uw_victory
    call start_wave_intro
    j    uw_done
uw_victory:
    la   r6, wave
    li   r1, LAST_WAVE
    sd   r1, [r6]
    li   r1, ST_WIN
    la   r6, state
    sd   r1, [r6]
    li   r1, 120
    la   r6, end_timer
    sd   r1, [r6]
    la   r3, msg_win
    call say
    j    uw_done
uw_spawn:
    call spawn_wave
    li   r1, WS_ACTIVE              ; publish last: core 1 starts flying them
    la   r6, wave_state
    sd   r1, [r6]
    j    uw_done
uw_active:
    la   r6, enemies                ; any Varek left?
    li   r5, EN_MAX
uw_count:
    ld   r3, [r6 + E_HP]
    bnez r3, uw_done
    addi r6, r6, EN_SIZE
    addi r5, r5, -1
    bnez r5, uw_count
    la   r6, boss_hp
    ld   r3, [r6]
    bnez r3, uw_done
    li   r1, WS_CLEAR               ; wave broken
    la   r6, wave_state
    sd   r1, [r6]
    li   r1, 150
    la   r6, wave_timer
    sd   r1, [r6]
    la   r6, wave
    ld   r1, [r6]
    li   r2, LAST_WAVE
    beq  r1, r2, uw_done
    la   r3, msg_clear
    call say
uw_done:
    pop  lr
    ret

; Lines up the next wave above the screen. Core 1 is idle while we do this.
spawn_wave:
    la   r6, wave
    ld   r1, [r6]
    addi r1, r1, -1
    shli r1, r1, 5                  ; 32 bytes per wave_table entry
    la   r6, wave_table
    add  r6, r6, r1
    ld   r7, [r6]                   ; rows of ships
    ld   r8, [r6 + 8]               ; bit n set: row n is ravagers
    ld   r1, [r6 + 16]              ; frames between dives
    la   r2, dive_interval
    sd   r1, [r2]
    la   r2, dive_timer
    sd   r1, [r2]
    ld   r1, [r6 + 24]              ; the heavy?
    beqz r1, sw_ships
    li   r2, BOSS_HP_MAX
    la   r3, boss_hp
    sd   r2, [r3]
    li   r2, 288
    la   r3, boss_x
    sd   r2, [r3]
    li   r2, -70
    la   r3, boss_y
    sd   r2, [r3]
    li   r2, 1
    la   r3, boss_dir
    sd   r2, [r3]
    la   r3, boss_t
    sd   r0, [r3]
sw_ships:
    la   r13, enemies
    li   r5, 0                      ; row
sw_row:
    bge  r5, r7, sw_done
    li   r4, 0                      ; column
sw_col:
    li   r1, 52
    mul  r1, r1, r4
    addi r1, r1, 126                ; slot x
    li   r2, 34
    mul  r2, r2, r5
    addi r2, r2, 50                 ; slot y
    sd   r1, [r13 + E_SX]
    sd   r2, [r13 + E_SY]
    sd   r1, [r13 + E_X]
    li   r3, 24                     ; start above the screen, staggered
    mul  r3, r3, r4
    li   r9, 60
    mul  r9, r9, r5
    add  r3, r3, r9
    addi r3, r3, 30
    neg  r3, r3
    sd   r3, [r13 + E_Y]
    li   r3, M_ENTER
    sd   r3, [r13 + E_MODE]
    sd   r0, [r13 + E_FLASH]
    sd   r0, [r13 + E_FIRED]
    sd   r0, [r13 + E_T]
    shr  r3, r8, r5
    andi r3, r3, 1
    sd   r3, [r13 + E_TYPE]
    addi r3, r3, 1                  ; lancers take 1 hit, ravagers 2
    sd   r3, [r13 + E_HP]
    addi r13, r13, EN_SIZE
    addi r4, r4, 1
    li   r3, 8
    blt  r4, r3, sw_col
    addi r5, r5, 1
    j    sw_row
sw_done:
    ret

; ---- drawing ------------------------------------------------------------------------
play_draw:
    push lr
    call draw_background
    call draw_hud
    call draw_message
    call build_sprites
    pop  lr
    ret

; Clears the screen to deep space and scrolls the starfield.
draw_background:
    push lr
    li   r1, 0
    li   r2, 0
    li   r3, SCREEN_W
    li   r4, SCREEN_H
    li   r5, C_SPACE
    call fill_rect
    la   r13, stars
    li   r7, STARS
    li   r8, FB
db_loop:
    ld   r1, [r13 + STAR_X]
    ld   r2, [r13 + STAR_Y]
    ld   r3, [r13 + STAR_SPD]
    add  r2, r2, r3
    li   r4, SCREEN_H
    blt  r2, r4, db_plot
    la   r10, rng0                  ; off the bottom: a new star at the top
    li   r1, SCREEN_W
    call rand
    sd   r1, [r13 + STAR_X]
    li   r2, 0
db_plot:
    sd   r2, [r13 + STAR_Y]
    li   r4, SCREEN_W               ; pixel address = FB + y * 640 + x
    mul  r4, r2, r4
    add  r4, r4, r1
    add  r4, r4, r8
    addi r5, r3, C_STAR_DIM - 1     ; faster stars are brighter
    sb   r5, [r4]
    addi r13, r13, STAR_SIZE
    addi r7, r7, -1
    bnez r7, db_loop
    pop  lr
    ret

draw_hud:
    push lr
    li   r1, 12
    li   r2, 10
    la   r3, s_score
    li   r4, 2
    li   r5, C_DIM
    call draw_text
    push r1
    la   r6, score
    ld   r1, [r6]
    la   r3, num_buf
    call format_6
    pop  r1
    li   r2, 10
    la   r3, num_buf
    li   r4, 2
    li   r5, C_TEXT
    call draw_text
    li   r1, 556
    la   r3, s_wave
    li   r5, C_DIM
    call draw_text
    la   r3, num_buf                ; "n/5"
    la   r6, wave
    ld   r6, [r6]
    addi r6, r6, '0'
    sb   r6, [r3]
    li   r6, '/'
    sb   r6, [r3 + 1]
    li   r6, '5'
    sb   r6, [r3 + 2]
    sb   r0, [r3 + 3]
    li   r5, C_TEXT
    call draw_text
    pop  lr
    ret

; format_6: writes r1 as six decimal digits at r3 (zero-terminated).
; Keeps r3; uses r1, r2, r4, r8.
format_6:
    li   r2, 10
    addi r8, r3, 6
    sb   r0, [r8]
f6_loop:
    addi r8, r8, -1
    remu r4, r1, r2
    addi r4, r4, '0'
    sb   r4, [r8]
    divu r1, r1, r2
    bne  r8, r3, f6_loop
    ret

; Ilith's comms panel along the bottom of the screen.
draw_message:
    push lr
    la   r6, msg_timer
    ld   r1, [r6]
    beqz r1, dm_done
    li   r1, 0
    li   r2, 334
    li   r3, SCREEN_W
    li   r4, 26
    li   r5, C_PANEL
    call fill_rect
    li   r4, 1
    li   r5, C_ILITH
    call fill_rect                  ; a thin violet line on top
    la   r6, msg_ptr
    ld   r7, [r6]
    li   r8, 7                      ; "ILITH: " plus the message, centred
dm_len:
    lbu  r9, [r7]
    beqz r9, dm_centre
    addi r8, r8, 1
    addi r7, r7, 1
    j    dm_len
dm_centre:
    shli r8, r8, 3
    li   r1, SCREEN_W
    sub  r1, r1, r8
    sari r1, r1, 1
    li   r2, 342
    la   r3, s_ilith
    li   r4, 2
    li   r5, C_ILITH
    call draw_text
    la   r6, msg_ptr
    ld   r3, [r6]
    li   r5, C_TEXT
    call draw_text
dm_done:
    pop  lr
    ret

; Fills the sprite table with everything that's flying, then tells the video
; chip how many entries there are.
build_sprites:
    push lr
    la   r13, sprite_table

    la   r6, powerups
    li   r5, PW_MAX
bs_power:
    ld   r1, [r6 + PW_ON]
    beqz r1, bs_power_next
    ld   r1, [r6 + PW_X]
    ld   r2, [r6 + PW_Y]
    li   r3, T_POWER
    li   r4, SPR_ON
    call add_sprite
bs_power_next:
    addi r6, r6, PW_SIZE
    addi r5, r5, -1
    bnez r5, bs_power

    la   r6, boss_hp                ; the heavy: 4 doubled tiles, 64x64.
    ld   r1, [r6]                   ; Its right half is the left half, flipped.
    beqz r1, bs_enemies
    li   r4, SPR_ON + SPR_DOUBLE
    la   r6, boss_flash
    ld   r7, [r6]
    beqz r7, bs_boss
    addi r7, r7, -1
    sd   r7, [r6]
    li   r4, SPR_ON + SPR_DOUBLE + FLASH_PAL
bs_boss:
    la   r6, boss_x
    ld   r1, [r6]
    la   r6, boss_y
    ld   r2, [r6]
    li   r3, T_BOSS_TOP
    call add_sprite
    addi r1, r1, 32
    addi r4, r4, SPR_FLIPX
    call add_sprite
    addi r2, r2, 32
    li   r3, T_BOSS_LOW
    call add_sprite
    addi r1, r1, -32
    addi r4, r4, -SPR_FLIPX
    call add_sprite

bs_enemies:
    la   r6, enemies
    li   r5, EN_MAX
bs_enemy:
    ld   r1, [r6 + E_HP]
    beqz r1, bs_enemy_next
    ld   r1, [r6 + E_X]
    ld   r2, [r6 + E_Y]
    ld   r3, [r6 + E_TYPE]
    addi r3, r3, T_LANCER           ; T_RAVAGER comes right after
    li   r4, SPR_ON
    ld   r7, [r6 + E_FLASH]
    beqz r7, bs_enemy_draw
    addi r7, r7, -1
    sd   r7, [r6 + E_FLASH]
    li   r4, SPR_ON + FLASH_PAL
bs_enemy_draw:
    call add_sprite
bs_enemy_next:
    addi r6, r6, EN_SIZE
    addi r5, r5, -1
    bnez r5, bs_enemy

    la   r6, state                  ; once the game is over, core 1 stops
    ld   r1, [r6]                   ; moving plasma, so don't draw it frozen
    li   r2, ST_PLAY
    bne  r1, r2, bs_plasma_done
    la   r6, ebullets
    li   r5, EB_MAX
bs_plasma:
    ld   r1, [r6 + EB_ON]
    beqz r1, bs_plasma_next
    ld   r1, [r6 + EB_HIT]
    bnez r1, bs_plasma_next
    ld   r1, [r6 + EB_X]
    ld   r2, [r6 + EB_Y]
    li   r3, T_PLASMA
    li   r4, SPR_ON
    call add_sprite
bs_plasma_next:
    addi r6, r6, EB_SIZE
    addi r5, r5, -1
    bnez r5, bs_plasma
bs_plasma_done:

    la   r6, pshots
    li   r5, PS_MAX
bs_shot:
    ld   r1, [r6 + PS_ON]
    beqz r1, bs_shot_next
    ld   r1, [r6 + PS_X]
    ld   r2, [r6 + PS_Y]
    li   r3, T_BOLT
    li   r4, SPR_ON
    call add_sprite
bs_shot_next:
    addi r6, r6, PS_SIZE
    addi r5, r5, -1
    bnez r5, bs_shot

    la   r6, player_alive           ; the fighter blinks while invulnerable
    ld   r1, [r6]
    beqz r1, bs_explosions
    la   r6, invuln
    ld   r1, [r6]
    beqz r1, bs_player
    la   r6, frame
    ld   r1, [r6]
    andi r1, r1, 4
    bnez r1, bs_explosions
bs_player:
    la   r6, player_x
    ld   r1, [r6]
    la   r6, player_y
    ld   r2, [r6]
    li   r3, T_PLAYER
    li   r4, SPR_ON
    call add_sprite

bs_explosions:
    la   r6, explosions
    li   r5, EX_MAX
bs_explode:
    ld   r7, [r6 + EX_T]
    beqz r7, bs_explode_next
    li   r3, EXPLODE_TIME           ; animation frame 0-3
    sub  r3, r3, r7
    li   r8, 5
    divu r3, r3, r8
    addi r3, r3, T_EXPLODE
    ld   r1, [r6 + EX_X]
    ld   r2, [r6 + EX_Y]
    li   r4, SPR_ON
    ld   r8, [r6 + EX_BIG]
    beqz r8, bs_explode_draw
    li   r4, SPR_ON + SPR_DOUBLE
bs_explode_draw:
    call add_sprite
bs_explode_next:
    addi r6, r6, EX_SIZE
    addi r5, r5, -1
    bnez r5, bs_explode

    la   r6, lives                  ; spare fighters, top right
    ld   r5, [r6]
    li   r1, 604
    li   r2, 24
    li   r3, T_PLAYER
    li   r4, SPR_ON
bs_life:
    beqz r5, bs_finish
    call add_sprite
    addi r1, r1, -18
    addi r5, r5, -1
    j    bs_life
bs_finish:
    call finish_sprites
    pop  lr
    ret

; add_sprite: appends (x r1, y r2, tile r3, flags | palette << 8 in r4) at r13.
add_sprite:
    sh   r1, [r13]
    sh   r2, [r13 + 2]
    sh   r3, [r13 + 4]
    sh   r4, [r13 + 6]
    addi r13, r13, 8
    ret

; finish_sprites: tells the video chip how many entries are in the table.
finish_sprites:
    la   r1, sprite_table
    sub  r1, r13, r1
    shri r1, r1, 3
    sd   r1, [r12 + SPR_COUNT_R]
    ret

; ---- game over and victory -------------------------------------------------------------
end_update:
    push lr
    call update_effects
    call update_shots               ; let your last bolts fly off
    la   r6, end_timer
    ld   r1, [r6]
    beqz r1, eu_ready
    addi r1, r1, -1
    sd   r1, [r6]
    j    eu_done
eu_ready:
    la   r6, press
    ld   r1, [r6]
    andi r1, r1, BTN_GO
    beqz r1, eu_done
    call new_game
eu_done:
    pop  lr
    ret

end_draw:
    push lr
    call draw_background
    call draw_hud
    call build_sprites
    la   r6, state
    ld   r1, [r6]
    li   r2, ST_WIN
    beq  r1, r2, ed_win
    la   r3, s_lost
    li   r5, C_RED
    j    ed_title
ed_win:
    la   r3, s_won
    li   r5, C_ILITH
ed_title:
    li   r2, 110
    li   r4, 8
    call draw_centered
    la   r6, score
    ld   r1, [r6]
    la   r3, num_buf
    call format_6
    li   r1, 214
    li   r2, 170
    la   r3, s_final
    li   r4, 3
    li   r5, C_DIM
    call draw_text
    la   r3, num_buf
    li   r5, C_TEXT
    call draw_text
    la   r6, end_timer
    ld   r6, [r6]
    bnez r6, ed_message
    la   r6, frame
    ld   r6, [r6]
    andi r6, r6, 32
    bnez r6, ed_message
    li   r2, 222
    la   r3, s_again
    li   r4, 3
    li   r5, C_TEXT
    call draw_centered
ed_message:
    call draw_message
    pop  lr
    ret

; ---- shared helpers ---------------------------------------------------------------------

; fill_rect: r1 = x, r2 = y, r3 = width, r4 = height, r5 = colour.
; One blitter command. Keeps r1-r5; uses r11.
fill_rect:
    sd   r1, [r12 + BLT_X]
    sd   r2, [r12 + BLT_Y]
    sd   r3, [r12 + BLT_W]
    sd   r4, [r12 + BLT_H]
    sd   r5, [r12 + BLT_COLOR]
    li   r11, BLT_FILL
    sd   r11, [r12 + BLT_CMD]
    ret

; sound: plays r10 Hz for r11 ms on the voice at offset r9. Uses r8.
sound:
    li   r8, SOUND
    add  r8, r8, r9
    sd   r10, [r8 + S_FREQ]
    sd   r11, [r8 + S_DURATION]
    ret

; rand: r1 = a random number from 0 to r1 - 1, from the xorshift state at
; r10 (each core has its own). Keeps everything else except r9.
rand:
    push r2
    ld   r9, [r10]
    shli r2, r9, 13
    xor  r9, r9, r2
    shri r2, r9, 7
    xor  r9, r9, r2
    shli r2, r9, 17
    xor  r9, r9, r2
    sd   r9, [r10]
    remu r1, r9, r1
    pop  r2
    ret

; draw_glyph: r1 = x, r2 = y, r3 = glyph (ASCII code - 32), r4 = cell size,
; r5 = colour. A 3x5 glyph, each set cell drawn as an r4 x r4 square.
; Uses r1-r3 and r6-r11.
draw_glyph:
    push lr
    la   r11, font
    shli r3, r3, 1
    add  r11, r11, r3
    lhu  r6, [r11]
    mov  r3, r4
    mov  r8, r1
    li   r7, 14
    li   r10, 0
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
    li   r10, 0
    mov  r1, r8
    add  r2, r2, r4
dg_next_bit:
    addi r7, r7, -1
    bge  r7, r0, dg_cell
    pop  lr
    ret

; draw_text: r1 = x, r2 = y, r3 = zero-terminated ASCII text, r4 = cell size,
; r5 = colour. Returns r1 just past the text; keeps r2, r4, r5.
; Uses r3, r6-r11 and r13.
draw_text:
    push lr
    mov  r13, r3
dt_loop:
    lbu  r3, [r13]
    beqz r3, dt_done
    addi r3, r3, -32
    li   r11, 64
    bgeu r3, r11, dt_skip           ; not in the font: leave a gap
    push r1
    push r2
    call draw_glyph
    pop  r2
    pop  r1
dt_skip:
    shli r11, r4, 2                 ; 3 cells and a 1-cell gap per character
    add  r1, r1, r11
    addi r13, r13, 1
    j    dt_loop
dt_done:
    pop  lr
    ret

; draw_centered: like draw_text, but centred on the screen (no r1 needed).
draw_centered:
    mov  r7, r3
    li   r8, 0
dc_len:
    lbu  r9, [r7]
    beqz r9, dc_go
    addi r8, r8, 1
    addi r7, r7, 1
    j    dc_len
dc_go:
    shli r9, r4, 2
    mul  r8, r8, r9
    sub  r8, r8, r4
    li   r1, SCREEN_W
    sub  r1, r1, r8
    sari r1, r1, 1
    j    draw_text

; =============================================================================
;  Core 1: the Varek
; =============================================================================
core1_main:
    li   sp, 0x00E00000
    li   r1, VBLANK
    csrw imask, r1
ai_loop:
    wfi
    li   r1, VBLANK
    csrw ipend, r1
    la   r6, state
    ld   r1, [r6]
    li   r2, ST_PLAY
    bne  r1, r2, ai_loop            ; nothing to do unless a game is on
    call ai_plasma
    la   r6, wave_state
    ld   r1, [r6]
    li   r2, WS_ACTIVE
    bne  r1, r2, ai_loop
    call ai_formation
    call ai_ships
    la   r6, wave
    ld   r1, [r6]
    li   r2, LAST_WAVE
    bne  r1, r2, ai_loop
    call ai_heavy
    j    ai_loop

; Moves every plasma bolt, retiring ones that hit or left the screen.
ai_plasma:
    la   r6, ebullets
    li   r5, EB_MAX
ap_loop:
    ld   r1, [r6 + EB_ON]
    beqz r1, ap_next
    ld   r1, [r6 + EB_HIT]
    bnez r1, ap_off
    ld   r1, [r6 + EB_X]
    ld   r3, [r6 + EB_VX]
    add  r1, r1, r3
    sd   r1, [r6 + EB_X]
    ld   r2, [r6 + EB_Y]
    ld   r3, [r6 + EB_VY]
    add  r2, r2, r3
    sd   r2, [r6 + EB_Y]
    li   r3, SCREEN_H + 4
    bgt  r2, r3, ap_off
    li   r3, -20
    blt  r1, r3, ap_off
    li   r3, SCREEN_W + 4
    bgt  r1, r3, ap_off
    j    ap_next
ap_off:
    sd   r0, [r6 + EB_ON]
    sd   r0, [r6 + EB_HIT]
ap_next:
    addi r6, r6, EB_SIZE
    addi r5, r5, -1
    bnez r5, ap_loop
    ret

ai_formation:
    push lr
    la   r8, frame1                 ; sway the formation, a pixel every other frame
    ld   r3, [r8]
    addi r3, r3, 1
    sd   r3, [r8]
    andi r3, r3, 1
    beqz r3, af_dive
    la   r6, form_x
    ld   r1, [r6]
    la   r7, form_dir
    ld   r2, [r7]
    add  r1, r1, r2
    sd   r1, [r6]
    li   r3, 40
    blt  r1, r3, af_left
    li   r2, -1
    sd   r2, [r7]
af_left:
    li   r3, -40
    bgt  r1, r3, af_dive
    li   r2, 1
    sd   r2, [r7]
af_dive:
    la   r6, dive_timer             ; send a ship at the player now and then
    ld   r1, [r6]
    addi r1, r1, -1
    sd   r1, [r6]
    bgt  r1, r0, af_fire
    la   r7, dive_interval
    ld   r1, [r7]
    sd   r1, [r6]
    call pick_ship
    beqz r6, af_fire
    sd   r0, [r6 + E_FIRED]
    li   r1, M_DIVE
    sd   r1, [r6 + E_MODE]
af_fire:
    la   r6, form_fire_timer        ; and a shot from the formation
    ld   r1, [r6]
    addi r1, r1, -1
    sd   r1, [r6]
    bgt  r1, r0, af_done
    la   r7, wave
    ld   r2, [r7]
    li   r3, 7
    mul  r2, r2, r3
    li   r1, 50
    sub  r1, r1, r2                 ; 43 frames in wave 1, 15 in wave 5
    sd   r1, [r6]
    call pick_ship
    beqz r6, af_done
    ld   r1, [r6 + E_X]
    ld   r2, [r6 + E_Y]
    call aimed_shot
af_done:
    pop  lr
    ret

; pick_ship: r6 = a random ship that's sitting in formation, or 0.
; Uses r1-r6, r9, r10.
pick_ship:
    push lr
    la   r10, rng1
    li   r1, EN_MAX
    call rand
    li   r5, EN_MAX
pk_loop:
    li   r2, EN_SIZE
    mul  r6, r1, r2
    la   r2, enemies
    add  r6, r6, r2
    ld   r3, [r6 + E_HP]
    beqz r3, pk_next
    ld   r3, [r6 + E_MODE]
    beqz r3, pk_done                ; M_FORM
pk_next:
    addi r1, r1, 1
    li   r2, EN_MAX
    blt  r1, r2, pk_wrap
    li   r1, 0
pk_wrap:
    addi r5, r5, -1
    bnez r5, pk_loop
    li   r6, 0
pk_done:
    pop  lr
    ret

; aimed_shot: plasma from (r1, r2), angled towards the player.
; Uses r2-r4, r8-r11.
aimed_shot:
    push lr
    la   r3, player_x
    ld   r3, [r3]
    sub  r3, r3, r1
    li   r4, 40
    div  r3, r3, r4
    li   r4, 3
    ble  r3, r4, as_low
    mov  r3, r4
as_low:
    li   r4, -3
    bge  r3, r4, as_go
    mov  r3, r4
as_go:
    addi r2, r2, 8
    call spawn_plasma
    li   r9, V_ENEMY
    li   r10, 300
    li   r11, 40
    call sound
    pop  lr
    ret

; spawn_plasma: at (r1, r2) with sideways speed r3; it falls faster in later
; waves. Keeps r1-r3, r5-r7, r13; uses r4, r8, r11.
spawn_plasma:
    la   r4, ebullets
    li   r11, EB_MAX
spl_find:
    ld   r8, [r4 + EB_ON]
    beqz r8, spl_found
    addi r4, r4, EB_SIZE
    addi r11, r11, -1
    bnez r11, spl_find
    ret
spl_found:
    sd   r1, [r4 + EB_X]
    sd   r2, [r4 + EB_Y]
    sd   r3, [r4 + EB_VX]
    la   r8, wave
    ld   r8, [r8]
    shri r8, r8, 1
    addi r8, r8, 3
    sd   r8, [r4 + EB_VY]
    sd   r0, [r4 + EB_HIT]
    li   r8, 1
    sd   r8, [r4 + EB_ON]           ; publish last
    ret

; clamp_r5: limits r5 to the range -r6 .. r6. Uses r5, r6.
clamp_r5:
    ble  r5, r6, cl_low
    mov  r5, r6
    ret
cl_low:
    neg  r6, r6
    bge  r5, r6, cl_done
    mov  r5, r6
cl_done:
    ret

ai_ships:
    push lr
    la   r13, enemies
    li   r7, EN_MAX
ai_ship:
    ld   r1, [r13 + E_HP]
    beqz r1, ai_next
    ld   r1, [r13 + E_MODE]
    beqz r1, ai_form
    li   r2, M_DIVE
    beq  r1, r2, ai_dive
    la   r6, form_x                 ; entering or returning: fly to the slot
    ld   r3, [r6]
    ld   r1, [r13 + E_SX]
    add  r1, r1, r3
    ld   r2, [r13 + E_SY]
    ld   r3, [r13 + E_X]
    ld   r4, [r13 + E_Y]
    sub  r5, r1, r3
    li   r6, 4
    call clamp_r5
    add  r3, r3, r5
    sub  r5, r2, r4
    li   r6, 5
    call clamp_r5
    add  r4, r4, r5
    sd   r3, [r13 + E_X]
    sd   r4, [r13 + E_Y]
    bne  r3, r1, ai_next
    bne  r4, r2, ai_next
    sd   r0, [r13 + E_MODE]         ; back in formation
    j    ai_next
ai_form:
    la   r6, form_x
    ld   r3, [r6]
    ld   r1, [r13 + E_SX]
    add  r1, r1, r3
    sd   r1, [r13 + E_X]
    ld   r1, [r13 + E_SY]
    sd   r1, [r13 + E_Y]
    j    ai_next
ai_dive:
    ; The Varek don't hold back: down at the player, homing as they go.
    ld   r3, [r13 + E_X]
    ld   r4, [r13 + E_Y]
    la   r6, player_x
    ld   r5, [r6]
    sub  r5, r5, r3
    li   r6, 3
    ld   r1, [r13 + E_TYPE]
    beqz r1, ai_turn
    li   r6, 2                      ; ravagers turn more slowly
ai_turn:
    call clamp_r5
    add  r3, r3, r5
    li   r5, 4
    ld   r1, [r13 + E_TYPE]
    beqz r1, ai_fall
    li   r5, 3
ai_fall:
    la   r6, wave
    ld   r6, [r6]
    shri r6, r6, 2                  ; one notch faster from wave 4
    add  r5, r5, r6
    add  r4, r4, r5
    sd   r3, [r13 + E_X]
    sd   r4, [r13 + E_Y]
    ld   r1, [r13 + E_FIRED]        ; fire once on the way down
    bnez r1, ai_offscreen
    li   r2, 140
    blt  r4, r2, ai_offscreen
    li   r1, 1
    sd   r1, [r13 + E_FIRED]
    mov  r1, r3
    mov  r2, r4
    ld   r5, [r13 + E_TYPE]
    bnez r5, ai_spread
    call aimed_shot
    j    ai_offscreen
ai_spread:
    addi r2, r2, 8                  ; ravagers fire a three-way spread
    li   r3, -2
    call spawn_plasma
    li   r3, 0
    call spawn_plasma
    li   r3, 2
    call spawn_plasma
    li   r9, V_ENEMY
    li   r10, 200
    li   r11, 60
    call sound
ai_offscreen:
    ld   r4, [r13 + E_Y]
    li   r2, SCREEN_H + 8
    blt  r4, r2, ai_next
    li   r4, -24                    ; loop round from the top and rejoin
    sd   r4, [r13 + E_Y]
    li   r1, M_RETURN
    sd   r1, [r13 + E_MODE]
ai_next:
    addi r13, r13, EN_SIZE
    addi r7, r7, -1
    bnez r7, ai_ship
    pop  lr
    ret

; The Varek heavy: no shields, all guns.
ai_heavy:
    push lr
    la   r6, boss_hp
    ld   r1, [r6]
    beqz r1, ah_done
    la   r6, boss_y
    ld   r2, [r6]
    li   r3, 44
    bge  r2, r3, ah_move
    addi r2, r2, 1                  ; still arriving
    sd   r2, [r6]
    j    ah_done
ah_move:
    li   r4, 2                      ; side to side, faster once it's burning
    li   r3, BOSS_HALF
    bgt  r1, r3, ah_speed
    li   r4, 3
ah_speed:
    la   r6, boss_dir
    ld   r3, [r6]
    mul  r4, r4, r3
    la   r5, boss_x
    ld   r2, [r5]
    add  r2, r2, r4
    sd   r2, [r5]
    li   r4, 100
    bgt  r2, r4, ah_right
    li   r3, 1
    sd   r3, [r6]
ah_right:
    li   r4, 476
    blt  r2, r4, ah_guns
    li   r3, -1
    sd   r3, [r6]
ah_guns:
    la   r6, boss_t
    ld   r3, [r6]
    addi r3, r3, 1
    sd   r3, [r6]
    li   r4, 60                     ; a five-way spread every second...
    li   r5, BOSS_HALF
    bgt  r1, r5, ah_rate
    li   r4, 40                     ; ...or faster once it's burning
ah_rate:
    remu r5, r3, r4
    bnez r5, ah_summon
    push r3
    la   r5, boss_x
    ld   r1, [r5]
    addi r1, r1, 24
    la   r5, boss_y
    ld   r2, [r5]
    addi r2, r2, 52
    li   r3, -4
ah_spread:
    call spawn_plasma
    addi r3, r3, 2
    li   r5, 6
    blt  r3, r5, ah_spread
    li   r9, V_ENEMY
    li   r10, 150
    li   r11, 120
    call sound
    pop  r3
ah_summon:
    li   r4, 240                    ; every four seconds, two lancers launch
    remu r5, r3, r4
    bnez r5, ah_done
    li   r1, 8
    call launch_lancer
    li   r1, 40
    call launch_lancer
ah_done:
    pop  lr
    ret

; launch_lancer: revives a destroyed ship slot as a lancer diving from the
; heavy, r1 pixels from its left edge. (Core 1 only ever writes E_HP of a
; slot that's already destroyed, so core 0 can't be using it.)
launch_lancer:
    la   r4, enemies
    li   r11, EN_MAX
ll_find:
    ld   r8, [r4 + E_HP]
    beqz r8, ll_found
    addi r4, r4, EN_SIZE
    addi r11, r11, -1
    bnez r11, ll_find
    ret
ll_found:
    la   r8, boss_x
    ld   r8, [r8]
    add  r8, r8, r1
    sd   r8, [r4 + E_X]
    sd   r8, [r4 + E_SX]
    la   r8, boss_y
    ld   r8, [r8]
    addi r8, r8, 40
    sd   r8, [r4 + E_Y]
    li   r8, 84
    sd   r8, [r4 + E_SY]
    sd   r0, [r4 + E_TYPE]
    sd   r0, [r4 + E_FIRED]
    sd   r0, [r4 + E_FLASH]
    li   r8, M_DIVE
    sd   r8, [r4 + E_MODE]
    li   r8, 1
    sd   r8, [r4 + E_HP]            ; publish last: it's alive now
    ret

; =============================================================================
;  Data
; =============================================================================
.align 8
wave_table:                         ; rows, ravager rows (bit mask), frames between dives, heavy?
    .dword 2, 0, 110, 0
    .dword 3, 0,  90, 0
    .dword 3, 1,  75, 0
    .dword 3, 3,  60, 0
    .dword 1, 0,  80, 1

wave_msgs:
    .dword msg_w1, msg_w2, msg_w3, msg_w4, msg_w5

palette_table:                      ; index, colour 0x00RRGGBB
    .dword 0,  0x05060C             ; deep space
    .dword 1,  0x0D1B2A             ; sprite colours 1-15
    .dword 2,  0x4A6FA5             ;   Aethori blue
    .dword 3,  0xA8C8F0
    .dword 4,  0xF0F4FF
    .dword 5,  0x5CE1E6             ;   cockpit and cannon cyan
    .dword 6,  0xFFB347             ;   engine amber
    .dword 7,  0xFF6B35
    .dword 8,  0xFFF3B0
    .dword 9,  0x2B0A0A             ;   Varek black-red
    .dword 10, 0x8B1E1E             ;   Varek crimson
    .dword 11, 0xE63946
    .dword 12, 0xFF4D6D             ;   Varek plasma
    .dword 13, 0x7CFC9A             ;   power cell green
    .dword 14, 0xB388FF
    .dword 15, 0x6B7280             ;   gunmetal
    .dword 32, 0x4A5478             ; stars, far to near
    .dword 33, 0x9AA4C8
    .dword 34, 0xFFFFFF
    .dword 35, 0xE8ECF8             ; text
    .dword 36, 0xB388FF             ; Ilith's violet
    .dword 37, 0x150E28             ; comms panel
    .dword 38, 0x7A84A8             ; dim text
    .dword 39, 0xA8C8F0             ; title
    .dword 40, 0xE63946             ; Varek red
    .dword -1

s_title:        .asciz "AETHORI"
s_subtitle:     .asciz "THE VAREK ASSAULT"
s_press:        .asciz "PRESS 1 OR SPACE TO LAUNCH"
s_controls:     .asciz "MOVE: WASD OR ARROWS     FIRE: SPACE"
s_title_ilith:  .asciz "ILITH: VAREK SIGNATURES ON LONG-RANGE SCAN. FIGHTERS READY."
s_credit:       .asciz "MAIA GAMES SYSTEM - PULSAR D"
s_score:        .asciz "SCORE "
s_wave:         .asciz "WAVE "
s_ilith:        .asciz "ILITH: "
s_lost:         .asciz "SIGNAL LOST"
s_won:          .asciz "VAREK REPELLED"
s_final:        .asciz "FINAL SCORE "
s_again:        .asciz "PRESS 1 TO FLY AGAIN"

msg_w1:         .asciz "VAREK STRIKE GROUP INBOUND. THEY ONLY KNOW HOW TO ATTACK."
msg_w2:         .asciz "THEY WILL NOT RETREAT. NEITHER WILL WE."
msg_w3:         .asciz "RAVAGERS IN THE LEAD. TWO HITS EACH. MIND THE SPREAD."
msg_w4:         .asciz "THEIR POWER OUTPUT IS SPIKING. STAY SHARP."
msg_w5:         .asciz "VAREK HEAVY CLOSING. NO SHIELDS, ALL GUNS. HIT IT HARD."
msg_clear:      .asciz "WAVE BROKEN. MORE ARE COMING."
msg_power:      .asciz "CAPTURED VAREK POWER CELL. TWIN CANNONS ONLINE."
msg_respawn:    .asciz "ANOTHER FIGHTER IS READY. TRY TO KEEP THIS ONE."
msg_boss_half:  .asciz "IT IS BURNING. IT WILL NOT STOP SHOOTING."
msg_lost:       .asciz "SIGNAL LOST. I WILL KEEP THE LIGHTS ON FOR YOU."
msg_win:        .asciz "THE STRIKE GROUP IS GONE. COME HOME, PILOT."

.align 2
font:                               ; 3x5 glyphs for ASCII 32-95, top row first
    .half 0x0000    ; ' '        000 000 000 000 000
    .half 0x2482    ; '!'        010 010 010 000 010
    .half 0x5a00    ; '"'        101 101 000 000 000
    .half 0x5f7d    ; '#'        101 111 101 111 101
    .half 0x0000    ; '$'        000 000 000 000 000
    .half 0x0000    ; '%'        000 000 000 000 000
    .half 0x0000    ; '&'        000 000 000 000 000
    .half 0x2400    ; quote      010 010 000 000 000
    .half 0x1491    ; '('        001 010 010 010 001
    .half 0x4494    ; ')'        100 010 010 010 100
    .half 0x0aa8    ; '*'        000 101 010 101 000
    .half 0x05d0    ; '+'        000 010 111 010 000
    .half 0x0014    ; ','        000 000 000 010 100
    .half 0x01c0    ; '-'        000 000 111 000 000
    .half 0x0002    ; '.'        000 000 000 000 010
    .half 0x12a4    ; '/'        001 001 010 100 100
    .half 0x7b6f    ; '0'        111 101 101 101 111
    .half 0x2c97    ; '1'        010 110 010 010 111
    .half 0x73e7    ; '2'        111 001 111 100 111
    .half 0x73cf    ; '3'        111 001 111 001 111
    .half 0x5bc9    ; '4'        101 101 111 001 001
    .half 0x79cf    ; '5'        111 100 111 001 111
    .half 0x79ef    ; '6'        111 100 111 101 111
    .half 0x7249    ; '7'        111 001 001 001 001
    .half 0x7bef    ; '8'        111 101 111 101 111
    .half 0x7bcf    ; '9'        111 101 111 001 111
    .half 0x0410    ; ':'        000 010 000 010 000
    .half 0x0414    ; ';'        000 010 000 010 100
    .half 0x1511    ; '<'        001 010 100 010 001
    .half 0x0e38    ; '='        000 111 000 111 000
    .half 0x4454    ; '>'        100 010 001 010 100
    .half 0x72c2    ; '?'        111 001 011 000 010
    .half 0x7be7    ; '@'        111 101 111 100 111
    .half 0x7bed    ; 'A'        111 101 111 101 101
    .half 0x6bae    ; 'B'        110 101 110 101 110
    .half 0x7927    ; 'C'        111 100 100 100 111
    .half 0x6b6e    ; 'D'        110 101 101 101 110
    .half 0x79a7    ; 'E'        111 100 110 100 111
    .half 0x79a4    ; 'F'        111 100 110 100 100
    .half 0x796f    ; 'G'        111 100 101 101 111
    .half 0x5bed    ; 'H'        101 101 111 101 101
    .half 0x7497    ; 'I'        111 010 010 010 111
    .half 0x126f    ; 'J'        001 001 001 101 111
    .half 0x5bad    ; 'K'        101 101 110 101 101
    .half 0x4927    ; 'L'        100 100 100 100 111
    .half 0x5fed    ; 'M'        101 111 111 101 101
    .half 0x6b6d    ; 'N'        110 101 101 101 101
    .half 0x7b6f    ; 'O'        111 101 101 101 111
    .half 0x7be4    ; 'P'        111 101 111 100 100
    .half 0x7b79    ; 'Q'        111 101 101 111 001
    .half 0x6bad    ; 'R'        110 101 110 101 101
    .half 0x79cf    ; 'S'        111 100 111 001 111
    .half 0x7492    ; 'T'        111 010 010 010 010
    .half 0x5b6f    ; 'U'        101 101 101 101 111
    .half 0x5b6a    ; 'V'        101 101 101 101 010
    .half 0x5bfd    ; 'W'        101 101 111 111 101
    .half 0x5aad    ; 'X'        101 101 010 101 101
    .half 0x5a92    ; 'Y'        101 101 010 010 010
    .half 0x72a7    ; 'Z'        111 001 010 100 111
    .half 0x6926    ; '['        110 100 100 100 110
    .half 0x4889    ; backslash  100 100 010 001 001
    .half 0x324b    ; ']'        011 001 001 001 011
    .half 0x2a00    ; '^'        010 101 000 000 000
    .half 0x0007    ; '_'        000 000 000 000 111

.align 8
state:          .dword 0
frame:          .dword 0
held:           .dword 0
press:          .dword 0
rng0:           .dword 0x2545F4914F6CDD1D   ; core 0's random numbers
rng1:           .dword 0x9E3779B97F4A7C15   ; core 1's
num_buf:        .space 16

objects_start:                      ; everything below is wiped by new_game
lives:          .dword 0
score:          .dword 0
wave:           .dword 0
wave_state:     .dword 0
wave_timer:     .dword 0
msg_ptr:        .dword 0
msg_timer:      .dword 0
end_timer:      .dword 0
player_x:       .dword 0
player_y:       .dword 0
player_alive:   .dword 0
respawn_timer:  .dword 0
invuln:         .dword 0
fire_cool:      .dword 0
power_timer:    .dword 0
got_power:      .dword 0
dive_interval:  .dword 0
dive_timer:     .dword 0            ; core 1
form_fire_timer: .dword 0           ; core 1
form_x:         .dword 0            ; core 1
form_dir:       .dword 0            ; core 1
frame1:         .dword 0            ; core 1
boss_hp:        .dword 0
boss_flash:     .dword 0
boss_x:         .dword 0            ; core 1
boss_y:         .dword 0            ; core 1
boss_dir:       .dword 0            ; core 1
boss_t:         .dword 0            ; core 1
pshots:         .space 240          ; PS_MAX * PS_SIZE
enemies:        .space 1920         ; EN_MAX * EN_SIZE
ebullets:       .space 1152         ; EB_MAX * EB_SIZE
explosions:     .space 512          ; EX_MAX * EX_SIZE
powerups:       .space 48           ; PW_MAX * PW_SIZE
objects_end:

stars:          .space 1152         ; STARS * STAR_SIZE
sprite_table:   .space 2048         ; up to 256 entries of 8 bytes

sheet:                              ; 16x16 sprite tiles. "." is transparent,
                                    ; hex digits are colours 1-15 above.
; tile 0: player
    .pixels ".......44......."
    .pixels "......3443......"
    .pixels "......3553......"
    .pixels ".....235532....."
    .pixels ".....255552....."
    .pixels ".....233332....."
    .pixels "....12233221...."
    .pixels "f..1222332221..f"
    .pixels "f.122223322221.f"
    .pixels "2122223333222212"
    .pixels "2222233333322222"
    .pixels "1222221331222221"
    .pixels ".122.113311.221."
    .pixels "..1...6666...1.."
    .pixels "......7667......"
    .pixels "......7..7......"
; tile 1: bolt
    .pixels "................"
    .pixels "................"
    .pixels ".......55......."
    .pixels ".......55......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......44......."
    .pixels ".......55......."
    .pixels ".......55......."
    .pixels "................"
    .pixels "................"
; tile 2: lancer
    .pixels "9..............9"
    .pixels "a9............9a"
    .pixels "aa9..........9aa"
    .pixels "aaa9...99...9aaa"
    .pixels ".aaa9.9aa9.9aaa."
    .pixels "..aaa9aaaa9aaa.."
    .pixels "...a9aabbaa9a..."
    .pixels "...9aabbbbaa9..."
    .pixels "..9aabccccbaa9.."
    .pixels ".9aaabccccbaaa9."
    .pixels "9aa.9abbbba9.aa9"
    .pixels "a9...9abba9...9a"
    .pixels "a.....9aa9.....a"
    .pixels "......9aa9......"
    .pixels ".......aa......."
    .pixels ".......bb......."
; tile 3: ravager
    .pixels "..9..........9.."
    .pixels ".9a9........9a9."
    .pixels ".9aa9......9aa9."
    .pixels "9aaaa999999aaaa9"
    .pixels "9aaaaaaaaaaaaaa9"
    .pixels "9aabbaaaaaabbaa9"
    .pixels "9abbbbaaaabbbba9"
    .pixels "9aaa9abbbba9aaa9"
    .pixels ".9a99acccca99a9."
    .pixels ".9a9.acccca.9a9."
    .pixels ".9a9.abbbba.9a9."
    .pixels "..9..9aaaa9..9.."
    .pixels "..f..9aaaa9..f.."
    .pixels "..f...9aa9...f.."
    .pixels "......9bb9......"
    .pixels ".......bb......."
; tile 4: plasma
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "......bccb......"
    .pixels ".....bccccb....."
    .pixels ".....c4444c....."
    .pixels ".....c4444c....."
    .pixels ".....bccccb....."
    .pixels "......bccb......"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
; tile 5: explosion 1
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "......7..7......"
    .pixels "......7667......"
    .pixels "......a88a......"
    .pixels ".....768867....."
    .pixels ".......66......."
    .pixels ".......a7......."
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "................"
; tile 6: explosion 2
    .pixels "................"
    .pixels "................"
    .pixels "................"
    .pixels "........7a......"
    .pixels "....a..a66......"
    .pixels "...7a67a66......"
    .pixels "....766686a7...."
    .pixels ".....68888667..."
    .pixels ".....68888667..."
    .pixels "....a666867....."
    .pixels "...7a66a66a....."
    .pixels "....7a..66a....."
    .pixels "........a7......"
    .pixels "................"
    .pixels "................"
    .pixels "................"
; tile 7: explosion 3
    .pixels "................"
    .pixels ".......a7......."
    .pixels "......77a......."
    .pixels "......a777......"
    .pixels "......777a......"
    .pixels "..77a7767777a77."
    .pixels ".7a7777667777a.."
    .pixels "..a7766666677a.."
    .pixels "...a7766667a...."
    .pixels "....7766667a...."
    .pixels "....a7777777...."
    .pixels "....a77a7777a..."
    .pixels "....777..7a77..."
    .pixels "....7a.....a...."
    .pixels "................"
    .pixels "................"
; tile 8: explosion 4
    .pixels "................"
    .pixels "................"
    .pixels ".....f.a........"
    .pixels ".....f.....f.a.."
    .pixels "......f.a..f...."
    .pixels "......f..f..f..."
    .pixels "....f..f.a..f..."
    .pixels "..f.a..f..f....."
    .pixels "..f..f..f.a....."
    .pixels "...f.a..f..f...."
    .pixels "......f..f.a...."
    .pixels "......a..f..f..."
    .pixels ".......f....a..."
    .pixels ".....f.a........"
    .pixels ".....f.........."
    .pixels "................"
; tile 9: power cell
    .pixels "................"
    .pixels "................"
    .pixels "......eeee......"
    .pixels ".....edddde....."
    .pixels ".....d4dd4d....."
    .pixels ".....dddddd....."
    .pixels ".....d8dd8d....."
    .pixels ".....d8dd8d....."
    .pixels ".....dddddd....."
    .pixels ".....dddddd....."
    .pixels ".....d4dd4d....."
    .pixels ".....edddde....."
    .pixels "......eeee......"
    .pixels "................"
    .pixels "................"
    .pixels "................"
; tile 10: boss top-left
    .pixels "............666."
    .pixels "............666."
    .pixels "............777."
    .pixels "............aaaa"
    .pixels "............aaaa"
    .pixels "............aaaa"
    .pixels "...........9aaaa"
    .pixels "..........9aaabb"
    .pixels ".......bbbaaaabb"
    .pixels "........9aaaaabc"
    .pixels ".......bbbaaaabc"
    .pixels ".......9aaaaaabc"
    .pixels "......9999aaaab4"
    .pixels ".....99999aaaab4"
    .pixels "....9aabbbaaaab4"
    .pixels "...9aaaaaaaaaabc"
; tile 11: boss bottom-left
    .pixels "..9aaaabbbaaaabc"
    .pixels ".9aaaaaaaaaaaabc"
    .pixels ".afaaaaaaaaaaabb"
    .pixels ".afaaaaaaaaaaabb"
    .pixels ".afaaaaaaaaaaaaa"
    .pixels ".af.aa.aa.aaaaaa"
    .pixels ".af.aa.aa.aaaaaa"
    .pixels "..f....9a...aaaa"
    .pixels "..f....9a...aaaa"
    .pixels "..f....9a...aaaa"
    .pixels "..f....9a...aaaa"
    .pixels "..f.....a...aaaa"
    .pixels "..c.....a......."
    .pixels "........a......."
    .pixels "........b......."
    .pixels "........b......."
