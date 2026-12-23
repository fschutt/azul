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
    phpwire::{has_lines, options, settings, Runs, GUEST_SECRETS, PREPEND_FILE, UNREAD},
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

/// Finds the router in the words of a command. `workdir` is the folder in which it starts.
#[must_use]
pub fn read(words: &[String], workdir: &str) -> Router {
    let found = match options(words) {
        Ok(found) => found,
        Err(word) if words.iter().any(|word| word.starts_with("-S") || word.starts_with("--server")) => return Router::Unread(word),
        Err(_) => return Router::Absent,
    };
    match found.runs {
        Runs::AFile | Runs::CodeOfTheCommand => Router::Absent,
        Runs::AServer => {
            let place = if words.get(found.end).is_some_and(|word| word == "--") { found.end + 1 } else { found.end };
            match words.get(place) {
                // The value is not known before the start.
                Some(word) if word.contains("${") => Router::Unread(word.clone()),
                Some(word) => Router::Named { word: place, path: Path::new(workdir).join(word).display().to_string() },
                None => Router::Absent,
            }
        }
    }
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
    /// The settings of the command cannot be read here, so nobody knows which start file they name.
    Settings,
    /// The start file of the app has no whole path: PHP finds it from the folder of each script, and the router is in another one.
    Relative(String),
}

impl Why {
    /// The line for the log of the site.
    #[must_use]
    pub fn text(&self) -> String {
        let why = match self {
            Why::Word(word) => format!("the runner does not know the word {word:?} of the command and cannot tell which word is the router"),
            Why::Settings => UNREAD.to_string(),
            Why::Relative(path) => format!("auto_prepend_file has no whole path ({path:?}), write it from / on"),
        };
        format!("the start file of PHP does not run at the addresses that the router answers: {why}")
    }
}

/// Whether the router of this version gets the start file from the runner.
#[must_use]
pub fn front(plan: &Plan) -> Front {
    let words = &plan.run.command;
    let router = read(words, &plan.run.workdir);
    if words.first().is_none_or(|word| word != "php") || router == Router::Absent {
        return Front::Unneeded;
    }
    let Some((found, _)) = settings(words, plan).filter(|(found, _)| found.lets_ours_run()) else {
        return Front::Missing(match router {
            Router::Unread(word) => Why::Word(word),
            Router::Named { .. } | Router::Absent => Why::Settings,
        });
    };
    match (found.prepend, router) {
        (None, _) if !has_lines(plan) => Front::Unneeded,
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

/// The place in a command where the router of the runner stands for the one of the app. A job is another command and keeps its words.
#[must_use]
pub fn place(words: &[String], plan: &Plan) -> Option<usize> {
    let Front::Stands { path: ours, .. } = front(plan) else { return None };
    match read(words, &plan.run.workdir) {
        Router::Named { word, path } if path == ours => Some(word),
        Router::Named { .. } | Router::Absent | Router::Unread(_) => None,
    }
}

/// The text as a string of PHP.
fn php_string(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(test)]
#[path = "phprouter_test.rs"]
mod tests;
