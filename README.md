# Pulsar D · Maia

**A 1:32 scale model of a 2005 dual-core processor, built in Rust, the games
console it powers, and a desktop operating system written in its own language.**

**Pulsar D** is a software chip inspired by the Intel Pentium D, the first mainstream
dual-core desktop processor (May 2005). Two 64-bit cores share a front-side bus, each
with its own L1 and 1 MiB L2 caches. It has interrupts and packed SIMD maths, and it
even throttles itself when it gets too hot.

**Maia** is the system built around it: a Pulsar D plus a video chip with a blitter
and hardware sprites, a four-voice sound chip, two gamepads, a mouse, a keyboard and
a disk. It has two games, both written entirely in Pulsar assembly: **Pong**, and a
space shooter, **Aethori: The Varek Assault**.

**MaiaOS** is a simple desktop for it, with windows, icons and seven apps, written in
**Pleione**, a small compiled language made for the Pulsar D. It runs the games as
protected programs in the chip's user mode, so a program that crashes or misbehaves
is stopped and MaiaOS carries on.

![MaiaOS running Life on core 1, the Monitor and the Terminal](docs/maiaos.png)

```
  ┌───────────────────────── Maia ─────────────────────────────┐
  │  ┌────────────────────── Pulsar D ─────────────────────┐   │
  │  │  ┌──────────────┐                ┌──────────────┐   │   │
  │  │  │    core 0    │                │    core 1    │   │   │
  │  │  │  L1I · L1D   │                │  L1I · L1D   │   │   │
  │  │  │  1 MiB L2    │                │  1 MiB L2    │   │   │
  │  │  └──────┬───────┘                └──────┬───────┘   │   │
  │  └═════════╧══════ front-side bus ═════════╧═══════════┘   │
  │      │            │              │           │             │
  │  512 MiB RAM   video chip    sound chip    input     disk  │
  │            640×360, sprites   4 voices   gamepads,  4 MiB  │
  │                                          mouse, keyboard   │
  └────────────────────────────────────────────────────────────┘
```

| | Pentium D 840 (2005) | Pulsar D |
|---|---|---|
| Cores | 2 | 2, sharing a front-side bus |
| Clock | 3.2 GHz | 100 MHz (1:32 scale) |
| Registers | 16 × 64-bit | 16 × 64-bit |
| Instructions | x86-64, variable length | Pulsar RISC, fixed 4 bytes |
| L2 cache | 1 MB per core | 1 MiB per core |
| SIMD | MMX / SSE3 | MMX-style packed integer maths |
| Heat | 130 W, throttles when hot | Simulated, throttles when hot |

The full architecture is in **[SPEC.md](SPEC.md)**.

## Getting started

You'll need Rust ([rustup.rs](https://rustup.rs)). For sound on Linux you also need
the ALSA headers:

```sh
sudo apt install libasound2-dev pkg-config     # Pop!_OS, Ubuntu, Debian
git clone https://github.com/Fitz194/pulsar.git
cd pulsar
```

(No ALSA? Add `--no-default-features` after `-p maia` to build without sound.)

## Use MaiaOS

```sh
cargo run --release -p maia -- maiaos
```

Double-click an icon to open an app, drag windows by their title bars and close them
with the box in the corner. Notes, Paint and the Terminal save to the Maia disk
(`maia-disk.img`), so your work is still there next time. **Pong** and **Aethori**
are in the second column: double-click to play, and press **Esc** to come back to
the desktop. **Crash Test** shows what happens when a program misbehaves. Open **Life** and then
**Monitor** to watch the second core go to work. More in
**[maiaos/README.md](maiaos/README.md)**.

`maiaos/` is a directory of Pleione source files: `maia` compiles it to Pulsar
assembly, assembles it and boots it in one go. The language is described in
**[PLEIONE.md](PLEIONE.md)**.

## Play Aethori: The Varek Assault

```sh
cargo run --release -p maia -- examples/shooter.s
```

The Varek have come in force, and they only know how to attack: they dive straight at
you, ram you, and never retreat. Hold the line through four waves and the Varek heavy
that follows. Ilith, the ship's mind, keeps you company over the comms.

| | Keys |
|---|---|
| Move | W A S D or the arrow keys |
| Fire | Space |
| Launch | 1 or Space |

Shoot down a ravager and it may drop a captured Varek **power cell**, which gives you
twin cannons for 15 seconds. Ships you catch mid-dive score double.

Here **core 0** flies your side (the fighter, shots, collisions, waves, Ilith and all
the drawing) while **core 1 is the Varek**: it sways the formation, picks ships to dive
at you, aims their plasma and flies the heavy. Every ship, shot and explosion is a
hardware sprite; the starfield is drawn into the framebuffer.

## Play Pong

```sh
cargo run --release -p maia -- examples/pong.s
```

On the title screen press **1** to play against the computer, or **2** for two
players. First to 9 wins.

| | Player 1 | Player 2 |
|---|---|---|
| Move | W / S | ↑ / ↓ |
| Start | 1 (or Enter) | 2 |

Esc quits. The window can be resized (or start bigger with `--scale 3`), and `--mute`
turns the sound off. Maia's window uses winit, so it works on Wayland desktops (like
Pop!_OS's COSMIC) as well as X11.

In one-player mode, **core 0** runs the game and **core 1** is your opponent: it runs
its own loop, reads the ball's position from shared memory and steers the right-hand
paddle. Both cores sleep with `wfi` between frames, so Pong uses only a few percent
of the chip. The window title shows the load and the chip's temperature.

### Better cooling (and overclocking)

The Pulsar D models heat like a real Pentium D, and throttles itself above 95 °C. Fit
the AIO liquid cooler and you can overclock it:

```sh
cargo run --release -p maia -- examples/shooter.s --cooler aio --clock 150
```

The window title shows the clock, the chip's load and its temperature. (Neither game
comes anywhere near throttling, but a program that keeps both cores busy will.)

### All the controls

| | Player 1 | Player 2 |
|---|---|---|
| Directions | W A S D | Arrow keys |
| A / B | Space / Left Shift | Right Shift / Right Ctrl |
| Start | 1 or Enter | 2 |
| Select | Tab | Backspace |

### Headless mode

Maia can also run without a window, which is useful for testing and screenshots:

```sh
cargo run --release -p maia -- examples/pong.s --headless --frames 600 \
    --input "130:1" --screenshot pong.png --screenshots 80,330
```

`--input` scripts key presses by frame: `"130:1,200-260:s"` presses 1 on frame 130,
then holds S from frame 200 to 260.

## Other example programs

These run in the terminal with the debugger (below):

| File | What it shows |
|---|---|
| [`hello.s`](examples/hello.s) | Printing a string, one byte at a time |
| [`fibonacci.s`](examples/fibonacci.s) | Loops, subroutines and printing numbers in decimal |
| [`cpuid.s`](examples/cpuid.s) | Asking the chip who it is (`PULSAR D`, model `0x0505`) |
| [`dual_core.s`](examples/dual_core.s) | Both cores splitting a job and combining results with compare-and-swap |
| [`interrupts.s`](examples/interrupts.s) | A timer interrupt every 10 ms, with a handler and `iret` |
| [`pong.s`](examples/pong.s) | Pong (run it with Maia) |
| [`shooter.s`](examples/shooter.s) | Aethori: The Varek Assault (run it with Maia) |
| [`crashtest.s`](examples/crashtest.s) | A program that misbehaves on purpose, to show MaiaOS stopping it (harmless on its own) |

## The debugger

```sh
cargo run --release -p pulsar-debugger -- run examples/hello.s
cargo run --release -p pulsar-debugger -- debug examples/dual_core.s
```

`debug` lets you step through a program one tick at a time and watch both cores:

```text
(pulsar) s
core 0 running
   0x00001004  movz r1, 0x8, 0             ;  15: li   r1, CORE1_START
core 1 parked
```

Each line shows the address, the real machine instruction, and the source line it came
from, so you can see exactly how pseudo-instructions like `li` expand.

| Command | Does |
|---|---|
| `s [n]` | Step `n` ticks |
| `c` | Continue until the chip stops or hits a breakpoint |
| `b <label\|addr>` | Toggle a breakpoint |
| `r` | Both cores' registers and control registers, side by side |
| `d [where] [n]` | Disassemble |
| `m <where> [n]` | Hex dump memory |
| `i` | Statistics: cache hit rates, stalls, bus contention, temperature, interrupts |
| `q` | Quit |

The `dis` mode shows the whole assembled program.

## Writing programs

Programs can be written in Pleione ([PLEIONE.md](PLEIONE.md)) or straight in Pulsar
assembly:

```asm
.equ CONSOLE, 0xF0000000     ; named constant

start:
    li   r1, CONSOLE         ; load any constant
    li   r2, 'P'
    sb   r2, [r1]            ; write a byte to the console
    halt
```

* Registers: `r0` (always zero) to `r15`, with aliases `zero`, `sp` (r14) and `lr` (r15).
* Memory operands: `[r1]`, `[r1 + 8]`, `[sp - 16]`.
* Control registers by name: `csrw imask, r1`, `csrr r2, ipend`.
* Pseudo-instructions: `li`, `la`, `mov`, `neg`, `j`, `call`, `ret`, `jr`, `beqz`,
  `bnez`, `bgt`, `ble`, `push`, `pop`.
* Directives: `.equ`, `.org`, `.align`, `.byte`, `.half`, `.word`, `.dword`,
  `.ascii`, `.asciz`, `.space`, and `.pixels` for sprite art you can read:

```asm
fighter:
    .pixels ".......44......."     ; "." is transparent,
    .pixels "......3443......"     ; hex digits are colours 1-15
```

A minimal Maia game loop:

```asm
    li   r1, 1               ; VBLANK
    csrw imask, r1
frame:
    wfi                      ; sleep until the next frame
    csrw ipend, r1           ; acknowledge it
    ; ... read input, update, draw with the blitter ...
    j    frame
```

## Project layout

```
crates/
  pulsar-core/      the chip and the Maia hardware: instruction set, cores, caches,
                    bus, video, sound, thermal model, machine, disassembler
  pulsar-asm/       the assembler, plus tests that run every example (and play Pong)
  pulsar-debugger/  command-line runner and step-through debugger
  maia/             the console: window, keyboard, mouse, sound, disk, headless mode
  pleione/          the Pleione compiler (plc), plus tests that boot and use MaiaOS
maiaos/             MaiaOS, written in Pleione
examples/           Pulsar assembly programs
SPEC.md             the architecture specification
PLEIONE.md          the Pleione language
```

## Testing

```sh
cargo test
```

The game tests boot each game on a headless Maia and play it with a scripted player
that reads the game's state straight out of the console's RAM. For Pong they check
that a good player can beat the computer and that two-player mode works. For the
shooter, a pilot lines up under the Varek and dodges their plasma; the tests check how
far it gets, and that with infinite lives the whole campaign, heavy included, can be
won.

The Pleione tests compile small programs and check what they print, then boot MaiaOS
and use it with a scripted mouse and keyboard: opening apps, typing in the Terminal
and Notes, dragging windows, playing both games, crashing things on purpose, and
checking what's saved on the disk. The protection tests run tiny kernels in
assembly that put a program in user mode and catch what it does wrong.
