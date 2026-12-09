//! The arguments of a command, read against its row of the table in [`crate::tools::spec`].
//!
//! `--flag value`, `--flag=value`, `-q` (one letter), `-` (a file name: standard input or
//! output) and `--` (the rest is the command to run) are understood. There is no abbreviation of
//! a flag and no flag that may be spelled two ways: a script reads the same on every day.

use super::{
    exit::Failure,
    spec::{CommandSpec, FlagSpec, GLOBAL_FLAGS},
};

/// The most arguments a command takes. More is refused with a sentence, never a crash.
pub const MAX_ARGS: usize = 4096;
/// The longest argument, in bytes.
pub const MAX_ARG_BYTES: usize = 64 * 1024;

/// What was on the command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// The words that are no flag, in order. `-` is one of them.
    pub positionals: Vec<String>,
    /// The words after `--`.
    pub rest: Vec<String>,
    flags: Vec<(&'static str, Option<String>)>,
}

impl Parsed {
    /// Whether the flag was given.
    #[must_use]
    pub fn has(&self, long: &str) -> bool {
        self.flags.iter().any(|(name, _)| *name == long)
    }

    /// The value of the flag; the last one when it was given twice.
    #[must_use]
    pub fn value(&self, long: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(name, _)| *name == long)
            .and_then(|(_, value)| value.as_deref())
    }

    /// Every value of the flag, in order.
    #[must_use]
    pub fn values(&self, long: &str) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(name, _)| *name == long)
            .filter_map(|(_, value)| value.as_deref())
            .collect()
    }
}

fn find_long<'a>(command: &'a CommandSpec, name: &str) -> Option<&'a FlagSpec> {
    command
        .flags
        .iter()
        .chain(GLOBAL_FLAGS.iter())
        .find(|flag| flag.long == name)
}

fn find_short<'a>(command: &'a CommandSpec, letter: char) -> Option<&'a FlagSpec> {
    command
        .flags
        .iter()
        .chain(GLOBAL_FLAGS.iter())
        .find(|flag| flag.short == Some(letter))
}

fn unknown(command: &CommandSpec, arg: &str) -> Failure {
    Failure::usage(format!(
        "{}: unknown flag {arg}. Try: azdrive {} --help",
        command.name, command.name
    ))
}

/// Reads `args` (after the command's own name) against `command`.
///
/// # Errors
///
/// A usage failure (64) that says what is wrong: an unknown flag, a flag without its value, a
/// value for a flag that takes none, too many or too long arguments.
pub fn parse(command: &CommandSpec, args: &[String]) -> Result<Parsed, Failure> {
    if args.len() > MAX_ARGS {
        return Err(Failure::usage(format!(
            "{}: too many arguments (the most is {MAX_ARGS})",
            command.name
        )));
    }
    if args.iter().any(|a| a.len() > MAX_ARG_BYTES) {
        return Err(Failure::usage(format!(
            "{}: an argument is longer than {MAX_ARG_BYTES} bytes",
            command.name
        )));
    }
    let mut parsed = Parsed::default();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "--" {
            parsed.rest = words.by_ref().cloned().collect();
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            let flag = find_long(command, name).ok_or_else(|| unknown(command, arg))?;
            match (flag.value, inline) {
                (None, None) => parsed.flags.push((flag.long, None)),
                (None, Some(_)) => {
                    return Err(Failure::usage(format!(
                        "{}: --{} takes no value",
                        command.name, flag.long
                    )));
                }
                (Some(_), Some(value)) => parsed.flags.push((flag.long, Some(value))),
                (Some(what), None) => {
                    let value = words.next().ok_or_else(|| {
                        Failure::usage(format!(
                            "{}: --{} needs a value ({what})",
                            command.name, flag.long
                        ))
                    })?;
                    parsed.flags.push((flag.long, Some(value.clone())));
                }
            }
        } else if arg.len() > 1 && arg.starts_with('-') {
            let mut letters = arg.chars().skip(1);
            let (Some(letter), None) = (letters.next(), letters.next()) else {
                return Err(unknown(command, arg));
            };
            let flag = find_short(command, letter).ok_or_else(|| unknown(command, arg))?;
            match flag.value {
                None => parsed.flags.push((flag.long, None)),
                Some(what) => {
                    let value = words.next().ok_or_else(|| {
                        Failure::usage(format!(
                            "{}: -{letter} needs a value ({what})",
                            command.name
                        ))
                    })?;
                    parsed.flags.push((flag.long, Some(value.clone())));
                }
            }
        } else {
            parsed.positionals.push(arg.clone());
        }
    }
    Ok(parsed)
}
