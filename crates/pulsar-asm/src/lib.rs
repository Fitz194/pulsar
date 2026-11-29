//! # pulsar-asm
//!
//! A two-pass assembler for the Pulsar D.
//!
//! ```text
//! ; comments start with a semicolon
//! .equ CONSOLE, 0xF0000000      ; named constant
//!
//! start:                        ; labels end with a colon
//!     li   r1, CONSOLE          ; pseudo-instruction: load any constant
//!     la   r2, message          ; load the address of a label
//! loop:
//!     lbu  r3, [r2]             ; memory operands use [base + offset]
//!     beqz r3, done
//!     sb   r3, [r1]
//!     addi r2, r2, 1
//!     j    loop
//! done:
//!     halt
//! message:
//!     .asciz "Hello!\n"
//! ```
//!
//! **Pass 1** works out the address of every label. **Pass 2** encodes each
//! instruction now that every label's address is known.
//!
//! ## Pseudo-instructions
//!
//! | Pseudo | Expands to |
//! |---|---|
//! | `li rd, value` | 1–4 of `addi`/`movz`/`movk` (2 if `value` uses a label) |
//! | `la rd, label` | `movz` + `movk` (addresses below 4 GiB) |
//! | `mov rd, rs` | `addi rd, rs, 0` |
//! | `neg rd, rs` | `sub rd, r0, rs` |
//! | `j target` | `jal r0, target` |
//! | `call target` | `jal lr, target` |
//! | `ret` | `jalr r0, lr, 0` |
//! | `jr rs` | `jalr r0, rs, 0` |
//! | `beqz rs, t` / `bnez rs, t` | `beq rs, r0, t` / `bne rs, r0, t` |
//! | `bgt a, b, t` / `ble a, b, t` | `blt b, a, t` / `bge b, a, t` (and `bgtu`/`bleu`) |
//! | `push rs` | `addi sp, sp, -8` + `sd rs, [sp]` |
//! | `pop rd` | `ld rd, [sp]` + `addi sp, sp, 8` |
//!
//! ## Control registers
//!
//! `csrr` and `csrw` take control registers by name: `status`, `ivec`, `epc`,
//! `cause`, `ipend` and `imask` (or by number).
//!
//! ## Directives
//!
//! `.org addr`, `.align n`, `.equ NAME, value`, `.byte`, `.half`, `.word`,
//! `.dword`, `.ascii "text"`, `.asciz "text"`, `.space n`, and
//! `.pixels "...."` for pixel art: one byte per character, `.` for 0
//! (transparent) and a hex digit `0`–`f` for colours 0–15. Spaces are ignored,
//! so a 16×16 sprite is 16 `.pixels` lines of 16 characters:
//!
//! ```text
//! ship:
//!     .pixels "......4444......"
//!     .pixels ".....255552....."
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use pulsar_core::isa::{csr, encode, Format, Instr, Opcode};
use pulsar_core::RESET_VECTOR;

/// An assembly error, tied to a 1-based source line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsmError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for AsmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for AsmError {}

/// The assembled program.
#[derive(Clone, Debug, Default)]
pub struct Image {
    /// Address of the first byte of `bytes`.
    pub base: u64,
    /// Machine code and data, ready to load at `base`.
    pub bytes: Vec<u8>,
    /// Every label and `.equ` constant.
    pub symbols: BTreeMap<String, u64>,
    /// Names in `symbols` that are `.equ` constants rather than labels.
    pub constants: BTreeSet<String>,
    /// Source line (1-based) of each instruction, keyed by address.
    pub source_lines: BTreeMap<u64, usize>,
}

impl Image {
    /// The label exactly at `addr`, if there is one (constants are skipped).
    pub fn label_at(&self, addr: u64) -> Option<&str> {
        self.symbols
            .iter()
            .find(|(name, &a)| a == addr && !self.constants.contains(*name))
            .map(|(n, _)| n.as_str())
    }
}

/// Assembles `source` for loading at the standard address `0x1000`.
pub fn assemble(source: &str) -> Result<Image, AsmError> {
    assemble_at(source, RESET_VECTOR)
}

/// Assembles `source` for loading at `base`.
pub fn assemble_at(source: &str, base: u64) -> Result<Image, AsmError> {
    let stmts = parse(source)?;
    let layout = pass1(&stmts, base)?;
    pass2(&stmts, layout, base)
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Stmt {
    line: usize,
    labels: Vec<String>,
    /// Lower-case mnemonic or directive (with its leading dot).
    op: Option<String>,
    args: Vec<String>,
}

fn err(line: usize, message: impl Into<String>) -> AsmError {
    AsmError {
        line,
        message: message.into(),
    }
}

/// Removes a `;` comment, ignoring semicolons inside quotes.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (Some(_), '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, ';') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '.'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '.'
}

/// Splits operands on commas that aren't inside quotes or brackets.
fn split_operands(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0;
    for c in s.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            '[' => {
                depth += 1;
                cur.push(c);
            }
            ']' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() || !out.is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn parse(source: &str) -> Result<Vec<Stmt>, AsmError> {
    let mut stmts = Vec::new();
    for (idx, raw) in source.lines().enumerate() {
        let line = idx + 1;
        let mut rest = strip_comment(raw).trim();
        let mut labels = Vec::new();

        // Peel off any number of leading `label:` definitions.
        loop {
            let end = rest
                .char_indices()
                .find(|&(_, c)| !is_ident_char(c))
                .map(|(i, _)| i)
                .unwrap_or(rest.len());
            if end > 0
                && rest.starts_with(is_ident_start)
                && rest[end..].trim_start().starts_with(':')
            {
                labels.push(rest[..end].to_string());
                rest = rest[end..].trim_start()[1..].trim_start();
            } else {
                break;
            }
        }

        if rest.is_empty() {
            if !labels.is_empty() {
                stmts.push(Stmt {
                    line,
                    labels,
                    op: None,
                    args: vec![],
                });
            }
            continue;
        }

        let (op, operands) = match rest.find(char::is_whitespace) {
            Some(i) => (&rest[..i], rest[i..].trim()),
            None => (rest, ""),
        };
        if !op.starts_with(is_ident_start) {
            return Err(err(line, format!("unexpected `{rest}`")));
        }
        stmts.push(Stmt {
            line,
            labels,
            op: Some(op.to_ascii_lowercase()),
            args: split_operands(operands),
        });
    }
    Ok(stmts)
}

// ---------------------------------------------------------------------------
// Operands and expressions
// ---------------------------------------------------------------------------

fn parse_reg(s: &str) -> Option<u8> {
    let s = s.trim().to_ascii_lowercase();
    match s.as_str() {
        "zero" => Some(0),
        "sp" => Some(14),
        "lr" => Some(15),
        _ => {
            let n: u8 = s.strip_prefix('r')?.parse().ok()?;
            (n < 16).then_some(n)
        }
    }
}

fn reg(line: usize, s: &str) -> Result<u8, AsmError> {
    parse_reg(s).ok_or_else(|| {
        err(
            line,
            format!("expected a register (r0–r15, sp, lr), found `{s}`"),
        )
    })
}

fn unescape(c: char) -> Option<char> {
    Some(match c {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '0' => '\0',
        '\\' => '\\',
        '\'' => '\'',
        '"' => '"',
        _ => return None,
    })
}

/// Parses a `"double-quoted"` string with escapes into bytes.
fn parse_string(line: usize, s: &str) -> Result<Vec<u8>, AsmError> {
    let inner = s
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .ok_or_else(|| err(line, format!("expected a \"string\", found `{s}`")))?;
    let mut out = Vec::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        let c = if c == '\\' {
            let e = chars.next().unwrap_or('\\');
            unescape(e).ok_or_else(|| err(line, format!("unknown escape `\\{e}`")))?
        } else {
            c
        };
        let mut buf = [0u8; 4];
        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }
    Ok(out)
}

/// Decodes a `.pixels` string: `.` is 0, hex digits are 0–15, spaces skipped.
fn parse_pixels(line: usize, s: &str) -> Result<Vec<u8>, AsmError> {
    let text = parse_string(line, s)?;
    text.iter()
        .filter(|&&c| c != b' ')
        .map(|&c| match c {
            b'.' => Ok(0),
            c => (c as char).to_digit(16).map(|d| d as u8).ok_or_else(|| {
                err(
                    line,
                    format!("`{}` isn't a pixel: use . or 0-9 a-f", c as char),
                )
            }),
        })
        .collect()
}

/// Symbols visible to the expression evaluator.
type Symbols = HashMap<String, i64>;

/// Evaluates `term (+|- term)*`, where a term is a number, `'c'`, or a symbol,
/// optionally preceded by unary minus. Returns `Ok(None)` if a symbol is not
/// (yet) defined.
fn eval(line: usize, s: &str, syms: &Symbols) -> Result<Option<i64>, AsmError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(err(line, "expected a value"));
    }
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut total: i64 = 0;
    let mut unknown = false;
    let mut sign: i64 = 1;
    let mut expect_term = true;

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if expect_term {
            if c == '-' {
                sign = -sign;
                i += 1;
                continue;
            }
            if c == '+' {
                i += 1;
                continue;
            }
            let value: Option<i64>;
            if c == '\'' {
                // Character literal.
                let (ch, len) = match (chars.get(i + 1), chars.get(i + 2), chars.get(i + 3)) {
                    (Some('\\'), Some(&e), Some('\'')) => (
                        unescape(e).ok_or_else(|| err(line, format!("unknown escape `\\{e}`")))?,
                        4,
                    ),
                    (Some(&ch), Some('\''), _) => (ch, 3),
                    _ => return Err(err(line, format!("bad character literal in `{s}`"))),
                };
                value = Some(ch as i64);
                i += len;
            } else if c.is_ascii_digit() {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let tok: String = chars[start..i].iter().filter(|&&c| c != '_').collect();
                let lower = tok.to_ascii_lowercase();
                let parsed = if let Some(h) = lower.strip_prefix("0x") {
                    u64::from_str_radix(h, 16)
                } else if let Some(b) = lower.strip_prefix("0b") {
                    u64::from_str_radix(b, 2)
                } else {
                    lower.parse::<u64>()
                };
                value = Some(parsed.map_err(|_| err(line, format!("bad number `{tok}`")))? as i64);
            } else if is_ident_start(c) {
                let start = i;
                while i < chars.len() && is_ident_char(chars[i]) {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if parse_reg(&name).is_some() {
                    return Err(err(
                        line,
                        format!("expected a value, found register `{name}`"),
                    ));
                }
                value = syms.get(&name).copied();
            } else {
                return Err(err(line, format!("unexpected `{c}` in `{s}`")));
            }
            match value {
                Some(v) => total = total.wrapping_add(sign.wrapping_mul(v)),
                None => unknown = true,
            }
            sign = 1;
            expect_term = false;
        } else {
            match c {
                '+' => sign = 1,
                '-' => sign = -1,
                _ => return Err(err(line, format!("unexpected `{c}` in `{s}`"))),
            }
            i += 1;
            expect_term = true;
        }
    }
    if expect_term {
        return Err(err(line, format!("`{s}` ends with an operator")));
    }
    Ok((!unknown).then_some(total))
}

/// Evaluates an expression that must be fully resolvable.
fn value(line: usize, s: &str, syms: &Symbols) -> Result<i64, AsmError> {
    eval(line, s, syms)?.ok_or_else(|| err(line, format!("unknown symbol in `{}`", s.trim())))
}

/// A control register, by name (`status`, `ipend`, ...) or number.
fn csr_operand(line: usize, s: &str, syms: &Symbols) -> Result<i64, AsmError> {
    match csr::from_name(&s.trim().to_ascii_lowercase()) {
        Some(n) => Ok(n as i64),
        None => value(line, s, syms).map_err(|_| {
            err(
                line,
                format!(
                    "expected a control register ({}), found `{s}`",
                    csr::NAMES.join(", ")
                ),
            )
        }),
    }
}

/// Parses `[base]`, `[base + expr]` or `[base - expr]`.
fn mem_operand(line: usize, s: &str, syms: Option<&Symbols>) -> Result<(u8, i64), AsmError> {
    let inner = s
        .trim()
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .ok_or_else(|| {
            err(
                line,
                format!("expected a memory operand like [r1 + 8], found `{s}`"),
            )
        })?
        .trim();
    let end = inner
        .char_indices()
        .find(|&(_, c)| !is_ident_char(c))
        .map(|(i, _)| i)
        .unwrap_or(inner.len());
    let base = reg(line, &inner[..end])?;
    let rest = inner[end..].trim();
    let offset = if rest.is_empty() {
        0
    } else if let Some(syms) = syms {
        let (sign, expr) = match rest.chars().next() {
            Some('+') => (1, &rest[1..]),
            Some('-') => (-1, &rest[1..]),
            _ => {
                return Err(err(
                    line,
                    format!("expected + or - after the register in `{s}`"),
                ))
            }
        };
        sign * value(line, expr, syms)?
    } else {
        0
    };
    Ok((base, offset))
}

// ---------------------------------------------------------------------------
// Pseudo-instructions
// ---------------------------------------------------------------------------

/// Shortest `addi`/`movz`/`movk` sequence that loads `v` into `rd`.
fn li_sequence(rd: u8, v: u64) -> Vec<Instr> {
    if (-32768..=32767).contains(&(v as i64)) {
        return vec![Instr::new(Opcode::Addi).rd(rd).imm(v as i64)];
    }
    let mut out = Vec::new();
    for hw in 0..4u8 {
        let part = (v >> (hw * 16)) & 0xFFFF;
        if part != 0 {
            let op = if out.is_empty() {
                Opcode::Movz
            } else {
                Opcode::Movk
            };
            out.push(Instr::new(op).rd(rd).imm(part as i64).shift(hw * 16));
        }
    }
    out
}

/// Fixed two-instruction load for addresses (so pass 1 knows the size).
fn la_sequence(line: usize, rd: u8, v: i64) -> Result<Vec<Instr>, AsmError> {
    if !(0..=0xFFFF_FFFF).contains(&v) {
        return Err(err(line, format!("address {v:#x} doesn't fit in 32 bits")));
    }
    Ok(vec![
        Instr::new(Opcode::Movz).rd(rd).imm(v & 0xFFFF),
        Instr::new(Opcode::Movk)
            .rd(rd)
            .imm((v >> 16) & 0xFFFF)
            .shift(16),
    ])
}

fn is_pseudo(op: &str) -> bool {
    matches!(
        op,
        "li" | "la"
            | "mov"
            | "neg"
            | "j"
            | "call"
            | "ret"
            | "jr"
            | "beqz"
            | "bnez"
            | "bgt"
            | "ble"
            | "bgtu"
            | "bleu"
            | "push"
            | "pop"
    )
}

// ---------------------------------------------------------------------------
// Pass 1: lay out addresses
// ---------------------------------------------------------------------------

struct Layout {
    symbols: Symbols,
    constants: Symbols,
    /// Address of each statement, parallel to the statement list.
    addrs: Vec<u64>,
    /// For `li`: whether pass 1 chose the short (constant) form.
    li_short: HashMap<usize, Vec<Instr>>,
}

fn define(line: usize, syms: &mut Symbols, name: &str, v: i64) -> Result<(), AsmError> {
    if parse_reg(name).is_some() {
        return Err(err(
            line,
            format!("`{name}` is a register name and can't be a label"),
        ));
    }
    if syms.insert(name.to_string(), v).is_some() {
        return Err(err(line, format!("`{name}` is defined more than once")));
    }
    Ok(())
}

fn expect_args(line: usize, op: &str, args: &[String], n: usize) -> Result<(), AsmError> {
    if args.len() == n {
        Ok(())
    } else {
        Err(err(
            line,
            format!(
                "`{op}` takes {n} operand{}, found {}",
                if n == 1 { "" } else { "s" },
                args.len()
            ),
        ))
    }
}

fn pass1(stmts: &[Stmt], base: u64) -> Result<Layout, AsmError> {
    let mut syms = Symbols::new();
    // Constants defined by .equ so far; `li` uses these to choose its length.
    let mut constants = Symbols::new();
    let mut addrs = Vec::with_capacity(stmts.len());
    let mut li_short = HashMap::new();
    let mut pc = base;

    for (idx, s) in stmts.iter().enumerate() {
        let line = s.line;
        for l in &s.labels {
            define(line, &mut syms, l, pc as i64)?;
        }
        addrs.push(pc);
        let Some(op) = s.op.as_deref() else { continue };

        let size: u64 = match op {
            ".equ" => {
                expect_args(line, op, &s.args, 2)?;
                let v = value(line, &s.args[1], &syms)?;
                define(line, &mut syms, &s.args[0], v)?;
                constants.insert(s.args[0].clone(), v);
                0
            }
            ".org" => {
                expect_args(line, op, &s.args, 1)?;
                let target = value(line, &s.args[0], &syms)? as u64;
                if target < pc {
                    return Err(err(
                        line,
                        format!(".org {target:#x} would move backwards (now at {pc:#x})"),
                    ));
                }
                target - pc
            }
            ".align" => {
                expect_args(line, op, &s.args, 1)?;
                let n = value(line, &s.args[0], &syms)? as u64;
                if n == 0 || !n.is_power_of_two() {
                    return Err(err(line, ".align needs a power of two"));
                }
                pc.next_multiple_of(n) - pc
            }
            ".space" => {
                expect_args(line, op, &s.args, 1)?;
                value(line, &s.args[0], &syms)? as u64
            }
            ".byte" => s.args.len() as u64,
            ".half" => 2 * s.args.len() as u64,
            ".word" => 4 * s.args.len() as u64,
            ".dword" => 8 * s.args.len() as u64,
            ".ascii" | ".asciz" => {
                expect_args(line, op, &s.args, 1)?;
                parse_string(line, &s.args[0])?.len() as u64 + (op == ".asciz") as u64
            }
            ".pixels" => {
                expect_args(line, op, &s.args, 1)?;
                parse_pixels(line, &s.args[0])?.len() as u64
            }
            "li" => {
                expect_args(line, op, &s.args, 2)?;
                let rd = reg(line, &s.args[0])?;
                match eval(line, &s.args[1], &constants)? {
                    Some(v) => {
                        let seq = li_sequence(rd, v as u64);
                        let n = seq.len() as u64 * 4;
                        li_short.insert(idx, seq);
                        n
                    }
                    None => 8,
                }
            }
            "la" | "push" | "pop" => 8,
            o if is_pseudo(o) || Opcode::from_mnemonic(o).is_some() => 4,
            o if o.starts_with('.') => return Err(err(line, format!("unknown directive `{o}`"))),
            o => return Err(err(line, format!("unknown instruction `{o}`"))),
        };
        if !op.starts_with('.') && !pc.is_multiple_of(4) {
            return Err(err(
                line,
                format!("instruction at unaligned address {pc:#x}; add `.align 4` before it"),
            ));
        }
        pc += size;
    }
    Ok(Layout {
        symbols: syms,
        constants,
        addrs,
        li_short,
    })
}

// ---------------------------------------------------------------------------
// Pass 2: encode
// ---------------------------------------------------------------------------

fn branch_offset(line: usize, target: i64, pc: u64, bits: u32) -> Result<i64, AsmError> {
    let delta = target.wrapping_sub(pc as i64);
    if delta % 4 != 0 {
        return Err(err(
            line,
            format!("branch target {target:#x} isn't 4-byte aligned"),
        ));
    }
    let off = delta / 4;
    let limit = 1i64 << (bits - 1);
    if !(-limit..limit).contains(&off) {
        return Err(err(
            line,
            format!("target {target:#x} is too far away for this branch"),
        ));
    }
    Ok(off)
}

/// Builds the real instructions for one statement.
fn instructions(
    s: &Stmt,
    op: &str,
    pc: u64,
    layout: &Layout,
    idx: usize,
) -> Result<Vec<Instr>, AsmError> {
    let line = s.line;
    let a = &s.args;
    let syms = &layout.symbols;
    let r = |i: usize| reg(line, &a[i]);
    let v = |i: usize| value(line, &a[i], syms);
    let b_off = |i: usize, at: u64| -> Result<i64, AsmError> { branch_offset(line, v(i)?, at, 16) };

    use Opcode::*;
    let single = |i: Instr| Ok(vec![i]);
    match op {
        "li" => {
            expect_args(line, op, a, 2)?;
            match layout.li_short.get(&idx) {
                Some(seq) => Ok(seq.clone()),
                None => la_sequence(line, r(0)?, v(1)?),
            }
        }
        "la" => {
            expect_args(line, op, a, 2)?;
            la_sequence(line, r(0)?, v(1)?)
        }
        "mov" => {
            expect_args(line, op, a, 2)?;
            single(Instr::new(Addi).rd(r(0)?).rs1(r(1)?))
        }
        "neg" => {
            expect_args(line, op, a, 2)?;
            single(Instr::new(Sub).rd(r(0)?).rs2(r(1)?))
        }
        "j" | "call" => {
            expect_args(line, op, a, 1)?;
            let rd = if op == "call" { 15 } else { 0 };
            single(
                Instr::new(Jal)
                    .rd(rd)
                    .imm(branch_offset(line, v(0)?, pc, 20)?),
            )
        }
        "ret" => {
            expect_args(line, op, a, 0)?;
            single(Instr::new(Jalr).rs1(15))
        }
        "jr" => {
            expect_args(line, op, a, 1)?;
            single(Instr::new(Jalr).rs1(r(0)?))
        }
        "beqz" | "bnez" => {
            expect_args(line, op, a, 2)?;
            let o = if op == "beqz" { Beq } else { Bne };
            single(Instr::new(o).rs1(r(0)?).imm(b_off(1, pc)?))
        }
        "bgt" | "ble" | "bgtu" | "bleu" => {
            expect_args(line, op, a, 3)?;
            let o = match op {
                "bgt" => Blt,
                "ble" => Bge,
                "bgtu" => Bltu,
                _ => Bgeu,
            };
            single(Instr::new(o).rs1(r(1)?).rs2(r(0)?).imm(b_off(2, pc)?))
        }
        "push" => {
            expect_args(line, op, a, 1)?;
            Ok(vec![
                Instr::new(Addi).rd(14).rs1(14).imm(-8),
                Instr::new(Sd).rs1(14).rs2(r(0)?),
            ])
        }
        "pop" => {
            expect_args(line, op, a, 1)?;
            Ok(vec![
                Instr::new(Ld).rd(r(0)?).rs1(14),
                Instr::new(Addi).rd(14).rs1(14).imm(8),
            ])
        }
        _ => {
            let code = Opcode::from_mnemonic(op)
                .ok_or_else(|| err(line, format!("unknown instruction `{op}`")))?;
            let i = Instr::new(code);
            let instr = match code.format() {
                Format::None => {
                    expect_args(line, op, a, 0)?;
                    i
                }
                Format::Rd => {
                    expect_args(line, op, a, 1)?;
                    i.rd(r(0)?)
                }
                Format::RdRs => {
                    expect_args(line, op, a, 2)?;
                    i.rd(r(0)?).rs1(r(1)?)
                }
                Format::R => {
                    expect_args(line, op, a, 3)?;
                    i.rd(r(0)?).rs1(r(1)?).rs2(r(2)?)
                }
                Format::CsrRead => {
                    expect_args(line, op, a, 2)?;
                    i.rd(r(0)?).imm(csr_operand(line, &a[1], syms)?)
                }
                Format::CsrWrite => {
                    expect_args(line, op, a, 2)?;
                    i.rs1(r(1)?).imm(csr_operand(line, &a[0], syms)?)
                }
                Format::I => {
                    if code == Jalr && a.len() == 2 {
                        i.rd(r(0)?).rs1(r(1)?)
                    } else {
                        expect_args(line, op, a, 3)?;
                        i.rd(r(0)?).rs1(r(1)?).imm(v(2)?)
                    }
                }
                Format::Load => {
                    expect_args(line, op, a, 2)?;
                    let (base, off) = mem_operand(line, &a[1], Some(syms))?;
                    i.rd(r(0)?).rs1(base).imm(off)
                }
                Format::Store => {
                    expect_args(line, op, a, 2)?;
                    let (base, off) = mem_operand(line, &a[1], Some(syms))?;
                    i.rs2(r(0)?).rs1(base).imm(off)
                }
                Format::Cas => {
                    expect_args(line, op, a, 3)?;
                    let (base, off) = mem_operand(line, &a[1], Some(syms))?;
                    if off != 0 {
                        return Err(err(
                            line,
                            "cas takes a plain [register] address, without an offset",
                        ));
                    }
                    i.rd(r(0)?).rs1(base).rs2(r(2)?)
                }
                Format::B => {
                    expect_args(line, op, a, 3)?;
                    i.rs1(r(0)?).rs2(r(1)?).imm(b_off(2, pc)?)
                }
                Format::J => {
                    expect_args(line, op, a, 2)?;
                    i.rd(r(0)?).imm(branch_offset(line, v(1)?, pc, 20)?)
                }
                Format::U => {
                    if !(2..=3).contains(&a.len()) {
                        return Err(err(
                            line,
                            format!("`{op}` takes `rd, imm16` or `rd, imm16, shift`"),
                        ));
                    }
                    let shift = if a.len() == 3 { v(2)? } else { 0 };
                    i.rd(r(0)?).imm(v(1)?).shift(shift as u8)
                }
            };
            Ok(vec![instr])
        }
    }
}

fn pass2(stmts: &[Stmt], layout: Layout, base: u64) -> Result<Image, AsmError> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut source_lines = BTreeMap::new();
    let syms = &layout.symbols;

    for (idx, s) in stmts.iter().enumerate() {
        let Some(op) = s.op.as_deref() else { continue };
        let line = s.line;
        let pc = layout.addrs[idx];
        // Pad up to this statement's address (from .org / .align).
        let offset = (pc - base) as usize;
        if bytes.len() < offset {
            bytes.resize(offset, 0);
        }

        let mut emit_values = |size: usize| -> Result<(), AsmError> {
            for arg in &s.args {
                let v = value(line, arg, syms)?;
                let fits = match size {
                    8 => true,
                    n => {
                        let bits = n as u32 * 8;
                        v >= -(1i64 << (bits - 1)) && v < (1i64 << bits)
                    }
                };
                if !fits {
                    return Err(err(
                        line,
                        format!("value {v} doesn't fit in {size} byte(s)"),
                    ));
                }
                bytes.extend_from_slice(&v.to_le_bytes()[..size]);
            }
            Ok(())
        };

        match op {
            ".equ" | ".org" | ".align" => {}
            ".space" => {
                let n = value(line, &s.args[0], syms)? as usize;
                bytes.resize(bytes.len() + n, 0);
            }
            ".byte" => emit_values(1)?,
            ".half" => emit_values(2)?,
            ".word" => emit_values(4)?,
            ".dword" => emit_values(8)?,
            ".pixels" => bytes.extend(parse_pixels(line, &s.args[0])?),
            ".ascii" | ".asciz" => {
                bytes.extend(parse_string(line, &s.args[0])?);
                if op == ".asciz" {
                    bytes.push(0);
                }
            }
            _ => {
                let instrs = instructions(s, op, pc, &layout, idx)?;
                for (k, i) in instrs.iter().enumerate() {
                    let at = pc + 4 * k as u64;
                    let word = encode(i).map_err(|e| err(line, e.to_string()))?;
                    source_lines.insert(at, line);
                    bytes.extend_from_slice(&word.to_le_bytes());
                }
            }
        }
    }

    Ok(Image {
        base,
        bytes,
        symbols: layout
            .symbols
            .iter()
            .map(|(k, &v)| (k.clone(), v as u64))
            .collect(),
        constants: layout.constants.keys().cloned().collect(),
        source_lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulsar_core::disasm::disassemble;

    fn words(img: &Image) -> Vec<String> {
        img.bytes
            .chunks(4)
            .enumerate()
            .map(|(k, c)| {
                let w = u32::from_le_bytes(c.try_into().unwrap());
                disassemble(w, img.base + 4 * k as u64)
            })
            .collect()
    }

    #[test]
    fn basic_program() {
        let img = assemble(
            "start: addi r1, r0, 5   ; five\n\
             loop:\n\
                 addi r1, r1, -1\n\
                 bnez r1, loop\n\
                 halt\n",
        )
        .unwrap();
        assert_eq!(
            words(&img),
            [
                "addi r1, r0, 5",
                "addi r1, r1, -1",
                "bne r1, r0, 0x1004",
                "halt"
            ]
        );
        assert_eq!(img.symbols["loop"], 0x1004);
        assert_eq!(img.source_lines[&0x1008], 4);
    }

    #[test]
    fn li_picks_the_shortest_form() {
        let img = assemble(
            ".equ BIG, 0xF0000000\n\
             li r1, 100\n\
             li r2, BIG\n\
             li r3, 0x123456789\n\
             li r4, -1\n",
        )
        .unwrap();
        assert_eq!(
            words(&img),
            [
                "addi r1, r0, 100",
                "movz r2, 0xf000, 16",
                "movz r3, 0x6789, 0",
                "movk r3, 0x2345, 16",
                "movk r3, 0x1, 32",
                "addi r4, r0, -1",
            ]
        );
    }

    #[test]
    fn forward_labels_and_data() {
        let img = assemble(
            "    la r1, msg\n\
                 j end\n\
             msg: .asciz \"hi; there\"\n\
             .align 4\n\
             end: halt\n\
             .align 8\n\
             table: .dword msg, 0x10\n",
        )
        .unwrap();
        let msg = img.symbols["msg"];
        assert_eq!(msg, 0x100C);
        assert_eq!(&img.bytes[12..22], b"hi; there\0");
        assert_eq!(img.symbols["end"], 0x1018);
        let t = (img.symbols["table"] - img.base) as usize;
        assert_eq!(
            u64::from_le_bytes(img.bytes[t..t + 8].try_into().unwrap()),
            msg
        );
    }

    #[test]
    fn memory_operands_and_pseudos() {
        let img = assemble(
            ".equ OFF, 16\n\
             ld r1, [sp + OFF]\n\
             sd r2, [r3 - 8]\n\
             lbu r4, [r5]\n\
             cas r7, [r4], r6\n\
             push lr\n\
             pop lr\n\
             li r8, '\\n'\n\
             ret\n\
             csrw ipend, r1\n\
             csrr r2, imask\n\
             wfi\n\
             padd.b r1, r2, r3\n",
        )
        .unwrap();
        assert_eq!(
            words(&img),
            [
                "ld r1, [sp + 16]",
                "sd r2, [r3 - 8]",
                "lbu r4, [r5]",
                "cas r7, [r4], r6",
                "addi sp, sp, -8",
                "sd lr, [sp]",
                "ld lr, [sp]",
                "addi sp, sp, 8",
                "addi r8, r0, 10",
                "jalr r0, lr, 0",
                "csrw ipend, r1",
                "csrr r2, imask",
                "wfi",
                "padd.b r1, r2, r3",
            ]
        );
    }

    #[test]
    fn pixel_art() {
        let img = assemble("art: .pixels \"..1f a.\"\n.pixels \"9\"\n").unwrap();
        assert_eq!(img.bytes, [0, 0, 1, 15, 10, 0, 9]);
        assert!(assemble(".pixels \"..x.\"")
            .unwrap_err()
            .message
            .contains("isn't a pixel"));
    }

    #[test]
    fn helpful_errors() {
        let e = assemble("nop\nfrobnicate r1").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.message.contains("unknown instruction"));

        let e = assemble("add r1, r2").unwrap_err();
        assert!(e.message.contains("3 operands"));

        let e = assemble("j nowhere").unwrap_err();
        assert!(e.message.contains("unknown symbol"));

        let e = assemble("x: nop\nx: nop").unwrap_err();
        assert!(e.message.contains("more than once"));

        let e = assemble("addi r1, r1, 70000").unwrap_err();
        assert!(e.message.contains("out of range"));
    }
}
