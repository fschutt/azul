//! luajit-syntax: the syntax check of `luajit -bl FILE [OUTPUT]` for the tool store.
//!
//! The file is parsed as LuaJIT source with full_moon. Exit 0 means the file parses, and the line
//! `luajit-syntax: FILE parses` goes to standard output. OUTPUT is accepted and ignored. A file with a syntax error
//! prints `luajit: FILE:LINE: message` on standard error and exits with 1. `-v` prints the name of the tool and the
//! version of full_moon.
//!
//! Two details bring the parser in line with the LuaJIT 2.1 lexer and grammar: hex floats such as `0x1p4` are read
//! as numbers (full_moon reports them as an error), and tokens after the last statement are reported at their line
//! (full_moon drops them silently). The scope checks that LuaJIT makes while it generates code (`break` outside a
//! loop, a `goto` to a missing label) belong to the code generator, and the real LuaJIT reports them.
//!
//! Two limits end a run with the exit status 3 and a line that starts with `luajit-syntax:`: the parser of full_moon stops at 64
//! nested levels (a chain of `..` or a nest of parentheses, tables and blocks), which LuaJIT reads up to 200, and a source file
//! is read up to 64 MiB. The file is not checked then, and the line names the limit.

use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::ExitCode,
};

use full_moon::{parse_fallible, LuaVersion};

/// The version of full_moon that Cargo.toml pins with `=` (a test reads Cargo.toml and compares).
const FULL_MOON_VERSION: &str = "3.2.0";
const NAME: &str = "luajit-syntax";
/// The nesting depth at which the parser of full_moon 3.2.0 stops (its `MAX_RECURSION_DEPTH`), and the text of that error.
const PARSER_DEPTH: usize = 64;
const DEPTH_ERROR: &str = "exceeded allowed recursion depth";
/// The nesting depth that LuaJIT reads (`LJ_MAX_XLEVEL`).
const LUAJIT_DEPTH: usize = 200;
/// The largest source file that is read: 64 MiB, far above any Lua source of a package.
const MAX_SOURCE_BYTES: u64 = 64 << 20;
/// The exit status of a run that did not check the file because of a limit; a syntax error, an unreadable file and a wrong call give 1.
const LIMIT_STATUS: u8 = 3;

/// The one line that says which tool and which parser this is.
fn version_line() -> String {
    format!("{NAME} {} (full_moon {FULL_MOON_VERSION}, LuaJIT syntax)", env!("CARGO_PKG_VERSION"))
}

/// The end of the long bracket (`[[`, `[==[`) that starts at `at`, or None when no long bracket starts there.
fn long_bracket_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'[') {
        return None;
    }
    let level = bytes[at + 1..].iter().take_while(|b| **b == b'=').count();
    if bytes.get(at + 1 + level) != Some(&b'[') {
        return None;
    }
    let mut closing = vec![b']'];
    closing.extend(std::iter::repeat(b'=').take(level));
    closing.push(b']');
    let body = at + 2 + level;
    match bytes[body..].windows(closing.len()).position(|w| w == closing.as_slice()) {
        Some(found) => Some(body + found + closing.len()),
        None => Some(bytes.len()),
    }
}

/// The end of the quoted string that starts at `at`: after the closing quote, or at the line break of an open string.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            c if c == quote => return i + 1,
            b'\n' => return i,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The end of the number that starts at `at`, cut the way the LuaJIT lexer cuts it: letters, digits, `_` and `.`, and
/// a sign right after the exponent letter (`p` of a hex number, `e` of a decimal one).
fn number_end(bytes: &[u8], at: usize) -> usize {
    let hex = bytes[at] == b'0' && matches!(bytes.get(at + 1), Some(b'x' | b'X'));
    let exponent = if hex { b'p' } else { b'e' };
    let mut i = at + 1;
    while i < bytes.len() {
        let c = bytes[i];
        let sign = (c == b'+' || c == b'-') && bytes[i - 1].to_ascii_lowercase() == exponent;
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || sign {
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// The text with every hex float (`0x1p4`, `0x1.8`) written as a hex integer of the same length (`0x000`, `0x00000`):
/// LuaJIT reads hex floats and full_moon reports them as an error. Strings and comments keep their bytes, and lines and offsets stay.
fn pad_hex_floats(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let n = bytes.len();
    let mut i = 0;
    if bytes.first() == Some(&b'#') {
        while i < n && bytes[i] != b'\n' {
            i += 1;
        }
    }
    while i < n {
        let c = bytes[i];
        let after_name = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if c == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            match long_bracket_end(&bytes, i) {
                Some(end) => i = end,
                None => {
                    while i < n && bytes[i] != b'\n' {
                        i += 1;
                    }
                }
            }
        } else if c == b'[' {
            i = long_bracket_end(&bytes, i).unwrap_or(i + 1);
        } else if c == b'\'' || c == b'"' {
            i = string_end(&bytes, i);
        } else if c.is_ascii_digit() && !after_name {
            let end = number_end(&bytes, i);
            let hex = c == b'0' && matches!(bytes.get(i + 1), Some(b'x' | b'X'));
            if hex && bytes[i + 2..end].iter().any(|b| matches!(b, b'.' | b'p' | b'P')) {
                bytes[i + 2..end].fill(b'0');
            }
            i = end;
        } else {
            i += 1;
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// The line (counted from 1) of the byte `offset` of `text`.
fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset].iter().filter(|b| **b == b'\n').count() + 1
}

/// The offset of the first byte at or after `from` that is not white space and not part of a comment.
fn skip_blanks_and_comments(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = from;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if !bytes[i..].starts_with(b"--") {
            return i;
        }
        i += 2;
        match long_bracket_end(bytes, i) {
            Some(end) => i = end,
            None => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
        }
    }
}

/// Parses `text` as LuaJIT source. The error is `luajit: FILE:LINE: message` for the first error of the parse.
fn check(file: &str, text: &str) -> Result<(), String> {
    let text = pad_hex_floats(text);
    let parsed = parse_fallible(&text, LuaVersion::luajit());
    if let Some(error) = parsed.errors().first() {
        let (start, _) = error.range();
        if error.error_message().contains(DEPTH_ERROR) {
            return Err(format!(
                "{NAME}: {file}:{}: the parser stops at {PARSER_DEPTH} nested levels (the limit of full_moon {FULL_MOON_VERSION}; LuaJIT reads up to {LUAJIT_DEPTH}); the file is not checked",
                start.line()
            ));
        }
        return Err(format!("luajit: {file}:{}: {}", start.line(), error.error_message()));
    }
    // full_moon stops at a last statement (`return ...`) and leaves later tokens out of the tree: the tree printed
    // again is then a shorter copy of the text, and the first token after the copy is the one LuaJIT reports.
    let printed = parsed.ast().to_string();
    if printed.len() < text.len() && text.starts_with(&printed) {
        let offset = skip_blanks_and_comments(&text, printed.len());
        if offset < text.len() {
            let token = text[offset..].split_whitespace().next().unwrap_or("");
            let shown: String = token.chars().take(20).collect();
            return Err(format!("luajit: {file}:{}: '<eof>' expected near '{shown}'", line_of(&text, offset)));
        }
    }
    Ok(())
}

/// `path` joined to `pwd` when `path` is relative and `pwd` is an absolute folder; any other path as it is. "-" stays "-".
fn join_pwd(path: &str, pwd: Option<&std::ffi::OsStr>) -> PathBuf {
    match pwd.map(Path::new) {
        Some(folder) if path != "-" && !Path::new(path).is_absolute() && folder.is_absolute() => folder.join(path),
        _ => PathBuf::from(path),
    }
}

/// The path as the program opens it. A WASI program has no working folder of its own, so a relative path is joined to $PWD, which
/// bash sets for every program it starts. Other targets open the path as it is.
fn open_path(path: &str) -> PathBuf {
    if cfg!(target_os = "wasi") {
        join_pwd(path, env::var_os("PWD").as_deref())
    } else {
        PathBuf::from(path)
    }
}

/// The exit status for the message of a failed run: the limits say `luajit-syntax:` first, and the other failures give 1.
fn exit_status(why: &str) -> u8 {
    if why.starts_with(&format!("{NAME}: ")) {
        LIMIT_STATUS
    } else {
        1
    }
}

/// The bytes of the source file at `path` (shown as `file`) up to the limit; the length is compared first, so a longer file is not read.
fn read_source(path: &Path, file: &str, limit: u64) -> Result<Vec<u8>, String> {
    let too_long = || format!("{NAME}: {file} is longer than {limit} bytes, the limit of this tool for a source file; the file is not checked");
    let mut opened = fs::File::open(path).map_err(|e| format!("luajit: cannot open {file}: {e}"))?;
    if opened.metadata().is_ok_and(|m| m.len() > limit) {
        return Err(too_long());
    }
    let mut bytes = Vec::new();
    opened.take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("luajit: cannot open {file}: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(too_long());
    }
    Ok(bytes)
}

fn usage() -> String {
    format!("usage: {NAME} -bl FILE [OUTPUT]   parse FILE as LuaJIT source, exit 0 when it parses\n       {NAME} -v            print the version")
}

/// What the program does with its arguments: the text for standard error and the exit status.
fn run(args: &[String]) -> Result<Option<String>, String> {
    match args {
        [flag] if flag == "-v" => Ok(Some(version_line())),
        [flag, file] | [flag, file, _] if flag == "-bl" => {
            let bytes = read_source(&open_path(file), file, MAX_SOURCE_BYTES)?;
            check(file, &String::from_utf8_lossy(&bytes)).map(|()| Some(format!("{NAME}: {file} parses")))
        }
        _ => Err(usage()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(Some(line)) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(exit_status(&why))
        }
    }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
