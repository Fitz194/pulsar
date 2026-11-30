//! The Pulsar instruction set: opcodes, formats, encoding and decoding.
//!
//! Every instruction is 32 bits. The top byte is the opcode; the rest of the
//! word is laid out according to the opcode's [`Format`]:
//!
//! ```text
//!          31      24 23    20 19    16 15    12 11                 0
//! R-type  | opcode   |   rd   |  rs1   |  rs2   |        zero         |
//! I-type  | opcode   |   rd   |  rs1   |          imm16              |
//! S-type  | opcode   |  rs2   |  rs1   |          imm16              |
//! B-type  | opcode   |  rs1   |  rs2   |          imm16              |
//! J-type  | opcode   |   rd   |               imm20                  |
//! U-type  | opcode   |   rd   | hw |00|          imm16              |
//! ```

use std::fmt;

/// How an instruction's operands are laid out, both in the 32-bit word and in
/// assembly syntax.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// No operands: `halt`.
    None,
    /// One destination register: `rdcyc rd`.
    Rd,
    /// Destination and one source: `cpuid rd, rs1`.
    RdRs,
    /// Three registers: `add rd, rs1, rs2`.
    R,
    /// Register, register, immediate: `addi rd, rs1, imm`.
    I,
    /// Load: `ld rd, [rs1 + imm]`.
    Load,
    /// Store: `sd rs2, [rs1 + imm]`.
    Store,
    /// Compare-and-swap: `cas rd, [rs1], rs2`.
    Cas,
    /// Conditional branch: `beq rs1, rs2, target`.
    B,
    /// Jump and link: `jal rd, target`.
    J,
    /// Move wide: `movz rd, imm16, shift`.
    U,
    /// Read a control register: `csrr rd, csr`.
    CsrRead,
    /// Write a control register: `csrw csr, rs1`.
    CsrWrite,
}

/// How an I-type immediate is extended to 64 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImmKind {
    /// Sign-extended 16-bit value.
    Signed,
    /// Zero-extended 16-bit value.
    Unsigned,
    /// Shift amount, 0–63.
    Shift,
}

macro_rules! opcodes {
    ($($name:ident = $val:expr, $mn:expr, $fmt:ident;)*) => {
        /// Every instruction the Pulsar D understands.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Opcode {
            $($name = $val),*
        }

        impl Opcode {
            /// All opcodes, in numeric order.
            pub const ALL: &'static [Opcode] = &[$(Opcode::$name),*];

            /// Looks up an opcode from the top byte of an instruction.
            pub fn from_u8(value: u8) -> Option<Self> {
                match value {
                    $($val => Some(Opcode::$name),)*
                    _ => None,
                }
            }

            /// The assembly mnemonic, e.g. `"addi"`.
            pub fn mnemonic(self) -> &'static str {
                match self {
                    $(Opcode::$name => $mn),*
                }
            }

            /// Looks up an opcode from its assembly mnemonic (lower case).
            pub fn from_mnemonic(mnemonic: &str) -> Option<Self> {
                match mnemonic {
                    $($mn => Some(Opcode::$name),)*
                    _ => None,
                }
            }

            /// The operand layout of this opcode.
            pub fn format(self) -> Format {
                match self {
                    $(Opcode::$name => Format::$fmt),*
                }
            }
        }
    };
}

opcodes! {
    Halt  = 0x00, "halt",  None;
    Nop   = 0x01, "nop",   None;
    Fence = 0x02, "fence", None;
    Cpuid = 0x03, "cpuid", RdRs;
    Rdcyc = 0x04, "rdcyc", Rd;
    Wfi   = 0x05, "wfi",   None;
    Iret  = 0x06, "iret",  None;
    Csrr  = 0x07, "csrr",  CsrRead;
    Csrw  = 0x08, "csrw",  CsrWrite;
    Sys   = 0x09, "sys",   None;

    Add  = 0x10, "add",  R;
    Sub  = 0x11, "sub",  R;
    And  = 0x12, "and",  R;
    Or   = 0x13, "or",   R;
    Xor  = 0x14, "xor",  R;
    Shl  = 0x15, "shl",  R;
    Shr  = 0x16, "shr",  R;
    Sar  = 0x17, "sar",  R;
    Mul  = 0x18, "mul",  R;
    Div  = 0x19, "div",  R;
    Divu = 0x1A, "divu", R;
    Rem  = 0x1B, "rem",  R;
    Remu = 0x1C, "remu", R;
    Slt  = 0x1D, "slt",  R;
    Sltu = 0x1E, "sltu", R;

    Addi  = 0x20, "addi",  I;
    Andi  = 0x22, "andi",  I;
    Ori   = 0x23, "ori",   I;
    Xori  = 0x24, "xori",  I;
    Shli  = 0x25, "shli",  I;
    Shri  = 0x26, "shri",  I;
    Sari  = 0x27, "sari",  I;
    Slti  = 0x2D, "slti",  I;
    Sltiu = 0x2E, "sltiu", I;

    Movz = 0x30, "movz", U;
    Movk = 0x31, "movk", U;

    Lb  = 0x40, "lb",  Load;
    Lbu = 0x41, "lbu", Load;
    Lh  = 0x42, "lh",  Load;
    Lhu = 0x43, "lhu", Load;
    Lw  = 0x44, "lw",  Load;
    Lwu = 0x45, "lwu", Load;
    Ld  = 0x46, "ld",  Load;
    Sb  = 0x48, "sb",  Store;
    Sh  = 0x49, "sh",  Store;
    Sw  = 0x4A, "sw",  Store;
    Sd  = 0x4B, "sd",  Store;
    Cas = 0x4C, "cas", Cas;

    Beq  = 0x50, "beq",  B;
    Bne  = 0x51, "bne",  B;
    Blt  = 0x52, "blt",  B;
    Bge  = 0x53, "bge",  B;
    Bltu = 0x54, "bltu", B;
    Bgeu = 0x55, "bgeu", B;
    Jal  = 0x58, "jal",  J;
    Jalr = 0x59, "jalr", I;

    PaddB   = 0x60, "padd.b",   R;
    PaddH   = 0x61, "padd.h",   R;
    PaddW   = 0x62, "padd.w",   R;
    PsubB   = 0x63, "psub.b",   R;
    PsubH   = 0x64, "psub.h",   R;
    PsubW   = 0x65, "psub.w",   R;
    PaddusB = 0x66, "paddus.b", R;
    PsubusB = 0x67, "psubus.b", R;
    PmulH   = 0x68, "pmul.h",   R;
    PcmpeqB = 0x69, "pcmpeq.b", R;
}

/// Control and status registers, read with `csrr` and written with `csrw`.
pub mod csr {
    /// Bit 0: interrupts enabled (IE). Bit 1: IE before the last interrupt
    /// (PIE). Bit 2: user mode (U). Bit 3: the mode before the last trap (PU).
    /// Bit 4: in a trap handler (T).
    pub const STATUS: u16 = 0;
    /// Address of the interrupt handler.
    pub const IVEC: u16 = 1;
    /// Address to return to with `iret`.
    pub const EPC: u16 = 2;
    /// Which interrupt was taken (bit number: 0 = vblank, 1 = timer).
    pub const CAUSE: u16 = 3;
    /// Pending interrupts. Writing 1 bits clears them (acknowledges).
    pub const IPEND: u16 = 4;
    /// Which interrupts may wake `wfi` or be taken.
    pub const IMASK: u16 = 5;
    /// Address of the trap handler, for faults, `sys` and kernel interrupts.
    /// 0 means none: a fault stops the core.
    pub const TVEC: u16 = 6;
    /// Extra information about the last trap: the address for an access
    /// fault, the instruction word for an illegal or privileged instruction.
    pub const TVAL: u16 = 7;
    /// Free for the kernel (a trap handler saves `sp` here).
    pub const SCRATCH: u16 = 8;
    /// Interrupts that trap to the kernel (`tvec`) while in user mode,
    /// whatever user code does with `imask`.
    pub const KIMASK: u16 = 9;
    /// Memory protection: region k's base is CSR `MPU + 3k`, its limit
    /// (exclusive) `MPU + 3k + 1` and its permissions `MPU + 3k + 2`.
    pub const MPU: u16 = 10;
    /// Number of memory protection regions.
    pub const MPU_REGIONS: usize = 4;

    /// Assembly names, indexed by CSR number.
    pub const NAMES: [&str; 22] = [
        "status",
        "ivec",
        "epc",
        "cause",
        "ipend",
        "imask",
        "tvec",
        "tval",
        "scratch",
        "kimask",
        "mpu0_base",
        "mpu0_limit",
        "mpu0_perm",
        "mpu1_base",
        "mpu1_limit",
        "mpu1_perm",
        "mpu2_base",
        "mpu2_limit",
        "mpu2_perm",
        "mpu3_base",
        "mpu3_limit",
        "mpu3_perm",
    ];

    /// Looks up a CSR number by name.
    pub fn from_name(name: &str) -> Option<u16> {
        NAMES.iter().position(|&n| n == name).map(|i| i as u16)
    }
}

/// Memory protection permissions (`mpuN_perm` bits).
pub mod perm {
    pub const READ: u64 = 1;
    pub const WRITE: u64 = 2;
    pub const EXEC: u64 = 4;
}

/// `cause` values for traps to `tvec`. Interrupts use their bit number
/// (0 vblank, 1 timer); faults and `sys` start at 16.
pub mod cause {
    pub const ILLEGAL_INSTRUCTION: u64 = 16;
    pub const MISALIGNED: u64 = 17;
    pub const BUS_ERROR: u64 = 18;
    /// User code touched memory outside its regions.
    pub const PROTECTION: u64 = 19;
    /// User code ran a kernel-only instruction (`halt`, `iret`, most `csrw`s).
    pub const PRIVILEGED: u64 = 20;
    /// A `sys` instruction (`epc` is the instruction after it).
    pub const SYSCALL: u64 = 21;
}

/// Interrupt sources (bit masks for `ipend` and `imask`).
pub mod irq {
    /// The video chip finished a frame (60 times a second).
    pub const VBLANK: u64 = 1 << 0;
    /// The programmable timer fired.
    pub const TIMER: u64 = 1 << 1;
}

impl Opcode {
    /// How this opcode's 16-bit immediate is extended (meaningful for I-type,
    /// loads and stores).
    pub fn imm_kind(self) -> ImmKind {
        match self {
            Opcode::Andi | Opcode::Ori | Opcode::Xori => ImmKind::Unsigned,
            Opcode::Shli | Opcode::Shri | Opcode::Sari => ImmKind::Shift,
            _ => ImmKind::Signed,
        }
    }

    /// Size in bytes of the memory access for loads and stores.
    pub fn access_size(self) -> Option<u8> {
        match self {
            Opcode::Lb | Opcode::Lbu | Opcode::Sb => Some(1),
            Opcode::Lh | Opcode::Lhu | Opcode::Sh => Some(2),
            Opcode::Lw | Opcode::Lwu | Opcode::Sw => Some(4),
            Opcode::Ld | Opcode::Sd | Opcode::Cas => Some(8),
            _ => None,
        }
    }
}

impl fmt::Display for Opcode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.mnemonic())
    }
}

/// A decoded instruction.
///
/// Field meanings depend on the format:
/// * `rd`, `rs1`, `rs2` are register numbers (0–15). For stores, `rs2` is the
///   register being stored and `rs1` is the base address.
/// * `imm` is the immediate, already extended to 64 bits. For branches and
///   `jal` it is the offset in **instructions**; for `movz`/`movk` it is the
///   raw 16-bit value.
/// * `shift` is the `movz`/`movk` shift in bits (0, 16, 32 or 48).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instr {
    pub op: Opcode,
    pub rd: u8,
    pub rs1: u8,
    pub rs2: u8,
    pub imm: i64,
    pub shift: u8,
}

impl Instr {
    /// An instruction with every field zeroed apart from the opcode.
    pub fn new(op: Opcode) -> Self {
        Instr {
            op,
            rd: 0,
            rs1: 0,
            rs2: 0,
            imm: 0,
            shift: 0,
        }
    }

    pub fn rd(mut self, r: u8) -> Self {
        self.rd = r;
        self
    }

    pub fn rs1(mut self, r: u8) -> Self {
        self.rs1 = r;
        self
    }

    pub fn rs2(mut self, r: u8) -> Self {
        self.rs2 = r;
        self
    }

    pub fn imm(mut self, imm: i64) -> Self {
        self.imm = imm;
        self
    }

    pub fn shift(mut self, shift: u8) -> Self {
        self.shift = shift;
        self
    }
}

/// Why an instruction could not be encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    BadRegister(u8),
    ImmediateOutOfRange { value: i64, min: i64, max: i64 },
    BadShift(u8),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::BadRegister(r) => write!(f, "register r{r} does not exist (r0–r15)"),
            EncodeError::ImmediateOutOfRange { value, min, max } => {
                write!(f, "immediate {value} is out of range ({min} to {max})")
            }
            EncodeError::BadShift(s) => write!(f, "shift {s} must be 0, 16, 32 or 48"),
        }
    }
}

impl std::error::Error for EncodeError {}

fn check_reg(r: u8) -> Result<u32, EncodeError> {
    if r < 16 {
        Ok(r as u32)
    } else {
        Err(EncodeError::BadRegister(r))
    }
}

fn check_range(value: i64, min: i64, max: i64) -> Result<i64, EncodeError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(EncodeError::ImmediateOutOfRange { value, min, max })
    }
}

fn imm16_for(op: Opcode, value: i64) -> Result<u32, EncodeError> {
    let v = match op.imm_kind() {
        ImmKind::Signed => check_range(value, -32768, 32767)?,
        ImmKind::Unsigned => check_range(value, 0, 0xFFFF)?,
        ImmKind::Shift => check_range(value, 0, 63)?,
    };
    Ok((v as u32) & 0xFFFF)
}

/// Packs an instruction into its 32-bit machine code.
pub fn encode(i: &Instr) -> Result<u32, EncodeError> {
    let op = (i.op as u32) << 24;
    let word = match i.op.format() {
        Format::None => op,
        Format::Rd => op | check_reg(i.rd)? << 20,
        Format::RdRs => op | check_reg(i.rd)? << 20 | check_reg(i.rs1)? << 16,
        Format::CsrRead => op | check_reg(i.rd)? << 20 | check_range(i.imm, 0, 0xFFFF)? as u32,
        Format::CsrWrite => op | check_reg(i.rs1)? << 16 | check_range(i.imm, 0, 0xFFFF)? as u32,
        Format::R | Format::Cas => {
            op | check_reg(i.rd)? << 20 | check_reg(i.rs1)? << 16 | check_reg(i.rs2)? << 12
        }
        Format::I | Format::Load => {
            op | check_reg(i.rd)? << 20 | check_reg(i.rs1)? << 16 | imm16_for(i.op, i.imm)?
        }
        Format::Store => {
            let imm = (check_range(i.imm, -32768, 32767)? as u32) & 0xFFFF;
            op | check_reg(i.rs2)? << 20 | check_reg(i.rs1)? << 16 | imm
        }
        Format::B => {
            let imm = (check_range(i.imm, -32768, 32767)? as u32) & 0xFFFF;
            op | check_reg(i.rs1)? << 20 | check_reg(i.rs2)? << 16 | imm
        }
        Format::J => {
            let imm = (check_range(i.imm, -(1 << 19), (1 << 19) - 1)? as u32) & 0xF_FFFF;
            op | check_reg(i.rd)? << 20 | imm
        }
        Format::U => {
            let hw = match i.shift {
                0 => 0,
                16 => 1,
                32 => 2,
                48 => 3,
                s => return Err(EncodeError::BadShift(s)),
            };
            let imm = check_range(i.imm, 0, 0xFFFF)? as u32;
            op | check_reg(i.rd)? << 20 | hw << 18 | imm
        }
    };
    Ok(word)
}

fn sext16(word: u32) -> i64 {
    (word & 0xFFFF) as u16 as i16 as i64
}

fn sext20(word: u32) -> i64 {
    (((word & 0xF_FFFF) << 12) as i32 >> 12) as i64
}

/// Unpacks 32-bit machine code. Returns `None` for an unknown opcode.
pub fn decode(word: u32) -> Option<Instr> {
    let op = Opcode::from_u8((word >> 24) as u8)?;
    let a = ((word >> 20) & 0xF) as u8;
    let b = ((word >> 16) & 0xF) as u8;
    let c = ((word >> 12) & 0xF) as u8;
    let mut i = Instr::new(op);
    match op.format() {
        Format::None => {}
        Format::Rd => i.rd = a,
        Format::RdRs => {
            i.rd = a;
            i.rs1 = b;
        }
        Format::CsrRead => {
            i.rd = a;
            i.imm = (word & 0xFFFF) as i64;
        }
        Format::CsrWrite => {
            i.rs1 = b;
            i.imm = (word & 0xFFFF) as i64;
        }
        Format::R | Format::Cas => {
            i.rd = a;
            i.rs1 = b;
            i.rs2 = c;
        }
        Format::I | Format::Load => {
            i.rd = a;
            i.rs1 = b;
            i.imm = match op.imm_kind() {
                ImmKind::Signed => sext16(word),
                ImmKind::Unsigned => (word & 0xFFFF) as i64,
                ImmKind::Shift => (word & 0x3F) as i64,
            };
        }
        Format::Store => {
            i.rs2 = a;
            i.rs1 = b;
            i.imm = sext16(word);
        }
        Format::B => {
            i.rs1 = a;
            i.rs2 = b;
            i.imm = sext16(word);
        }
        Format::J => {
            i.rd = a;
            i.imm = sext20(word);
        }
        Format::U => {
            i.rd = a;
            i.shift = (((word >> 18) & 0x3) * 16) as u8;
            i.imm = (word & 0xFFFF) as i64;
        }
    }
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(op: Opcode) -> Instr {
        let i = Instr::new(op).rd(3).rs1(7).rs2(12);
        match op.format() {
            Format::None => Instr::new(op),
            Format::Rd => Instr::new(op).rd(5),
            Format::RdRs => Instr::new(op).rd(5).rs1(9),
            Format::CsrRead => Instr::new(op).rd(5).imm(4),
            Format::CsrWrite => Instr::new(op).rs1(9).imm(5),
            Format::R | Format::Cas => i,
            Format::I | Format::Load => match op.imm_kind() {
                ImmKind::Signed => i.rs2(0).imm(-1234),
                ImmKind::Unsigned => i.rs2(0).imm(0xBEEF),
                ImmKind::Shift => i.rs2(0).imm(63),
            },
            Format::Store => Instr::new(op).rs2(4).rs1(14).imm(-8),
            Format::B => Instr::new(op).rs1(1).rs2(2).imm(-300),
            Format::J => Instr::new(op).rd(15).imm(-(1 << 19)),
            Format::U => Instr::new(op).rd(6).imm(0xF00D).shift(48),
        }
    }

    #[test]
    fn every_opcode_round_trips() {
        for &op in Opcode::ALL {
            let i = sample(op);
            let word = encode(&i).unwrap();
            assert_eq!(decode(word), Some(i), "{op}");
            assert_eq!(Opcode::from_mnemonic(op.mnemonic()), Some(op));
        }
    }

    #[test]
    fn unknown_opcodes_do_not_decode() {
        assert_eq!(decode(0xFF00_0000), None);
        assert_eq!(decode(0x0F00_0000), None);
    }

    #[test]
    fn out_of_range_immediates_are_rejected() {
        assert!(encode(&Instr::new(Opcode::Addi).imm(40_000)).is_err());
        assert!(encode(&Instr::new(Opcode::Ori).imm(-1)).is_err());
        assert!(encode(&Instr::new(Opcode::Shli).imm(64)).is_err());
        assert!(encode(&Instr::new(Opcode::Movz).shift(8)).is_err());
        assert!(encode(&Instr::new(Opcode::Add).rd(16)).is_err());
    }

    #[test]
    fn known_encoding() {
        // addi r1, r0, 5
        let w = encode(&Instr::new(Opcode::Addi).rd(1).imm(5)).unwrap();
        assert_eq!(w, 0x2010_0005);
    }
}
