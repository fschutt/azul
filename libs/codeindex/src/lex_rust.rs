//! The Rust lexer. It works on bytes, never fails and never panics: invalid UTF-8 is a run of
//! identifier bytes, an unterminated string or comment ends at the end of the file. Comments are
//! dropped except doc comments. Whitespace is dropped. The merged punctuation is only `::`, `->`,
//! `=>` and `..` (not `>>` or `<<`: they close or open two generics).

use crate::limits::Limits;
use crate::tok::*;

struct L<'a> {
    src: &'a [u8],
    i: usize,
    line: u32,
    /// The offset of the first byte of the current line.
    ls: usize,
    toks: &'a mut Vec<Tok>,
    info: LexInfo,
    max_tokens: usize,
}

impl<'a> L<'a> {
    #[inline(always)]
    fn at(&self, k: usize) -> u8 {
        match self.src.get(k) {
            Some(b) => *b,
            None => 0,
        }
    }

    #[inline(always)]
    fn push(&mut self, kind: T, start: usize, end: usize, line: u32, ls: usize) {
        let col = (start - ls).min(65535) as u16;
        self.toks.push(Tok {
            start: start as u32,
            end: end as u32,
            line,
            kind,
            ch: self.src[start],
            col,
        });
    }

    fn newline_at(&mut self, k: usize) {
        self.line += 1;
        self.ls = k + 1;
    }

    /// From `from`, the offset of the next `\n` (or the end of the source).
    fn eol(&self, from: usize) -> usize {
        let mut k = from;
        while k < self.src.len() && self.src[k] != b'\n' {
            k += 1;
        }
        k
    }

    /// A block comment that starts at `self.i` (`/*`). Nested. Returns the end offset.
    fn block_comment(&mut self) -> usize {
        let mut depth = 1u32;
        let mut k = self.i + 2;
        let n = self.src.len();
        while k < n {
            let c = self.src[k];
            if c == b'\n' {
                self.newline_at(k);
                k += 1;
            } else if c == b'*' && self.at(k + 1) == b'/' {
                depth -= 1;
                k += 2;
                if depth == 0 {
                    return k;
                }
            } else if c == b'/' && self.at(k + 1) == b'*' {
                depth += 1;
                k += 2;
            } else {
                k += 1;
            }
        }
        self.info.unterminated = true;
        n
    }

    /// A string whose opening quote is at `q`. Returns the offset after the closing quote.
    fn string(&mut self, q: usize) -> usize {
        let n = self.src.len();
        let mut k = q + 1;
        while k < n {
            match self.src[k] {
                b'"' => return k + 1,
                b'\\' => {
                    if self.at(k + 1) == b'\n' {
                        self.newline_at(k + 1);
                    }
                    k += 2;
                }
                b'\n' => {
                    self.newline_at(k);
                    k += 1;
                }
                _ => k += 1,
            }
        }
        self.info.unterminated = true;
        n
    }

    /// A raw string: `r`, `hashes` times `#`, a quote at `q`. Returns the offset after the end.
    fn raw_string(&mut self, q: usize, hashes: usize) -> usize {
        let n = self.src.len();
        let mut k = q + 1;
        while k < n {
            let c = self.src[k];
            if c == b'\n' {
                self.newline_at(k);
            } else if c == b'"' {
                let mut h = 0;
                while h < hashes && self.at(k + 1 + h) == b'#' {
                    h += 1;
                }
                if h == hashes {
                    return k + 1 + hashes;
                }
            }
            k += 1;
        }
        self.info.unterminated = true;
        n
    }

    /// At an apostrophe: a char literal (the offset after it) or a lifetime.
    fn quote(&mut self) -> (T, usize) {
        let i = self.i;
        let c1 = self.at(i + 1);
        if c1 == b'\\' {
            // '\n', '\'', '\x41', '\u{1F600}': find the closing quote within a few bytes
            let mut k = i + 2;
            let lim = (i + 14).min(self.src.len());
            if k < lim {
                k += 1; // the escaped byte
            }
            while k < lim && self.src[k] != b'\'' {
                k += 1;
            }
            if k < lim && self.src[k] == b'\'' {
                return (T::Char, k + 1);
            }
            return (T::Punct, i + 1);
        }
        if is_ident_start(c1) {
            // a char of one scalar value or a lifetime
            let mut l = 1;
            if c1 >= 0x80 {
                while self.at(i + 1 + l) & 0xC0 == 0x80 {
                    l += 1;
                }
            }
            if self.at(i + 1 + l) == b'\'' {
                return (T::Char, i + 2 + l);
            }
            let mut k = i + 1 + l;
            while is_ident_cont(self.at(k)) && k < self.src.len() {
                k += 1;
            }
            return (T::Lifetime, k);
        }
        if c1 != 0 && c1 != b'\n' && self.at(i + 2) == b'\'' {
            return (T::Char, i + 3);
        }
        (T::Punct, i + 1)
    }

    fn number(&mut self) -> usize {
        let n = self.src.len();
        let mut k = self.i;
        let c = self.src[k];
        let c1 = self.at(k + 1);
        if c == b'0' && (c1 == b'x' || c1 == b'b' || c1 == b'o') {
            k += 2;
            while k < n && (self.src[k].is_ascii_alphanumeric() || self.src[k] == b'_') {
                k += 1;
            }
            return k;
        }
        while k < n && (self.src[k].is_ascii_digit() || self.src[k] == b'_') {
            k += 1;
        }
        // a fraction: `1.5`, `1.` but not `1..2`, `1.foo()`, `x.0.1` is lexed as `0.1` which is fine
        if self.at(k) == b'.' && self.at(k + 1) != b'.' && !is_ident_start(self.at(k + 1)) {
            k += 1;
            while k < n && (self.src[k].is_ascii_digit() || self.src[k] == b'_') {
                k += 1;
            }
        }
        // an exponent
        if (self.at(k) == b'e' || self.at(k) == b'E')
            && (self.at(k + 1).is_ascii_digit()
                || ((self.at(k + 1) == b'+' || self.at(k + 1) == b'-') && self.at(k + 2).is_ascii_digit()))
        {
            k += 2;
            while k < n && (self.src[k].is_ascii_digit() || self.src[k] == b'_') {
                k += 1;
            }
        }
        // a suffix (`u8`, `f32`)
        while k < n && is_ident_cont(self.src[k]) {
            k += 1;
        }
        k
    }

    fn ident_end(&self, from: usize) -> usize {
        let mut k = from;
        let n = self.src.len();
        while k < n && is_ident_cont(self.src[k]) {
            k += 1;
        }
        k
    }
}

/// Lexes `src`. `toks` is cleared first (its allocation is reused).
pub fn lex_rust(src: &[u8], lim: &Limits, toks: &mut Vec<Tok>) -> LexInfo {
    toks.clear();
    let mut lx = L {
        src,
        i: 0,
        line: 0,
        ls: 0,
        toks,
        info: LexInfo::default(),
        max_tokens: lim.max_tokens as usize,
    };
    let max_line = lim.max_line_bytes as usize;
    let n = src.len();
    if src.starts_with(&[0xEF, 0xBB, 0xBF]) {
        lx.i = 3;
        lx.ls = 3;
    }
    if src[lx.i..].starts_with(b"#!") && lx.at(lx.i + 2) != b'[' {
        lx.i = lx.eol(lx.i);
    }
    while lx.i < n {
        let c = src[lx.i];
        if c == b'\n' {
            lx.newline_at(lx.i);
            lx.i += 1;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' || c == 0x0b || c == 0x0c {
            lx.i += 1;
            continue;
        }
        if lx.toks.len() >= lx.max_tokens {
            lx.info.tokens_capped = true;
            break;
        }
        let start = lx.i;
        if start - lx.ls > max_line {
            let e = lx.eol(start);
            let (line, ls) = (lx.line, lx.ls);
            lx.push(T::Junk, start, e, line, ls);
            lx.info.long_lines += 1;
            lx.i = e;
            continue;
        }
        let (line, ls) = (lx.line, lx.ls);
        match c {
            b'/' if lx.at(start + 1) == b'/' => {
                let e = lx.eol(start);
                let c2 = lx.at(start + 2);
                if c2 == b'/' && lx.at(start + 3) != b'/' {
                    lx.push(T::DocOuter, start, e, line, ls);
                } else if c2 == b'!' {
                    lx.push(T::DocInner, start, e, line, ls);
                }
                lx.i = e;
            }
            b'/' if lx.at(start + 1) == b'*' => {
                let e = lx.block_comment();
                let c2 = lx.at(start + 2);
                let c3 = lx.at(start + 3);
                if c2 == b'*' && c3 != b'*' && c3 != b'/' {
                    lx.push(T::DocOuter, start, e, line, ls);
                } else if c2 == b'!' {
                    lx.push(T::DocInner, start, e, line, ls);
                }
                lx.i = e;
            }
            b'"' => {
                let e = lx.string(start);
                lx.push(T::Str, start, e, line, ls);
                lx.i = e;
            }
            b'\'' => {
                let (kind, e) = lx.quote();
                lx.push(kind, start, e, line, ls);
                lx.i = e;
            }
            b'0'..=b'9' => {
                let e = lx.number();
                lx.push(T::Num, start, e, line, ls);
                lx.i = e;
            }
            _ if is_ident_start(c) => {
                // string prefixes: r"..", r#".."#, b"..", b'.', br"..", c"..", cr"..", and raw identifiers r#name
                let c1 = lx.at(start + 1);
                let mut handled = false;
                if (c == b'r' || c == b'b' || c == b'c') && (c1 == b'"' || c1 == b'#' || c1 == b'\'' || c1 == b'r') {
                    let mut p = start + 1;
                    let mut raw = c == b'r';
                    if (c == b'b' || c == b'c') && lx.at(p) == b'r' {
                        raw = true;
                        p += 1;
                    }
                    if raw {
                        let mut h = 0;
                        while lx.at(p + h) == b'#' {
                            h += 1;
                        }
                        if lx.at(p + h) == b'"' {
                            let e = lx.raw_string(p + h, h);
                            lx.push(T::Str, start, e, line, ls);
                            lx.i = e;
                            handled = true;
                        } else if c == b'r' && h == 1 && is_ident_start(lx.at(p + 1)) {
                            let e = lx.ident_end(p + 1);
                            lx.push(T::Ident, start, e, line, ls);
                            lx.i = e;
                            handled = true;
                        }
                    } else if lx.at(p) == b'"' {
                        let e = lx.string(p);
                        lx.push(T::Str, start, e, line, ls);
                        lx.i = e;
                        handled = true;
                    } else if c == b'b' && lx.at(p) == b'\'' {
                        lx.i = p;
                        let (kind, e) = lx.quote();
                        if kind == T::Char {
                            lx.push(T::Char, start, e, line, ls);
                            lx.i = e;
                            handled = true;
                        } else {
                            lx.i = start;
                        }
                    }
                }
                if !handled {
                    let e = lx.ident_end(start);
                    lx.push(T::Ident, start, e, line, ls);
                    lx.i = e;
                }
            }
            b':' if lx.at(start + 1) == b':' => {
                lx.push(T::PathSep, start, start + 2, line, ls);
                lx.i = start + 2;
            }
            b'-' if lx.at(start + 1) == b'>' => {
                lx.push(T::Arrow, start, start + 2, line, ls);
                lx.i = start + 2;
            }
            b'=' if lx.at(start + 1) == b'>' => {
                lx.push(T::FatArrow, start, start + 2, line, ls);
                lx.i = start + 2;
            }
            b'.' if lx.at(start + 1) == b'.' => {
                let mut e = start + 2;
                if lx.at(e) == b'=' || lx.at(e) == b'.' {
                    e += 1;
                }
                lx.push(T::DotDot, start, e, line, ls);
                lx.i = e;
            }
            0..=0x1f | 0x7f => {
                lx.push(T::Junk, start, start + 1, line, ls);
                lx.i = start + 1;
            }
            _ => {
                lx.push(T::Punct, start, start + 1, line, ls);
                lx.i = start + 1;
            }
        }
    }
    let mut info = lx.info;
    info.lines = if n == 0 { 0 } else { lx.line + if src[n - 1] == b'\n' { 0 } else { 1 } };
    info
}

#[cfg(test)]
#[path = "lex_rust_test.rs"]
mod tests;
