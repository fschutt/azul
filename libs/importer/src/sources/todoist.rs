//! Todoist: a project exported as a template (`Work.csv`) or a backup (a zip with `Work [2203306141].csv` per project).
//!
//! The columns are found by their names: which ones there are and their order changed over the years. A date is written as the person typed
//! it ("every monday at 9:00", "jeden Tag"): what is understood becomes the due date and the repeat, everything else stays as text in the
//! notes and is named.

use std::collections::HashMap;

use azul_appkit::job::Stop;
use azul_pim::{
    repeat::{Repeat, Unit},
    task::{Priority, Subtask, Task},
};
use chrono::{Datelike, NaiveDate, NaiveTime, Weekday};

use super::{google::add_line, Reader};
use crate::{
    clean::{self, base, split_ext},
    limits::MAX_TEXT_BYTES,
    model::{Service, TaskItem, Why},
};

/// The project of a backup's file (`Work [2203306141].csv`), or `None` for another file.
#[must_use]
pub fn project_of(name: &str) -> Option<(String, String)> {
    let stem = name.strip_suffix(".csv")?;
    let (project, id) = stem.strip_suffix(']')?.rsplit_once(" [")?;
    let is_id = (6..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()) && id.bytes().any(|b| b.is_ascii_digit());
    (is_id && !project.trim().is_empty()).then(|| (project.trim().to_string(), id.to_string()))
}

pub(super) fn read(r: &mut Reader<'_>) -> Result<(), Stop> {
    let mut any = false;
    for index in r.free() {
        r.token.check()?;
        let path = r.entry(index).path.clone();
        if clean::extension(&path) != "csv" {
            continue;
        }
        // the header tells a Todoist file from every other table
        let start = String::from_utf8_lossy(&r.bundle.peek(index, 400)).to_uppercase();
        let header = start.trim_start_matches('\u{feff}').lines().next().unwrap_or_default().to_string();
        if !(header.starts_with("TYPE") && ["CONTENT", "PRIORITY", "INDENT"].iter().all(|c| header.contains(c))) {
            continue;
        }
        let Some(text) = r.text(index, MAX_TEXT_BYTES) else { continue };
        r.take(index);
        let (name, id) = project_of(base(&path)).unwrap_or_else(|| {
            let stem = split_ext(base(&path)).0.to_string();
            (stem.clone(), stem)
        });
        match azul_appkit::csv::read_table(&text) {
            Ok(table) => {
                r.reading(index, |r| project(r, &name, &id, &table))?;
                any = true;
            }
            Err(e) => r.leave(&path, Why::Unreadable(e)),
        }
    }
    if any {
        r.leave("Todoist", Why::ServiceLeavesOut("azimport-why-todoist-completed"));
    }
    Ok(())
}

/// A row that is a task, waiting for the rows under it.
struct Open {
    item: TaskItem,
    indent: u32,
}

fn project(r: &mut Reader<'_>, name: &str, id: &str, table: &azul_appkit::csv::Table) -> Result<(), Stop> {
    let column = |wanted: &str| table.headers.iter().position(|h| h.trim().trim_start_matches('\u{feff}').eq_ignore_ascii_case(wanted));
    let columns: Vec<Option<usize>> =
        ["TYPE", "CONTENT", "DESCRIPTION", "PRIORITY", "INDENT", "RESPONSIBLE", "DATE", "DEADLINE", "DURATION", "DURATION_UNIT"].iter().map(|c| column(c)).collect();
    let cell = |row: &Vec<String>, n: usize| columns.get(n).copied().flatten().and_then(|c| row.get(c)).cloned().unwrap_or_default();
    let today = r.now.date();
    // a section is a list of its own in the project's group; tasks before the first section are in the project's list
    let mut section: Option<(String, usize)> = None;
    let mut sections = 0;
    let mut open: Vec<Open> = Vec::new();
    let mut done: Vec<TaskItem> = Vec::new();
    let mut files = 0;
    let mut texts = 0;
    let has_sections = table.rows.iter().any(|row| cell(row, 0).trim().eq_ignore_ascii_case("section"));
    // how many tasks of one title there were: the file has no ids
    let mut titles: HashMap<String, usize> = HashMap::new();
    let mut ticker = r.token.ticker(256);
    for (n, row) in table.rows.iter().enumerate() {
        ticker.tick()?;
        let content = clean::text(&cell(row, 1));
        match cell(row, 0).trim().to_ascii_lowercase().as_str() {
            "section" => {
                done.extend(open.drain(..).map(|o| o.item));
                sections += 1;
                section = Some((r.name(&content, 500), sections));
                if !table.rows.get(n + 1).is_some_and(|next| matches!(cell(next, 0).trim().to_ascii_lowercase().as_str(), "task" | "note") || cell(next, 0).trim().is_empty()) {
                    r.leave(&format!("{name}: {}", clean::line(&content, 500)), Why::EmptyList);
                }
            }
            "note" => {
                let (said, links) = comment(&content);
                files += links;
                if let Some(task) = open.last_mut().map(|o| &mut o.item.task).or_else(|| done.last_mut().map(|t| &mut t.task)) {
                    add_line(&mut task.notes, &said);
                } else if !said.trim().is_empty() {
                    // a comment on the project itself
                    let mut task = Task::new(String::new(), String::new(), clean::line(&said, 300), r.now);
                    task.notes = said;
                    done.push(item(id, name, section.as_ref(), has_sections, &format!("note/{n}"), task));
                }
            }
            "task" => {
                let indent = cell(row, 4).trim().parse::<u32>().unwrap_or(1).max(1);
                while open.last().is_some_and(|o| o.indent >= indent) {
                    if let Some(o) = open.pop() {
                        done.push(o.item);
                    }
                }
                let (short, full) = clean::title(&content, 2_000);
                let (title, labels) = labels(&short);
                let mut task = Task::new(String::new(), String::new(), title, r.now);
                task.order = i64::try_from(n).unwrap_or(0) * 1024;
                for label in labels {
                    task.add_tag(&label);
                }
                task.notes = full.unwrap_or_default();
                add_line(&mut task.notes, &clean::text(&cell(row, 2)));
                // in the file 1 is the highest
                task.priority = match cell(row, 3).trim() {
                    "1" => Priority::High,
                    "2" => Priority::Medium,
                    "3" => Priority::Low,
                    _ => Priority::None,
                };
                let date = cell(row, 6);
                if !date.trim().is_empty() {
                    match when(&date, today) {
                        Some(w) => {
                            task.due = Some(w.due);
                            task.due_time = w.time;
                            task.repeat = w.repeat.map(|rule| rule.anchored(w.due));
                        }
                        None => {
                            texts += 1;
                            add_line(&mut task.notes, date.trim());
                        }
                    }
                }
                for (label, n) in [("DEADLINE", 7), ("RESPONSIBLE", 5)] {
                    let value = cell(row, n);
                    if !value.trim().is_empty() {
                        add_line(&mut task.notes, &format!("{}: {}", label.to_lowercase(), clean::line(&value, 300)));
                    }
                }
                let duration = cell(row, 8);
                if !matches!(duration.trim(), "" | "None") {
                    add_line(&mut task.notes, &format!("{} {}", duration.trim(), cell(row, 9).trim()));
                }
                // a sub-task with nothing but a title is a step of its parent
                let plain = task.notes.is_empty() && task.due.is_none() && task.tags.is_empty() && task.priority == Priority::None;
                let has_children = table.rows.get(n + 1).is_some_and(|next| cell(next, 0).trim().eq_ignore_ascii_case("task") && cell(next, 4).trim().parse::<u32>().unwrap_or(1) > indent);
                let has_note = table.rows.get(n + 1).is_some_and(|next| cell(next, 0).trim().eq_ignore_ascii_case("note"));
                if indent > 1 && plain && !has_children && !has_note {
                    if let Some(parent) = open.last_mut() {
                        let steps = &mut parent.item.task.subtasks;
                        steps.push(Subtask { id: format!("s{}", steps.len() + 1), title: task.title, done: false });
                        continue;
                    }
                }
                if let Some(parent) = open.last() {
                    add_line(&mut task.notes, &format!("\u{2191} {}", parent.item.task.title));
                }
                // the file has no ids: the place among tasks of one name tells them apart
                let same = titles.entry(task.title.clone()).or_insert(0);
                let key = format!("{}/{same}", task.title);
                *same += 1;
                open.push(Open { item: item(id, name, section.as_ref(), has_sections, &key, task), indent });
            }
            "" if row.iter().all(|c| c.trim().is_empty()) => {}
            "meta" => {}
            other => r.leave(&format!("{name}: {other} {}", clean::line(&content, 200)), Why::Unreadable(String::from("TYPE"))),
        }
    }
    done.extend(open.into_iter().map(|o| o.item));
    r.leave_many(&format!("Todoist: {name}"), Why::NotInExport, files);
    r.leave_many(&format!("Todoist: {name}"), Why::DateAsText, texts);
    r.found.tasks.extend(done);
    Ok(())
}

fn item(id: &str, name: &str, section: Option<&(String, usize)>, grouped: bool, key: &str, task: Task) -> TaskItem {
    let (list_id, list_name) = match section {
        Some((section, n)) => (format!("{id}/{section}/{n}"), section.clone()),
        None => (id.to_string(), name.to_string()),
    };
    TaskItem {
        service: Service::Todoist,
        source_id: format!("{list_id}/{key}"),
        list_id,
        list_name,
        group: if grouped { name.to_string() } else { String::new() },
        task,
        assets: Vec::new(),
    }
}

/// A comment's text, and how many files it only links to (`[[file {"file_name": .., "file_url": ..}]]`).
fn comment(text: &str) -> (String, usize) {
    let mut out = String::new();
    let mut rest = text;
    let mut links = 0;
    while let Some(at) = rest.find("[[file ") {
        out.push_str(&rest[..at]);
        let inner = &rest[at + 7..];
        let Some(end) = inner.find("]]") else { break };
        let file: serde_json::Value = serde_json::from_str(inner[..end].trim()).unwrap_or_default();
        let (name, url) = (super::str_of(&file, "file_name"), super::str_of(&file, "file_url"));
        if name.is_empty() && url.is_empty() {
            out.push_str(&rest[at..at + 7 + end + 2]);
        } else {
            links += 1;
            out.push_str(&format!("{name} {url}"));
        }
        rest = &inner[end + 2..];
    }
    out.push_str(rest);
    (out.trim().to_string(), links)
}

/// The title without its `@label`s, and those. A mail address is no label.
fn labels(content: &str) -> (String, Vec<String>) {
    let mut words = Vec::new();
    let mut labels = Vec::new();
    // "* " marks a task without a box: a heading
    for word in content.strip_prefix("* ").unwrap_or(content).split(' ') {
        match word.strip_prefix('@') {
            Some(label) if !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '.')) => labels.push(label.replace('_', " ")),
            _ => words.push(word),
        }
    }
    let title = words.join(" ").trim().to_string();
    if title.is_empty() {
        return (content.to_string(), Vec::new());
    }
    (title, labels)
}

/// A date as Todoist's writing says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct When {
    pub due: NaiveDate,
    pub time: Option<NaiveTime>,
    pub repeat: Option<Repeat>,
}

const MONTHS: [(&str, u32); 23] = [
    ("jan", 1), ("feb", 2), ("mar", 3), ("m\u{e4}r", 3), ("mrz", 3), ("apr", 4), ("may", 5), ("mai", 5), ("jun", 6), ("jul", 7), ("aug", 8), ("sep", 9), ("oct", 10),
    ("okt", 10), ("nov", 11), ("dec", 12), ("dez", 12), ("juni", 6), ("juli", 7), ("sept", 9), ("june", 6), ("july", 7), ("m\u{e4}rz", 3),
];

fn month(word: &str) -> Option<u32> {
    let word = word.trim_end_matches('.');
    let known = MONTHS.iter().find(|(m, _)| *m == word).map(|(_, n)| *n);
    known.or_else(|| {
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"]
            .iter()
            .position(|m| *m == word)
            .or_else(|| ["januar", "februar", "m\u{e4}rz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "dezember"].iter().position(|m| *m == word))
            .and_then(|n| u32::try_from(n + 1).ok())
    })
}

fn weekday(word: &str) -> Option<Weekday> {
    let word = word.trim_end_matches(['.', ',']);
    Some(match word {
        "mon" | "monday" | "mo" | "montag" => Weekday::Mon,
        "tue" | "tues" | "tuesday" | "di" | "dienstag" => Weekday::Tue,
        "wed" | "wednesday" | "mi" | "mittwoch" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" | "do" | "donnerstag" => Weekday::Thu,
        "fri" | "friday" | "fr" | "freitag" => Weekday::Fri,
        "sat" | "saturday" | "sa" | "samstag" | "sonnabend" => Weekday::Sat,
        "sun" | "sunday" | "so" | "sonntag" => Weekday::Sun,
        _ => return None,
    })
}

/// `9:00`, `09:30`, `9am`, `5:30pm`.
fn clock(word: &str) -> Option<NaiveTime> {
    let (digits, half) = match (word.strip_suffix("am"), word.strip_suffix("pm")) {
        (Some(d), _) => (d, Some(false)),
        (_, Some(d)) => (d, Some(true)),
        _ => (word, None),
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None if half.is_some() => (digits.parse::<u32>().ok()?, 0),
        _ => return None,
    };
    let hour = match half {
        Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None => hour,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

/// Reads a date text; `None` when any word of it is not understood: half a date is worse than its text.
#[must_use]
pub fn when(text: &str, today: NaiveDate) -> Option<When> {
    let lower = text.trim().to_lowercase();
    // 2026-12-19 or 2026-12-19T09:00[:00][Z]
    if let Some(date) = lower.get(..10).and_then(|d| d.parse::<NaiveDate>().ok()) {
        let rest = lower.get(10..).unwrap_or_default().trim_start_matches(['t', ' ']);
        if let Some(utc) = rest.strip_suffix('z') {
            let at = clean::utc_to_local(date.and_time(clock(utc.get(..5)?)?));
            return Some(When { due: at.date(), time: Some(at.time()), repeat: None });
        }
        let time = if rest.is_empty() { None } else { Some(clock(rest.get(..5).unwrap_or(rest))?) };
        return Some(When { due: date, time, repeat: None });
    }
    let mut words: Vec<&str> = lower.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    // the time stands last: "at 9:00", "um 9:00 uhr", "9am"
    if words.last() == Some(&"uhr") {
        words.pop();
    }
    let time = words.last().and_then(|w| clock(w));
    if time.is_some() {
        words.pop();
        if matches!(words.last(), Some(&"at" | &"um" | &"@")) {
            words.pop();
        }
    }
    let first = words.first().copied()?;
    let completion = matches!(first, "every!" | "after");
    if matches!(first, "every" | "every!" | "ev" | "jeden" | "jede" | "jedes" | "alle" | "daily" | "weekly" | "monthly" | "yearly" | "t\u{e4}glich" | "w\u{f6}chentlich" | "monatlich" | "j\u{e4}hrlich") {
        let (rule, due) = repeat(&words, today)?;
        return Some(When { due, time, repeat: Some(rule.counting_from_completion(completion)) });
    }
    let due = day(&words, today)?;
    Some(When { due, time, repeat: None })
}

/// `every 2 weeks`, `every mon, wed`, `jeden Tag`, `every 15th`, `every 5 oct`.
fn repeat(words: &[&str], today: NaiveDate) -> Option<(Repeat, NaiveDate)> {
    match *words {
        ["daily" | "t\u{e4}glich"] => return Some((Repeat::daily(), today)),
        ["weekly" | "w\u{f6}chentlich"] => return Some((Repeat::weekly(), today)),
        ["monthly" | "monatlich"] => return Some((Repeat::monthly(), today)),
        ["yearly" | "j\u{e4}hrlich"] => return Some((Repeat::yearly(), today)),
        _ => {}
    }
    let mut rest = words.get(1..)?;
    let mut every = 1u32;
    if let Some((n, tail)) = rest.split_first() {
        let number = match *n {
            "other" | "zweite" | "zweiten" | "zweites" => Some(2),
            n => n.parse::<u32>().ok(),
        };
        if let Some(n) = number.filter(|n| (1..=400).contains(n)) {
            if !tail.is_empty() {
                (every, rest) = (n, tail);
            }
        }
    }
    let unit = match rest {
        ["day" | "days" | "tag" | "tage"] => Some(Unit::Day),
        ["week" | "weeks" | "woche" | "wochen"] => Some(Unit::Week),
        ["month" | "months" | "monat" | "monate"] => Some(Unit::Month),
        ["year" | "years" | "jahr" | "jahre"] => Some(Unit::Year),
        ["weekday" | "weekdays" | "workday" | "wochentag" | "werktag" | "arbeitstag"] if every == 1 => {
            let rule = Repeat::weekdays();
            let due = rule.first_on_or_after(today);
            return Some((rule, due));
        }
        _ => None,
    };
    if let Some(unit) = unit {
        return Some((Repeat::new(every, unit), today));
    }
    let days: Vec<Weekday> = rest.iter().filter(|w| !matches!(**w, "and" | "und" | "&")).map(|w| weekday(w)).collect::<Option<_>>().unwrap_or_default();
    if !days.is_empty() {
        let rule = Repeat::new(every, Unit::Week).on_weekdays(&days);
        let due = rule.first_on_or_after(today);
        return Some((rule, due));
    }
    match rest {
        // every 15th
        [n] if every == 1 => {
            let day = ordinal(n)?;
            let rule = Repeat::monthly().on_month_day(day);
            let due = rule.first_on_or_after(today);
            Some((rule, due))
        }
        // every 5 oct
        _ if words.len() == 3 => {
            let due = day(words.get(1..)?, today)?;
            Some((Repeat::yearly(), due))
        }
        _ => None,
    }
}

/// `15`, `15th`, `15.` as a day of the month.
fn ordinal(word: &str) -> Option<u32> {
    let digits = ["st", "nd", "rd", "th", "."].iter().find_map(|s| word.strip_suffix(s)).unwrap_or(word);
    digits.parse().ok().filter(|d| (1..=31).contains(d))
}

/// `today`, `tomorrow`, `friday`, `5 oct`, `oct 5 2027`, `5. Oktober 2027`, `24.12.2026`.
fn day(words: &[&str], today: NaiveDate) -> Option<NaiveDate> {
    match words {
        ["today" | "heute"] => return Some(today),
        ["tomorrow" | "morgen"] => return today.succ_opt(),
        [one] => {
            if let Some(wanted) = weekday(one) {
                return (1..=7).filter_map(|n| today.checked_add_days(chrono::Days::new(n))).find(|d| d.weekday() == wanted);
            }
            let parts: Vec<&str> = one.split('.').filter(|p| !p.is_empty()).collect();
            if let [d, m, y] = parts.as_slice() {
                return NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
            }
            return None;
        }
        _ => {}
    }
    let (d, m, year) = match words {
        [a, b] => (*a, *b, None),
        [a, b, y] => (*a, *b, Some(y.parse::<i32>().ok().filter(|y| (1970..2100).contains(y))?)),
        _ => return None,
    };
    let (day, month) = match (ordinal(d), month(m)) {
        (Some(day), Some(month)) => (day, month),
        _ => (ordinal(m)?, month(d)?),
    };
    match year {
        Some(year) => NaiveDate::from_ymd_opt(year, month, day),
        // no year: the next such day
        None => (0..=4).filter_map(|n| NaiveDate::from_ymd_opt(today.year() + n, month, day)).find(|d| *d >= today),
    }
}

#[cfg(test)]
#[path = "../todoist_test.rs"]
mod todoist_test;
