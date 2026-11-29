//! A single Pulsar D core: registers, control registers, caches, interrupts
//! and the fetch–decode–execute loop.
//!
//! ## Timing
//!
//! The machine advances in **ticks** (one tick = one clock cycle at 100 MHz).
//! A simple instruction takes one tick. Slower work makes the core *stall*
//! for extra ticks before it starts the next instruction:
//!
//! | Cause | Extra ticks |
//! |---|---|
//! | `mul`, `pmul.h` | 2 |
//! | `div`, `divu`, `rem`, `remu` | 19 |
//! | Taken branch or jump (pipeline refill) | 1 |
//! | L1 miss that hits L2 | 4 |
//! | L2 miss (RAM over the shared bus) | 12, plus any wait for the bus |
//! | Device register access | 4 |
//! | Entering an interrupt handler | 2 |

use std::fmt;

use crate::bus::{Bus, BusError};
use crate::cache::{CoreCaches, Level, L2_HIT_CYCLES, MMIO_CYCLES};
use crate::isa::{csr, decode, Instr, Opcode};
use crate::{MODEL_NUMBER, NUM_CORES};

/// Extra ticks for a multiply.
pub const MUL_CYCLES: u32 = 2;
/// Extra ticks for a divide or remainder.
pub const DIV_CYCLES: u32 = 19;
/// Extra ticks for a taken branch or jump.
pub const BRANCH_CYCLES: u32 = 1;
/// Extra ticks to enter an interrupt handler.
pub const IRQ_ENTRY_CYCLES: u32 = 2;

/// `status` bit: interrupts enabled.
pub const STATUS_IE: u64 = 1 << 0;
/// `status` bit: interrupts were enabled before the current interrupt.
pub const STATUS_PIE: u64 = 1 << 1;

/// Why a core stopped unexpectedly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The word at `pc` is not a valid instruction.
    IllegalInstruction { pc: u64, word: u32 },
    /// A load, store or fetch at an address that isn't naturally aligned.
    Misaligned { pc: u64, addr: u64 },
    /// An access to an address with nothing mapped there.
    Bus { pc: u64, addr: u64 },
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::IllegalInstruction { pc, word } => {
                write!(f, "illegal instruction {word:#010x} at {pc:#x}")
            }
            Fault::Misaligned { pc, addr } => {
                write!(f, "misaligned access to {addr:#x} at {pc:#x}")
            }
            Fault::Bus { pc, addr } => write!(f, "bus error: nothing at {addr:#x} (pc {pc:#x})"),
        }
    }
}

/// What a core is currently doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreState {
    /// Executing instructions.
    Running,
    /// Asleep in `wfi` until an interrupt it listens for (`imask`) is pending.
    Waiting,
    /// Asleep until woken through `CORE1_START` (core 1 at reset).
    Parked,
    /// Stopped by a `halt` instruction.
    Halted,
    /// Stopped by a fault.
    Faulted(Fault),
}

impl fmt::Display for CoreState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreState::Running => f.write_str("running"),
            CoreState::Waiting => f.write_str("waiting"),
            CoreState::Parked => f.write_str("parked"),
            CoreState::Halted => f.write_str("halted"),
            CoreState::Faulted(fault) => write!(f, "faulted: {fault}"),
        }
    }
}

/// One core of the Pulsar D.
#[derive(Clone, Debug)]
pub struct Cpu {
    /// Which core this is (0 or 1); reported by `cpuid` leaf 2.
    pub id: u8,
    regs: [u64; 16],
    pub pc: u64,
    pub state: CoreState,
    /// Ticks this core spent awake (running or stalled).
    pub cycles: u64,
    /// Instructions completed on this core.
    pub retired: u64,
    /// Ticks left before the next instruction can start.
    pub stall: u32,
    /// Ticks spent stalled, for statistics.
    pub stall_cycles: u64,
    /// Interrupts taken so far.
    pub interrupts: u64,
    /// This core's private L1 and L2 caches.
    pub caches: CoreCaches,
    pub status: u64,
    pub ivec: u64,
    pub epc: u64,
    pub cause: u64,
    pub imask: u64,
}

fn lanes(a: u64, b: u64, bits: u32, f: impl Fn(u64, u64) -> u64) -> u64 {
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    let mut out = 0;
    for lane in 0..64 / bits {
        let shift = lane * bits;
        let r = f((a >> shift) & mask, (b >> shift) & mask) & mask;
        out |= r << shift;
    }
    out
}

impl Cpu {
    /// A core in its reset state: all registers zero, `pc` at `reset_pc`.
    pub fn new(id: u8, reset_pc: u64, state: CoreState) -> Self {
        Cpu {
            id,
            regs: [0; 16],
            pc: reset_pc,
            state,
            cycles: 0,
            retired: 0,
            stall: 0,
            stall_cycles: 0,
            interrupts: 0,
            caches: CoreCaches::new(),
            status: 0,
            ivec: 0,
            epc: 0,
            cause: 0,
            imask: 0,
        }
    }

    /// Reads a register. `r0` always reads as zero.
    pub fn reg(&self, r: u8) -> u64 {
        if r == 0 {
            0
        } else {
            self.regs[r as usize]
        }
    }

    /// Writes a register. Writes to `r0` are ignored.
    pub fn set_reg(&mut self, r: u8, value: u64) {
        if r != 0 {
            self.regs[r as usize] = value;
        }
    }

    /// All 16 registers (with `r0` as zero), for debuggers.
    pub fn regs(&self) -> [u64; 16] {
        let mut r = self.regs;
        r[0] = 0;
        r
    }

    /// Wakes a parked core at `pc`.
    pub fn wake(&mut self, pc: u64) {
        self.pc = pc;
        self.state = CoreState::Running;
    }

    /// True if the core is doing work this tick (running or stalled).
    pub fn is_busy(&self) -> bool {
        self.state == CoreState::Running
    }

    fn cpuid(&self, leaf: u64, clock_hz: u64) -> u64 {
        match leaf {
            0 => u64::from_le_bytes(*b"PULSAR D"),
            1 => MODEL_NUMBER,
            2 => self.id as u64,
            3 => NUM_CORES as u64,
            4 => clock_hz,
            _ => 0,
        }
    }

    fn read_csr(&self, n: i64, bus: &Bus) -> u64 {
        match n as u16 {
            csr::STATUS => self.status,
            csr::IVEC => self.ivec,
            csr::EPC => self.epc,
            csr::CAUSE => self.cause,
            csr::IPEND => bus.pending[self.id as usize],
            csr::IMASK => self.imask,
            _ => 0,
        }
    }

    fn write_csr(&mut self, n: i64, value: u64, bus: &mut Bus) {
        match n as u16 {
            csr::STATUS => self.status = value & (STATUS_IE | STATUS_PIE),
            csr::IVEC => self.ivec = value & !3,
            csr::EPC => self.epc = value & !3,
            csr::CAUSE => self.cause = value,
            // Writing 1 bits acknowledges (clears) those interrupts.
            csr::IPEND => bus.pending[self.id as usize] &= !value,
            csr::IMASK => self.imask = value,
            _ => {}
        }
    }

    /// Advances this core by one tick.
    #[inline]
    pub fn step(&mut self, bus: &mut Bus) {
        match self.state {
            CoreState::Running => {}
            // Wake from `wfi` once an interrupt we listen for is pending.
            CoreState::Waiting if bus.pending[self.id as usize] & self.imask != 0 => {
                self.state = CoreState::Running;
            }
            _ => return,
        }
        self.cycles += 1;
        if self.stall > 0 {
            self.stall -= 1;
            self.stall_cycles += 1;
            return;
        }

        let ready = bus.pending[self.id as usize] & self.imask;
        if self.status & STATUS_IE != 0 && ready != 0 {
            self.enter_interrupt(ready.trailing_zeros() as u64);
            return;
        }

        match self.execute(bus) {
            Ok(extra) => self.stall = extra,
            Err(fault) => self.state = CoreState::Faulted(fault),
        }
    }

    fn enter_interrupt(&mut self, cause: u64) {
        self.epc = self.pc;
        self.cause = cause;
        let ie = self.status & STATUS_IE;
        self.status = ie << 1; // PIE = IE, IE = 0
        self.pc = self.ivec;
        self.interrupts += 1;
        self.stall = IRQ_ENTRY_CYCLES;
    }

    /// Extra ticks for a data access to `addr`.
    fn data_cost(&mut self, bus: &mut Bus, addr: u64) -> u32 {
        if !bus.is_ram(addr) {
            return MMIO_CYCLES;
        }
        match self.caches.data(addr) {
            Level::L1 => 0,
            Level::L2 => L2_HIT_CYCLES,
            Level::Ram => bus.ram_transfer(),
        }
    }

    /// Runs one instruction; returns how many extra ticks it needs.
    fn execute(&mut self, bus: &mut Bus) -> Result<u32, Fault> {
        let pc = self.pc;
        if !pc.is_multiple_of(4) {
            return Err(Fault::Misaligned { pc, addr: pc });
        }
        let bus_fault = |e: BusError| Fault::Bus { pc, addr: e.addr };
        let word = bus.fetch(pc).map_err(bus_fault)?;
        let mut extra = match self.caches.fetch(pc) {
            Level::L1 => 0,
            Level::L2 => L2_HIT_CYCLES,
            Level::Ram => bus.ram_transfer(),
        };
        let i: Instr = decode(word).ok_or(Fault::IllegalInstruction { pc, word })?;

        let mut next_pc = pc.wrapping_add(4);
        let a = self.reg(i.rs1);
        let b = self.reg(i.rs2);
        let imm = i.imm as u64;

        use Opcode::*;
        match i.op {
            Halt => self.state = CoreState::Halted,
            Nop | Fence => {}
            Cpuid => self.set_reg(i.rd, self.cpuid(a, bus.clock_hz)),
            Rdcyc => self.set_reg(i.rd, bus.now),
            Wfi => {
                if bus.pending[self.id as usize] & self.imask == 0 {
                    self.state = CoreState::Waiting;
                }
            }
            Iret => {
                self.status = (self.status & STATUS_PIE) >> 1 | (self.status & STATUS_PIE);
                next_pc = self.epc;
                extra += BRANCH_CYCLES;
            }
            Csrr => self.set_reg(i.rd, self.read_csr(i.imm, bus)),
            Csrw => self.write_csr(i.imm, a, bus),

            Add => self.set_reg(i.rd, a.wrapping_add(b)),
            Sub => self.set_reg(i.rd, a.wrapping_sub(b)),
            And => self.set_reg(i.rd, a & b),
            Or => self.set_reg(i.rd, a | b),
            Xor => self.set_reg(i.rd, a ^ b),
            Shl => self.set_reg(i.rd, a << (b & 63)),
            Shr => self.set_reg(i.rd, a >> (b & 63)),
            Sar => self.set_reg(i.rd, ((a as i64) >> (b & 63)) as u64),
            Mul => {
                self.set_reg(i.rd, a.wrapping_mul(b));
                extra += MUL_CYCLES;
            }
            Div | Divu | Rem | Remu => {
                let v = match i.op {
                    Div => div_signed(a, b),
                    Divu => a.checked_div(b).unwrap_or(u64::MAX),
                    Rem => rem_signed(a, b),
                    _ => a.checked_rem(b).unwrap_or(a),
                };
                self.set_reg(i.rd, v);
                extra += DIV_CYCLES;
            }
            Slt => self.set_reg(i.rd, ((a as i64) < (b as i64)) as u64),
            Sltu => self.set_reg(i.rd, (a < b) as u64),

            Addi => self.set_reg(i.rd, a.wrapping_add(imm)),
            Andi => self.set_reg(i.rd, a & imm),
            Ori => self.set_reg(i.rd, a | imm),
            Xori => self.set_reg(i.rd, a ^ imm),
            Shli => self.set_reg(i.rd, a << imm),
            Shri => self.set_reg(i.rd, a >> imm),
            Sari => self.set_reg(i.rd, ((a as i64) >> imm) as u64),
            Slti => self.set_reg(i.rd, ((a as i64) < i.imm) as u64),
            Sltiu => self.set_reg(i.rd, (a < imm) as u64),

            Movz => self.set_reg(i.rd, imm << i.shift),
            Movk => {
                let mask = 0xFFFFu64 << i.shift;
                let old = self.reg(i.rd);
                self.set_reg(i.rd, (old & !mask) | (imm << i.shift));
            }

            Lb | Lbu | Lh | Lhu | Lw | Lwu | Ld => {
                let size = i.op.access_size().unwrap_or(8);
                let addr = a.wrapping_add(imm);
                check_aligned(pc, addr, size)?;
                let raw = bus.read(addr, size).map_err(bus_fault)?;
                extra += self.data_cost(bus, addr);
                let value = match i.op {
                    Lb => raw as u8 as i8 as i64 as u64,
                    Lh => raw as u16 as i16 as i64 as u64,
                    Lw => raw as u32 as i32 as i64 as u64,
                    _ => raw,
                };
                self.set_reg(i.rd, value);
            }
            Sb | Sh | Sw | Sd => {
                let size = i.op.access_size().unwrap_or(8);
                let addr = a.wrapping_add(imm);
                check_aligned(pc, addr, size)?;
                bus.write(addr, size, b).map_err(bus_fault)?;
                extra += self.data_cost(bus, addr);
            }
            Cas => {
                // Lockstep execution makes this read–compare–write indivisible:
                // the other core can't run between these steps.
                check_aligned(pc, a, 8)?;
                let old = bus.read(a, 8).map_err(bus_fault)?;
                if old == self.reg(i.rd) {
                    bus.write(a, 8, b).map_err(bus_fault)?;
                }
                extra += self.data_cost(bus, a);
                self.set_reg(i.rd, old);
            }

            Beq | Bne | Blt | Bge | Bltu | Bgeu => {
                let taken = match i.op {
                    Beq => a == b,
                    Bne => a != b,
                    Blt => (a as i64) < (b as i64),
                    Bge => (a as i64) >= (b as i64),
                    Bltu => a < b,
                    _ => a >= b,
                };
                if taken {
                    next_pc = pc.wrapping_add((i.imm * 4) as u64);
                    extra += BRANCH_CYCLES;
                }
            }
            Jal => {
                self.set_reg(i.rd, pc.wrapping_add(4));
                next_pc = pc.wrapping_add((i.imm * 4) as u64);
                extra += BRANCH_CYCLES;
            }
            Jalr => {
                let target = a.wrapping_add(imm) & !3;
                self.set_reg(i.rd, pc.wrapping_add(4));
                next_pc = target;
                extra += BRANCH_CYCLES;
            }

            PaddB => self.set_reg(i.rd, lanes(a, b, 8, u64::wrapping_add)),
            PaddH => self.set_reg(i.rd, lanes(a, b, 16, u64::wrapping_add)),
            PaddW => self.set_reg(i.rd, lanes(a, b, 32, u64::wrapping_add)),
            PsubB => self.set_reg(i.rd, lanes(a, b, 8, u64::wrapping_sub)),
            PsubH => self.set_reg(i.rd, lanes(a, b, 16, u64::wrapping_sub)),
            PsubW => self.set_reg(i.rd, lanes(a, b, 32, u64::wrapping_sub)),
            PaddusB => self.set_reg(i.rd, lanes(a, b, 8, |x, y| (x + y).min(0xFF))),
            PsubusB => self.set_reg(i.rd, lanes(a, b, 8, u64::saturating_sub)),
            PmulH => {
                self.set_reg(i.rd, lanes(a, b, 16, u64::wrapping_mul));
                extra += MUL_CYCLES;
            }
            PcmpeqB => self.set_reg(i.rd, lanes(a, b, 8, |x, y| if x == y { 0xFF } else { 0 })),
        }

        self.retired += 1;
        if self.state != CoreState::Halted {
            self.pc = next_pc;
        }
        Ok(extra)
    }
}

fn check_aligned(pc: u64, addr: u64, size: u8) -> Result<(), Fault> {
    if addr.is_multiple_of(size as u64) {
        Ok(())
    } else {
        Err(Fault::Misaligned { pc, addr })
    }
}

fn div_signed(a: u64, b: u64) -> u64 {
    let (a, b) = (a as i64, b as i64);
    if b == 0 {
        u64::MAX
    } else {
        a.wrapping_div(b) as u64
    }
}

fn rem_signed(a: u64, b: u64) -> u64 {
    let (a, b) = (a as i64, b as i64);
    if b == 0 {
        a as u64
    } else {
        a.wrapping_rem(b) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isa::{encode, irq, Instr, Opcode::*};

    fn bus_with(prog: &[Instr]) -> Bus {
        let mut bus = Bus::new(4096);
        let bytes: Vec<u8> = prog
            .iter()
            .flat_map(|i| encode(i).unwrap().to_le_bytes())
            .collect();
        bus.load(0, &bytes).unwrap();
        bus
    }

    /// Loads `prog` at 0, runs core 0 until it stops, returns the core.
    fn run(prog: &[Instr]) -> (Cpu, Bus) {
        let mut bus = bus_with(prog);
        let mut cpu = Cpu::new(0, 0, CoreState::Running);
        for t in 0..100_000 {
            if cpu.state != CoreState::Running {
                break;
            }
            bus.now = t;
            cpu.step(&mut bus);
        }
        (cpu, bus)
    }

    fn li(rd: u8, v: i64) -> Instr {
        Instr::new(Addi).rd(rd).imm(v)
    }

    #[test]
    fn r0_is_always_zero() {
        let (cpu, _) = run(&[li(0, 42), Instr::new(Halt)]);
        assert_eq!(cpu.reg(0), 0);
        assert_eq!(cpu.state, CoreState::Halted);
    }

    #[test]
    fn arithmetic() {
        let (cpu, _) = run(&[
            li(1, 7),
            li(2, -3),
            Instr::new(Add).rd(3).rs1(1).rs2(2),
            Instr::new(Sub).rd(4).rs1(1).rs2(2),
            Instr::new(Mul).rd(5).rs1(1).rs2(2),
            Instr::new(Div).rd(6).rs1(1).rs2(2),
            Instr::new(Rem).rd(7).rs1(1).rs2(2),
            Instr::new(Slt).rd(8).rs1(2).rs2(1),
            Instr::new(Sltu).rd(9).rs1(2).rs2(1),
            Instr::new(Sari).rd(10).rs1(2).imm(1),
            Instr::new(Shri).rd(11).rs1(2).imm(60),
            Instr::new(Halt),
        ]);
        assert_eq!(cpu.reg(3), 4);
        assert_eq!(cpu.reg(4), 10);
        assert_eq!(cpu.reg(5) as i64, -21);
        assert_eq!(cpu.reg(6) as i64, -2);
        assert_eq!(cpu.reg(7) as i64, 1);
        assert_eq!(cpu.reg(8), 1);
        assert_eq!(cpu.reg(9), 0);
        assert_eq!(cpu.reg(10) as i64, -2);
        assert_eq!(cpu.reg(11), 0xF);
    }

    #[test]
    fn division_by_zero_does_not_trap() {
        let (cpu, _) = run(&[
            li(1, 9),
            Instr::new(Divu).rd(2).rs1(1).rs2(0),
            Instr::new(Remu).rd(3).rs1(1).rs2(0),
            Instr::new(Div).rd(4).rs1(1).rs2(0),
            Instr::new(Halt),
        ]);
        assert_eq!(cpu.reg(2), u64::MAX);
        assert_eq!(cpu.reg(3), 9);
        assert_eq!(cpu.reg(4), u64::MAX);
    }

    #[test]
    fn movz_movk_build_64_bit_constants() {
        let (cpu, _) = run(&[
            Instr::new(Movz).rd(1).imm(0xDEAD).shift(48),
            Instr::new(Movk).rd(1).imm(0xBEEF).shift(32),
            Instr::new(Movk).rd(1).imm(0xCAFE).shift(16),
            Instr::new(Movk).rd(1).imm(0xF00D),
            Instr::new(Halt),
        ]);
        assert_eq!(cpu.reg(1), 0xDEAD_BEEF_CAFE_F00D);
    }

    #[test]
    fn loads_and_stores() {
        let (cpu, bus) = run(&[
            li(1, 0x800),
            li(2, -2),
            Instr::new(Sd).rs1(1).rs2(2),
            Instr::new(Lb).rd(3).rs1(1),
            Instr::new(Lbu).rd(4).rs1(1),
            Instr::new(Lw).rd(5).rs1(1).imm(4),
            Instr::new(Lhu).rd(6).rs1(1).imm(2),
            Instr::new(Halt),
        ]);
        assert_eq!(cpu.reg(3) as i64, -2);
        assert_eq!(cpu.reg(4), 0xFE);
        assert_eq!(cpu.reg(5) as i64, -1);
        assert_eq!(cpu.reg(6), 0xFFFF);
        assert_eq!(bus.ram()[0x800], 0xFE);
    }

    #[test]
    fn branches_and_calls() {
        // r1 counts down from 5; r2 counts loop iterations; then call/return.
        let (cpu, _) = run(&[
            li(1, 5),                              // 0
            Instr::new(Addi).rd(2).rs1(2).imm(1),  // 4  loop:
            Instr::new(Addi).rd(1).rs1(1).imm(-1), // 8
            Instr::new(Bne).rs1(1).rs2(0).imm(-2), // 12 -> 4
            Instr::new(Jal).rd(15).imm(2),         // 16 -> 24
            Instr::new(Halt),                      // 20
            li(3, 99),                             // 24 function
            Instr::new(Jalr).rd(0).rs1(15),        // 28 return -> 20
        ]);
        assert_eq!(cpu.reg(2), 5);
        assert_eq!(cpu.reg(3), 99);
        assert_eq!(cpu.reg(15), 20);
        assert_eq!(cpu.pc, 20);
        assert_eq!(cpu.state, CoreState::Halted);
    }

    #[test]
    fn compare_and_swap() {
        let (cpu, bus) = run(&[
            li(1, 0x800),
            li(2, 0), // expected
            li(3, 7), // new
            Instr::new(Cas).rd(2).rs1(1).rs2(3),
            li(4, 0), // stale expectation: should fail
            li(5, 9),
            Instr::new(Cas).rd(4).rs1(1).rs2(5),
            Instr::new(Halt),
        ]);
        assert_eq!(cpu.reg(2), 0, "first CAS saw 0 and succeeded");
        assert_eq!(cpu.reg(4), 7, "second CAS saw 7 and failed");
        assert_eq!(bus.ram()[0x800], 7);
    }

    #[test]
    fn cpuid_reports_identity() {
        let (cpu, _) = run(&[
            Instr::new(Cpuid).rd(1).rs1(0),
            li(9, 1),
            Instr::new(Cpuid).rd(2).rs1(9),
            Instr::new(Halt),
        ]);
        assert_eq!(&cpu.reg(1).to_le_bytes(), b"PULSAR D");
        assert_eq!(cpu.reg(2), 0x0505);
    }

    #[test]
    fn faults() {
        let (cpu, _) = run(&[li(1, 3), Instr::new(Ld).rd(2).rs1(1)]);
        assert_eq!(
            cpu.state,
            CoreState::Faulted(Fault::Misaligned { pc: 4, addr: 3 })
        );

        let mut bus = Bus::new(64);
        bus.load(0, &0xFF00_0000u32.to_le_bytes()).unwrap();
        let mut cpu = Cpu::new(0, 0, CoreState::Running);
        cpu.step(&mut bus);
        assert_eq!(
            cpu.state,
            CoreState::Faulted(Fault::IllegalInstruction {
                pc: 0,
                word: 0xFF00_0000
            })
        );

        let (cpu, _) = run(&[
            Instr::new(Movz).rd(1).imm(0x8000).shift(16),
            Instr::new(Ld).rd(2).rs1(1),
        ]);
        assert!(matches!(cpu.state, CoreState::Faulted(Fault::Bus { .. })));
    }

    #[test]
    fn slow_instructions_stall() {
        // Warm the instruction cache line first, then compare timings.
        let (fast, _) = run(&[
            li(1, 6),
            li(2, 7),
            Instr::new(Add).rd(3).rs1(1).rs2(2),
            Instr::new(Halt),
        ]);
        let (slow, _) = run(&[
            li(1, 6),
            li(2, 7),
            Instr::new(Div).rd(3).rs1(1).rs2(2),
            Instr::new(Halt),
        ]);
        assert_eq!(slow.cycles - fast.cycles, DIV_CYCLES as u64);
        assert_eq!(slow.retired, fast.retired);
    }

    #[test]
    fn caches_make_repeat_accesses_cheap() {
        let (cpu, _) = run(&[
            li(1, 0x800),
            Instr::new(Ld).rd(2).rs1(1),
            Instr::new(Ld).rd(2).rs1(1),
            Instr::new(Ld).rd(2).rs1(1).imm(8),
            Instr::new(Halt),
        ]);
        assert_eq!(cpu.caches.l1d.stats.misses, 1);
        assert_eq!(cpu.caches.l1d.stats.hits, 2);
    }

    #[test]
    fn simd_lanes() {
        let (cpu, _) = run(&[
            Instr::new(Movz).rd(1).imm(0xF001).shift(0),
            Instr::new(Movk).rd(1).imm(0x80FF).shift(16),
            Instr::new(Movz).rd(2).imm(0x2002).shift(0),
            Instr::new(Movk).rd(2).imm(0x8001).shift(16),
            Instr::new(PaddB).rd(3).rs1(1).rs2(2),
            Instr::new(PaddusB).rd(4).rs1(1).rs2(2),
            Instr::new(PaddH).rd(5).rs1(1).rs2(2),
            Instr::new(PcmpeqB).rd(6).rs1(1).rs1(1).rs2(1),
            Instr::new(PsubusB).rd(7).rs1(2).rs2(1),
            Instr::new(Halt),
        ]);
        // bytes of r1: 01 F0 FF 80, r2: 02 20 01 80
        assert_eq!(cpu.reg(3) & 0xFFFF_FFFF, 0x0000_1003); // 03 10 00 00 (wrapping)
        assert_eq!(cpu.reg(4) & 0xFFFF_FFFF, 0xFFFF_FF03); // saturating
        assert_eq!(cpu.reg(5) & 0xFFFF_FFFF, 0x0100_1003); // 16-bit lanes
        assert_eq!(cpu.reg(6), u64::MAX);
        assert_eq!(cpu.reg(7) & 0xFFFF_FFFF, 0x0000_0001);
    }

    #[test]
    fn wfi_sleeps_until_an_interrupt_is_pending() {
        let mut bus = bus_with(&[
            li(1, irq::VBLANK as i64),
            Instr::new(Csrw).rs1(1).imm(csr::IMASK as i64),
            Instr::new(Wfi),
            li(2, 42),
            Instr::new(Halt),
        ]);
        let mut cpu = Cpu::new(0, 0, CoreState::Running);
        for _ in 0..200 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.state, CoreState::Waiting);
        assert_eq!(cpu.reg(2), 0);
        bus.raise(irq::VBLANK);
        for _ in 0..200 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.state, CoreState::Halted);
        assert_eq!(cpu.reg(2), 42);
    }

    #[test]
    fn interrupt_handler_runs_and_returns() {
        // 0x00: set ivec = 0x40, imask = timer, enable interrupts, then spin.
        let mut prog = vec![
            li(1, 0x40),
            Instr::new(Csrw).rs1(1).imm(csr::IVEC as i64),
            li(1, irq::TIMER as i64),
            Instr::new(Csrw).rs1(1).imm(csr::IMASK as i64),
            li(1, STATUS_IE as i64),
            Instr::new(Csrw).rs1(1).imm(csr::STATUS as i64),
            Instr::new(Beq).imm(0), // 0x18: spin forever
        ];
        while prog.len() < 16 {
            prog.push(Instr::new(Nop));
        }
        // 0x40: handler: count in r5, acknowledge, return.
        prog.extend([
            Instr::new(Addi).rd(5).rs1(5).imm(1),
            Instr::new(Csrr).rd(6).imm(csr::CAUSE as i64),
            li(7, irq::TIMER as i64),
            Instr::new(Csrw).rs1(7).imm(csr::IPEND as i64),
            Instr::new(Iret),
        ]);
        let mut bus = bus_with(&prog);
        let mut cpu = Cpu::new(0, 0, CoreState::Running);
        for _ in 0..300 {
            cpu.step(&mut bus);
        }
        bus.raise(irq::TIMER);
        for _ in 0..300 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.reg(5), 1, "handler ran once");
        assert_eq!(cpu.reg(6), 1, "cause = timer (bit 1)");
        assert_eq!(cpu.interrupts, 1);
        assert_eq!(cpu.pc, 0x18, "back in the spin loop");
        assert_eq!(cpu.status & STATUS_IE, STATUS_IE, "interrupts re-enabled");
    }
}
