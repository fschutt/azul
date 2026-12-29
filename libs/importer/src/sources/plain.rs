//! The formats every service shares: contacts as `.vcf`, calendars and to-dos as `.ics`, notes as `.md`.

use std::collections::{BTreeMap, HashMap};

use azcal_core::{
    ics::{self, ImportNote},
    limits::Limit,
};
use azul_appkit::job::Stop;
use azul_pim::{
    content_line::{parse_line, unescape_text, unfold, ContentLine},
    vtodo,
};
use chrono::Local;

use super::Reader;
use crate::{
    clean::{self, base, extension, folder, notebook_name, split_ext},
    limits::{MAX_CALENDAR_DEPTH, MAX_TEXT_BYTES},
    model::{ContactItem, EventItem, NoteItem, Service, TaskItem, Why},
};

/// Which service a shared format came from: a Takeout says so in its first folder.
fn service_of(path: &str) -> Service {
    if path.starts_with("Takeout/") {
        Service::Google
    } else {
        Service::Plain
    }
}

pub(super) fn contacts_and_calendars(r: &mut Reader<'_>) -> Result<(), Stop> {
    for index in r.free() {
        r.token.check()?;
        let path = r.entry(index).path.clone();
        match extension(&path).as_str() {
            "vcf" => r.reading(index, |r| contacts(r, index, &path))?,
            "ics" => r.reading(index, |r| calendar(r, index, &path))?,
            _ => {}
        }
    }
    Ok(())
}

fn contacts(r: &mut Reader<'_>, index: usize, path: &str) -> Result<(), Stop> {
    // Google writes one file per group and one with everybody: the plan sees the same person twice and takes one
    let Some(text) = r.text(index, MAX_TEXT_BYTES) else { return Ok(()) };
    r.take(index);
    let (cards, problems) = azcontacts_core::contact::parse_vcf(&text);
    if cards.is_empty() {
        r.leave(path, Why::Unreadable(String::from("BEGIN:VCARD")));
        return Ok(());
    }
    r.leave_many(path, Why::Unreadable(problems.first().map(ToString::to_string).unwrap_or_default()), problems.len());
    let service = service_of(path);
    for contact in cards {
        r.found.contacts.push(ContactItem { service, contact });
    }
    Ok(())
}

/// What an event or a to-do says that its app has no field for: it goes into the notes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Extra {
    /// `VEVENT` or `VTODO`.
    kind: String,
    uid: String,
    /// Not empty for one moved occurrence of a series: the day of it.
    moved: String,
    title: String,
    /// The field's name and its text, in the file's order.
    lines: Vec<(&'static str, String)>,
    /// Alarms after the first one.
    alarms: usize,
    /// Files that stand in the calendar file itself.
    inline: usize,
    /// A to-do with a day it is due: the day it begins is another one then, and nobody reads it.
    due: bool,
    /// The names of the fields nobody reads.
    unread: std::collections::BTreeSet<String>,
}

/// The fields that become a line of the notes.
const NOTED: [&str; 14] = [
    "URL", "ORGANIZER", "CATEGORIES", "ATTACH", "RDATE", "COMMENT", "CONTACT", "RESOURCES", "GEO", "ATTENDEE", "EXRULE",
    // the links to join a meeting
    "CONFERENCE", "X-GOOGLE-CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL",
];

/// Whether the reader of events or to-dos takes this field, or it says nothing: the file's own bookkeeping, or what holds without it too.
fn is_read(kind: &str, line: &ContentLine) -> bool {
    let value = line.value.trim();
    match line.name.as_str() {
        "DTSTAMP" | "SEQUENCE" | "CREATED" | "LAST-MODIFIED" | "RRULE" | "DESCRIPTION" => true,
        "DTSTART" | "DTEND" | "DURATION" | "EXDATE" | "LOCATION" => kind == "VEVENT",
        "DUE" | "PRIORITY" | "CATEGORIES" | "COMPLETED" | "PERCENT-COMPLETE" => kind == "VTODO" || value == "0",
        "STATUS" => kind == "VTODO" || ["CONFIRMED", "CANCELLED"].iter().any(|v| value.eq_ignore_ascii_case(v)),
        "TRANSP" => value.eq_ignore_ascii_case("OPAQUE"),
        "CLASS" => value.eq_ignore_ascii_case("PUBLIC"),
        // AzCalendar's own
        name => name.starts_with("X-AZ") || value.is_empty(),
    }
}

fn noted(kind: &str, line: &ContentLine) -> Option<(&'static str, String)> {
    let name = NOTED.iter().find(|n| **n == line.name).copied();
    // a to-do has fewer fields than an event, and its categories are tags
    let name = name.or_else(|| match line.name.as_str() {
        "LOCATION" if kind == "VTODO" => Some("LOCATION"),
        "PERCENT-COMPLETE" if kind == "VTODO" => Some("PERCENT-COMPLETE"),
        _ => None,
    })?;
    let value = unescape_text(line.value.trim());
    let person = || {
        let address = azul_pim::mail_address::parse_mailbox(&line.value).address;
        let called = line.param_value("CN").unwrap_or_default().trim().to_string();
        (called, if azul_pim::mail_address::is_email(&address) { address } else { value.clone() })
    };
    let text = match name {
        "CATEGORIES" if kind == "VTODO" => return None,
        "ATTENDEE" => {
            // the event keeps the addresses; somebody without one, or with a name, would be lost
            let (called, address) = person();
            if kind == "VEVENT" && called.is_empty() && azul_pim::mail_address::is_email(&address) {
                return None;
            }
            format!("{called} {address}").trim().to_string()
        }
        "ORGANIZER" => {
            let (called, address) = person();
            format!("{called} {address}").trim().to_string()
        }
        "RDATE" => value.split(',').map(readable_date).collect::<Vec<_>>().join(", "),
        _ => value,
    };
    let text = clean::line(&text, 2_000);
    (!text.is_empty()).then_some((name, text))
}

/// `20270114T170000Z` as `2027-01-14 17:00 UTC`.
fn readable_date(text: &str) -> String {
    let day = text.get(..8).filter(|d| d.bytes().all(|b| b.is_ascii_digit())).map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..8]));
    let time = text.get(9..13).filter(|t| t.bytes().all(|b| b.is_ascii_digit())).map(|t| format!(" {}:{}", &t[..2], &t[2..4])).unwrap_or_default();
    let utc = if text.ends_with('Z') { " UTC" } else { "" };
    day.map_or_else(|| text.to_string(), |d| format!("{d}{time}{utc}"))
}

/// The extras of every event and to-do of a file, in its order, and how deep the file nests.
fn extras(lines: &[String]) -> (Vec<Extra>, usize) {
    let mut out: Vec<Extra> = Vec::new();
    let mut open: Option<(Extra, usize, usize)> = None; // what is read, its depth, its alarms so far
    let (mut depth, mut deepest) = (0usize, 0usize);
    for raw in lines {
        let Ok(line) = parse_line(raw) else { continue };
        let value = line.value.trim().to_ascii_uppercase();
        match line.name.as_str() {
            "BEGIN" => {
                depth += 1;
                deepest = deepest.max(depth);
                match &mut open {
                    None if value == "VEVENT" || value == "VTODO" => open = Some((Extra { kind: value, ..Extra::default() }, depth, 0)),
                    Some((_, _, alarms)) if value == "VALARM" => *alarms += 1,
                    _ => {}
                }
            }
            "END" => {
                if let Some((mut extra, _, alarms)) = open.take_if(|(_, at, _)| *at == depth) {
                    if !extra.due {
                        extra.unread.remove("DTSTART");
                    }
                    // an event keeps one alarm; a to-do's reminders are not read at all
                    extra.alarms = if extra.kind == "VEVENT" { alarms.saturating_sub(1) } else { alarms };
                    out.push(extra);
                }
                depth = depth.saturating_sub(1);
            }
            name => {
                let Some((extra, at, _)) = &mut open else { continue };
                if depth != *at {
                    continue;
                }
                extra.due |= name == "DUE";
                match name {
                    "UID" => extra.uid = unescape_text(line.value.trim()),
                    "SUMMARY" => extra.title = clean::line(&unescape_text(&line.value), 200),
                    "RECURRENCE-ID" => extra.moved = line.value.chars().take(8).collect(),
                    "ATTACH" if line.param_value("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("BINARY")) => extra.inline += 1,
                    _ => {
                        if let Some(noted) = noted(&extra.kind, &line) {
                            if extra.lines.len() < 500 {
                                extra.lines.push(noted);
                            }
                        } else if !is_read(&extra.kind, &line) && !NOTED.contains(&line.name.as_str()) && extra.unread.len() < 100 {
                            extra.unread.insert(clean::line(&line.name, 60));
                        }
                    }
                }
            }
        }
    }
    (out, deepest)
}

/// Adds the extras to the notes of what they belong to.
fn add_extras(notes: &mut String, extra: &Extra, names: &mut BTreeMap<&'static str, usize>) {
    for (name, text) in &extra.lines {
        // the link of a meeting stands in many files a second time in the text
        if notes.contains(text.as_str()) {
            continue;
        }
        *names.entry(name).or_insert(0) += 1;
        super::google::add_line(notes, &format!("{name}: {text}"));
    }
}

/// What became of an event that has more of `limit` than an event may have.
fn over(limit: Limit) -> Why {
    match limit {
        Limit::Days => Why::TooLong,
        Limit::Repeat => Why::FirstDateOnly,
        Limit::Title | Limit::Location | Limit::Notes => Why::TextCut,
        Limit::Guests => Why::GuestsLeft,
        Limit::Reminder => Why::NoReminder,
    }
}

fn calendar(r: &mut Reader<'_>, index: usize, path: &str) -> Result<(), Stop> {
    let Some(text) = r.text(index, MAX_TEXT_BYTES) else { return Ok(()) };
    r.take(index);
    let service = service_of(path);
    let stem = split_ext(base(path)).0.to_string();
    let lines = unfold(&text);
    let (extras, deepest) = extras(&lines);
    if deepest > MAX_CALENDAR_DEPTH {
        r.leave(path, Why::Suspicious);
        return Ok(());
    }
    drop(lines);
    r.token.check()?;
    let parsed = match ics::parse(&text, &Local) {
        Ok(parsed) => parsed,
        Err(e) => {
            r.leave(path, Why::Unreadable(e));
            return Ok(());
        }
    };
    let name = match parsed.name.clone().filter(|n| !n.trim().is_empty()) {
        Some(name) => r.name(&name, 200),
        None => stem,
    };
    for note in &parsed.notes {
        match note {
            ImportNote::ZoneWithoutRules(zone) => r.leave(&format!("{name}: {zone}"), Why::ZoneUnknown),
            ImportNote::NoStart(title) => r.leave(&format!("{name}: {title}"), Why::Empty),
            ImportNote::PastMidnight(title) => r.leave(&format!("{name}: {title}"), Why::PastMidnight),
            ImportNote::FirstDateOnly { title, why } => r.leave(&format!("{name}: {title} ({why})"), Why::FirstDateOnly),
            ImportNote::Cancelled(title) => r.leave(&format!("{name}: {title}"), Why::Trashed),
            ImportNote::OverLimit { title, limit } => r.leave(&format!("{name}: {title}"), over(*limit)),
            // the to-dos of the file are read below, its journal entries are counted there
            ImportNote::NotEvents(_) => {}
        }
    }
    // an event by its UID, a moved occurrence by its UID and day, as the calendar's reader names it
    let mut by_uid: HashMap<String, &Extra> = HashMap::new();
    let mut names: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut alarms, mut inline, mut unknown) = (0, 0, 0);
    for extra in extras.iter().filter(|e| e.kind == "VEVENT") {
        alarms += extra.alarms;
        inline += extra.inline;
        if extra.uid.is_empty() {
            // nothing ties it to its event
            unknown += usize::from(!extra.lines.is_empty());
        } else {
            let key = if extra.moved.is_empty() { extra.uid.clone() } else { format!("{}#{}", extra.uid, extra.moved) };
            by_uid.entry(key).or_insert(extra);
        }
    }
    let mut ticker = r.token.ticker(1024);
    for mut event in parsed.events {
        ticker.tick()?;
        if let Some(extra) = by_uid.remove(&event.uid) {
            add_extras(&mut event.notes, extra, &mut names);
        }
        r.found.events.push(EventItem { service, calendar: name.clone(), event });
    }
    // what is left had no event: a cancelled one, or a moved day that is another day in this zone
    unknown += by_uid.values().filter(|e| !e.lines.is_empty()).count();
    r.leave_many(&name, Why::OtherReminders, alarms);
    r.leave_many(&format!("{name}: ATTACH"), Why::NotInExport, inline);
    r.leave_many(&name, Why::FieldsLeft(NOTED.join(", ")), unknown);
    let mut unread: BTreeMap<String, usize> = BTreeMap::new();
    for field in extras.iter().flat_map(|e| &e.unread) {
        *unread.entry(field.clone()).or_insert(0) += 1;
    }
    super::leave_fields(r, &name, &unread);
    todos(r, &text, service, &name, &extras, &mut names)?;
    if let Some(most) = names.values().max().copied() {
        r.leave_many(&name, Why::InNotes(names.keys().copied().collect::<Vec<_>>().join(", ")), most);
    }
    Ok(())
}

/// The to-dos of a calendar file (Apple Reminders, Nextcloud, Outlook).
fn todos(r: &mut Reader<'_>, text: &str, service: Service, name: &str, extras: &[Extra], names: &mut BTreeMap<&'static str, usize>) -> Result<(), Stop> {
    let begins = |what: &str| text.lines().filter(|l| l.trim().eq_ignore_ascii_case(what)).count();
    r.leave_many(&format!("{name}: VJOURNAL"), Why::Unreadable(String::from("VJOURNAL")), begins("BEGIN:VJOURNAL"));
    if begins("BEGIN:VTODO") == 0 {
        return Ok(());
    }
    // the reader mints ids in the file's order; the UIDs of the file are read beside it, so that a second import finds the same tasks
    let own: Vec<&Extra> = extras.iter().filter(|e| e.kind == "VTODO").collect();
    let mut n = 0usize;
    let mut next = || {
        n += 1;
        format!("{}", n - 1)
    };
    let read = vtodo::read(text, "", r.now, &mut next, &clean::utc_to_local);
    r.leave_many(name, Why::Unreadable(read.problems.first().cloned().unwrap_or_default()), read.problems.len());
    r.leave_many(name, Why::OtherReminders, own.iter().map(|e| e.alarms).sum());
    r.leave_many(&format!("{name}: ATTACH"), Why::NotInExport, own.iter().map(|e| e.inline).sum());
    // a to-do without a title is left out by the reader: the others are found by their title, in order
    let same = read.tasks.len() == own.len();
    let mut by_title: HashMap<&str, std::collections::VecDeque<&Extra>> = HashMap::new();
    for extra in &own {
        by_title.entry(extra.title.as_str()).or_default().push_back(extra);
    }
    let mut ticker = r.token.ticker(1024);
    for (n, mut task) in read.tasks.into_iter().enumerate() {
        ticker.tick()?;
        let extra = if same { own.get(n).copied() } else { by_title.get_mut(clean::line(&task.title, 200).as_str()).and_then(std::collections::VecDeque::pop_front) };
        if let Some(extra) = extra {
            add_extras(&mut task.notes, extra, names);
        }
        let source_id = extra
            .filter(|e| !e.uid.is_empty())
            .map(|e| if e.moved.is_empty() { e.uid.clone() } else { format!("{}#{}", e.uid, e.moved) })
            .unwrap_or_else(|| format!("{name}/{}/{}", task.title, task.due.map(|d| d.to_string()).unwrap_or_default()));
        r.found.tasks.push(TaskItem { service, source_id, list_id: name.to_string(), list_name: name.to_string(), group: String::new(), task, assets: Vec::new() });
    }
    Ok(())
}

/// Markdown files that belong to no service (Obsidian, an older AzNotes): pages, in the folders they are in, with the pictures they show.
/// Inside a Takeout they are files of the Drive.
pub(super) fn markdown(r: &mut Reader<'_>) -> Result<(), Stop> {
    let paths: HashMap<String, usize> = r.bundle.entries().iter().enumerate().map(|(i, e)| (e.path.clone(), i)).collect();
    let mut links = 0;
    for index in r.free() {
        r.token.check()?;
        let entry = r.entry(index).clone();
        if !matches!(extension(&entry.path).as_str(), "md" | "markdown") || entry.path.starts_with("Takeout/") {
            continue;
        }
        let Some(text) = r.text(index, crate::limits::MAX_NOTE_BYTES as u64) else { continue };
        r.take(index);
        let title = split_ext(base(&entry.path)).0.to_string();
        let folders: Vec<String> = folder(&entry.path).split('/').filter(|f| !f.is_empty()).take(6).map(notebook_name).collect();
        let (front, body) = front_matter(&text);
        let mut assets = Vec::new();
        let (body, pages) = super::notion::linked(r, &paths, folder(&entry.path), body, &mut assets);
        links += pages;
        r.note(NoteItem {
            service: Service::Plain,
            source_id: entry.path.clone(),
            notebook: folders.join("/"),
            markdown: super::icloud::without_title(body.trim().to_string(), &title),
            title: clean::line(&title, 300),
            created: entry.modified,
            modified: entry.modified,
            exported: None,
            doubt: 0,
            tags: Vec::new(),
            pinned: false,
            front,
            assets,
        });
    }
    r.leave_many(".md", Why::LinksKept, links);
    Ok(())
}

/// The lines of a page's front matter and its body. Only a block that looks like one is taken for it: at most 200 lines, each a `key: value`,
/// a line that belongs to the one before (indented, a list item), a comment or empty. Everything else between two rules is text. A date in
/// another form than AzNotes writes keeps its line under another name, so that it is not read as "no date".
fn front_matter(text: &str) -> (Vec<String>, &str) {
    let none = (Vec::new(), text);
    let Some(rest) = text.strip_prefix("---\n") else { return none };
    let Some(end) = rest.find("\n---\n").or_else(|| rest.strip_suffix("\n---").map(str::len)) else { return none };
    let block: Vec<&str> = rest[..end].lines().collect();
    let key = |line: &str| {
        line.split_once(':').is_some_and(|(key, value)| {
            !key.is_empty() && key.len() <= 60 && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ')) && (value.is_empty() || value.starts_with(' '))
        })
    };
    let part = |line: &str| line.trim().is_empty() || line.starts_with([' ', '\t', '#']) || line.starts_with("- ");
    if block.len() > 200 || !block.first().is_some_and(|l| key(l)) || !block.iter().all(|l| key(l) || part(l)) {
        return none;
    }
    let lines = block
        .into_iter()
        .map(|line| {
            let date = ["created:", "modified:", "updated:"].iter().any(|k| line.starts_with(k));
            let known = line.split_once(':').and_then(|(_, v)| azul_storage::time::parse_iso8601(v.trim().trim_matches(['"', '\'']))).is_some();
            if date && !known {
                format!("source-{line}")
            } else {
                line.to_string()
            }
        })
        .collect();
    (lines, rest.get(end + 5..).unwrap_or_default())
}
