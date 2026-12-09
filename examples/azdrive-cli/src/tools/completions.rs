//! The scripts that complete `azdrive` in bash, zsh and fish, written from the table of the
//! commands.

use super::spec::{first_words, CommandSpec, FlagSpec, COMMANDS, GLOBAL_FLAGS, HELP};

/// The shells there is a script for.
pub static SHELLS: [&str; 3] = ["bash", "zsh", "fish"];

/// The words after `azdrive` that the mail sides and the program itself own.
static OTHER_WORDS: [&str; 3] = ["deliver", "sync", "version"];

fn all_flags(command: &CommandSpec) -> Vec<&'static FlagSpec> {
    let mut flags: Vec<&'static FlagSpec> = command.flags.iter().collect();
    flags.extend(GLOBAL_FLAGS.iter());
    flags.push(&HELP);
    flags
}

fn words_of(command: &CommandSpec) -> String {
    let mut words: Vec<String> = all_flags(command)
        .iter()
        .map(|flag| format!("--{}", flag.long))
        .collect();
    if command.name == "completions" {
        words.extend(["bash", "zsh", "fish"].iter().map(|s| (*s).to_string()));
    }
    words.join(" ")
}

/// Text that is safe inside single quotes of a shell script.
fn quoted(text: &str) -> String {
    text.replace('\'', "'\\''")
}

/// The script for bash.
#[must_use]
pub fn bash() -> String {
    let mut firsts: Vec<&str> = first_words();
    firsts.extend(OTHER_WORDS.iter());
    let mut out = String::from("# bash completion for azdrive (written by: azdrive completions bash)\n_azdrive() {\n    local cur=\"${COMP_WORDS[COMP_CWORD]}\"\n");
    out.push_str(&format!(
        "    if [ \"$COMP_CWORD\" -eq 1 ]; then\n        COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") )\n        return\n    fi\n",
        firsts.join(" ")
    ));
    out.push_str("    case \"${COMP_WORDS[1]}\" in\n");
    for first in first_words() {
        let mut words: Vec<String> = Vec::new();
        for command in COMMANDS.iter().filter(|c| c.name.split(' ').next() == Some(first)) {
            if let Some((_, second)) = command.name.split_once(' ') {
                words.push(second.to_string());
            }
            words.push(words_of(command));
        }
        out.push_str(&format!(
            "        {first}) COMPREPLY=( $(compgen -f -W \"{}\" -- \"$cur\") ) ;;\n",
            words.join(" ")
        ));
    }
    out.push_str("    esac\n}\ncomplete -o default -F _azdrive azdrive\n");
    out
}

/// The script for zsh.
#[must_use]
pub fn zsh() -> String {
    let mut out = String::from("#compdef azdrive\n# zsh completion for azdrive (written by: azdrive completions zsh)\n_azdrive() {\n  local -a commands\n  commands=(\n");
    for first in first_words() {
        let summary = COMMANDS
            .iter()
            .find(|c| c.name.split(' ').next() == Some(first))
            .map_or("", |c| c.summary);
        out.push_str(&format!(
            "    '{first}:{}'\n",
            quoted(&summary.replace(':', " -"))
        ));
    }
    for word in OTHER_WORDS.iter() {
        out.push_str(&format!("    '{word}:see the mail server documentation'\n"));
    }
    out.push_str("  )\n  if (( CURRENT == 2 )); then\n    _describe 'command' commands\n    return\n  fi\n  case $words[2] in\n");
    for first in first_words() {
        out.push_str(&format!("    {first})\n      _arguments \\\n"));
        let mut specs: Vec<String> = Vec::new();
        for command in COMMANDS.iter().filter(|c| c.name.split(' ').next() == Some(first)) {
            for flag in all_flags(command) {
                let help = quoted(&flag.help.replace(['[', ']'], "|"));
                let (equals, action) = if flag.value.is_some() {
                    ("=", ":value:_files")
                } else {
                    ("", "")
                };
                let line = format!("'--{}{equals}[{help}]{action}'", flag.long);
                if !specs.contains(&line) {
                    specs.push(line);
                }
            }
        }
        out.push_str(&format!("        {} \\\n        '*:file:_files'\n      ;;\n", specs.join(" \\\n        ")));
    }
    out.push_str("  esac\n}\n_azdrive \"$@\"\n");
    out
}

/// The script for fish.
#[must_use]
pub fn fish() -> String {
    let mut out = String::from("# fish completion for azdrive (written by: azdrive completions fish)\ncomplete -c azdrive -f\n");
    for first in first_words() {
        let summary = COMMANDS
            .iter()
            .find(|c| c.name.split(' ').next() == Some(first))
            .map_or("", |c| c.summary);
        out.push_str(&format!(
            "complete -c azdrive -n '__fish_use_subcommand' -a {first} -d '{}'\n",
            quoted(summary)
        ));
    }
    for word in OTHER_WORDS.iter() {
        out.push_str(&format!(
            "complete -c azdrive -n '__fish_use_subcommand' -a {word} -d 'see the mail server documentation'\n"
        ));
    }
    for first in first_words() {
        let mut seen: Vec<&str> = Vec::new();
        for command in COMMANDS.iter().filter(|c| c.name.split(' ').next() == Some(first)) {
            if let Some((_, second)) = command.name.split_once(' ') {
                out.push_str(&format!(
                    "complete -c azdrive -n '__fish_seen_subcommand_from {first}' -a {second} -d '{}'\n",
                    quoted(command.summary)
                ));
            }
            for flag in all_flags(command) {
                if seen.contains(&flag.long) {
                    continue;
                }
                seen.push(flag.long);
                let short = flag.short.map_or(String::new(), |c| format!(" -s {c}"));
                let needs = if flag.value.is_some() { " -r" } else { "" };
                out.push_str(&format!(
                    "complete -c azdrive -n '__fish_seen_subcommand_from {first}' -l {}{short}{needs} -d '{}'\n",
                    flag.long,
                    quoted(flag.help)
                ));
            }
        }
    }
    out.push_str("complete -c azdrive -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'\n");
    out
}

/// The script for the shell, or `None` for a shell there is none for.
#[must_use]
pub fn script(shell: &str) -> Option<String> {
    match shell {
        "bash" => Some(bash()),
        "zsh" => Some(zsh()),
        "fish" => Some(fish()),
        _ => None,
    }
}
