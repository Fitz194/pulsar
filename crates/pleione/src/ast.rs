//! The syntax tree the parser builds.

#[derive(Clone, Debug)]
pub enum TypeExpr {
    Int,
    Byte,
    Void,
    Ptr(Box<TypeExpr>),
    Array(Box<TypeExpr>, Box<Expr>),
    Named(String),
    Fn(Vec<TypeExpr>, Box<TypeExpr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LogAnd,
    LogOr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Num(i64),
    Str(Vec<u8>),
    Name(String),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Field(Box<Expr>, String),
    Cast(Box<Expr>, TypeExpr),
    SizeOf(TypeExpr),
    AddrOf(Box<Expr>),
    Deref(Box<Expr>),
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Var(String, TypeExpr, Option<Expr>, usize),
    Assign(Expr, Option<BinOp>, Expr),
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
    For(
        Option<Box<Stmt>>,
        Option<Expr>,
        Option<Box<Stmt>>,
        Box<Stmt>,
    ),
    Return(Option<Expr>, usize),
    Break(usize),
    Continue(usize),
    Block(Vec<Stmt>),
    Asm(String),
}

#[derive(Clone, Debug)]
pub enum Init {
    Expr(Expr),
    List(Vec<Expr>),
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
}

#[derive(Clone, Debug)]
pub enum Item {
    Const(String, Expr),
    Global(String, TypeExpr, Option<Init>, usize),
    Struct(String, Vec<(String, TypeExpr)>, usize),
    Fn(String, Vec<Param>, TypeExpr, Vec<Stmt>, usize),
    ExternVar(String, TypeExpr),
    ExternFn(String, Vec<Param>, TypeExpr),
    Asm(String),
    /// `embed NAME = "program.s" at ADDR;`
    Embed(String, String, Expr, usize),
}

/// One source file's items, with its name for error messages.
#[derive(Clone, Debug)]
pub struct Unit {
    pub file: String,
    pub items: Vec<Item>,
}
