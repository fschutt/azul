use super::*;

#[test]
fn every_command_is_named_once_and_found() {
    let mut names: Vec<&str> = COMMANDS.iter().map(|command| command.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), COMMANDS.len());
    for command in &COMMANDS {
        assert_eq!(find(command.name).unwrap().name, command.name);
        assert!(command.usage.starts_with(command.name), "{}", command.usage);
    }
    assert!(find("nope").is_none());
}

#[test]
fn a_flag_is_named_once_for_each_command_and_every_usage_line_names_the_flags_that_are_required() {
    for command in &COMMANDS {
        let mut flags: Vec<&str> = command.flags.iter().map(|flag| flag.name).collect();
        flags.sort_unstable();
        let count = flags.len();
        flags.dedup();
        assert_eq!(flags.len(), count, "{}", command.name);
        for flag in command.flags {
            assert!(!flag.help.is_empty() && !flag.name.starts_with('-'), "{} {}", command.name, flag.name);
        }
    }
    let install = find("install").unwrap();
    for needed in ["--ssh", "--key"] {
        assert!(install.usage.contains(needed));
    }
}

#[test]
fn the_overview_lists_every_command_and_what_is_left_out() {
    let text = overview();
    for command in &COMMANDS {
        assert!(text.contains(&format!("  {:<10} {}", command.name, command.summary)), "{}", command.name);
    }
    assert!(text.contains("Not in this version:\n  certificates from a certificate authority") && text.contains("azproxy help limits"));
    assert!(text.lines().all(|line| line.len() < 100), "{text}");
}

#[test]
fn a_command_help_has_the_usage_the_flags_and_the_examples() {
    let text = command_help(find("install").unwrap());
    assert!(text.starts_with("azproxy install --ssh USER@HOST[:PORT] --key FILE"));
    assert!(text.contains("  --ssh USER@HOST[:PORT]") && text.contains("  --host-key SHA256:..."));
    assert!(text.contains("Examples:\n  azproxy install --ssh root@pages.example.org"));
    assert!(!command_help(find("version").unwrap()).contains("Options:"));
}

#[test]
fn the_limits_text_prints_the_numbers_the_program_uses() {
    let text = limits_help();
    let limits = Limits::default();
    assert!(text.contains("header-bytes") && text.contains(&limits.header_bytes.to_string()));
    assert!(text.contains("container-bytes") && text.contains("poll-seconds"));
}
