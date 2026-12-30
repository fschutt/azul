//! The arguments of a command, read against its row of the table in [`crate::help`]. `--flag value` and
//! `--flag=value` are understood; a flag that is not in the row, a flag without its value, a value for a flag
//! that takes none, and more positional words than the row allows are refused with a sentence. There is no
//! abbreviation and no short form: a script reads the same on every day. No flag takes a secret: keys are
//! files, so nothing secret is in an argument list.

use azdrive_cli::tools::exit::Failure;

/// The most arguments a command takes, and the longest one.
pub const MAX_ARGS: usize = 256;
pub const MAX_ARG_BYTES: usize = 8 * 1024;

/// One flag of a command.
#[derive(Debug)]
pub struct Flag {
    /// The name without the dashes: `key` is `--key`.
    pub name: &'static str,
    /// The name of the value, or `None` for a flag that stands alone.
    pub value: Option<&'static str>,
    pub help: &'static str,
}

/// One command: the row of the table that the help and the parser are both made from.
#[derive(Debug)]
pub struct Command {
    pub name: &'static str,
    pub summary: &'static str,
    /// What follows `azproxy ` in the usage line.
    pub usage: &'static str,
    /// What it does, in short sentences. A blank line starts a new paragraph.
    pub details: &'static str,
    pub flags: &'static [Flag],
    /// How many words that are no flag the command takes.
    pub positionals: usize,
    pub examples: &'static [&'static str],
}

/// Words for a flag that the program does not list: the person says server or node, the flag is `--proxy`; where the command lists
/// `--server` (install), node is that.
pub static FLAG_ALIASES: [(&str, &str); 3] = [("server", "proxy"), ("node", "proxy"), ("node", "server")];

/// What was on the command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub positionals: Vec<String>,
    flags: Vec<(&'static str, Option<String>)>,
}

impl Parsed {
    /// Whether the flag was given.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(flag, _)| *flag == name)
    }

    /// The flags as a person types them, each with a space before it: ` --root ./state --port 8080`.
    #[must_use]
    pub fn flags_text(&self) -> String {
        let is_plain = |value: &str| !value.is_empty() && value.chars().all(|c| c.is_alphanumeric() || "-_./:=,@%+".contains(c));
        self.flags.iter().fold(String::new(), |text, (name, value)| match value {
            None => format!("{text} --{name}"),
            Some(value) if is_plain(value) => format!("{text} --{name} {value}"),
            Some(value) => format!("{text} --{name} '{}'", value.replace('\'', r"'\''")),
        })
    }

    /// The value of the flag; the last one when it was given twice.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(flag, _)| *flag == name).and_then(|(_, value)| value.as_deref())
    }

    /// The same words with one flag more: what a command was not told and found out for itself.
    #[must_use]
    pub fn with(&self, name: &'static str, value: &str) -> Parsed {
        let mut more = self.clone();
        more.flags.push((name, Some(value.to_string())));
        more
    }

    /// Every value of the flag, in order.
    #[must_use]
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.flags.iter().filter(|(flag, _)| *flag == name).filter_map(|(_, value)| value.as_deref()).collect()
    }
}

/// Reads `args` (what follows the command's own name) against `command`.
///
/// # Errors
///
/// A usage failure (64) that says what is wrong and which help to read.
pub fn parse(command: &Command, args: &[String]) -> Result<Parsed, Failure> {
    let try_help = format!("Try: azproxy help {}", command.name);
    if args.len() > MAX_ARGS {
        return Err(Failure::usage(format!("{}: too many arguments (the most is {MAX_ARGS})", command.name)));
    }
    if args.iter().any(|arg| arg.len() > MAX_ARG_BYTES) {
        return Err(Failure::usage(format!("{}: an argument is longer than {MAX_ARG_BYTES} bytes", command.name)));
    }
    let mut parsed = Parsed::default();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            let named = |name: &str| command.flags.iter().find(|flag| flag.name == name);
            let flag = named(name).or_else(|| FLAG_ALIASES.iter().filter(|(alias, _)| *alias == name).find_map(|(_, real)| named(real))).ok_or_else(|| Failure::usage(format!("{}: unknown flag {arg}. {try_help}", command.name)))?;
            match (flag.value, inline) {
                (None, None) => parsed.flags.push((flag.name, None)),
                (None, Some(_)) => return Err(Failure::usage(format!("{}: --{} takes no value. {try_help}", command.name, flag.name))),
                (Some(_), Some(value)) => parsed.flags.push((flag.name, Some(value))),
                (Some(what), None) => {
                    let value = words.next().ok_or_else(|| Failure::usage(format!("{}: --{} needs a value ({what}). {try_help}", command.name, flag.name)))?;
                    parsed.flags.push((flag.name, Some(value.clone())));
                }
            }
        } else if arg.len() > 1 && arg.starts_with('-') {
            return Err(Failure::usage(format!("{}: unknown flag {arg} (flags are spelled out, as --name). {try_help}", command.name)));
        } else {
            parsed.positionals.push(arg.clone());
        }
    }
    if parsed.positionals.len() > command.positionals {
        return Err(Failure::usage(format!("{}: too many words ({} given, {} taken). {try_help}", command.name, parsed.positionals.len(), command.positionals)));
    }
    Ok(parsed)
}

#[cfg(test)]
#[path = "args_test.rs"]
mod tests;
