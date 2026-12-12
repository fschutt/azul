//! The help text, written from the table of the commands.

use super::{
    exit::TABLE,
    spec::{find, CommandSpec, FlagSpec, ENVIRONMENT, GLOBAL_FLAGS, GROUPS, HELP},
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
    out.push_str(
        "\nOn a mail server (one program, two units):\n  \
deliver      read new mail from the mail server and seal it\n  \
sync         upload the sealed mail to the drive\n  \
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
    let mut all: Vec<&FlagSpec> = GLOBAL_FLAGS.iter().collect();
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
