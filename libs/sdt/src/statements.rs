//! The list of the database statements that the pages of a site use, inside its signed file: which approved statements a visitor's browser
//! may ask for, by handle. The SQL of them is not in the file; it goes to the servers of the owner beside it.
//!
//! The author keeps the list as `statements.toml` next to `sdt.toml` (`azproxy relay add` writes it). The packager puts it into the file as
//! [`ENTRY`], an ordinary entry whose bytes are signed as all are. The path `/_azl/` of a site belongs to the proxy, so a proxy that knows
//! the list gives it to nobody; one that does not would give out a file without a secret in it.

use std::path::Path;

use crate::{
    error::{Result, SdtError},
    sdtfile::SdtFile,
    source::{read_plain_file, ReadAt},
    tomlite::{self, Value},
};

/// The name of the list next to `sdt.toml`.
pub static FILE: &str = "statements.toml";
/// The SQL of the statements next to `sdt.toml`: never packaged.
pub static TEXT_FILE: &str = "statements.text.toml";
/// The entry of the signed file.
pub static ENTRY: &str = "files/_azl/statements.toml";
/// The folder of a site that belongs to the proxy.
pub static RESERVED: &str = "/_azl/";
/// The first line of a list.
pub static FORMAT: &str = "azl-statement-manifest";
/// The most bytes of a list.
pub const MAX_BYTES: u64 = 1024 * 1024;

fn wrong(why: impl std::fmt::Display) -> SdtError {
    SdtError::input("sdt-pack-statements", format!("{FILE}: {why}"))
}

/// Checks that `text` is a list of statements and that no SQL is in it.
///
/// # Errors
///
/// `sdt-pack-statements` with what is wrong.
pub fn check(text: &str) -> Result<()> {
    let table = tomlite::parse(text).map_err(|error| wrong(format!("line {}: {}", error.line, error.what)))?;
    if !matches!(table.get("format"), Some(Value::Str(format)) if format == FORMAT) {
        return Err(wrong(format!("it does not begin with format = \"{FORMAT}\"")));
    }
    let rows = match table.get("stmt") {
        None => return Ok(()),
        Some(Value::Arr(rows)) => rows,
        Some(_) => return Err(wrong("stmt is a list of tables: [[stmt]]")),
    };
    for row in rows {
        let Value::Table(row) = row else { return Err(wrong("stmt is a list of tables: [[stmt]]")) };
        let Some(Value::Str(handle)) = row.get("handle") else { return Err(wrong("a statement has no handle")) };
        if handle.is_empty() || handle.len() > 64 || !handle.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(wrong("a handle is of letters and digits"));
        }
        if let Some(entry) = row.entries.iter().find(|entry| ["template", "sql", "text", "fixed"].contains(&entry.key.as_str())) {
            return Err(wrong(format!("the statement {handle} has {}: the SQL and its values stay in {TEXT_FILE}, which is not packaged", entry.key)));
        }
    }
    Ok(())
}

/// The list of the folder of a site; `None` when it has none.
///
/// # Errors
///
/// `sdt-pack-statements` for a list that is none, `sdt-io` when it cannot be read.
pub fn read_folder(folder: &Path) -> Result<Option<Vec<u8>>> {
    let path = folder.join(FILE);
    match std::fs::symlink_metadata(&path) {
        Err(_) => return Ok(None),
        Ok(meta) if !meta.is_file() => return Err(wrong("it is a link or a folder")),
        Ok(meta) if meta.len() > MAX_BYTES => return Err(wrong(format!("it is over {MAX_BYTES} bytes"))),
        Ok(_) => {}
    }
    let bytes = read_plain_file(&path, None, MAX_BYTES)?;
    check(std::str::from_utf8(&bytes).map_err(|_| wrong("it is not UTF-8 text"))?)?;
    Ok(Some(bytes))
}

/// The list of an open file, checked against the digest that was signed; `None` for a site that asks for no statements.
///
/// # Errors
///
/// `sdt-zip-*` and `sdt-reject-digest` for the entry, `sdt-pack-statements` for a text that is no list.
pub fn manifest_text<R: ReadAt + ?Sized>(file: &SdtFile, source: &R) -> Result<Option<String>> {
    let Some(entry) = file.index.find(ENTRY) else { return Ok(None) };
    if entry.unpacked > MAX_BYTES {
        return Err(wrong(format!("it is over {MAX_BYTES} bytes")));
    }
    let text = String::from_utf8(file.read_verified(source, entry)?).map_err(|_| wrong("it is not UTF-8 text"))?;
    check(&text)?;
    Ok(Some(text))
}

#[cfg(test)]
#[path = "statements_test.rs"]
mod tests;
