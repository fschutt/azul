//! The Go lexer. Same rules as the Rust lexer: bytes in, tokens out, never a panic. Every comment
//! is a `DocOuter` token (the scanner decides which ones document a declaration). Strings,
//! raw strings and runes are single tokens. Merged punctuation: `...` (as `DotDot`) and `:=` (`Define`).

use crate::limits::Limits;
use crate::tok::*;

struct L<'a> {
    src: &'a [u8],
    line: u32,
    ls: usize,
    info: LexInfo,
}

impl<'a> L<'a> {
    #[inline(always)]
    fn at(&self, k: usize) -> u8 {
        match self.src.get(k) {
            Some(b) => *b,
            None => 0,
        }
    }

    fn eol(&self, from: usize) -> usize {
        let mut k = from;
        while k < self.src.len() && self.src[k] != b'\n' {
            k += 1;
        }
        k
    }
}

/// Lexes `src`. `toks` is cleared first.
pub fn lex_go(src: &[u8], lim: &Limits, toks: &mut Vec<Tok>) -> LexInfo {
    toks.clear();
    let n = src.len();
    let mut lx = L { src, line: 0, ls: 0, info: LexInfo::default() };
    let max_line = lim.max_line_bytes as usize;
    let max_tokens = lim.max_tokens as usize;
    let mut i = 0usize;
    if src.starts_with(&[0xEF, 0xBB, 0xBF]) {
        i = 3;
        lx.ls = 3;
    }
    macro_rules! push {
        ($kind:expr, $s:expr, $e:expr, $line:expr, $ls:expr) => {
            toks.push(Tok { start: $s as u32, end: $e as u32, line: $line, kind: $kind, ch: src[$s], col: ($s - $ls).min(65535) as u16 })
        };
    }
    while i < n {
        let c = src[i];
        if c == b'\n' {
            lx.line += 1;
            i += 1;
            lx.ls = i;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' || c == 0x0b || c == 0x0c {
            i += 1;
            continue;
        }
        if toks.len() >= max_tokens {
            lx.info.tokens_capped = true;
            break;
        }
        let start = i;
        let (line, ls) = (lx.line, lx.ls);
        if start - ls > max_line {
            let e = lx.eol(start);
            push!(T::Junk, start, e, line, ls);
            lx.info.long_lines += 1;
            i = e;
            continue;
        }
        match c {
            b'/' if lx.at(start + 1) == b'/' => {
                let e = lx.eol(start);
                push!(T::DocOuter, start, e, line, ls);
                i = e;
            }
            b'/' if lx.at(start + 1) == b'*' => {
                let mut k = start + 2;
                let mut closed = false;
                while k < n {
                    if src[k] == b'\n' {
                        lx.line += 1;
                        lx.ls = k + 1;
                    } else if src[k] == b'*' && lx.at(k + 1) == b'/' {
                        k += 2;
                        closed = true;
                        break;
                    }
                    k += 1;
                }
                if !closed {
                    lx.info.unterminated = true;
                }
                push!(T::DocOuter, start, k, line, ls);
                i = k;
            }
            b'"' => {
                // an interpreted string ends at the closing quote or at the end of the line
                let mut k = start + 1;
                while k < n {
                    match src[k] {
                        b'"' => {
                            k += 1;
                            break;
                        }
                        b'\\' => k += 2,
                        b'\n' => break,
                        _ => k += 1,
                    }
                }
                let k = k.min(n);
                push!(T::Str, start, k, line, ls);
                i = k;
            }
            b'`' => {
                let mut k = start + 1;
                let mut closed = false;
                while k < n {
                    if src[k] == b'`' {
                        k += 1;
                        closed = true;
                        break;
                    }
                    if src[k] == b'\n' {
                        lx.line += 1;
                        lx.ls = k + 1;
                    }
                    k += 1;
                }
                if !closed {
                    lx.info.unterminated = true;
                }
                push!(T::Str, start, k, line, ls);
                i = k;
            }
            b'\'' => {
                let mut k = start + 1;
                let lim_k = (start + 16).min(n);
                while k < lim_k {
                    match src[k] {
                        b'\'' => {
                            k += 1;
                            break;
                        }
                        b'\\' => k += 2,
                        b'\n' => break,
                        _ => k += 1,
                    }
                }
                let k = k.min(n);
                push!(T::Char, start, k, line, ls);
                i = k;
            }
            b'0'..=b'9' => {
                let mut k = start;
                while k < n && (src[k].is_ascii_alphanumeric() || src[k] == b'_' || src[k] == b'.' || ((src[k] == b'+' || src[k] == b'-') && matches!(src[k - 1], b'e' | b'E' | b'p' | b'P'))) {
                    if src[k] == b'.' && lx.at(k + 1) == b'.' {
                        break;
                    }
                    k += 1;
                }
                push!(T::Num, start, k, line, ls);
                i = k;
            }
            b'.' if lx.at(start + 1).is_ascii_digit() => {
                let mut k = start + 1;
                while k < n && (src[k].is_ascii_alphanumeric() || src[k] == b'_') {
                    k += 1;
                }
                push!(T::Num, start, k, line, ls);
                i = k;
            }
            b'.' if lx.at(start + 1) == b'.' && lx.at(start + 2) == b'.' => {
                push!(T::DotDot, start, start + 3, line, ls);
                i = start + 3;
            }
            b':' if lx.at(start + 1) == b'=' => {
                push!(T::Define, start, start + 2, line, ls);
                i = start + 2;
            }
            0..=0x1f | 0x7f => {
                push!(T::Junk, start, start + 1, line, ls);
                i = start + 1;
            }
            _ if is_ident_start(c) => {
                let mut k = start + 1;
                while k < n && is_ident_cont(src[k]) {
                    k += 1;
                }
                push!(T::Ident, start, k, line, ls);
                i = k;
            }
            _ => {
                push!(T::Punct, start, start + 1, line, ls);
                i = start + 1;
            }
        }
    }
    let mut info = lx.info;
    info.lines = if n == 0 { 0 } else { lx.line + if src[n - 1] == b'\n' { 0 } else { 1 } };
    info
}

#[cfg(test)]
#[path = "lex_go_test.rs"]
mod tests;
