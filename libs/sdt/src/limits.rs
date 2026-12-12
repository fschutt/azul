//! The caps of this cut, in one place. A number over its cap is refused with a diagnostic that
//! names the setting which raises it; nothing here crashes. The help text of the programs prints
//! [`Limits::describe`], so the numbers are written once.
//!
//! The defaults are what one small site needs. The hard limits are version 1's (section 2.11): a
//! setting may raise a cap up to them and no further.

use crate::error::{Result, SdtError};

/// One MiB.
pub const MIB: u64 = 1024 * 1024;
/// One TiB, the hard limit of a container (section 2.11).
pub const TIB: u64 = 1024 * 1024 * MIB;

/// The caps of one build or one read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The size of a container, in bytes. Default 512 MiB, at most 1 TiB.
    pub container_bytes: u64,
    /// The number of entries (files) in a container. Default 100,000, at most 1,048,576.
    pub entries: usize,
    /// The length of a path, in bytes. Default and at most 2048.
    pub path_bytes: usize,
    /// The size of one entry, in bytes. Default 128 MiB, at most the size of a container.
    pub entry_bytes: u64,
    /// The size of the manifest, in bytes of JSON. Default and at most 1 MiB (page 0 of META).
    pub manifest_bytes: usize,
}

/// The hard limit on entries (section 2.11).
pub const HARD_ENTRIES: usize = 1_048_576;
/// The hard limit on a path (section 2.8).
pub const HARD_PATH_BYTES: usize = 2048;
/// The hard limit on the manifest of this cut: page 0 of META, sealed (section 2.8).
pub const HARD_MANIFEST_BYTES: usize = 1024 * 1024 - 64;

/// A setting: its name, what it caps, and the default and the most, as text.
pub struct Setting {
    pub name: &'static str,
    pub what: &'static str,
}

/// The settings that raise or lower a cap, in the order the help text prints them.
pub static SETTINGS: [Setting; 5] = [
    Setting { name: "container-bytes", what: "the size of one container" },
    Setting { name: "entries", what: "the number of files in one container" },
    Setting { name: "path-bytes", what: "the length of one path" },
    Setting { name: "entry-bytes", what: "the size of one file" },
    Setting { name: "manifest-bytes", what: "the size of the manifest" },
];

impl Default for Limits {
    fn default() -> Limits {
        Limits { container_bytes: 512 * MIB, entries: 100_000, path_bytes: HARD_PATH_BYTES, entry_bytes: 128 * MIB, manifest_bytes: HARD_MANIFEST_BYTES }
    }
}

impl Limits {
    /// The most a setting may raise each cap to: the hard limits of version 1.
    #[must_use]
    pub fn hard() -> Limits {
        Limits { container_bytes: TIB, entries: HARD_ENTRIES, path_bytes: HARD_PATH_BYTES, entry_bytes: TIB, manifest_bytes: HARD_MANIFEST_BYTES }
    }

    /// Sets one cap by its name (`entries`, `container-bytes`, ...) from text (`250000`). A number is
    /// plain digits, or digits with `k`, `m` or `g` after them for bytes.
    ///
    /// # Errors
    ///
    /// `sdt-setting-unknown` for a name that is none of [`SETTINGS`], `sdt-setting-value` for a value
    /// that is not a number, `sdt-setting-hard` for a value over the hard limit of version 1.
    pub fn set(&mut self, name: &str, value: &str) -> Result<()> {
        let number = parse_number(value).ok_or_else(|| SdtError::input("sdt-setting-value", format!("the value {value:?} of {name} is no number (digits, or digits and k, m, g)")))?;
        let hard = Limits::hard();
        let check = |setting: &'static str, number: u64, most: u64| {
            if number == 0 || number > most {
                Err(SdtError::input("sdt-setting-hard", format!("{setting} can be set from 1 to {most}, not {number}")))
            } else {
                Ok(())
            }
        };
        match name {
            "container-bytes" => {
                check("container-bytes", number, hard.container_bytes)?;
                self.container_bytes = number;
            }
            "entries" => {
                check("entries", number, hard.entries as u64)?;
                self.entries = usize::try_from(number).map_err(|_| SdtError::input("sdt-setting-hard", "entries is too large for this computer"))?;
            }
            "path-bytes" => {
                check("path-bytes", number, hard.path_bytes as u64)?;
                self.path_bytes = usize::try_from(number).map_err(|_| SdtError::input("sdt-setting-hard", "path-bytes is too large for this computer"))?;
            }
            "entry-bytes" => {
                check("entry-bytes", number, hard.entry_bytes)?;
                self.entry_bytes = number;
            }
            "manifest-bytes" => {
                check("manifest-bytes", number, hard.manifest_bytes as u64)?;
                self.manifest_bytes = usize::try_from(number).map_err(|_| SdtError::input("sdt-setting-hard", "manifest-bytes is too large for this computer"))?;
            }
            other => return Err(SdtError::input("sdt-setting-unknown", format!("{other:?} is no limit; the limits are {}", names()))),
        }
        Ok(())
    }

    /// The caps as lines for a help text: the name, what it caps, the value now and the most.
    #[must_use]
    pub fn describe(&self) -> String {
        let hard = Limits::hard();
        let value = |name: &str, now: u64, most: u64| format!("  {name:<17}{now:>14}   at most {most:>16}");
        let numbers = [
            ("container-bytes", self.container_bytes, hard.container_bytes),
            ("entries", self.entries as u64, hard.entries as u64),
            ("path-bytes", self.path_bytes as u64, hard.path_bytes as u64),
            ("entry-bytes", self.entry_bytes, hard.entry_bytes),
            ("manifest-bytes", self.manifest_bytes as u64, hard.manifest_bytes as u64),
        ];
        let mut out = String::new();
        for (setting, (name, now, most)) in SETTINGS.iter().zip(numbers) {
            out.push_str(&format!("{}   {}\n", value(name, now, most), setting.what));
        }
        out
    }
}

fn names() -> String {
    SETTINGS.iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
}

/// `250000`, `64k`, `512m`, `2g`.
fn parse_number(text: &str) -> Option<u64> {
    let text = text.trim();
    let (digits, factor) = match text.chars().last()? {
        'k' | 'K' => (&text[..text.len() - 1], 1024u64),
        'm' | 'M' => (&text[..text.len() - 1], MIB),
        'g' | 'G' => (&text[..text.len() - 1], 1024 * MIB),
        _ => (text, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || digits.len() > 15 {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(factor)
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod tests;
