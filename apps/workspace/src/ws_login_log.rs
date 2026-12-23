//! What happened at the sign-in, in a file a person can send to whoever helps ([`FILE`] in the folder of the Azlin programs): which step,
//! which account (its first letters), what the system said. No key, no code, no name.

use std::{io::Write as _, path::Path};

pub(crate) const FILE: &str = "sign-in.log";
/// The file never gets longer than this; the older half goes.
const MOST: usize = 64 * 1024;
/// The most characters of one line.
const MOST_LINE: usize = 400;

/// Writes one line. A line that cannot be written is no reason not to sign in.
pub(crate) fn note(home: &Path, what: &str, account: &str, said: &str) {
    let when = chrono::DateTime::from_timestamp(i64::try_from(azul_appkit::update::unix_now()).unwrap_or_default(), 0).map(|at| at.format("%Y-%m-%d %H:%M:%SZ").to_string()).unwrap_or_default();
    let letters: String = account.chars().take(4).collect();
    let account = if letters.is_empty() { String::new() } else { format!(" [{letters}]") };
    let line: String = format!("{when} {} {what}{account}: {said}", env!("CARGO_PKG_VERSION")).chars().map(|c| if c.is_control() { ' ' } else { c }).take(MOST_LINE).collect();
    let _unwritten = write(home, &line);
}

fn write(home: &Path, line: &str) -> std::io::Result<()> {
    let path = home.join(FILE);
    let before = match std::fs::read(&path) {
        Ok(before) => before,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    if before.len() + line.len() > MOST {
        let half = &before[before.len() / 2..];
        let from = half.iter().position(|byte| *byte == b'\n').map_or(half.len(), |at| at + 1);
        std::fs::write(&path, &half[from..])?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(file, "{line}")
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    #[test]
    fn a_line_says_when_what_and_the_first_letters_and_the_file_stays_small() {
        let dir = TempDir::new("login-log");
        note(dir.path(), "log in", "2f55aabbccdd", "azworkspace-login-not-read, Denied\nmore");
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.ends_with(" log in [2f55]: azworkspace-login-not-read, Denied more\n") && !text.contains("2f55a"), "{text}");
        for at in 0..2_000 {
            note(dir.path(), "log in", "", &format!("{at} {}", "x".repeat(100)));
        }
        let text = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(text.len() <= MOST + MOST_LINE && text.contains(" log in: 1999 "), "{}", text.len());
        assert!(text.starts_with("20"), "no half line at the start");
    }
}
