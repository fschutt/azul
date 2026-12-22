//! A change of a contact, made in the contact's own text.
//!
//! The app edits its model of a contact: a name, phones with a label, notes. The text of the server holds
//! more: a phone's `PREF`, a picture's crop, Apple's labels, properties nobody knows. So the change is what
//! differs between the model BEFORE and AFTER the edit, both written as vCards by the app's own writer, and
//! only that is put into the server's text ([`apply`]).

use std::collections::{BTreeMap, BTreeSet};

use azul_pim::content_line::{split_unescaped, unescape_text, ContentLine};

use crate::{
    doc::{Component, Doc, DocError, Line, Node},
    merge::{by_group, companions, is_bookkeeping, value_key, Item},
};

/// A card taken apart: a property with the labels that belong to it, or anything else.
enum Piece {
    Item(Item),
    Other(Node),
}

impl Piece {
    /// The item, when it is one called `name`.
    fn item(&self, name: &str) -> Option<&Item> {
        match self {
            Piece::Item(item) if item.lines.first().is_some_and(|l| l.name() == name) => Some(item),
            _ => None,
        }
    }
}

/// The nodes of `card` with every label behind its line.
fn pieces_of(card: &Component) -> Vec<Piece> {
    let side = companions(card);
    let labels = by_group(card, &side);
    card.nodes
        .iter()
        .enumerate()
        .filter(|(at, _)| !side.contains(at))
        .map(|(_, node)| match node {
            Node::Line(line) => {
                let mut lines = vec![line.clone()];
                if let Some(group) = &line.parsed.group {
                    lines.extend(labels.get(group.as_str()).into_iter().flatten().map(|l| (*l).clone()));
                }
                Piece::Item(Item { lines })
            }
            other => Piece::Other(other.clone()),
        })
        .collect()
}

/// The items called `name` of `pieces`, in order.
fn items_of(pieces: &[Piece], name: &str) -> Vec<Item> {
    pieces.iter().filter_map(|p| p.item(name).cloned()).collect()
}

/// For each of `after`, which of `before` it was: the same one first, then one with the same value (another
/// label), then the others in their order.
fn pairs(before: &[Item], after: &[Item]) -> Vec<Option<usize>> {
    let mut left: BTreeSet<usize> = (0..before.len()).collect();
    let mut out: Vec<Option<usize>> = vec![None; after.len()];
    let value = |item: &Item| item.lines.first().map(|l| value_key(&l.parsed)).unwrap_or_default();
    let names: [&dyn Fn(&Item) -> String; 2] = [&Item::key, &value];
    for name in names {
        let mut there: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for &b in &left {
            there.entry(name(&before[b])).or_default().insert(b);
        }
        for (i, item) in after.iter().enumerate().filter(|(i, _)| out[*i].is_none()).collect::<Vec<_>>() {
            if let Some(found) = there.get_mut(&name(item)).and_then(BTreeSet::pop_first) {
                left.remove(&found);
                out[i] = Some(found);
            }
        }
    }
    for one in out.iter_mut().filter(|one| one.is_none()) {
        *one = left.pop_first();
    }
    out
}

/// The value `there` of a property with parts (a name, an address, a company) with the parts in it that differ
/// between `was` and `now`: the others stay as they were written (`Maria,Luise` is two names).
fn parts_changed(name: &str, there: &str, was: &str, now: &str) -> String {
    let (mut parts, was, now) = (split_unescaped(there, ';'), split_unescaped(was, ';'), split_unescaped(now, ';'));
    let none = String::new();
    let part = |of: &[String], i: usize| of.get(i).unwrap_or(&none).clone();
    for i in 0..was.len().max(now.len()) {
        if unescape_text(&part(&was, i)) == unescape_text(&part(&now, i)) {
            continue;
        }
        if name == "ORG" && i > 0 {
            // the app shows all units of a company as one department
            parts.truncate(1);
            parts.extend(now.iter().skip(1).cloned());
            break;
        }
        if parts.len() <= i {
            parts.resize(i + 1, String::new());
        }
        parts[i] = part(&now, i);
    }
    parts.join(";")
}

/// The server's item `there` with the change from `was` to `now` in it.
fn changed(there: &Item, was: &Item, now: &Item) -> Item {
    let (Some(line), Some(old), Some(new)) = (there.lines.first(), was.lines.first(), now.lines.first()) else {
        return now.clone();
    };
    // a picture is its parameters too: nothing of the old one describes the new one
    if new.name() == "PHOTO" {
        return now.clone();
    }
    let mut parsed: ContentLine = line.parsed.clone();
    let mut lines = there.lines.clone();
    if value_key(&old.parsed) != value_key(&new.parsed) {
        parsed.value = new.parsed.value.clone();
        // what the old value was: its kind, the label made of an address, a birthday's year that is none
        parsed.params.retain(|(name, _)| !matches!(name.as_str(), "VALUE" | "LABEL" | "GEO" | "X-APPLE-OMIT-YEAR"));
        if matches!(new.name(), "N" | "ADR" | "ORG") {
            parsed.value = parts_changed(new.name(), &line.parsed.value, &old.parsed.value, &new.parsed.value);
        }
    }
    if old.parsed.types() != new.parsed.types() {
        let preferred = parsed.types().iter().any(|t| t == "pref");
        parsed.params.retain(|(name, _)| name != "TYPE");
        let mut types: Vec<String> = new.parsed.param("TYPE").map(<[String]>::to_vec).unwrap_or_default();
        if preferred {
            types.push(String::from("pref"));
        }
        if !types.is_empty() {
            parsed.params.push((String::from("TYPE"), types));
        }
        // Apple's label would still say the old one
        lines.retain(|l| l.name() != "X-ABLABEL");
    }
    lines[0] = Line::new(parsed);
    Item { lines }
}

/// Puts what differs between the cards `before` and `after` into the card `raw`; `now` (`20261221T220000Z`)
/// is the new `REV` of a card that has one. Everything else of `raw` stays as it is.
///
/// # Errors
///
/// One of the three is no vCard.
pub fn apply(raw: &str, before: &str, after: &str, now: &str) -> Result<String, DocError> {
    let mut doc = Doc::parse(raw)?;
    let (before, after) = (Doc::parse(before)?, Doc::parse(after)?);
    let before = pieces_of(before.root("VCARD").ok_or(DocError::Missing)?);
    let after = pieces_of(after.root("VCARD").ok_or(DocError::Missing)?);
    let card = doc.root_mut("VCARD").ok_or(DocError::Missing)?;
    let mut pieces = pieces_of(card);
    let mut names: Vec<String> = Vec::new();
    for piece in after.iter().chain(&before) {
        let Piece::Item(item) = piece else { continue };
        let Some(name) = item.lines.first().map(Line::name) else { continue };
        if !names.iter().any(|n| n == name) && !is_bookkeeping(name) && !matches!(name, "UID" | "KIND") {
            names.push(name.to_string());
        }
    }
    let mut any = false;
    for name in &names {
        any |= apply_name(&mut pieces, name, &items_of(&before, name), &items_of(&after, name));
    }
    if any {
        card.nodes = pieces
            .into_iter()
            .flat_map(|piece| match piece {
                Piece::Item(item) => item.lines.into_iter().map(Node::Line).collect(),
                Piece::Other(node) => vec![node],
            })
            .collect();
        if card.first("REV").is_some() {
            card.set(ContentLine::new("REV", now));
        }
    }
    Ok(doc.to_text())
}

/// The change from `was` to `now` of the properties called `name`, put into `pieces`; whether there was one.
fn apply_name(pieces: &mut Vec<Piece>, name: &str, was: &[Item], now: &[Item]) -> bool {
    // A line without a value is none the app shows. In a list (an empty address) it stays as it is; of a property a
    // card has once (`N:;;;;`) it is the place of the new value.
    let is_list = matches!(name, "ADR" | "TEL" | "EMAIL" | "URL");
    let says = |item: &Item| item.lines.first().is_some_and(|l| l.parsed.value.chars().any(|c| !matches!(c, ';' | ',' | ' ')));
    let with_words = |items: &[Item]| -> Vec<Item> { items.iter().filter(|i| is_list || says(i) || !items.iter().any(says)).cloned().collect() };
    let (was, now) = (&with_words(was)[..], &with_words(now)[..]);
    if was.iter().map(Item::key).eq(now.iter().map(Item::key)) {
        return false;
    }
    let value = |item: &Item| item.lines.first().map(|l| value_key(&l.parsed));
    let all: Vec<usize> = (0..pieces.len()).filter(|&at| pieces[at].item(name).is_some()).collect();
    let filled: Vec<usize> = all.iter().copied().filter(|&at| pieces[at].item(name).is_some_and(says)).collect();
    let there = if is_list || !filled.is_empty() { filled } else { all.clone() };
    // One text the app makes of several lines (two notes): all of them are the old text.
    let one_from_many = matches!(name, "NOTE" | "CATEGORIES") && was.len() == 1 && now.len() <= 1 && there.len() > 1;
    // Which of the server's items each of `was` is.
    let place: Vec<Option<usize>> = if one_from_many {
        vec![None]
    } else if was.len() == there.len() {
        there.iter().copied().map(Some).collect()
    } else {
        // By value first, then in order. Of several lines the app has one field for (two jobs) it shows the last.
        let mut left = there.clone();
        let mut place: Vec<Option<usize>> = was
            .iter()
            .map(|item| {
                let found = left.iter().rposition(|&at| pieces[at].item(name).and_then(value) == value(item))?;
                Some(left.remove(found))
            })
            .collect();
        if was.len() == 1 && place[0].is_none() {
            place[0] = left.pop();
        }
        for spot in place.iter_mut().filter(|spot| spot.is_none()) {
            if !left.is_empty() {
                *spot = Some(left.remove(0));
            }
        }
        place
    };
    let pair = pairs(was, now);
    let mut gone: BTreeSet<usize> = if one_from_many { there.iter().copied().collect() } else { BTreeSet::new() };
    for (i, at) in place.iter().enumerate() {
        if !pair.contains(&Some(i)) {
            gone.extend(at);
        }
    }
    if !is_list && !now.is_empty() {
        gone.extend(all.iter().filter(|&&at| !place.contains(&Some(at)) && !pieces[at].item(name).is_some_and(says)));
    }
    let mut fresh: Vec<Piece> = Vec::new();
    for (item, from) in now.iter().zip(&pair) {
        match from.and_then(|b| place[b].map(|at| (b, at))) {
            Some((b, _)) if was[b].key() == item.key() => {}
            Some((b, at)) => {
                if let Some(old) = pieces[at].item(name) {
                    pieces[at] = Piece::Item(changed(old, &was[b], item));
                }
            }
            None => fresh.push(Piece::Item(item.clone())),
        }
    }
    // Two items made here may carry the group of another one there.
    let mut used: BTreeSet<String> = pieces
        .iter()
        .filter_map(|p| match p {
            Piece::Item(item) => item.lines.first().and_then(|l| l.parsed.group.clone()),
            Piece::Other(_) => None,
        })
        .collect();
    for piece in &mut fresh {
        let Piece::Item(item) = piece else { continue };
        let Some(group) = item.lines.first().and_then(|l| l.parsed.group.clone()) else { continue };
        if !used.insert(group) {
            let free = (1..).map(|n| format!("item{n}")).find(|g| !used.contains(g)).unwrap_or_default();
            for line in &mut item.lines {
                *line = Line::new(ContentLine { group: Some(free.clone()), ..line.parsed.clone() });
            }
            used.insert(free);
        }
    }
    // A new item goes after the last one of its kind, else to the end.
    let end = there.last().map_or(pieces.len(), |last| last + 1);
    let end = end - gone.range(..end).count();
    let mut at = 0;
    pieces.retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    pieces.splice(end..end, fresh);
    true
}

/// The version of a card: `4.0`, else `3.0`.
#[must_use]
pub fn is_version_4(raw: &str) -> bool {
    Doc::parse(raw)
        .ok()
        .and_then(|doc| doc.root("VCARD").and_then(|c| c.first("VERSION").map(|v| v.value.trim() == "4.0")))
        .unwrap_or(false)
}

/// Whether a card is a list of people (Apple's groups, vCard 4's `KIND:group`) and no contact.
#[must_use]
pub fn is_group(card: &Component) -> bool {
    ["KIND", "X-ADDRESSBOOKSERVER-KIND"]
        .iter()
        .filter_map(|name| card.first(name))
        .any(|l| l.value.trim().eq_ignore_ascii_case("group"))
}

/// The UID of a text's first card or event.
#[must_use]
pub fn uid_of(text: &str) -> Option<String> {
    let doc = Doc::parse(text).ok()?;
    let uid = match doc.root("VCARD") {
        Some(card) => card.first("UID")?.text(),
        None => doc
            .root("VCALENDAR")?
            .components()
            .find_map(|c| c.first("UID"))?
            .text(),
    };
    let uid = uid.trim();
    (!uid.is_empty()).then(|| uid.to_string())
}

/// `text` (a card, or a calendar with one entry) under another UID.
///
/// # Errors
///
/// The text is neither.
pub fn with_uid(text: &str, uid: &str) -> Result<String, DocError> {
    let mut doc = Doc::parse(text)?;
    if let Some(card) = doc.root_mut("VCARD") {
        card.set(ContentLine::text_value("UID", uid));
        return Ok(doc.to_text());
    }
    let calendar = doc.root_mut("VCALENDAR").ok_or(DocError::Missing)?;
    for c in calendar.components_mut() {
        if c.name != "VTIMEZONE" {
            c.set(ContentLine::text_value("UID", uid));
        }
    }
    Ok(doc.to_text())
}

#[cfg(test)]
#[path = "card_test.rs"]
mod card_test;
