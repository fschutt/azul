//! Small things about a repository that jobs have written at the door and that stay on this machine (`github_api.rs`): labels, refs, reviews, reactions,
//! people, checks. Each kind is one file, a record for each key.
//!
//! What a job has written never hides what is true by now: a ref counts only as long as the branch is where it was when the job moved it.

use serde_json::{json, Map, Value};

use crate::{
    door_http::Answer,
    github_api::{broken, label_names, Local, LARGEST_RECORD},
};

/// The files.
pub static LABELS: &str = "repository-labels.json";
pub static REFS: &str = "refs.json";
pub static REVIEWS: &str = "reviews.json";
pub static REACTIONS: &str = "reactions.json";
/// What was changed about a pull request or an issue: assignees, reviewers, a lock, and the texts of one that the event brought.
pub static ITEMS: &str = "items.json";
pub static CHECKS: &str = "checks.json";
/// Artifacts that a job has deleted.
pub static GONE: &str = "gone.json";
/// So many records has a file, and so many entries a list in one.
const MOST: usize = 2_000;
pub const MOST_OF_ONE: usize = 200;
/// The files with workflows that are read for the names of labels.
const MOST_WORKFLOWS: usize = 300;

/// See [`Local::set_here`]: two objects with a record for each number.
pub struct SetHere {
    pub labels: Value,
    pub items: Value,
}

impl Local {
    /// The records of a file by their keys.
    pub fn kept(&self, file: &str) -> Result<Value, Answer> {
        self.record(&self.folder().join(file), json!({})).map(|all| if all.is_object() { all } else { json!({}) })
    }

    /// Changes one record; the empty value takes it out.
    pub fn change_kept<T>(&self, file: &str, key: &str, change: impl FnOnce(&mut Value) -> Result<T, Answer>) -> Result<T, Answer> {
        self.locked(|folder| {
            let mut all = self.kept(file)?;
            let said = change(&mut all[key])?;
            let records = all.as_object_mut().ok_or_else(|| broken("a record is damaged"))?;
            if records[key].is_null() {
                records.remove(key);
            }
            make_room(records, key);
            self.keep(&folder.join(file), &all)?;
            Ok(said)
        })
    }

    /// The labels that this machine knows: made here, used here, and named in the workflow files. Each with its name, its colour, its description.
    pub fn labels_here(&self) -> Result<Vec<Value>, Answer> {
        let kept = self.kept(LABELS)?;
        let mut found: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
        for name in self.labels_in_workflows().into_iter().chain(self.all_labels()?) {
            found.entry(name.to_lowercase()).or_insert_with(|| json!({"name": name, "color": "ededed", "description": ""}));
        }
        for (key, one) in kept.as_object().into_iter().flatten() {
            if one["gone"] == true {
                found.remove(key);
            } else {
                found.insert(key.clone(), one.clone());
            }
        }
        Ok(found.into_values().collect())
    }

    /// `gh pr create --label NAME` asks for the label first. That the repository has it says the workflow, and nobody else here.
    fn labels_in_workflows(&self) -> Vec<String> {
        let folder = self.root.join(".github/workflows");
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|end| end == "yml" || end == "yaml"));
        let texts = files.take(MOST_WORKFLOWS).filter_map(|path| crate::fsio::read_text_capped(&path, 1 << 20).ok());
        let mut found: Vec<String> = texts.flat_map(|text| named_labels(&text)).collect();
        found.sort();
        found.dedup();
        found.truncate(MOST);
        found
    }

    /// The names of the refs that a job made, moved or deleted, `refs/heads/NAME`: where it is now, null when it is gone, and where it was.
    pub fn refs_here(&self) -> Map<String, Value> {
        let mut here = self.kept(REFS).ok().and_then(|all| all.as_object().cloned()).unwrap_or_default();
        // the branch that a run is on is where the run is, until a job of the same run moves it
        if let Some(own) = self.facts.field("ref") {
            if here.get(own).is_some_and(|one| one["run"].as_str() != self.run.as_deref()) {
                here.remove(own);
            }
        }
        here
    }

    /// The record of a ref that a job has moved.
    pub fn moved(&self, to: Option<&str>, from: Option<String>) -> Value {
        json!({"sha": to, "was": from, "run": self.run})
    }

    /// Drops what jobs did to refs that have moved in the clone since: it would come back when the clone goes back.
    pub fn drop_old_refs(&self) -> Result<(), Answer> {
        if self.kept(REFS)?.as_object().is_none_or(Map::is_empty) {
            return Ok(());
        }
        self.locked(|folder| {
            let mut all = self.kept(REFS)?;
            let Some(records) = all.as_object_mut() else { return Ok(()) };
            let (real, before) = (self.real_refs(), records.len());
            records.retain(|full, one| one["was"].as_str() == real.get(full).map(String::as_str));
            if records.len() < before { self.keep(&folder.join(REFS), &all) } else { Ok(()) }
        })
    }

    /// What was set here for the pull requests and the issues: their labels, and the rest.
    pub fn set_here(&self) -> Result<SetHere, Answer> {
        Ok(SetHere { labels: self.kept_labels()?, items: self.kept(ITEMS)? })
    }

    /// The pull request or the issue of the event, when it has this number.
    fn of_the_event(&self, number: u64) -> Option<&Value> {
        let event = self.facts.event.as_ref()?;
        [&event["pull_request"], &event["issue"]].into_iter().find(|one| one["number"].as_u64() == Some(number))
    }

    /// When something happened to a number at GitHub, as the event says it; empty for a number that the event is not about.
    pub fn event_at(&self, number: u64) -> Value {
        self.of_the_event(number).map(|one| one["updated_at"].clone()).unwrap_or_default()
    }

    /// Whether what a job wrote about a number (`at`: [`Local::event_at`] then) counts still: what happened at GitHub since is newer.
    pub fn counts(&self, number: u64, one: &Value) -> bool {
        one.is_object() && self.of_the_event(number).is_none_or(|event| event["updated_at"] == one["at"])
    }

    /// What was set here for a number and counts still, out of the records of [`ITEMS`].
    pub fn own_set(&self, items: &Value, number: u64) -> Value {
        let one = &items[number.to_string()];
        if self.counts(number, one) { one.clone() } else { json!({}) }
    }

    /// The assignees or the reviewers of a number: those that were set here, else those of the event.
    pub fn people_in(&self, own: &Value, number: u64, list: &str) -> Vec<String> {
        if own[list].is_array() {
            return label_names(own[list].clone());
        }
        let theirs = if list == "reviewers" { "requested_reviewers" } else { list };
        self.of_the_event(number).and_then(|event| event[theirs].as_array()).into_iter().flatten().filter_map(|one| one["login"].as_str().map(str::to_string)).collect()
    }

    /// Changes what is set here for a number.
    pub fn change_number<T>(&self, number: u64, change: impl FnOnce(&mut Value) -> Result<T, Answer>) -> Result<T, Answer> {
        self.change_kept(ITEMS, &number.to_string(), |one| {
            if !self.counts(number, one) {
                *one = json!({"at": self.event_at(number)});
            }
            change(one)
        })
    }

    /// Changes a list of names of a number (`assignees`, `reviewers`) and says what it is then.
    pub fn change_people(&self, number: u64, list: &str, change: impl FnOnce(&mut Vec<String>)) -> Result<Vec<String>, Answer> {
        self.change_number(number, |one| {
            let mut names = self.people_in(one, number, list);
            change(&mut names);
            names.sort();
            names.dedup();
            names.truncate(MOST_OF_ONE);
            one[list] = json!(names);
            Ok(names)
        })
    }
}

/// The oldest is not known here: the first of the keys go, never the one that was just written. They are sorted here, because the map of the window build
/// keeps the order of the file, and puts its last record into the place of each one that goes: that one would be the next to go.
fn make_room(records: &mut Map<String, Value>, own: &str) {
    let mut bytes: usize = records.values().map(|one| one.to_string().len()).sum();
    let mut keys: Vec<String> = records.keys().filter(|key| *key != own).cloned().collect();
    keys.sort_unstable();
    for key in keys {
        if records.len() <= MOST && bytes <= LARGEST_RECORD / 2 {
            return;
        }
        bytes -= records.remove(&key).map_or(0, |one| one.to_string().len());
    }
}

/// The names behind `--label`, `--add-label` and `--remove-label` in a text, and behind the `-l` of a line that starts gh. A variable is what the
/// `env:` of the same file says.
fn named_labels(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    // the first `NAME: value` of each name, read once: a file can ask for one on every line
    let mut given: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (name, value) in text.lines().filter_map(|line| line.trim_start().trim_start_matches("- ").split_once(": ")) {
        given.entry(name).or_insert(value);
    }
    let long = text.match_indices("-label").filter(|(at, _)| text[..*at].ends_with(['-', 'd', 'e'])).map(|(at, mark)| at + mark.len());
    // a line of a script is short: a longer one is not looked at again and again
    let short = text.match_indices(" -l").filter(|(at, _)| {
        let line = text[..*at].rsplit('\n').next().unwrap_or("");
        line.len() < 2_000 && line.contains("gh ") && line.contains(" create")
    });
    let short = short.map(|(at, mark)| at + mark.len());
    for at in long.chain(short).take(MOST) {
        let Some(rest) = text[at..].strip_prefix(['=', ' ']) else { continue };
        let rest = rest.trim_start_matches(' ');
        let word = match rest.chars().next() {
            Some(mark @ ('"' | '\'')) => rest[1..].split(mark).next().unwrap_or(""),
            _ => rest.split([' ', '\n', ')', ';', '\r']).next().unwrap_or(""),
        };
        let name = word.strip_prefix("${").and_then(|rest| rest.strip_suffix('}')).or_else(|| word.strip_prefix('$')).filter(|name| crate::export::env_name(name).is_ok());
        let word = match name {
            Some(name) => given.get(name).map_or("", |value| value.trim().trim_matches(['"', '\''])),
            None => word,
        };
        found.extend(word.split(',').map(str::trim).filter(|name| !name.is_empty() && name.chars().count() <= 100 && !name.contains(['$', '\n', '{', '`', '\\'])).map(str::to_string));
    }
    found
}

#[cfg(test)]
#[path = "github_kept_test.rs"]
mod tests;
