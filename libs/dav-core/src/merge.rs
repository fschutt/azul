//! Two changes of one entry, put together: the version both started from (`base`), the version changed here
//! (`mine`) and the version changed on the server (`theirs`).
//!
//! An entry is compared property by property. What only one side changed is taken from that side; what both
//! changed to the same is the same; what both changed to different values is a conflict, and the caller keeps
//! BOTH entries ([`crate::sync`]). Nothing is decided by the clock.
//!
//! - Phones, addresses, attendees, categories and left-out days are lists: a phone added here and one added
//!   there are both kept.
//! - An event's start, end, length and repeat rule are one thing: half of one side's times and half of the
//!   other's would be a time nobody chose. A series moved on one side whose single dates were changed on
//!   the other is a conflict too.
//! - Lines a program writes about itself (`DTSTAMP`, `REV`, `PRODID`) never make a conflict.
//!
//! The result is the server's text with this side's changed lines put in, so what neither the app nor this
//! crate knows stays as it is.

use std::collections::{BTreeMap, BTreeSet};

use azul_pim::content_line::{split_unescaped, unescape_text, ContentLine};

use crate::{
    doc::{Component, Doc, Line, Node},
    limits::{ALARMS_MAX, LABELS_MAX, LIST_BYTES_MAX},
};

/// What the merge of two changes is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merged {
    /// The server has it all already.
    Theirs,
    /// The server's text with this side's changes in it: to be sent.
    Both(String),
    /// Both changed the same thing in different ways.
    Conflict,
}

/// What names one thing that is merged as a whole: a slot and, in a list, which of its items.
type Key = (String, String);

/// The properties a program writes about itself: never a difference.
pub(crate) fn is_bookkeeping(name: &str) -> bool {
    matches!(
        name,
        "DTSTAMP" | "LAST-MODIFIED" | "CREATED" | "SEQUENCE" | "PRODID" | "REV" | "X-MOZ-GENERATION" | "VERSION" | "CALSCALE" | "METHOD"
    )
}

/// The properties that are one thing together.
fn slot_of(component: &str, name: &str) -> String {
    let group = match (component, name) {
        ("VCARD", "N" | "FN" | "SORT-STRING") => "name",
        ("VEVENT", "DTSTART" | "DTEND" | "DURATION" | "RRULE" | "EXRULE" | "RDATE") => "time",
        _ => name,
    };
    group.to_string()
}

/// Whether each line called `name` is an item of its own.
fn is_list(name: &str) -> bool {
    matches!(
        name,
        "TEL" | "EMAIL" | "ADR" | "URL" | "IMPP" | "RELATED" | "X-SOCIALPROFILE" | "X-AZLIN-FIELD" | "X-ABRELATEDNAMES" | "X-ABDATE"
            | "KEY" | "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER"
            | "ATTENDEE" | "ATTACH" | "COMMENT" | "CONTACT" | "RELATED-TO" | "CONFERENCE" | "IMAGE" | "EXDATE" | "CATEGORIES"
    )
}

/// Whether a line called `name` holds several items, comma between.
fn holds_several(name: &str) -> bool {
    matches!(name, "EXDATE" | "CATEGORIES")
}

/// Apple's lines that say something about the line of the same group (`item1.X-ABLabel`).
fn is_companion(name: &str) -> bool {
    matches!(name, "X-ABLABEL" | "X-ABADR")
}

/// Properties whose value is one text: a comma or semicolon in it separates nothing.
fn is_plain_text(name: &str) -> bool {
    matches!(name, "FN" | "NOTE" | "TITLE" | "ROLE" | "SUMMARY" | "DESCRIPTION" | "LOCATION" | "COMMENT" | "UID" | "X-AZLIN-FIELD")
}

/// Whether the value is a picture or a key, written as base64 or as a `data:` address.
fn is_binary(name: &str) -> bool {
    matches!(name, "PHOTO" | "LOGO" | "SOUND" | "KEY")
}

/// A value as it is compared: its escapes read, its separators kept apart from escaped ones. What servers
/// write in a way of their own (vCard 3 and 4 spell dates and pictures differently, the parts of a repeat rule
/// have no order) is one value here.
pub(crate) fn value_key(line: &ContentLine) -> String {
    let value = line.value.trim();
    match line.name.as_str() {
        "RRULE" | "EXRULE" => {
            let mut parts: Vec<String> = value.split(';').map(|p| p.trim().to_ascii_uppercase()).filter(|p| !p.is_empty()).collect();
            parts.sort();
            return parts.join(";");
        }
        // 1987-03-14 and 19870314, --03-14 and --0314
        "BDAY" | "ANNIVERSARY" | "DEATHDATE" => {
            let (open, rest) = value.strip_prefix("--").map_or(("", value), |rest| ("--", rest));
            return format!("{open}{}", rest.replace(['-', ':'], "").to_ascii_uppercase());
        }
        name if is_binary(name) => {
            let data = value.get(..5).filter(|s| s.eq_ignore_ascii_case("data:")).and_then(|_| value.split_once(','));
            return data.map_or(value, |(_, data)| data).chars().filter(|c| !c.is_whitespace()).collect();
        }
        _ => {}
    }
    if is_plain_text(&line.name) {
        return unescape_text(value).replace("\r\n", "\n").trim_end().to_string();
    }
    let parts: Vec<String> = split_unescaped(value, ';')
        .iter()
        .map(|part| {
            split_unescaped(part, ',')
                .iter()
                .map(|item| unescape_text(item))
                .collect::<Vec<_>>()
                .join("\u{1e}")
        })
        .collect();
    let mut key = parts.join("\u{1f}");
    if line.name == "N" || line.name == "ADR" || line.name == "ORG" {
        // empty parts at the end say nothing
        while key.ends_with('\u{1f}') {
            key.pop();
        }
    }
    for scheme in ["mailto:", "tel:"] {
        if key.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)) {
            key = key[scheme.len()..].to_string();
        }
    }
    key
}

/// A line as it is compared: its name, its parameters in one order and its value.
fn line_key(line: &ContentLine) -> String {
    if is_binary(&line.name) {
        return format!("{}||{}", line.name, value_key(line));
    }
    // `TYPE=a,b` and `TYPE=a;TYPE=b` are the same
    let mut params: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (name, values) in &line.params {
        let set = params.entry(name.as_str()).or_default();
        for value in values.iter().flat_map(|v| v.split(',')).map(str::trim).filter(|v| !v.is_empty()) {
            set.insert(if name == "TYPE" { value.to_ascii_lowercase() } else { value.to_string() });
        }
    }
    let params: Vec<String> = params
        .iter()
        .map(|(name, values)| format!("{name}={}", values.iter().cloned().collect::<Vec<_>>().join(",")))
        .collect();
    format!("{}|{}|{}", line.name, params.join("|"), value_key(line))
}

/// One item: a property line and the lines of its group that say something about it.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub(crate) lines: Vec<Line>,
}

impl Item {
    pub(crate) fn key(&self) -> String {
        let mut keys: Vec<String> = self.lines.iter().map(|l| line_key(&l.parsed)).collect();
        // the main line first, its companions in one order
        if let Some((_, rest)) = keys.split_first_mut() {
            rest.sort();
        }
        keys.join("\n")
    }
}

/// The things of a component, each with its items, in the order they were written.
#[derive(Debug, Default)]
struct Parts {
    order: Vec<Key>,
    items: BTreeMap<Key, Vec<Item>>,
}

impl Parts {
    fn add(&mut self, key: Key, item: Item) {
        if !self.items.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.items.entry(key).or_default().push(item);
    }

    /// The items of `key` as they are compared; empty when there are none.
    fn said(&self, key: &Key) -> Vec<String> {
        self.items
            .get(key)
            .map(|items| items.iter().map(Item::key).collect())
            .unwrap_or_default()
    }
}

/// The lines of `component` that are a companion of another line: by index in its nodes. Of one group the first
/// [`LABELS_MAX`]; any more are lines like others.
pub(crate) fn companions(component: &Component) -> BTreeSet<usize> {
    let mains: BTreeSet<&str> = component
        .lines()
        .filter(|l| !is_companion(l.name()))
        .filter_map(|l| l.parsed.group.as_deref())
        .collect();
    let mut labels: BTreeMap<&str, usize> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for (i, node) in component.nodes.iter().enumerate() {
        let Node::Line(line) = node else { continue };
        let Some(group) = line.parsed.group.as_deref().filter(|g| is_companion(line.name()) && mains.contains(g)) else { continue };
        let count = labels.entry(group).or_default();
        *count += 1;
        if *count <= LABELS_MAX {
            out.insert(i);
        }
    }
    out
}

/// The companions `side` of `component`, by their group.
pub(crate) fn by_group<'a>(component: &'a Component, side: &BTreeSet<usize>) -> BTreeMap<&'a str, Vec<&'a Line>> {
    let mut out: BTreeMap<&str, Vec<&Line>> = BTreeMap::new();
    for &at in side {
        if let Some(Node::Line(line)) = component.nodes.get(at) {
            out.entry(line.parsed.group.as_deref().unwrap_or_default()).or_default().push(line);
        }
    }
    out
}

/// Whether the lists of `component` are compared value by value: each value is a line of its own then, with all its
/// parameters.
fn splits_lists(component: &Component) -> bool {
    let bytes_of = |line: &ContentLine| {
        let params: usize = line.params.iter().map(|(name, values)| name.len() + values.iter().map(String::len).sum::<usize>()).sum();
        line.value.len() + (line.value.matches(',').count() + 1).saturating_mul(params + 64)
    };
    let lists = component.lines().filter(|l| holds_several(l.name())).map(|l| bytes_of(&l.parsed));
    lists.fold(0_usize, usize::saturating_add) <= LIST_BYTES_MAX
}

/// The key of a line of `component`, one item of it.
fn key_of(component: &str, line: &ContentLine) -> Key {
    let id = if line.name == "ATTENDEE" {
        value_key(line).to_ascii_lowercase()
    } else if is_list(&line.name) {
        value_key(line)
    } else {
        String::new()
    };
    (slot_of(component, &line.name), id)
}

/// `line` as lines with one item each, when lists are split ([`splits_lists`]).
fn one_item_each(line: &Line, split: bool) -> Vec<Line> {
    let values = if split && holds_several(line.name()) {
        split_unescaped(&line.parsed.value, ',')
    } else {
        Vec::new()
    };
    if values.len() < 2 {
        return vec![line.clone()];
    }
    values
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .map(|v| Line::new(ContentLine { value: v.trim().to_string(), ..line.parsed.clone() }))
        .collect()
}

fn parts_of(component: &Component) -> Parts {
    let side = companions(component);
    let labels = by_group(component, &side);
    let split = splits_lists(component);
    let mut parts = Parts::default();
    for (i, node) in component.nodes.iter().enumerate() {
        let Node::Line(line) = node else { continue };
        if side.contains(&i) || is_bookkeeping(line.name()) {
            continue;
        }
        for one in one_item_each(line, split) {
            let key = key_of(&component.name, &one.parsed);
            let mut lines = vec![one];
            if let Some(group) = &line.parsed.group {
                lines.extend(labels.get(group.as_str()).into_iter().flatten().map(|l| (*l).clone()));
            }
            parts.add(key, Item { lines });
        }
    }
    parts
}

/// What names a component beside its siblings: an occurrence's `RECURRENCE-ID`, a zone's name; an alarm
/// is what it says.
fn component_id(component: &Component) -> Key {
    let value = |name: &str| component.first(name).map(|l| l.value.trim().to_string()).unwrap_or_default();
    let id = match component.name.as_str() {
        "VEVENT" | "VTODO" | "VJOURNAL" => format!("{} {}", value("UID"), value("RECURRENCE-ID")),
        "VTIMEZONE" => value("TZID"),
        _ => said(component),
    };
    (component.name.clone(), id)
}

/// A component as it is compared: its lines (without the bookkeeping) and its components, in one order.
fn said(component: &Component) -> String {
    let mut lines: Vec<String> = parts_of(component)
        .items
        .values()
        .flatten()
        .map(Item::key)
        .collect();
    lines.sort();
    let mut inner: Vec<String> = component.components().map(said).collect();
    inner.sort();
    format!("{}{{{}{{{}}}}}", component.name, lines.join("\n"), inner.join("\n"))
}

/// Whether two texts say the same: the order of the lines, the spelling and the bookkeeping do not count.
/// A text that cannot be read is the same as the very same text only.
#[must_use]
pub fn same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (Doc::parse(a), Doc::parse(b)) {
        (Ok(a), Ok(b)) => said_doc(&a) == said_doc(&b),
        _ => false,
    }
}

fn said_doc(doc: &Doc) -> Vec<String> {
    let mut all: Vec<String> = doc
        .nodes
        .iter()
        .filter_map(|n| match n {
            Node::Component(c) => Some(said(c)),
            _ => None,
        })
        .collect();
    all.sort();
    all
}

/// Which side a thing is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Take {
    Theirs,
    Mine,
}

/// What both sides started from, for one thing: what this device sent, when the server has it; else the version
/// both knew. A change of this device that arrived without its answer is no change of somebody else.
fn start_of<T: PartialEq + Clone>(base: &T, mut sent: impl Iterator<Item = T>, theirs: &T) -> T {
    if sent.any(|sent| sent == *theirs) {
        theirs.clone()
    } else {
        base.clone()
    }
}

/// The rule of all of it, for one thing: `None` is a conflict.
fn choose<T: PartialEq>(base: &T, mine: &T, theirs: &T) -> Option<Take> {
    if mine == theirs || mine == base {
        Some(Take::Theirs)
    } else if theirs == base {
        Some(Take::Mine)
    } else {
        None
    }
}

/// A group name `component` does not use.
fn free_group(component: &Component) -> String {
    let used: BTreeSet<&str> = component.lines().filter_map(|l| l.parsed.group.as_deref()).collect();
    (1..)
        .map(|n| format!("item{n}"))
        .find(|g| !used.contains(g.as_str()))
        .unwrap_or_default()
}

/// Takes the items of `key` out of `component`; where the first one was.
fn take_out(component: &mut Component, key: &Key) -> Option<usize> {
    let split = splits_lists(component);
    // a line that holds several items is written as one line for each first
    let mut nodes = Vec::with_capacity(component.nodes.len());
    for node in std::mem::take(&mut component.nodes) {
        match node {
            Node::Line(line) if holds_several(line.name()) && slot_of(&component.name, line.name()) == key.0 => {
                nodes.extend(one_item_each(&line, split).into_iter().map(Node::Line));
            }
            other => nodes.push(other),
        }
    }
    component.nodes = nodes;
    let side = companions(component);
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    let mut groups: BTreeSet<String> = BTreeSet::new();
    for (i, node) in component.nodes.iter().enumerate() {
        if let Node::Line(line) = node {
            if !side.contains(&i) && !is_bookkeeping(line.name()) && key_of(&component.name, &line.parsed) == *key {
                gone.insert(i);
                groups.extend(line.parsed.group.clone());
            }
        }
    }
    for &i in &side {
        if let Node::Line(line) = &component.nodes[i] {
            if line.parsed.group.as_ref().is_some_and(|g| groups.contains(g)) {
                gone.insert(i);
            }
        }
    }
    let first = gone.iter().next().copied();
    let mut i = 0;
    component.nodes.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
    first
}

/// Puts `items` into `component`: at `at`, else after its last line.
fn put_in(component: &mut Component, items: &[Item], at: Option<usize>) {
    let mut at = at.map(|at| at.min(component.nodes.len()));
    for item in items {
        let group = item.lines.iter().find_map(|l| l.parsed.group.clone()).map(|g| {
            let used = component.lines().any(|l| l.parsed.group.as_ref() == Some(&g));
            if used {
                free_group(component)
            } else {
                g
            }
        });
        for line in &item.lines {
            let line = if line.parsed.group == group {
                line.clone()
            } else {
                Line::new(ContentLine { group: group.clone(), ..line.parsed.clone() })
            };
            match &mut at {
                Some(at) => {
                    component.nodes.insert(*at, Node::Line(line));
                    *at += 1;
                }
                None => {
                    let end = component
                        .nodes
                        .iter()
                        .position(|n| matches!(n, Node::Component(_)))
                        .unwrap_or(component.nodes.len());
                    component.nodes.insert(end, Node::Line(line));
                }
            }
        }
    }
}

fn number(component: &Component, name: &str) -> u64 {
    component
        .first(name)
        .and_then(|l| l.value.trim().parse().ok())
        .unwrap_or(0)
}

/// The times of the series of `calendar`, and its single dates (changed or left out).
fn series_of(calendar: &Component) -> (Vec<String>, Vec<String>) {
    let events = || calendar.components().filter(|e| e.name == "VEVENT");
    let whole = events().find(|e| e.first("RECURRENCE-ID").is_none()).map(parts_of).unwrap_or_default();
    let mut dates: Vec<String> = events().filter(|e| e.first("RECURRENCE-ID").is_some()).map(said).collect();
    dates.extend(whole.items.keys().filter(|k| k.0 == "EXDATE").map(|k| k.1.clone()));
    dates.sort();
    (whole.said(&(String::from("time"), String::new())), dates)
}

/// Whether one side moved the series and the other one changed single dates of it.
fn series_clash(base: &Component, sent: &[&Component], mine: &Component, theirs: &Component) -> bool {
    let (mine, theirs, base) = (series_of(mine), series_of(theirs), series_of(base));
    let sent: Vec<_> = sent.iter().map(|s| series_of(s)).collect();
    let times = start_of(&base.0, sent.iter().map(|s| s.0.clone()), &theirs.0);
    let dates = start_of(&base.1, sent.iter().map(|s| s.1.clone()), &theirs.1);
    (mine.0 != times && theirs.1 != dates) || (theirs.0 != times && mine.1 != dates)
}

/// `component` without its lines called `name`.
fn without(component: &Component, name: &str) -> Component {
    let mut out = component.clone();
    out.remove(name);
    out
}

/// What tells an alarm from another.
struct Alarm {
    uid: Option<String>,
    action: Option<String>,
    /// All it says, but for when it was seen.
    said: String,
}

impl Alarm {
    fn of(component: &Component) -> Alarm {
        let value = |name: &str| component.first(name).map(|l| l.value.trim().to_string());
        Alarm { uid: value("UID").or_else(|| value("X-WR-ALARMUID")), action: value("ACTION"), said: said(&without(component, "ACKNOWLEDGED")) }
    }
}

/// The names of the components of `side`, in order, by what they are in `base`. An alarm has no name of its own in
/// most programs: it is the one of `base` with its UID, else the one that says the same, else the next one of its
/// kind; what is left is new.
fn names_in(base: &Component, side: &Component) -> Vec<Key> {
    let mut names: Vec<Key> = side.components().map(component_id).collect();
    let known: Vec<Alarm> = base.components().filter(|c| c.name == "VALARM").map(Alarm::of).collect();
    if known.is_empty() || known.len() > ALARMS_MAX {
        return names;
    }
    let mut left: Vec<(usize, Alarm)> = side.components().enumerate().filter(|(_, c)| c.name == "VALARM").map(|(at, c)| (at, Alarm::of(c))).collect();
    let mut free: Vec<usize> = (0..known.len()).collect();
    let rules: [fn(&Alarm, &Alarm) -> bool; 3] = [
        |a, b| a.uid.is_some() && a.uid == b.uid,
        |a, b| a.said == b.said,
        |a, b| a.action == b.action && (a.uid.is_none() || b.uid.is_none()),
    ];
    for rule in rules {
        left.retain(|(at, alarm)| {
            let Some(found) = free.iter().position(|&k| rule(alarm, &known[k])) else { return true };
            names[*at] = (String::from("VALARM"), format!("alarm {}", free.remove(found)));
            false
        });
    }
    names
}

/// The merge of one component; `None` is a conflict. `sent` are versions of `mine` the server may have got before.
/// `changed` is set when something of `mine` went in.
fn merge_component(base: &Component, sent: &[&Component], mine: &Component, theirs: &Component, changed: &mut bool) -> Option<Component> {
    let mut out = theirs.clone();
    let (b, m, t) = (parts_of(base), parts_of(mine), parts_of(theirs));
    let s: Vec<Parts> = sent.iter().map(|s| parts_of(s)).collect();
    let mut keys: Vec<Key> = Vec::new();
    let mut known: BTreeSet<&Key> = BTreeSet::new();
    for key in m.order.iter().chain(&b.order).chain(s.iter().flat_map(|s| &s.order)) {
        if known.insert(key) {
            keys.push(key.clone());
        }
    }
    for key in keys {
        let (here, there) = (m.said(&key), t.said(&key));
        let was = start_of(&b.said(&key), s.iter().map(|s| s.said(&key)), &there);
        let take = choose(&was, &here, &there).or_else(|| {
            // The server's word on an attendee (accepted, declined) stands; a person taken off the list
            // here is off it.
            (key.0 == "ATTENDEE").then_some(if here.is_empty() { Take::Mine } else { Take::Theirs })
        }).or_else(|| {
            // Where the alarm was seen last is no change of a person.
            (key.0 == "ACKNOWLEDGED").then_some(Take::Theirs)
        })?;
        if take == Take::Mine {
            let at = take_out(&mut out, &key);
            if let Some(items) = m.items.get(&key) {
                put_in(&mut out, items, at);
            }
            *changed = true;
            if mine.name == "VALARM" && key.0 == "TRIGGER" {
                // seen elsewhere, at the old time
                out.remove("ACKNOWLEDGED");
            }
        }
    }
    if mine.name == "VCALENDAR" && said(mine) != said(theirs) && series_clash(base, sent, mine, theirs) {
        return None;
    }
    merge_inner(base, sent, mine, &mut out, changed)?;
    if *changed && number(mine, "SEQUENCE") > number(&out, "SEQUENCE") {
        out.set(ContentLine::new("SEQUENCE", &number(mine, "SEQUENCE").to_string()));
    }
    Some(out)
}

/// The merge of the components in a component; `out` is the server's, and becomes the merged one.
fn merge_inner(base: &Component, sent: &[&Component], mine: &Component, out: &mut Component, changed: &mut bool) -> Option<()> {
    let named = |side: &Component| -> BTreeMap<Key, Component> { names_in(base, side).into_iter().zip(side.components().cloned()).collect() };
    let there = names_in(base, out);
    let (b, m, t) = (named(base), named(mine), named(out));
    let s: Vec<BTreeMap<Key, Component>> = sent.iter().map(|s| named(s)).collect();
    let ids: BTreeSet<&Key> = b.keys().chain(m.keys()).chain(s.iter().flat_map(|s| s.keys())).collect();
    // what the server's components become (`None`: out), and what is new
    let mut result: BTreeMap<Key, Option<Component>> = BTreeMap::new();
    let mut new: Vec<Component> = Vec::new();
    for id in ids {
        // An alarm that was seen is the same alarm.
        let word = |of: &BTreeMap<Key, Component>| {
            of.get(id).map(|c| if c.name == "VALARM" { said(&without(c, "ACKNOWLEDGED")) } else { said(c) })
        };
        let theirs = word(&t);
        let was = start_of(&word(&b), s.iter().map(word), &theirs);
        let both = m.contains_key(id) && t.contains_key(id);
        // A change of this device that was sent may be in there beside somebody else's: what it is, the single
        // properties say. So is it with an alarm that was seen there and changed here.
        let was_sent = s.iter().any(|s| word(s) != word(&b));
        let look_inside = both && word(&m) != theirs && (was_sent || id.0 == "VALARM");
        match choose(&was, &word(&m), &theirs).filter(|_| !look_inside) {
            Some(Take::Theirs) => {}
            Some(Take::Mine) => {
                *changed = true;
                match (m.get(id), t.contains_key(id)) {
                    (Some(mine), false) => new.push(mine.clone()),
                    (mine, _) => {
                        result.insert(id.clone(), mine.cloned());
                    }
                }
            }
            None if id.0 == "VTIMEZONE" => {}
            // An alarm makes no second event: of two different ones both stay, and a change wins over taking it off.
            None if id.0 == "VALARM" => {
                let sent: Vec<&Component> = s.iter().filter_map(|s| s.get(id)).collect();
                let empty = Component::new(&id.0);
                let mut own = false;
                let merged = m.get(id).zip(t.get(id)).and_then(|(mine, theirs)| merge_component(b.get(id).unwrap_or(&empty), &sent, mine, theirs, &mut own));
                match (merged, m.get(id)) {
                    (Some(merged), _) => {
                        *changed |= own;
                        result.insert(id.clone(), Some(merged));
                    }
                    (None, Some(mine)) => {
                        *changed = true;
                        new.push(mine.clone());
                    }
                    (None, None) => {}
                }
            }
            None => {
                let (Some(mine), Some(theirs)) = (m.get(id), t.get(id)) else {
                    return None; // changed on one side, taken out on the other
                };
                let empty = Component::new(&id.0);
                let sent: Vec<&Component> = s.iter().filter_map(|s| s.get(id)).collect();
                let merged = merge_component(b.get(id).unwrap_or(&empty), &sent, mine, theirs, changed)?;
                result.insert(id.clone(), Some(merged));
            }
        }
    }
    let mut names = there.into_iter();
    let nodes = std::mem::take(&mut out.nodes);
    for node in nodes {
        match node {
            Node::Component(c) => match names.next().and_then(|id| result.remove(&id)) {
                Some(Some(new)) => out.nodes.push(Node::Component(new)),
                Some(None) => {}
                None => out.nodes.push(Node::Component(c)),
            },
            other => out.nodes.push(other),
        }
    }
    out.nodes.extend(new.into_iter().map(Node::Component));
    Some(())
}

/// Puts `mine` and `theirs`, both made from `base`, together: [`merge_sent`] when nothing waits for an answer.
#[must_use]
pub fn merge(base: Option<&str>, mine: &str, theirs: &str) -> Merged {
    merge_sent(base, &[], mine, theirs)
}

/// Puts `mine` and `theirs`, both made from `base`, together; without a base (both sides made an entry
/// with one name) what differs is a conflict. A text that cannot be read is a conflict: nothing is
/// guessed.
///
/// `sent` are the versions this device sent without getting an answer. Where the server says what one of them
/// says, that is the version both started from.
#[must_use]
pub fn merge_sent(base: Option<&str>, sent: &[String], mine: &str, theirs: &str) -> Merged {
    if same(mine, theirs) {
        return Merged::Theirs;
    }
    let (Ok(mine), Ok(mut theirs)) = (Doc::parse(mine), Doc::parse(theirs)) else {
        return Merged::Conflict;
    };
    let root = if mine.root("VCARD").is_some() { "VCARD" } else { "VCALENDAR" };
    let base = match base.map(Doc::parse) {
        Some(Ok(doc)) => doc.root(root).cloned(),
        Some(Err(_)) => return Merged::Conflict,
        None => None,
    };
    let base = base.unwrap_or_else(|| Component::new(root));
    let (Some(mine), Some(there)) = (mine.root(root), theirs.root(root)) else {
        return Merged::Conflict;
    };
    let sent: Vec<Component> = sent.iter().filter_map(|s| Doc::parse(s).ok()?.root(root).cloned()).collect();
    let sent: Vec<&Component> = sent.iter().collect();
    let mut changed = false;
    let Some(merged) = merge_component(&base, &sent, mine, there, &mut changed) else {
        return Merged::Conflict;
    };
    if !changed || said(&merged) == said(there) {
        return Merged::Theirs;
    }
    if let Some(there) = theirs.root_mut(root) {
        *there = merged;
    }
    Merged::Both(theirs.to_text())
}

#[cfg(test)]
#[path = "merge_test.rs"]
mod merge_test;
