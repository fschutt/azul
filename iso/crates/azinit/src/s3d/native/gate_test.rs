//! What the source of `native/` says about itself, read as text: these rules hold for code that nobody has
//! written yet, and no test of what the code does can hold them.

use std::path::Path;

use azlin_proto::pins::gate::code;
use azlin_proto::pins::source::{lex_spans, Tok};

/// The files of the door: whatever a stranger sends is read in one of them.
const DOOR: &[&str] = &[
    "between.rs",
    "settings.rs",
    "door.rs",
    "door/far.rs",
    "door/length.rs",
    "door/places.rs",
    "door/stream.rs",
    "door/window.rs",
    "door/words.rs",
];

/// Everything in `native/` that is no test, with its code: comments and tests are left out.
fn sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/s3d/native");
    let mut folders = vec![root.clone()];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&root).unwrap();
            let name = name.to_str().unwrap().replace('\\', "/");
            if name.ends_with(".rs") && !name.ends_with("_test.rs") {
                found.push((name, code(&std::fs::read_to_string(&path).unwrap())));
            }
        }
    }
    found.sort();
    found
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The words of `text` with what stands directly before and after each.
fn words(text: &str) -> Vec<(&str, &str, &str)> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut found = Vec::new();
    while at < bytes.len() {
        if !is_word(bytes[at]) {
            at += 1;
            continue;
        }
        let from = at;
        while at < bytes.len() && is_word(bytes[at]) {
            at += 1;
        }
        found.push((&text[..from], &text[from..at], &text[at..]));
    }
    found
}

/// `text` with spaces in place of its strings. `target: "azlin::native"` is a word for the log and names
/// nothing in the code.
fn without_strings(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for (token, place) in lex_spans(text).0 {
        if matches!(token, Tok::Str(_)) {
            bytes[place].fill(b' ');
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// The paths of `text` that begin at a crate, each up to its fourth name:
/// `azlin_proto::contract4::native::Status`, `crate::s3d::native::settings`.
fn paths(text: &str) -> Vec<String> {
    let text = without_strings(text);
    let begins = words(&text)
        .into_iter()
        .filter(|(before, word, after)| {
            after.starts_with("::")
                && !before.ends_with("::")
                && word.starts_with(|first: char| first.is_ascii_lowercase())
        })
        .map(|(_, word, after)| {
            let rest: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            let whole = format!("{word}{rest}");
            let names: Vec<&str> = whole.split("::").take(4).collect();
            names.join("::")
        });
    begins.collect()
}

/// What the door may name. Everything else is refused, so that a new name is a decision and not an
/// oversight.
fn the_door_may(path: &str) -> bool {
    let libraries = [
        "std",
        "noq",
        "rustls",
        "aws_lc_rs",
        "tokio",
        "bytes",
        "log",
        "thiserror",
        // the bytes of questions and answers, and nothing that acts on them
        "azlin_wire",
    ];
    // the numbers of the language: `u64::from`, `u32::MAX`
    let numbers = ["u16", "u32", "u64", "usize"];
    // its own files, and what they import by one name (`use std::io`)
    let own = ["places", "stream", "window", "words", "io", "watch"];
    let shared = [
        "azlin_proto::budget",
        "azlin_proto::units",
        "azlin_proto::contract4::native",
        "crate::s3d::native::between",
        "crate::s3d::native::settings",
        // the line to the store, when that is another program: init has made it
        "crate::util::line",
    ];
    let first = path.split("::").next().unwrap_or_default();
    match first {
        // of the standard library no file, no environment, no other program and no other socket
        "std" => !["fs", "env", "process", "os", "path"].iter().any(|closed| {
            path.starts_with(&format!("std::{closed}")) || path == format!("std::{closed}")
        }),
        // UDP comes in open, and there is no other way out
        "tokio" => !["fs", "net", "process"]
            .iter()
            .any(|closed| path.starts_with(&format!("tokio::{closed}"))),
        "self" => true,
        // the parent of the door, and no further
        "super" => {
            let second = path.split("::").nth(1).unwrap_or_default();
            second.is_empty()
                || ["between", "settings", "Limits", "length", "window", "words"].contains(&second)
        }
        _ => {
            libraries.contains(&first)
                || numbers.contains(&first)
                || own.contains(&first)
                || shared
                    .iter()
                    .any(|known| path == *known || path.starts_with(&format!("{known}::")))
        }
    }
}

/// The part that reads the bytes of a stranger names no store, no key, no file and no other program. RED
/// when somebody writes `use crate::s3d::Node` into it, or lets it read the seed.
#[test]
fn the_door_names_no_store() {
    let sources = sources();
    for wanted in DOOR {
        let (_, code) = sources
            .iter()
            .find(|(name, _)| name == wanted)
            .unwrap_or_else(|| panic!("{wanted} is not there"));
        for path in paths(code) {
            assert!(the_door_may(&path), "{wanted} names `{path}`");
        }
    }
    // every file under door/ is on the list
    for (name, _) in &sources {
        let is_door = name.starts_with("door") || DOOR.contains(&name.as_str());
        assert!(!is_door || DOOR.contains(&name.as_str()), "{name}");
    }
}

/// The verbs know no socket: they work the same when the door is another program.
#[test]
fn the_verbs_know_no_socket() {
    for (name, code) in sources() {
        if DOOR.contains(&name.as_str()) || name == "mod.rs" {
            continue;
        }
        for path in paths(&code) {
            let socket = ["noq::", "rustls::", "std::net", "tokio::net"]
                .iter()
                .any(|closed| path.starts_with(closed));
            assert!(!socket, "{name} names `{path}`");
        }
    }
}

/// Every setting comes in as a parameter. Nothing in `native/` asks the environment, a file or something
/// that holds for the whole process, so two nodes in one process do not share one.
#[test]
fn settings_are_read_in_main_only() {
    for (name, code) in sources() {
        for (before, word, after) in words(&code) {
            let closed = match word {
                "static" => !before.ends_with('\''),
                "env" | "option_env" => after.starts_with("::") || after.starts_with('!'),
                "OnceLock" | "LazyLock" | "thread_local" | "dev_build" | "BUILD"
                | "NODE_TOML_PATH" | "LOCAL_NODE" => true,
                "fs" => after.starts_with("::"),
                _ => false,
            };
            assert!(!closed, "{name} has `{word}`");
        }
    }
}

/// What came of something is an enum with a name for each case. RED for `Result<bool, _>` and for an error
/// that is only text: whoever calls would have to read the text to know what to do.
#[test]
fn what_came_of_it_is_an_enum() {
    for (name, code) in sources() {
        let flat: String = code.split_whitespace().collect();
        for closed in [
            "->Result<bool",
            "->Option<bool>",
            ",String>{",
            "->Result<Option<bool>",
        ] {
            assert!(!flat.contains(closed), "{name} has `{closed}`");
        }
    }
}

/// The kind of signature is chosen in one library, so that a new one is a change in one place.
#[test]
fn no_kind_of_signature_is_named() {
    for (name, code) in sources() {
        let small = code.to_ascii_lowercase();
        assert!(!small.contains("ed25519"), "{name} names a kind of key");
    }
}

/// The gates above see what they are to see.
#[test]
fn the_gates_find_what_they_look_for() {
    let found =
        paths("use crate::s3d::{Node}; let x = azlin_proto::keys::Seed::generate(); a.b();");
    assert_eq!(found, ["crate::s3d::", "azlin_proto::keys::Seed::generate"]);
    let found = paths("log::info!(target: \"azlin::native\", \"{}\", crate::s3d::name());");
    assert_eq!(found, ["log::info", "crate::s3d::name"]);
    for closed in [
        "crate::s3d::",
        "crate::s3d::Node",
        "azlin_proto::keys::Seed::generate",
        "azlin_proto::",
        "azlin_mesh::Me",
        "std::fs::read",
        "std::env::var",
        "tokio::net::TcpStream::connect",
        "super::super::Node",
        "super::verbs::Verbs",
    ] {
        assert!(!the_door_may(closed), "{closed}");
    }
}
