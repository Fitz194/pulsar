//! Turns the syntax tree into Pulsar assembly.
//!
//! ## How the generated code works
//!
//! * Every expression leaves its value in **r1**. Binary operators keep the
//!   left value in r2 (or on the stack, if the right side is complicated).
//! * **r13** is the frame pointer, **r14** (`sp`) the stack pointer and
//!   **r15** (`lr`) the return address. Registers r6–r12 are never used by
//!   compiled code, so `asm` blocks may use them freely.
//! * Calls push their arguments left to right, then `call fn_NAME`; the
//!   result comes back in r1 and the caller pops the arguments.
//! * A function's frame:
//!
//! ```text
//!   [r13 + 16 + 8k]   arguments (the last one at r13 + 16)
//!   [r13 + 8]         saved lr
//!   [r13]             saved r13
//!   [r13 - 8 ...]     local variables
//! ```
//!
//! Pleione names become assembly labels with a prefix: functions are
//! `fn_NAME`, globals `g_NAME`. `extern` names are used as they are.

use std::collections::HashMap;
use std::fmt::Write;

use crate::ast::*;
use crate::Error;

/// A resolved type.
#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Int,
    Byte,
    Void,
    Ptr(Box<Type>),
    Array(Box<Type>, usize),
    Struct(String),
    Fn(Vec<Type>, Box<Type>),
}

impl Type {
    fn is_pointer(&self) -> bool {
        matches!(self, Type::Ptr(_) | Type::Array(..))
    }

    fn is_aggregate(&self) -> bool {
        matches!(self, Type::Array(..) | Type::Struct(_))
    }

    fn elem(&self) -> Option<&Type> {
        match self {
            Type::Ptr(t) | Type::Array(t, _) => Some(t),
            _ => None,
        }
    }
}

struct StructInfo {
    fields: Vec<(String, Type, usize)>,
    size: usize,
}

#[derive(Clone)]
struct FnSig {
    params: Vec<Type>,
    ret: Type,
    label: String,
}

#[derive(Clone)]
struct Local {
    /// Address is r13 + offset (negative for locals, positive for arguments).
    offset: i64,
    ty: Type,
}

pub struct Codegen {
    consts: HashMap<String, i64>,
    structs: HashMap<String, StructInfo>,
    globals: HashMap<String, (Type, String)>,
    fns: HashMap<String, FnSig>,
    strings: Vec<Vec<u8>>,
    embeds: HashMap<String, Vec<u8>>,
    text: String,
    data: String,
    raw_asm: String,
    // Per function:
    file: String,
    scopes: Vec<HashMap<String, Local>>,
    frame: i64,
    labels: usize,
    loops: Vec<(String, String)>,
    ret_label: String,
    ret_type: Type,
}

/// Intrinsics: built-in functions that become single instructions.
const INTRINSICS: &[&str] = &[
    "wfi",
    "halt",
    "cpuid",
    "rdcyc",
    "csr_read",
    "csr_write",
    "core_id",
];

fn size_align(ty: &Type, structs: &HashMap<String, StructInfo>) -> (usize, usize) {
    match ty {
        Type::Byte => (1, 1),
        Type::Void => (0, 1),
        Type::Int | Type::Ptr(_) | Type::Fn(..) => (8, 8),
        Type::Array(t, n) => {
            let (s, a) = size_align(t, structs);
            (s * n, a)
        }
        Type::Struct(name) => (structs.get(name).map(|s| s.size).unwrap_or(0), 8),
    }
}

/// Escapes bytes for an assembler `.asciz`, or returns None if they can't be.
fn asm_string(bytes: &[u8]) -> Option<String> {
    let mut s = String::new();
    for &b in bytes {
        match b {
            b'"' => s.push_str("\\\""),
            b'\\' => s.push_str("\\\\"),
            b'\n' => s.push_str("\\n"),
            b'\t' => s.push_str("\\t"),
            32..=126 => s.push(b as char),
            _ => return None,
        }
    }
    Some(s)
}

impl Codegen {
    pub fn new() -> Self {
        Codegen {
            consts: HashMap::new(),
            structs: HashMap::new(),
            globals: HashMap::new(),
            fns: HashMap::new(),
            strings: Vec::new(),
            embeds: HashMap::new(),
            text: String::new(),
            data: String::new(),
            raw_asm: String::new(),
            file: String::new(),
            scopes: Vec::new(),
            frame: 0,
            labels: 0,
            loops: Vec::new(),
            ret_label: String::new(),
            ret_type: Type::Void,
        }
    }

    fn err<T>(&self, line: usize, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error {
            file: self.file.clone(),
            line,
            msg: msg.into(),
        })
    }

    fn emit(&mut self, s: &str) {
        self.text.push_str("    ");
        self.text.push_str(s);
        self.text.push('\n');
    }

    fn label(&mut self, l: &str) {
        let _ = writeln!(self.text, "{l}:");
    }

    fn new_label(&mut self, hint: &str) -> String {
        self.labels += 1;
        format!("L_{hint}_{}", self.labels)
    }

    fn size(&self, t: &Type) -> usize {
        size_align(t, &self.structs).0
    }

    // ---- declarations -------------------------------------------------------

    fn resolve(&self, t: &TypeExpr, line: usize) -> Result<Type, Error> {
        Ok(match t {
            TypeExpr::Int => Type::Int,
            TypeExpr::Byte => Type::Byte,
            TypeExpr::Void => Type::Void,
            TypeExpr::Ptr(t) => Type::Ptr(Box::new(self.resolve(t, line)?)),
            TypeExpr::Array(t, n) => {
                let n = self.const_eval(n)?;
                if n < 0 {
                    return self.err(line, "array size can't be negative");
                }
                Type::Array(Box::new(self.resolve(t, line)?), n as usize)
            }
            TypeExpr::Named(n) => {
                if !self.structs.contains_key(n) {
                    return self.err(line, format!("unknown type `{n}`"));
                }
                Type::Struct(n.clone())
            }
            TypeExpr::Fn(args, ret) => Type::Fn(
                args.iter()
                    .map(|a| self.resolve(a, line))
                    .collect::<Result<_, _>>()?,
                Box::new(self.resolve(ret, line)?),
            ),
        })
    }

    /// Evaluates a constant expression.
    pub fn const_eval(&self, e: &Expr) -> Result<i64, Error> {
        self.try_const(e)
            .ok_or(())
            .or_else(|_| self.err(e.line, "expected a constant"))
    }

    fn try_const(&self, e: &Expr) -> Option<i64> {
        Some(match &e.kind {
            ExprKind::Num(v) => *v,
            ExprKind::Name(n) => {
                if self.lookup_local(n).is_some() {
                    return None;
                }
                *self.consts.get(n)?
            }
            ExprKind::SizeOf(t) => self.size(&self.resolve(t, e.line).ok()?) as i64,
            ExprKind::Unary(op, a) => {
                let a = self.try_const(a)?;
                match op {
                    UnOp::Neg => a.wrapping_neg(),
                    UnOp::Not => (a == 0) as i64,
                    UnOp::BitNot => !a,
                }
            }
            ExprKind::Cast(a, TypeExpr::Byte) => self.try_const(a)? & 0xFF,
            ExprKind::Cast(a, _) => self.try_const(a)?,
            ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.try_const(a)?, self.try_const(b)?);
                match op {
                    BinOp::Add => a.wrapping_add(b),
                    BinOp::Sub => a.wrapping_sub(b),
                    BinOp::Mul => a.wrapping_mul(b),
                    BinOp::Div => a.checked_div(b)?,
                    BinOp::Rem => a.checked_rem(b)?,
                    BinOp::And => a & b,
                    BinOp::Or => a | b,
                    BinOp::Xor => a ^ b,
                    BinOp::Shl => a.wrapping_shl(b as u32),
                    BinOp::Shr => a.wrapping_shr(b as u32),
                    BinOp::Eq => (a == b) as i64,
                    BinOp::Ne => (a != b) as i64,
                    BinOp::Lt => (a < b) as i64,
                    BinOp::Le => (a <= b) as i64,
                    BinOp::Gt => (a > b) as i64,
                    BinOp::Ge => (a >= b) as i64,
                    BinOp::LogAnd => (a != 0 && b != 0) as i64,
                    BinOp::LogOr => (a != 0 || b != 0) as i64,
                }
            }
            _ => return None,
        })
    }

    /// Compiles every unit into one assembly program.
    pub fn program(mut self, units: &[Unit]) -> Result<String, Error> {
        // Pass 1: constants and structs (in order, so later ones can use earlier ones).
        for u in units {
            self.file = u.file.clone();
            for item in &u.items {
                match item {
                    Item::Const(name, e) => {
                        let v = self.const_eval(e)?;
                        self.consts.insert(name.clone(), v);
                    }
                    Item::Struct(name, fields, line) => {
                        // Register the name first so fields can point to it.
                        self.structs.insert(
                            name.clone(),
                            StructInfo {
                                fields: vec![],
                                size: 0,
                            },
                        );
                        let mut out = Vec::new();
                        let mut offset = 0usize;
                        for (fname, fty) in fields {
                            let t = self.resolve(fty, *line)?;
                            let (s, a) = size_align(&t, &self.structs);
                            offset = offset.next_multiple_of(a);
                            out.push((fname.clone(), t, offset));
                            offset += s;
                        }
                        let size = offset.next_multiple_of(8).max(8);
                        self.structs
                            .insert(name.clone(), StructInfo { fields: out, size });
                    }
                    _ => {}
                }
            }
        }
        // Pass 2: globals and function signatures.
        for u in units {
            self.file = u.file.clone();
            for item in &u.items {
                match item {
                    Item::Global(name, t, _, line) => {
                        let ty = self.resolve(t, *line)?;
                        self.globals.insert(name.clone(), (ty, format!("g_{name}")));
                    }
                    Item::Embed(name, path, addr, line) => {
                        let bytes = self.embed(path, addr, *line)?;
                        let ty = Type::Array(Box::new(Type::Byte), bytes.len());
                        self.globals.insert(name.clone(), (ty, format!("g_{name}")));
                        self.embeds.insert(name.clone(), bytes);
                    }
                    Item::ExternVar(name, t) => {
                        let ty = self.resolve(t, 0)?;
                        self.globals.insert(name.clone(), (ty, name.clone()));
                    }
                    Item::Fn(name, params, ret, _, line) => {
                        let sig = FnSig {
                            params: params
                                .iter()
                                .map(|p| self.resolve(&p.ty, *line))
                                .collect::<Result<_, _>>()?,
                            ret: self.resolve(ret, *line)?,
                            label: format!("fn_{name}"),
                        };
                        if self.fns.insert(name.clone(), sig).is_some() {
                            return self.err(*line, format!("function `{name}` is defined twice"));
                        }
                    }
                    Item::ExternFn(name, params, ret) => {
                        let sig = FnSig {
                            params: params
                                .iter()
                                .map(|p| self.resolve(&p.ty, 0))
                                .collect::<Result<_, _>>()?,
                            ret: self.resolve(ret, 0)?,
                            label: name.clone(),
                        };
                        self.fns.insert(name.clone(), sig);
                    }
                    _ => {}
                }
            }
        }
        if !self.fns.contains_key("main") {
            return Err(Error {
                file: units.first().map(|u| u.file.clone()).unwrap_or_default(),
                line: 0,
                msg: "there's no `fn main()`".into(),
            });
        }

        // Start-up code. A program can move the stacks with STACK_TOP and
        // CORE1_STACK_TOP.
        let stack0 = self.consts.get("STACK_TOP").copied().unwrap_or(0x00F0_0000);
        let stack1 = self
            .consts
            .get("CORE1_STACK_TOP")
            .copied()
            .unwrap_or(0x00E0_0000);
        self.text.push_str("; generated by the Pleione compiler\n");
        self.label("start");
        self.emit(&format!("li sp, {stack0:#x}"));
        self.emit("li r13, 0");
        if self.fns.contains_key("core1_main") {
            self.emit("li r1, 0xF0000008    ; wake core 1 at core1_main");
            self.emit("la r2, __core1_start");
            self.emit("sd r2, [r1]");
        }
        self.emit("call fn_main");
        self.emit("halt");
        if self.fns.contains_key("core1_main") {
            self.label("__core1_start");
            self.emit(&format!("li sp, {stack1:#x}"));
            self.emit("li r13, 0");
            self.emit("call fn_core1_main");
            self.emit("halt");
        }

        // Pass 3: code and data.
        for u in units {
            self.file = u.file.clone();
            for item in &u.items {
                match item {
                    Item::Fn(name, params, _, body, line) => {
                        self.function(name, params, body, *line)?
                    }
                    Item::Global(name, _, init, line) => self.global(name, init.as_ref(), *line)?,
                    Item::Embed(name, ..) => {
                        let bytes = &self.embeds[name];
                        let _ = writeln!(self.data, ".align 8\ng_{name}:");
                        for chunk in bytes.chunks(16) {
                            let list: Vec<String> = chunk.iter().map(|b| b.to_string()).collect();
                            let _ = writeln!(self.data, "    .byte {}", list.join(", "));
                        }
                    }
                    Item::Asm(text) => {
                        self.raw_asm.push_str(text);
                        self.raw_asm.push('\n');
                    }
                    _ => {}
                }
            }
        }

        let mut out = self.text;
        out.push_str("\n.align 8\n");
        out.push_str(&self.data);
        for (i, s) in self.strings.iter().enumerate() {
            match asm_string(s) {
                Some(esc) => {
                    let _ = writeln!(out, "s_{i}: .asciz \"{esc}\"");
                }
                None => {
                    let bytes: Vec<String> =
                        s.iter().chain(&[0u8]).map(|b| b.to_string()).collect();
                    let _ = writeln!(out, "s_{i}: .byte {}", bytes.join(", "));
                }
            }
        }
        out.push_str("\n.align 8\n; ---- asm blocks ----\n");
        out.push_str(&self.raw_asm);
        Ok(out)
    }

    /// Assembles an embedded program to run at `addr`. The result is its size
    /// (8 bytes, little-endian) followed by its machine code.
    fn embed(&self, path: &str, addr: &Expr, line: usize) -> Result<Vec<u8>, Error> {
        let base = self.const_eval(addr)?;
        let dir = std::path::Path::new(&self.file)
            .parent()
            .unwrap_or(std::path::Path::new(""));
        let full = dir.join(path);
        let src = match std::fs::read_to_string(&full) {
            Ok(s) => s,
            Err(e) => return self.err(line, format!("can't read {}: {e}", full.display())),
        };
        let image = match pulsar_asm::assemble_at(&src, base as u64) {
            Ok(i) => i,
            Err(e) => return self.err(line, format!("assembling {}: {e}", full.display())),
        };
        let mut out = (image.bytes.len() as u64).to_le_bytes().to_vec();
        out.extend_from_slice(&image.bytes);
        Ok(out)
    }

    fn intern(&mut self, s: &[u8]) -> String {
        let i = match self.strings.iter().position(|x| x == s) {
            Some(i) => i,
            None => {
                self.strings.push(s.to_vec());
                self.strings.len() - 1
            }
        };
        format!("s_{i}")
    }

    fn global(&mut self, name: &str, init: Option<&Init>, line: usize) -> Result<(), Error> {
        let (ty, label) = self.globals[name].clone();
        let size = self.size(&ty);
        let mut d = String::new();
        let _ = writeln!(d, ".align 8\n{label}:");
        // A value for one 8-byte slot: a constant, string, function or &global.
        let slot = |cg: &mut Codegen, e: &Expr| -> Result<String, Error> {
            if let Some(v) = cg.try_const(e) {
                return Ok(v.to_string());
            }
            match &e.kind {
                ExprKind::Str(s) => Ok(cg.intern(s)),
                ExprKind::Name(n) if cg.fns.contains_key(n) => Ok(cg.fns[n].label.clone()),
                ExprKind::AddrOf(inner) => match &inner.kind {
                    ExprKind::Name(n) if cg.globals.contains_key(n) => Ok(cg.globals[n].1.clone()),
                    _ => cg.err(
                        e.line,
                        "only &global can be used in a global's initial value",
                    ),
                },
                _ => cg.err(
                    e.line,
                    "a global's initial value must be a constant, string, function or &global",
                ),
            }
        };
        match init {
            None => {
                let _ = writeln!(d, "    .space {}", size.max(1));
            }
            Some(Init::Expr(e)) => match (&ty, &e.kind) {
                (Type::Array(t, n), ExprKind::Str(s)) if **t == Type::Byte => {
                    if s.len() + 1 > *n {
                        return self.err(line, format!("the string doesn't fit in [{n}]byte"));
                    }
                    let bytes: Vec<String> = s.iter().map(|b| b.to_string()).collect();
                    if !bytes.is_empty() {
                        let _ = writeln!(d, "    .byte {}", bytes.join(", "));
                    }
                    let _ = writeln!(d, "    .space {}", n - s.len());
                }
                (Type::Byte, _) => {
                    let v = self.const_eval(e)?;
                    let _ = writeln!(d, "    .byte {}\n    .space 7", v & 0xFF);
                }
                (t, _) if t.is_aggregate() => {
                    return self.err(line, "use { ... } to give an array its values")
                }
                _ => {
                    let v = slot(self, e)?;
                    let _ = writeln!(d, "    .dword {v}");
                }
            },
            Some(Init::List(list)) => {
                let (elem, n) = match &ty {
                    Type::Array(t, n) => ((**t).clone(), *n),
                    _ => return self.err(line, "{ ... } only works for arrays"),
                };
                if list.len() > n {
                    return self.err(line, format!("too many values for an array of {n}"));
                }
                let esize = self.size(&elem);
                if elem == Type::Byte {
                    let vals: Result<Vec<String>, Error> = list
                        .iter()
                        .map(|e| self.const_eval(e).map(|v| (v & 0xFF).to_string()))
                        .collect();
                    let vals = vals?;
                    if !vals.is_empty() {
                        let _ = writeln!(d, "    .byte {}", vals.join(", "));
                    }
                } else if esize == 8 && !elem.is_aggregate() {
                    for e in list {
                        let v = slot(self, e)?;
                        let _ = writeln!(d, "    .dword {v}");
                    }
                } else {
                    return self.err(
                        line,
                        "{ ... } works for arrays of int, byte, pointers and functions",
                    );
                }
                let rest = size - list.len() * esize;
                if rest > 0 {
                    let _ = writeln!(d, "    .space {rest}");
                }
            }
        }
        self.data.push_str(&d);
        Ok(())
    }

    // ---- functions ----------------------------------------------------------

    fn function(
        &mut self,
        name: &str,
        params: &[Param],
        body: &[Stmt],
        line: usize,
    ) -> Result<(), Error> {
        let sig = self.fns[name].clone();
        let mut scope = HashMap::new();
        let n = params.len() as i64;
        for (i, (p, ty)) in params.iter().zip(&sig.params).enumerate() {
            if ty.is_aggregate() {
                return self.err(
                    line,
                    format!(
                        "parameter `{}` can't be an array or struct; pass a pointer",
                        p.name
                    ),
                );
            }
            scope.insert(
                p.name.clone(),
                Local {
                    offset: 16 + 8 * (n - 1 - i as i64),
                    ty: ty.clone(),
                },
            );
        }
        self.scopes = vec![scope];
        self.frame = 0;
        self.loops.clear();
        self.ret_label = self.new_label("ret");
        self.ret_type = sig.ret.clone();

        let outer = std::mem::take(&mut self.text);
        for s in body {
            self.stmt(s)?;
        }
        let body_code = std::mem::replace(&mut self.text, outer);

        let _ = writeln!(self.text, "\n; fn {name}");
        self.label(&sig.label);
        self.emit("push lr");
        self.emit("push r13");
        self.emit("mov r13, sp");
        if self.frame > 0 {
            if self.frame <= 32767 {
                let f = self.frame;
                self.emit(&format!("addi sp, sp, -{f}"));
            } else {
                let f = self.frame;
                self.emit(&format!("li r2, {f}"));
                self.emit("sub sp, sp, r2");
            }
        }
        self.text.push_str(&body_code);
        self.emit("li r1, 0");
        let rl = self.ret_label.clone();
        self.label(&rl);
        self.emit("mov sp, r13");
        self.emit("pop r13");
        self.emit("pop lr");
        self.emit("ret");
        Ok(())
    }

    fn lookup_local(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn declare_local(&mut self, name: &str, ty: Type) -> i64 {
        let size = (self.size(&ty).max(1) as i64 + 7) & !7;
        self.frame += size;
        let offset = -self.frame;
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), Local { offset, ty });
        }
        offset
    }

    // ---- statements ---------------------------------------------------------

    fn stmt(&mut self, s: &Stmt) -> Result<(), Error> {
        match s {
            Stmt::Var(name, t, init, line) => {
                let ty = self.resolve(t, *line)?;
                // Evaluate the initial value before the name exists, so
                // `var x: int = x + 1;` refers to an outer x.
                if let Some(e) = init {
                    if ty.is_aggregate() {
                        return self
                            .err(*line, "arrays and structs can't have an initial value here");
                    }
                    self.expr(e)?;
                }
                let off = self.declare_local(name, ty.clone());
                if !ty.is_aggregate() {
                    if init.is_none() {
                        self.emit("li r1, 0");
                    }
                    let op = if ty == Type::Byte { "sb" } else { "sd" };
                    self.emit(&format!("{op} r1, [r13 - {}]", -off));
                }
            }
            Stmt::Assign(lhs, op, rhs) => self.assign(lhs, *op, rhs)?,
            Stmt::Expr(e) => {
                self.expr(e)?;
            }
            Stmt::Block(stmts) => {
                self.scopes.push(HashMap::new());
                for s in stmts {
                    self.stmt(s)?;
                }
                self.scopes.pop();
            }
            Stmt::If(cond, then, els) => {
                let else_l = self.new_label("else");
                let end_l = self.new_label("endif");
                self.cond_jump_false(cond, &else_l)?;
                self.scoped(then)?;
                if let Some(e) = els {
                    self.emit(&format!("j {end_l}"));
                    self.label(&else_l);
                    self.scoped(e)?;
                    self.label(&end_l);
                } else {
                    self.label(&else_l);
                }
            }
            Stmt::While(cond, body) => {
                let top = self.new_label("while");
                let end = self.new_label("wend");
                self.label(&top);
                self.cond_jump_false(cond, &end)?;
                self.loops.push((end.clone(), top.clone()));
                self.scoped(body)?;
                self.loops.pop();
                self.emit(&format!("j {top}"));
                self.label(&end);
            }
            Stmt::For(init, cond, step, body) => {
                self.scopes.push(HashMap::new());
                if let Some(i) = init {
                    self.stmt(i)?;
                }
                let top = self.new_label("for");
                let next = self.new_label("fnext");
                let end = self.new_label("fend");
                self.label(&top);
                if let Some(c) = cond {
                    self.cond_jump_false(c, &end)?;
                }
                self.loops.push((end.clone(), next.clone()));
                self.scoped(body)?;
                self.loops.pop();
                self.label(&next);
                if let Some(st) = step {
                    self.stmt(st)?;
                }
                self.emit(&format!("j {top}"));
                self.label(&end);
                self.scopes.pop();
            }
            Stmt::Return(e, line) => {
                if let Some(e) = e {
                    if self.ret_type == Type::Void {
                        return self.err(*line, "this function doesn't return a value");
                    }
                    self.expr(e)?;
                } else {
                    self.emit("li r1, 0");
                }
                let rl = self.ret_label.clone();
                self.emit(&format!("j {rl}"));
            }
            Stmt::Break(line) => match self.loops.last().cloned() {
                Some((end, _)) => self.emit(&format!("j {end}")),
                None => return self.err(*line, "`break` outside a loop"),
            },
            Stmt::Continue(line) => match self.loops.last().cloned() {
                Some((_, next)) => self.emit(&format!("j {next}")),
                None => return self.err(*line, "`continue` outside a loop"),
            },
            Stmt::Asm(text) => {
                for l in text.lines() {
                    self.text.push_str(l);
                    self.text.push('\n');
                }
            }
        }
        Ok(())
    }

    fn scoped(&mut self, s: &Stmt) -> Result<(), Error> {
        self.scopes.push(HashMap::new());
        let r = self.stmt(s);
        self.scopes.pop();
        r
    }

    /// Jumps to `target` if `cond` is false (0).
    fn cond_jump_false(&mut self, cond: &Expr, target: &str) -> Result<(), Error> {
        self.expr(cond)?;
        self.emit(&format!("beqz r1, {target}"));
        Ok(())
    }

    fn assign(&mut self, lhs: &Expr, op: Option<BinOp>, rhs: &Expr) -> Result<(), Error> {
        let lty = self.type_of(lhs)?;
        if lty.is_aggregate() {
            return self.err(
                lhs.line,
                "can't assign a whole array or struct; copy its parts",
            );
        }
        let store = if lty == Type::Byte { "sb" } else { "sd" };
        let load = if lty == Type::Byte { "lbu" } else { "ld" };
        // Fast path: a plain store to a local variable.
        if let (None, ExprKind::Name(n)) = (op, &lhs.kind) {
            if let Some(l) = self.lookup_local(n).cloned() {
                self.expr(rhs)?;
                self.emit(&format!("{store} r1, {}", frame_addr(l.offset)));
                return Ok(());
            }
        }
        self.addr(lhs)?;
        match op {
            None => {
                if self.is_simple(rhs) {
                    self.emit("mov r2, r1");
                    self.expr(rhs)?;
                } else {
                    self.emit("push r1");
                    self.expr(rhs)?;
                    self.emit("pop r2");
                }
            }
            Some(op) => {
                self.emit("push r1");
                self.emit(&format!("{load} r1, [r1]"));
                self.emit("push r1");
                let rty = self.expr(rhs)?;
                self.emit("pop r2");
                self.binop_code(op, &lty, &rty, lhs.line)?;
                self.emit("pop r2");
            }
        }
        self.emit(&format!("{store} r1, [r2]"));
        Ok(())
    }

    // ---- expressions --------------------------------------------------------

    /// Simple expressions only ever use r1, so r2 survives them.
    fn is_simple(&self, e: &Expr) -> bool {
        if self.try_const(e).is_some() {
            return true;
        }
        match &e.kind {
            ExprKind::Str(_) => true,
            ExprKind::Name(n) => {
                self.lookup_local(n).is_some()
                    || self.globals.contains_key(n)
                    || self.fns.contains_key(n)
            }
            _ => false,
        }
    }

    /// The static type of an expression (without generating code).
    pub fn type_of(&self, e: &Expr) -> Result<Type, Error> {
        if !matches!(e.kind, ExprKind::Cast(..)) && self.try_const(e).is_some() {
            return Ok(Type::Int);
        }
        Ok(match &e.kind {
            ExprKind::Num(_) | ExprKind::SizeOf(_) => Type::Int,
            ExprKind::Str(_) => Type::Ptr(Box::new(Type::Byte)),
            ExprKind::Name(n) => {
                if let Some(l) = self.lookup_local(n) {
                    l.ty.clone()
                } else if let Some((t, _)) = self.globals.get(n) {
                    t.clone()
                } else if self.consts.contains_key(n) {
                    Type::Int
                } else if let Some(f) = self.fns.get(n) {
                    Type::Fn(f.params.clone(), Box::new(f.ret.clone()))
                } else {
                    return self.err(e.line, format!("unknown name `{n}`"));
                }
            }
            ExprKind::Unary(..) => Type::Int,
            ExprKind::AddrOf(inner) => Type::Ptr(Box::new(self.type_of(inner)?)),
            ExprKind::Deref(inner) | ExprKind::Index(inner, _) => {
                let t = self.type_of(inner)?;
                match t.elem() {
                    Some(el) => el.clone(),
                    None => {
                        return self.err(
                            e.line,
                            "only pointers and arrays can be dereferenced or indexed",
                        )
                    }
                }
            }
            ExprKind::Field(s, f) => self.field_info(s, f, e.line)?.0,
            ExprKind::Binary(op, a, b) => match op {
                BinOp::Add | BinOp::Sub => {
                    let (ta, tb) = (self.type_of(a)?, self.type_of(b)?);
                    match (ta.is_pointer(), tb.is_pointer(), op) {
                        (true, true, BinOp::Sub) => Type::Int,
                        (true, false, _) => {
                            Type::Ptr(Box::new(ta.elem().cloned().unwrap_or(Type::Byte)))
                        }
                        (false, true, BinOp::Add) => {
                            Type::Ptr(Box::new(tb.elem().cloned().unwrap_or(Type::Byte)))
                        }
                        _ => Type::Int,
                    }
                }
                _ => Type::Int,
            },
            ExprKind::Call(callee, _) => match &callee.kind {
                ExprKind::Name(n) if self.lookup_local(n).is_none() && self.fns.contains_key(n) => {
                    self.fns[n].ret.clone()
                }
                ExprKind::Name(n)
                    if self.lookup_local(n).is_none() && INTRINSICS.contains(&n.as_str()) =>
                {
                    Type::Int
                }
                _ => match self.type_of(callee)? {
                    Type::Fn(_, ret) => *ret,
                    _ => Type::Int,
                },
            },
            ExprKind::Cast(_, t) => self.resolve(t, e.line)?,
        })
    }

    /// Type and offset of field `f` of `s` (a struct or a pointer to one).
    fn field_info(&self, s: &Expr, f: &str, line: usize) -> Result<(Type, usize, bool), Error> {
        let t = self.type_of(s)?;
        let (name, via_pointer) = match &t {
            Type::Struct(n) => (n.clone(), false),
            Type::Ptr(inner) => match &**inner {
                Type::Struct(n) => (n.clone(), true),
                _ => return self.err(line, format!("`.{f}`: that's not a struct")),
            },
            _ => return self.err(line, format!("`.{f}`: that's not a struct")),
        };
        let info = &self.structs[&name];
        match info.fields.iter().find(|(n, _, _)| n == f) {
            Some((_, ft, off)) => Ok((ft.clone(), *off, via_pointer)),
            None => self.err(line, format!("struct `{name}` has no field `{f}`")),
        }
    }

    /// Loads a value of type `t` from the address in r1 (arrays and structs
    /// stay as their address).
    fn load(&mut self, t: &Type) {
        match t {
            Type::Byte => self.emit("lbu r1, [r1]"),
            t if t.is_aggregate() => {}
            _ => self.emit("ld r1, [r1]"),
        }
    }

    /// Puts the address of an lvalue in r1 and returns the type stored there.
    fn addr(&mut self, e: &Expr) -> Result<Type, Error> {
        match &e.kind {
            ExprKind::Name(n) => {
                if let Some(l) = self.lookup_local(n).cloned() {
                    self.emit(&format!("addi r1, r13, {}", l.offset));
                    return Ok(l.ty);
                }
                if let Some((t, label)) = self.globals.get(n).cloned() {
                    self.emit(&format!("la r1, {label}"));
                    return Ok(t);
                }
                self.err(e.line, format!("`{n}` isn't a variable"))
            }
            ExprKind::Deref(p) => {
                let t = self.expr(p)?;
                match t.elem() {
                    Some(el) => Ok(el.clone()),
                    None => self.err(e.line, "only pointers can be dereferenced"),
                }
            }
            ExprKind::Index(a, i) => {
                let at = self.type_of(a)?;
                let elem = match at.elem() {
                    Some(el) => el.clone(),
                    None => return self.err(e.line, "only arrays and pointers can be indexed"),
                };
                if matches!(at, Type::Array(..)) {
                    self.addr(a)?;
                } else {
                    self.expr(a)?;
                }
                let size = self.size(&elem) as i64;
                if let Some(k) = self.try_const(i) {
                    let off = k * size;
                    if (-32768..=32767).contains(&off) {
                        if off != 0 {
                            self.emit(&format!("addi r1, r1, {off}"));
                        }
                    } else {
                        self.emit("mov r2, r1");
                        self.emit(&format!("li r1, {off}"));
                        self.emit("add r1, r2, r1");
                    }
                } else {
                    if self.is_simple(i) {
                        self.emit("mov r2, r1");
                        self.expr(i)?;
                    } else {
                        self.emit("push r1");
                        self.expr(i)?;
                        self.emit("pop r2");
                    }
                    self.scale(size);
                    self.emit("add r1, r2, r1");
                }
                Ok(elem)
            }
            ExprKind::Field(s, f) => {
                let (ft, off, via_pointer) = self.field_info(s, f, e.line)?;
                if via_pointer {
                    self.expr(s)?;
                } else {
                    self.addr(s)?;
                }
                if off != 0 {
                    self.emit(&format!("addi r1, r1, {off}"));
                }
                Ok(ft)
            }
            _ => self.err(
                e.line,
                "this can't be assigned to or have its address taken",
            ),
        }
    }

    /// Multiplies r1 by `size` (for pointer arithmetic). Keeps r2.
    fn scale(&mut self, size: i64) {
        match size {
            0 | 1 => {}
            s if s > 0 && (s as u64).is_power_of_two() => {
                self.emit(&format!("shli r1, r1, {}", s.trailing_zeros()));
            }
            s => {
                self.emit("push r2");
                self.emit(&format!("li r2, {s}"));
                self.emit("mul r1, r1, r2");
                self.emit("pop r2");
            }
        }
    }

    /// Computes an expression into r1 and returns its type.
    pub fn expr(&mut self, e: &Expr) -> Result<Type, Error> {
        if !matches!(e.kind, ExprKind::Cast(..)) && self.lookup_local_name(e).is_none() {
            if let Some(v) = self.try_const(e) {
                self.emit(&format!("li r1, {v}"));
                return Ok(Type::Int);
            }
        }
        match &e.kind {
            ExprKind::Num(v) => {
                self.emit(&format!("li r1, {v}"));
                Ok(Type::Int)
            }
            ExprKind::Str(s) => {
                let l = self.intern(s);
                self.emit(&format!("la r1, {l}"));
                Ok(Type::Ptr(Box::new(Type::Byte)))
            }
            ExprKind::Name(n) => {
                if let Some(l) = self.lookup_local(n).cloned() {
                    match &l.ty {
                        t if t.is_aggregate() => self.emit(&format!("addi r1, r13, {}", l.offset)),
                        Type::Byte => self.emit(&format!("lbu r1, {}", frame_addr(l.offset))),
                        _ => self.emit(&format!("ld r1, {}", frame_addr(l.offset))),
                    }
                    return Ok(l.ty);
                }
                if let Some((t, label)) = self.globals.get(n).cloned() {
                    self.emit(&format!("la r1, {label}"));
                    self.load(&t);
                    return Ok(t);
                }
                if let Some(f) = self.fns.get(n).cloned() {
                    self.emit(&format!("la r1, {}", f.label));
                    return Ok(Type::Fn(f.params, Box::new(f.ret)));
                }
                self.err(e.line, format!("unknown name `{n}`"))
            }
            ExprKind::Unary(op, a) => {
                self.expr(a)?;
                match op {
                    UnOp::Neg => self.emit("neg r1, r1"),
                    UnOp::Not => self.emit("sltiu r1, r1, 1"),
                    UnOp::BitNot => {
                        self.emit("neg r1, r1");
                        self.emit("addi r1, r1, -1");
                    }
                }
                Ok(Type::Int)
            }
            ExprKind::AddrOf(a) => {
                if let ExprKind::Name(n) = &a.kind {
                    if self.lookup_local(n).is_none() && !self.globals.contains_key(n) {
                        if let Some(f) = self.fns.get(n).cloned() {
                            self.emit(&format!("la r1, {}", f.label));
                            return Ok(Type::Fn(f.params, Box::new(f.ret)));
                        }
                    }
                }
                let t = self.addr(a)?;
                Ok(Type::Ptr(Box::new(t)))
            }
            ExprKind::Deref(_) | ExprKind::Index(..) | ExprKind::Field(..) => {
                let t = self.addr(e)?;
                self.load(&t);
                Ok(t)
            }
            ExprKind::Cast(a, t) => {
                self.expr(a)?;
                let t = self.resolve(t, e.line)?;
                if t == Type::Byte {
                    self.emit("andi r1, r1, 255");
                }
                Ok(t)
            }
            ExprKind::SizeOf(t) => {
                let t = self.resolve(t, e.line)?;
                let s = self.size(&t);
                self.emit(&format!("li r1, {s}"));
                Ok(Type::Int)
            }
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b, e.line),
            ExprKind::Call(callee, args) => self.call(callee, args, e.line),
        }
    }

    fn lookup_local_name(&self, e: &Expr) -> Option<&Local> {
        match &e.kind {
            ExprKind::Name(n) => self.lookup_local(n),
            _ => None,
        }
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, line: usize) -> Result<Type, Error> {
        if matches!(op, BinOp::LogAnd | BinOp::LogOr) {
            let end = self.new_label("logic");
            self.expr(a)?;
            self.emit("sltu r1, r0, r1");
            if op == BinOp::LogAnd {
                self.emit(&format!("beqz r1, {end}"));
            } else {
                self.emit(&format!("bnez r1, {end}"));
            }
            self.expr(b)?;
            self.emit("sltu r1, r0, r1");
            self.label(&end);
            return Ok(Type::Int);
        }
        let ta = self.expr(a)?;
        let tb;
        if self.is_simple(b) {
            self.emit("mov r2, r1");
            tb = self.expr(b)?;
        } else {
            self.emit("push r1");
            tb = self.expr(b)?;
            self.emit("pop r2");
        }
        self.binop_code(op, &ta, &tb, line)
    }

    /// r1 = r2 `op` r1, with pointer arithmetic scaled by element size.
    fn binop_code(&mut self, op: BinOp, ta: &Type, tb: &Type, line: usize) -> Result<Type, Error> {
        let unsigned = ta.is_pointer() || tb.is_pointer();
        let result = match op {
            BinOp::Add | BinOp::Sub => {
                match (ta.is_pointer(), tb.is_pointer()) {
                    (true, false) => {
                        let size = self.size(ta.elem().unwrap_or(&Type::Byte)) as i64;
                        self.scale(size);
                        let ins = if op == BinOp::Add { "add" } else { "sub" };
                        self.emit(&format!("{ins} r1, r2, r1"));
                        return Ok(Type::Ptr(Box::new(
                            ta.elem().cloned().unwrap_or(Type::Byte),
                        )));
                    }
                    (false, true) if op == BinOp::Add => {
                        // int + pointer: scale the int (in r2).
                        let size = self.size(tb.elem().unwrap_or(&Type::Byte)) as i64;
                        self.emit("push r1");
                        self.emit("mov r1, r2");
                        self.scale(size);
                        self.emit("pop r2");
                        self.emit("add r1, r2, r1");
                        return Ok(Type::Ptr(Box::new(
                            tb.elem().cloned().unwrap_or(Type::Byte),
                        )));
                    }
                    (true, true) if op == BinOp::Sub => {
                        self.emit("sub r1, r2, r1");
                        let size = self.size(ta.elem().unwrap_or(&Type::Byte)) as i64;
                        if size > 1 {
                            self.emit(&format!("li r2, {size}"));
                            self.emit("div r1, r1, r2");
                        }
                        return Ok(Type::Int);
                    }
                    (true, true) => return self.err(line, "can't add two pointers"),
                    _ => {}
                }
                let ins = if op == BinOp::Add { "add" } else { "sub" };
                self.emit(&format!("{ins} r1, r2, r1"));
                Type::Int
            }
            BinOp::Mul => {
                self.emit("mul r1, r2, r1");
                Type::Int
            }
            BinOp::Div => {
                self.emit("div r1, r2, r1");
                Type::Int
            }
            BinOp::Rem => {
                self.emit("rem r1, r2, r1");
                Type::Int
            }
            BinOp::And => {
                self.emit("and r1, r2, r1");
                Type::Int
            }
            BinOp::Or => {
                self.emit("or r1, r2, r1");
                Type::Int
            }
            BinOp::Xor => {
                self.emit("xor r1, r2, r1");
                Type::Int
            }
            BinOp::Shl => {
                self.emit("shl r1, r2, r1");
                Type::Int
            }
            BinOp::Shr => {
                self.emit("sar r1, r2, r1");
                Type::Int
            }
            BinOp::Eq => {
                self.emit("xor r1, r2, r1");
                self.emit("sltiu r1, r1, 1");
                Type::Int
            }
            BinOp::Ne => {
                self.emit("xor r1, r2, r1");
                self.emit("sltu r1, r0, r1");
                Type::Int
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let slt = if unsigned { "sltu" } else { "slt" };
                match op {
                    BinOp::Lt => self.emit(&format!("{slt} r1, r2, r1")),
                    BinOp::Gt => self.emit(&format!("{slt} r1, r1, r2")),
                    BinOp::Le => {
                        self.emit(&format!("{slt} r1, r1, r2"));
                        self.emit("xori r1, r1, 1");
                    }
                    _ => {
                        self.emit(&format!("{slt} r1, r2, r1"));
                        self.emit("xori r1, r1, 1");
                    }
                }
                Type::Int
            }
            BinOp::LogAnd | BinOp::LogOr => unreachable!(),
        };
        Ok(result)
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], line: usize) -> Result<Type, Error> {
        if let ExprKind::Name(n) = &callee.kind {
            let shadowed = self.lookup_local(n).is_some() || self.globals.contains_key(n);
            if !shadowed && !self.fns.contains_key(n) && INTRINSICS.contains(&n.as_str()) {
                return self.intrinsic(n, args, line);
            }
            if !shadowed {
                if let Some(f) = self.fns.get(n).cloned() {
                    if f.params.len() != args.len() {
                        return self.err(
                            line,
                            format!(
                                "`{n}` takes {} argument(s), but {} were given",
                                f.params.len(),
                                args.len()
                            ),
                        );
                    }
                    for a in args {
                        self.expr(a)?;
                        self.emit("push r1");
                    }
                    self.emit(&format!("call {}", f.label));
                    if !args.is_empty() {
                        self.emit(&format!("addi sp, sp, {}", 8 * args.len()));
                    }
                    return Ok(f.ret);
                }
                if !self.consts.contains_key(n) {
                    return self.err(line, format!("unknown function `{n}`"));
                }
            }
        }
        // A call through a function pointer.
        let ct = self.type_of(callee)?;
        for a in args {
            self.expr(a)?;
            self.emit("push r1");
        }
        self.expr(callee)?;
        self.emit("jalr lr, r1, 0");
        if !args.is_empty() {
            self.emit(&format!("addi sp, sp, {}", 8 * args.len()));
        }
        Ok(match ct {
            Type::Fn(_, ret) => *ret,
            _ => Type::Int,
        })
    }

    fn intrinsic(&mut self, name: &str, args: &[Expr], line: usize) -> Result<Type, Error> {
        let want = match name {
            "wfi" | "halt" | "rdcyc" | "core_id" => 0,
            "cpuid" | "csr_read" => 1,
            _ => 2,
        };
        if args.len() != want {
            return self.err(line, format!("`{name}` takes {want} argument(s)"));
        }
        match name {
            "wfi" => self.emit("wfi"),
            "halt" => self.emit("halt"),
            "rdcyc" => self.emit("rdcyc r1"),
            "core_id" => {
                self.emit("li r1, 2");
                self.emit("cpuid r1, r1");
            }
            "cpuid" => {
                self.expr(&args[0])?;
                self.emit("cpuid r1, r1");
            }
            "csr_read" => {
                let n = self.const_eval(&args[0])?;
                self.emit(&format!("csrr r1, {n}"));
            }
            _ => {
                let n = self.const_eval(&args[0])?;
                self.expr(&args[1])?;
                self.emit(&format!("csrw {n}, r1"));
            }
        }
        Ok(Type::Int)
    }
}

impl Default for Codegen {
    fn default() -> Self {
        Self::new()
    }
}

/// `[r13 + off]` or `[r13 - off]`.
fn frame_addr(off: i64) -> String {
    if off < 0 {
        format!("[r13 - {}]", -off)
    } else {
        format!("[r13 + {off}]")
    }
}
