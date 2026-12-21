//! In which way the letters of a site are written: PHP says UTF-8 for every page since 5.6 and takes texts as UTF-8 since 5.4, and before that a
//! page in ISO 8859-1 worked without a word. The files say it: a file with letters that is no UTF-8 is in an older set, whose name stands in
//! its `<meta>`.

use std::collections::BTreeMap;

/// What the files of a site say.
#[derive(Clone, Debug, Default)]
pub struct Charsets {
    /// Files with letters outside ASCII, in UTF-8 and in something else.
    pub utf_8: usize,
    pub others: usize,
    /// The names that the other files give.
    named: BTreeMap<String, usize>,
    /// The first file that is no UTF-8.
    pub first_other: Option<String>,
}

/// The sets that `htmlspecialchars` of PHP knows; a page in another one is said as ISO 8859-1.
static KNOWN: [&str; 11] = ["iso-8859-1", "iso-8859-5", "iso-8859-15", "windows-1251", "windows-1252", "cp866", "koi8-r", "big5", "gb2312", "shift_jis", "euc-jp"];

impl Charsets {
    pub fn add(&mut self, path: &str, bytes: &[u8]) {
        if bytes.is_ascii() || bytes[..bytes.len().min(8_000)].contains(&0) {
            return;
        }
        if std::str::from_utf8(bytes).is_ok() {
            self.utf_8 += 1;
            return;
        }
        self.others += 1;
        self.first_other.get_or_insert_with(|| path.to_string());
        let lower = bytes[..bytes.len().min(256 * 1024)].to_ascii_lowercase();
        if let Some(at) = lower.windows(8).position(|window| window == b"charset=") {
            let name: String = lower[at + 8..].iter().skip_while(|byte| matches!(byte, b'"' | b'\'' | b' ')).take(20).take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')).map(|&byte| byte as char).collect();
            if KNOWN.contains(&name.as_str()) {
                *self.named.entry(name).or_default() += 1;
            }
        }
    }

    /// The set of a site none of whose files with letters is in UTF-8.
    #[must_use]
    pub fn old_set(&self) -> Option<String> {
        if self.others == 0 || self.utf_8 > 0 {
            return None;
        }
        Some(self.named.iter().max_by_key(|(name, count)| (**count, std::cmp::Reverse((*name).clone()))).map_or_else(|| "iso-8859-1".to_string(), |(name, _)| name.clone()))
    }

    #[must_use]
    pub fn is_mixed(&self) -> bool {
        self.others > 0 && self.utf_8 > 0
    }
}

#[cfg(test)]
#[path = "charset_test.rs"]
mod tests;
