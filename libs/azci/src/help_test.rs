use super::*;
use crate::help_text::COMMANDS;

// ---------------------------------------------------------------------------------------------------------------
// reading the table

/// The words of a command line as a shell reads them: single quotes keep a word together.
fn split_words(text: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '\'' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    words.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        words.push(word);
    }
    words
}

/// Checks the flags of the words against the table of the command: each is one of its own, and a flag with a value has one.
fn flags_of_the_command(cmd: &Cmd, args: &[String]) -> Result<(), String> {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--" {
            break;
        }
        // every command answers a request for its help before it reads anything else
        if arg == "-h" || arg == "--help" {
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            let (_, value, _) = cmd.flag(arg).ok_or_else(|| format!("{arg}: not a flag of azci {}", cmd.name))?;
            if !value.is_empty() && it.next().is_none() {
                return Err(format!("{arg} needs a value"));
            }
        }
    }
    Ok(())
}

/// A command that needs the administrator of the machine begins with sudo.
fn without_sudo(line: &str) -> &str {
    line.strip_prefix("sudo ").unwrap_or(line)
}

/// A line that begins with `azci` or `sudo azci`: the command, its flags, and where the command has a parser that reads no file, that parser.
fn reads_as_a_command(line: &str, parsers: bool) -> Result<(), String> {
    let mut words = split_words(without_sudo(line));
    if words.remove(0) != "azci" {
        return Err(format!("{line}: begins with another word than azci"));
    }
    // the codes of the examples are made up: the parser gets codes that exist as codes
    let mut made = 0;
    for word in words.iter_mut() {
        let b = word.as_bytes();
        if b.len() == 12 && b[3] == b'-' && b[8] == b'-' {
            made += 1;
            *word = crate::job::Code::from_value(made).map(|c| c.text()).ok_or("no code")?;
        }
    }
    // the machine a command is meant for is no word of the command
    let mut args = Vec::new();
    let mut it = words.into_iter();
    while let Some(word) = it.next() {
        if word == "--node" || word == "--via" || (args.first().is_some_and(|a| a == "run") && (word == "-n" || word == "--network")) {
            it.next();
        } else {
            args.push(word);
        }
    }
    let names: Vec<&str> = args.iter().take(2).map(String::as_str).collect();
    if names.first() == Some(&"cache") {
        return crate::cache_help::validate(names.get(1).copied().unwrap_or(""), &args[2.min(args.len())..]);
    }
    let cmd = find(&names).ok_or_else(|| format!("{line}: no such command"))?;
    let rest = &args[cmd.name.split(' ').count()..];
    flags_of_the_command(cmd, rest).map_err(|why| format!("{line}: {why}"))?;
    if !parsers || rest.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(());
    }
    let read = match cmd.name {
        "run" if rest.iter().any(|a| a == "--on-push") => {
            let kept: Vec<String> = rest.iter().filter(|a| *a != "--on-push").cloned().collect();
            crate::ci_watch::parse(&kept).map(|_| ())
        }
        "run" if rest.first().is_some_and(|a| crate::is_ci_form(a)) => crate::ci_run::parse(rest).map(|_| ()),
        "run" => crate::parse_run(rest).map(|_| ()),
        "check" => crate::check::accepts(rest),
        "plan" => crate::plan::accepts(rest),
        "wait" => crate::follow::parse_wait(rest).map(|_| ()),
        "watch" => crate::follow::parse_watch(rest).map(|_| ()),
        "logs" => crate::logs::parse(rest).map(|_| ()),
        "credits" => crate::credits::parse(rest).map(|_| ()),
        _ => Ok(()),
    };
    read.map_err(|why| format!("{line}: {why}"))
}

// ---------------------------------------------------------------------------------------------------------------
// the commands that exist and the commands that the help lists

/// The words that start an arm of the dispatch of `command` in lib.rs, read from the source.
fn dispatch_words() -> Vec<String> {
    let source = include_str!("lib.rs");
    let start = source.find("pub fn command(args: &[String])").expect("the dispatch");
    let end = start + source[start..].find("\nfn job_named").expect("the end of the dispatch");
    let mut words = Vec::new();
    for line in source[start..end].lines() {
        if !line.starts_with("        \"") {
            continue;
        }
        let head = line.split("=>").next().unwrap_or("").split(" if ").next().unwrap_or("");
        words.extend(head.split('"').skip(1).step_by(2).map(str::to_string));
    }
    words
}

/// Words of the dispatch that the help does not list, each with the reason.
static NOT_LISTED: [(&str, &str); 7] = [
    ("tools", "another word for tool"),
    ("workarounds", "another word for workaround"),
    ("requests", "another word for node requests"),
    ("accept", "another word for node accept"),
    ("refuse", "another word for node refuse"),
    ("hook-run", "the process that azci starts for a job that ended, never typed"),
    ("log", "answers with the line that names logs"),
];

/// The words of the dispatch that exist in a build with the mesh only.
static MESH_WORDS: [&str; 10] = ["mesh", "join", "leave", "requests", "accept", "refuse", "update", "network", "set", "alert"];

#[test]
fn every_command_of_the_dispatch_is_in_the_help_and_every_command_in_the_help_exists() {
    let dispatch = dispatch_words();
    assert!(dispatch.len() > 40, "the dispatch was not read: {dispatch:?}");
    let text = top_text();
    for word in dispatch.iter().filter(|w| !w.starts_with("__") && !w.starts_with('-')) {
        if NOT_LISTED.iter().any(|(listed, _)| listed == word) {
            continue;
        }
        if (MESH_WORDS.contains(&word.as_str()) && !cfg!(feature = "mesh")) || (word == "gui" && !cfg!(feature = "gui")) {
            continue;
        }
        assert!(text.lines().any(|l| l.starts_with(&format!("  azci {word}"))), "the top-level help lists no line for `azci {word}`");
    }
    for cmd in COMMANDS.iter().filter(|cmd| cmd.group != Group::Topic) {
        let word = cmd.name.split(' ').next().unwrap();
        assert!(word == "help" || dispatch.iter().any(|w| w == word), "the help lists `azci {word}`, which the dispatch does not know");
    }
    for cache in crate::cache_help::COMMANDS.iter() {
        assert!(text.lines().any(|l| l.starts_with(&format!("  azci cache {} ", cache.name))), "azci cache {}", cache.name);
    }
    for (word, why) in NOT_LISTED {
        assert!(dispatch.iter().any(|w| w == word) || word == "log", "{word} ({why}) is no word of the dispatch");
    }
}

#[test]
fn every_line_of_the_top_level_help_is_one_command_that_the_dispatch_knows() {
    let dispatch = dispatch_words();
    for line in top_text().lines().filter(|l| l.starts_with("  azci ")) {
        let second = line.split_whitespace().nth(1).unwrap();
        if second.starts_with('-') || second.chars().all(|c| c.is_ascii_uppercase()) {
            continue;
        }
        assert!(second == "help" || dispatch.iter().any(|w| w == second), "{line}");
    }
}

#[test]
fn every_name_of_the_table_is_there_once_and_every_head_and_usage_begins_with_azci() {
    let mut seen = Vec::new();
    for cmd in COMMANDS.iter() {
        assert!(!seen.contains(&cmd.name), "{} twice", cmd.name);
        seen.push(cmd.name);
        assert!(cmd.group != Group::Topic || cmd.tops.is_empty(), "{}", cmd.name);
        for (head, about) in cmd.tops.iter() {
            assert!(without_sudo(head).starts_with("azci "), "{head}");
            assert!(!about.is_empty() && !about.ends_with('.'), "{head}");
        }
        for usage in cmd.usages.iter() {
            assert!(without_sudo(usage).starts_with("azci "), "{usage}");
        }
        assert!(cmd.sentence.ends_with('.'), "{}", cmd.name);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the examples

#[test]
fn every_example_and_every_usage_line_is_read_by_the_argument_parser_of_its_command() {
    let mut examples = 0;
    for cmd in COMMANDS.iter() {
        for (_, example) in cmd.examples.iter() {
            // the examples of a subject name commands of other entries: those are read by their own
            if let Err(why) = reads_as_a_command(example, true) {
                panic!("the example of `{}` is not read: {why}", cmd.name);
            }
            examples += 1;
        }
        for usage in cmd.usages.iter() {
            // `azci COMMAND --help` and `azci --version` name the program, whose words are no command
            if usage.starts_with("azci COMMAND") || usage.starts_with("azci --") {
                continue;
            }
            if let Err(why) = reads_as_a_command(usage, false) {
                panic!("the usage of `{}` is not read: {why}", cmd.name);
            }
        }
    }
    assert!(examples > 80, "{examples}");
}

#[test]
fn the_examples_of_run_are_the_forms_that_the_owner_named() {
    let run = find(&["run"]).unwrap();
    let examples: Vec<&str> = run.examples.iter().map(|(_, e)| *e).collect();
    for form in [
        "azci run -- 'cargo test'",
        "azci run ci:push",
        "azci run ci:pr",
        "azci run .github/workflows/ci.yml",
        "azci run --node box -- 'cargo test'",
        "azci run --attach -- 'cargo test'",
        "azci run --and-wait -- 'cargo test'",
    ] {
        assert!(examples.contains(&form), "{form}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the shape of the lines

fn azci_commands_in(line: &str) -> usize {
    let bytes = line.as_bytes();
    line.match_indices("azci ").filter(|(at, _)| bytes.get(at + 5).is_some_and(|c| c.is_ascii_lowercase())).count()
}

/// Every text with its name, as the help prints it.
fn rendered() -> Vec<(String, String)> {
    all_texts()
}

#[test]
fn no_line_of_any_help_holds_two_commands_an_alternative_or_a_gap() {
    for (name, text) in rendered() {
        let mut after_comment = false;
        for line in text.lines() {
            assert!(azci_commands_in(line) <= 1, "{name}: two commands in one line: {line}");
            assert!(!line.contains('|'), "{name}: a bar in: {line}");
            assert!(!line.contains("..."), "{name}: three dots in: {line}");
            assert!(!line.contains("and so on") && !line.contains(" etc"), "{name}: a gap in: {line}");
            if after_comment {
                assert!(line.starts_with("azci "), "{name}: an example that does not begin with azci: {line}");
            }
            after_comment = line.starts_with("# ");
            assert!(line.is_ascii(), "{name}: {line}");
        }
    }
}

#[test]
fn the_top_level_help_has_one_command_on_each_line_and_every_command_has_its_own_help() {
    let text = top_text();
    for cmd in COMMANDS.iter().filter(|c| c.group != Group::Topic) {
        for (head, about) in cmd.tops.iter() {
            let line = text.lines().find(|l| l.starts_with(&format!("  {head} "))).unwrap_or_else(|| panic!("no line for {head}"));
            assert!(line.ends_with(about), "{line}");
        }
        let words: Vec<&str> = cmd.name.split(' ').collect();
        let answer = requested(&format!("azci {} --help", cmd.name).split(' ').skip(1).map(str::to_string).collect::<Vec<_>>());
        assert!(answer.is_some_and(|a| a.is_ok_and(|t| t.starts_with(cmd.sentence))), "{words:?}");
    }
    assert!(text.lines().count() > 100, "{}", text.lines().count());
}

// ---------------------------------------------------------------------------------------------------------------
// what the help is asked

fn asked(words: &str) -> Option<Result<String, String>> {
    requested(&words.split_whitespace().map(str::to_string).collect::<Vec<_>>())
}

#[test]
fn help_answers_before_anything_runs_and_leaves_a_command_alone() {
    assert_eq!(asked("help").unwrap().unwrap(), top_text());
    assert_eq!(asked("--help").unwrap().unwrap(), top_text());
    let run = command_text(find(&["run"]).unwrap());
    assert_eq!(asked("help run").unwrap().unwrap(), run);
    assert_eq!(asked("run --help").unwrap().unwrap(), run);
    assert_eq!(asked("run ci:push -h").unwrap().unwrap(), run);
    assert_eq!(asked("--node box run --help").unwrap().unwrap(), run);
    assert_eq!(asked("uninstall --watcher --help").unwrap().unwrap(), command_text(find(&["uninstall"]).unwrap()));
    // the words after `--` are the command of a job
    assert!(asked("run -- grep -h x").is_none());
    assert!(asked("run --json -- cargo --help").is_none());
    // azci cache answers for itself
    assert!(asked("cache --help").is_none());
    assert!(asked("status").is_none());
    assert!(asked("help nowhere").unwrap().unwrap_err().contains("nowhere"));
}

#[test]
fn run_takes_the_ci_forms_as_ci_run_does_and_names_both_forms_for_anything_else() {
    for word in ["ci:push", "ci:pr", "ci:schedule", ".github/workflows/ci.yml", "build.yaml"] {
        assert!(crate::is_ci_form(word), "{word}");
    }
    for word in ["cargo", "--json", "--", "-n"] {
        assert!(!crate::is_ci_form(word), "{word}");
    }
    let store = crate::job::Store { root: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-help-test-{}", std::process::id())) };
    let one = crate::run_form(&store, &["cargo".to_string(), "test".to_string()], &crate::secrets::Given::default()).unwrap_err();
    assert!(one.contains("azci run -- 'cargo test'") && one.contains("azci run ci:push") && one.lines().count() == 1, "{one}");
    // the same words are read as the same request, whichever verb carries them
    for words in [&["ci:push", "--dry", "--json"][..], &["ci:pr", "--parallel", "2"], &[".github/workflows/ci.yml", "--dry"]] {
        let args: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        assert!(crate::ci_run::parse(&args).is_ok(), "{words:?}");
        assert_eq!(crate::ci_run::parse(&args), crate::ci_run::parse(&args.clone()));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the sentences say what azci does

/// The sentences of a text: a stop, a question mark, an exclamation mark or a colon, then a space, ends one. Words in backticks
/// stand for one word.
fn sentences(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut ticks = false;
    for c in text.chars() {
        if c == '`' {
            ticks = !ticks;
            if ticks {
                plain.push('X');
            }
        } else if !ticks {
            plain.push(c);
        }
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = plain.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c == '\n' {
            out.push(std::mem::take(&mut current));
            continue;
        }
        current.push(*c);
        if matches!(c, '.' | '!' | '?' | ':') && chars.get(i + 1).is_some_and(|n| n.is_whitespace()) {
            out.push(std::mem::take(&mut current));
        }
    }
    out.push(current);
    out.into_iter().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(':').to_string()).filter(|s| !s.is_empty()).collect()
}

/// Whether the sentence says what something does not do.
fn negative(sentence: &str) -> bool {
    sentence
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(str::to_lowercase)
        .any(|w| matches!(w.as_str(), "not" | "no" | "never" | "nothing" | "neither" | "nor" | "without" | "cannot" | "can't" | "doesn't" | "don't" | "didn't" | "isn't" | "won't"))
}

/// Sentences that keep a negative word, each with the reason. The names of two verdicts that azci check prints, a value of a flag and the name of a variable.
static ALLOWED: [(&str, &str); 4] = [
    ("needs a tool the store does not have", "the name of a verdict, which azci check prints for a job in the same words"),
    ("cannot be told from the file alone", "the name of a verdict, which azci check prints for a job in the same words"),
    ("MODE is ask (the default; it shows the command and asks once), yes (it runs the command) or no (it prints the command)", "no is one of the three values of the flag"),
    ("AZCI_NATIVE_WITHOUT=landlock also takes a kernel that lacks Landlock.", "without is a part of the name of the variable"),
];

/// The same for the commands that exist in a build with the mesh only: a build without it has no text with this sentence.
static ALLOWED_WITH_MESH: [(&str, &str); 1] =
    [("it sees no keys of other users and no process that lives for less than half a second.", "whoever relies on the watch has to know what gets past it")];

/// Every string of the product text that is prose: the sentences of the table, the skill, the hint of an agent and the tools of the
/// MCP server.
fn prose() -> Vec<(String, String)> {
    let mut texts = Vec::new();
    for cmd in COMMANDS.iter() {
        texts.push((format!("{}: sentence", cmd.name), cmd.sentence.to_string()));
        for (head, about) in cmd.tops.iter() {
            texts.push((format!("{head}"), about.to_string()));
        }
        for (_, comment) in cmd.examples.iter().map(|(c, e)| (e, c)) {
            texts.push((format!("{}: example", cmd.name), comment.to_string()));
        }
        for (flag, _, text) in cmd.flags.iter() {
            texts.push((format!("{} {flag}", cmd.name), text.to_string()));
        }
        for note in cmd.notes.iter() {
            texts.push((format!("{}: note", cmd.name), note.to_string()));
        }
    }
    for (name, text) in rendered() {
        if !name.starts_with("azci help ") || name == "azci help" {
            texts.push((name, text.lines().filter(|l| !l.trim_start().starts_with("azci ")).collect::<Vec<_>>().join("\n")));
        }
    }
    texts.push(("the skill".to_string(), crate::follow::SKILL.to_string()));
    texts.push(("the hint of an agent".to_string(), crate::agent::HINT.to_string()));
    texts.push(("the instructions of the MCP server".to_string(), crate::mcp::INSTRUCTIONS.to_string()));
    for (n, description) in crate::mcp::descriptions().into_iter().enumerate() {
        texts.push((format!("MCP tool {n}"), description.to_string()));
    }
    texts
}

#[test]
fn the_help_the_skill_and_the_tool_texts_say_what_azci_does() {
    let texts = prose();
    let allowed: Vec<(&str, &str)> = ALLOWED.iter().chain(ALLOWED_WITH_MESH.iter().filter(|_| cfg!(feature = "mesh"))).copied().collect();
    let mut said = Vec::new();
    for (name, text) in &texts {
        for sentence in sentences(text) {
            if negative(&sentence) && !allowed.iter().any(|(allowed, _)| *allowed == sentence) {
                said.push(format!("{name}: {sentence}"));
            }
        }
    }
    assert!(said.is_empty(), "sentences that say what azci does not do:\n{}", said.join("\n"));
    // an allowed sentence has a reason and is in a text
    for (sentence, reason) in allowed {
        assert!(reason.len() > 10, "{sentence}");
        assert!(texts.iter().any(|(_, text)| sentences(text).iter().any(|s| s == sentence)), "{sentence} is in no text");
    }
}

#[test]
fn the_sentence_reader_finds_what_it_is_meant_to_find() {
    assert_eq!(sentences("It runs. It `does not` run: it waits.\nAnother."), vec!["It runs.", "It X run", "it waits.", "Another."]);
    assert!(negative("It does not run."));
    assert!(negative("Run it without a node."));
    assert!(!negative("Run it on a node."));
    assert!(!negative("A note about nodes."));
}

#[cfg(feature = "gui")]
#[test]
fn the_short_help_names_the_window_word_and_says_why_none_opens() {
    let with = short_help(true);
    assert!(with.lines().any(|l| l == "azci gui opens the window."), "{with}");
    assert!(!with.contains("DISPLAY"), "{with}");
    let without = short_help(false);
    assert!(without.ends_with(azlin_start_mode::NO_DISPLAY), "{without}");
    for word in ["azci run", "azci status", "azci wait", "azci logs", "azci check", "azci help"] {
        assert!(with.contains(word), "{word}");
    }
    assert!(with.lines().all(|l| l.len() <= 80));
    assert!(with.is_ascii());
}

// ---------------------------------------------------------------------------------------------------------------
// the words that other words have taken over

fn said(name: &str, rest: &str) -> Option<String> {
    crate::removed_word(name, &rest.split_whitespace().map(str::to_string).collect::<Vec<_>>())
}

#[test]
fn every_removed_spelling_answers_one_line_that_names_the_word_to_type() {
    for (name, rest, names) in [
        ("setup", "", "tool store"),
        ("install", "", "azci install --ssh USER@HOST --key FILE"),
        ("install", "--print", "azci network create NAME"),
        ("ci", "run ci:push", "azci run ci:push"),
        ("ci", "watch", "azci run ci:push --on-push"),
        ("ci", "watch --remove", "azci uninstall --watcher"),
        ("ci", "status", "azci status"),
        ("ci", "cancel abc-defg-hij", "azci cancel CODE"),
        ("ci", "", "azci watch CODE"),
        ("remove", "--service", "azci uninstall"),
    ] {
        let line = said(name, rest).unwrap_or_else(|| panic!("azci {name} {rest} gives no answer"));
        assert!(line.contains(names) && line.lines().count() == 1, "azci {name} {rest}: {line}");
    }
    // the forms that exist are no removed spelling
    for (name, rest) in [("install", "--ssh me@box --key k"), ("install", "--lan me@box --key k"), ("install", "claude"), ("remove", "box"), ("remove", "box --ssh"), ("run", "ci:push"), ("status", ""), ("watch", "")] {
        assert_eq!(said(name, rest), None, "azci {name} {rest}");
    }
}

#[test]
fn n_and_network_are_taken_out_of_azci_run_only() {
    let take = |text: &str| crate::take_network(&text.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    let (network, rest) = take("run -n office -- cargo test").unwrap();
    assert_eq!((network.as_deref(), rest.join(" ")), (Some("office"), "run -- cargo test".to_string()));
    let (network, rest) = take("run --network office --json -- echo -n x").unwrap();
    assert_eq!((network.as_deref(), rest.join(" ")), (Some("office"), "run --json -- echo -n x".to_string()));
    // after `--` the words belong to the command of the job
    let (network, rest) = take("run -- echo -n x").unwrap();
    assert_eq!((network, rest.join(" ")), (None, "run -- echo -n x".to_string()));
    // the other commands keep their own flags: plan and check read --network themselves, logs answers for -n
    for text in ["plan f.yml --network fake:n.toml", "check f.yml --network none", "logs abc -n 5"] {
        let (network, rest) = take(text).unwrap();
        assert_eq!((network, rest.join(" ")), (None, text.to_string()));
    }
    assert!(take("run -n").unwrap_err().contains("-n needs the name of a network"));
}

// ---------------------------------------------------------------------------------------------------------------
// the usage lines of the commands with verbs

/// The commands whose usage line points to `--help`, each with the verbs or forms that its help names as `azci COMMAND VERB`.
static VERBS: &[(&str, &[&str])] = &[
    ("bench", &["machine", "time", "cost"]),
    ("forge", &["add", "ls", "run", "status", "wait", "log", "download", "delete"]),
    ("hooks", &["trust", "pending", "config"]),
    ("kvm", &["test", "setup", "teardown"]),
    ("workaround", &["ls", "prove"]),
    ("node", &["add", "ls", "update", "ignore-version"]),
    ("set", &["port", "disk-max", "relay", "compiled-modules", "native-from-members", "storage-location", "storage-when-full", "logs-passed-minutes", "logs-failed-days", "logs-stream", "logs-stream-kinds", "logs-important", "logs-shorten"]),
    ("metrics", &["CODE", "--jobs"]),
    ("trace", &["record", "replay", "static"]),
    ("regress", &["run", "tools", "baseline", "list"]),
    ("tool", &["pack", "replicate"]),
    ("native", &["allow", "forbid", "list", "setup"]),
];

#[test]
fn the_help_of_each_command_with_verbs_names_every_verb_as_azci_command_verb() {
    for (command, verbs) in VERBS {
        if MESH_WORDS.contains(command) && !cfg!(feature = "mesh") {
            continue;
        }
        let text = asked(&format!("{command} --help")).expect("an answer of the help").expect("a text of the help");
        for verb in verbs.iter() {
            assert!(text.contains(&format!("azci {command} {verb}")), "the help of {command} lacks the line of {verb}");
        }
    }
    let text = asked("node --help").expect("an answer of the help").expect("a text of the help");
    for verb in ["discover", "announce"] {
        assert!(text.contains(&format!("azci node {verb}")), "the help of node lacks the line of {verb}");
    }
}

/// Every file of the source folder, the test files too.
fn source_files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("the source folder") {
        let path = entry.expect("an entry of the source folder").path();
        if path.is_dir() {
            source_files(&path, found);
        } else {
            found.push(path);
        }
    }
    found.sort();
}

/// The text of every string literal of a source file that begins with `usage: azci `, with the line continuations of Rust taken out.
fn usage_literals(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = source[from..].find("\"usage: azci ").map(|n| n + from) {
        let bytes = source.as_bytes();
        let mut end = at + 1;
        while bytes[end] != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        let line = source[..at].matches('\n').count() + 1;
        found.push((line, source[at + 1..end].replace("\\\n", "")));
        from = end + 1;
    }
    found
}

#[test]
fn every_usage_line_of_the_code_is_one_line_and_a_help_that_it_names_exists() {
    let mut files = Vec::new();
    source_files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut wrong = Vec::new();
    let mut named = 0;
    for file in files.iter().filter(|f| f.extension().is_some_and(|e| e == "rs") && !f.to_string_lossy().ends_with("_test.rs")) {
        let source = std::fs::read_to_string(file).expect("a source file");
        for (line, usage) in usage_literals(&source) {
            let place = format!("{}:{line}", file.display());
            if usage.contains('\n') || usage.contains("\\n") {
                wrong.push(format!("{place}: the usage is more than one line"));
            }
            if usage.contains(" | azci ") {
                wrong.push(format!("{place}: the usage joins commands with a bar"));
            }
            // "(`azci node --help` lists the verbs)": the help of that command exists
            if let Some(start) = usage.find("(`azci ") {
                let words = &usage[start + "(`azci ".len()..];
                match words.find(" --help`") {
                    Some(stop) => {
                        named += 1;
                        let command: Vec<&str> = words[..stop].split(' ').collect();
                        // the words of the mesh have a help in a build with the mesh only; the source of the mesh is read in every build
                        let mesh_word_of_another_build = !cfg!(feature = "mesh") && MESH_WORDS.contains(&command[0]);
                        if find(&command).is_none() && !mesh_word_of_another_build {
                            wrong.push(format!("{place}: {command:?} names a help that is missing"));
                        }
                    }
                    None => wrong.push(format!("{place}: the usage opens a hint that lacks --help")),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "usage lines to fix:\n{}", wrong.join("\n"));
    assert!(named >= 14, "usage lines that name their help: {named}");
}

#[test]
fn every_file_of_the_source_folder_is_plain_ascii() {
    let mut files = Vec::new();
    source_files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    assert!(files.len() > 100, "files found: {}", files.len());
    let mut wrong = Vec::new();
    for file in &files {
        let bytes = std::fs::read(file).expect("a source file");
        for (n, line) in bytes.split(|b| *b == b'\n').enumerate() {
            if let Some(at) = line.iter().position(|b| *b > 127) {
                wrong.push(format!("{}:{}: byte {} at column {}", file.display(), n + 1, line[at], at + 1));
            }
        }
    }
    assert!(wrong.is_empty(), "bytes over 127 in the source folder:\n{}", wrong.join("\n"));
}
