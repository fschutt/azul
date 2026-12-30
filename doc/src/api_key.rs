//! The key of the Claude API, as a person gives it to a command of azul-doc.
//!
//! The command line is no place for a key: every account of the computer can list the command
//! lines of all programs (`ps aux`), and the shell writes them into its history. So a command takes
//! the name of a file, or reads the key from its standard input:
//!
//! ```text
//! azul-doc gen-e2e corpus.txt out --claude-api-key-file ~/.config/claude-key
//! pass show claude | azul-doc gen-e2e corpus.txt out --claude-api-key-file -
//! ```

use std::{
    fmt,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, bail, Context, Result};

/// The flag that names the file.
pub const FLAG: &str = "--claude-api-key-file";

/// The answer to a command line that has the key itself in it, as `--claude-api-key KEY` had.
pub const NOT_ON_THE_COMMAND_LINE: &str =
    "a key does not go on the command line: every account of this computer can read it there with \
     `ps`, and the shell keeps it in its history. Put it into a file that only you can open \
     (chmod 600 FILE) and give --claude-api-key-file FILE, or give --claude-api-key-file - and \
     send the key to the standard input. A key that was typed here should be replaced by a new one";

/// How a key of Anthropic begins.
const BEGINNING: &str = "sk-ant-";

/// A key has about a hundred letters. A longer text is another file, given by mistake.
const LONGEST: u64 = 4096;

/// Where the key is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFrom {
    /// The word `-`.
    StandardInput,
    File(PathBuf),
}

/// A key that was read. Its text does not appear in `{:?}`.
pub struct ApiKey(String);

impl ApiKey {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

impl KeyFrom {
    /// Reads the word behind [`FLAG`].
    ///
    /// # Errors
    ///
    /// The word is empty, or it is a key and not the name of a file.
    pub fn named(word: &str) -> Result<Self> {
        match word {
            "" => bail!("{FLAG} needs the name of a file, or - for the standard input"),
            "-" => Ok(Self::StandardInput),
            key if key.starts_with(BEGINNING) => bail!("{NOT_ON_THE_COMMAND_LINE}"),
            file => Ok(Self::File(PathBuf::from(file))),
        }
    }

    /// Reads the key.
    ///
    /// # Errors
    ///
    /// The file cannot be read, other accounts can open it, or its text is no key. The text itself
    /// is in no message.
    pub fn read(&self) -> Result<ApiKey> {
        match self {
            Self::StandardInput => {
                key_in(std::io::stdin().lock()).with_context(|| format!("{FLAG} -"))
            }
            Self::File(path) => {
                key_in_file(path).with_context(|| format!("{FLAG} {}", path.display()))
            }
        }
    }
}

fn key_in_file(path: &Path) -> Result<ApiKey> {
    let file = File::open(path)?;
    // Asked of the file that is open: the name could lead to another one a moment later.
    only_for_its_owner(&file)?;
    key_in(file)
}

/// Refuses a file that other accounts can open.
#[cfg(unix)]
fn only_for_its_owner(file: &File) -> Result<()> {
    use std::os::unix::fs::MetadataExt;

    let mode = file.metadata()?.mode() & 0o777;
    if mode & 0o077 != 0 {
        bail!(
            "other accounts of this computer have rights to the file, its mode is {mode:03o}. Close \
             it with chmod 600 and start again"
        );
    }
    Ok(())
}

/// On Windows a file takes its rights from its folder, and the folder of a user is closed to the
/// other accounts.
#[cfg(not(unix))]
fn only_for_its_owner(_: &File) -> Result<()> {
    Ok(())
}

fn key_in(from: impl Read) -> Result<ApiKey> {
    let mut bytes = Vec::new();
    from.take(LONGEST + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LONGEST {
        bail!("this is longer than a key: more than {LONGEST} bytes");
    }
    // The error of `from_utf8` could show the bytes, so it is not passed on.
    let text =
        std::str::from_utf8(&bytes).map_err(|_| anyhow!("a key consists of letters and digits"))?;
    let key = text.trim();
    if key.is_empty() {
        bail!("there is no key in it");
    }
    if !key.chars().all(|c| c.is_ascii_graphic()) {
        bail!("a key is one word, and this text has more words or lines");
    }
    Ok(ApiKey(key.to_string()))
}

#[cfg(test)]
#[path = "api_key_test.rs"]
mod tests;
