//! What this process was started with, read as text: a value with bytes outside UTF-8 (a file name in Latin-1, a
//! variable of a shell) is read with the replacement character, and the caller learns that it was.

use std::ffi::OsString;

/// The arguments as text, and whether every one of them was valid UTF-8 as it came.
pub fn arguments_of(raw: &[OsString]) -> (Vec<String>, bool) {
    let text: Vec<String> = raw.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    (text, raw.iter().all(|a| a.to_str().is_some()))
}

/// The variables as text pairs, from the pairs of the process.
pub fn pairs_of(raw: impl Iterator<Item = (OsString, OsString)>) -> Vec<(String, String)> {
    raw.map(|(name, value)| (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned())).collect()
}

/// The variables of this process as text pairs.
pub fn variables() -> Vec<(String, String)> {
    pairs_of(std::env::vars_os())
}

/// The names of the variables of this process.
pub fn variable_names() -> Vec<String> {
    variables().into_iter().map(|(name, _)| name).collect()
}

#[cfg(test)]
#[path = "environment_test.rs"]
mod tests;
