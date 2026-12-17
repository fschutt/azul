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
    /// The size of the manifest of the old sealed container, in bytes of JSON. Default and at most 1 MiB (page 0 of META). It is no
    /// setting: the zip form has `meta_bytes`.
    pub manifest_bytes: usize,
    /// All files of one container unpacked together, in bytes. Default 2 GiB, at most 1 TiB.
    pub unpacked_bytes: u64,
    /// Unpacked to packed, for each entry and for the file. Default 100, at most 10,000. An entry under 1 MiB unpacked is exempt.
    pub ratio: u64,
    /// The size of `sdt.toml`, in bytes. Default 16 MiB, at most 64 MiB; 16 MiB holds the digests of about 70,000 files.
    pub meta_bytes: usize,
}

/// The default of `unpacked_bytes`: 2 GiB.
pub const DEFAULT_UNPACKED_BYTES: u64 = 2 * 1024 * MIB;
/// The default of `ratio`.
pub const DEFAULT_RATIO: u64 = 100;
/// The hard limit of `ratio`.
pub const HARD_RATIO: u64 = 10_000;
/// An entry under this many bytes unpacked is exempt from the ratio.
pub const RATIO_EXEMPT_BYTES: u64 = MIB;
/// The default of `meta_bytes`: 16 MiB.
pub const DEFAULT_META_BYTES: usize = 16 * 1024 * 1024;
/// The hard limit of `meta_bytes`: 64 MiB.
pub const HARD_META_BYTES: usize = 64 * 1024 * 1024;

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
pub static SETTINGS: [Setting; 7] = [
    Setting { name: "container-bytes", what: "the size of one .sdt file" },
    Setting { name: "entries", what: "the number of files in one .sdt file" },
    Setting { name: "path-bytes", what: "the length of one path" },
    Setting { name: "entry-bytes", what: "the size of one file unpacked" },
    Setting { name: "unpacked-bytes", what: "the size of all files unpacked together" },
    Setting { name: "ratio", what: "unpacked to packed, for one file and for all (a file under 1 MiB is exempt)" },
    Setting { name: "meta-bytes", what: "the size of sdt.toml" },
];

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            container_bytes: 512 * MIB,
            entries: 100_000,
            path_bytes: HARD_PATH_BYTES,
            entry_bytes: 128 * MIB,
            manifest_bytes: HARD_MANIFEST_BYTES,
            unpacked_bytes: DEFAULT_UNPACKED_BYTES,
            ratio: DEFAULT_RATIO,
            meta_bytes: DEFAULT_META_BYTES,
        }
    }
}

impl Limits {
    /// The most a setting may raise each cap to: the hard limits of version 1.
    #[must_use]
    pub fn hard() -> Limits {
        Limits {
            container_bytes: TIB,
            entries: HARD_ENTRIES,
            path_bytes: HARD_PATH_BYTES,
            entry_bytes: TIB,
            manifest_bytes: HARD_MANIFEST_BYTES,
            unpacked_bytes: TIB,
            ratio: HARD_RATIO,
            meta_bytes: HARD_META_BYTES,
        }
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
            "unpacked-bytes" => {
                check("unpacked-bytes", number, hard.unpacked_bytes)?;
                self.unpacked_bytes = number;
            }
            "ratio" => {
                check("ratio", number, hard.ratio)?;
                self.ratio = number;
            }
            "meta-bytes" => {
                check("meta-bytes", number, hard.meta_bytes as u64)?;
                self.meta_bytes = usize::try_from(number).map_err(|_| SdtError::input("sdt-setting-hard", "meta-bytes is too large for this computer"))?;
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
            ("unpacked-bytes", self.unpacked_bytes, hard.unpacked_bytes),
            ("ratio", self.ratio, hard.ratio),
            ("meta-bytes", self.meta_bytes as u64, hard.meta_bytes as u64),
        ];
        let mut out = String::new();
        for (setting, (name, now, most)) in SETTINGS.iter().zip(numbers) {
            out.push_str(&format!("{}   {}\n", value(name, now, most), setting.what));
        }
        out
    }
}

/// A size for a sentence: `128 MiB`, `2 GiB`, `1.5 MiB`, `700 bytes`.
#[must_use]
pub fn bytes_text(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [("TiB", TIB), ("GiB", 1024 * MIB), ("MiB", MIB), ("KiB", 1024)];
    for (name, unit) in UNITS {
        if bytes >= unit {
            return if bytes.is_multiple_of(unit) {
                format!("{} {name}", bytes / unit)
            } else {
                let tenths = (bytes * 10).div_ceil(unit);
                format!("{}.{} {name}", tenths / 10, tenths % 10)
            };
        }
    }
    format!("{bytes} bytes")
}

/// `n` rounded up to two significant digits: 100,001 is 110,000 and 192 is 200.
fn round_up_two_digits(n: u64) -> u64 {
    let mut unit = 1u64;
    while n / unit >= 100 {
        unit *= 10;
    }
    n.div_ceil(unit) * unit
}

/// The value to write after `--limit NAME=` so that a cap of `now` holds `needed`: 1.5 times the cap or the need, whichever is more,
/// rounded up to two digits, and never above `hard`. `bytes` writes it with `k`, `m` or `g`. `None` when the cap is at its hard limit already.
#[must_use]
pub fn raise_text(now: u64, needed: u64, hard: u64, bytes: bool) -> Option<String> {
    if now >= hard {
        return None;
    }
    let target = needed.max(now.saturating_add(now / 2)).min(hard);
    if !bytes {
        return Some(round_up_two_digits(target).min(hard).to_string());
    }
    let mib = round_up_two_digits(target.div_ceil(MIB));
    let rounded = mib.saturating_mul(MIB).min(hard);
    Some(if rounded.is_multiple_of(1024 * MIB) {
        format!("{}g", rounded / (1024 * MIB))
    } else if rounded.is_multiple_of(MIB) {
        format!("{}m", rounded / MIB)
    } else {
        format!("{}k", rounded.div_ceil(1024))
    })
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
