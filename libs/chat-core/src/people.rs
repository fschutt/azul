//! The people AzChat shows: the company directory (azlin-directory, the read-only trait), and the mentions in a text.

use azul_directory::Directory;

use crate::space::Person;

/// A person of the company directory as the picker lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    pub id: String,
    pub name: String,
    /// Whether the directory holds a device key for them: a person without one is invited by link.
    pub reachable: bool,
}

/// The active people of the directory, by name; `me` is left out.
pub fn contacts(dir: &dyn Directory, me: &str) -> Vec<Contact> {
    let mut out: Vec<Contact> = dir
        .members()
        .into_iter()
        .filter(|m| m.active && m.id != me)
        .map(|m| Contact {
            name: if m.display_name.is_empty() { m.id.clone() } else { m.display_name.clone() },
            reachable: !m.devices.is_empty(),
            id: m.id,
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    out
}

/// The people of a group of the directory, nested groups expanded, as contacts.
pub fn group_contacts(dir: &dyn Directory, group: &str, me: &str) -> Vec<Contact> {
    let ids: std::collections::BTreeSet<String> = dir.expand(group).into_iter().collect();
    contacts(dir, me).into_iter().filter(|c| ids.contains(&c.id)).collect()
}

/// The contacts whose name contains `query` (any case); all of them for an empty query.
pub fn matching<'a>(contacts: &'a [Contact], query: &str) -> Vec<&'a Contact> {
    let q = query.trim().to_lowercase();
    contacts.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q)).collect()
}

/// The people of a conversation a mention can complete to: those whose name starts with `partial` (any case), by name.
pub fn complete<'a>(people: &'a [Person], partial: &str) -> Vec<&'a Person> {
    let p = partial.trim_start_matches('@').to_lowercase();
    let mut out: Vec<&Person> = people.iter().filter(|x| !x.name.is_empty() && x.name.to_lowercase().starts_with(&p)).collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// The partial name being typed at the end of `text` after an `@` (`"hi @An"` gives `An`), if the cursor is in a mention.
pub fn open_mention(text: &str) -> Option<&str> {
    let at = text.rfind('@')?;
    let before_ok = at == 0 || text[..at].ends_with(char::is_whitespace);
    let tail = &text[at + 1..];
    (before_ok && !tail.contains(char::is_whitespace) && tail.chars().count() <= 32).then_some(tail)
}

/// The devices a text mentions: each `@Name` of a person of the conversation (longest name first, any case), once.
pub fn mentions_in(text: &str, people: &[Person]) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut named: Vec<&Person> = people.iter().filter(|p| !p.name.is_empty()).collect();
    named.sort_by(|a, b| b.name.chars().count().cmp(&a.name.chars().count()));
    let mut out: Vec<String> = Vec::new();
    // the stretches a longer name took: "@Anna Maria" is not also a mention of "@Anna"
    let mut used: Vec<(usize, usize)> = Vec::new();
    for p in named {
        let needle = format!("@{}", p.name.to_lowercase());
        let mut from = 0;
        while let Some(i) = lower[from..].find(&needle) {
            let start = from + i;
            let end = start + needle.len();
            let boundary = lower[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            let taken = used.iter().any(|(a, b)| start < *b && end > *a);
            if boundary && !taken {
                used.push((start, end));
                if !out.contains(&p.device) {
                    out.push(p.device.clone());
                }
            }
            from = end;
        }
    }
    out
}

#[cfg(test)]
#[path = "people_test.rs"]
mod people_test;
