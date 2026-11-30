//! Builds a syntax tree from tokens (recursive descent with operator
//! precedence).

use crate::ast::*;
use crate::lexer::{Tok, Token};
use crate::Error;

pub struct Parser<'a> {
    toks: Vec<Token>,
    pos: usize,
    file: &'a str,
}

/// Binary operators from lowest to highest precedence.
const LEVELS: &[&[(&str, BinOp)]] = &[
    &[("||", BinOp::LogOr)],
    &[("&&", BinOp::LogAnd)],
    &[("|", BinOp::Or)],
    &[("^", BinOp::Xor)],
    &[("&", BinOp::And)],
    &[("==", BinOp::Eq), ("!=", BinOp::Ne)],
    &[
        ("<", BinOp::Lt),
        ("<=", BinOp::Le),
        (">", BinOp::Gt),
        (">=", BinOp::Ge),
    ],
    &[("<<", BinOp::Shl), (">>", BinOp::Shr)],
    &[("+", BinOp::Add), ("-", BinOp::Sub)],
    &[("*", BinOp::Mul), ("/", BinOp::Div), ("%", BinOp::Rem)],
];

const ASSIGN_OPS: &[(&str, Option<BinOp>)] = &[
    ("=", None),
    ("+=", Some(BinOp::Add)),
    ("-=", Some(BinOp::Sub)),
    ("*=", Some(BinOp::Mul)),
    ("/=", Some(BinOp::Div)),
    ("%=", Some(BinOp::Rem)),
    ("&=", Some(BinOp::And)),
    ("|=", Some(BinOp::Or)),
    ("^=", Some(BinOp::Xor)),
    ("<<=", Some(BinOp::Shl)),
    (">>=", Some(BinOp::Shr)),
];

impl<'a> Parser<'a> {
    pub fn new(file: &'a str, toks: Vec<Token>) -> Self {
        Parser { toks, pos: 0, file }
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }

    fn line(&self) -> usize {
        self.toks[self.pos].line
    }

    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].tok.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error {
            file: self.file.to_string(),
            line: self.line(),
            msg: msg.into(),
        })
    }

    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::P(q) if *q == p)
    }

    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == w)
    }

    fn eat(&mut self, p: &str) -> bool {
        if self.is(p) {
            self.next();
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if self.is_word(w) {
            self.next();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, p: &str) -> Result<(), Error> {
        if self.eat(p) {
            Ok(())
        } else {
            let found = describe(self.peek());
            self.err(format!("expected `{p}`, found {found}"))
        }
    }

    fn ident(&mut self) -> Result<String, Error> {
        match self.next() {
            Tok::Ident(s) if !is_keyword(&s) => Ok(s),
            t => {
                self.pos -= 1;
                self.err(format!("expected a name, found {}", describe(&t)))
            }
        }
    }

    pub fn unit(mut self) -> Result<Vec<Item>, Error> {
        let mut items = Vec::new();
        while *self.peek() != Tok::Eof {
            items.push(self.item()?);
        }
        Ok(items)
    }

    fn item(&mut self) -> Result<Item, Error> {
        let line = self.line();
        if let Tok::Asm(text) = self.peek().clone() {
            self.next();
            return Ok(Item::Asm(text));
        }
        if self.eat_word("const") {
            let name = self.ident()?;
            self.expect("=")?;
            let e = self.expr()?;
            self.expect(";")?;
            return Ok(Item::Const(name, e));
        }
        if self.eat_word("var") {
            let name = self.ident()?;
            self.expect(":")?;
            let ty = self.ty()?;
            let init = if self.eat("=") {
                Some(if self.eat("{") {
                    let mut list = Vec::new();
                    while !self.eat("}") {
                        list.push(self.expr()?);
                        if !self.eat(",") {
                            self.expect("}")?;
                            break;
                        }
                    }
                    Init::List(list)
                } else {
                    Init::Expr(self.expr()?)
                })
            } else {
                None
            };
            self.expect(";")?;
            return Ok(Item::Global(name, ty, init, line));
        }
        if self.eat_word("struct") {
            let name = self.ident()?;
            self.expect("{")?;
            let mut fields = Vec::new();
            while !self.eat("}") {
                let f = self.ident()?;
                self.expect(":")?;
                let t = self.ty()?;
                fields.push((f, t));
                if !self.eat(";") && !self.eat(",") {
                    self.expect("}")?;
                    break;
                }
            }
            return Ok(Item::Struct(name, fields, line));
        }
        if self.eat_word("extern") {
            if self.eat_word("var") {
                let name = self.ident()?;
                self.expect(":")?;
                let ty = self.ty()?;
                self.expect(";")?;
                return Ok(Item::ExternVar(name, ty));
            }
            if self.eat_word("fn") {
                let name = self.ident()?;
                let (params, ret) = self.signature()?;
                self.expect(";")?;
                return Ok(Item::ExternFn(name, params, ret));
            }
            return self.err("expected `var` or `fn` after `extern`");
        }
        if self.eat_word("embed") {
            let name = self.ident()?;
            self.expect("=")?;
            let path = match self.peek().clone() {
                Tok::Str(bytes) => {
                    self.next();
                    String::from_utf8_lossy(&bytes).into_owned()
                }
                _ => return self.err("expected the program's file name, like \"pong.s\""),
            };
            if !self.eat_word("at") {
                return self.err("expected `at` and the address the program runs at");
            }
            let addr = self.expr()?;
            self.expect(";")?;
            return Ok(Item::Embed(name, path, addr, line));
        }
        if self.eat_word("fn") {
            let name = self.ident()?;
            let (params, ret) = self.signature()?;
            let body = self.block()?;
            return Ok(Item::Fn(name, params, ret, body, line));
        }
        let found = describe(self.peek());
        self.err(format!(
            "expected `fn`, `var`, `const`, `struct`, `extern`, `embed` or `asm`, found {found}"
        ))
    }

    fn signature(&mut self) -> Result<(Vec<Param>, TypeExpr), Error> {
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.eat(")") {
            let name = self.ident()?;
            self.expect(":")?;
            let ty = self.ty()?;
            params.push(Param { name, ty });
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        let ret = if self.eat("->") {
            self.ty()?
        } else {
            TypeExpr::Void
        };
        Ok((params, ret))
    }

    fn ty(&mut self) -> Result<TypeExpr, Error> {
        if self.eat("*") {
            return Ok(TypeExpr::Ptr(Box::new(self.ty()?)));
        }
        if self.eat("[") {
            let n = self.expr()?;
            self.expect("]")?;
            return Ok(TypeExpr::Array(Box::new(self.ty()?), Box::new(n)));
        }
        if self.eat_word("int") {
            return Ok(TypeExpr::Int);
        }
        if self.eat_word("byte") {
            return Ok(TypeExpr::Byte);
        }
        if self.eat_word("fn") {
            self.expect("(")?;
            let mut args = Vec::new();
            while !self.eat(")") {
                args.push(self.ty()?);
                if !self.eat(",") {
                    self.expect(")")?;
                    break;
                }
            }
            let ret = if self.eat("->") {
                self.ty()?
            } else {
                TypeExpr::Void
            };
            return Ok(TypeExpr::Fn(args, Box::new(ret)));
        }
        Ok(TypeExpr::Named(self.ident()?))
    }

    fn block(&mut self) -> Result<Vec<Stmt>, Error> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat("}") {
            if *self.peek() == Tok::Eof {
                return self.err("missing `}`");
            }
            out.push(self.stmt()?);
        }
        Ok(out)
    }

    fn stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.line();
        if let Tok::Asm(text) = self.peek().clone() {
            self.next();
            return Ok(Stmt::Asm(text));
        }
        if self.is("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        if self.is_word("var") {
            let s = self.var_stmt()?;
            self.expect(";")?;
            return Ok(s);
        }
        if self.eat_word("if") {
            let cond = self.paren_expr()?;
            let then = Box::new(self.stmt()?);
            let els = if self.eat_word("else") {
                Some(Box::new(self.stmt()?))
            } else {
                None
            };
            return Ok(Stmt::If(cond, then, els));
        }
        if self.eat_word("while") {
            let cond = self.paren_expr()?;
            return Ok(Stmt::While(cond, Box::new(self.stmt()?)));
        }
        if self.eat_word("for") {
            self.expect("(")?;
            let init = if self.is(";") {
                None
            } else if self.is_word("var") {
                Some(Box::new(self.var_stmt()?))
            } else {
                Some(Box::new(self.simple_stmt()?))
            };
            self.expect(";")?;
            let cond = if self.is(";") {
                None
            } else {
                Some(self.expr()?)
            };
            self.expect(";")?;
            let step = if self.is(")") {
                None
            } else {
                Some(Box::new(self.simple_stmt()?))
            };
            self.expect(")")?;
            return Ok(Stmt::For(init, cond, step, Box::new(self.stmt()?)));
        }
        if self.eat_word("return") {
            let e = if self.is(";") {
                None
            } else {
                Some(self.expr()?)
            };
            self.expect(";")?;
            return Ok(Stmt::Return(e, line));
        }
        if self.eat_word("break") {
            self.expect(";")?;
            return Ok(Stmt::Break(line));
        }
        if self.eat_word("continue") {
            self.expect(";")?;
            return Ok(Stmt::Continue(line));
        }
        if self.is_word("asm") && matches!(self.peek_at(1), Tok::P("(")) {
            self.next();
            self.next();
            let text = match self.next() {
                Tok::Str(s) => String::from_utf8_lossy(&s).into_owned(),
                _ => return self.err("asm(...) takes a string"),
            };
            self.expect(")")?;
            self.expect(";")?;
            return Ok(Stmt::Asm(text));
        }
        let s = self.simple_stmt()?;
        self.expect(";")?;
        Ok(s)
    }

    fn var_stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.line();
        self.next(); // var
        let name = self.ident()?;
        self.expect(":")?;
        let ty = self.ty()?;
        let init = if self.eat("=") {
            Some(self.expr()?)
        } else {
            None
        };
        Ok(Stmt::Var(name, ty, init, line))
    }

    /// An assignment or an expression (without the `;`).
    fn simple_stmt(&mut self) -> Result<Stmt, Error> {
        let lhs = self.expr()?;
        for &(p, op) in ASSIGN_OPS {
            if self.eat(p) {
                let rhs = self.expr()?;
                return Ok(Stmt::Assign(lhs, op, rhs));
            }
        }
        Ok(Stmt::Expr(lhs))
    }

    fn paren_expr(&mut self) -> Result<Expr, Error> {
        self.expect("(")?;
        let e = self.expr()?;
        self.expect(")")?;
        Ok(e)
    }

    pub fn expr(&mut self) -> Result<Expr, Error> {
        self.binary(0)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, Error> {
        if level == LEVELS.len() {
            return self.cast();
        }
        let mut lhs = self.binary(level + 1)?;
        'outer: loop {
            for &(p, op) in LEVELS[level] {
                if self.is(p) {
                    let line = self.line();
                    self.next();
                    let rhs = self.binary(level + 1)?;
                    lhs = Expr {
                        kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                        line,
                    };
                    continue 'outer;
                }
            }
            return Ok(lhs);
        }
    }

    fn cast(&mut self) -> Result<Expr, Error> {
        let mut e = self.unary()?;
        while self.is_word("as") {
            let line = self.line();
            self.next();
            let ty = self.ty()?;
            e = Expr {
                kind: ExprKind::Cast(Box::new(e), ty),
                line,
            };
        }
        Ok(e)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        let line = self.line();
        let wrap = |kind| Expr { kind, line };
        if self.eat("-") {
            return Ok(wrap(ExprKind::Unary(UnOp::Neg, Box::new(self.unary()?))));
        }
        if self.eat("!") {
            return Ok(wrap(ExprKind::Unary(UnOp::Not, Box::new(self.unary()?))));
        }
        if self.eat("~") {
            return Ok(wrap(ExprKind::Unary(UnOp::BitNot, Box::new(self.unary()?))));
        }
        if self.eat("&") {
            return Ok(wrap(ExprKind::AddrOf(Box::new(self.unary()?))));
        }
        if self.eat("*") {
            return Ok(wrap(ExprKind::Deref(Box::new(self.unary()?))));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut e = self.primary()?;
        loop {
            let line = self.line();
            if self.eat("(") {
                let mut args = Vec::new();
                while !self.eat(")") {
                    args.push(self.expr()?);
                    if !self.eat(",") {
                        self.expect(")")?;
                        break;
                    }
                }
                e = Expr {
                    kind: ExprKind::Call(Box::new(e), args),
                    line,
                };
            } else if self.eat("[") {
                let i = self.expr()?;
                self.expect("]")?;
                e = Expr {
                    kind: ExprKind::Index(Box::new(e), Box::new(i)),
                    line,
                };
            } else if self.eat(".") || self.eat("->") {
                let f = self.ident()?;
                e = Expr {
                    kind: ExprKind::Field(Box::new(e), f),
                    line,
                };
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let line = self.line();
        let kind = match self.next() {
            Tok::Int(v) => ExprKind::Num(v),
            Tok::Str(s) => ExprKind::Str(s),
            Tok::P("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                return Ok(e);
            }
            Tok::Ident(w) if w == "true" => ExprKind::Num(1),
            Tok::Ident(w) if w == "false" || w == "null" => ExprKind::Num(0),
            Tok::Ident(w) if w == "sizeof" => {
                self.expect("(")?;
                let t = self.ty()?;
                self.expect(")")?;
                ExprKind::SizeOf(t)
            }
            Tok::Ident(w) if !is_keyword(&w) => ExprKind::Name(w),
            t => {
                self.pos -= 1;
                return self.err(format!("expected a value, found {}", describe(&t)));
            }
        };
        Ok(Expr { kind, line })
    }
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "fn" | "var"
            | "const"
            | "struct"
            | "if"
            | "else"
            | "while"
            | "for"
            | "return"
            | "break"
            | "continue"
            | "as"
            | "sizeof"
            | "extern"
            | "embed"
            | "asm"
            | "int"
            | "byte"
            | "true"
            | "false"
            | "null"
    )
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => format!("`{s}`"),
        Tok::Int(v) => format!("`{v}`"),
        Tok::Str(_) => "a string".into(),
        Tok::P(p) => format!("`{p}`"),
        Tok::Asm(_) => "an asm block".into(),
        Tok::Eof => "the end of the file".into(),
    }
}
