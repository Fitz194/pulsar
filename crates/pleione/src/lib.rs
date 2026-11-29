//! # Pleione
//!
//! A small compiled language for the Pulsar D. MaiaOS is written in it.
//!
//! In Greek myth Pleione is the mother of the seven Pleiades, Maia among them,
//! so she's the language that gives birth to MaiaOS.
//!
//! ```text
//! const CONSOLE = 0xF0000000;
//!
//! struct Point { x: int; y: int; }
//!
//! var origin: Point;
//!
//! fn putc(c: int) {
//!     var out: *byte = CONSOLE as *byte;
//!     *out = c as byte;
//! }
//!
//! fn print(s: *byte) {
//!     while (*s != 0) {
//!         putc(*s);
//!         s = s + 1;
//!     }
//! }
//!
//! fn main() {
//!     print("Hello from Pleione!\n");
//! }
//! ```
//!
//! ## The language
//!
//! * **Types:** `int` (64-bit, signed), `byte` (8-bit, unsigned), pointers
//!   `*T`, arrays `[N]T`, `struct`s and function pointers `fn(int) -> int`.
//! * **Declarations:** `const NAME = value;`, `var name: type = value;`
//!   (globals and locals), `struct Name { field: type; ... }`,
//!   `fn name(a: int, b: *byte) -> int { ... }`.
//! * **Statements:** `if`/`else`, `while`, `for (init; cond; step)`, `break`,
//!   `continue`, `return`, assignments (`=`, `+=`, `-=`, `*=`, `/=`, `%=`,
//!   `&=`, `|=`, `^=`, `<<=`, `>>=`).
//! * **Expressions:** the usual C operators and precedence, `&x`, `*p`,
//!   `a[i]`, `s.field` (which also works through a pointer), `x as type`,
//!   `sizeof(type)`, `"strings"`, `'c'`, `true`, `false`, `null`.
//! * **Built-ins:** `wfi()`, `halt()`, `rdcyc()`, `cpuid(leaf)`, `core_id()`,
//!   `csr_read(n)`, `csr_write(n, value)`.
//! * **Assembly:** `asm("wfi");` inside a function, or an `asm { ... }` block
//!   (ending with `}` on a line of its own) for raw assembly, such as sprite
//!   art with `.pixels`. `extern var name: type;` refers to a label defined in
//!   assembly.
//! * If the program has `fn core1_main()`, core 1 starts there at boot.
//!
//! A program can be split over several files; they share one set of names.

pub mod ast;
pub mod codegen;
pub mod lexer;
pub mod parser;

use std::fmt;
use std::path::{Path, PathBuf};

/// A compile error, tied to a file and line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub file: String,
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.file, self.line, self.msg)
    }
}

impl std::error::Error for Error {}

/// Parses one source file.
pub fn parse(file: &str, src: &str) -> Result<ast::Unit, Error> {
    let toks = lexer::lex(file, src)?;
    let items = parser::Parser::new(file, toks).unit()?;
    Ok(ast::Unit {
        file: file.to_string(),
        items,
    })
}

/// Compiles source files (name, text) into Pulsar assembly.
pub fn compile(sources: &[(String, String)]) -> Result<String, Error> {
    let units = sources
        .iter()
        .map(|(f, s)| parse(f, s))
        .collect::<Result<Vec<_>, _>>()?;
    codegen::Codegen::new().program(&units)
}

/// The `.ple` files to compile for a path: the file itself, or every `.ple`
/// file in a directory (in name order).
pub fn source_files(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    if path.is_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ple"))
            .collect();
        files.sort();
        Ok(files)
    } else {
        Ok(vec![path.to_path_buf()])
    }
}

/// Compiles a `.ple` file or a directory of them into Pulsar assembly.
pub fn compile_path(path: &Path) -> Result<String, String> {
    let files = source_files(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    if files.is_empty() {
        return Err(format!("no .ple files in {}", path.display()));
    }
    let mut sources = Vec::new();
    for f in files {
        let text =
            std::fs::read_to_string(&f).map_err(|e| format!("can't read {}: {e}", f.display()))?;
        sources.push((f.display().to_string(), text));
    }
    compile(&sources).map_err(|e| e.to_string())
}

/// Compiles and assembles a `.ple` file or directory into a loadable image.
pub fn build_path(path: &Path) -> Result<pulsar_asm::Image, String> {
    let asm = compile_path(path)?;
    pulsar_asm::assemble(&asm).map_err(|e| {
        let line = asm
            .lines()
            .nth(e.line.saturating_sub(1))
            .unwrap_or("")
            .trim();
        format!("assembling the compiled program failed: {e}\n    {line}")
    })
}
