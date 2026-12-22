//! A table of `sdt.toml` read with its label and its known keys: the diagnostics name the table and the line, an unknown key gets the
//! nearest known name, and a value of the wrong kind or outside its range says what is allowed. The model of `sitemeta.rs` is built
//! from these reads.

use crate::{
    error::{Result, SdtError},
    tomlite::{Table, Value},
};

/// The keys of a table, each with an example line for the diagnostic.
pub type Known = [(&'static str, &'static str)];

/// A table with its label (`[site]`, `[[cache]] 2`, empty for the root).
pub struct Rd<'a> {
    pub table: &'a Table,
    pub label: String,
}

/// How many letters are wrong, missing or too many between two names.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (row[j + 1] + 1).min(row[j] + 1).min(diagonal + usize::from(ca != cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

/// The error of a value: `sdt.toml [label] line N: message`.
pub fn problem(code: &'static str, label: &str, line: u32, message: impl AsRef<str>) -> SdtError {
    let place = if label.is_empty() { String::new() } else { format!(" {label}") };
    let at = if line == 0 { String::new() } else { format!(" line {line}") };
    SdtError::input(code, format!("sdt.toml{place}{at}: {}", message.as_ref()))
}

impl<'a> Rd<'a> {
    /// Reads `table` as `label`; a key that is not in `known` is refused.
    ///
    /// # Errors
    ///
    /// `sdt-toml-key` for a key that is none of `known`.
    pub fn new(table: &'a Table, label: impl Into<String>, known: &Known) -> Result<Rd<'a>> {
        let rd = Rd { table, label: label.into() };
        for entry in &table.entries {
            if known.iter().any(|(name, _)| *name == entry.key) {
                continue;
            }
            let near = known.iter().map(|(name, example)| (distance(&entry.key, name), *name, *example)).filter(|(d, name, _)| *d <= 2 || name.starts_with(entry.key.as_str()) || entry.key.starts_with(name)).min();
            let message = match near {
                Some((_, name, example)) => format!("the key {} is not known here; the nearest is {name} (example: {example})", entry.key),
                None => format!("the key {} is not known here; the keys are {}", entry.key, known.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")),
            };
            return Err(problem("sdt-toml-key", &rd.label, entry.line, message));
        }
        Ok(rd)
    }

    /// The line of a key, 0 when it is absent.
    #[must_use]
    pub fn line(&self, key: &str) -> u32 {
        self.table.entry(key).map_or(self.table.line, |entry| entry.line)
    }

    /// A refusal at the line of `key`.
    pub fn fail(&self, code: &'static str, key: &str, message: impl AsRef<str>) -> SdtError {
        problem(code, &self.label, self.line(key), message)
    }

    /// Whether the key is written.
    #[must_use]
    pub fn has(&self, key: &str) -> bool {
        self.table.entry(key).is_some()
    }

    fn wrong(&self, key: &str, wants: &str, value: &Value) -> SdtError {
        self.fail("sdt-toml-type", key, format!("{key} is {} and must be {wants}", value.kind()))
    }

    /// A text.
    ///
    /// # Errors
    ///
    /// `sdt-toml-type` for a value that is no text.
    pub fn str_opt(&self, key: &str) -> Result<Option<&'a str>> {
        match self.table.get(key) {
            None => Ok(None),
            Some(Value::Str(text)) => Ok(Some(text.as_str())),
            Some(other) => Err(self.wrong(key, "text in quotes", other)),
        }
    }

    /// A text that has to be there.
    ///
    /// # Errors
    ///
    /// `sdt-toml-missing` when the key is absent.
    pub fn str_req(&self, key: &str, example: &str) -> Result<&'a str> {
        self.str_opt(key)?.ok_or_else(|| problem("sdt-toml-missing", &self.label, self.table.line, format!("{key} is missing (example: {example})")))
    }

    /// A whole number from `least` to `most`.
    ///
    /// # Errors
    ///
    /// `sdt-toml-type` for a value that is no number, `sdt-toml-value` for one outside the range.
    pub fn int_opt(&self, key: &str, least: u64, most: u64) -> Result<Option<u64>> {
        match self.table.get(key) {
            None => Ok(None),
            Some(Value::Int(number)) => match u64::try_from(*number) {
                Ok(number) if (least..=most).contains(&number) => Ok(Some(number)),
                _ => Err(self.fail("sdt-toml-value", key, format!("{key} = {number} is outside its range: {key} is from {least} to {most}"))),
            },
            Some(other) => Err(self.wrong(key, "a whole number", other)),
        }
    }

    /// `true` or `false`.
    ///
    /// # Errors
    ///
    /// `sdt-toml-type` for a value that is neither.
    pub fn bool_opt(&self, key: &str) -> Result<Option<bool>> {
        match self.table.get(key) {
            None => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(other) => Err(self.wrong(key, "true or false", other)),
        }
    }

    /// A list of texts, each of 1 to `max_len` bytes, at most `max_items`.
    ///
    /// # Errors
    ///
    /// `sdt-toml-type` for an item that is no text, `sdt-toml-value` for a list or an item outside its size.
    pub fn strs_opt(&self, key: &str, max_items: usize, max_len: usize) -> Result<Option<Vec<String>>> {
        let Some(value) = self.table.get(key) else { return Ok(None) };
        let Value::Arr(items) = value else { return Err(self.wrong(key, "a list of texts", value)) };
        if items.len() > max_items {
            return Err(self.fail("sdt-toml-value", key, format!("{key} has {} items and the most is {max_items}", items.len())));
        }
        let mut out = Vec::with_capacity(items.len());
        for (at, item) in items.iter().enumerate() {
            let Value::Str(text) = item else { return Err(self.fail("sdt-toml-type", key, format!("item {} of {key} is {} and must be text in quotes", at + 1, item.kind()))) };
            if text.is_empty() || text.len() > max_len {
                return Err(self.fail("sdt-toml-value", key, format!("item {} of {key} is {} bytes and must be 1 to {max_len}", at + 1, text.len())));
            }
            if text.chars().any(char::is_control) {
                return Err(self.fail("sdt-toml-value", key, format!("item {} of {key} holds a control character", at + 1)));
            }
            out.push(text.clone());
        }
        Ok(Some(out))
    }

    /// A table below this one.
    ///
    /// # Errors
    ///
    /// `sdt-toml-type` for a value that is no table, `sdt-toml-key` for a key of it that is unknown.
    pub fn table_opt(&self, key: &str, known: &Known) -> Result<Option<Rd<'a>>> {
        match self.table.get(key) {
            None => Ok(None),
            Some(Value::Table(table)) => Ok(Some(Rd::new(table, self.child(key), known)?)),
            Some(other) => Err(self.wrong(key, "a table", other)),
        }
    }

    /// The label of a table below this one.
    #[must_use]
    pub fn child(&self, key: &str) -> String {
        let name = self.label.trim_start_matches('[').trim_end_matches(']');
        if name.is_empty() {
            format!("[{key}]")
        } else {
            format!("[{name}.{key}]")
        }
    }

    /// The rows of an array of tables (`[[key]]` or `key = [{ ... }]`).
    ///
    /// # Errors
    ///
    /// `sdt-toml-type` for a value that is no list of tables, `sdt-toml-key` for a key of a row that is unknown.
    pub fn rows(&self, key: &str, known: &Known) -> Result<Vec<Rd<'a>>> {
        let Some(value) = self.table.get(key) else { return Ok(Vec::new()) };
        let Value::Arr(items) = value else { return Err(self.wrong(key, "a list of tables ([[name]] lines)", value)) };
        let name = self.child(key);
        let name = name.trim_start_matches('[').trim_end_matches(']').to_string();
        let mut out = Vec::with_capacity(items.len());
        for (at, item) in items.iter().enumerate() {
            let Value::Table(table) = item else { return Err(self.fail("sdt-toml-type", key, format!("item {} of {key} is {} and must be a table", at + 1, item.kind()))) };
            out.push(Rd::new(table, format!("[[{name}]] {}", at + 1), known)?);
        }
        Ok(out)
    }
}
