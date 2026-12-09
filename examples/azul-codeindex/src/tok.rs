//! The token of both lexers. 16 bytes. The text is not kept: a token is a range of the source.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum T {
    Ident = 1,
    Lifetime,
    Str,
    Char,
    Num,
    /// One punctuation byte (`ch`). Brackets are `( ) [ ] { }`.
    Punct,
    /// `::`
    PathSep,
    /// `->`
    Arrow,
    /// `=>`
    FatArrow,
    /// `..`, `..=` and `...`
    DotDot,
    /// A doc comment that documents the item after it (`///`, `/** */`). Go: every comment.
    DocOuter,
    /// Go: `:=`
    Define,
    /// A doc comment that documents the item it sits in (`//!`, `/*! */`).
    DocInner,
    /// The rest of a line longer than the cap, or a byte that belongs to no token.
    Junk,
}

#[derive(Clone, Copy, Debug)]
pub struct Tok {
    pub start: u32,
    pub end: u32,
    /// The 0-based line of the first byte.
    pub line: u32,
    pub kind: T,
    /// The first byte of the token.
    pub ch: u8,
    /// The byte column of the first byte on its line (up to 65535).
    pub col: u16,
}

/// What the lexer says about the file besides its tokens.
#[derive(Clone, Copy, Debug, Default)]
pub struct LexInfo {
    /// The number of lines (a last line without a newline counts).
    pub lines: u32,
    /// The number of lines longer than the cap.
    pub long_lines: u32,
    /// The token cap was reached; the rest of the file is not scanned.
    pub tokens_capped: bool,
    /// A string, raw string or block comment that never ended.
    pub unterminated: bool,
}

#[inline(always)]
pub fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

#[inline(always)]
pub fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}
