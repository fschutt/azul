//! `search` over the pull requests and issues that this machine knows (`github_tracker.rs`), in the words of GitHub's search.
//!
//! A word that is not known here would find too much or too little, so it is an error with its name.

use serde_json::Value;

/// What one word of a search asks for.
#[derive(Clone, Debug, PartialEq)]
enum Want {
    /// In the title or the body.
    Text(String),
    Pull(bool),
    /// `OPEN`, `CLOSED`, `MERGED`; closed counts for a merged one too.
    State(&'static str),
    Draft(bool),
    /// One of them.
    Labels(Vec<String>),
    NoLabel,
    Author(String),
    Assignee(String),
    Base(String),
    /// The front of the branch.
    Head(String),
    /// The field, the smallest and the largest value.
    Between(&'static str, Option<String>, Option<String>),
}

pub struct Search {
    /// Each with whether it has to be so.
    wants: Vec<(bool, Want)>,
    title: bool,
    body: bool,
    pub newest_first: bool,
}

/// The words of a search: quotes keep blanks together, brackets group and change nothing here.
fn words(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut have) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => (quoted, have) = (!quoted, true),
            c if quoted => word.push(c),
            c if c.is_whitespace() || c == '(' || c == ')' => {
                if have {
                    out.push(std::mem::take(&mut word));
                }
                have = false;
            }
            c => {
                word.push(c);
                have = true;
            }
        }
    }
    if have {
        out.push(word);
    }
    out
}

/// `>=2026-01-01`, `2026-01-01..2026-02-01`, `2026-01-01`, `*`.
fn span(field: &'static str, value: &str) -> Result<Want, String> {
    let date = |text: &str| -> Result<Option<String>, String> {
        let plain = text.len() >= 4 && text.bytes().all(|b| b.is_ascii_digit() || b"-:TZ+.".contains(&b));
        if text == "*" { Ok(None) } else if plain { Ok(Some(text.to_string())) } else { Err(format!("{} is no date for a search", crate::textfmt::cut(text, 40))) }
    };
    Ok(match value {
        _ if value.contains("..") && !value.starts_with(['<', '>']) => {
            let (from, to) = value.split_once("..").unwrap_or((value, "*"));
            Want::Between(field, date(from)?, date(to)?)
        }
        _ if value.starts_with(">=") => Want::Between(field, date(&value[2..])?, None),
        _ if value.starts_with("<=") => Want::Between(field, None, date(&value[2..])?),
        // behind every time of that day, and before the first
        _ if value.starts_with('>') => Want::Between(field, date(&value[1..])?.map(|day| day + "~"), None),
        _ if value.starts_with('<') => Want::Between(field, None, date(&value[1..])?.map(|day| day + "!")),
        _ => Want::Between(field, date(value)?, date(value)?),
    })
}

/// Reads a search for the repository `own`.
pub fn read(text: &str, own: &str) -> Result<Search, String> {
    let mut out = Search { wants: Vec::new(), title: false, body: false, newest_first: true };
    if text.len() > 2_000 {
        return Err("the search is too long".to_string());
    }
    let mut here = false;
    for word in words(text) {
        let shown = crate::textfmt::cut(&word, 60);
        if word == "AND" {
            continue;
        }
        if word == "OR" || word == "NOT" {
            return Err(format!("the word {word} of a search is not known here"));
        }
        let (is, bare) = word.strip_prefix('-').filter(|rest| rest.contains(':')).map_or((true, word.as_str()), |rest| (false, rest));
        let Some((key, value)) = bare.split_once(':').filter(|(key, value)| !value.is_empty() && !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')) else {
            out.wants.push((true, Want::Text(word.to_lowercase())));
            continue;
        };
        // whoever asks here is the token of the job
        let person = |name: &str| match name.strip_prefix("app/") {
            Some(app) => format!("{app}[bot]"),
            None if name == "@me" => "github-actions[bot]".to_string(),
            None => name.to_string(),
        };
        let want = match (key, value) {
            ("repo", name) if is => {
                if !name.eq_ignore_ascii_case(own) {
                    return Err(format!("another repository ({shown}) is not answered here"));
                }
                here = true;
                continue;
            }
            ("is" | "type", "pr") => Want::Pull(true),
            ("is" | "type", "issue") => Want::Pull(false),
            ("is" | "state", "open") => Want::State("OPEN"),
            ("is" | "state", "closed") => Want::State("CLOSED"),
            ("is", "merged") => Want::State("MERGED"),
            ("is", "draft") | ("draft", "true") => Want::Draft(true),
            ("draft", "false") => Want::Draft(false),
            // nothing is archived here
            ("archived", "false") => continue,
            ("in", place) if is => {
                for place in place.split(',') {
                    match place {
                        "title" => out.title = true,
                        "body" => out.body = true,
                        _ => return Err(format!("the word {shown} of a search is not known here")),
                    }
                }
                continue;
            }
            ("sort", "created-desc" | "created" | "updated-desc" | "updated") => continue,
            ("sort", "created-asc" | "updated-asc") => {
                out.newest_first = false;
                continue;
            }
            ("label", names) => Want::Labels(names.split(',').map(str::to_lowercase).collect()),
            ("no", "label") => Want::NoLabel,
            ("author", name) => Want::Author(person(name)),
            ("assignee", name) => Want::Assignee(person(name)),
            ("base", name) => Want::Base(name.to_string()),
            ("head", name) => Want::Head(name.to_string()),
            ("created", value) => span("at", value)?,
            ("updated", value) => span("updated", value)?,
            _ if key.contains('-') || ["user", "org", "milestone", "linked", "mentions", "commenter", "involves", "review", "review-requested", "reviewed-by", "status", "closed", "merged", "comments", "project", "language", "no", "is", "type", "state", "sort", "reason", "team", "in", "repo", "archived", "draft"].contains(&key) => {
                return Err(format!("the word {shown} of a search is not known here"));
            }
            // `fix:` in a title is a word like others
            _ => Want::Text(word.to_lowercase()),
        };
        out.wants.push((is, want));
    }
    if !here {
        return Err("a search beyond this repository is not answered here (repo:OWNER/NAME)".to_string());
    }
    if !out.title && !out.body {
        (out.title, out.body) = (true, true);
    }
    Ok(out)
}

impl Search {
    pub fn asks_for_labels(&self) -> bool {
        self.wants.iter().any(|(_, want)| matches!(want, Want::Labels(_) | Want::NoLabel))
    }

    pub fn asks_for_people(&self) -> bool {
        self.wants.iter().any(|(_, want)| matches!(want, Want::Assignee(_)))
    }

    /// Whether a record of the tracker (`Local::items`) is one that was asked for.
    pub fn fits(&self, one: &Value, state: &str, labels: &[String], assignees: &[String]) -> bool {
        let text = |key: &str| one[key].as_str().unwrap_or("");
        self.wants.iter().all(|(is, want)| {
            *is == match want {
                Want::Text(word) => (self.title && text("title").to_lowercase().contains(word)) || (self.body && text("body").to_lowercase().contains(word)),
                Want::Pull(pull) => (one["pull"] == true) == *pull,
                Want::State(wanted) => state == *wanted || (*wanted == "CLOSED" && state == "MERGED"),
                Want::Draft(draft) => (one["draft"] == true) == *draft,
                Want::Labels(names) => labels.iter().any(|label| names.contains(&label.to_lowercase())),
                Want::NoLabel => labels.is_empty(),
                Want::Author(name) => text("author").eq_ignore_ascii_case(name) || text("author").strip_suffix("[bot]").is_some_and(|bare| bare.eq_ignore_ascii_case(name)),
                Want::Assignee(name) => assignees.iter().any(|there| there.eq_ignore_ascii_case(name)),
                Want::Base(name) => one["base"] == *name,
                Want::Head(front) => text("head").starts_with(front),
                // a date is the front of a time: the last one counts with all of its day
                Want::Between(field, from, to) => {
                    let at = if text(field).is_empty() { text("at") } else { text(field) };
                    !at.is_empty() && from.as_ref().is_none_or(|from| at >= from.as_str()) && to.as_ref().is_none_or(|to| at <= to.as_str() || at.starts_with(to.as_str()))
                }
            }
        })
    }
}

#[cfg(test)]
#[path = "github_search_test.rs"]
mod tests;
