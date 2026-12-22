//! The rows of the cloud commands in the table of the program ([`crate::tools::spec_cloud`]) and
//! this program: the same verbs, the same flags, and the help, the completions, the man page and the
//! reference that are written from the rows.

use std::collections::BTreeSet;

use super::{
    args::{SWITCHES, VALUE_FLAGS},
    usage::USAGE,
};
use crate::{
    app::{route, Route},
    tools::{
        completions, help, man,
        reference::markdown,
        spec::{self, cloud_commands, cloud_flags, find_any, FlagSpec},
        spec_cloud::{LIMITS, TITLE},
    },
};

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

/// The verbs the usage lists: the first word of each line of its list of commands, and the word
/// after a comma (`sync, share`).
fn verbs_of_the_usage() -> BTreeSet<String> {
    let list = USAGE
        .split("commands:\n")
        .nth(1)
        .and_then(|rest| rest.split("\nflags ").next())
        .expect("the usage lists the commands");
    let mut verbs = BTreeSet::new();
    for line in list.lines().filter(|l| l.starts_with("  ") && !l.starts_with("   ")) {
        let mut tokens = line.split_whitespace();
        while let Some(token) = tokens.next() {
            let verb = token.trim_end_matches(',');
            if verb.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                verbs.insert(verb.to_string());
            }
            if !token.ends_with(',') {
                break;
            }
        }
    }
    verbs
}

fn verb(name: &str) -> &str {
    name.strip_prefix("cloud ").unwrap_or(name)
}

#[test]
fn every_verb_of_the_usage_has_a_row_and_every_row_a_verb() {
    let rows: BTreeSet<String> = cloud_commands().iter().map(|c| verb(c.name).to_string()).collect();
    assert_eq!(rows.len(), cloud_commands().len(), "no name twice");
    let mut in_usage = verbs_of_the_usage();
    in_usage.remove("help");
    assert_eq!(rows, in_usage, "the table and the usage list different commands");
    assert_eq!(rows.len(), 29);
}

#[test]
fn a_row_is_written_like_the_rows_of_the_other_commands() {
    let own: Vec<&FlagSpec> = cloud_flags().iter().collect();
    for command in cloud_commands() {
        assert!(command.name.starts_with("cloud "), "{}", command.name);
        assert!(command.usage.starts_with(command.name), "{}: {}", command.name, command.usage);
        assert!(!command.summary.ends_with('.'), "{}: the summary is a phrase", command.name);
        assert!(!command.details.is_empty(), "{}", command.name);
        assert!(command.examples.iter().all(|e| e.starts_with("azdrive cloud ")), "{}", command.name);
        let mut longs: Vec<&str> = command.flags.iter().map(|f| f.long).collect();
        longs.extend(own.iter().map(|f| f.long));
        longs.push(spec::HELP.long);
        let mut unique = longs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), longs.len(), "{}: a long flag is there twice", command.name);
        for flag in command.flags {
            assert!(flag.long.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", flag.long);
            assert!(!flag.help.is_empty() && !flag.help.ends_with(' '), "{}", flag.long);
            assert!(flag.short.is_none(), "{}: the command line has no short flags", flag.long);
        }
    }
    for flag in cloud_flags() {
        assert!(!flag.help.is_empty() && !flag.help.ends_with(' '), "{}", flag.long);
        assert!(flag.short.is_none(), "{}", flag.long);
    }
}

/// A flag of the table that the command line does not read would be a promise that is not kept, and a flag
/// it reads that the table does not say would be a flag nobody finds.
#[test]
fn the_flags_of_the_table_are_the_flags_the_command_line_reads() {
    let mut in_table: BTreeSet<String> = BTreeSet::new();
    let every_flag = cloud_flags().iter().chain(cloud_commands().iter().flat_map(|c| c.flags.iter()));
    for flag in every_flag {
        let name = format!("--{}", flag.long);
        let read_as_value = VALUE_FLAGS.contains(&name.as_str());
        let read_as_switch = SWITCHES.contains(&name.as_str());
        assert!(read_as_value || read_as_switch, "the table has {name}, and the command line does not read it");
        assert_eq!(
            flag.value.is_some(),
            read_as_value,
            "{name}: the table and the command line differ on whether it takes a value"
        );
        in_table.insert(name);
    }
    for read in VALUE_FLAGS.iter().chain(SWITCHES.iter()) {
        if matches!(*read, "--help" | "-h") {
            continue;
        }
        assert!(in_table.contains(*read), "the command line reads {read}, and the table does not say it");
    }
}

#[test]
fn the_help_says_every_cloud_command_in_every_place_the_others_are_said() {
    let top = help::top();
    let reference = markdown();
    let page = man::page();
    assert!(top.contains(TITLE), "{top}");
    assert!(reference.contains(&format!("## {TITLE}\n")));
    for command in cloud_commands() {
        let text = help::command(command);
        assert!(text.contains(&format!("Usage: azdrive {}", command.usage)), "{}", command.name);
        for flag in command.flags.iter().chain(cloud_flags()) {
            assert!(text.contains(&format!("--{}", flag.long)), "{}: --{}", command.name, flag.long);
        }
        for example in command.examples {
            assert!(text.contains(example), "{}", command.name);
        }
        assert!(!text.contains("--quiet") && !text.contains("--link"), "{}: not flags of this command", command.name);
        assert!(top.contains(verb(command.name)), "{}", command.name);
        assert!(top.contains(command.summary), "{}", command.name);
        assert!(reference.contains(&format!("### `azdrive {}`", command.name)), "{}", command.name);
        assert!(page.contains(&man::escape(command.summary)), "{}", command.name);
        assert_eq!(find_any(command.name).map(|c| c.name), Some(command.name));
    }
    for shell in completions::SHELLS {
        let script = completions::script(shell).unwrap();
        assert!(script.contains("cloud"), "{shell}");
        for command in cloud_commands() {
            // The zsh script lists the flags of a first word, and no second words (as for backup).
            if shell != "zsh" {
                assert!(script.contains(verb(command.name)), "{shell}: {}", command.name);
            }
            for flag in command.flags {
                assert!(script.contains(flag.long), "{shell}: {} --{}", command.name, flag.long);
            }
        }
        for flag in cloud_flags() {
            assert!(script.contains(flag.long), "{shell}: --{}", flag.long);
        }
    }
}

#[test]
fn the_one_transport_of_the_cloud_commands_is_said_in_the_help_and_the_reference_and_the_usage() {
    let help = help::cloud();
    for text in [help.as_str(), markdown().as_str(), USAGE] {
        assert!(text.contains("iroh"), "{text}");
        assert!(text.contains("hybrid"), "{text}");
    }
    for word in ["iroh", "https", "hybrid"] {
        assert!(LIMITS.contains(word), "{word}");
    }
    let transport = find_any("cloud transport").expect("the row of transport");
    assert!(transport.details.contains("iroh in this build: false"));
}

#[test]
fn the_front_door_leads_cloud_here_with_the_words_after_it() {
    let line = words("cloud ls reports/ --json");
    assert_eq!(route(&line), Ok(Route::Cloud(&line[1..])));
    let bare = words("cloud");
    assert_eq!(route(&bare), Ok(Route::Cloud(&[])));
}
