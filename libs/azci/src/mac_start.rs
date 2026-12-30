//! `azci __mac-start LIST PROGRAM WORDS`: sets the variables of a step and becomes its program. It runs inside of the box of a Mac job.
//!
//! The variables come in a file, because every user of a Mac can read the words of a program, and the environment of a job holds the key to its door. The
//! file is data, and no shell reads it. Example: the value `$(id)` stays these five characters.

use std::process::Command;

use azlin_run_program::variables::Variables;

pub const WORD: &str = "__mac-start";
/// More than the system takes as the environment of a program.
const MOST_BYTES: u64 = 4 << 20;

/// The file for [`command`].
///
/// # Errors
///
/// A name or a value is no text, for example the byte 0xff.
pub fn list(variables: &Variables) -> Result<String, String> {
    let all = variables.iter().map(|(name, value)| {
        let (Some(of), Some(value)) = (name.to_str(), value.to_str()) else {
            return Err(format!("the variable {name:?} of a step on a Mac is not text"));
        };
        Ok((of, value))
    });
    let all = all.collect::<Result<Vec<_>, _>>()?;
    serde_json::to_string(&all).map_err(|e| e.to_string())
}

/// The variables of a file that [`list`] made.
fn read(text: &str) -> Result<Variables, String> {
    let all: Vec<(String, String)> = serde_json::from_str(text).map_err(|e| format!("the variables of the step: {e}"))?;
    let mut out = Variables::none();
    for (name, value) in all {
        out.set(&name, value).map_err(|why| crate::mac_box::not_set(&name, why))?;
    }
    Ok(out)
}

/// Becomes the program. It comes back only when that does not start.
pub fn command(args: &[String]) -> Result<u8, String> {
    let [list, program, words @ ..] = args else { return Err(format!("{WORD} LIST PROGRAM WORDS")) };
    let variables = read(&crate::fsio::read_text_capped(std::path::Path::new(list), MOST_BYTES)?)?;
    let mut command = Command::new(program);
    command.args(words).envs(variables.iter());
    Err(format!("{program}: {}", becomes(command)))
}

#[cfg(unix)]
fn becomes(mut command: Command) -> std::io::Error {
    std::os::unix::process::CommandExt::exec(&mut command)
}

#[cfg(not(unix))]
fn becomes(_: Command) -> std::io::Error {
    std::io::ErrorKind::Unsupported.into()
}

#[cfg(test)]
#[path = "mac_start_test.rs"]
mod tests;
