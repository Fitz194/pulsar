//! # pulsar-core
//!
//! The heart of the Pulsar D: a dual-core, 64-bit software CPU inspired by the
//! Intel Pentium D (2005), built as a 1:32 scale model.
//!
//! * [`isa`] describes the instruction set and how instructions are encoded.
//! * [`cpu`] is a single core: registers, program counter and the
//!   fetch–decode–execute loop.
//! * [`bus`] is the front-side bus: RAM plus memory-mapped devices.
//! * [`machine`] wires two cores and the bus together.
//! * [`disasm`] turns machine code back into readable assembly.
//!
//! See `SPEC.md` in the repository root for the full architecture.

pub mod bus;
pub mod cpu;
pub mod disasm;
pub mod isa;
pub mod machine;

pub use bus::{Bus, BusError};
pub use cpu::{CoreState, Cpu, Fault};
pub use isa::{Format, Instr, Opcode};
pub use machine::{Machine, RunOutcome};

/// Address where programs are loaded and where core 0 starts running.
pub const RESET_VECTOR: u64 = 0x0000_1000;

/// RAM size of a standard Pulsar D: 512 MiB, true to a 2005 desktop.
pub const DEFAULT_RAM_BYTES: usize = 512 * 1024 * 1024;

/// Start of the memory-mapped system registers.
pub const MMIO_BASE: u64 = 0xF000_0000;

/// Writing a byte here prints it to the host console.
pub const CONSOLE_OUT: u64 = MMIO_BASE;

/// Writing an address here wakes core 1 at that address.
pub const CORE1_START: u64 = MMIO_BASE + 0x08;

/// Model number reported by `cpuid` leaf 1.
pub const MODEL_NUMBER: u64 = 0x0505;

/// Nominal clock speed: 3.2 GHz ÷ 32.
pub const CLOCK_HZ: u64 = 100_000_000;

/// Number of cores on the package.
pub const NUM_CORES: usize = 2;
