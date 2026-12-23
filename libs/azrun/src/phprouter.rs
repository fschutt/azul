//! The router of an app on the server of PHP itself (`php -S ADDRESS [-t FOLDER] ROUTER`).
//!
//! PHP 8.3 reads the start file (`auto_prepend_file`) before each script that it finds by itself, and not before the router. A router that
//! requires the script, as every one does for an address that is no file (`/2026/12/a-post/`), would run it without the start file: without
//! the database of the relay, the mail door, the names of the hosts that the app may ask, and without the helpers and the tags of the packaged
//! site. So the runner puts a router of its own beside the start file and names that one in the command. It reads the start file and gives the
//! request to the router of the app: at the top level, so the variables of the app stay global, and with its answer, so `false` still lets the
//! server send the file or run the script. PHP reads the start file once more then, for the same request, and a newer PHP reads it before the
//! router too: the start file itself sees to it that it runs once ([`crate::phpwire::prepend_for`]). At an address that is no file PHP names the
//! router in `SCRIPT_FILENAME`, and the app finds its own there.

use std::path::Path;

use crate::{
    phpwire::{lines, php_string, settings, Lines, GUEST_SECRETS, PREPEND_FILE},
    plan::Plan,
};

/// The name of the file in the folder of the secrets.
pub static ROUTER_FILE: &str = "azl-router.php";

/// Which word of a command is the router.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Router {
    /// The command is no server of PHP, or one that finds its scripts by itself: PHP reads the start file before each of them.
    Absent,
    /// `word` is its place in the command, `path` the file as the guest sees it.
    Named { word: usize, path: String },
    /// The command is a server and has this word, which the runner does not know: nobody can say here which of the words is the router.
    Unread(String),
}

/// What the words of a command say before its first file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub router: Router,
    /// The place where one more setting (`-d`) stands behind all that were read, so that PHP takes it.
    pub end: usize,
}

/// Reads the words of a command as PHP does. `workdir` is the folder in which it starts.
#[must_use]
pub fn read(words: &[String], workdir: &str) -> Read {
    let mut serves = false;
    let mut at = 1;
    let (end, file) = loop {
        let Some(word) = words.get(at) else { break (words.len(), words.len()) };
        let mut letters = word.strip_prefix('-').unwrap_or_default().chars();
        match (letters.next(), letters.as_str()) {
            (None, _) => break (at, at),
            (Some('-'), "") => break (at, at + 1),
            // Each of them has a value: the rest of the word, or the next one.
            (Some(letter @ ('c' | 'd' | 'S' | 't')), rest) => {
                serves |= letter == 'S';
                at += if rest.is_empty() { 2 } else { 1 };
            }
            (Some('n' | 'q' | 'e' | 'C' | 'H'), "") => at += 1,
            (Some(_), _) => {
                let server = serves || words[at..].iter().any(|word| word.starts_with("-S") || word.starts_with("--server"));
                return Read { router: if server { Router::Unread(word.clone()) } else { Router::Absent }, end: at };
            }
        }
    };
    let router = match words.get(file) {
        // The value is not known before the start.
        Some(word) if serves && word.contains("${") => Router::Unread(word.clone()),
        Some(word) if serves => Router::Named { word: file, path: Path::new(workdir).join(word).display().to_string() },
        Some(_) | None => Router::Absent,
    };
    Read { router, end }
}

/// Whether the router of the runner stands before the one of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Front {
    /// The version has no router, or no start file.
    Unneeded,
    /// It gives the requests to the file `path`; `word` is how the command names it.
    Stands { path: String, word: String },
    /// It should, and the runner cannot put it there.
    Missing(Why),
}

/// Why the router of an app runs without the start file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// See [`Router::Unread`].
    Word(String),
    /// The settings file of the command cannot be read here, so nobody knows which start file it names.
    Settings,
    /// The start file of the app has no whole path: PHP finds it from the folder of each script, and the router is in another one.
    Relative(String),
    /// PHP fills in a variable (`${DIR}`) in the path of the start file, and nobody else knows its value.
    Variable(String),
}

impl Why {
    /// The line for the log of the site.
    #[must_use]
    pub fn text(&self) -> String {
        let why = match self {
            Why::Word(word) => format!("the runner does not know the word {word:?} of the command and cannot tell which word is the router"),
            Why::Settings => "the runner cannot read the settings file that the command names with -c".to_string(),
            Why::Relative(path) => format!("auto_prepend_file has no whole path ({path:?}), write it from / on"),
            Why::Variable(path) => format!("auto_prepend_file has a variable in it ({path:?}), write the path itself"),
        };
        format!("the start file of PHP does not run at the addresses that the router answers: {why}")
    }
}

/// Whether the router of this version gets the start file from the runner.
#[must_use]
pub fn front(plan: &Plan) -> Front {
    let words = &plan.run.command;
    let router = read(words, &plan.run.workdir).router;
    if words.first().is_none_or(|word| word != "php") || router == Router::Absent {
        return Front::Unneeded;
    }
    let ours = lines(plan);
    let own = match settings(words, plan) {
        Some(found) => found.prepend,
        // With a database behind the relay the start file of the runner is read whatever that file says.
        None if ours == Lines::WordPress && plan.relay.is_some() => None,
        None => return Front::Missing(Why::Settings),
    };
    match (own, router) {
        (None, _) if ours == Lines::Absent => Front::Unneeded,
        // It has no start file of its own. What is asked at these addresses has no name at the relay.
        (None, Router::Unread(_)) if ours == Lines::Name => Front::Unneeded,
        (Some(path), _) if path.contains('$') => Front::Missing(Why::Variable(path)),
        (Some(path), _) if !path.starts_with('/') => Front::Missing(Why::Relative(path)),
        (_, Router::Named { path, word }) => Front::Stands { path, word: words[word].clone() },
        (_, Router::Unread(word)) => Front::Missing(Why::Word(word)),
        (_, Router::Absent) => Front::Unneeded,
    }
}

/// The router of the runner for this version; `None` where the one of the app stays in the command.
#[must_use]
pub fn router_for(plan: &Plan) -> Option<String> {
    match front(plan) {
        Front::Stands { path, word } => Some(format!(
            "<?php\n// Written by the app runner for this start: PHP reads the start file before a script, and not before a router.\nif (($_SERVER['SCRIPT_FILENAME'] ?? '') === '{GUEST_SECRETS}/{ROUTER_FILE}') {{\n    $_SERVER['SCRIPT_FILENAME'] = {};\n}}\nrequire '{GUEST_SECRETS}/{PREPEND_FILE}';\nreturn require {};\n",
            php_string(&word),
            php_string(&path)
        )),
        Front::Unneeded | Front::Missing(_) => None,
    }
}

/// Names the router of the runner in the command of the server of this version. A job is another command and keeps its words.
pub fn put_front(words: &mut [String], plan: &Plan) {
    let Front::Stands { path: ours, .. } = front(plan) else { return };
    match read(words, &plan.run.workdir).router {
        Router::Named { word, path } if path == ours => words[word] = format!("{GUEST_SECRETS}/{ROUTER_FILE}"),
        Router::Named { .. } | Router::Absent | Router::Unread(_) => {}
    }
}

#[cfg(test)]
#[path = "phprouter_test.rs"]
mod tests;
