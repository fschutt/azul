//! The router of an app on the server of PHP itself (`php -S ADDRESS [-t FOLDER] ROUTER`).
//!
//! PHP 8.3 reads the start file (`auto_prepend_file`) before each script that it finds by itself, and not before the router. A router that
//! requires the script, as every one does for an address that is no file (`/2026/12/a-post/`), would run it without the start file: without
//! the database of the relay, the mail door, the names of the hosts that the app may ask, and without the helpers and the tags of the packaged
//! site. So the runner puts a router of its own beside the start file and names that one in the command. It reads the start file and gives the
//! request to the router of the app: at the top level, so the variables of the app stay global, and with its answer, so `false` still lets the
//! server send the file or run the script. PHP reads the start file once more then, for the same request, and a newer PHP reads it before the
//! router too: the start file itself sees to it that it runs once ([`crate::phpwire::prepend_for`]).

use std::path::Path;

use crate::{
    phpwire::{has_lines, options, settings, Runs, Value, Why, GUEST_SECRETS, PREPEND_FILE},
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
    /// The command is a server, and nobody can say here which of its words is the router.
    Unread(Why),
}

/// Finds the router in the words of a command. `workdir` is the folder in which it starts.
#[must_use]
pub fn read(words: &[String], workdir: &str) -> Router {
    let found = match options(words) {
        Ok(found) => found,
        Err(why) if words.iter().any(|word| word.starts_with("-S") || word.starts_with("--server")) => return Router::Unread(why),
        Err(_) => return Router::Absent,
    };
    match found.runs {
        Runs::AFile | Runs::CodeOfTheCommand => Router::Absent,
        Runs::AServer => {
            let place = if words.get(found.end).is_some_and(|word| word == "--") { found.end + 1 } else { found.end };
            match words.get(place) {
                // The value is not known before the start.
                Some(word) if word.contains("${") => Router::Unread(Why::Router(word.clone())),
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

/// Whether the router of this version gets the start file from the runner.
#[must_use]
pub fn front(plan: &Plan) -> Front {
    let words = &plan.run.command;
    let router = read(words, &plan.run.workdir);
    if words.first().is_none_or(|word| word != "php") || router == Router::Absent {
        return Front::Unneeded;
    }
    let found = match settings(words, plan) {
        Ok((found, _)) => found,
        Err(why) => return Front::Missing(why),
    };
    if matches!(found.prepend, Value::Unsaid | Value::Empty) && !has_lines(plan) {
        return Front::Unneeded;
    }
    if let Err(why) = found.lets_ours_run() {
        return Front::Missing(why);
    }
    match (found.prepend, router) {
        (Value::Text(path) | Value::Filled(path), _) if !path.starts_with('/') => Front::Missing(Why::Relative(path)),
        (_, Router::Named { path, word }) => Front::Stands { path, word: words[word].clone() },
        (_, Router::Unread(why)) => Front::Missing(why),
        (_, Router::Absent) => Front::Unneeded,
    }
}

/// The router of the runner for this version; `None` where the one of the app stays in the command.
#[must_use]
pub fn router_for(plan: &Plan) -> Option<String> {
    match front(plan) {
        Front::Stands { path, .. } => Some(format!(
            "<?php\n// Written by the app runner for this start: PHP reads the start file before a script, and not before a router.\nrequire '{GUEST_SECRETS}/{PREPEND_FILE}';\nreturn require {};\n",
            php_string(&path)
        )),
        Front::Unneeded | Front::Missing(_) => None,
    }
}

/// Where the router of the runner stands in a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Nowhere: the command has no router.
    Unneeded,
    /// At this word, for the one of the app.
    At(usize),
    /// Nowhere: the router of the app stays, and the start file does not run before it.
    Left,
}

/// The place in this command. A job is another command and has none.
#[must_use]
pub fn place(words: &[String], plan: &Plan) -> Place {
    match (read(words, &plan.run.workdir), front(plan)) {
        (Router::Absent, _) => Place::Unneeded,
        (Router::Named { word, path }, Front::Stands { path: ours, .. }) if path == ours => Place::At(word),
        (Router::Named { .. } | Router::Unread(_), _) => Place::Left,
    }
}

/// The text as a string of PHP.
pub(crate) fn php_string(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(test)]
#[path = "phprouter_test.rs"]
mod tests;
