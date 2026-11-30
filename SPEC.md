# Pulsar D and the Maia system: architecture specification

> A 1:32 scale model of a dual-core 2005 desktop processor, built in software,
> and the games console built around it.

**Pulsar D** is inspired by the Intel Pentium D (Smithfield, May 2005): two cores on
one package, each with its own caches, talking to each other and to memory over a
shared front-side bus. It keeps that layout and personality (including running hot),
but swaps x86's variable-length instructions for a clean RISC instruction set that's
pleasant to decode, assemble and learn from.

**Maia** is the games system: a Pulsar D plus a video chip, a sound chip and two
gamepads.

| | Pentium D 840 (2005) | Pulsar D |
|---|---|---|
| Cores | 2 | 2, sharing a front-side bus |
| Clock | 3.2 GHz | 100 MHz (1:32 scale) |
| Registers | 16 × 64-bit general purpose | 16 × 64-bit general purpose |
| Instruction set | x86-64, variable length | Pulsar RISC, fixed 4-byte instructions |
| L1 caches | Separate instruction and data caches per core | 16 KiB instruction + 16 KiB data per core |
| L2 cache | 1 MB per core | 1 MiB per core |
| SIMD | MMX, SSE–SSE3 | MMX-style packed integer maths |
| Power | 130 W, thermal throttling | Simulated, with thermal throttling |
| RAM | DDR2 | 512 MiB |
| Byte order | Little-endian | Little-endian |

---

## 1. Registers

Each core has its own register file:

| Register | Alias | Role (convention) |
|---|---|---|
| `r0` | `zero` | Always reads 0; writes are ignored |
| `r1`–`r13` | | General purpose |
| `r14` | `sp` | Stack pointer (by convention) |
| `r15` | `lr` | Link register: `jal`/`call` put the return address here |
| `pc` | | Program counter (not directly addressable) |

All registers are 64 bits wide and start at 0 on reset.

### Control registers

Read with `csrr rd, name` and written with `csrw name, rs`.

| # | Name | Meaning |
|---|---|---|
| 0 | `status` | Bit 0 `IE`: interrupts enabled. Bit 1 `PIE`: `IE` before the current interrupt |
| 1 | `ivec` | Address of the interrupt handler |
| 2 | `epc` | Where `iret` returns to |
| 3 | `cause` | Which interrupt was taken (its bit number) |
| 4 | `ipend` | This core's pending interrupts. **Writing 1 bits clears them** (acknowledge) |
| 5 | `imask` | Which interrupts this core listens to (for `wfi` and for being interrupted) |
| 6 | `tvec` | Address of the trap handler (§4). 0: no handler, faults stop the core |
| 7 | `tval` | About the last trap: the address for access faults, the instruction word for illegal and privileged instructions |
| 8 | `scratch` | Free for the kernel, e.g. to save `sp` on entry to a trap handler |
| 9 | `kimask` | Interrupts that trap to the kernel while the core is in user mode (§4) |
| 10–21 | `mpu0_base` … `mpu3_perm` | Memory protection: four regions of `base`, `limit` (exclusive) and `perm` (bit 0 read, 1 write, 2 execute) |

`status` bits: 0 `IE` (interrupts enabled), 1 `PIE` (`IE` before the current
interrupt or trap), 2 `U` (user mode; changes only through traps and `iret`),
3 `PU` (the mode before the current trap), 4 `T` (handling a trap).

## 2. Instruction encoding

Every instruction is exactly 32 bits, stored little-endian at a 4-byte-aligned address.
The top byte is always the opcode.

```
         31      24 23    20 19    16 15    12 11                 0
R-type  | opcode   |   rd   |  rs1   |  rs2   |        zero         |
I-type  | opcode   |   rd   |  rs1   |          imm16              |
S-type  | opcode   |  rs2   |  rs1   |          imm16              |   stores
B-type  | opcode   |  rs1   |  rs2   |          imm16              |   branches
J-type  | opcode   |   rd   |               imm20                  |
U-type  | opcode   |   rd   | hw |00|          imm16              |   movz/movk
CSR     | opcode   |   rd   |  rs1   |        csr number           |   csrr / csrw
```

* `imm16` is sign-extended to 64 bits, except for `andi`, `ori` and `xori`, which
  zero-extend it, and the immediate shifts, which use only its low 6 bits.
* Branch and jump offsets count **instructions**, not bytes, measured from the address
  of the branch itself: `target = pc + offset × 4`. Branches reach ±128 KiB and `jal`
  reaches ±2 MiB.
* `hw` selects which 16-bit slice `movz`/`movk` writes (shift = `hw × 16`).

## 3. Instruction set

### System

| Opcode | Mnemonic | Effect |
|---|---|---|
| `0x00` | `halt` | Stop this core |
| `0x01` | `nop` | Do nothing |
| `0x02` | `fence` | Memory ordering barrier (a no-op while cores run in lockstep) |
| `0x03` | `cpuid rd, rs1` | `rd = cpuid(leaf = rs1)`, see §7 |
| `0x04` | `rdcyc rd` | `rd` = ticks since reset (a constant-rate clock, like x86's TSC) |
| `0x05` | `wfi` | Sleep until an interrupt in `imask` is pending (see §5) |
| `0x06` | `iret` | Return from an interrupt or trap: `pc = epc`, `IE = PIE`, mode = `PU`, `T` cleared |
| `0x07` | `csrr rd, csr` | Read a control register |
| `0x08` | `csrw csr, rs1` | Write a control register |
| `0x09` | `sys` | System call: trap to the kernel (`cause` 21, `epc` = the next instruction) |

### Arithmetic and logic, register–register (R-type)

| Opcode | Mnemonic | Effect |
|---|---|---|
| `0x10` | `add rd, rs1, rs2` | `rd = rs1 + rs2` (wrapping) |
| `0x11` | `sub` | `rd = rs1 − rs2` (wrapping) |
| `0x12` | `and` | bitwise AND |
| `0x13` | `or` | bitwise OR |
| `0x14` | `xor` | bitwise XOR |
| `0x15` | `shl` | shift left by `rs2 & 63` |
| `0x16` | `shr` | logical shift right by `rs2 & 63` |
| `0x17` | `sar` | arithmetic shift right by `rs2 & 63` |
| `0x18` | `mul` | low 64 bits of `rs1 × rs2` |
| `0x19` | `div` | signed division, rounds toward zero |
| `0x1A` | `divu` | unsigned division |
| `0x1B` | `rem` | signed remainder |
| `0x1C` | `remu` | unsigned remainder |
| `0x1D` | `slt` | `rd = (rs1 < rs2) ? 1 : 0`, signed |
| `0x1E` | `sltu` | `rd = (rs1 < rs2) ? 1 : 0`, unsigned |

Division never traps. Dividing by zero gives all ones for the quotient and the
dividend for the remainder; `i64::MIN / −1` gives `i64::MIN` with remainder 0.

### Arithmetic and logic, immediate (I-type)

| Opcode | Mnemonic | Immediate |
|---|---|---|
| `0x20` | `addi rd, rs1, imm` | signed |
| `0x22` | `andi` | zero-extended |
| `0x23` | `ori` | zero-extended |
| `0x24` | `xori` | zero-extended |
| `0x25` | `shli` | 0–63 |
| `0x26` | `shri` | 0–63 |
| `0x27` | `sari` | 0–63 |
| `0x2D` | `slti` | signed |
| `0x2E` | `sltiu` | signed, then compared unsigned |

### Building constants (U-type)

| Opcode | Mnemonic | Effect |
|---|---|---|
| `0x30` | `movz rd, imm16, shift` | `rd = imm16 << shift` (other bits zeroed) |
| `0x31` | `movk rd, imm16, shift` | replace bits `[shift+15 : shift]` of `rd` with `imm16` |

`shift` is 0, 16, 32 or 48. The assembler's `li` picks the shortest sequence.

### Memory

Loads (I-type) and stores (S-type) use `address = rs1 + sign_extend(imm16)` and must be
naturally aligned.

| Opcode | Mnemonic | Effect |
|---|---|---|
| `0x40` | `lb rd, [rs1 + imm]` | load byte, sign-extend |
| `0x41` | `lbu` | load byte, zero-extend |
| `0x42` | `lh` | load 16 bits, sign-extend |
| `0x43` | `lhu` | load 16 bits, zero-extend |
| `0x44` | `lw` | load 32 bits, sign-extend |
| `0x45` | `lwu` | load 32 bits, zero-extend |
| `0x46` | `ld` | load 64 bits |
| `0x48` | `sb rs2, [rs1 + imm]` | store low byte |
| `0x49` | `sh` | store low 16 bits |
| `0x4A` | `sw` | store low 32 bits |
| `0x4B` | `sd` | store 64 bits |
| `0x4C` | `cas rd, [rs1], rs2` | atomic compare-and-swap |

`cas` is how the two cores coordinate. In one indivisible step:

```
old = mem64[rs1]
if old == rd { mem64[rs1] = rs2 }
rd = old
```

It succeeded if the value that comes back in `rd` equals the value you expected.

### Control flow

| Opcode | Mnemonic | Effect |
|---|---|---|
| `0x50` | `beq rs1, rs2, label` | branch if equal |
| `0x51` | `bne` | branch if not equal |
| `0x52` | `blt` | branch if less than, signed |
| `0x53` | `bge` | branch if greater or equal, signed |
| `0x54` | `bltu` | branch if less than, unsigned |
| `0x55` | `bgeu` | branch if greater or equal, unsigned |
| `0x58` | `jal rd, label` | `rd = pc + 4; pc = label` |
| `0x59` | `jalr rd, rs1, imm` | `rd = pc + 4; pc = (rs1 + imm) & ~3` |

### SIMD: packed integer maths

In the spirit of MMX, these treat a 64-bit register as several smaller lanes and work
on all of them at once: 8 bytes (`.b`), 4 halfwords (`.h`) or 2 words (`.w`). All are
R-type: `padd.b rd, rs1, rs2`.

| Opcode | Mnemonic | Per lane |
|---|---|---|
| `0x60` | `padd.b` | add, wrapping |
| `0x61` | `padd.h` | add, wrapping |
| `0x62` | `padd.w` | add, wrapping |
| `0x63` | `psub.b` | subtract, wrapping |
| `0x64` | `psub.h` | subtract, wrapping |
| `0x65` | `psub.w` | subtract, wrapping |
| `0x66` | `paddus.b` | add, saturating at 255 (handy for brightening pixels) |
| `0x67` | `psubus.b` | subtract, saturating at 0 |
| `0x68` | `pmul.h` | multiply, low 16 bits |
| `0x69` | `pcmpeq.b` | `0xFF` where equal, else `0x00` |

Any opcode not listed raises an illegal-instruction fault.

## 4. Faults, traps and user mode

### Faults

* **Illegal instruction**: an unknown opcode.
* **Misaligned access**: a load, store or instruction fetch at an unaligned address.
* **Bus error**: an access to an address with nothing mapped there.
* **Protection fault**: user code touched memory outside its regions.
* **Privileged instruction**: user code ran a kernel-only instruction.

With no trap handler (`tvec` = 0, as at reset), a fault stops the core in the
`Faulted` state and the debugger shows why. With one, it **traps**.

### Traps

A trap is how the chip hands control to the kernel. Faults, `sys`, and (in user
mode) interrupts in `kimask` all trap:

1. `epc` = the instruction that faulted (for `sys`, the one after it; for an
   interrupt, the one about to run, or the `wfi` the core was sleeping in).
2. `cause` = the reason, `tval` = the address or instruction word.
3. `PIE` = `IE`, `PU` = `U`; then `IE`, `U` are cleared and `T` is set.
4. `pc` = `tvec`.

| `cause` | Reason |
|---|---|
| 0, 1 | Interrupt (VBLANK, TIMER) from `kimask`, in user mode |
| 16 | Illegal instruction |
| 17 | Misaligned access |
| 18 | Bus error |
| 19 | Protection fault |
| 20 | Privileged instruction (`halt`'s word is 0, so a kernel can treat it as "finished") |
| 21 | `sys` |

`iret` returns from a trap. A fault *inside* a trap handler (`T` set) can't be
handled, so it stops the core.

### User mode

A kernel starts a program in user mode by setting `epc` to its entry point and
`PU` in `status`, then running `iret`. In user mode:

* Every fetch, load and store must fall entirely inside a protection region with
  the right permission (read, write or execute). Device registers count: a
  program can only reach the devices its regions cover.
* `halt`, `iret`, and `csrr`/`csrw` of anything but `imask` and `ipend` are
  privileged.
* Interrupts in `kimask` trap to the kernel even though user code can't enable
  interrupts, so the kernel always gets the core back (MaiaOS uses the timer to
  watch for Esc). If the core was asleep in `wfi`, `epc` points at the `wfi`, so
  after `iret` the program goes back to sleep and never notices.

The blitter and sprites read RAM for their pictures wherever they're told, so a
program could *read* memory through them, but they only ever *write* to the
framebuffer. A kernel should keep `FB_BASE` out of a program's regions, as MaiaOS
does, so it can't be pointed at other memory.

## 5. Interrupts

Devices raise interrupts by setting bits in every core's `ipend`:

| Bit | Mask | Source |
|---|---|---|
| 0 | `1` | **VBLANK**: the video chip finished a frame (60 Hz) |
| 1 | `2` | **TIMER**: the programmable timer fired |

* **Waiting:** `wfi` puts the core to sleep until `ipend & imask` is non-zero. This
  works whether or not interrupts are enabled, so a game can simply loop on
  `wfi` → acknowledge → do one frame's work.
* **Taking an interrupt:** before each instruction, if `status.IE` is set and
  `ipend & imask` is non-zero, the core saves `pc` in `epc`, records the lowest
  pending bit number in `cause`, copies `IE` into `PIE`, clears `IE`, and jumps to
  `ivec`.
* **Returning:** `iret` jumps back to `epc` and restores `IE` from `PIE`.
* **Acknowledging:** pending bits stay set until software clears them by writing
  1s to `ipend` (`csrw ipend, rX`). A handler that forgets will be re-entered
  straight away.

## 6. Memory map

| Address range | Device |
|---|---|
| `0x0000_0000` – `0x1FFF_FFFF` | RAM, 512 MiB |
| `0xF000_0000` – `0xF000_0FFF` | System registers |
| `0xF000_1000` – `0xF000_1FFF` | Video chip (§10) |
| `0xF000_2000` – `0xF000_2FFF` | Sound chip (§11) |
| `0xF000_3000` – `0xF000_3FFF` | Input (§12) |
| `0xF000_4000` – `0xF000_4FFF` | Thermal sensor (§13) |
| `0xF000_5000` – `0xF000_5FFF` | Disk (§14) |

Programs are loaded at **`0x0000_1000`**, which is also core 0's reset address.
Device registers are 64-bit and are never cached.

### System registers

| Address | Name | Access | Behaviour |
|---|---|---|---|
| `0xF000_0000` | `CONSOLE_OUT` | write | The low byte is printed to the host's console |
| `0xF000_0008` | `CORE1_START` | write | (Re)starts core 1 at the value written, in kernel mode with `status`, `imask` and `kimask` cleared, whatever it was doing |
| `0xF000_0010` | `TIMER_INTERVAL` | read/write | Fire TIMER every N ticks (0 = off). Writing restarts the count |
| `0xF000_0018` | `RTC_SECONDS` | read | Real-time clock: local time in seconds since 1 January 1970. It counts chip time, starting from the host's clock at power-on |

## 7. CPUID

| Leaf (`rs1`) | Result |
|---|---|
| 0 | Vendor string `"PULSAR D"`, packed little-endian (8 ASCII bytes) |
| 1 | Model number `0x0505` |
| 2 | ID of the core running the instruction (0 or 1) |
| 3 | Number of cores (2) |
| 4 | Nominal clock speed in Hz (100 000 000) |
| other | 0 |

## 8. Dual-core operation

* On reset, core 0 starts at `0x1000` and core 1 is **parked**.
* Writing an address to `CORE1_START` wakes core 1 there. Real multi-core PCs use a
  similar trick: one "bootstrap" core starts first and then wakes the others.
* The cores run in **lockstep**: each tick, core 0 advances, then core 1. Every run is
  repeatable, which makes debugging much easier.

## 9. Timing, caches and the bus

The machine advances in **ticks** of the 100 MHz clock. A simple instruction takes one
tick; slower work makes the core stall before its next instruction:

| Cause | Extra ticks |
|---|---|
| `mul`, `pmul.h` | 2 |
| `div`, `divu`, `rem`, `remu` | 19 |
| Taken branch, jump or `iret` (refilling the pipeline) | 1 |
| L1 miss that hits L2 | 4 |
| L2 miss: a cache line from RAM | 12, plus any wait for the bus |
| Device register access | 4 |
| Entering an interrupt handler | 2 |

**Caches.** Each core has its own caches. They're set-associative with 64-byte lines
and least-recently-used replacement:

| Cache | Size | Ways |
|---|---|---|
| L1 instruction | 16 KiB | 4 |
| L1 data | 16 KiB | 8 |
| L2 (unified) | 1 MiB | 8 |

The simulator tracks tags only, since data always lives in RAM. So caches change
*timing*, never results, and there are no coherence problems between the cores.

**The front-side bus.** Every cache-line transfer to or from RAM occupies the shared
bus for 4 ticks. If the other core or the blitter is using it, the request waits. The
debugger reports how often that happened.

**Sleeping.** When neither core is running (all waiting, parked or halted), nothing
can change until the next VBLANK or timer event, so the emulator skips straight to it.

## 10. Video chip

* **Screen:** 640 × 360 pixels, 8 bits each. A pixel is an index into a 256-colour
  palette. 360 lines scale exactly 3× to 1080p.
* **Framebuffer:** ordinary RAM at `FB_BASE` (default `0x0100_0000`, 16 MiB), one byte
  per pixel, rows top to bottom, 640 bytes per row.
* **Default palette:** 0–15 are the classic VGA colours, 16–231 a 6×6×6 colour cube,
  232–255 a grey ramp. Every entry can be changed.
* **VBLANK:** a frame completes every 1 666 666 ticks (60 Hz). `FRAME` counts up and
  the VBLANK interrupt is raised.

| Offset | Register | Access | Meaning |
|---|---|---|---|
| `0x000` | `FB_BASE` | r/w | RAM address of the framebuffer |
| `0x008` | `FRAME` | r | Frames completed |
| `0x010` | `WIDTH` | r | 640 |
| `0x018` | `HEIGHT` | r | 360 |
| `0x040` | `BLT_X` | w | Blitter destination x (signed: may be off-screen) |
| `0x048` | `BLT_Y` | w | Blitter destination y (signed) |
| `0x050` | `BLT_W` | w | Width |
| `0x058` | `BLT_H` | w | Height |
| `0x060` | `BLT_COLOR` | w | Fill colour (palette index) |
| `0x068` | `BLT_SRC` | w | Source pixels in RAM, for copies |
| `0x070` | `BLT_STRIDE` | w | Bytes per source row, for copies |
| `0x078` | `BLT_CMD` | w | Run a command: 1 fill, 2 copy (colour 0 transparent), 3 copy opaque, 4 text |
| `0x080` | `SPR_TABLE` | r/w | RAM address of the sprite table |
| `0x088` | `SPR_COUNT` | r/w | Number of sprite table entries to draw (0–256) |
| `0x090` | `SPR_SHEET` | r/w | RAM address of the sprite sheet |
| `0x0A0` | `CLIP_X0` | r/w | Clip rectangle, left (inclusive) |
| `0x0A8` | `CLIP_Y0` | r/w | Clip rectangle, top (inclusive) |
| `0x0B0` | `CLIP_X1` | r/w | Clip rectangle, right (exclusive) |
| `0x0B8` | `CLIP_Y1` | r/w | Clip rectangle, bottom (exclusive) |
| `0x400`–`0x7FF` | `PALETTE` | r/w | 256 entries of 32-bit `0x00RRGGBB` |

**The blitter** runs a whole rectangle operation as soon as `BLT_CMD` is written,
clipped to the clip rectangle (normally the whole screen). Its writes occupy the
front-side bus (8 bytes per tick), so a big blit briefly slows the cores' RAM accesses.
A window manager sets the clip rectangle to a window before letting an app draw in it.

**Text** (command 4) draws the zero-terminated string at `BLT_SRC` with the chip's
built-in 3×5 font ROM, in colour `BLT_COLOR`, starting at (`BLT_X`, `BLT_Y`). Each font
dot is `BLT_W` pixels square (1–16), characters advance 4 dots and a newline moves down
6 dots. The font covers ASCII 32–95; lower case is drawn as upper case. At most 1024
characters are drawn per command.

### Sprites

Sprites are drawn on top of the framebuffer as the picture goes out, without changing
it, so a game can draw its background once and simply move sprites around.

* **Sprite sheet:** 16×16 tiles of 8-bit pixels, 256 bytes each, back to back from
  `SPR_SHEET`. Pixel value 0 is transparent.
* **Sprite table:** `SPR_COUNT` entries of 8 bytes from `SPR_TABLE`. Later entries are
  drawn on top of earlier ones.

| Bytes | Field |
|---|---|
| 0–1 | x, signed (may be partly off-screen) |
| 2–3 | y, signed |
| 4–5 | Tile number |
| 6 | Flags: bit 0 visible, bit 1 flip horizontally, bit 2 flip vertically, bit 3 double size (32×32) |
| 7 | Palette offset, added to every non-transparent pixel (for recolouring and hit flashes) |

Big objects are built from several sprites: the shooter's Varek heavy is four doubled
tiles, and its right half is its left half flipped.

## 11. Sound chip

Four voices, mixed to mono at 48 kHz. Voice `n`'s registers start at
`0xF000_2000 + n × 0x20`:

| Offset | Register | Meaning |
|---|---|---|
| `+0x00` | `FREQ` | Pitch in Hz (up to 20 000) |
| `+0x08` | `VOLUME` | 0 (silent) to 255 |
| `+0x10` | `WAVE` | 0 square, 1 triangle, 2 sawtooth, 3 noise |
| `+0x18` | `DURATION` | Writing starts the note; it lasts this many ms (0 = until volume is set to 0) |

## 12. Input

| Address | Meaning |
|---|---|
| `0xF000_3000` | Player 1's buttons |
| `0xF000_3008` | Player 2's buttons |

| Bit | Button |
|---|---|
| 0 | Up |
| 1 | Down |
| 2 | Left |
| 3 | Right |
| 4 | A |
| 5 | B |
| 6 | Start |
| 7 | Select |

### Mouse and keyboard

| Address | Meaning |
|---|---|
| `0xF000_3010` | Mouse x, in screen pixels (0–639) |
| `0xF000_3018` | Mouse y (0–359) |
| `0xF000_3020` | Mouse buttons: bit 0 left, bit 1 right |
| `0xF000_3028` | Keyboard: reading pops the next typed key (0 if none) |
| `0xF000_3030` | Keyboard: keys waiting (up to 64) |

Typed keys are ASCII, with `8` backspace, `9` tab, `10` enter and `27` escape, plus
`0x81`–`0x84` up, down, left, right, `0x85` delete, `0x86` home and `0x87` end. The
gamepads and the keyboard work side by side: the same key press can be a gamepad
button and a typed key.

The console hides the host's mouse pointer once a program reads the mouse (the
program then draws its own, usually as a sprite), and stops treating Esc as "quit"
once a program reads the keyboard.

## 13. Thermal model

The package is modelled as one lump with heat capacity *C* = 5.5 J/°C and thermal
resistance *R* = 0.55 °C/W to 35 °C air (Newton's law of cooling, solved exactly each
step):

```
C · dT/dt = P − (T − 35 °C) / R
P = 12 W (bus and caches) + 8 W per idle core + 55 W per busy core
```

Both cores flat out draw 122 W and would settle at about 102 °C. At **95 °C** the chip
**throttles**: like the Pentium D's clock modulation, the cores only run on every
other tick until it cools to **88 °C**. A single busy core settles around 76 °C, and
idle cores around 50 °C.

| Address | Meaning |
|---|---|
| `0xF000_4000` | Temperature in hundredths of a °C |
| `0xF000_4008` | 1 while throttling |

### Coolers and overclocking

The machine can be built with a different cooler and clock speed (`Config` in
`pulsar-core`, or `maia --cooler aio --clock 150`):

| Cooler | Thermal resistance | Heat capacity |
|---|---|---|
| Stock heatsink | 0.55 °C/W | 5.5 J/°C |
| AIO liquid cooler | 0.20 °C/W | 40 J/°C |

Overclocking raises the clock above 100 MHz (frames stay at 60 Hz, so the chip gets
more ticks per frame). Real chips need more voltage to go faster, so a busy core's
power grows faster than the clock: `55 W × (f / 100 MHz)^1.5`. With both cores flat out:

| | Stock | AIO |
|---|---|---|
| 100 MHz | ~102 °C: throttles | ~59 °C |
| 150 MHz | throttles hard | ~78 °C |
| 200 MHz | throttles hard | ~100 °C: throttles |

`cpuid` leaf 4 reports the actual clock speed.

## 14. Disk

A 4 MiB disk of 512-byte sectors (the console keeps it in a file, `maia-disk.img`
by default). Transfers are DMA: the disk copies whole sectors to or from RAM in one
command, using the front-side bus as it goes.

| Offset | Register | Meaning |
|---|---|---|
| `+0x00` | `SECTOR` | First sector of the transfer |
| `+0x08` | `ADDR` | RAM address |
| `+0x10` | `COUNT` | Number of sectors |
| `+0x18` | `CMD` | Writing runs a command: 1 read (disk → RAM), 2 write (RAM → disk) |
| `+0x20` | `STATUS` | 0 if the last command worked, 1 if it was out of range |
| `+0x28` | `SIZE` | Size of the disk in sectors |

MaiaOS formats the disk with its own little file system, MaiaFS (see `maiaos/`).

## 15. Roadmap

Done:

* Instruction set, dual-core lockstep machine, assembler, debugger
* Caches, timing model, front-side bus contention
* Interrupts, `wfi`, timer
* Thermal model with throttling
* SIMD (packed integer)
* Video chip with blitter and sprites, sound chip, input
* Cooler choice (stock or AIO) and overclocking
* The Maia console, Pong, and *Aethori: The Varek Assault*
* Mouse, keyboard, real-time clock, disk, blitter text and clipping
* Pleione, a compiled language, and MaiaOS, a desktop written in it
* User mode, memory protection, traps and system calls; MaiaOS 2 runs Pong and
  Aethori as protected programs

Ideas for later:

* A graphical debugger showing registers, caches and bus traffic live
* Tilemaps for scrolling backgrounds
* A threaded dual-core mode (faster, but no longer step-for-step repeatable)
* More games
* Virtual memory (page tables), so programs needn't be assembled for a fixed address
