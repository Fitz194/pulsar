# MaiaOS

**A simple desktop for the Pulsar D, written in [Pleione](../PLEIONE.md).**

```sh
cargo run --release -p maia -- maiaos
```

Windows, a mouse pointer and icons, in the spirit of the early Macs, with a night sky
behind them. There are seven apps, like the seven Pleiades, and next to them the
programs on the disk: **Pong**, **Aethori** and **Crash Test**.

| App | What it does |
|---|---|
| **Notes** | A text editor. Saves to the Maia disk; closing it keeps your work |
| **Paint** | Draw with the mouse in 16 colours and three brush sizes; saves `PAINT.IMG` |
| **Terminal** | A command line: `help`, `ls`, `cat`, `write`, `rm`, `edit`, `open`, `cpu`, `temp`, `free`, `time`, `uptime`… |
| **Files** | Everything on the disk. Double-click to open text in Notes and pictures in Paint |
| **Monitor** | Each core's load, the temperature, and the chip's identity from `cpuid` |
| **Life** | Conway's Game of Life, computed on the second core |
| **About** | About MaiaOS |

| Program | |
|---|---|
| **Pong** | Two-player or against core 1. Esc comes back to the desktop |
| **Aethori** | The space shooter, with the Varek flown by core 1 |
| **Crash Test** | Misbehaves on purpose: it tries to overwrite MaiaOS, and is stopped |

Double-click an icon to open it, drag windows by their title bars, and close them
with the box in the corner. Programs take over the whole screen; press **Esc** to
come back. They can also be run from Files (double-click a `.APP`) or the Terminal
(`run pong`). Click **MAIAOS** in the menu bar for About. Your files
live in `maia-disk.img` (pick another with `--disk`).

## How it works

| File | |
|---|---|
| `00_lib.ple` | Hardware addresses, memory and string helpers, numbers, the date and time, sound |
| `01_gfx.ple` | Drawing with the blitter: fills, text, copies, clipping; the colour theme |
| `02_art.ple` | The mouse pointer and icons, as `.pixels` art in an `asm` block |
| `03_fs.ple` | MaiaFS, the file system |
| `04_wm.ple` | The window manager, desktop, menu bar and mouse |
| `05_kernel.ple` | The kernel: traps, user mode, memory protection |
| `06_programs.ple` | `.APP` files: installing, listing and running them |
| `10_notes.ple` … `16_about.ple` | The apps |
| `17_alert.ple` | The alert box that says what crashed |
| `90_main.ple` | Start-up: palette, icons, disk, the boot screen, then the desktop |

**Drawing.** Nothing is drawn pixel by pixel by the CPU. Rectangles, text and
pictures are blitter commands, and when anything changes the whole screen is redrawn
from the back: sky, icons, windows from bottom to top, then the menu bar. Before each
app draws, the blitter's clip rectangle is set to its window, so apps can't scribble
outside it. The mouse pointer is a hardware sprite, so moving it costs nothing.

**Apps** are a table of function pointers (`open`, `close`, `draw`, `key`, `mouse`,
`tick`), so the window manager doesn't need to know anything about them.

**Two cores.** Core 0 runs the desktop. Core 1 starts at `core1_main`, and when Life
is open it works out each generation and draws it into a pixel buffer; core 0 copies
that to the screen with one blitter command. Both cores sleep with `wfi` when they've
nothing to do and count the cycles they slept, which is how Monitor measures load.

**Programs run protected.** A program is loaded at `0x0040_0000` and run in the
chip's user mode, where it can only reach its own memory (up to `0x00F0_0000`), the
screen, and the video, sound, input and thermal registers. It can't touch MaiaOS or
the disk. When it tries:

* **Something harmless** (starting core 1, printing to the console, reading the
  clock), the kernel does it on the program's behalf: it decodes the faulting
  instruction, does the work and carries on. That's how Pong and Aethori run
  unchanged: they start their second core by writing `CORE1_START`, and the
  kernel starts it in user mode too.
* **Anything else** stops the program, and an alert says what it tried, where, and
  on which core.

The timer interrupts the program 20 times a second (through `kimask`, which user
code can't switch off), so the kernel can check for Esc even if the program has
hung. Esc, a crash, or the program halting all bring you back to the desktop, with
the palette, pointer and Life restored.

![Crash Test stopped by MaiaOS](../docs/maiaos-crash.png)

**MaiaOS survives its own bugs too.** If one of the built-in apps crashes, the trap
handler starts the desktop again on a fresh stack, closes the app that crashed and
shows what happened. Type `crash` in the Terminal to see it.

**MaiaFS** is deliberately tiny: sector 0 says `MAIAFS01`, sector 1 is a directory of
16 entries (name, size), and each file has its own 32 KiB slot after that, so there's
nothing to fragment.

The headless tests in `crates/pleione/tests/maiaos.rs` boot MaiaOS and use it with a
scripted mouse and keyboard: they double-click icons, type into the Terminal and
Notes, drag windows, play Pong and Aethori, run Crash Test and a program that
hangs, crash the Terminal, and check what ends up on the disk and the screen.

## Ideas for MaiaOS 3

* Programs written in Pleione, with system calls to save files (they can't use the
  disk directly)
* Running programs in windows next to the apps
* Folders, and files bigger than 32 KiB
