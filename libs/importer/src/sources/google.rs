//! Google Takeout: Keep notes and Tasks. Contacts and calendars are `.vcf` and `.ics` files (`plain`), photos have their own reader,
//! Drive files stay files.

use std::collections::HashMap;

use azul_appkit::job::Stop;
use azul_pim::task::{Subtask, Task};
use chrono::Timelike;
use serde_json::Value;

use super::{flag, json, leave_fields, list, number, str_of, unread, Reader};
use crate::{
    clean::{self, base, folder, plausible, split_ext},
    html::{self, address, escape},
    model::{asset_mark, Asset, Body, NoteItem, Service, TaskItem, Why},
};

/// The fields of a Keep note that are read (the plain text is read, its HTML form says the same).
const KEEP_FIELDS: [&str; 17] = [
    "color", "title", "textContent", "textContentHtml", "listContent", "labels", "annotations", "attachments", "sharees", "isTrashed", "isPinned", "isArchived",
    "createdTimestampUsec", "userEditedTimestampUsec", "kind", "name", "id",
];
/// The fields of a Google task that are read, and the ones that are its bookkeeping there.
const TASK_FIELDS: [&str; 20] = [
    "id", "title", "notes", "due", "status", "completed", "created", "updated", "parent", "deleted", "hidden", "links", "scheduled_time", "task_recurrence_id",
    "recurrence", "kind", "etag", "selfLink", "webViewLink", "position",
];

/// The Keep notes: `<title>.json` each, with an `.html` of the same text and the attachments beside it.
pub(super) fn keep(r: &mut Reader<'_>, notes: &[usize]) -> Result<(), Stop> {
    if notes.is_empty() {
        return Ok(());
    }
    // the files beside the notes, by path: attachments and the HTML twins
    let beside: HashMap<String, usize> = r.free().into_iter().map(|i| (r.entry(i).path.clone(), i)).collect();
    let mut used: Vec<usize> = Vec::new();
    let mut trashed = 0;
    let mut fields = std::collections::BTreeMap::new();
    let mut ticker = r.token.ticker(64);
    for &index in notes {
        ticker.tick()?;
        let Some(note) = json(r, index)? else { continue };
        r.take(index);
        unread(&note, &KEEP_FIELDS, &mut fields);
        if !matches!(str_of(&note, "color"), "" | "DEFAULT") {
            *fields.entry(String::from("color")).or_insert(0) += 1;
        }
        let path = r.entry(index).path.clone();
        let stem = path.strip_suffix(".json").unwrap_or(&path).to_string();
        if let Some(twin) = beside.get(&format!("{stem}.html")) {
            // the same note a second time
            r.take(*twin);
        }
        if flag(&note, "isTrashed") {
            trashed += 1;
            for name in list(&note, "attachments").iter().map(|a| str_of(a, "filePath")) {
                if let Some(at) = find_beside(&beside, folder(&path), name) {
                    used.push(at);
                }
            }
            continue;
        }
        let mut blocks: Vec<String> = Vec::new();
        let text = clean::text(str_of(&note, "textContent"));
        if !text.trim().is_empty() {
            blocks.push(html::paragraphs(&text));
        }
        let mut items = String::new();
        for item in list(&note, "listContent") {
            let mark = if flag(item, "isChecked") { 'x' } else { ' ' };
            items.push_str(&format!("- [{mark}] {}\n", escape(&clean::line(str_of(item, "text"), 10_000))));
        }
        if !items.is_empty() {
            blocks.push(items.trim_end().to_string());
        }
        let mut assets = Vec::new();
        for a in list(&note, "attachments") {
            let name = str_of(a, "filePath");
            let shown = base(name).to_string();
            match find_beside(&beside, folder(&path), name) {
                Some(at) => {
                    let mark = asset_mark(assets.len());
                    let image = str_of(a, "mimetype").starts_with("image/");
                    blocks.push(format!("{}[{}]({mark})", if image { "!" } else { "" }, escape(&shown)));
                    assets.push(Asset { name: shown, body: Body::Entry { index: at, size: r.entry(at).size } });
                    used.push(at);
                }
                None if name.is_empty() => {}
                None => {
                    blocks.push(escape(&shown));
                    r.leave(&format!("{path}: {name}"), Why::NotInExport);
                }
            }
        }
        for a in list(&note, "annotations") {
            let url = str_of(a, "url");
            if url.is_empty() || text.contains(url) {
                continue;
            }
            let title = clean::line(str_of(a, "title"), 300);
            blocks.push(format!("[{}]({})", escape(if title.is_empty() { url } else { &title }), address(url)));
        }
        let shared: Vec<String> = list(&note, "sharees").iter().filter(|s| !flag(s, "isOwner")).map(|s| clean::line(str_of(s, "email"), 200)).filter(|s| !s.is_empty()).collect();
        if !shared.is_empty() {
            blocks.push(escape(&format!("({})", shared.join(", "))));
        }
        let (title, full) = clean::title(str_of(&note, "title"), 300);
        if let Some(full) = full {
            blocks.insert(0, escape(&full));
            r.leave(&title, Why::Shortened);
        }
        if title.is_empty() && blocks.is_empty() {
            r.leave(&path, Why::Empty);
            continue;
        }
        let created = number(&note, "createdTimestampUsec").map(|t| t / 1_000_000).and_then(plausible);
        let edited = number(&note, "userEditedTimestampUsec").map(|t| t / 1_000_000).and_then(plausible);
        r.note(NoteItem {
            service: Service::GoogleKeep,
            source_id: number(&note, "createdTimestampUsec").map_or_else(|| base(&stem).to_string(), |t| t.to_string()),
            notebook: if flag(&note, "isArchived") { r.words.archive.clone() } else { String::new() },
            title,
            markdown: blocks.join("\n\n"),
            created: created.or(edited),
            modified: edited,
            exported: None,
            doubt: 0,
            tags: list(&note, "labels").iter().map(|l| clean::line(str_of(l, "name"), 100)).filter(|l| !l.is_empty()).collect(),
            pinned: flag(&note, "isPinned"),
            front: Vec::new(),
            assets,
        });
    }
    for at in used {
        r.take(at);
    }
    leave_fields(r, "Google Keep", &fields);
    r.leave_many("Google Keep", Why::Trashed, trashed);
    Ok(())
}

/// An attachment Keep names: the JSON says `.jpeg` where the archive has `.jpg`, and the other way round.
fn find_beside(beside: &HashMap<String, usize>, dir: &str, name: &str) -> Option<usize> {
    let name = base(name);
    let at = |name: &str| beside.get(&if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }).copied();
    let (stem, _) = split_ext(name);
    at(name).or_else(|| ["jpg", "jpeg", "png", "gif", "webp", "3gp", "aac", "amr", "m4a"].iter().find_map(|ext| at(&format!("{stem}.{ext}"))))
}

/// Google Tasks: one `Tasks.json` with every list.
pub(super) fn tasks(r: &mut Reader<'_>, index: usize) -> Result<(), Stop> {
    let Some(file) = json(r, index)? else { return Ok(()) };
    r.take(index);
    let mut deleted = 0;
    let mut series = 0;
    let mut fields = std::collections::BTreeMap::new();
    let mut ticker = r.token.ticker(256);
    for tasklist in list(&file, "items") {
        let list_name = r.name(str_of(tasklist, "title"), 500);
        let list_id = match str_of(tasklist, "id") {
            "" => list_name.clone(),
            id => id.to_string(),
        };
        let items = list(tasklist, "items");
        if items.is_empty() {
            r.leave(&list_name, Why::EmptyList);
        }
        // the tasks by their id, and the ones under each
        let mut by_id: HashMap<&str, usize> = HashMap::new();
        let mut under: HashMap<&str, Vec<usize>> = HashMap::new();
        for (n, item) in items.iter().enumerate() {
            by_id.entry(str_of(item, "id")).or_insert(n);
            under.entry(str_of(item, "parent")).or_default().push(n);
        }
        let blank = |item: &Value| clean::line(str_of(item, "title"), 10).is_empty() && str_of(item, "notes").trim().is_empty() && list(item, "links").is_empty();
        let is_step = |item: &Value| {
            // a step keeps a title and whether it is done; a sub-task with more than that stays a task, and so does one whose parent is not
            // imported itself
            let parent = str_of(item, "parent");
            !parent.is_empty()
                && by_id.get(parent).and_then(|n| items.get(*n)).is_some_and(|p| !flag(p, "deleted") && str_of(p, "parent").is_empty() && !blank(p))
                && str_of(item, "notes").trim().is_empty()
                && str_of(item, "due").is_empty()
                && list(item, "links").is_empty()
                && list(item, "scheduled_time").is_empty()
        };
        for (order, item) in items.iter().enumerate() {
            ticker.tick()?;
            if flag(item, "deleted") {
                deleted += 1;
                continue;
            }
            unread(item, &TASK_FIELDS, &mut fields);
            if is_step(item) {
                continue;
            }
            let id = str_of(item, "id");
            let (title, full) = clean::title(str_of(item, "title"), 2_000);
            let mut notes = full.unwrap_or_default();
            add_line(&mut notes, &clean::text(str_of(item, "notes")));
            for link in list(item, "links") {
                add_line(&mut notes, str_of(link, "link"));
            }
            if title.is_empty() && notes.trim().is_empty() {
                r.leave(&list_name, Why::Empty);
                continue;
            }
            let parent = str_of(item, "parent");
            if let Some(parent) = (!parent.is_empty()).then(|| by_id.get(parent)).flatten().and_then(|n| items.get(*n)) {
                let above = clean::line(str_of(parent, "title"), 300);
                if !above.is_empty() {
                    add_line(&mut notes, &format!("\u{2191} {above}"));
                }
            }
            let updated = clean::rfc3339(str_of(item, "updated"));
            let created = clean::rfc3339(str_of(item, "created")).or(updated);
            let made = created.and_then(clean::local).unwrap_or(r.now);
            let mut task = Task::new(String::new(), String::new(), title, made);
            task.changed = updated.or(created).and_then(clean::moment);
            task.order = i64::try_from(order).unwrap_or(0) * 1024;
            // the due date is a day at 00:00 UTC, whatever the zone
            task.due = str_of(item, "due").get(..10).and_then(|d| d.parse().ok());
            if let Some(start) = list(item, "scheduled_time").iter().find(|t| flag(t, "current")).or_else(|| list(item, "scheduled_time").last()) {
                if let Some(at) = clean::rfc3339(str_of(start, "start")) {
                    if at % 86_400 != 0 {
                        if let Some(at) = clean::local(at) {
                            task.due = Some(at.date());
                            task.due_time = at.time().with_second(0);
                        }
                    }
                }
            }
            if !str_of(item, "task_recurrence_id").is_empty() || item.get("recurrence").is_some() {
                series += 1;
            }
            if str_of(item, "status") == "completed" {
                task.completed = Some(clean::rfc3339(str_of(item, "completed")).or(updated).and_then(clean::local).unwrap_or(made));
            }
            if !id.is_empty() {
                for step in under.get(id).into_iter().flatten().filter_map(|n| items.get(*n)).filter(|s| !flag(s, "deleted") && is_step(s)) {
                    let (title, full) = clean::title(str_of(step, "title"), 2_000);
                    add_line(&mut notes, &full.unwrap_or_default());
                    task.subtasks.push(Subtask { id: format!("s{}", task.subtasks.len() + 1), title, done: str_of(step, "status") == "completed" });
                }
            }
            task.notes = notes.trim().to_string();
            r.found.tasks.push(TaskItem {
                service: Service::GoogleTasks,
                source_id: if id.is_empty() { format!("{list_id}/{order}") } else { id.to_string() },
                list_id: list_id.clone(),
                list_name: list_name.clone(),
                group: String::new(),
                task,
                assets: Vec::new(),
            });
        }
    }
    leave_fields(r, "Google Tasks", &fields);
    r.leave_many("Google Tasks", Why::Trashed, deleted);
    r.leave_many("Google Tasks", Why::RepeatUnknown, series);
    Ok(())
}

/// Adds a line to a task's notes.
pub(super) fn add_line(notes: &mut String, line: &str) {
    if line.trim().is_empty() {
        return;
    }
    if !notes.is_empty() && !notes.ends_with('\n') {
        notes.push('\n');
    }
    notes.push_str(line.trim());
}
