//! The help text, written from the table of the commands.

use super::{
    exit::TABLE,
    spec::{find, globals_of, CommandSpec, FlagSpec, ENVIRONMENT, GLOBAL_FLAGS, GROUPS, HELP},
};
#[cfg(feature = "cloud")]
use super::{
    spec::{cloud_commands, cloud_flags},
    spec_cloud::{LIMITS, TITLE},
};

/// Columns of the text.
pub const WIDTH: usize = 78;

/// Breaks `text` into lines of at most `width` characters, each one indented.
#[must_use]
pub fn wrap(text: &str, indent: usize, width: usize) -> String {
    let pad = " ".repeat(indent);
    let mut out = String::new();
    for (index, paragraph) in text.split("\n\n").enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && indent + line.chars().count() + 1 + word.chars().count() > width {
                out.push_str(&pad);
                out.push_str(&line);
                out.push('\n');
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            out.push_str(&pad);
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

/// The left column of a flag: `-q, --quiet` or `--config FILE`.
#[must_use]
pub fn flag_head(flag: &FlagSpec) -> String {
    let mut head = String::new();
    match flag.short {
        Some(letter) => head.push_str(&format!("-{letter}, ")),
        None => head.push_str("    "),
    }
    head.push_str(&format!("--{}", flag.long));
    if let Some(value) = flag.value {
        head.push_str(&format!(" {value}"));
    }
    head
}

fn flag_lines(flags: &[&FlagSpec]) -> String {
    let heads: Vec<String> = flags.iter().map(|flag| flag_head(flag)).collect();
    let column = heads.iter().map(|h| h.chars().count()).max().unwrap_or(0).min(34);
    let mut out = String::new();
    for (flag, head) in flags.iter().zip(heads) {
        let used = head.chars().count();
        if used <= column {
            let text = wrap(flag.help, column + 4, WIDTH);
            let first = text.trim_start();
            out.push_str(&format!("  {head}{}  {first}", " ".repeat(column - used)));
        } else {
            out.push_str(&format!("  {head}\n"));
            out.push_str(&wrap(flag.help, column + 4, WIDTH));
        }
    }
    out
}

/// The help of `azdrive` itself.
#[must_use]
pub fn top() -> String {
    let mut out = String::from(
        "azdrive: files, streams and backups for Azlin storage\n\nUsage: azdrive <command> [flags]\n",
    );
    for (title, names) in GROUPS {
        out.push_str(&format!("\n{title}:\n"));
        for name in *names {
            if let Some(command) = find(name) {
                out.push_str(&format!("  {:<12} {}\n", command.name, command.summary));
            }
        }
    }
    out.push_str(&cloud_list_for_top());
    out.push_str(
        "\nOn a mail server (one program, three units):\n  \
deliver      read new mail from the mail server and seal it\n  \
sync         upload the sealed mail to the drive\n  \
monitor      sample the server once a minute into a small ring file\n  \
version      the version of this program\n",
    );
    out.push_str("\nEvery command takes:\n");
    let mut all: Vec<&FlagSpec> = GLOBAL_FLAGS.iter().collect();
    all.push(&HELP);
    out.push_str(&flag_lines(&all));
    out.push_str(
        "\nazdrive <command> --help shows the flags of a command. azdrive help exit-codes lists the\nexit codes. Messages are in English.\n",
    );
    out
}

/// The help of one command.
#[must_use]
pub fn command(spec: &CommandSpec) -> String {
    let mut out = format!("azdrive {}: {}\n\nUsage: azdrive {}\n\n", spec.name, spec.summary, spec.usage);
    out.push_str(&wrap(spec.details, 0, WIDTH));
    if !spec.flags.is_empty() {
        out.push_str("\nFlags:\n");
        let own: Vec<&FlagSpec> = spec.flags.iter().collect();
        out.push_str(&flag_lines(&own));
    }
    out.push_str("\nAlso:\n");
    let mut all: Vec<&FlagSpec> = globals_of(spec).iter().collect();
    all.push(&HELP);
    out.push_str(&flag_lines(&all));
    if !spec.examples.is_empty() {
        out.push_str("\nExamples:\n");
        for example in spec.examples {
            out.push_str(&format!("  $ {example}\n"));
        }
    }
    out
}

/// The name of a cloud command as it is typed after `azdrive cloud`.
#[cfg(feature = "cloud")]
fn verb_of(command: &CommandSpec) -> &str {
    command.name.strip_prefix("cloud ").unwrap_or(command.name)
}

/// One line for each cloud command, the verb in a column.
#[cfg(feature = "cloud")]
fn cloud_lines() -> String {
    let mut out = String::new();
    for command in cloud_commands() {
        out.push_str(&format!("  {:<16} {}\n", verb_of(command), command.summary));
    }
    out
}

/// The cloud commands in the list of `azdrive --help`; an empty text when the feature `cloud` is off.
#[cfg(feature = "cloud")]
fn cloud_list_for_top() -> String {
    format!(
        "\n{TITLE} (azdrive cloud <command>; azdrive help cloud has the flags):\n{}",
        cloud_lines()
    )
}

#[cfg(not(feature = "cloud"))]
fn cloud_list_for_top() -> String {
    String::new()
}

/// The help of `azdrive cloud`: its commands, the flags all of them take, and their one transport.
#[cfg(feature = "cloud")]
#[must_use]
pub fn cloud() -> String {
    let mut out = String::from(
        "azdrive cloud: the account and the files of your Azlin drive\n\nUsage: azdrive cloud <command> [flags]\n\n",
    );
    out.push_str(&wrap(LIMITS, 0, WIDTH));
    out.push_str("\nCommands:\n");
    out.push_str(&cloud_lines());
    out.push_str("\nEvery azdrive cloud command takes:\n");
    let mut all: Vec<&FlagSpec> = cloud_flags().iter().collect();
    all.push(&HELP);
    out.push_str(&flag_lines(&all));
    out.push('\n');
    out.push_str(&wrap(
        "azdrive help cloud <command> shows one command. azdrive cloud --help shows every command and flag in one text. The exit codes of these commands are 0 (done), 1 (failed) and 2 (usage).",
        0,
        WIDTH,
    ));
    out
}

/// A build with the feature `cloud` off has this one line.
#[cfg(not(feature = "cloud"))]
#[must_use]
pub fn cloud() -> String {
    String::from("azdrive cloud: this azdrive was built without the feature `cloud`\n")
}

/// The list of the exit codes.
#[must_use]
pub fn exit_codes() -> String {
    let mut out = String::from("Exit codes:\n");
    for (code, name, meaning) in &TABLE {
        out.push_str(&format!("  {code:>3}  {name:<14} {meaning}\n"));
    }
    out
}

/// The environment variables.
#[must_use]
pub fn environment() -> String {
    let mut out = String::from("Environment (the same keys work in a config file):\n");
    for (name, meaning) in ENVIRONMENT {
        out.push_str(&format!("  {name:<22} {meaning}\n"));
    }
    out
}
