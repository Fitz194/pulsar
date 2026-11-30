//! The whole Maia system: two Pulsar D cores, the front-side bus, the
//! devices on it, and the clock that drives them.
//!
//! ## Time
//!
//! Everything advances in **ticks** of the 100 MHz clock. On each tick:
//!
//! 1. Scheduled events fire: the video chip's VBLANK (every
//!    [`TICKS_PER_FRAME`] ticks, i.e. 60 times a second) and the timer.
//! 2. Core 0 advances one tick, then core 1 does (lockstep).
//!
//! When both cores are asleep (`wfi`, parked or halted) nothing can happen
//! until the next event, so the machine skips straight to it. A game that
//! sleeps between frames therefore costs almost nothing to emulate.
//!
//! While the chip is thermally throttling, the cores only advance on every
//! other tick, like the Pentium D's clock modulation.

use crate::bus::{Bus, BusError};
use crate::cpu::{CoreState, Cpu};
use crate::isa::irq;
use crate::thermal::{Cooler, Thermal};
use crate::{CLOCK_HZ, DEFAULT_RAM_BYTES, NUM_CORES, RESET_VECTOR};

/// Ticks per video frame: 100 MHz ÷ 60 Hz.
pub const TICKS_PER_FRAME: u64 = CLOCK_HZ / 60;

/// How often the thermal model is updated, in ticks (≈ 0.66 ms).
const THERMAL_PERIOD: u64 = 1 << 16;

/// How to build a machine.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub ram_bytes: usize,
    /// Clock speed in Hz. 100 MHz is stock; more is overclocking.
    pub clock_hz: u64,
    pub cooler: Cooler,
}

impl Default for Config {
    /// A standard Pulsar D: 512 MiB, 100 MHz, stock cooler.
    fn default() -> Self {
        Config {
            ram_bytes: DEFAULT_RAM_BYTES,
            clock_hz: CLOCK_HZ,
            cooler: Cooler::Stock,
        }
    }
}

/// Why [`Machine::run`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    /// No core can ever run again (all halted, faulted or parked).
    Stopped,
    /// The tick budget ran out first.
    StepLimit,
}

/// A complete Maia system.
pub struct Machine {
    pub cores: [Cpu; NUM_CORES],
    pub bus: Bus,
    /// Clock ticks since reset.
    pub ticks: u64,
    pub thermal: Thermal,
    next_vblank: u64,
    thermal_tick: u64,
    thermal_busy: u64,
    /// Ticks on which throttling stopped the cores.
    pub throttled_ticks: u64,
    /// Clock speed in Hz.
    pub clock_hz: u64,
    ticks_per_frame: u64,
}

impl Machine {
    /// A standard Pulsar D system with 512 MiB of RAM.
    pub fn pulsar_d() -> Self {
        Self::with_config(Config::default())
    }

    /// A Pulsar D with a custom amount of RAM (handy for tests).
    pub fn with_ram(ram_bytes: usize) -> Self {
        Self::with_config(Config {
            ram_bytes,
            ..Config::default()
        })
    }

    /// A machine built to `config`.
    pub fn with_config(config: Config) -> Self {
        let clock_hz = config.clock_hz.max(1_000_000);
        let ticks_per_frame = clock_hz / 60;
        let mut bus = Bus::new(config.ram_bytes);
        bus.clock_hz = clock_hz;
        let mut m = Machine {
            cores: [
                Cpu::new(0, RESET_VECTOR, CoreState::Running),
                Cpu::new(1, 0, CoreState::Parked),
            ],
            bus,
            ticks: 0,
            thermal: Thermal::with(config.cooler, clock_hz as f64 / CLOCK_HZ as f64),
            next_vblank: ticks_per_frame,
            thermal_tick: 0,
            thermal_busy: 0,
            throttled_ticks: 0,
            clock_hz,
            ticks_per_frame,
        };
        m.publish_thermal();
        m
    }

    /// Copies a program image into RAM.
    pub fn load(&mut self, addr: u64, bytes: &[u8]) -> Result<(), BusError> {
        self.bus.load(addr, bytes)
    }

    /// True while some core is running or could still be woken.
    pub fn is_alive(&self) -> bool {
        self.cores.iter().any(|c| match c.state {
            CoreState::Running => true,
            CoreState::Waiting => self.could_wake(c),
            _ => false,
        })
    }

    /// Could this waiting core ever be woken? Only devices raise interrupts:
    /// VBLANK always happens, the timer only if it's switched on.
    fn could_wake(&self, c: &Cpu) -> bool {
        let mut sources = irq::VBLANK;
        if self.bus.timer_interval > 0 {
            sources |= irq::TIMER;
        }
        (self.bus.pending[c.id as usize] | sources) & c.wake_mask() != 0
    }

    /// Kept for older callers: same as [`Machine::is_alive`].
    pub fn is_running(&self) -> bool {
        self.is_alive()
    }

    #[inline]
    fn any_busy(&self) -> bool {
        self.cores[0].state == CoreState::Running || self.cores[1].state == CoreState::Running
    }

    fn any_wakeable(&self) -> bool {
        self.cores.iter().any(|c| {
            c.state == CoreState::Waiting && self.bus.pending[c.id as usize] & c.wake_mask() != 0
        })
    }

    fn next_event(&self) -> u64 {
        let timer = if self.bus.timer_interval > 0 {
            self.bus.next_timer
        } else {
            u64::MAX
        };
        self.next_vblank.min(timer)
    }

    fn fire_events(&mut self) {
        if self.ticks >= self.next_vblank {
            self.bus.video.frame += 1;
            self.bus.raise(irq::VBLANK);
            self.next_vblank += self.ticks_per_frame;
        }
        if self.bus.timer_interval > 0 && self.ticks >= self.bus.next_timer {
            self.bus.raise(irq::TIMER);
            self.bus.next_timer += self.bus.timer_interval;
        }
    }

    fn publish_thermal(&mut self) {
        self.bus.temp_centi = (self.thermal.temp_c * 100.0).round() as u64;
        self.bus.throttling = self.thermal.throttling;
    }

    fn update_thermal(&mut self) {
        let dt = self.ticks - self.thermal_tick;
        if dt == 0 {
            return;
        }
        let busy: u64 = self.cores.iter().map(|c| c.cycles).sum();
        let activity = (busy - self.thermal_busy) as f64 / dt as f64;
        self.thermal
            .update(dt as f64 / self.clock_hz as f64, activity);
        self.thermal_tick = self.ticks;
        self.thermal_busy = busy;
        self.publish_thermal();
    }

    /// Advances the whole machine by exactly one tick.
    #[inline]
    pub fn step(&mut self) {
        self.bus.now = self.ticks;
        self.fire_events();
        if self.thermal.throttling && self.ticks & 1 == 1 {
            self.throttled_ticks += 1;
        } else {
            for i in 0..NUM_CORES {
                self.cores[i].step(&mut self.bus);
                // CORE1_START (re)starts core 1 in kernel mode, whatever it was doing.
                if let Some(pc) = self.bus.core1_start.take() {
                    self.cores[1].restart(pc);
                }
            }
        }
        self.ticks += 1;
        if self.ticks - self.thermal_tick >= THERMAL_PERIOD {
            self.update_thermal();
        }
    }

    /// If every running core is stalled, nothing observable can happen until
    /// the shortest stall ends (or the next event), so jump over those ticks.
    #[inline]
    fn skip_stalls(&mut self, target: u64) {
        if self.thermal.throttling {
            return;
        }
        let mut k = u64::MAX;
        for c in &self.cores {
            if c.state == CoreState::Running {
                k = k.min(c.stall as u64);
            }
        }
        if k == 0 || k == u64::MAX {
            return;
        }
        // Stop short of the next event and the target so they're handled by step().
        let limit = self.next_event().min(target).saturating_sub(self.ticks + 1);
        let k = k.min(limit);
        if k == 0 {
            return;
        }
        for c in &mut self.cores {
            if c.state == CoreState::Running {
                c.stall -= k as u32;
                c.cycles += k;
                c.stall_cycles += k;
            }
        }
        self.ticks += k;
        if self.ticks - self.thermal_tick >= THERMAL_PERIOD {
            self.update_thermal();
        }
    }

    /// Advances until tick `target`. If `stop_when_dead` is set, returns
    /// early once no core can ever run again.
    fn advance(&mut self, target: u64, stop_when_dead: bool) -> RunOutcome {
        while self.ticks < target {
            // Fast path: someone is working, so just tick.
            if self.any_busy() {
                self.skip_stalls(target);
                self.step();
                continue;
            }
            if stop_when_dead && !self.is_alive() {
                return RunOutcome::Stopped;
            }
            if !self.any_wakeable() {
                // Everyone is asleep: skip ahead to the next event.
                let next = self.next_event().min(target);
                if next > self.ticks {
                    self.ticks = next;
                    self.update_thermal();
                    continue;
                }
            }
            self.step();
        }
        if self.is_alive() {
            RunOutcome::StepLimit
        } else {
            RunOutcome::Stopped
        }
    }

    /// Runs until no core can run any more, or `max_ticks` ticks pass.
    pub fn run(&mut self, max_ticks: u64) -> RunOutcome {
        let target = self.ticks.saturating_add(max_ticks);
        self.advance(target, true)
    }

    /// Runs one whole frame, whatever the cores are doing: from this frame's
    /// VBLANK up to the moment just before the next one. The game sees the
    /// input set before the call and has finished drawing by the time it
    /// returns, so the framebuffer is ready to display. Used by the console's
    /// display loop.
    pub fn run_frame(&mut self) {
        let target = (self.ticks / self.ticks_per_frame + 1) * self.ticks_per_frame;
        self.advance(target, false);
        self.update_thermal();
    }

    /// Ticks in one video frame at this clock speed.
    pub fn ticks_per_frame(&self) -> u64 {
        self.ticks_per_frame
    }

    /// Seconds of chip time since reset.
    pub fn seconds(&self) -> f64 {
        self.ticks as f64 / self.clock_hz as f64
    }

    /// The frame number of the most recently completed frame.
    pub fn frame(&self) -> u64 {
        self.bus.video.frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isa::{csr, encode, Instr, Opcode::*};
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
        assert_eq!(m.run(10_000), RunOutcome::Stopped);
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
        assert_eq!(m.ticks, 1000);
        assert!(m.cores[0].retired > 100);
    }

    #[test]
    fn sleeping_cores_skip_to_the_next_frame() {
        let mut m = Machine::with_ram(1 << 16);
        // Wait for 3 vblanks, counting them in r3, then halt.
        let prog = image(&[
            Instr::new(Addi).rd(1).imm(irq::VBLANK as i64),
            Instr::new(Csrw).rs1(1).imm(csr::IMASK as i64),
            Instr::new(Addi).rd(2).imm(3),
            Instr::new(Wfi), // 0x100c
            Instr::new(Csrw).rs1(1).imm(csr::IPEND as i64),
            Instr::new(Addi).rd(3).rs1(3).imm(1),
            Instr::new(Bne).rs1(3).rs2(2).imm(-3),
            Instr::new(Halt),
        ]);
        m.load(RESET_VECTOR, &prog).unwrap();
        assert_eq!(m.run(u64::MAX / 2), RunOutcome::Stopped);
        assert_eq!(m.cores[0].reg(3), 3);
        assert_eq!(m.frame(), 3);
        assert!(m.ticks > 3 * TICKS_PER_FRAME && m.ticks < 3 * TICKS_PER_FRAME + 1000);
        assert!(
            m.cores[0].cycles < 1000,
            "the core slept through the frames"
        );
    }

    #[test]
    fn run_frame_advances_one_frame_even_when_halted() {
        let mut m = Machine::with_ram(1 << 16);
        m.load(RESET_VECTOR, &image(&[Instr::new(Halt)])).unwrap();
        m.run_frame(); // boot: the first frame's VBLANK comes at its end
        m.run_frame();
        m.run_frame();
        assert_eq!(m.frame(), 2);
        assert_eq!(m.ticks, 3 * TICKS_PER_FRAME);
    }

    #[test]
    fn overclocking_keeps_60_frames_per_second() {
        let mut m = Machine::with_config(Config {
            ram_bytes: 1 << 16,
            clock_hz: 150_000_000,
            cooler: Cooler::Aio,
        });
        m.load(RESET_VECTOR, &image(&[Instr::new(Halt)])).unwrap();
        for _ in 0..61 {
            m.run_frame();
        }
        assert_eq!(m.frame(), 60);
        assert!((m.seconds() - 61.0 / 60.0).abs() < 1e-6);
        assert_eq!(m.ticks_per_frame(), 2_500_000);
    }

    #[test]
    fn timer_interrupts_fire() {
        let mut m = Machine::with_ram(1 << 16);
        m.bus.timer_interval = 1000;
        m.bus.next_timer = 1000;
        m.load(RESET_VECTOR, &image(&[Instr::new(Jal)])).unwrap();
        m.run(1500);
        assert_eq!(m.bus.pending[0] & irq::TIMER, irq::TIMER);
    }
}
