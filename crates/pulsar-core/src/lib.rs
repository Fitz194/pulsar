//! # pulsar-core
//!
//! The heart of the Maia games system: the Pulsar D, a dual-core, 64-bit
//! software CPU inspired by the Intel Pentium D (2005), built as a 1:32 scale
//! model, plus the chips around it.
//!
//! * [`isa`] describes the instruction set and how instructions are encoded.
//! * [`cpu`] is a single core: registers, control registers, interrupts and
//!   the fetch–decode–execute loop.
//! * [`cache`] simulates each core's L1 and L2 caches.
//! * [`bus`] is the front-side bus: RAM plus memory-mapped devices.
//! * [`video`], [`sound`] and [`thermal`] are the video chip, the sound chip
//!   and the chip's temperature model.
//! * [`machine`] wires two cores, the bus and the devices together.
//! * [`disasm`] turns machine code back into readable assembly.
//!
//! See `SPEC.md` in the repository root for the full architecture.

pub mod bus;
pub mod cache;
pub mod cpu;
pub mod disasm;
pub mod disk;
pub mod isa;
pub mod machine;
pub mod sound;
pub mod thermal;
pub mod video;

pub use bus::{Bus, BusError};
pub use cpu::{CoreState, Cpu, Fault};
pub use isa::{Format, Instr, Opcode};
pub use machine::{Config, Machine, RunOutcome, TICKS_PER_FRAME};
pub use thermal::Cooler;

/// Address where programs are loaded and where core 0 starts running.
pub const RESET_VECTOR: u64 = 0x0000_1000;

/// RAM size of a standard Pulsar D: 512 MiB, true to a 2005 desktop.
pub const DEFAULT_RAM_BYTES: usize = 512 * 1024 * 1024;

/// Start of the memory-mapped device area. Nothing here is cached.
pub const MMIO_BASE: u64 = 0xF000_0000;

/// Writing a byte here prints it to the host console.
pub const CONSOLE_OUT: u64 = MMIO_BASE;

/// Writing an address here wakes core 1 at that address.
pub const CORE1_START: u64 = MMIO_BASE + 0x08;

/// Timer interval in ticks (0 = off). Fires the TIMER interrupt.
pub const TIMER_INTERVAL: u64 = MMIO_BASE + 0x10;

/// Real-time clock: local time in seconds since 1970 (read only).
pub const RTC_SECONDS: u64 = MMIO_BASE + 0x18;

/// Video chip registers.
pub const VIDEO_BASE: u64 = 0xF000_1000;

/// Sound chip registers.
pub const SOUND_BASE: u64 = 0xF000_2000;

/// Input: player 1's buttons at `INPUT_BASE`, player 2's at `INPUT_BASE + 8`.
pub const INPUT_BASE: u64 = 0xF000_3000;

/// Mouse x position in screen pixels (0–639).
pub const MOUSE_X: u64 = INPUT_BASE + 0x10;
/// Mouse y position in screen pixels (0–359).
pub const MOUSE_Y: u64 = INPUT_BASE + 0x18;
/// Mouse buttons: bit 0 left, bit 1 right.
pub const MOUSE_BUTTONS: u64 = INPUT_BASE + 0x20;
/// Reading takes the next typed key from the keyboard queue (0 if empty).
pub const KEY_DATA: u64 = INPUT_BASE + 0x28;
/// Number of keys waiting in the keyboard queue.
pub const KEY_COUNT: u64 = INPUT_BASE + 0x30;

/// Codes the keyboard queue uses for keys that don't type a character.
/// Printable keys give their ASCII code.
pub mod keycode {
    pub const BACKSPACE: u8 = 8;
    pub const TAB: u8 = 9;
    pub const ENTER: u8 = 10;
    pub const ESCAPE: u8 = 27;
    pub const UP: u8 = 0x81;
    pub const DOWN: u8 = 0x82;
    pub const LEFT: u8 = 0x83;
    pub const RIGHT: u8 = 0x84;
    pub const DELETE: u8 = 0x85;
    pub const HOME: u8 = 0x86;
    pub const END: u8 = 0x87;
}

/// Thermal sensor: temperature in hundredths of a °C at `THERMAL_BASE`,
/// throttling flag at `THERMAL_BASE + 8`.
pub const THERMAL_BASE: u64 = 0xF000_4000;

/// Disk controller registers.
pub const DISK_BASE: u64 = 0xF000_5000;

/// Gamepad button bits, as read from the input registers.
pub mod button {
    pub const UP: u8 = 1 << 0;
    pub const DOWN: u8 = 1 << 1;
    pub const LEFT: u8 = 1 << 2;
    pub const RIGHT: u8 = 1 << 3;
    pub const A: u8 = 1 << 4;
    pub const B: u8 = 1 << 5;
    pub const START: u8 = 1 << 6;
    pub const SELECT: u8 = 1 << 7;
}

/// Model number reported by `cpuid` leaf 1.
pub const MODEL_NUMBER: u64 = 0x0505;

/// Nominal clock speed: 3.2 GHz ÷ 32. (Overclockers can change it with
/// [`Config::clock_hz`].)
pub const CLOCK_HZ: u64 = 100_000_000;

/// Number of cores on the package.
pub const NUM_CORES: usize = 2;
