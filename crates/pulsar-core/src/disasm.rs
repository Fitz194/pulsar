//! Turns machine code back into readable Pulsar assembly.

use crate::isa::{csr, decode, Format, Instr};

/// Register name as the assembler writes it (`sp` and `lr` for r14 and r15).
pub fn reg_name(r: u8) -> String {
    match r {
        14 => "sp".to_string(),
        15 => "lr".to_string(),
        n => format!("r{n}"),
    }
}

/// Control register name (`status`, `ipend`, ...) or its number.
pub fn csr_name(n: i64) -> String {
    csr::NAMES
        .get(n as usize)
        .map(|s| s.to_string())
        .unwrap_or_else(|| n.to_string())
}

fn mem_operand(base: u8, offset: i64) -> String {
    match offset {
        0 => format!("[{}]", reg_name(base)),
        o if o < 0 => format!("[{} - {}]", reg_name(base), -o),
        o => format!("[{} + {}]", reg_name(base), o),
    }
}

/// Formats a decoded instruction located at `pc`. Branch and jump targets are
/// shown as absolute addresses.
pub fn format_instr(i: &Instr, pc: u64) -> String {
    let m = i.op.mnemonic();
    let target = || pc.wrapping_add((i.imm * 4) as u64);
    match i.op.format() {
        Format::None => m.to_string(),
        Format::Rd => format!("{m} {}", reg_name(i.rd)),
        Format::RdRs => format!("{m} {}, {}", reg_name(i.rd), reg_name(i.rs1)),
        Format::CsrRead => format!("{m} {}, {}", reg_name(i.rd), csr_name(i.imm)),
        Format::CsrWrite => format!("{m} {}, {}", csr_name(i.imm), reg_name(i.rs1)),
        Format::R => format!(
            "{m} {}, {}, {}",
            reg_name(i.rd),
            reg_name(i.rs1),
            reg_name(i.rs2)
        ),
        Format::I => {
            let imm = if i.imm > 255 {
                format!("{:#x}", i.imm)
            } else {
                i.imm.to_string()
            };
            format!("{m} {}, {}, {imm}", reg_name(i.rd), reg_name(i.rs1))
        }
        Format::Load => format!("{m} {}, {}", reg_name(i.rd), mem_operand(i.rs1, i.imm)),
        Format::Store => format!("{m} {}, {}", reg_name(i.rs2), mem_operand(i.rs1, i.imm)),
        Format::Cas => format!(
            "{m} {}, [{}], {}",
            reg_name(i.rd),
            reg_name(i.rs1),
            reg_name(i.rs2)
        ),
        Format::B => format!(
            "{m} {}, {}, {:#x}",
            reg_name(i.rs1),
            reg_name(i.rs2),
            target()
        ),
        Format::J => format!("{m} {}, {:#x}", reg_name(i.rd), target()),
        Format::U => format!("{m} {}, {:#x}, {}", reg_name(i.rd), i.imm, i.shift),
    }
}

/// Disassembles one 32-bit word located at `pc`.
pub fn disassemble(word: u32, pc: u64) -> String {
    match decode(word) {
        Some(i) => format_instr(&i, pc),
        None => format!(".word {word:#010x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isa::{encode, Opcode::*};

    fn dis(i: Instr, pc: u64) -> String {
        disassemble(encode(&i).unwrap(), pc)
    }

    #[test]
    fn formats() {
        assert_eq!(
            dis(Instr::new(Add).rd(1).rs1(2).rs2(3), 0),
            "add r1, r2, r3"
        );
        assert_eq!(
            dis(Instr::new(Ld).rd(1).rs1(14).imm(-8), 0),
            "ld r1, [sp - 8]"
        );
        assert_eq!(dis(Instr::new(Sb).rs2(3).rs1(1), 0), "sb r3, [r1]");
        assert_eq!(
            dis(Instr::new(Beq).rs1(1).rs2(0).imm(-1), 0x1004),
            "beq r1, r0, 0x1000"
        );
        assert_eq!(dis(Instr::new(Jal).rd(15).imm(4), 0x1000), "jal lr, 0x1010");
        assert_eq!(
            dis(Instr::new(Movz).rd(1).imm(0xF000).shift(16), 0),
            "movz r1, 0xf000, 16"
        );
        assert_eq!(
            dis(Instr::new(Cas).rd(7).rs1(4).rs2(6), 0),
            "cas r7, [r4], r6"
        );
        assert_eq!(disassemble(0xFFFF_FFFF, 0), ".word 0xffffffff");
        assert_eq!(dis(Instr::new(Csrw).rs1(1).imm(4), 0), "csrw ipend, r1");
        assert_eq!(dis(Instr::new(Csrr).rd(2).imm(5), 0), "csrr r2, imask");
        assert_eq!(
            dis(Instr::new(PaddusB).rd(1).rs1(2).rs2(3), 0),
            "paddus.b r1, r2, r3"
        );
    }
}
