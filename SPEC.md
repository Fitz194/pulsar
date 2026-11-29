# Pulsar D — architecture specification

> A 1:32 scale model of a dual-core 2005 desktop processor, built in software.

Pulsar D is inspired by the Intel Pentium D (Smithfield, May 2005): two cores on one
package, each with its own L2 cache, talking to each other and to memory over a shared
front-side bus. It keeps that layout and personality, but swaps x86's variable-length
instructions for a clean RISC instruction set that is pleasant to decode, assemble and
learn from.

| | Pentium D 840 (2005) | Pulsar D |
|---|---|---|
| Cores | 2 | 2, sharing a front-side bus |
| Clock | 3.2 GHz | 100 MHz per core (1:32 scale) |
| Registers | 16 × 64-bit general purpose | 16 × 64-bit general purpose |
| Instruction set | x86-64, variable length | Pulsar RISC, fixed 4-byte instructions |
| L2 cache | 1 MB per core | 1 MB per core, simulated (planned) |
| Vector maths | SSE3 | Small SIMD unit (planned) |
| RAM | DDR2 | 512 MiB |
| Byte order | Little-endian | Little-endian |

Status markers: **[done]** implemented, **[planned]** reserved in the spec but not built yet.

---

## 1. Registers [done]

Each core has its own register file:

| Register | Alias | Role (convention) |
|---|---|---|
| `r0` | `zero` | Always reads 0; writes are ignored |
| `r1`–`r13` | | General purpose |
| `r14` | `sp` | Stack pointer (by convention) |
| `r15` | `lr` | Link register: `jal`/`call` put the return address here |
| `pc` | | Program counter (not directly addressable) |

All registers are 64 bits wide. Every register starts at 0 on reset.

## 2. Instruction encoding [done]

Every instruction is exactly 32 bits, stored little-endian, and must sit at a
4-byte-aligned address. The top byte is always the opcode.

```
         31      24 23    20 19    16 15    12 11                 0
R-type  | opcode   |   rd   |  rs1   |  rs2   |        zero         |
I-type  | opcode   |   rd   |  rs1   |          imm16              |
S-type  | opcode   |  rs2   |  rs1   |          imm16              |   stores
B-type  | opcode   |  rs1   |  rs2   |          imm16              |   branches
J-type  | opcode   |   rd   |               imm20                  |
U-type  | opcode   |   rd   | hw |00|          imm16              |   movz/movk
```

* `imm16` is sign-extended to 64 bits, except for `andi`, `ori` and `xori`, which
  zero-extend it, and the immediate shifts, which use only its low 6 bits.
* Branch and jump offsets count **instructions**, not bytes, measured from the address
  of the branch itself: `target = pc + offset × 4`. That gives branches a reach of
  ±128 KiB and `jal` a reach of ±2 MiB.
* `hw` selects which 16-bit slice of the register `movz`/`movk` writes
  (shift = `hw × 16`).

## 3. Instruction set [done]

### System

| Opcode | Mnemonic | Operands | Effect |
|---|---|---|---|
| `0x00` | `halt` | | Stop this core |
| `0x01` | `nop` | | Do nothing |
| `0x02` | `fence` | | Memory ordering barrier (a no-op while cores run in lockstep) |
| `0x03` | `cpuid` | `rd, rs1` | `rd = cpuid(leaf = rs1)`, see §6 |
| `0x04` | `rdcyc` | `rd` | `rd` = this core's cycle counter |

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

`shift` is 0, 16, 32 or 48. Any 64-bit constant takes at most four instructions;
the assembler's `li` pseudo-instruction picks the shortest sequence for you.

### Memory

Loads (I-type) and stores (S-type) use `address = rs1 + sign_extend(imm16)` and
must be naturally aligned (a `ld` address must be a multiple of 8, and so on).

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
| `0x4C` | `cas rd, [rs1], rs2` | atomic compare-and-swap, see below |

`cas` is how the two cores coordinate. In one indivisible step it does:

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

Any opcode not listed here raises an illegal-instruction fault.

## 4. Faults [done]

A core that hits a fault stops in the `Faulted` state, and the debugger shows why:

* **Illegal instruction**: an unknown opcode.
* **Misaligned access**: a load, store or instruction fetch at an unaligned address.
* **Bus error**: an access to an address with nothing mapped there.

Interrupts and fault handlers are **[planned]**.

## 5. Memory map [done for RAM and system registers]

| Address range | Device |
|---|---|
| `0x0000_0000` – `0x1FFF_FFFF` | RAM, 512 MiB |
| `0xF000_0000` – `0xF000_0FFF` | System registers |
| `0xF000_1000` – `0xF000_1FFF` | Video chip **[planned]** |
| `0xF000_2000` – `0xF000_2FFF` | Sound chip **[planned]** |
| `0xF000_3000` – `0xF000_3FFF` | Input **[planned]** |
| `0xF000_4000` – `0xF000_4FFF` | Thermal sensor **[planned]** |

Programs are loaded at **`0x0000_1000`**, which is also core 0's reset address.

### System registers

| Address | Name | Access | Behaviour |
|---|---|---|---|
| `0xF000_0000` | `CONSOLE_OUT` | write | The low byte is printed to the host's console |
| `0xF000_0008` | `CORE1_START` | write | Wakes core 1 with `pc` set to the value written |

Reads from system registers return 0.

## 6. CPUID [done]

| Leaf (`rs1`) | Result |
|---|---|
| 0 | Vendor string `"PULSAR D"`, packed little-endian (8 ASCII bytes) |
| 1 | Model number `0x0505` |
| 2 | ID of the core running the instruction (0 or 1) |
| 3 | Number of cores (2) |
| 4 | Nominal clock speed in Hz (100 000 000) |
| other | 0 |

## 7. Dual-core operation [done]

* On reset, core 0 starts running at `0x1000` and core 1 is **parked** (asleep).
* Writing an address to `CORE1_START` wakes core 1 at that address. Real multi-core
  PCs use a similar trick: one "bootstrap" core starts first and then wakes the others.
* The emulator currently steps the cores in **lockstep**: core 0 runs one instruction,
  then core 1 runs one, and so on. That makes every run repeatable, which is what you
  want while debugging. A threaded mode is **[planned]**.
* The machine stops when no core is still running.

## 8. Timing [done, simple model]

Every instruction currently takes 1 cycle. At the nominal 100 MHz that's 100 million
instructions per second per core. Planned refinements: multi-cycle `mul`/`div`,
cache-miss penalties, and front-side-bus contention between the two cores.

## 9. Roadmap

1. **[done]** Core ISA, dual-core lockstep machine, assembler, command-line debugger.
2. **[planned]** Cache simulator: private L1 and 1 MB L2 per core, hit/miss statistics.
3. **[planned]** Video chip: 640×360 framebuffer plus a blitter, scaled 3× to 1080p.
4. **[planned]** Input and sound chips.
5. **[planned]** Graphical debugger: registers, memory, caches and bus traffic, live.
6. **[planned]** Thermal model that throttles the clock when both cores run flat out.
7. **[planned]** First games: Pong, then something bigger.
8. **[planned]** SIMD unit, interrupts, threaded dual-core mode.
