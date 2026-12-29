//! The commit that the tag of an action named when it was used last on this machine. The owner of an action, or whoever took his account, can move a tag
//! to other code, and every workflow that names the tag would run it. So a moved tag is held, with both commits named, until a person approves the new
//! commit (`azci config approve OWNER/NAME@TAG`). A branch moves with every commit: whoever names one asked for that, and it is not held.
//!
//! The first commit of a tag is taken as it comes. Every machine remembers by itself.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    action_fetch::{is_commit, Named, Points, Source},
    fsio,
    person::{Answer, Ask, Question},
};

/// What is remembered of a tag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tag {
    /// `owner/name@v4`, the repository in small letters: GitHub makes no difference.
    name: String,
    commit: String,
    /// Seconds since 1970.
    at: u64,
}

/// How the commit of a tag stands to the one before.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
enum Stand {
    First,
    Same,
    Moved { was: String },
}

/// Every action of a repository has the same tags.
fn name_of(named: &Named) -> String {
    format!("{}@{}", named.repository.to_ascii_lowercase(), named.reference)
}

fn file_of(shelf: &Path, name: &str) -> PathBuf {
    let digest = azul_crypto::hash::sha256_parts(&[name.as_bytes()]);
    shelf.join("tags").join(format!("{}.json", azul_crypto::vectors::encode_hex(&digest[..16])))
}

/// A file that cannot be read is an error: it would let a moved tag pass as a new one.
fn remembered(file: &Path, name: &str) -> Result<Option<Tag>, String> {
    if std::fs::symlink_metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(None);
    }
    let tag: Tag = serde_json::from_str(&fsio::read_text_capped(file, 4096)?).map_err(|e| format!("{}: {e}", file.display()))?;
    if tag.name != name || !is_commit(&tag.commit) {
        return Err(format!("{}: it is the note of another tag", file.display()));
    }
    Ok(Some(tag))
}

fn stand(before: Option<Tag>, now: &str) -> Stand {
    match before {
        None => Stand::First,
        Some(tag) if tag.commit == now => Stand::Same,
        Some(tag) => Stand::Moved { was: tag.commit },
    }
}

fn remember(file: &Path, name: &str, commit: &str) -> Result<(), String> {
    let tag = Tag { name: name.to_string(), commit: commit.to_string(), at: crate::clock::now_s() };
    fsio::write_whole(file, serde_json::to_string(&tag).map_err(|e| e.to_string())?)
}

/// Runs `then` with the note of the tag, one process at a time.
fn with_note<T>(shelf: &Path, named: &Named, then: impl FnOnce(&Path, &str) -> Result<T, String>) -> Result<T, String> {
    let name = name_of(named);
    let file = file_of(shelf, &name);
    let folder = shelf.join("tags");
    crate::private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
    fsio::locked(&folder.join("lock"), || then(&file, &name))
}

/// The commit that a run takes for `now`, what the name stands for on the server. An error holds the job.
pub fn take(shelf: &Path, named: &Named, now: &Points) -> Result<String, String> {
    with_note(shelf, named, |file, name| {
        let before = remembered(file, name)?;
        let commit = match (now, &before) {
            // a branch in the place of a tag that was there is a moved tag
            (Points::Branch(commit), None) => return Ok(commit.clone()),
            (Points::Tag(commit) | Points::Branch(commit), _) => commit,
        };
        match stand(before, commit) {
            Stand::First => remember(file, name, commit)?,
            Stand::Same => {}
            Stand::Moved { was } => return Err(format!("held: the tag was moved. It named the commit {was} here before, and names {commit} now. A person approves it: azci config approve {name}")),
        }
        Ok(commit.clone())
    })
}

/// `azci config approve OWNER/NAME@TAG`: a person takes the commit that the tag names now.
pub fn approve(shelf: &Path, named: &Named, source: &dyn Source, agent: bool, ask: Ask) -> Result<u8, String> {
    if named.is_pinned() {
        return Err(format!("{} names one commit, which cannot move", named.text()));
    }
    let points = source.commit_of(&named.repository, &named.reference).map_err(|why| format!("{}: {why}", named.text()))?;
    let name = name_of(named);
    let before = remembered(&file_of(shelf, &name), &name)?;
    let now = match (&points, &before) {
        (Points::Branch(_), None) => return Err(format!("{name} is a branch: no job is held for it")),
        (Points::Branch(commit), Some(_)) | (Points::Tag(commit), _) => commit.clone(),
    };
    let (text, reason) = match stand(before.clone(), &now) {
        Stand::Same => {
            crate::say(&format!("{name} is at the approved commit {now}"));
            return Ok(0);
        }
        Stand::First => (format!("{name} is new here\nnow:    {now}"), format!("take {name} at the commit {now}")),
        Stand::Moved { was } => (
            format!("{name} was moved\nbefore: {was}\nnow:    {now}\nhttps://github.com/{}/compare/{was}...{now}", named.repository),
            format!("take {name} at the commit {now}, no longer at {was}"),
        ),
    };
    let nobody = |why: &str| Err(format!("{why}: a person approves this at a terminal (azci config approve {name})\n{text}"));
    if agent {
        return nobody("an agent started this");
    }
    match ask(&Question::new(text.clone(), &reason)) {
        Answer::Yes => {}
        Answer::No => return Err("the tag stays held".to_string()),
        Answer::Nobody(why) => return nobody(&why),
        Answer::TooLong(why) => return Err(format!("{why}\n{text}")),
    }
    with_note(shelf, named, |file, name| {
        // what was shown is what counts
        if remembered(file, name)? != before {
            return Err(format!("{name} was approved meanwhile: ask again"));
        }
        remember(file, name, &now)
    })?;
    crate::say(&format!("approved: {name} at {now}"));
    Ok(0)
}

#[cfg(test)]
#[path = "action_tags_test.rs"]
mod tests;
