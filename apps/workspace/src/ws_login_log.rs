//! What happened at the sign-in, in a file a person can send to whoever helps ([`FILE`] in the folder of the Azlin programs): which step,
//! which account (its first letters), what the system said. No key, no code, no name, no path ([`clean`]).

use std::{io::Write as _, path::Path};

pub(crate) const FILE: &str = "sign-in.log";
/// The file never gets longer than this; the older half goes.
const MOST: usize = 64 * 1024;
/// The most characters of one line.
const MOST_LINE: usize = 400;

/// `said` without what names the person or his account: a path (it has the name he has on this computer), and of an id all but its first
/// letters. What the system says of an error can hold both.
pub(crate) fn clean(said: &str) -> String {
    let words: Vec<&str> = said.split(' ').collect();
    // the sentence of an error of the system has a slash of its own
    let is_sentence = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("input/output");
    let is_path = |word: &&str| word.contains(['/', '\\']) && !is_sentence(word);
    // a folder may have spaces in its name: everything from the first piece of a path to the last goes
    let path = words.iter().position(is_path).zip(words.iter().rposition(is_path));
    let shown = words.iter().enumerate().filter_map(|(at, word)| match path {
        Some((first, _)) if at == first => Some(String::from("(path)")),
        Some((first, last)) if (first..=last).contains(&at) => None,
        Some(_) | None => Some(without_ids(word)),
    });
    shown.collect::<Vec<_>>().join(" ")
}

/// `word` with the first four digits of each long run of hexadecimal ones. The number of an error is a short run, and stays whole.
fn without_ids(word: &str) -> String {
    let mut out = String::new();
    let mut rest = word;
    while !rest.is_empty() {
        let is_digit = |c: char| c.is_ascii_hexdigit();
        let (run, after) = rest.split_at(rest.find(|c| !is_digit(c)).unwrap_or(rest.len()));
        out.push_str(if run.len() < MOST_RUN { run } else { &run[..4] });
        let (between, next) = after.split_at(after.find(is_digit).unwrap_or(after.len()));
        out.push_str(between);
        rest = next;
    }
    out
}

/// A run that is shorter than this is no id.
const MOST_RUN: usize = 16;

/// `said` without the folder `home` and the one it lies in: the name of a person may have spaces, and nobody sees where such a path ends.
fn without_home(said: &str, home: &Path) -> String {
    let folders = home.ancestors().take(2).filter(|folder| folder.parent().is_some_and(|above| !above.as_os_str().is_empty()));
    folders.fold(said.to_string(), |said, folder| {
        let name = folder.display().to_string();
        // a path in the text of an error has its backslashes twice
        said.replace(&name, "(path)").replace(&name.escape_debug().to_string(), "(path)")
    })
}

/// Writes one line. A line that cannot be written is no reason not to sign in.
pub(crate) fn note(home: &Path, what: &str, account: &str, said: &str) {
    let when = chrono::DateTime::from_timestamp(i64::try_from(azul_appkit::update::unix_now()).unwrap_or_default(), 0).map(|at| at.format("%Y-%m-%d %H:%M:%SZ").to_string()).unwrap_or_default();
    let letters: String = account.chars().take(4).collect();
    let account = if letters.is_empty() { String::new() } else { format!(" [{letters}]") };
    let line: String = format!("{when} {} {what}{account}: {}", env!("CARGO_PKG_VERSION"), clean(&without_home(said, home))).chars().map(|c| if c.is_control() { ' ' } else { c }).take(MOST_LINE).collect();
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
    fn what_the_system_said_is_shown_without_paths_and_ids() {
        let id = "2f55aabbccdd00112233445566778899";
        let said = format!("NotKept(Failed(\"the lock /Users/Anna Maria Berg/.azlin/{id}.lock is held for more than 30 s\"))");
        assert_eq!(clean(&said), "NotKept(Failed(\"the lock (path) is held for more than 30 s\"))");
        assert_eq!(clean(&format!("azlin-workspace-account-{id}: OSStatus -25308")), "azlin-workspace-account-2f55: OSStatus -25308");
        assert_eq!(clean(r"C:\Users\anna\x is gone"), "(path) is gone");
        assert_eq!(clean("azworkspace-login-not-read, Denied"), "azworkspace-login-not-read, Denied");
        assert_eq!(clean("NotKept(Failed(\"OSStatus(-25308)\"))"), "NotKept(Failed(\"OSStatus(-25308)\"))", "the number of an error is whole");
        assert_eq!(clean("Input/output error of /Users/anna/x"), "Input/output error of (path)");
    }

    #[test]
    fn a_folder_with_a_space_in_its_name_leaves_no_piece_of_it() {
        let home = Path::new("/Users/Anna Maria/.azlin");
        assert_eq!(clean(&without_home("/Users/Anna Maria: denied", home)), "(path): denied");
        assert_eq!(clean(&without_home("/Users/Anna Maria/.azlin/account.json: denied", home)), "(path) denied");
        assert_eq!(without_home("a/b", Path::new("/x")), "a/b", "the root is no name");
    }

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
