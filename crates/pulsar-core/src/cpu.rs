//! A single Pulsar D core: registers, program counter and the
//! fetch–decode–execute loop.

use std::fmt;

use crate::bus::{Bus, BusError};
use crate::isa::{decode, Instr, Opcode};
use crate::{CLOCK_HZ, MODEL_NUMBER, NUM_CORES};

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
    /// Asleep, waiting to be woken (core 1 at reset).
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
    /// Cycles elapsed on this core.
    pub cycles: u64,
    /// Instructions completed on this core.
    pub retired: u64,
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

    fn cpuid(&self, leaf: u64) -> u64 {
        match leaf {
            0 => u64::from_le_bytes(*b"PULSAR D"),
            1 => MODEL_NUMBER,
            2 => self.id as u64,
            3 => NUM_CORES as u64,
            4 => CLOCK_HZ,
            _ => 0,
        }
    }

    /// Runs one instruction. Does nothing unless the core is running.
    pub fn step(&mut self, bus: &mut Bus) {
        if self.state != CoreState::Running {
            return;
        }
        if let Err(fault) = self.execute(bus) {
            self.state = CoreState::Faulted(fault);
        }
    }

    fn execute(&mut self, bus: &mut Bus) -> Result<(), Fault> {
        let pc = self.pc;
        if !pc.is_multiple_of(4) {
            return Err(Fault::Misaligned { pc, addr: pc });
        }
        let bus_fault = |e: BusError| Fault::Bus { pc, addr: e.addr };
        let word = bus.fetch(pc).map_err(bus_fault)?;
        let i: Instr = decode(word).ok_or(Fault::IllegalInstruction { pc, word })?;

        self.cycles += 1;
        let mut next_pc = pc.wrapping_add(4);
        let a = self.reg(i.rs1);
        let b = self.reg(i.rs2);
        let imm = i.imm as u64;

        use Opcode::*;
        match i.op {
            Halt => {
                self.state = CoreState::Halted;
            }
            Nop | Fence => {}
            Cpuid => self.set_reg(i.rd, self.cpuid(a)),
            Rdcyc => self.set_reg(i.rd, self.cycles),

            Add => self.set_reg(i.rd, a.wrapping_add(b)),
            Sub => self.set_reg(i.rd, a.wrapping_sub(b)),
            And => self.set_reg(i.rd, a & b),
            Or => self.set_reg(i.rd, a | b),
            Xor => self.set_reg(i.rd, a ^ b),
            Shl => self.set_reg(i.rd, a << (b & 63)),
            Shr => self.set_reg(i.rd, a >> (b & 63)),
            Sar => self.set_reg(i.rd, ((a as i64) >> (b & 63)) as u64),
            Mul => self.set_reg(i.rd, a.wrapping_mul(b)),
            Div => self.set_reg(i.rd, div_signed(a, b)),
            Divu => self.set_reg(i.rd, a.checked_div(b).unwrap_or(u64::MAX)),
            Rem => self.set_reg(i.rd, rem_signed(a, b)),
            Remu => self.set_reg(i.rd, a.checked_rem(b).unwrap_or(a)),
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
            }
            Cas => {
                // Lockstep execution makes this read–compare–write indivisible:
                // the other core can't run between these steps.
                check_aligned(pc, a, 8)?;
                let old = bus.read(a, 8).map_err(bus_fault)?;
                if old == self.reg(i.rd) {
                    bus.write(a, 8, b).map_err(bus_fault)?;
                }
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
                }
            }
            Jal => {
                self.set_reg(i.rd, pc.wrapping_add(4));
                next_pc = pc.wrapping_add((i.imm * 4) as u64);
            }
            Jalr => {
                let target = a.wrapping_add(imm) & !3;
                self.set_reg(i.rd, pc.wrapping_add(4));
                next_pc = target;
            }
        }

        self.retired += 1;
        if self.state == CoreState::Running {
            self.pc = next_pc;
        }
        Ok(())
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
    use crate::isa::{encode, Instr, Opcode::*};

    /// Loads `prog` at 0, runs core 0 until it stops, returns the core.
    fn run(prog: &[Instr]) -> (Cpu, Bus) {
        let mut bus = Bus::new(4096);
        let bytes: Vec<u8> = prog
            .iter()
            .flat_map(|i| encode(i).unwrap().to_le_bytes())
            .collect();
        bus.load(0, &bytes).unwrap();
        let mut cpu = Cpu::new(0, 0, CoreState::Running);
        for _ in 0..10_000 {
            if cpu.state != CoreState::Running {
                break;
            }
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
}
