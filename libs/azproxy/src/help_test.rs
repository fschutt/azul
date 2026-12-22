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
fn the_first_screen_shows_the_first_run_and_seven_verbs_and_help_all_lists_every_verb() {
    let text = overview();
    for (command, does) in &FIRST_RUN {
        assert!(text.contains(&format!("  {command:<FIRST_RUN_WIDTH$} {does}\n")), "{command}");
    }
    let shown: Vec<&str> = text.lines().skip_while(|line| *line != "The seven verbs:").skip(1).take_while(|line| !line.is_empty()).map(|line| line.split_whitespace().next().unwrap()).collect();
    assert_eq!(shown, MAIN_VERBS);
    assert_eq!(MAIN_VERBS, ["install", "deploy", "status", "remove", "template", "package", "preview"]);
    for command in COMMANDS.iter().filter(|command| !MAIN_VERBS.contains(&command.name)) {
        assert!(!text.contains(&verb_line(command)), "{} is a verb of `help all`", command.name);
    }
    assert!(text.contains("azproxy help all") && text.contains("azproxy help limits"));
    let everything = all();
    for command in &COMMANDS {
        assert!(everything.contains(&verb_line(command)), "{}", command.name);
    }
    assert!(everything.contains("In this version:\n  an answer is the file") && everything.contains("azproxy help limits"));
    assert!(everything.contains("/var/lib/azproxy/sites/HOST/") && everything.contains("bridge.key") && everything.contains("--server and --node are --proxy"));
    assert!(text.lines().count() < 25, "{text}");
    for (name, screen) in [("the first screen", &text), ("help all", &everything)] {
        for line in screen.lines() {
            assert!(line.len() <= MAX_LINE, "{name}: {line}");
        }
    }
}

/// The longest line of a screen: one command, and what it does.
const MAX_LINE: usize = 260;

#[test]
fn every_verb_line_is_one_line_and_the_verbs_that_another_verb_covers_name_it() {
    for command in &COMMANDS {
        assert!(!command.summary.contains('\n') && verb_line(command).len() <= MAX_LINE, "{}", command.name);
    }
    for (name, sentence) in &INSTEAD {
        assert!(find(name).is_some(), "{name} is no verb");
        let mut words = sentence.split_whitespace();
        assert_eq!(words.next(), Some("azproxy"), "{name}: {sentence}");
        let verb = words.next().unwrap().trim_end_matches(',');
        assert!(find(verb).is_some(), "{name}: {verb} is no verb");
        assert!(sentence.len() <= MAX_LINE && !sentence.contains('\n'), "{name}");
        assert!(command_help(find(name).unwrap()).contains(&format!("\nSee also: {sentence}\n")), "{name}");
    }
    let mut names: Vec<&str> = INSTEAD.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), INSTEAD.len(), "a verb is covered once");
    for (name, others) in [("follow", "azproxy deploy LINK"), ("network", "azproxy status --network NAME"), ("list", "azproxy status")] {
        assert!(command_help(find(name).unwrap()).contains(others), "{name}");
    }
    assert!(command_help(find("network").unwrap()).contains("azproxy deploy --network NAME"));
    assert!(command_help(find("deploy").unwrap()).contains("LINK") && find("deploy").unwrap().usage.starts_with("deploy [FOLDER | FILE.sdt | LINK]"));
    assert!(!command_help(find("install").unwrap()).contains("See also:"));
}

#[test]
fn a_command_help_has_the_usage_the_flags_and_the_examples() {
    let text = command_help(find("install").unwrap());
    assert!(text.starts_with("azproxy install (--ssh USER@HOST[:PORT] | --server NAME) [--key FILE]"));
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
    assert!(text.contains("LimitNOFILE") && text.contains("65536") && text.contains(&format!("default of {} connections", limits.connections)), "{text}");
    assert!(text.contains(&format!("(per-address is {}, the most it can be)", limits.per_address)), "{text}");
}

#[test]
fn help_all_and_serve_say_where_the_sites_live_and_where_the_key_stays() {
    let text = all();
    assert!(text.contains("/var/lib/azproxy/sites/HOST/") && text.contains("bridge.key") && text.contains("each by its host"), "{text}");
    assert!(!text.contains("one site for each proxy"), "the proxy takes many sites now");
    let serve = command_help(find("serve").unwrap());
    assert!(serve.contains("/var/lib/azproxy/sites/HOST/") && serve.contains("421") && serve.contains("memory-mb") && serve.contains("bridge.key"), "{serve}");
    assert!(command_help(find("cert").unwrap()).contains("sites/HOST/tls/bundle.pem"));
    assert!(command_help(find("status").unwrap()).contains("the server of a link says why"));
}

#[test]
fn every_command_that_works_on_a_site_has_the_site_flag() {
    for name in ["follow", "accept", "connect", "package", "cert", "cert-check", "sync", "status"] {
        let command = find(name).unwrap();
        assert!(command.flags.iter().any(|flag| flag.name == "site" && flag.value == Some("HOST")), "{name}");
        assert!(command.usage.contains("--site HOST"), "{name}: {}", command.usage);
    }
    for name in ["serve", "install", "list", "keygen", "probe"] {
        assert!(!find(name).unwrap().flags.iter().any(|flag| flag.name == "site"), "{name} serves all the sites and has no site flag");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the sentences say what azproxy does

/// The sentences of a text: a stop, a question mark, an exclamation mark or a colon, then a space, ends one. Words in backticks stand
/// for one word.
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
        if matches!(c, '.' | '!' | '?' | ':') && chars.get(i + 1).is_some_and(|next| next.is_whitespace()) {
            out.push(std::mem::take(&mut current));
        }
    }
    out.push(current);
    out.into_iter().map(|sentence| sentence.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(':').to_string()).filter(|sentence| !sentence.is_empty()).collect()
}

/// Whether the sentence says what something does not do.
fn negative(sentence: &str) -> bool {
    sentence
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(str::to_lowercase)
        .any(|word| word.starts_with("noth") || matches!(word.as_str(), "not" | "no" | "never" | "neither" | "nor" | "without" | "cannot" | "can't" | "doesn't" | "don't" | "didn't" | "isn't" | "won't"))
}

/// Sentences that keep a negative word, each with the reason.
static ALLOWED: [(&str, &str); 0] = [];

/// The text a person reads before and while choosing a verb: both screens, the line of every verb, the sentences that name the verb
/// that covers another one, and the text of the caps.
fn prose() -> Vec<(String, String)> {
    let mut texts = vec![("the first screen".to_string(), overview()), ("help all".to_string(), all()), ("help limits".to_string(), limits_help())];
    for command in &COMMANDS {
        texts.push((format!("{}: summary", command.name), command.summary.to_string()));
    }
    for (name, sentence) in &INSTEAD {
        texts.push((format!("{name}: see also"), (*sentence).to_string()));
    }
    texts
}

#[test]
fn the_screens_the_verb_lines_and_the_caps_say_what_azproxy_does() {
    let texts = prose();
    let mut said = Vec::new();
    for (name, text) in &texts {
        for sentence in sentences(text) {
            if negative(&sentence) && !ALLOWED.iter().any(|(allowed, _)| *allowed == sentence) {
                said.push(format!("{name}: {sentence}"));
            }
        }
    }
    assert!(said.is_empty(), "sentences that say what azproxy does not do:\n{}", said.join("\n"));
    for (sentence, reason) in ALLOWED {
        assert!(reason.len() > 10, "{sentence}");
        assert!(texts.iter().any(|(_, text)| sentences(text).iter().any(|s| s == sentence)), "{sentence} is in no text");
    }
}

#[test]
fn the_sentence_reader_finds_what_it_is_meant_to_find() {
    assert_eq!(sentences("It runs. It `does not` run: it waits.\nAnother."), vec!["It runs.", "It X run", "it waits.", "Another."]);
    assert!(negative("It does not run."));
    assert!(negative("Run it without a server."));
    assert!(negative("Nothin' is left."));
    assert!(!negative("Run it on a server."));
    assert!(!negative("A note about nodes."));
}
