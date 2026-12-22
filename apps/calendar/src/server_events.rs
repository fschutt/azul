//! The events of the calendars on a server (azlin-dav-core): how they stand beside the events of this device.
//!
//! An event of a server's calendar has no file in the data folder. It is shown from its entry in the account's
//! folder, and a change goes back into the entry's own text ([`store`], [`remove`]), where everything AzCalendar
//! has no word for stays. The rest of the app sees events and calendars like any other: `CalState::store_event`
//! and `CalState::remove_event_file` ask here first.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use azlin_dav::{
    account::{Account, Collection},
    calendar::{created, date_edited, deleted, edited, event_id, events_of, nearest_colour, Handle},
    client::Kind,
    event::{date_on, EditError, Editor, Left, Which},
    shelf::{Item, Saved},
    url::Url,
    zones::device_zone,
};
use azlin_dav_ui::{Change, DavUi, Host, NotSaved, Step};
use azul::prelude::*;
use azul_appkit::l10n::{label, t, t_label, Arg, Text};
use azul_pim::write_queue::MainClose;

use crate::{
    calendars::{Calendar, Colour},
    event::{self, Event},
    CalState,
};

/// Where an event of a server's calendar comes from.
#[derive(Debug, Clone)]
pub(crate) struct Held {
    account: String,
    handle: Handle,
    /// The entry as the event was shown from it.
    text: Arc<str>,
}

/// An event a worker thread read, and where it comes from.
pub(crate) struct Entry {
    event: Event,
    held: Held,
}

/// What a move leaves to do when it landed, or did not.
enum Moving {
    /// An event of this device goes to a server, where it is `new`: its file is deleted, or it is shown again.
    There { old: Box<Event>, new: String },
    /// Events of a server come into this device: their files stay, or are deleted again.
    Here(Vec<Event>),
}

/// The file with [`ServerEvents::own_links`], in the folder of the calendar.
const LINKS_KEY: &str = "server-links.json";
/// The most links that are remembered (the oldest one goes), and the most bytes that are read of them.
const LINKS_MAX: usize = 500;
const LINKS_BYTES_MAX: u64 = 1 << 20;

/// The server's side of the calendar.
pub(crate) struct ServerEvents {
    pub(crate) page: DavUi,
    held: BTreeMap<String, Held>,
    /// The entry the open editor's event was shown from: a sync may show a newer one meanwhile.
    editing: Option<(String, Held)>,
    /// Deleted a moment ago: Undo brings them back. With what was left of the entry, when it was one date of a series.
    gone: BTreeMap<String, (Held, Option<String>)>,
    /// The calendars that are a server's.
    calendars: BTreeSet<String>,
    /// Events on their way into another calendar, by the step that brings them there.
    moving: BTreeMap<u64, Moving>,
    /// The meeting links this person's devices made for events in a server's calendar: only these are registered.
    own_links: Vec<String>,
    /// Deletions that were not made: by the step that shows the event again, why.
    refused: BTreeMap<u64, String>,
    steps: u64,
}

impl ServerEvents {
    /// The accounts of this user for the Azlin data folder `root`; `data_dir` is the calendar's own folder.
    pub(crate) fn new(user_data: Option<PathBuf>, root: &std::path::Path, data_dir: &std::path::Path) -> ServerEvents {
        let links = data_dir.join(LINKS_KEY);
        let is_small = std::fs::metadata(&links).is_ok_and(|meta| meta.len() <= LINKS_BYTES_MAX);
        let own_links = Some(links).filter(|_| is_small).and_then(|path| std::fs::read(path).ok()).and_then(|text| serde_json::from_slice(&text).ok());
        ServerEvents {
            page: DavUi::new(Kind::Events, user_data, root),
            held: BTreeMap::new(),
            editing: None,
            gone: BTreeMap::new(),
            calendars: BTreeSet::new(),
            moving: BTreeMap::new(),
            own_links: own_links.unwrap_or_default(),
            refused: BTreeMap::new(),
            steps: 0,
        }
    }

    /// Whether the calendar `id` is a server's.
    pub(crate) fn has_calendar(&self, id: &str) -> bool {
        self.calendars.contains(id)
    }

    /// Whether a device of this person made the meeting link `link`.
    pub(crate) fn made_link(&self, link: &str) -> bool {
        self.own_links.iter().any(|own| own == link)
    }

    /// The editor opens or closes: what it was filled from is what is shown now.
    pub(crate) fn forget_base(&mut self) {
        self.editing = None;
    }

    /// As [`ServerEvents::forget_base`], when it is about the event `id`.
    fn forget_base_of(&mut self, id: &str) {
        self.editing.take_if(|(edited, _)| edited == id);
    }

    /// Queues `changes`, done one after the other; the step's number.
    fn step(&mut self, changes: Vec<(String, String, Change)>, after: Vec<PathBuf>) -> u64 {
        self.steps += 1;
        self.page.change(Step::new(self.steps, changes, after));
        self.steps
    }

    /// Where the event `id` comes from, as the person saw it.
    fn source(&self, id: &str) -> Option<Held> {
        let editing = self.editing.as_ref().filter(|(edited, _)| edited == id).map(|(_, held)| held);
        editing.or_else(|| self.held.get(id)).cloned()
    }

    /// The entry of `held` says `text` now: every event shown from it is based on that.
    fn now_says(&mut self, held: &Held, text: &str) {
        let text: Arc<str> = Arc::from(text);
        for other in self.held.values_mut().filter(|h| h.handle.item == held.handle.item) {
            other.text = text.clone();
        }
    }
}

fn zone() -> chrono_tz::Tz {
    device_zone().unwrap_or(chrono_tz::UTC)
}

fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// Who edits: the addresses of the account.
fn me(s: &CalState, account: &str) -> Vec<String> {
    s.from_server.page.model.accounts.iter().find(|a| a.id == account).map(|a| a.emails.clone()).unwrap_or_default()
}

fn editor(me: &[String]) -> Editor<'_> {
    Editor { zone: zone(), now: chrono::Utc::now().naive_utc(), me }
}

/// Why a change is not made, in the words of the window.
fn words(e: EditError) -> String {
    match e {
        EditError::NotTheOrganizer => t("azcalendar-server-not-organizer"),
        EditError::NoSuchDate => t("azcalendar-server-no-such-date"),
        EditError::Unreadable(_) | EditError::NotAlone => t("azcalendar-server-unreadable"),
    }
}

/// The calendar `id` takes changes.
fn check_writable(s: &CalState, id: &str) -> Result<(), String> {
    match s.from_server.page.collection(id) {
        Some((_, c)) if c.writable && !c.gone => Ok(()),
        _ => Err(t("azcalendar-server-read-only")),
    }
}

fn change(held: &Held, change: Change) -> (String, String, Change) {
    (held.account.clone(), held.handle.calendar.clone(), change)
}

/// The change that takes the event of `held` out of its entry.
fn taken_out(s: &CalState, held: &Held) -> Result<(Change, Option<String>), String> {
    let me = me(s, &held.account);
    let (id, seen) = (held.handle.item.clone(), held.text.to_string());
    Ok(match deleted(&held.text, &held.handle, &editor(&me)).map_err(words)? {
        Left::Nothing => (Change::Delete { id, seen }, None),
        Left::Text(text) => (Change::Save { id, seen, text: text.clone() }, Some(text)),
    })
}

/// Puts `event` in the place of the event `old` in the window.
fn show_as(s: &mut CalState, old: &str, event: Event) {
    let new = event.id.clone();
    match s.event_index(old) {
        Some(i) => s.events[i] = event,
        None => s.events.push(event),
    }
    if s.selected.as_ref().is_some_and(|(id, _)| id == old) {
        if let Some((id, _)) = s.selected.as_mut() {
            *id = new;
        }
    }
    s.ringer.dirty = true;
}

/// A new place in the calendar `id`: its account, the address and the id of the entry.
fn new_place(s: &CalState, id: &str) -> Result<(String, Url, String), String> {
    check_writable(s, id)?;
    let account = s.from_server.page.collection(id).map(|(a, _)| a.id.clone()).unwrap_or_default();
    let (url, item) = s.from_server.page.new_entry(id).ok_or_else(|| t("azcalendar-server-read-only"))?;
    Ok((account, url, item))
}

/// A new entry that says `text`, in the calendar `event` names: the change, the event as it is shown, where it is from.
fn entry_with(event: &Event, (account, url, item): (String, Url, String), text: String) -> (Change, Event, Held) {
    let handle = Handle { calendar: event.calendar.clone(), item: item.clone(), which: Which::Whole };
    let shown = Event { id: event_id(&item, &Which::Whole), ..event.clone() };
    let held = Held { account, handle, text: Arc::from(text.as_str()) };
    (Change::Add { url, text }, shown, held)
}

/// A new entry with `event` in the calendar it names.
fn new_entry(s: &CalState, event: &Event) -> Result<(Change, Event, Held), String> {
    let place = new_place(s, &event.calendar)?;
    let me = me(s, &place.0);
    let text = created(event, &editor(&me));
    Ok(entry_with(event, place, text))
}

/// Remembers the link of `event` as one this app registers, when it was made here: it is in no version `before`.
fn note_link(s: &mut CalState, event: &Event, before: Option<&str>) {
    let Some(link) = event.meeting.as_ref().filter(|m| m.pending).map(|m| m.link.clone()) else { return };
    if before.is_some_and(|text| text.contains(&link)) || s.from_server.made_link(&link) {
        return;
    }
    let links = &mut s.from_server.own_links;
    links.push(link);
    let too_many = links.len().saturating_sub(LINKS_MAX);
    links.drain(..too_many);
    if let Ok(bytes) = serde_json::to_vec(links) {
        s.data_writes.put(LINKS_KEY.to_string(), bytes);
    }
}

/// Stores `event` when it is, or goes to, a server's calendar; `None` when it is an event of this device.
pub(crate) fn store(s: &mut CalState, event: &Event) -> Option<Result<PathBuf, String>> {
    let to_server = s.from_server.has_calendar(&event.calendar);
    // One that is shown again was brought back by a sync: a change of it is a change, not an Undo.
    let undone = s.from_server.gone.remove(&event.id).filter(|_| !s.from_server.held.contains_key(&event.id));
    let done = if let Some((held, left)) = undone {
        bring_back(s, event, held, left);
        Ok(())
    } else {
        match s.from_server.source(&event.id) {
            None if !to_server => return None,
            None => bring_there(s, event),
            Some(held) => check_writable(s, &held.handle.calendar).and_then(|()| {
                if event.calendar == held.handle.calendar {
                    change_there(s, event, &held)
                } else if to_server {
                    move_there(s, event, &held)
                } else {
                    move_here(s, event, &held)
                }
            }),
        }
    };
    if done.is_ok() {
        s.from_server.forget_base_of(&event.id);
    }
    Some(done.map(|()| PathBuf::from(&event.id)))
}

/// Undo of a deletion.
fn bring_back(s: &mut CalState, event: &Event, held: Held, left: Option<String>) {
    let back = Change::Restore { id: held.handle.item.clone(), text: held.text.to_string(), left };
    s.from_server.step(vec![change(&held, back)], Vec::new());
    s.from_server.now_says(&held, &held.text);
    s.from_server.held.insert(event.id.clone(), held);
    show_as(s, &event.id, event.clone());
}

/// A new event in a server's calendar, or one of this device that moves there: its file goes when it is there.
fn bring_there(s: &mut CalState, event: &Event) -> Result<(), String> {
    let (add, shown, held) = new_entry(s, event)?;
    let old = s.event_index(&event.id).map(|i| Box::new(s.events[i].clone()));
    note_link(s, event, None);
    let step = s.from_server.step(vec![change(&held, add)], Vec::new());
    if let Some(old) = old {
        s.from_server.moving.insert(step, Moving::There { old, new: shown.id.clone() });
    }
    s.from_server.held.insert(shown.id.clone(), held);
    show_as(s, &event.id, shown);
    Ok(())
}

/// The text of the entry of `held` with the change to `event` in it.
fn with_change(s: &CalState, event: &Event, held: &Held) -> Result<String, String> {
    let me = me(s, &held.account);
    edited(&held.text, &held.handle, event, today(), &editor(&me)).map_err(words)
}

fn change_there(s: &mut CalState, event: &Event, held: &Held) -> Result<(), String> {
    let text = with_change(s, event, held)?;
    if text != *held.text {
        note_link(s, event, Some(&held.text));
        let save = Change::Save { id: held.handle.item.clone(), seen: held.text.to_string(), text: text.clone() };
        s.from_server.step(vec![change(held, save)], Vec::new());
        s.from_server.now_says(held, &text);
    }
    show_as(s, &event.id, event.clone());
    Ok(())
}

/// The change that says that the entry of `held` is still as it was seen: the first one of a move.
fn still(held: &Held) -> (String, String, Change) {
    change(held, Change::Still { id: held.handle.item.clone(), seen: held.text.to_string() })
}

/// The event moves from one server's calendar into another one: first it is there, then it goes from here.
fn move_there(s: &mut CalState, event: &Event, held: &Held) -> Result<(), String> {
    let (out, left) = taken_out(s, held)?;
    note_link(s, event, Some(&held.text));
    let (add, shown, new) = if held.handle.which == Which::Whole {
        if left.is_some() {
            // other events are in the same entry
            return Err(words(EditError::NotAlone));
        }
        // the entry's own text: its changed dates go along, and what this app has no word for
        let text = with_change(s, event, held)?;
        entry_with(event, new_place(s, &event.calendar)?, text)
    } else {
        new_entry(s, event)?
    };
    s.from_server.step(vec![still(held), change(&new, add), change(held, out)], Vec::new());
    if left.is_none() {
        // its changed dates are shown again from the new entry
        for id in dates_of(s, held) {
            s.from_server.held.remove(&id);
            s.events.retain(|e| e.id != id);
        }
    }
    s.from_server.held.remove(&event.id);
    s.from_server.held.insert(shown.id.clone(), new);
    show_as(s, &event.id, shown);
    if let Some(left) = left {
        s.from_server.now_says(held, &left);
    }
    Ok(())
}

/// The events that are single dates of the series of `held`.
fn dates_of(s: &CalState, held: &Held) -> Vec<String> {
    let is_date = |h: &Held| h.handle.item == held.handle.item && matches!(h.handle.which, Which::Date(_));
    s.from_server.held.iter().filter(|(_, h)| is_date(h)).map(|(id, _)| id.clone()).collect()
}

/// The event moves from a server's calendar into one of this device. The dates of a series that are on their own become
/// events of their own.
fn move_here(s: &mut CalState, event: &Event, held: &Held) -> Result<(), String> {
    let (out, left) = taken_out(s, held)?;
    let mut all = vec![event.clone()];
    if held.handle.which == Which::Whole {
        let dates: Vec<Event> = dates_of(s, held).iter().filter_map(|id| s.event_index(id)).map(|i| s.events[i].clone()).collect();
        all.extend(dates.into_iter().map(|date| Event { calendar: event.calendar.clone(), ..date }));
    }
    let (mut here, mut files) = (Vec::new(), Vec::new());
    for one in all {
        let mine = Event { id: event::new_event_id(), ..one.clone() };
        let key = event::object_key(&mine.id);
        files.push(s.data_dir.join(&key));
        here.push(mine.clone());
        s.data_writes.put(key, event::to_json(&mine).into_bytes());
        s.from_server.held.remove(&one.id);
        show_as(s, &one.id, mine);
    }
    let step = s.from_server.step(vec![change(held, out)], files);
    s.from_server.moving.insert(step, Moving::Here(here));
    if let Some(left) = left {
        s.from_server.now_says(held, &left);
    }
    Ok(())
}

/// Stores one date of a series that was edited on its own: `events` is the series without the date, and the date
/// (`EditorForm::occurrence_events`). In a server's calendar the date stays a part of its series. `None` when the
/// two are stored one by one.
pub(crate) fn store_date(s: &mut CalState, events: &[Event]) -> Option<Result<(), String>> {
    let [series, one] = events else { return None };
    let held = s.from_server.source(&series.id)?;
    if one.calendar != held.handle.calendar || held.handle.which != Which::Whole {
        return None;
    }
    let shown = s.events.iter().find(|e| e.id == series.id)?;
    let day = series.except.iter().copied().find(|d| !shown.except.contains(d))?;
    let me = me(s, &held.account);
    let result = check_writable(s, &held.handle.calendar)
        .and_then(|()| date_edited(&held.text, day, one, &editor(&me)).map_err(words))
        .map(|text| {
            let save = Change::Save { id: held.handle.item.clone(), seen: held.text.to_string(), text: text.clone() };
            s.from_server.step(vec![change(&held, save)], Vec::new());
            s.from_server.now_says(&held, &text);
            // the date is read anew with the entry; until then the window shows it as the person made it
            show_as(s, &series.id, series.clone());
            s.events.push(one.clone());
            // it is this one date, and no other change of it is one of the series
            let which = date_on(&held.text, day, zone()).unwrap_or(Which::Whole);
            let handle = Handle { which, ..held.handle.clone() };
            s.from_server.held.insert(one.id.clone(), Held { handle, text: Arc::from(text.as_str()), ..held.clone() });
        });
    if result.is_ok() {
        s.from_server.forget_base_of(&series.id);
    }
    Some(result)
}

/// Deletes the event `id` when it is a server's; `false` when it is an event of this device.
pub(crate) fn remove(s: &mut CalState, id: &str) -> bool {
    let Some(held) = s.from_server.source(id) else {
        return false;
    };
    match check_writable(s, &held.handle.calendar).and_then(|()| taken_out(s, &held)) {
        Ok((out, left)) => {
            s.from_server.step(vec![change(&held, out)], Vec::new());
            s.from_server.held.remove(id);
            if let Some(left) = &left {
                s.from_server.now_says(&held, left);
            }
            s.from_server.gone.insert(id.to_string(), (held, left));
        }
        Err(why) => {
            // The entries are read again: the event comes back, and the notice says why.
            let step = s.from_server.step(Vec::new(), Vec::new());
            s.from_server.refused.insert(step, why);
        }
    }
    s.from_server.forget_base_of(id);
    s.ringer.dirty = true;
    true
}

impl Host for CalState {
    type Entry = Entry;

    fn dav(&mut self) -> &mut DavUi {
        &mut self.from_server.page
    }

    fn read(account: &Account, collection: &Collection, id: &str, item: &Item) -> Vec<Entry> {
        let Some(text) = item.text() else { return Vec::new() };
        let text: Arc<str> = Arc::from(text);
        match events_of(&collection.id, id, &text, zone(), today()) {
            Ok(events) => events
                .into_iter()
                .map(|(event, handle)| Entry {
                    event,
                    held: Held { account: account.id.clone(), handle, text: text.clone() },
                })
                .collect(),
            Err(e) => {
                eprintln!("[azcalendar] the entry {id} of {} is not shown: {e}", collection.id);
                Vec::new()
            }
        }
    }

    fn show(&mut self, entries: Vec<Entry>) {
        // what the open editor was filled from
        let open = self.editor.as_ref().map(|form| form.id.clone());
        let kept = self.from_server.editing.take().filter(|(id, _)| open.as_ref() == Some(id));
        self.from_server.editing =
            kept.or_else(|| open.and_then(|id| self.from_server.held.get(&id).cloned().map(|held| (id, held))));
        let old: BTreeSet<String> = std::mem::take(&mut self.from_server.held).into_keys().collect();
        self.events.retain(|e| !old.contains(&e.id));
        for entry in entries {
            self.from_server.held.insert(entry.event.id.clone(), entry.held);
            self.events.push(entry.event);
        }
        // the pages name a calendar by its place in the list: the same one is chosen afterwards
        let named = |calendars: &[Calendar], at: usize| calendars.get(at).map(|c| c.id.clone());
        let (import, export) = (named(&self.calendars, self.import_calendar), named(&self.calendars, self.export_calendar));
        let before = std::mem::take(&mut self.from_server.calendars);
        self.calendars.retain(|c| !before.contains(&c.id));
        let now: Vec<Calendar> = self
            .from_server
            .page
            .collections()
            .map(|(_, c)| Calendar {
                id: c.id.clone(),
                name: c.name.clone(),
                colour: c.colour.as_deref().and_then(nearest_colour).unwrap_or(Colour::Teal),
            })
            .collect();
        self.from_server.calendars = now.iter().map(|c| c.id.clone()).collect();
        self.calendars.extend(now);
        let place = |id: Option<String>| match id {
            Some(id) => self.calendars.iter().position(|c| c.id == id).unwrap_or(0),
            // the last choice: a new calendar, or all of them
            None => self.calendars.len(),
        };
        (self.import_calendar, self.export_calendar) = (place(import), place(export));
        if self.selected.as_ref().is_some_and(|(id, _)| self.event_index(id).is_none()) {
            self.selected = None;
        }
        self.ringer.dirty = true;
        println!("AZCAL_SERVER_EVENTS {} {}", self.from_server.calendars.len(), self.from_server.held.len());
    }

    fn close(&mut self, info: &mut CallbackInfo, app: &RefAny) {
        match self.close_hold.request(!self.writes_idle(), self.write_failures()) {
            // it goes on running where reminders would ring nowhere else
            MainClose::Close if crate::ringing::stays(self, info) => {}
            MainClose::Close => info.close_window(),
            MainClose::Wait => crate::writes::pump(self, info, app),
            MainClose::Tell => {
                self.notice = crate::l10n::say("azcalendar-changes-not-written", &[("count", Arg::from(self.write_failures()))]);
            }
        }
    }

    fn landed(&mut self, _info: &mut CallbackInfo, _app: &RefAny, tag: u64, saved: Result<Saved, NotSaved>) {
        settle(self, tag, saved);
    }
}

/// What became of the step `tag`.
fn settle(s: &mut CalState, tag: u64, saved: Result<Saved, NotSaved>) {
    if let Some(why) = s.from_server.refused.remove(&tag) {
        s.undo = None;
        s.notice = Text::plain(why);
        return;
    }
    let why = match saved {
        Ok(saved) => {
            println!("AZCAL_SERVER_SAVED {tag}");
            if let Some(Moving::There { old, .. }) = s.from_server.moving.remove(&tag) {
                // It is in the other calendar now. One that another device changed meanwhile is shown again, and stays.
                if s.event_index(&old.id).is_none() {
                    s.data_writes.delete(event::object_key(&old.id));
                }
            }
            if matches!(saved, Saved::Beside(_)) {
                s.notice = crate::l10n::say("azcalendar-server-both-kept", &[]);
            }
            return;
        }
        Err(why) => why,
    };
    eprintln!("[azcalendar] a change of a server's calendar is not on disk: {}", why.why());
    s.notice = Text::plain(t_label(why.why()));
    if matches!(why, NotSaved::Later(_)) {
        return; // it is tried again, and the window shows it as the person made it
    }
    s.ringer.dirty = true;
    match s.from_server.moving.remove(&tag) {
        Some(Moving::There { old, new }) => {
            s.from_server.held.remove(&new);
            s.events.retain(|e| e.id != new);
            if s.event_index(&old.id).is_none() {
                s.events.push(*old);
            }
        }
        Some(Moving::Here(events)) => {
            for one in events {
                // Somebody has changed it since: then it stays, beside the server's.
                let is_changed = |e: &Event| e.id == one.id && event::to_json(e) != event::to_json(&one);
                if !s.events.iter().any(is_changed) {
                    s.events.retain(|e| e.id != one.id);
                    s.data_writes.delete(event::object_key(&one.id));
                }
            }
        }
        None => {}
    }
}

/// The row of a server's calendar on the Calendars page: its colour and its name are the server's.
pub(crate) fn calendar_row(c: &Calendar) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 4px 0px;")
        .with_child(Dom::create_div().with_css(format!(
            "width: 14px; height: 14px; border-radius: 3px; margin-right: 8px; flex-shrink: 0; {}",
            c.colour.swatch_css()
        )))
        .with_child(Dom::create_span_with_text(c.name.as_str()))
}

/// The accounts, below the calendars.
pub(crate) fn accounts(s: &CalState, app: &RefAny) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding-top: 12px;")
        .with_child(Dom::create_span_with_text(label("azdav-accounts")).with_css("font-size: 15px; font-weight: 600; padding-bottom: 6px;"))
        .with_child(azlin_dav_ui::page::<CalState>(&s.from_server.page, app))
}

#[cfg(test)]
#[path = "server_events_test.rs"]
pub(crate) mod server_events_test;
