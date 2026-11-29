//! The whole chip: two cores sharing one bus.

use crate::bus::{Bus, BusError};
use crate::cpu::{CoreState, Cpu};
use crate::{DEFAULT_RAM_BYTES, NUM_CORES, RESET_VECTOR};

/// Why [`Machine::run`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    /// No core is running any more (all halted, faulted or parked).
    Stopped,
    /// The step budget ran out first.
    StepLimit,
}

/// A complete Pulsar D: two cores and the front-side bus.
pub struct Machine {
    pub cores: [Cpu; NUM_CORES],
    pub bus: Bus,
    /// Lockstep ticks so far (each tick gives every running core one step).
    pub ticks: u64,
}

impl Machine {
    /// A standard Pulsar D with 512 MiB of RAM.
    pub fn pulsar_d() -> Self {
        Self::with_ram(DEFAULT_RAM_BYTES)
    }

    /// A Pulsar D with a custom amount of RAM (handy for tests).
    pub fn with_ram(ram_bytes: usize) -> Self {
        Machine {
            cores: [
                Cpu::new(0, RESET_VECTOR, CoreState::Running),
                Cpu::new(1, 0, CoreState::Parked),
            ],
            bus: Bus::new(ram_bytes),
            ticks: 0,
        }
    }

    /// Copies a program image into RAM.
    pub fn load(&mut self, addr: u64, bytes: &[u8]) -> Result<(), BusError> {
        self.bus.load(addr, bytes)
    }

    /// True while at least one core is still running.
    pub fn is_running(&self) -> bool {
        self.cores.iter().any(|c| c.state == CoreState::Running)
    }

    /// One lockstep tick: core 0 runs one instruction, then core 1 does.
    pub fn step(&mut self) {
        for i in 0..NUM_CORES {
            self.cores[i].step(&mut self.bus);
            if let Some(pc) = self.bus.core1_start.take() {
                if self.cores[1].state == CoreState::Parked {
                    self.cores[1].wake(pc);
                }
            }
        }
        self.ticks += 1;
    }

    /// Runs until every core has stopped or `max_ticks` ticks have passed.
    pub fn run(&mut self, max_ticks: u64) -> RunOutcome {
        for _ in 0..max_ticks {
            if !self.is_running() {
                return RunOutcome::Stopped;
            }
            self.step();
        }
        if self.is_running() {
            RunOutcome::StepLimit
        } else {
            RunOutcome::Stopped
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isa::{encode, Instr, Opcode::*};
    use crate::CORE1_START;

    fn image(prog: &[Instr]) -> Vec<u8> {
        prog.iter()
            .flat_map(|i| encode(i).unwrap().to_le_bytes())
            .collect()
    }

    #[test]
    fn core0_wakes_core1() {
        let mut m = Machine::with_ram(1 << 16);
        // Core 0: write 0x2000 to CORE1_START, then halt.
        let core0 = image(&[
            Instr::new(Movz)
                .rd(1)
                .imm((CORE1_START >> 16) as i64)
                .shift(16),
            Instr::new(Addi).rd(2).imm(0x2000),
            Instr::new(Sd)
                .rs1(1)
                .rs2(2)
                .imm((CORE1_START & 0xFFFF) as i64),
            Instr::new(Halt),
        ]);
        // Core 1 at 0x2000: put its core ID in r5, then halt.
        let core1 = image(&[
            Instr::new(Addi).rd(4).imm(2),
            Instr::new(Cpuid).rd(5).rs1(4),
            Instr::new(Halt),
        ]);
        m.load(RESET_VECTOR, &core0).unwrap();
        m.load(0x2000, &core1).unwrap();

        assert_eq!(m.cores[1].state, CoreState::Parked);
        assert_eq!(m.run(100), RunOutcome::Stopped);
        assert_eq!(m.cores[0].state, CoreState::Halted);
        assert_eq!(m.cores[1].state, CoreState::Halted);
        assert_eq!(m.cores[1].reg(5), 1);
    }

    #[test]
    fn step_limit_is_reported() {
        let mut m = Machine::with_ram(1 << 16);
        // jal r0, 0: an infinite loop.
        m.load(RESET_VECTOR, &image(&[Instr::new(Jal)])).unwrap();
        assert_eq!(m.run(1000), RunOutcome::StepLimit);
        assert_eq!(m.cores[0].retired, 1000);
    }
}
