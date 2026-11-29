# Pulsar D

**A 1:32 scale model of a 2005 dual-core processor, built in Rust.**

Pulsar D is a software chip inspired by the Intel Pentium D, the first mainstream
dual-core desktop processor (May 2005). Like the original, it has two 64-bit cores that
share a front-side bus. Unlike the original, it uses a clean RISC instruction set that's
easy to read, assemble and learn from, and it comes with its own assembler and debugger.

```
  ┌──────────────────────── Pulsar D ────────────────────────┐
  │   ┌──────────┐                          ┌──────────┐     │
  │   │  core 0  │                          │  core 1  │     │
  │   │ 16 × 64b │                          │ 16 × 64b │     │
  │   └────┬─────┘                          └────┬─────┘     │
  │════════╧══════════ front-side bus ═══════════╧═══════════│
  │      │               │                │                  │
  │  512 MiB RAM    system registers   video · sound · input │
  │                 (console, core 1)       (coming soon)    │
  └──────────────────────────────────────────────────────────┘
```

| | Pentium D 840 (2005) | Pulsar D |
|---|---|---|
| Cores | 2 | 2, sharing a front-side bus |
| Clock | 3.2 GHz | 100 MHz per core (1:32 scale) |
| Registers | 16 × 64-bit | 16 × 64-bit |
| Instructions | x86-64, variable length | Pulsar RISC, fixed 4 bytes |
| L2 cache | 1 MB per core | 1 MB per core (simulated, planned) |
| RAM | DDR2 | 512 MiB |

The full architecture is in **[SPEC.md](SPEC.md)**.

## Quick start

You'll need Rust ([rustup.rs](https://rustup.rs)).

```sh
git clone https://github.com/Fitz194/pulsar.git
cd pulsar
cargo run --release -p pulsar-debugger -- run examples/hello.s
```

```text
Hello from the Pulsar D!

── Pulsar D stopped after 131 ticks ──
   core 0: halted              131 instructions
   core 1: parked                0 instructions
```

### Example programs

| File | What it shows |
|---|---|
| [`examples/hello.s`](examples/hello.s) | Printing a string, one byte at a time |
| [`examples/fibonacci.s`](examples/fibonacci.s) | Loops, subroutines and printing numbers in decimal |
| [`examples/cpuid.s`](examples/cpuid.s) | Asking the chip who it is (`PULSAR D`, model `0x0505`) |
| [`examples/dual_core.s`](examples/dual_core.s) | Both cores splitting a job and combining results with compare-and-swap |

## The debugger

```sh
cargo run --release -p pulsar-debugger -- debug examples/dual_core.s
```

Step through a program one tick at a time and watch both cores work:

```text
(pulsar) s
core 0 running
   0x00001004  movz r1, 0x8, 0             ;  15: li   r1, CORE1_START
core 1 parked
```

Each line shows the address, the real machine instruction, and the source line it
came from, so you can see exactly how pseudo-instructions like `li` expand.

| Command | Does |
|---|---|
| `s [n]` | Step `n` ticks (each tick runs one instruction on every running core) |
| `c` | Continue until the chip stops or hits a breakpoint |
| `b <label\|addr>` | Toggle a breakpoint |
| `r` | Show both cores' registers side by side |
| `d [where] [n]` | Disassemble |
| `m <where> [n]` | Hex dump memory |
| `i` | Statistics |
| `q` | Quit |

Other modes: `run` (run to completion) and `dis` (show the assembled program).

## Writing programs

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
* Handy pseudo-instructions: `li`, `la`, `mov`, `j`, `call`, `ret`, `beqz`, `bnez`,
  `push`, `pop`, and more.
* Directives: `.equ`, `.org`, `.align`, `.byte`, `.half`, `.word`, `.dword`,
  `.ascii`, `.asciz`, `.space`.

See the docs at the top of [`crates/pulsar-asm/src/lib.rs`](crates/pulsar-asm/src/lib.rs)
for the full list.

## Project layout

```
crates/
  pulsar-core/      the chip: instruction set, cores, bus, dual-core machine, disassembler
  pulsar-asm/       the assembler (plus tests that run every example program)
  pulsar-debugger/  command-line runner and step-through debugger
examples/           Pulsar assembly programs
SPEC.md             the architecture specification
```

## Roadmap

- [x] Instruction set, dual-core lockstep machine, assembler, debugger
- [ ] Cache simulator: L1 and 1 MB L2 per core, hit/miss statistics
- [ ] Video chip: 640×360 framebuffer and blitter, scaled 3× to 1080p
- [ ] Input and sound chips
- [ ] Graphical debugger with live registers, caches and bus traffic
- [ ] Thermal model (it *was* a Pentium D, after all)
- [ ] Games: Pong first, then something bigger
- [ ] SIMD unit, interrupts, threaded dual-core mode

## Testing

```sh
cargo test
```
