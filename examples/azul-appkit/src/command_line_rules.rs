//! What a search line's text asks for (plain Rust, tested without libazul): a search, or a command of the app.
//!
//! A line that starts with `/` is a command: `/bold`, `/heading 2`. Anything else is text to search for. The kit knows no command. The app
//! registers its own as a list of [`CommandSpec`] and runs what [`resolve`] finds, so every app has the same line with its own words.

/// What the text of the line asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line<'a> {
    /// Nothing is typed.
    Empty,
    /// Text to search for.
    Search(&'a str),
    /// A command: its name as typed (without the slash) and the rest of the line.
    Command { name: &'a str, args: &'a str },
}

/// A command an app registers. The `tag` is the app's own number for what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    /// The name after the slash, in lower case: `bold`, `fill colour`.
    pub name: &'static str,
    /// What the app runs for it.
    pub tag: usize,
}

/// Reads the text of the line.
#[must_use]
pub fn parse(text: &str) -> Line<'_> {
    let text = text.trim();
    if text.is_empty() {
        return Line::Empty;
    }
    match text.strip_prefix('/') {
        None => Line::Search(text),
        Some(rest) => {
            let rest = rest.trim_start();
            // a command name may hold spaces (`fill colour`): the whole line is the name unless the app finds it shorter
            Line::Command { name: rest, args: "" }
        }
    }
}

/// The commands whose name starts with `typed` (case aside), in the order the app registered them. Nothing typed offers them all.
#[must_use]
pub fn complete<'a>(typed: &str, specs: &'a [CommandSpec]) -> Vec<&'a CommandSpec> {
    let typed = typed.trim().to_lowercase();
    specs.iter().filter(|spec| spec.name.starts_with(typed.as_str())).collect()
}

/// The command `typed` stands for, with the arguments left over. The longest registered name the line starts with wins (a name may hold
/// spaces); failing that, the only command whose name starts with what is typed.
#[must_use]
pub fn resolve<'a, 'b>(typed: &'b str, specs: &'a [CommandSpec]) -> Option<(&'a CommandSpec, &'b str)> {
    let typed = typed.trim();
    let lower = typed.to_lowercase();
    let exact = specs
        .iter()
        .filter(|spec| {
            lower.strip_prefix(spec.name).is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
        .max_by_key(|spec| spec.name.len());
    if let Some(spec) = exact {
        // the lower-cased text has the same length as the typed one for the ASCII names the apps register
        let rest = typed.get(spec.name.len()..).unwrap_or("").trim();
        return Some((spec, rest));
    }
    match complete(typed, specs).as_slice() {
        [only] if !typed.is_empty() => Some((only, "")),
        _ => None,
    }
}

#[cfg(test)]
#[path = "command_line_rules_test.rs"]
mod command_line_rules_test;
