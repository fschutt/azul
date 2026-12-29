//! A Trello board as its menu exports it ("Print, export and share", "Export as JSON"): the board is a group, its lists are lists, a card is a task.

use std::collections::{HashMap, HashSet};

use azul_appkit::job::Stop;
use azul_pim::task::{Subtask, Task};
use serde::Deserialize;
use serde_json::Value;

use super::{big_json, flag, google::add_line, leave_fields, list, str_of, unread, Reader};
use crate::{
    clean::{self, base, split_ext},
    limits::MAX_JSON_WEIGHT,
    model::{Service, TaskItem, Why},
};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Board {
    id: String,
    name: String,
    desc: Option<String>,
    lists: Vec<Value>,
    cards: Vec<Value>,
    checklists: Vec<Value>,
    actions: Vec<Value>,
    #[serde(rename = "customFields")]
    custom_fields: Vec<Value>,
    members: Vec<Value>,
}

/// Trello writes at most this many of a board's last events, comments among them.
const EXPORTED_ACTIONS: usize = 1000;

/// The fields of a card that are read, and Trello's own bookkeeping about it.
const CARD_FIELDS: [&str; 41] = [
    "id", "name", "desc", "idList", "closed", "due", "dueComplete", "start", "address", "locationName", "coordinates", "labels", "idLabels", "idMembers", "customFieldItems",
    "attachments", "dateLastActivity", "idChecklists", "idBoard", "idShort", "shortLink", "shortUrl", "pos", "badges", "limits", "nodeId", "subscribed", "descData",
    "checkItemStates", "idAttachmentCover", "manualCoverAttachment", "cover", "cardRole", "email", "isTemplate", "mirrorSourceId", "idMembersVoted", "dueReminder",
    "creationMethod", "idOrganization", "dateCompleted",
];

pub(super) fn board(r: &mut Reader<'_>, index: usize) -> Result<(), Stop> {
    let path = r.entry(index).path.clone();
    let Some(board) = big_json::<Board>(r, index, MAX_JSON_WEIGHT)? else { return Ok(()) };
    if board.lists.is_empty() && board.cards.is_empty() {
        r.leave(&path, Why::Empty);
        return Ok(());
    }
    let name = match r.name(&board.name, 500) {
        n if n.is_empty() => split_ext(base(&path)).0.to_string(),
        n => n,
    };
    let board_id = if board.id.is_empty() { name.clone() } else { board.id.clone() };
    let lists: HashMap<&str, (String, bool)> = board.lists.iter().map(|l| (str_of(l, "id"), (clean::line(str_of(l, "name"), 500), flag(l, "closed")))).collect();
    let mut comments: HashMap<&str, Vec<String>> = HashMap::new();
    for action in board.actions.iter().filter(|a| str_of(a, "type") == "commentCard") {
        let Some(data) = action.get("data") else { continue };
        let card = data.get("card").map_or("", |c| str_of(c, "id"));
        let who = action.get("memberCreator").map_or("", |m| str_of(m, "fullName"));
        let day = str_of(action, "date").get(..10).unwrap_or_default();
        comments.entry(card).or_default().push(format!("{} {day}: {}", clean::line(who, 200), clean::text(str_of(data, "text")).trim()));
    }
    if board.actions.len() >= EXPORTED_ACTIONS {
        r.leave(&name, Why::ServiceLeavesOut("azimport-why-trello-comments"));
    }
    let people: HashMap<&str, &str> = board.members.iter().map(|m| (str_of(m, "id"), str_of(m, "fullName"))).collect();
    let mut checklists: HashMap<&str, Vec<&Value>> = HashMap::new();
    for checklist in &board.checklists {
        checklists.entry(str_of(checklist, "idCard")).or_default().push(checklist);
    }
    let fields_by_id: HashMap<&str, &Value> = board.custom_fields.iter().map(|f| (str_of(f, "id"), f)).collect();
    let mut used_lists: HashSet<&str> = HashSet::new();
    let mut fields = std::collections::BTreeMap::new();
    let mut links = 0;
    let mut empty = 0;
    let mut ticker = r.token.ticker(64);
    for (n, card) in board.cards.iter().enumerate() {
        ticker.tick()?;
        used_lists.insert(str_of(card, "idList"));
        unread(card, &CARD_FIELDS, &mut fields);
        let id = str_of(card, "id");
        let (title, full) = clean::title(str_of(card, "name"), 2_000);
        let mut notes = full.unwrap_or_default();
        add_line(&mut notes, &clean::text(str_of(card, "desc")));
        if title.is_empty() && notes.is_empty() {
            empty += 1;
            continue;
        }
        let used = clean::rfc3339(str_of(card, "dateLastActivity"));
        // the first eight hex digits of an id are the second it was made in
        let born = id.get(..8).and_then(|h| u64::from_str_radix(h, 16).ok()).and_then(clean::plausible);
        let made = born.or(used).and_then(clean::local).unwrap_or(r.now);
        let last = used.max(born);
        let mut task = Task::new(String::new(), String::new(), title, made);
        task.changed = last.and_then(clean::moment);
        task.order = i64::try_from(n).unwrap_or(0) * 1024;
        if let Some(due) = clean::rfc3339(str_of(card, "due")).and_then(clean::local) {
            task.due = Some(due.date());
            task.due_time = Some(due.time());
        }
        if flag(card, "dueComplete") {
            task.completed = Some(last.and_then(clean::local).unwrap_or(made));
        }
        for label in list(card, "labels") {
            let word = match str_of(label, "name").trim() {
                "" => str_of(label, "color"),
                word => word,
            };
            task.add_tag(&clean::line(word, 100));
        }
        let own = checklists.get(id).cloned().unwrap_or_default();
        for checklist in &own {
            // one checklist with the name every new one has needs no name before its items
            let called = clean::line(str_of(checklist, "name"), 200);
            let plain = own.len() == 1 && matches!(called.as_str(), "" | "Checklist" | "Checkliste" | "To-Do" | "To-do");
            let head = if plain { String::new() } else { format!("{called}: ") };
            let mut items: Vec<&Value> = list(checklist, "checkItems").iter().collect();
            items.sort_by(|a, b| {
                let pos = |v: &Value| v.get("pos").and_then(Value::as_f64).unwrap_or(0.0);
                pos(a).partial_cmp(&pos(b)).unwrap_or(std::cmp::Ordering::Equal)
            });
            for item in items {
                // a step has a title and a tick: when it is due and whose it is go into the title
                let day = clean::rfc3339(str_of(item, "due")).and_then(clean::local).map(|t| format!(" ({})", t.date())).unwrap_or_default();
                let who = people.get(str_of(item, "idMember")).filter(|w| !w.is_empty()).map(|w| format!(" @{w}")).unwrap_or_default();
                let (step, full) = clean::title(str_of(item, "name"), 2_000);
                add_line(&mut notes, &full.unwrap_or_default());
                task.subtasks.push(Subtask { id: format!("s{}", task.subtasks.len() + 1), title: format!("{head}{step}{day}{who}"), done: str_of(item, "state") == "complete" });
            }
        }
        if let Some(start) = clean::rfc3339(str_of(card, "start")).and_then(clean::local) {
            add_line(&mut notes, &format!("{}: {}", r.words.start, start.date()));
        }
        for place in ["locationName", "address"] {
            add_line(&mut notes, &clean::line(str_of(card, place), 1_000));
        }
        if let Some(at) = card.get("coordinates").filter(|c| c.is_object()) {
            add_line(&mut notes, &format!("{}, {}", at.get("latitude").unwrap_or(&Value::Null), at.get("longitude").unwrap_or(&Value::Null)));
        }
        for member in list(card, "idMembers").iter().filter_map(Value::as_str) {
            if let Some(who) = people.get(member).filter(|w| !w.is_empty()) {
                add_line(&mut notes, &format!("@{who}"));
            }
        }
        for value in list(card, "customFieldItems") {
            if let Some(field) = fields_by_id.get(str_of(value, "idCustomField")) {
                let said = custom_value(field, value);
                add_line(&mut notes, &format!("{}: {said}", clean::line(str_of(field, "name"), 200)));
            }
        }
        for file in list(card, "attachments") {
            links += 1;
            add_line(&mut notes, &format!("{} {}", clean::line(str_of(file, "name"), 300), str_of(file, "url")));
        }
        if let Some(said) = comments.get(id) {
            add_line(&mut notes, &format!("{}:", r.words.comments));
            // the export has the newest first
            for comment in said.iter().rev() {
                add_line(&mut notes, comment);
            }
        }
        task.notes = notes;
        let list_id = str_of(card, "idList");
        let (list_name, closed) = lists.get(list_id).cloned().unwrap_or((String::new(), true));
        let archived = closed || flag(card, "closed") || list_name.is_empty();
        let (list_id, list_name) = if archived { (format!("{board_id}/archive"), r.words.archive.clone()) } else { (list_id.to_string(), list_name) };
        r.found.tasks.push(TaskItem {
            service: Service::Trello,
            source_id: if id.is_empty() { format!("{board_id}/{n}") } else { id.to_string() },
            list_id,
            list_name,
            group: name.clone(),
            task,
            assets: Vec::new(),
        });
    }
    if board.desc.as_deref().is_some_and(|d| !d.trim().is_empty()) {
        // the board's own description has no place in a group of lists: it becomes a task of its first list
        let desc = clean::text(board.desc.as_deref().unwrap_or_default());
        let mut task = Task::new(String::new(), String::new(), name.clone(), r.now);
        task.notes = desc.trim().to_string();
        let first = board.lists.iter().find(|l| !flag(l, "closed"));
        r.found.tasks.push(TaskItem {
            service: Service::Trello,
            source_id: format!("{board_id}/desc"),
            list_id: first.map_or_else(|| format!("{board_id}/archive"), |l| str_of(l, "id").to_string()),
            list_name: first.map_or_else(|| r.words.archive.clone(), |l| clean::line(str_of(l, "name"), 200)),
            group: name.clone(),
            task,
            assets: Vec::new(),
        });
    }
    for one in board.lists.iter().filter(|l| !used_lists.contains(str_of(l, "id"))) {
        r.leave(&format!("{name}: {}", clean::line(str_of(one, "name"), 500)), Why::EmptyList);
    }
    leave_fields(r, &name, &fields);
    r.leave_many(&name, Why::Empty, empty);
    r.leave_many(&name, Why::NotInExport, links);
    Ok(())
}

/// The value of a card's own field: a text, a number, a date, a tick, or the word of its list of choices.
fn custom_value(field: &Value, item: &Value) -> String {
    if let Some(id) = item.get("idValue").and_then(Value::as_str) {
        let option = list(field, "options").iter().find(|o| str_of(o, "id") == id);
        return clean::line(option.and_then(|o| o.get("value")).map_or("", |v| str_of(v, "text")), 300);
    }
    let value = item.get("value");
    let said = ["text", "number", "date", "checked"].iter().find_map(|k| value.and_then(|v| v.get(k)));
    clean::line(&said.map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).unwrap_or_default(), 1_000)
}
