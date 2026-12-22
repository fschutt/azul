//! A chat WhatsApp exported ("Export chat"): `_chat.txt` in a zip (iPhone) or `WhatsApp Chat with <name>.txt` (Android), with or without the media.
//!
//! The dates are written as the phone's language writes them, so the order of day and month has to be found: a number over 12 decides, else
//! the order in which the messages go forward in time, else the separator. A file in which nothing decides is named.

use azul_appkit::job::Stop;
use chrono::{NaiveDate, NaiveDateTime};

use super::{chat::{self, Message}, file_item, Reader};
use crate::{
    clean::{base, folder, split_ext},
    limits::MAX_TEXT_BYTES,
    model::{Service, Why},
};

/// The chat's name in an export's file name (without `.zip` or `.txt`), or `None` for another file.
#[must_use]
pub fn chat_name(name: &str) -> Option<String> {
    let (stem, ext) = split_ext(name);
    if !matches!(ext.to_ascii_lowercase().as_str(), "txt" | "zip" | "") {
        return None;
    }
    ["WhatsApp Chat with ", "WhatsApp Chat mit ", "WhatsApp Chat - ", "WhatsApp-Chat mit ", "WhatsApp-chat met ", "Chat de WhatsApp con ", "Chat WhatsApp con ", "Discussion WhatsApp avec ", "Conversa do WhatsApp com "]
        .iter()
        .find_map(|head| stem.strip_prefix(head))
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .map(str::to_string)
}

/// The numbers of a date as written, and its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    date: (u32, u32, u32),
    separator: char,
    time: (u32, u32, u32),
    twelve: bool,
}

/// Which number of a date is the day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    DayFirst,
    MonthFirst,
}

impl Stamp {
    fn at(self, order: Order) -> Option<NaiveDateTime> {
        let (a, b, c) = self.date;
        let (year, month, day) = if a > 999 {
            (a, b, c)
        } else {
            let year = if c < 100 { 2000 + c } else { c };
            match order {
                Order::DayFirst => (year, b, a),
                Order::MonthFirst => (year, a, b),
            }
        };
        NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)?.and_hms_opt(self.time.0, self.time.1, self.time.2)
    }
}

/// `31.12.23, 23:59:59` or `12/31/23, 11:59 PM`.
fn stamp(text: &str) -> Option<Stamp> {
    let text = text.replace(['\u{202f}', '\u{a0}'], " ");
    let (date, time) = text.split_once(", ").or_else(|| text.split_once(' '))?;
    let separator = date.chars().find(|c| !c.is_ascii_digit())?;
    if !matches!(separator, '.' | '/' | '-') {
        return None;
    }
    let numbers: Vec<u32> = date.split(separator).map(|n| if (1..=4).contains(&n.len()) { n.parse().ok() } else { None }).collect::<Option<_>>()?;
    let &[a, b, c] = numbers.as_slice() else { return None };
    let lower = time.trim().to_lowercase().replace(['.', ' '], "");
    let (clock, half) = match (lower.strip_suffix("am"), lower.strip_suffix("pm")) {
        (Some(clock), _) => (clock.to_string(), Some(false)),
        (_, Some(clock)) => (clock.to_string(), Some(true)),
        _ => (lower.clone(), None),
    };
    let parts: Vec<u32> = clock.split(':').map(|n| if (1..=2).contains(&n.len()) { n.parse().ok() } else { None }).collect::<Option<_>>()?;
    let (mut hour, minute, second) = match parts.as_slice() {
        [h, m] => (*h, *m, 0),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    if let Some(pm) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    (hour < 24 && minute < 60 && second < 60).then_some(Stamp { date: (a, b, c), separator, time: (hour, minute, second), twelve: half.is_some() })
}

/// The start of a message in `line`: its stamp and the rest.
fn message_start(line: &str) -> Option<(Stamp, &str)> {
    let line = line.trim_start_matches(['\u{200e}', '\u{200f}', '\u{202a}', '\u{feff}']);
    if let Some(rest) = line.strip_prefix('[') {
        let end = rest.find("] ").filter(|end| *end <= 40)?;
        return Some((stamp(&rest[..end])?, &rest[end + 2..]));
    }
    let end = line.find(" - ").filter(|end| *end <= 40)?;
    Some((stamp(&line[..end])?, &line[end + 3..]))
}

/// The order of day and month in these stamps, and whether something in them decided it.
fn order_of(stamps: &[Stamp]) -> (Order, bool) {
    let short: Vec<Stamp> = stamps.iter().copied().filter(|s| s.date.0 <= 999).collect();
    if short.is_empty() {
        return (Order::DayFirst, true); // the year is first: nothing to find
    }
    if short.iter().any(|s| s.date.0 > 12) {
        return (Order::DayFirst, true);
    }
    if short.iter().any(|s| s.date.1 > 12) {
        return (Order::MonthFirst, true);
    }
    // messages go forward in time: the order with fewer steps back is the right one
    let steps_back = |order: Order| short.windows(2).filter(|w| w[0].at(order) > w[1].at(order)).count();
    let (day, month) = (steps_back(Order::DayFirst), steps_back(Order::MonthFirst));
    if day != month {
        return (if day < month { Order::DayFirst } else { Order::MonthFirst }, true);
    }
    let same = short.iter().all(|s| s.date.0 == s.date.1);
    let first = short[0];
    let order = if first.separator == '/' && first.twelve { Order::MonthFirst } else { Order::DayFirst };
    // a dot is written by languages that put the day first
    (order, same || first.separator == '.')
}

/// The file a message names: `<attached: 00000012-PHOTO.jpg>`, `IMG-1.jpg (file attached)`, in any language: the name is looked up.
fn attached<'a>(text: &str, names: &'a std::collections::HashMap<String, usize>) -> Option<(&'a String, usize)> {
    let text = text.trim().trim_start_matches(['\u{200e}', '\u{200f}']);
    let name = if let Some(inner) = text.strip_prefix('<').and_then(|t| t.split_once('>')).map(|(inner, _)| inner) {
        inner.split_once(": ").map_or(inner, |(_, name)| name)
    } else {
        text.lines().next()?.split_once(" (").map(|(name, _)| name)?
    };
    names.get_key_value(name.trim()).map(|(name, at)| (name, *at))
}

pub(super) fn read(r: &mut Reader<'_>) -> Result<(), Stop> {
    for index in r.free() {
        let path = r.entry(index).path.clone();
        let input = r.entry(index).input;
        let name = if base(&path) == "_chat.txt" {
            // the iPhone's zip carries the name of the chat
            let outer = r.bundle.inputs.get(input).cloned().unwrap_or_default();
            [base(folder(&path)).to_string(), outer.clone()].iter().find_map(|n| chat_name(n)).unwrap_or_else(|| split_ext(&outer).0.to_string())
        } else if let Some(name) = chat_name(base(&path)).filter(|_| crate::clean::extension(&path) == "txt") {
            name
        } else {
            continue;
        };
        chat(r, index, &path, &name)?;
    }
    Ok(())
}

fn chat(r: &mut Reader<'_>, index: usize, path: &str, name: &str) -> Result<(), Stop> {
    let Some(text) = r.text(index, MAX_TEXT_BYTES) else { return Ok(()) };
    let mut raw: Vec<(Stamp, String)> = Vec::new();
    let mut before = 0;
    let mut ticker = r.token.ticker(4096);
    for line in text.lines() {
        ticker.tick()?;
        match message_start(line) {
            Some((stamp, rest)) => raw.push((stamp, rest.to_string())),
            None => match raw.last_mut() {
                Some((_, message)) => {
                    message.push('\n');
                    message.push_str(line);
                }
                None if line.trim().is_empty() => {}
                None => before += 1,
            },
        }
    }
    if raw.is_empty() {
        r.leave(path, Why::Unreadable(String::from("WhatsApp")));
        return Ok(()); // it stays a file
    }
    r.leave_many(path, Why::Unreadable(String::from("WhatsApp")), before);
    // the media lie beside the text
    let dir = folder(path).to_string();
    let input = r.entry(index).input;
    let beside: std::collections::HashMap<String, usize> = r
        .free()
        .into_iter()
        .filter(|i| *i != index && folder(&r.entry(*i).path) == dir && r.entry(*i).input == input)
        .map(|i| (base(&r.entry(i).path).to_string(), i))
        .collect();
    let stamps: Vec<Stamp> = raw.iter().map(|(s, _)| *s).collect();
    let (order, sure) = order_of(&stamps);
    if !sure {
        r.leave(name, Why::DateOrder);
    }
    let mut messages: Vec<Message> = Vec::new();
    let mut undated = 0;
    let mut used: Vec<usize> = Vec::new();
    for (stamp, message) in raw {
        let Some(at) = stamp.at(order) else {
            // a date that is none in this order: the text goes to the message before it
            undated += 1;
            if let Some(last) = messages.last_mut() {
                last.text.push_str("\n\n");
                last.text.push_str(&chat::body(&message));
            }
            continue;
        };
        let (from, said) = match message.split_once(": ") {
            Some((from, said)) if !from.contains('\n') && from.chars().count() <= 100 => (from.trim_matches(['\u{200e}', '\u{200f}', '\u{202a}', '\u{202c}', ' ']).to_string(), said.to_string()),
            _ => match message.strip_suffix(':') {
                Some(from) if !from.contains(' ') => (from.to_string(), String::new()),
                _ => (String::new(), message),
            },
        };
        if let Some((_, at)) = attached(&said, &beside) {
            used.push(at);
        }
        messages.push(Message { at, from, text: chat::body(&said) });
    }
    r.leave_many(name, Why::DateAsText, undated);
    chat::pages(r, Service::WhatsApp, name, name, &messages);
    // the text and its media stay together as files, the ones no message names too
    let mut files: Vec<usize> = beside.into_values().filter(|i| !r.is_taken(*i)).collect();
    files.sort_unstable();
    for at in std::iter::once(index).chain(files) {
        let mut item = file_item(r, at, Service::WhatsApp, vec![name.to_string()], false);
        if at == index && item.name == "_chat.txt" {
            item.name = format!("{name}.txt");
        }
        r.found.files.push(item);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../whatsapp_test.rs"]
mod whatsapp_test;
