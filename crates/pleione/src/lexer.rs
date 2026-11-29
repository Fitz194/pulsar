//! Turns Pleione source text into tokens.

use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Str(Vec<u8>),
    /// A punctuation mark or operator, such as `+=` or `{`.
    P(&'static str),
    /// The raw text of an `asm { ... }` block.
    Asm(String),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub line: usize,
}

/// Longest operators first, so `<<=` wins over `<<` and `<`.
const PUNCT: &[&str] = &[
    "<<=", ">>=", "->", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=", "-=", "*=", "/=",
    "%=", "&=", "|=", "^=", "(", ")", "{", "}", "[", "]", ",", ";", ":", ".", "+", "-", "*", "/",
    "%", "&", "|", "^", "~", "!", "<", ">", "=",
];

fn escape(c: u8) -> Option<u8> {
    Some(match c {
        b'n' => b'\n',
        b't' => b'\t',
        b'r' => b'\r',
        b'0' => 0,
        b'\\' => b'\\',
        b'\'' => b'\'',
        b'"' => b'"',
        _ => return None,
    })
}

pub fn lex(file: &str, src: &str) -> Result<Vec<Token>, Error> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut line = 1;
    let mut out = Vec::new();
    let err = |line: usize, msg: String| Error {
        file: file.to_string(),
        line,
        msg,
    };

    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            i += 2;
            while i < b.len() && !b[i..].starts_with(b"*/") {
                if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        let start_line = line;
        if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &src[s..i];
            // `asm {` starts a raw block that ends at a line holding just `}`.
            if word == "asm" {
                let mut j = i;
                while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                    j += 1;
                }
                if j < b.len() && b[j] == b'{' {
                    j += 1;
                    let body_start = j;
                    let mut body_end = None;
                    let mut k = j;
                    while k < b.len() {
                        if b[k] == b'\n' {
                            line += 1;
                            let rest = &src[k + 1..];
                            let next_line = rest.split('\n').next().unwrap_or("");
                            if next_line.trim() == "}" {
                                body_end = Some(k);
                                k += 1 + next_line.len();
                                break;
                            }
                        }
                        k += 1;
                    }
                    let end = body_end.ok_or_else(|| {
                        err(
                            start_line,
                            "unterminated asm block: end it with `}` on its own line".into(),
                        )
                    })?;
                    out.push(Token {
                        tok: Tok::Asm(src[body_start..end].to_string()),
                        line: start_line,
                    });
                    i = k;
                    continue;
                }
            }
            out.push(Token {
                tok: Tok::Ident(word.to_string()),
                line,
            });
            continue;
        }
        if c.is_ascii_digit() {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let text: String = src[s..i].chars().filter(|&c| c != '_').collect();
            let lower = text.to_ascii_lowercase();
            let v = if let Some(h) = lower.strip_prefix("0x") {
                u64::from_str_radix(h, 16)
            } else if let Some(bin) = lower.strip_prefix("0b") {
                u64::from_str_radix(bin, 2)
            } else {
                lower.parse::<u64>()
            }
            .map_err(|_| err(line, format!("bad number `{text}`")))?;
            out.push(Token {
                tok: Tok::Int(v as i64),
                line,
            });
            continue;
        }
        if c == b'\'' {
            let (v, len) = match (b.get(i + 1), b.get(i + 2), b.get(i + 3)) {
                (Some(b'\\'), Some(&e), Some(b'\'')) => (
                    escape(e)
                        .ok_or_else(|| err(line, format!("unknown escape `\\{}`", e as char)))?,
                    4,
                ),
                (Some(&ch), Some(b'\''), _) => (ch, 3),
                _ => return Err(err(line, "bad character literal".into())),
            };
            out.push(Token {
                tok: Tok::Int(v as i64),
                line,
            });
            i += len;
            continue;
        }
        if c == b'"' {
            i += 1;
            let mut s = Vec::new();
            loop {
                match b.get(i) {
                    None => return Err(err(start_line, "unterminated string".into())),
                    Some(b'"') => {
                        i += 1;
                        break;
                    }
                    Some(b'\\') => {
                        let e = *b.get(i + 1).unwrap_or(&b'\\');
                        s.push(escape(e).ok_or_else(|| {
                            err(line, format!("unknown escape `\\{}`", e as char))
                        })?);
                        i += 2;
                    }
                    Some(&ch) => {
                        if ch == b'\n' {
                            line += 1;
                        }
                        s.push(ch);
                        i += 1;
                    }
                }
            }
            out.push(Token {
                tok: Tok::Str(s),
                line: start_line,
            });
            continue;
        }
        match PUNCT.iter().find(|p| b[i..].starts_with(p.as_bytes())) {
            Some(p) => {
                out.push(Token {
                    tok: Tok::P(p),
                    line,
                });
                i += p.len();
            }
            None => return Err(err(line, format!("unexpected character `{}`", c as char))),
        }
    }
    out.push(Token {
        tok: Tok::Eof,
        line,
    });
    Ok(out)
}
