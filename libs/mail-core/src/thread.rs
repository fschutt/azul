//! Conversations: the messages of a folder grouped by what they answer. Two messages are one conversation
//! when one names the other's Message-ID in its References or In-Reply-To (through any number of messages in
//! between), or - for a message that is an answer (an `Re:` or `Fwd:` subject, or it names a message) - when the
//! subject, without those marks, is the same as another's. The subject keeps two first messages that happen to
//! be called alike apart, and joins the answers a program wrote without References.
//!
//! A conversation is its messages' UIDs, oldest first; [`conversations`] lists them newest conversation first.
//! No azul types: tested without a window.

use std::collections::HashMap;

use azul_pim::search::fold;

use crate::store::IndexEntry;

/// The prefixes of an answer or a forward in the languages AzMail's users write in, lower case.
const MARKS: [&str; 10] = ["re", "fw", "fwd", "aw", "wg", "antw", "sv", "vs", "r", "tr"];

/// The subject without the marks of an answer (`Re: AW: Plan` is `plan`), folded for comparing; and whether it had
/// any.
#[must_use]
pub fn base_subject(subject: &str) -> (String, bool) {
    let mut rest = subject.trim();
    let mut marked = false;
    loop {
        let lower = rest.to_lowercase();
        let Some((word, after)) = lower.split_once(':') else {
            break;
        };
        // `Re:` and `Re[2]:` are marks; "Meeting: Plan" is a subject.
        let word = word.trim().split('[').next().unwrap_or_default();
        if !MARKS.contains(&word) {
            break;
        }
        marked = true;
        let _ = after;
        let cut = rest.find(':').map_or(0, |at| at + 1);
        rest = rest[cut..].trim_start();
    }
    let folded: Vec<String> = fold(rest).split_whitespace().map(str::to_string).collect();
    (folded.join(" "), marked)
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (find(parent, a), find(parent, b));
    if a != b {
        // The lower index stays the root: the result does not depend on the order of the joins.
        parent[a.max(b)] = a.min(b);
    }
}

/// The conversations of `entries`: each a list of UIDs, oldest first (by date, then UID); the conversations by
/// their newest message, newest first. A message that is alone is a conversation of one.
#[must_use]
pub fn conversations(entries: &[IndexEntry]) -> Vec<Vec<u32>> {
    let mut parent: Vec<usize> = (0..entries.len()).collect();
    let by_id: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.message_id.is_empty())
        .map(|(i, e)| (e.message_id.as_str(), i))
        .collect();
    for (i, entry) in entries.iter().enumerate() {
        for id in &entry.references {
            if let Some(&other) = by_id.get(id.as_str()) {
                join(&mut parent, i, other);
            }
        }
    }
    // The subject: an answer joins the other messages of its subject.
    let mut by_subject: HashMap<String, Vec<usize>> = HashMap::new();
    let mut answers: Vec<(usize, String)> = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let (base, marked) = base_subject(&entry.subject);
        if base.is_empty() {
            continue;
        }
        if marked || !entry.references.is_empty() {
            answers.push((i, base.clone()));
        }
        by_subject.entry(base).or_default().push(i);
    }
    for (i, base) in answers {
        for &other in &by_subject[&base] {
            join(&mut parent, i, other);
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..entries.len() {
        let root = find(&mut parent, i);
        groups.entry(root).or_default().push(i);
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().collect();
    for group in &mut out {
        group.sort_by(|&a, &b| {
            (entries[a].date.as_str(), entries[a].uid).cmp(&(entries[b].date.as_str(), entries[b].uid))
        });
    }
    out.sort_by(|a, b| {
        let newest = |g: &Vec<usize>| {
            let last = &entries[*g.last().unwrap_or(&0)];
            (last.date.clone(), last.uid)
        };
        newest(b).cmp(&newest(a))
    });
    out.into_iter()
        .map(|group| group.into_iter().map(|i| entries[i].uid).collect())
        .collect()
}

#[cfg(test)]
#[path = "thread_test.rs"]
mod thread_test;
