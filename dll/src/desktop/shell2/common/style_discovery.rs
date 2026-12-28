//! Pure helpers and tests for startup system-style discovery decisions and parser adapters.

use azul_css::dynamic_selector::BoolCondition;

/// Whether the desktop answered in the time that a window waits for its style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopAnswer {
    /// Every question was answered.
    Whole,
    /// Some were given up (Linux): the window's settings watcher brings the whole style later.
    Late,
}

/// Returns `true` if a CLI fallback should query an accessibility flag (`native_answered` is false and native value is `False`), avoiding redundant 7 ms `defaults read` subprocesses.
#[must_use]
pub fn cli_fallback_wanted(native_answered: bool, native: BoolCondition) -> bool {
    !native_answered && native == BoolCondition::False
}

/// Formats a native Win32 registry value (`RegGetValueW`) as `reg query` text for shared CSS parsers,
/// avoiding 30-100+ ms `reg.exe` / PowerShell subprocesses on startup.
///
/// Supports `ty` values `1` (`REG_SZ`), `2` (`REG_EXPAND_SZ`), `3` (`REG_BINARY`), and `4` (`REG_DWORD`);
/// returns `None` for unsupported types or malformed data.
#[must_use]
pub fn reg_value_text(name: &str, ty: u32, bytes: &[u8]) -> Option<String> {
    let (type_name, data) = match ty {
        4 => {
            let dword = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
            ("REG_DWORD", format!("0x{dword:x}"))
        }
        1 | 2 => {
            if bytes.len() % 2 != 0 {
                return None;
            }
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let text = String::from_utf16(&units).ok()?;
            (if ty == 1 { "REG_SZ" } else { "REG_EXPAND_SZ" }, text.trim_end_matches('\0').to_owned())
        }
        3 => ("REG_BINARY", bytes.iter().map(|b| format!("{b:02X}")).collect::<String>()),
        _ => return None,
    };
    Some(format!("    {name}    {type_name}    {data}\r\n"))
}

/// Derives an Android app's `/data/user/<user>/<package>/cache` directory from `/proc/self/cmdline` and `uid` (since `dirs::cache_dir()` fails without `HOME`); returns `None` for non-app binaries.
#[must_use]
pub fn android_app_cache_dir(cmdline: &[u8], uid: u32) -> Option<std::path::PathBuf> {
    let name = std::str::from_utf8(cmdline.split(|b| *b == 0).next()?).ok()?;
    let package = name.split(':').next()?;
    let well_formed = package.contains('.')
        && !package.contains("..")
        && !package.starts_with('.')
        && package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
    well_formed.then(|| std::path::PathBuf::from(format!("/data/user/{}/{package}/cache", uid / 100_000)))
}

/// Parses `gsettings list-recursively <schema>` output into key -> unquoted GVariant value pairs (replacing ~30 per-key `gsettings get` calls), skipping warnings and blank lines.
#[must_use]
pub fn parse_gsettings_listing(listing: &str) -> std::collections::BTreeMap<String, String> {
    let mut keys = std::collections::BTreeMap::new();
    for line in listing.lines() {
        let line = line.trim();
        let Some((schema, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        // A schema id is dotted words (`org.gnome.desktop.interface`); anything else is not a key line.
        if !schema.contains('.')
            || !schema
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            continue;
        }
        let rest = rest.trim_start();
        let Some((key, value)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        if key.is_empty() {
            continue;
        }
        keys.insert(
            key.to_owned(),
            value.trim().trim_matches('\'').to_owned(),
        );
    }
    keys
}

/// The line of a step of `App::create`.
#[must_use]
pub fn step_line(step: &str, micros: u64) -> String {
    format!("[app] App::create: {step} {micros} us")
}

/// The clock of `App::create`'s steps: each is measured from the one before it.
#[derive(Debug, Clone, Copy)]
pub struct CreateSteps {
    start_us: u64,
    last_us: u64,
}

impl CreateSteps {
    /// The steps begin at `now_us` (microseconds of any clock that does not go back).
    #[must_use]
    pub const fn at(now_us: u64) -> Self {
        Self { start_us: now_us, last_us: now_us }
    }

    /// The step `step` ended at `now_us`: its line (the time since the step before; a clock that did not move or went
    /// back is no time).
    pub fn lap_at(&mut self, step: &str, now_us: u64) -> String {
        let line = step_line(step, now_us.saturating_sub(self.last_us));
        self.last_us = self.last_us.max(now_us);
        line
    }

    /// The whole time from the start to `now_us`.
    #[must_use]
    pub const fn total_at(&self, now_us: u64) -> u64 {
        now_us.saturating_sub(self.start_us)
    }
}

#[cfg(test)]
#[path = "style_discovery_test.rs"]
mod style_discovery_test;
