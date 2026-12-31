//! Gate: no old word is left in a command.
//!
//! The words of the command lines and every old spelling stand in `libs/agent-kit/src/words.rs`. This test reads every text of the
//! repository (code, help, window texts, scripts, workflows, documentation) and fails for each old spelling that stands behind the name
//! of its program. A text that says `azci node ls` sends a person to a command that does not exist.
//!
//! It is red until the commands are renamed, which happens in one change: there are no aliases.
//!
//! It does not see: a command that is put together at run time (`"$BIN" $verb`), an old word without the program's name, a right word
//! with the wrong meaning.

use azul_srcgate::{tree, workspace};

#[path = "../../agent-kit/src/words.rs"]
mod words;

use words::{
    Follows, Program, OLD_FLAGS, OLD_MESSAGES, OLD_TOOLS, RENAMES, SECRET_FLAGS, SECRET_VARIABLES,
    WORDS,
};

/// Which program a word of a text names. `$AZCI` and `${AZCI}` are how scripts write it.
fn program(token: &str) -> Option<Program> {
    let (variable, name) = match token.strip_prefix('$') {
        Some(rest) => (true, rest.trim_start_matches('{').trim_end_matches('}')),
        None => (false, token),
    };
    let name = name.rsplit('/').next().unwrap_or(name);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let name = if variable {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    };
    match name.as_str() {
        "azci" => Some(Program::Azci),
        "azproxy" => Some(Program::Azproxy),
        "azctl" | "AzCtl" => Some(Program::Azctl),
        "azdrive" => Some(Program::Azdrive),
        "azrun" => Some(Program::Azrun),
        "azlin-release" | "azlin_release" => Some(Program::AzlinRelease),
        _ => None,
    }
}

/// The parts of a line in which one command can stand: code spans, and the commands of a shell line.
fn spans(line: &str) -> impl Iterator<Item = &str> {
    line.split(['`', ';', '|'])
        .flat_map(|part| part.split("&&"))
}

/// The words of a span. Quotes, commas and brackets separate, so that an argument array `["node", "ls"]` reads like a command.
fn tokens(span: &str) -> Vec<&str> {
    span.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']' | '(' | ')' | '<' | '>')
    })
    .filter(|t| !t.is_empty())
    .collect()
}

/// What stands behind the program's name, without what may stand before the command.
fn behind<'a>(program: Program, mut rest: &'a [&'a str]) -> &'a [&'a str] {
    loop {
        rest = match rest {
            ["--json", more @ ..] => more,
            ["ctl" | "--cli", more @ ..] if program == Program::Azctl => more,
            ["--env", _, more @ ..] if program == Program::Azctl => more,
            [first, more @ ..] if program == Program::Azctl && first.starts_with("--env=") => more,
            _ => return rest,
        };
    }
}

/// The words that follow `command` when the text begins with it. The end of a sentence may stick to the last word.
fn after<'a>(command: &str, rest: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let mut at = 0;
    let count = command.split(' ').count();
    for (i, word) in command.split(' ').enumerate() {
        let token = rest.get(at)?;
        let token = if i + 1 == count {
            token.trim_end_matches(['.', ':', '!', '?'])
        } else {
            *token
        };
        if token != word {
            return None;
        }
        at += 1;
    }
    Some(&rest[at..])
}

fn old_is_still_old(follows: Follows, last: &str, next: Option<&&str>) -> bool {
    match follows {
        Follows::Anything => true,
        // `azci network.` ends a sentence about the network and is no command
        Follows::NoWord => {
            !last.ends_with(['.', ':', '!', '?'])
                && next.is_none_or(|n| n.starts_with("--") || n.starts_with('#'))
        }
        Follows::NoneOf(new) => !new.contains(&next.map_or("", |n| n.trim_end_matches(['.', ':']))),
    }
}

/// Every old spelling in one line, as `old -> new`.
fn old_in(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    for span in spans(line) {
        let all = tokens(span);
        for (at, token) in all.iter().enumerate() {
            let Some(who) = program(token) else { continue };
            let rest = behind(who, &all[at + 1..]);
            for rename in RENAMES.iter().filter(|r| r.program == who) {
                let Some(more) = after(rename.old, rest) else {
                    continue;
                };
                let last = rest[rename.old.split(' ').count() - 1];
                if old_is_still_old(rename.follows, last, more.first()) {
                    found.push(format!("{} -> {}", rename.old, rename.new));
                }
            }
            for old in OLD_FLAGS.iter().filter(|f| f.program == who) {
                let flags = if old.command.is_empty() {
                    Some(rest)
                } else {
                    after(old.command, rest)
                };
                // `cert set --cert FILE` is the new spelling
                if old.flag == "--cert" && flags.and_then(|f| f.first()) == Some(&"set") {
                    continue;
                }
                if flags.is_some_and(|flags| {
                    flags.iter().any(|t| t.split('=').next() == Some(old.flag))
                }) {
                    found.push(format!("{} {} -> {}", old.command, old.flag, old.instead));
                }
            }
            for (_, command, secret) in SECRET_FLAGS.iter().filter(|(p, ..)| *p == who) {
                if !command.is_empty() && after(command, rest).is_none() {
                    continue;
                }
                for (i, t) in rest.iter().enumerate() {
                    let value = match t.split_once('=') {
                        Some((name, value)) if name == *secret => Some(value),
                        None if t == secret => {
                            rest.get(i + 1).copied().filter(|v| !v.starts_with("--"))
                        }
                        _ => None,
                    };
                    if value.is_some_and(|v| v.trim_end_matches(['.', ':']) != "-") {
                        found.push(format!(
                            "{secret} VALUE -> {secret} - (a secret is never an argument)"
                        ));
                    }
                }
            }
        }
    }
    found
}

/// Whether `name` stands in `line` as a whole word.
fn names(line: &str, name: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices(name).any(|(at, _)| {
        !line[..at].chars().next_back().is_some_and(part)
            && !line[at + name.len()..].chars().next().is_some_and(part)
    })
}

/// The lines of a text; a line that ends with `\` goes on in the next, as in a shell.
fn lines(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for (i, line) in text.lines().enumerate() {
        let (body, goes_on) = match line.trim_end().strip_suffix('\\') {
            Some(body) => (body, true),
            None => (line, false),
        };
        match out.last_mut() {
            Some((_, whole)) if open => {
                whole.push(' ');
                whole.push_str(body);
            }
            _ => out.push((i + 1, body.to_string())),
        }
        open = goes_on;
    }
    out
}

const READ: &[&str] = &[
    "rs", "md", "ftl", "sh", "py", "mjs", "js", "yml", "yaml", "toml", "service", "timer", "ps1",
    "html", "svg", "txt", "json",
];

/// Where a variable that carried a secret is looked for. A workflow (`.yml`) may give the variable of its own step any name.
const VARIABLES_IN: &[&str] = &[".rs", ".md", ".ftl", ".sh", ".py", ".service", ".ps1"];

/// Old names of messages that are ordinary words, or that are still the names of entries in signed records (`space_rekey`,
/// `space_history`): a text of the plan may say them.
const ALSO_A_WORD: &[&str] = &[
    "delete",
    "cancel",
    "locate",
    "verify",
    "map",
    "prices",
    "refresh",
    "lockdown",
    "space_rekey",
    "space_history",
    "legal_hold",
];

/// History keeps the words of its time, `COMMANDS.md` is made from the program, and the table and this gate name the old words. The
/// pages of `planning/` say how it is now, so they are read.
fn is_read(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    let left_out = file.starts_with("third_party/")
        || name.starts_with("CHANGELOG")
        || name == "COMMANDS.md"
        || name == "api.json"
        || file == "libs/agent-kit/src/words.rs"
        || file == "libs/srcgate/tests/cli_words_gate.rs";
    !left_out
        && name
            .rsplit_once('.')
            .is_some_and(|(_, extension)| READ.contains(&extension))
}

#[test]
fn no_old_word_is_left_in_a_command() {
    let base = workspace();
    let files: Vec<String> = tree(&base)
        .unwrap()
        .into_iter()
        .filter(|f| is_read(f))
        .collect();
    assert!(
        files.len() > 1000,
        "{} files: the gate read the wrong place",
        files.len()
    );
    let mut left = Vec::new();
    for file in &files {
        let bytes = std::fs::read(base.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let text = String::from_utf8_lossy(&bytes);
        let variables = VARIABLES_IN.iter().any(|end| file.ends_with(end));
        for (number, line) in lines(&text) {
            let mut here = old_in(&line);
            here.extend(
                OLD_TOOLS
                    .iter()
                    .filter(|(old, _)| names(&line, old))
                    .map(|(old, new)| format!("{old} -> {new}")),
            );
            if variables {
                here.extend(
                    SECRET_VARIABLES
                        .iter()
                        .filter(|v| names(&line, v))
                        .map(|v| format!("{v} -> no secret comes from a variable")),
                );
            }
            left.extend(
                here.into_iter()
                    .map(|what| format!("{file}:{number}: {what}")),
            );
        }
    }
    assert!(
        left.is_empty(),
        "{} places with an old word:\n{}",
        left.len(),
        left.join("\n")
    );
}

#[test]
fn no_message_of_the_storage_protocol_has_an_old_name() {
    let base = workspace();
    let table = std::fs::read_to_string(base.join("libs/contract/src/native.rs")).unwrap();
    let golden = std::fs::read_to_string(base.join("libs/wire/tests/gate/golden.txt")).unwrap();
    assert!(
        table.contains("\"object_get\""),
        "the table of the messages is not here"
    );
    for (old, new) in OLD_MESSAGES {
        assert!(
            !table.contains(&format!("\"{old}\"")),
            "native.rs: {old} is {new} now"
        );
        for kind in ["question", "answer", "body", "refusal"] {
            let label = format!("{old} {kind}");
            assert!(
                !golden.lines().any(|l| l.starts_with(&label)),
                "golden.txt: {old} is {new} now"
            );
        }
    }
}

#[test]
fn the_plan_names_every_message_by_its_name_of_today() {
    let base = workspace();
    let pages: Vec<String> = tree(&base)
        .unwrap()
        .into_iter()
        .filter(|f| f.starts_with("planning/") && f.ends_with(".md"))
        .collect();
    assert!(
        pages.iter().any(|p| p == "planning/architecture.md"),
        "the plan is not here"
    );
    let mut left = Vec::new();
    for page in &pages {
        let text =
            std::fs::read_to_string(base.join(page)).unwrap_or_else(|e| panic!("{page}: {e}"));
        for (number, line) in text.lines().enumerate() {
            let old = OLD_MESSAGES
                .iter()
                .filter(|(old, _)| !ALSO_A_WORD.contains(old) && names(line, old));
            left.extend(old.map(|(old, new)| format!("{page}:{}: {old} -> {new}", number + 1)));
        }
    }
    assert!(
        left.is_empty(),
        "{} places with an old name of a message:\n{}",
        left.len(),
        left.join("\n")
    );
}

#[test]
fn a_planted_old_command_is_found() {
    for planted in [
        "run `azci node ls` to see them",
        "\"$AZCI\" mesh join --network home",
        "${AZCI} cache gc",
        "./target/release/azci run --dry",
        "the list: azci network",
        "`azproxy remove web1`",
        "azproxy control-link https://example.org/l/abc --proxy a",
        "azproxy control-key",
        "azproxy acme go-on",
        "azproxy acme new-account --network main",
        "AzCtl --cli drives bans",
        "azctl --env live rollout halt",
        "azctl watch alerts",
        "azctl report --discord",
        "azctl map end-key",
        "azctl map payments-key --file key.pem",
        "azctl map group-key",
        "azctl node add web --token abc123",
        "azproxy deploy public --key abc123",
        "azctl block remote-set --access-key=AKIA --secret-key -",
        "[\"azdrive\", \"cloud\", \"up\"]",
        "azdrive get a b --force",
        "azci remove box --ssh",
    ] {
        assert!(!old_in(planted).is_empty(), "not found: {planted}");
    }
    let joined = lines("azci run \\\n  --dry");
    assert_eq!(joined.len(), 1);
    assert!(!old_in(&joined[0].1).is_empty());
}

#[test]
fn a_command_of_today_and_a_sentence_are_left_alone() {
    for clean in [
        "azci list",
        "azci network list",
        "azci network create home",
        "the computers of the azci network.",
        "the azci network is signed",
        "azproxy network remove web1",
        "azproxy site remove old.example.org --proxy pages",
        "azproxy control-link set LINK",
        "azproxy control-key show",
        "azproxy deploy --key -",
        "printf %s \"$KEY\" | azproxy deploy public --key -",
        "azctl map key rotate",
        "azproxy cert set example.org --cert chain.pem",
        "azctl map payments-key set --file key.pem",
        "azctl map group-key revoke",
        "azctl node add web --token -",
        "azproxy install user@host --key id_ed25519",
        "azctl verify chunks",
        "azctl report list",
        "azctl map draft show",
        "azdrive put a b",
        "azproxy follows the link",
        "azci runs the job",
        "cargo test -p azlin-azci -- --list",
    ] {
        assert_eq!(old_in(clean), Vec::<String>::new(), "{clean}");
    }
}

/// A new spelling that the gate reads as an old one would keep it red for ever.
#[test]
fn the_table_does_not_contradict_itself() {
    let name = |p: Program| match p {
        Program::Azci => "azci",
        Program::Azproxy => "azproxy",
        Program::Azctl => "azctl",
        Program::Azdrive => "azdrive",
        Program::Azrun => "azrun",
        Program::AzlinRelease => "azlin-release",
    };
    let vocabulary: Vec<&str> = WORDS.iter().map(|w| w.word).collect();
    for (i, word) in vocabulary.iter().enumerate() {
        assert!(!vocabulary[i + 1..].contains(word), "{word} stands twice");
    }
    for word in WORDS {
        assert!(!word.means.is_empty(), "{}", word.word);
        // a word that takes something away for good is not one that another command undoes
        assert!(word.word != "delete" || word.effect == words::Effect::Destroys);
    }
    for rename in RENAMES {
        let line = format!("{} {}", name(rename.program), rename.new);
        assert_eq!(old_in(&line), Vec::<String>::new(), "{line}");
        assert_ne!(rename.old, rename.new);
    }
    for (_, new) in OLD_MESSAGES {
        assert!(OLD_MESSAGES.iter().all(|(old, _)| old != new), "{new}");
    }
}
