//! The table of the commands and everything written from it (help, completions, man page), the
//! arguments, the settings, the exit codes and the files that hold secrets.

use std::collections::BTreeSet;

use azul_storage::verbs::{OpsError, OpsErrorKind};

use crate::{
    app::{route, Route},
    testdir::TestDir,
    tools::{
        self, args, completions,
        config::{self, Vars},
        exit::{self, from_ops},
        help, man, perm, spec,
    },
    tools_harness::World,
};

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

fn parse(command: &str, line: &str) -> Result<args::Parsed, exit::Failure> {
    args::parse(spec::find(command).unwrap(), &words(line))
}

#[test]
fn every_row_of_the_table_has_a_handler_and_every_handler_a_row() {
    let rows: BTreeSet<&str> = spec::COMMANDS.iter().map(|c| c.name).collect();
    let handlers: BTreeSet<&str> = tools::HANDLERS.iter().map(|(name, _)| *name).collect();
    assert_eq!(rows, handlers);
    assert_eq!(rows.len(), spec::COMMANDS.len(), "no name twice");
}

#[test]
fn every_command_is_in_exactly_one_group() {
    let mut seen = Vec::new();
    for (_, names) in spec::GROUPS {
        for name in *names {
            assert!(spec::find(name).is_some(), "{name} is in a group and not in the table");
            seen.push(*name);
        }
    }
    let mut sorted = seen.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), seen.len(), "a command is in two groups");
    assert_eq!(seen.len(), spec::COMMANDS.len(), "a command is in no group");
}

#[test]
fn the_flags_of_a_row_do_not_collide() {
    for command in spec::COMMANDS {
        assert!(command.usage.starts_with(command.name), "{}: {}", command.name, command.usage);
        let mut longs: Vec<&str> = command.flags.iter().map(|f| f.long).collect();
        longs.extend(spec::GLOBAL_FLAGS.iter().map(|f| f.long));
        longs.push(spec::HELP.long);
        let mut unique = longs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), longs.len(), "{}: a long flag is there twice", command.name);
        let mut shorts: Vec<char> = command.flags.iter().filter_map(|f| f.short).collect();
        shorts.extend(spec::GLOBAL_FLAGS.iter().filter_map(|f| f.short));
        shorts.push('h');
        let mut unique = shorts.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), shorts.len(), "{}: a short flag is there twice", command.name);
        for flag in command.flags {
            assert!(flag.long.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", flag.long);
            assert!(!flag.help.is_empty() && !flag.help.ends_with(' '), "{}", flag.long);
        }
        assert!(command.examples.iter().all(|e| e.contains("azdrive")), "{}", command.name);
        assert!(!command.summary.ends_with('.'), "{}: the summary is a phrase", command.name);
    }
}

#[test]
fn the_help_of_a_command_shows_its_usage_flags_and_examples() {
    for command in spec::COMMANDS {
        let text = help::command(command);
        assert!(text.contains(&format!("Usage: azdrive {}", command.usage)), "{}", command.name);
        for flag in command.flags {
            assert!(text.contains(&format!("--{}", flag.long)), "{}: --{}", command.name, flag.long);
        }
        for example in command.examples {
            assert!(text.contains(example), "{}", command.name);
        }
    }
}

#[test]
fn the_top_help_lists_every_command_the_mail_sides_and_the_flags_of_all() {
    let text = help::top();
    for command in spec::COMMANDS {
        assert!(text.contains(command.name), "{}", command.name);
    }
    for side in ["deliver", "sync", "monitor", "version"] {
        assert!(text.contains(side), "{side}");
    }
    assert!(text.contains("--json") && text.contains("--quiet") && text.contains("--help"));
    assert!(help::exit_codes().contains("65") && help::exit_codes().contains("integrity"));
    assert!(help::environment().contains("AZDRIVE_SECRET_FILE"));
}

#[test]
fn the_exit_codes_are_a_table_without_repeats_and_no_environment_variable_holds_a_secret() {
    let codes: BTreeSet<i32> = exit::TABLE.iter().map(|(code, _, _)| *code).collect();
    assert_eq!(codes.len(), exit::TABLE.len());
    for (code, name, meaning) in &exit::TABLE {
        assert!(!name.is_empty() && !meaning.is_empty(), "{code}");
    }
    for (name, _) in spec::ENVIRONMENT {
        assert!(name.starts_with("AZDRIVE_"), "{name}");
        for secret in ["TOKEN", "PASSWORD", "SECRET_KEY", "SECRET_ACCESS"] {
            assert!(!name.contains(secret), "{name} would hold a secret");
        }
    }
}

#[test]
fn the_completions_know_every_command_and_flag_in_the_three_shells() {
    for shell in completions::SHELLS {
        let script = completions::script(shell).unwrap();
        for word in spec::first_words() {
            assert!(script.contains(word), "{shell}: {word}");
        }
        for command in spec::COMMANDS {
            for flag in command.flags {
                assert!(script.contains(flag.long), "{shell}: {} --{}", command.name, flag.long);
            }
        }
        for word in ["deliver", "sync", "version"] {
            assert!(script.contains(word), "{shell}: {word}");
        }
    }
    assert!(completions::script("powershell").is_none());
    assert!(completions::bash().contains("complete -o default -F _azdrive azdrive"));
    assert!(completions::fish().contains("complete -c azdrive"));
}

#[test]
fn the_man_page_is_roff_and_says_what_help_says() {
    let page = man::page();
    assert!(page.starts_with(".TH AZDRIVE 1"));
    for command in spec::COMMANDS {
        assert!(page.contains(&man::escape(command.summary)), "{}", command.name);
    }
    for (code, name, _) in &exit::TABLE {
        assert!(page.contains(&format!(".B {code}\n{}", man::escape(name))), "{code}");
    }
    assert!(page.contains("PUBLIC key"));
    assert_eq!(man::escape("a-b\\c"), "a\\-b\\\\c");
    assert_eq!(man::escape(".hidden"), "\\&.hidden");
}

/// The words that turn a sentence of the help into a statement of what a command lacks.
static NEGATIVE: [&str; 14] = [
    "not", "no", "never", "nothing", "neither", "nor", "without", "cannot", "can't", "doesn't", "don't", "didn't", "isn't", "won't",
];

/// The negative words of a text. A flag such as `--no-check` or a value such as `not_encrypted` is one word.
fn negative_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '_' | '-'))
        .map(str::to_lowercase)
        .filter(|word| NEGATIVE.contains(&word.as_str()))
        .collect()
}

/// The prose of the manual page: the lines that are text, with the roff escapes of a hyphen and a dot taken out.
fn prose_of_the_page() -> String {
    man::page()
        .lines()
        .filter(|line| !line.starts_with('.') && !line.starts_with('$'))
        .map(|line| line.replace("\\-", "-").replace("\\&", ""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_help_says_what_the_commands_do() {
    let mut texts: Vec<(String, String)> = Vec::new();
    for command in spec::all_commands() {
        texts.push((format!("{}: summary", command.name), command.summary.to_string()));
        texts.push((format!("{}: details", command.name), command.details.to_string()));
        for flag in command.flags {
            texts.push((format!("{} --{}", command.name, flag.long), flag.help.to_string()));
        }
    }
    let every_flag = spec::GLOBAL_FLAGS.iter().chain(spec::cloud_flags()).chain(std::iter::once(&spec::HELP));
    for flag in every_flag {
        texts.push((format!("--{}", flag.long), flag.help.to_string()));
    }
    for (name, meaning) in spec::ENVIRONMENT {
        texts.push((name.to_string(), meaning.to_string()));
    }
    texts.push(("azdrive --help".to_string(), help::top()));
    texts.push(("azdrive help environment".to_string(), help::environment()));
    texts.push(("the manual page".to_string(), prose_of_the_page()));
    #[cfg(feature = "cloud")]
    {
        texts.push(("azdrive help cloud".to_string(), help::cloud()));
        let reference = tools::reference::markdown();
        texts.push(("the reference".to_string(), reference.lines().skip(1).collect::<Vec<_>>().join("\n")));
    }
    assert!(texts.len() > 150, "{} texts", texts.len());
    for (name, text) in &texts {
        assert_eq!(negative_words(text), Vec::<String>::new(), "{name}: {text}");
    }
}

#[test]
fn the_program_runs_the_help_the_completions_and_the_man_page() {
    let mut w = World::bare("spec-run");
    let top = w.run(&["--help"], b"");
    assert_eq!(top.code, 0);
    assert_eq!(top.out(), help::top());
    let put = w.run(&["put", "--help"], b"");
    assert_eq!((put.code, put.out()), (0, help::command(spec::find("put").unwrap())));
    assert_eq!(w.run(&["help", "put"], b"").out(), put.out(), "azdrive help put is azdrive put --help");
    assert_eq!(w.run(&["get", "x", "--help", "--bogus"], b"").code, 0, "--help wins over what follows");
    assert_eq!(w.run(&["help", "exit-codes"], b"").out(), help::exit_codes());
    assert_eq!(w.run(&["help", "environment"], b"").out(), help::environment());
    assert_eq!(w.run(&["help", "nothing"], b"").code, 64);

    let bash = w.run(&["completions", "bash"], b"");
    assert_eq!((bash.code, bash.out()), (0, completions::bash()));
    assert_eq!(w.run(&["completions", "tcsh"], b"").code, 64);
    assert_eq!(w.run(&["completions"], b"").code, 64);
    assert!(w.run(&["man"], b"").out().starts_with(".TH AZDRIVE 1"));
    assert_eq!(w.run(&["man", "extra"], b"").code, 64);

    let none = w.run(&[], b"");
    assert_eq!(none.code, 64);
    assert!(none.stderr.contains("Usage: azdrive <command>"), "{}", none.stderr);
    let unknown = w.run(&["frobnicate"], b"");
    assert_eq!(unknown.code, 64);
    assert!(unknown.stderr.contains("unknown command frobnicate"), "{}", unknown.stderr);
}

#[test]
fn the_front_door_leads_the_commands_of_this_side_here_and_leaves_the_others() {
    let a = words("put - backups/x");
    assert_eq!(route(&a), Ok(Route::Tools(&a)));
    let b = words("--help");
    assert_eq!(route(&b), Ok(Route::Tools(&b)));
    for word in spec::first_words() {
        let line = words(word);
        assert_eq!(route(&line), Ok(Route::Tools(&line)), "{word}");
    }
    assert!(matches!(route(&words("deliver check")), Ok(Route::Deliver(_))));
    assert!(matches!(route(&words("sync run")), Ok(Route::Sync(_))));
    assert_eq!(route(&words("version")), Ok(Route::Version));
    assert!(route(&words("Put")).is_err());
    assert!(crate::app::version_text().contains("TOOLS=1\n"));
    assert!(crate::app::version_text().contains("SEAL_SUITE=5\n"));
}

#[test]
fn flags_are_read_in_every_spelling_a_script_uses() {
    let p = parse("put", "- backups/x --kind pgdump --recipient=a.pub -q --create-only").unwrap();
    assert_eq!(p.positionals, ["-", "backups/x"]);
    assert_eq!(p.value("kind"), Some("pgdump"));
    assert_eq!(p.value("recipient"), Some("a.pub"));
    assert!(p.has("quiet") && p.has("create-only") && !p.has("plain"));

    let p = parse("put", "-r first.pub -r second.pub - x").unwrap();
    assert_eq!(p.value("recipient"), Some("second.pub"), "the last one wins");
    assert_eq!(p.values("recipient"), ["first.pub", "second.pub"]);

    let p = args::parse(
        spec::find("put").unwrap(),
        &["--".to_string(), "--not-a-flag".to_string(), "x".to_string()],
    )
    .unwrap();
    assert_eq!(p.rest, ["--not-a-flag", "x"]);
    assert!(p.positionals.is_empty());
}

#[test]
fn a_wrong_command_line_is_a_usage_failure_that_says_what_is_wrong() {
    for (line, needle) in [
        ("x --bogus", "unknown flag --bogus"),
        ("x -z", "unknown flag -z"),
        ("x -qq", "unknown flag -qq"),
        ("x --kind", "needs a value"),
        ("x -r", "needs a value"),
        ("x --json=1", "takes no value"),
        ("x --recip=a", "unknown flag"),
    ] {
        let failure = parse("put", line).unwrap_err();
        assert_eq!(failure.exit, 64, "{line}");
        assert!(failure.message.contains(needle), "{line}: {}", failure.message);
    }
    let many = vec!["a".to_string(); args::MAX_ARGS + 1];
    assert_eq!(args::parse(spec::find("put").unwrap(), &many).unwrap_err().exit, 64);
    let long = vec!["a".repeat(args::MAX_ARG_BYTES + 1)];
    assert_eq!(args::parse(spec::find("put").unwrap(), &long).unwrap_err().exit, 64);
}

fn vars(pairs: &[(&str, &str)]) -> Vars {
    pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
}

#[test]
fn a_flag_beats_the_environment_and_the_environment_beats_the_config_file() {
    let dir = TestDir::new("config-order");
    let file = dir.join("config");
    perm::write_file(
        &file,
        b"# a comment\nexport AZDRIVE_RECIPIENT=\"from-file.pub\"\nAZDRIVE_SECRET_FILE='from-file.key'\nAZDRIVE_PREFIX=/file-prefix\nOTHER=1\n",
        0o644,
        true,
    )
    .unwrap();
    let home = dir.join("home");
    let base = [("AZDRIVE_CONFIG", file.to_str().unwrap()), ("HOME", home.to_str().unwrap())];

    let p = parse("put", "- x").unwrap();
    let s = config::resolve(&p, &vars(&base)).unwrap();
    assert_eq!(s.recipient.as_deref().and_then(|p| p.to_str()), Some("from-file.pub"));
    assert_eq!(s.secret_file.as_deref().and_then(|p| p.to_str()), Some("from-file.key"));
    assert_eq!(s.prefix, "file-prefix/", "a prefix has no leading slash and one trailing");
    assert_eq!(s.config_file.as_deref(), Some(file.as_path()));
    assert!(!s.json && !s.quiet);

    let mut with_env = base.to_vec();
    with_env.push(("AZDRIVE_RECIPIENT", "from-env.pub"));
    with_env.push(("AZDRIVE_JSON", "yes"));
    let s = config::resolve(&p, &vars(&with_env)).unwrap();
    assert_eq!(s.recipient.as_deref().and_then(|p| p.to_str()), Some("from-env.pub"));
    assert!(s.json);

    let p = parse("login", "--recipient from-flag.pub --prefix cli -q").unwrap();
    let s = config::resolve(&p, &vars(&with_env)).unwrap();
    assert_eq!(s.recipient.as_deref().and_then(|p| p.to_str()), Some("from-flag.pub"));
    assert_eq!(s.prefix, "cli/");
    assert!(s.quiet);
}

#[test]
fn a_config_file_that_is_named_must_be_there_and_must_not_be_writable_by_others() {
    let dir = TestDir::new("config-modes");
    let p = parse("ls", "").unwrap();
    let missing = config::resolve(&p, &vars(&[("AZDRIVE_CONFIG", dir.join("nope").to_str().unwrap())])).unwrap_err();
    assert_eq!((missing.exit, missing.code.as_str()), (78, "config-missing"));

    let file = dir.join("config");
    std::fs::write(&file, "AZDRIVE_JSON=1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
        let open = config::resolve(&p, &vars(&[("AZDRIVE_CONFIG", file.to_str().unwrap())])).unwrap_err();
        assert_eq!((open.exit, open.code.as_str()), (78, "file-too-open"));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let s = config::resolve(&p, &vars(&[("AZDRIVE_CONFIG", file.to_str().unwrap())])).unwrap();
    assert!(s.json);

    let big = dir.join("big");
    std::fs::write(&big, vec![b'#'; (config::MAX_CONFIG_BYTES + 1) as usize]).unwrap();
    let too_big = config::resolve(&p, &vars(&[("AZDRIVE_CONFIG", big.to_str().unwrap())])).unwrap_err();
    assert_eq!(too_big.code, "file-too-big", "a file over the cap is refused, never read in part");
}

#[test]
fn the_folders_follow_the_home_the_xdg_variables_and_the_system_flag() {
    let p = parse("ls", "").unwrap();
    let s = config::resolve(&p, &vars(&[("HOME", "/home/ann")])).unwrap();
    if !cfg!(windows) {
        assert_eq!(s.config_dir, std::path::Path::new("/home/ann/.config/azdrive"));
        assert_eq!(s.state_dir, std::path::Path::new("/home/ann/.local/state/azdrive"));
        let s = config::resolve(&p, &vars(&[("HOME", "/home/ann"), ("XDG_CONFIG_HOME", "/x/cfg"), ("XDG_STATE_HOME", "/x/st")])).unwrap();
        assert_eq!(s.config_dir, std::path::Path::new("/x/cfg/azdrive"));
        assert_eq!(s.state_dir, std::path::Path::new("/x/st/azdrive"));
        let s = config::resolve(&p, &vars(&[("HOME", "/home/ann"), ("AZDRIVE_CONFIG_DIR", "/c"), ("AZDRIVE_STATE_DIR", "/s")])).unwrap();
        assert_eq!((s.config_dir.as_path(), s.state_dir.as_path()), (std::path::Path::new("/c"), std::path::Path::new("/s")));
        let system = parse("login", "--system").unwrap();
        let s = config::resolve(&system, &vars(&[("HOME", "/home/ann")])).unwrap();
        assert_eq!(s.config_dir, std::path::Path::new("/etc/azdrive"));
        assert_eq!(s.state_dir, std::path::Path::new("/var/lib/azdrive"));
        let none = config::resolve(&p, &vars(&[])).unwrap();
        assert_eq!(none.config_dir, std::path::Path::new("/etc/azdrive"), "no home: the folder of the computer");
    }
    let candidates = s.link_candidates();
    assert_eq!(candidates.len(), 2);
    assert!(candidates[0].ends_with("link.json") && candidates[1].ends_with("link.json"));
}

#[test]
fn the_environment_file_is_read_like_an_environment_file_of_systemd() {
    let parsed = config::parse_env_file(
        "  # c\n\nAZDRIVE_A=1\nexport AZDRIVE_B = two \nAZDRIVE_C=\"quoted value\"\nAZDRIVE_D='single'\nnot a pair\nOTHER=x\nAZDRIVE_BAD KEY=y\nAZDRIVE_E=a=b\n",
    );
    assert_eq!(parsed.get("AZDRIVE_A").map(String::as_str), Some("1"));
    assert_eq!(parsed.get("AZDRIVE_B").map(String::as_str), Some("two"));
    assert_eq!(parsed.get("AZDRIVE_C").map(String::as_str), Some("quoted value"));
    assert_eq!(parsed.get("AZDRIVE_D").map(String::as_str), Some("single"));
    assert_eq!(parsed.get("AZDRIVE_E").map(String::as_str), Some("a=b"), "only the first = splits");
    assert_eq!(parsed.len(), 5, "other keys and bad lines are left out: {parsed:?}");
    assert!(config::wanted_var("AZDRIVE_X") && config::wanted_var("HOME") && !config::wanted_var("AWS_SECRET_ACCESS_KEY"));
}

#[test]
fn every_kind_of_a_verb_error_has_an_exit_code_and_a_stable_word() {
    let expected = [
        (OpsErrorKind::Usage, 64, "usage"),
        (OpsErrorKind::TryLater, 75, "storage-down"),
        (OpsErrorKind::Denied, 77, "denied"),
        (OpsErrorKind::NotFound, 66, "not-found"),
        (OpsErrorKind::Conflict, 12, "exists"),
        (OpsErrorKind::StorageFull, 11, "storage-full"),
        (OpsErrorKind::Unsupported, 1, "unsupported"),
        (OpsErrorKind::Io, 74, "io"),
        (OpsErrorKind::Cancelled, 1, "cancelled"),
        (OpsErrorKind::Integrity, 65, "integrity"),
        (OpsErrorKind::Limit, 11, "limit"),
        (OpsErrorKind::Other, 1, "failed"),
    ];
    assert_eq!(expected.len(), OpsErrorKind::ALL.len(), "a kind is missing in this table");
    for (kind, code, word) in expected {
        let failure = from_ops(&OpsError::new(kind, "the reason"), "get");
        assert_eq!((failure.exit, failure.code.as_str()), (code, word), "{kind:?}");
        assert_eq!(failure.message, "get: the reason");
        assert!(exit::TABLE.iter().any(|(c, _, _)| *c == failure.exit), "{code} is not in the table");
    }
    let prefixed = from_ops(&OpsError::new(OpsErrorKind::Integrity, "get: it is cut"), "get");
    assert_eq!(prefixed.message, "get: it is cut", "the verb's own prefix is not doubled");
    let json = from_ops(&OpsError::new(OpsErrorKind::NotFound, "x"), "get").to_json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["exit"], 66);
}

#[test]
fn a_file_is_written_whole_or_not_at_all_and_never_over_another_without_asking() {
    let dir = TestDir::new("perm-files");
    let target = dir.join("sub/dir/file.bin");
    let mut part = perm::PartFile::create(&target, 0o600, false).unwrap();
    {
        use std::io::Write;
        part.writer().write_all(b"hello").unwrap();
    }
    assert!(!target.exists(), "nothing is at the target before the commit");
    part.commit().unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"hello");

    let refused = perm::PartFile::create(&target, 0o600, false).err().unwrap();
    assert_eq!((refused.exit, refused.code.as_str()), (73, "exists"));
    let dropped = perm::PartFile::create(&target, 0o600, true).unwrap();
    drop(dropped);
    assert_eq!(std::fs::read(&target).unwrap(), b"hello", "a part file that is dropped changes nothing");
    let names: Vec<String> = std::fs::read_dir(target.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, ["file.bin"], "and leaves no temporary file");

    let folder = perm::PartFile::create(target.parent().unwrap(), 0o600, true).err().unwrap();
    assert_eq!(folder.code, "is-folder");

    assert_eq!(perm::write_file(&target, b"x", 0o600, false).unwrap_err().exit, 73);
    perm::write_file(&target, b"replaced", 0o600, true).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"replaced");
}

#[test]
fn a_file_is_read_up_to_its_cap_and_a_secret_file_must_be_private() {
    let dir = TestDir::new("perm-read");
    let file = dir.join("f");
    std::fs::write(&file, b"12345").unwrap();
    assert_eq!(perm::read_capped(&file, 5).unwrap(), b"12345");
    assert_eq!(perm::read_capped(&file, 4).unwrap_err().code, "file-too-big");
    assert_eq!(perm::read_capped(&dir.join("none"), 5).unwrap_err().exit, 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (mode, private, writable) in [(0o600, true, true), (0o640, false, true), (0o644, false, true), (0o664, false, false)] {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(perm::check_private(&file, "x").is_ok(), private, "{mode:o}");
            assert_eq!(perm::check_not_writable(&file, "x").is_ok(), writable, "{mode:o}");
        }
    }
}

#[test]
fn durations_sizes_and_stamps_read_as_people_expect() {
    use tools::timefmt;
    assert_eq!(timefmt::size(0), "0 B");
    assert_eq!(timefmt::size(1023), "1023 B");
    assert_eq!(timefmt::size(1536), "1.5 KiB");
    assert_eq!(timefmt::size(5 * 1024 * 1024 * 1024), "5.0 GiB");
    assert_eq!(timefmt::duration(3.24), "3.2 s");
    assert_eq!(timefmt::duration(245.0), "4 min 5 s");
    assert_eq!(timefmt::duration(7380.0), "2 h 3 min");
    assert_eq!(timefmt::utc(crate::tools_harness::NOW), "2026-12-09 10:00:00");
    assert_eq!(timefmt::stamp(crate::tools_harness::NOW), "20261209T100000Z");
    assert_eq!(timefmt::parse_stamp("20261209T100000Z"), Some(crate::tools_harness::NOW));
    assert_eq!(timefmt::parse_stamp("20261309T100000Z"), None);
    assert_eq!(timefmt::parse_stamp("2026-12-09"), None);
}
