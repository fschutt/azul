//! Possible duplicates, and merging two contacts into one.
//!
//! Two contacts are probably one person when they share an email address,
//! a phone number (the last nine digits, so `+49 151 0000 0004` and
//! `0151 00000004` agree) or the same name (case, diacritics and a
//! parenthesised note such as "(imported)" ignored). Scores: the same name
//! 0.93 (0.9 with a note), the same email 0.95, the same phone 0.9, a name
//! and an email or phone 0.99. A merge keeps the
//! first contact's file (its UID), takes a single field in which the two
//! differ ([`asks`]) from the side the user picks, and
//! keeps BOTH sides of the multi-valued fields - phones, emails, addresses,
//! web pages, groups, custom fields - without repeating a value.

use azul_appkit::phrase::{Phrase, Text};

use crate::book::fold;
use crate::contact::{Address, Contact, Labeled};

/// An email as compared: trimmed, lower-case.
#[must_use]
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// A phone number as compared: its last nine digits (country code and
/// trunk prefix drop out); `None` for fewer than seven digits.
#[must_use]
pub fn normalize_phone(phone: &str) -> Option<String> {
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 7 {
        return None;
    }
    let start = digits.len().saturating_sub(9);
    Some(digits[start..].to_string())
}

/// A name as compared: folded words without a parenthesised note; empty
/// when the contact has no name.
#[must_use]
pub fn name_key(c: &Contact) -> String {
    let name = if c.composed_name().is_empty() {
        if c.formatted.trim().is_empty() {
            c.org.clone()
        } else {
            c.formatted.clone()
        }
    } else {
        c.composed_name()
    };
    let mut out = String::new();
    let mut depth = 0usize;
    for ch in name.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            other if depth == 0 => out.push(other),
            _ => {}
        }
    }
    fold(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What [`similarity`] compares, derived once per contact.
struct Keys {
    name: String,
    folded_display: String,
    /// The normalized, non-empty e-mail addresses, in the card's order.
    emails: Vec<String>,
    phones: Vec<String>,
}

impl Keys {
    fn of(c: &Contact) -> Self {
        Self {
            name: name_key(c),
            folded_display: fold(&c.display_name()),
            emails: c
                .emails
                .iter()
                .map(|e| normalize_email(&e.value))
                .filter(|e| !e.is_empty())
                .collect(),
            phones: c.phones.iter().filter_map(|p| normalize_phone(&p.value)).collect(),
        }
    }
}

/// How alike two contacts are (0..=1) and why.
#[must_use]
pub fn similarity(a: &Contact, b: &Contact) -> (f32, Vec<Text>) {
    similarity_of(&Keys::of(a), &Keys::of(b))
}

fn similarity_of(a: &Keys, b: &Keys) -> (f32, Vec<Text>) {
    let mut score: f32 = 0.0;
    let mut reasons = Vec::new();
    let same_name = !a.name.is_empty() && a.name == b.name;
    if same_name {
        // Exactly the same name, or the same only after dropping a note such as "(imported)".
        let exact = a.folded_display == b.folded_display;
        score = score.max(if exact { 0.93 } else { 0.9 });
        reasons.push(Text::key("azcontacts-dupe-same-name"));
    }
    if let Some(e) = a.emails.iter().find(|e| b.emails.contains(e)) {
        score = score.max(0.95);
        reasons.push(Phrase::new("azcontacts-dupe-same-email").arg("email", e.as_str()).into());
    }
    if a.phones.iter().any(|p| b.phones.contains(p)) {
        score = score.max(0.9);
        reasons.push(Text::key("azcontacts-dupe-same-phone"));
    }
    if same_name && reasons.len() > 1 {
        score = 0.99;
    }
    (score, reasons)
}

/// A pair of possible duplicates.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub a: usize,
    pub b: usize,
    pub score: f32,
    /// Why (the app says them): the same name, email or phone number.
    pub reasons: Vec<Text>,
}

/// Every pair at or above `threshold`, best first; pairs the user marked
/// "not a duplicate" (`ignored`, by UID, either order) are left out.
#[must_use]
pub fn find_duplicates(contacts: &[Contact], threshold: f32, ignored: &[(String, String)]) -> Vec<Pair> {
    use std::collections::{BTreeSet, HashMap};

    let keys: Vec<Keys> = contacts.iter().map(Keys::of).collect();
    // A pair that shares no name, e-mail or phone scores 0: only pairs that
    // share one are worth comparing (every pair, below a threshold of 0).
    // Comparing every pair was 300 x 300 normalizations on every rebuild of
    // the window (AzContacts, 2026-10-06).
    let mut candidates: BTreeSet<(usize, usize)> = BTreeSet::new();
    if threshold <= 0.0 {
        for i in 0..contacts.len() {
            for j in i + 1..contacts.len() {
                candidates.insert((i, j));
            }
        }
    } else {
        // One bucket per key value (a name that happens to equal a phone's
        // digits only adds a candidate, which then scores what it scores).
        let mut buckets: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, k) in keys.iter().enumerate() {
            let shared = core::iter::once(k.name.as_str())
                .chain(k.emails.iter().map(String::as_str))
                .chain(k.phones.iter().map(String::as_str));
            for key in shared.filter(|key| !key.is_empty()) {
                buckets.entry(key).or_default().push(i);
            }
        }
        for members in buckets.values() {
            for (x, &i) in members.iter().enumerate() {
                for &j in &members[x + 1..] {
                    if i != j {
                        candidates.insert((i.min(j), i.max(j)));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (i, j) in candidates {
        let (a, b) = (&contacts[i], &contacts[j]);
        if ignored
            .iter()
            .any(|(x, y)| (x == &a.uid && y == &b.uid) || (x == &b.uid && y == &a.uid))
        {
            continue;
        }
        let (score, reasons) = similarity_of(&keys[i], &keys[j]);
        if score >= threshold {
            out.push(Pair { a: i, b: j, score, reasons });
        }
    }
    out.sort_by(|x, y| y.score.partial_cmp(&x.score).unwrap_or(std::cmp::Ordering::Equal).then(x.a.cmp(&y.a)));
    out
}

/// The default threshold of the duplicates finder.
pub const THRESHOLD: f32 = 0.9;

/// Which side a single field comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pick {
    #[default]
    A,
    B,
}

/// The user's choices on the merge screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MergePlan {
    pub name: Pick,
    pub company: Pick,
    pub birthday: Pick,
    pub photo: Pick,
    pub notes: Pick,
    /// Keep both notes (joined), whatever `notes` says.
    pub notes_both: bool,
}

fn pick<'a>(p: Pick, a: &'a str, b: &'a str) -> &'a str {
    let (first, second) = match p {
        Pick::A => (a, b),
        Pick::B => (b, a),
    };
    if first.trim().is_empty() {
        second
    } else {
        first
    }
}

fn union_labeled(a: &[Labeled], b: &[Labeled], key: impl Fn(&str) -> String) -> Vec<Labeled> {
    let mut out: Vec<Labeled> = Vec::new();
    for item in a.iter().chain(b) {
        let k = key(&item.value);
        if k.is_empty() || out.iter().any(|o| key(&o.value) == k) {
            continue;
        }
        out.push(item.clone());
    }
    out
}

/// A field of a contact that a merge has room for once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Single {
    Name,
    /// The company, the department and the job title: one block.
    Company,
    Birthday,
    Photo,
    Notes,
}

/// Whether the two say something else in `field`, so that [`merge`] can keep one of them only: the side the plan picks. The person
/// is asked then, and only then: in every other case the merge has what either of them says.
#[must_use]
pub fn asks(a: &Contact, b: &Contact, field: Single) -> bool {
    match field {
        Single::Name => has_name(a) && has_name(b) && a.display_name() != b.display_name(),
        Single::Company => company(a).into_iter().zip(company(b)).any(|(x, y)| differ(x, y)),
        Single::Birthday => matches!((a.birthday, b.birthday), (Some(x), Some(y)) if x != y),
        Single::Photo => differ(&a.photo, &b.photo),
        Single::Notes => differ(&a.notes, &b.notes),
    }
}

/// Both are said, and not the same.
fn differ(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    !a.is_empty() && !b.is_empty() && a != b
}

/// A name of its own: a company's card without one is called by its company, an address without one by itself.
fn has_name(c: &Contact) -> bool {
    !c.composed_name().is_empty() || !c.formatted.trim().is_empty()
}

fn company(c: &Contact) -> [&str; 3] {
    [&c.org, &c.department, &c.title]
}

/// The names of a list written in one line (`Annie, Nana`): the ones of both, each once.
fn both(a: &str, b: &str) -> String {
    let mut all: Vec<&str> = Vec::new();
    for name in a.split(',').chain(b.split(',')).map(str::trim) {
        if !name.is_empty() && !all.contains(&name) {
            all.push(name);
        }
    }
    all.join(", ")
}

/// The merged contact (it keeps `a`'s UID, so `a`'s file is rewritten and
/// `b`'s deleted). A single field is the plan's side where [`asks`] says so, and else what either of the two has.
#[must_use]
pub fn merge(a: &Contact, b: &Contact, plan: &MergePlan) -> Contact {
    let side = |field: Single, picked: Pick| asks(a, b, field).then_some(picked);
    let one = |side: Option<Pick>, x: &str, y: &str| match side {
        Some(Pick::A) => x.to_string(),
        Some(Pick::B) => y.to_string(),
        None => pick(Pick::A, x, y).to_string(),
    };
    // the parts of a name go together: two ways to split the same words (`Dr.` as a part of its own, or not) would say one twice
    let named = match side(Single::Name, plan.name) {
        Some(Pick::A) => a,
        Some(Pick::B) => b,
        None if a.composed_name().is_empty() && !b.composed_name().is_empty() => b,
        None => a,
    };
    let formatted = if asks(a, b, Single::Name) { named.formatted.clone() } else { pick(Pick::A, &a.formatted, &b.formatted).to_string() };
    let company = side(Single::Company, plan.company);
    let photo = side(Single::Photo, plan.photo);
    let birthday = match side(Single::Birthday, plan.birthday) {
        Some(Pick::B) => b.birthday,
        _ => a.birthday.or(b.birthday),
    };
    let notes = match side(Single::Notes, plan.notes) {
        Some(_) if plan.notes_both => format!("{}\n{}", a.notes.trim(), b.notes.trim()),
        picked => one(picked, &a.notes, &b.notes),
    };
    let mut addresses: Vec<Address> = Vec::new();
    for addr in a.addresses.iter().chain(&b.addresses) {
        let k = fold(&addr.lines().join(" "));
        if !k.is_empty() && !addresses.iter().any(|x| fold(&x.lines().join(" ")) == k) {
            addresses.push(addr.clone());
        }
    }
    let mut groups = a.groups.clone();
    for g in &b.groups {
        if !groups.contains(g) {
            groups.push(g.clone());
        }
    }
    let mut extra = a.extra.clone();
    for p in &b.extra {
        if !extra.iter().any(|x| x.to_line() == p.to_line()) {
            extra.push(p.clone());
        }
    }
    Contact {
        uid: a.uid.clone(),
        prefix: named.prefix.clone(),
        given: named.given.clone(),
        additional: named.additional.clone(),
        family: named.family.clone(),
        suffix: named.suffix.clone(),
        formatted,
        nickname: both(&a.nickname, &b.nickname),
        org: one(company, &a.org, &b.org),
        department: one(company, &a.department, &b.department),
        title: one(company, &a.title, &b.title),
        phones: union_labeled(&a.phones, &b.phones, |v| normalize_phone(v).unwrap_or_else(|| v.trim().to_string())),
        emails: union_labeled(&a.emails, &b.emails, normalize_email),
        addresses,
        urls: union_labeled(&a.urls, &b.urls, |v| v.trim().trim_end_matches('/').to_lowercase()),
        birthday,
        notes,
        photo: one(photo, &a.photo, &b.photo),
        groups,
        favorite: a.favorite || b.favorite,
        custom: {
            let mut custom = a.custom.clone();
            for f in &b.custom {
                if !custom.contains(f) {
                    custom.push(f.clone());
                }
            }
            custom
        },
        extra,
    }
}

#[cfg(test)]
#[path = "dupes_merge_test.rs"]
mod dupes_merge_test;

#[cfg(test)]
mod tests {
    use azul_appkit::phrase::{Phrase, Text};

    use super::*;
    use crate::contact::Birthday;

    fn anna() -> Contact {
        Contact {
            uid: "a".into(),
            given: "Anna".into(),
            family: "Berg".into(),
            org: "Northwind".into(),
            department: "Finance".into(),
            emails: vec![Labeled::new("work", "anna@example.org")],
            phones: vec![Labeled::new("mobile", "+49 151 0000 0004")],
            photo: "data:image/png;base64,AAAA".into(),
            groups: vec!["Work".into()],
            ..Contact::default()
        }
    }

    fn anna_imported() -> Contact {
        Contact {
            uid: "b".into(),
            given: "Anna".into(),
            family: "Berg (imported)".into(),
            emails: vec![Labeled::new("home", "anna.berg@example.net")],
            phones: vec![Labeled::new("mobile", "+49 151 0000 0014")],
            birthday: Some(Birthday { year: None, month: 5, day: 2 }),
            notes: "Met at the fair.".into(),
            groups: vec!["Book club".into()],
            ..Contact::default()
        }
    }

    #[test]
    fn phones_compare_by_their_last_nine_digits() {
        assert_eq!(normalize_phone("+49 151 0000 0004"), normalize_phone("0151 00000004"));
        assert_eq!(normalize_phone("0049 (151) 0000-0004"), normalize_phone("+49 151 0000 0004"));
        assert_ne!(normalize_phone("+49 151 0000 0004"), normalize_phone("+49 151 0000 0014"));
        assert_eq!(normalize_phone("112"), None, "too short to say");
    }

    #[test]
    fn a_name_with_a_note_matches_the_plain_name() {
        assert_eq!(name_key(&anna()), "anna berg");
        assert_eq!(name_key(&anna_imported()), "anna berg");
        let (score, reasons) = similarity(&anna(), &anna_imported());
        assert!((score - 0.9).abs() < 1e-6, "{score}");
        assert_eq!(reasons, vec![Text::key("azcontacts-dupe-same-name")]);
        let mut same = anna_imported();
        same.family = "Berg".into();
        same.phones.clear();
        same.emails.clear();
        assert!((similarity(&anna(), &same).0 - 0.93).abs() < 1e-6, "exactly the same name");
    }

    #[test]
    fn a_shared_email_or_phone_makes_a_duplicate() {
        let mut other = Contact {
            uid: "c".into(),
            given: "A.".into(),
            family: "Berg".into(),
            emails: vec![Labeled::new("home", " ANNA@example.org ")],
            ..Contact::default()
        };
        let (score, reasons) = similarity(&anna(), &other);
        assert!((score - 0.95).abs() < 1e-6);
        assert_eq!(
            reasons,
            vec![Text::from(Phrase::new("azcontacts-dupe-same-email").arg("email", "anna@example.org"))]
        );
        other.emails.clear();
        other.phones = vec![Labeled::new("work", "0151 00000004")];
        assert_eq!(similarity(&anna(), &other).1, vec![Text::key("azcontacts-dupe-same-phone")]);
        let mut twin = anna();
        twin.uid = "d".into();
        assert!((similarity(&anna(), &twin).0 - 0.99).abs() < 1e-6, "name and email: almost certain");
    }

    #[test]
    fn strangers_and_nameless_cards_are_not_duplicates() {
        let stranger = Contact {
            uid: "s".into(),
            given: "Ben".into(),
            family: "Krüger".into(),
            ..Contact::default()
        };
        assert_eq!(similarity(&anna(), &stranger).0, 0.0);
        let empty1 = Contact { uid: "e1".into(), ..Contact::default() };
        let empty2 = Contact { uid: "e2".into(), ..Contact::default() };
        assert_eq!(similarity(&empty1, &empty2).0, 0.0);
    }

    #[test]
    fn the_finder_lists_pairs_best_first_and_skips_ignored_ones() {
        let mut twin = anna();
        twin.uid = "d".into();
        let book = vec![anna(), anna_imported(), twin];
        let pairs = find_duplicates(&book, THRESHOLD, &[]);
        assert_eq!(pairs.iter().map(|p| (p.a, p.b)).collect::<Vec<_>>(), vec![(0, 2), (0, 1), (1, 2)]);
        let ignored = vec![("d".to_string(), "a".to_string())];
        let pairs = find_duplicates(&book, THRESHOLD, &ignored);
        assert_eq!(pairs.iter().map(|p| (p.a, p.b)).collect::<Vec<_>>(), vec![(0, 1), (1, 2)]);
    }

    #[test]
    fn a_merge_keeps_both_sides_of_the_lists_and_the_picked_single_fields() {
        let plan = MergePlan {
            notes_both: true,
            ..MergePlan::default()
        };
        let m = merge(&anna(), &anna_imported(), &plan);
        assert_eq!(m.uid, "a", "the first contact's file stays");
        assert_eq!(m.display_name(), "Anna Berg");
        assert_eq!(m.org, "Northwind");
        assert_eq!(
            m.emails.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(),
            vec!["anna@example.org", "anna.berg@example.net"]
        );
        assert_eq!(m.phones.len(), 2);
        assert_eq!(m.birthday, anna_imported().birthday, "A had none: B's");
        assert_eq!(m.notes, "Met at the fair.");
        assert_eq!(m.photo, anna().photo);
        assert_eq!(m.groups, vec!["Work", "Book club"]);
    }

    #[test]
    fn picking_b_takes_bs_name_and_a_same_number_is_kept_once() {
        let mut b = anna_imported();
        b.phones = vec![Labeled::new("mobile", "0151 00000004")];
        let plan = MergePlan {
            name: Pick::B,
            photo: Pick::B,
            ..MergePlan::default()
        };
        let m = merge(&anna(), &b, &plan);
        assert_eq!(m.family, "Berg (imported)");
        assert_eq!(m.phones.len(), 1, "the same number in two spellings is one");
        assert_eq!(m.photo, anna().photo, "B has no photo: A's");
    }

    /// The bucketed finder (only pairs that share a name, an e-mail or a phone
    /// are compared) finds exactly what comparing every pair finds - the same
    /// pairs, scores, reasons and order - on the 300-contact sample book, with
    /// and without an ignored pair. It replaced a 300 x 300 comparison that ran
    /// on every rebuild of the window.
    #[test]
    fn the_bucketed_finder_finds_what_comparing_every_pair_finds() {
        let book = crate::sample::sample_book();
        let exhaustive = |ignored: &[(String, String)]| {
            let mut out = Vec::new();
            for i in 0..book.len() {
                for j in i + 1..book.len() {
                    let (a, b) = (&book[i], &book[j]);
                    if ignored
                        .iter()
                        .any(|(x, y)| (x == &a.uid && y == &b.uid) || (x == &b.uid && y == &a.uid))
                    {
                        continue;
                    }
                    let (score, reasons) = similarity(a, b);
                    if score >= THRESHOLD {
                        out.push(Pair { a: i, b: j, score, reasons });
                    }
                }
            }
            out.sort_by(|x, y| {
                y.score
                    .partial_cmp(&x.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(x.a.cmp(&y.a))
            });
            out
        };
        let found = find_duplicates(&book, THRESHOLD, &[]);
        assert!(!found.is_empty(), "the sample book has duplicates");
        assert_eq!(found, exhaustive(&[]));
        let first = &found[0];
        let ignored = vec![(book[first.a].uid.clone(), book[first.b].uid.clone())];
        assert_eq!(find_duplicates(&book, THRESHOLD, &ignored), exhaustive(&ignored));
    }
}
