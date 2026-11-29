# MaiaOS

**A simple desktop for the Pulsar D, written in [Pleione](../PLEIONE.md).**

```sh
cargo run --release -p maia -- maiaos
```

Windows, a mouse pointer and icons, in the spirit of the early Macs, with a night sky
behind them. There are seven apps, like the seven Pleiades:

| App | What it does |
|---|---|
| **Notes** | A text editor. Saves to the Maia disk; closing it keeps your work |
| **Paint** | Draw with the mouse in 16 colours and three brush sizes; saves `PAINT.IMG` |
| **Terminal** | A command line: `help`, `ls`, `cat`, `write`, `rm`, `edit`, `open`, `cpu`, `temp`, `free`, `time`, `uptime`… |
| **Files** | Everything on the disk. Double-click to open text in Notes and pictures in Paint |
| **Monitor** | Each core's load, the temperature, and the chip's identity from `cpuid` |
| **Life** | Conway's Game of Life, computed on the second core |
| **About** | About MaiaOS |

Double-click an icon to open it, drag windows by their title bars, and close them
with the box in the corner. Click **MAIAOS** in the menu bar for About. Your files
live in `maia-disk.img` (pick another with `--disk`).

## How it works

| File | |
|---|---|
| `00_lib.ple` | Hardware addresses, memory and string helpers, numbers, the date and time, sound |
| `01_gfx.ple` | Drawing with the blitter: fills, text, copies, clipping; the colour theme |
| `02_art.ple` | The mouse pointer and icons, as `.pixels` art in an `asm` block |
| `03_fs.ple` | MaiaFS, the file system |
| `04_wm.ple` | The window manager, desktop, menu bar and mouse |
| `10_notes.ple` … `16_about.ple` | The apps |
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

**MaiaFS** is deliberately tiny: sector 0 says `MAIAFS01`, sector 1 is a directory of
16 entries (name, size), and each file has its own 32 KiB slot after that, so there's
nothing to fragment.

The headless tests in `crates/pleione/tests/maiaos.rs` boot MaiaOS and use it with a
scripted mouse and keyboard: they double-click icons, type into the Terminal and
Notes, drag windows and check what ends up on the disk and the screen.

## Ideas for MaiaOS 2

* Launch Pong and Aethori from the desktop
* User and kernel mode, so a crashing app can't take the system with it
* Folders, and files bigger than 32 KiB
