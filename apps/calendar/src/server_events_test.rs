//! A server's calendars beside this device's: what a change of the person becomes. No window, no thread, no server.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

use azlin_dav::{
    account::Account,
    shelf::{id_of, Item},
    url::Url,
};
use azlin_dav_ui::{Change, Host, NotSaved, Step};
use azul::widgets::{FormFactor, SidebarState};
use azul_appkit::shared_folder::SharedFolder;
use azul_pim::write_queue::{CloseHold, WriteQueue};
use chrono::{NaiveDate, NaiveTime};

use super::{remove, settle, store_date, Entry, Saved, ServerEvents};
use crate::{
    calendars::{Calendar, Colour},
    event::{self, Event},
    outside, store,
    test_dir::TempDir,
    views::ViewKind,
    CalState,
};

const ACCOUNT: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
const HOME: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const TEAM: &str = "1e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const LOCKED: &str = "2e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 6, d).unwrap()
}

fn at(h: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, 0, 0).unwrap()
}

pub(crate) fn state(dir: &Path) -> CalState {
    CalState {
        from_server: ServerEvents::new(Some(dir.to_path_buf()), &dir.join("Azlin"), &dir.join("Azlin/calendar")),
        data_dir: dir.join("Azlin/calendar"),
        data: SharedFolder::new(store::TAG_DATA, &dir.join("Azlin/calendar"), "", store::DATA_RULES),
        todo: SharedFolder::new(store::TAG_TASKS, &dir.join("tasks"), azul_pim::task::TASKS_DIR, store::TASK_RULES),
        todo_book: outside::TodoBook::default(),
        editor_event: None,
        importer: azul_importer::ui::Host::default(),
        server_text: String::new(),
        server: String::new(),
        events: Vec::new(),
        calendars: vec![Calendar::default_calendar()],
        hidden: BTreeSet::new(),
        tasks: Vec::new(),
        tasks_root: dir.join("tasks"),
        today: day(1),
        view: ViewKind::Week,
        anchor: day(1),
        week_first: chrono::Weekday::Mon,
        nav_month: (2026, 6),
        selected: None,
        form: FormFactor::Desktop,
        sidebar: SidebarState::Expanded,
        nav_folded: false,
        window_width: 0.0,
        show_preview: true,
        preview_size: 0.0,
        sheet: None,
        goto_editing: false,
        goto_text: String::new(),
        jump_draft: None,
        undo: None,
        undo_says: azul_appkit::l10n::Text::default(),
        kit: azul::prelude::RefAny::new(0u8),
        ribbon_tab: 0,
        backstage: None,
        join_asked: None,
        notice: azul_appkit::l10n::Text::default(),
        copying: azul_appkit::copying::Copying::default(),
        bar: azul_appkit::command_bar::BarState::default(),
        queued_commands: Vec::new(),
        search_hits: Vec::new(),
        search_at: 0,
        hour_px: 48.0,
        draft: None,
        drafts_made: 0,
        press: None,
        last_pinch_scale: None,
        popover_closed_at: None,
        zoom_save_queued: false,
        syncing: BTreeSet::new(),
        sync_refused: BTreeMap::new(),
        sync_error: azul_appkit::l10n::Text::default(),
        sync_every_ms: 1000,
        timers_started: false,
        server_error: String::new(),
        editor: None,
        editor_occurrence: None,
        editors_opened: 0,
        editor_at_start: false,
        editor_opened: None,
        editor_asking: false,
        data_writes: WriteQueue::new(),
        task_writes: WriteQueue::new(),
        data_flight: crate::writes::InFlight::default(),
        task_flight: crate::writes::InFlight::default(),
        settings_text: String::new(),
        close_hold: CloseHold::default(),
        on_landing: Vec::new(),
        shares: Vec::new(),
        import_pending: None,
        open_queue: VecDeque::new(),
        import_notify: false,
        import_path: String::new(),
        import_calendar: 0,
        export_path: String::new(),
        export_calendar: 0,
        io_message: String::new(),
        io_failed: false,
        calendar_name: String::new(),
        calendar_error: String::new(),
        calendar_typed: None,
        print: crate::print::Settings::for_view(ViewKind::Week, day(1), chrono::Weekday::Mon),
        print_preview: crate::print_ui::Preview::default(),
        print_note: crate::print_ui::PrintNote::Quiet,
        ringer: crate::ringing::Ringer::new(crate::reminders::Memory::default()),
        keep_running: false,
        reminder: None,
        reminders_waiting: VecDeque::new(),
    }
}

fn account() -> Account {
    let one = |id: &str, name: &str, colour: &str, writable: bool| {
        format!(
            r##"{{"id":"{id}","kind":"events","url":"https://dav.example.org/{name}/","name":"{name}","colour":"{colour}","writable":{writable},"chosen":true}}"##
        )
    };
    let all = [one(HOME, "home", "#b83232", true), one(TEAM, "team", "#3a8a3a", true), one(LOCKED, "locked", "#808080", false)].join(",");
    let json = format!(
        r#"{{"format":"azlin.dav.account","version":1,"id":"{ACCOUNT}","name":"ann@example.org","user":"ann","hosts":["dav.example.org"],
            "emails":["ann@example.org"],"collections":[{all}]}}"#
    );
    serde_json::from_str(&json).unwrap()
}

/// A daily series of five dates in the reader's own zone (no zone written: it is the reader's anywhere).
const SERIES: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:s1\r\nDTSTART:20260601T090000\r\nDTEND:20260601T100000\r\n\
    RRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Stand-up\r\nX-KEEP:1\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn entries(calendar: usize, name: &str, text: &str) -> Vec<Entry> {
    let account = account();
    let collection = &account.collections[calendar];
    let url = Url::parse(&format!("{}{name}.ics", collection.url)).unwrap();
    CalState::read(&account, collection, &id_of(&url), &Item::from_server(&url, "\"1\"", text))
}

fn with(dir: &Path, entries: Vec<Entry>) -> CalState {
    let mut s = state(dir);
    s.from_server.page.model.read(vec![account()]);
    s.show(entries);
    s
}

fn series(s: &CalState) -> Event {
    s.events.iter().find(|e| e.repeat.is_some()).unwrap().clone()
}

fn steps(s: &CalState) -> Vec<Step> {
    s.from_server.page.queued().cloned().collect()
}

#[test]
fn a_servers_calendars_and_events_are_shown_once_and_go_with_the_account() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    for _ in 0..3 {
        s.show(entries(0, "a", SERIES));
    }
    assert_eq!((s.events.len(), s.calendars.len()), (1, 4));
    let home = s.calendars.iter().find(|c| c.id == HOME).unwrap();
    assert_eq!((home.name.as_str(), home.colour), ("home", Colour::Red));
    s.from_server.page.model.read(Vec::new());
    s.show(Vec::new());
    assert_eq!((s.events.len(), s.calendars.len()), (0, 1));
}

#[test]
fn a_change_goes_into_the_entry_and_no_file_is_written() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let mut e = series(&s);
    e.title = "Coffee".into();
    s.store_event(e).unwrap();
    let all = steps(&s);
    let [(account, calendar, Change::Save { seen, text, .. })] = all[0].changes.as_slice() else { panic!("{all:?}") };
    assert_eq!((account.as_str(), calendar.as_str(), seen.as_str()), (ACCOUNT, HOME, SERIES));
    assert!(text.contains("SUMMARY:Coffee") && text.contains("X-KEEP:1") && text.contains("UID:s1"), "{text}");
    assert!(s.data_writes.is_idle());
    // a second change is one of the first one's text
    let mut e = series(&s);
    e.location = "Hall".into();
    s.store_event(e).unwrap();
    let all = steps(&s);
    let (_, _, Change::Save { seen, .. }) = &all[1].changes[0] else { panic!() };
    assert_eq!(seen, text);
}

#[test]
fn one_date_edited_stays_a_part_of_its_series() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let shown = series(&s);
    let mut kept = shown.clone();
    kept.except.push(day(3));
    let one = Event { id: event::new_event_id(), date: day(3), last_day: day(3), start: at(11), end: at(12), repeat: None, uid: String::new(), ..shown };
    store_date(&mut s, &[kept, one]).unwrap().unwrap();
    let all = steps(&s);
    assert_eq!(all.len(), 1);
    let (_, _, Change::Save { text, .. }) = &all[0].changes[0] else { panic!() };
    assert!(text.contains("RECURRENCE-ID:20260603T090000") && text.contains("DTSTART:20260603T110000"), "{text}");
    let text = text.clone();
    assert_eq!(s.events.len(), 2);
    s.show(entries(0, "a", &text));
    assert_eq!(s.events.len(), 2, "the entry read again takes the place of what the window showed");
}

#[test]
fn a_date_left_out_and_undo() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let before = series(&s);
    let mut e = before.clone();
    e.except.push(day(2));
    s.store_event(e).unwrap();
    s.store_event(before).unwrap();
    let all = steps(&s);
    let text = |i: usize| match &all[i].changes[0].2 {
        Change::Save { text, .. } => text.clone(),
        other => panic!("{other:?}"),
    };
    assert!(text(0).contains("EXDATE:20260602T090000") && !text(1).contains("EXDATE"), "{} {}", text(0), text(1));
}

/// The calendar took no change any more: "Restored" was said, nothing came back and the button was gone.
#[test]
fn an_undo_that_is_refused_says_why_and_stays_offered() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(2, "a", SERIES));
    let shown = series(&s);
    s.undo = Some(crate::Undo::Skipped(shown.clone(), day(2)));
    crate::chrome::undo(&mut s);
    assert!(s.undo_offered(), "{:?}", s.notice);
    assert_ne!(s.notice, crate::l10n::say("azcalendar-restored-event", &[("title", azul_appkit::l10n::Arg::from(shown.title.clone()))]));
    assert!(steps(&s).is_empty());
}

#[test]
fn a_deleted_event_comes_back_with_undo() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let e = series(&s);
    assert!(remove(&mut s, &e.id));
    s.events.clear();
    s.store_event(e.clone()).unwrap();
    let all = steps(&s);
    assert!(matches!(&all[0].changes[0].2, Change::Delete { seen, .. } if seen == SERIES));
    assert!(matches!(&all[1].changes[0].2, Change::Restore { text, .. } if text == SERIES));
    assert_eq!(s.events, vec![e]);
    assert!(s.data_writes.is_idle(), "no file of this device");
}

/// It was changed on the server while it was deleted here, so it is there again. A change of it now is a change of what
/// is there, and no Undo that writes the old text over it.
#[test]
fn an_event_that_came_back_by_itself_is_edited_not_undone() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let event = series(&s);
    s.events.retain(|e| e.id != event.id);
    assert!(remove(&mut s, &event.id));
    let newer = SERIES.replace("END:VEVENT", "X-FROM-THERE:1\r\nEND:VEVENT");
    s.show(entries(0, "a", &newer));
    let mut again = series(&s);
    again.title = "Another title".into();
    s.store_event(again).unwrap();
    let all = steps(&s);
    let Change::Save { seen, text, .. } = &all.last().unwrap().changes[0].2 else { panic!("{all:?}") };
    assert_eq!(seen, &newer);
    assert!(text.contains("SUMMARY:Another title") && text.contains("X-FROM-THERE:1"), "{text}");
}

#[test]
fn an_event_that_moves_is_there_before_it_goes_from_here() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    // from one server's calendar into the other one: one step, first in, then out
    let mut e = series(&s);
    e.calendar = TEAM.into();
    s.store_event(e).unwrap();
    let all = steps(&s);
    assert!(matches!(all[0].changes.as_slice(), [(_, _, Change::Still { .. }), (_, to, Change::Add { .. }), (_, from, Change::Delete { .. })] if to == TEAM && from == HOME));
    assert_eq!(s.events.len(), 1);
    // to this device: the file first
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let mut e = series(&s);
    e.calendar = String::new();
    s.store_event(e).unwrap();
    let all = steps(&s);
    let file = all[0].after[0].clone();
    assert!(file.starts_with(dir.0.join("Azlin/calendar/events")), "{}", file.display());
    assert!(!s.data_writes.is_idle());
    assert_eq!(s.events.len(), 1);
    // from this device: the file goes when the entry is there
    let mut s = with(&dir.0, Vec::new());
    let mut e = Event::create(ACCOUNT, "Tea", day(5), at(9), at(10), None).unwrap();
    s.store_event(e.clone()).unwrap();
    let _ = s.data_writes.take();
    e.calendar = HOME.into();
    s.store_event(e).unwrap();
    assert_eq!((s.events.len(), steps(&s).len()), (1, 1));
    // it does not get there: the event of this device is shown again, once
    let _words = crate::l10n::in_english();
    settle(&mut s, 1, Err(NotSaved::Later("the disk is full".into())));
    assert_ne!(s.events[0].id, ACCOUNT, "it is tried again");
    settle(&mut s, 1, Err(NotSaved::No("azdav-not-chosen".into())));
    assert_eq!((s.events.len(), s.events[0].id.as_str(), s.events[0].calendar.as_str()), (1, ACCOUNT, ""));
    assert_eq!(s.data_writes.pending(), 0, "its file stays");
}

/// While an event is on its way to or from a server, another device writes into its file: that edit is shown, and its
/// file stays.
#[test]
fn what_another_device_wrote_into_a_moving_event_stays() {
    let dir = TempDir::create();
    let _words = crate::l10n::in_english();
    let own = Event::create(ACCOUNT, "Tea", day(5), at(9), at(10), None).unwrap();
    let edited = Event { title: "Tea with Ann".into(), ..own.clone() };
    for refused in [false, true] {
        let mut s = with(&dir.0, Vec::new());
        s.store_event(own.clone()).unwrap();
        s.data_writes = WriteQueue::new();
        s.store_event(Event { calendar: HOME.into(), ..own.clone() }).unwrap();
        // A look at the folder brings it.
        s.events.push(edited.clone());
        settle(&mut s, 1, if refused { Err(NotSaved::No("azdav-not-chosen".into())) } else { Ok(Saved::Done) });
        let titles: Vec<&str> = s.events.iter().filter(|e| e.id == ACCOUNT).map(|e| e.title.as_str()).collect();
        assert_eq!((titles.as_slice(), s.data_writes.pending()), (["Tea with Ann"].as_slice(), 0), "refused {refused}");
    }
    // From the server into this device, and the server refuses.
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let mut e = series(&s);
    e.calendar = String::new();
    s.store_event(e).unwrap();
    s.data_writes = WriteQueue::new();
    s.events[0].title = "written on another device".into();
    settle(&mut s, 1, Err(NotSaved::No("azdav-changed-meanwhile".into())));
    assert_eq!((s.events.len(), s.data_writes.pending()), (1, 0));
}

/// The series with one date at another hour.
fn with_a_changed_date() -> String {
    let date = "BEGIN:VEVENT\r\nUID:s1\r\nRECURRENCE-ID:20260603T090000\r\nDTSTART:20260603T150000\r\nDTEND:20260603T160000\r\nSUMMARY:Stand-up, later\r\nEND:VEVENT\r\n";
    SERIES.replace("END:VCALENDAR", &format!("{date}END:VCALENDAR"))
}

#[test]
fn a_series_moves_with_its_changed_dates() {
    let dir = TempDir::create();
    // into another calendar of the server: the entry's own text
    let mut s = with(&dir.0, entries(0, "a", &with_a_changed_date()));
    assert_eq!(s.events.len(), 2);
    let mut e = series(&s);
    e.calendar = TEAM.into();
    e.title = "Stand-up, moved".into();
    s.store_event(e.clone()).unwrap();
    let all = steps(&s);
    let Change::Add { text, .. } = &all[0].changes[1].2 else { panic!("{all:?}") };
    for part in ["SUMMARY:Stand-up\\, moved", "X-KEEP:1", "RECURRENCE-ID:20260603T090000", "DTSTART:20260603T150000"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!s.events.iter().any(|e| e.calendar == HOME), "nothing of it is shown in the old calendar");
    // into this device: the date is an event of its own
    let mut s = with(&dir.0, entries(0, "a", &with_a_changed_date()));
    e.calendar = String::new();
    s.store_event(e).unwrap();
    assert_eq!(steps(&s)[0].after.len(), 2);
    assert!(s.events.len() == 2 && s.events.iter().all(|e| e.calendar.is_empty()));
    let later = s.events.iter().find(|e| e.repeat.is_none()).unwrap();
    assert_eq!((later.date, later.start, later.title.as_str()), (day(3), at(15), "Stand-up, later"));
    // the entry cannot go: the copies here go again
    let _words = crate::l10n::in_english();
    settle(&mut s, 1, Err(NotSaved::No("azdav-changed-meanwhile".into())));
    assert!(s.events.is_empty());
}

fn import(s: &mut CalState, calendar: usize, text: &str) {
    let _words = crate::l10n::in_english();
    s.import_calendar = calendar;
    crate::chrome::import(s, Path::new("backup.ics"), text);
}

/// Somebody opens a file with an event the server has: the server's stays as it is, and the file's becomes an event of this device.
#[test]
fn an_import_changes_and_moves_nothing_of_a_servers_calendar() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", &with_a_changed_date()));
    let before = s.events.clone();
    import(&mut s, 0, &with_a_changed_date().replace("SUMMARY:Stand-up\r\n", "SUMMARY:Stand-up, new\r\n"));
    assert_eq!(s.events[..2], before[..], "the server's two");
    assert!(steps(&s).is_empty(), "the server is sent nothing: {:?}", steps(&s));
    let [added] = &s.events[2..] else { panic!("the changed date says the same and is not added: {:#?}", s.events) };
    assert_eq!((added.title.as_str(), added.calendar.as_str(), added.uid.as_str()), ("Stand-up, new", "", ""));
    // and one of this device does not move there
    let mut s = with(&dir.0, Vec::new());
    import(&mut s, 0, SERIES);
    let _ = s.data_writes.take();
    let team = s.calendars.iter().position(|c| c.id == TEAM).unwrap();
    import(&mut s, team, SERIES);
    assert!(s.events.len() == 1 && s.events[0].calendar.is_empty() && steps(&s).is_empty());
}

/// A guest knows the number of the boss's event. His file has that number, another hour, another room and claims to be the boss's next version.
#[test]
fn a_file_of_a_stranger_changes_no_event_that_is_there() {
    let boss = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:plan@boss.example\r\nORGANIZER:mailto:boss@boss.example\r\nSEQUENCE:1\r\n\
        DTSTART:20260602T090000\r\nDTEND:20260602T100000\r\nSUMMARY:Planning\r\nX-AZCAL-MEETING:azlin://meet/a2h859hyqkfaa11nhzxfh3gd7f\r\n\
        X-AZCAL-MEETING-SERVER:https://meet.boss.example\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let next = boss.replace("SEQUENCE:1", "SEQUENCE:2").replace("T09", "T11").replace("T10", "T12").replace("meet.boss", "meet.guest");
    let dir = TempDir::create();
    let mut s = with(&dir.0, Vec::new());
    for guests in [next.clone(), next.replace("boss@boss.example", "guest@guest.example")] {
        s.events.clear();
        import(&mut s, 0, boss);
        let before = s.events.clone();
        assert_eq!(before.len(), 1);
        import(&mut s, 0, &guests);
        assert_eq!(s.events[..1], before[..], "the boss's stays");
        assert_eq!((s.events.len(), s.events[1].start), (2, at(11)));
        assert!(s.io_message.contains("1 event differs from the one you have"), "{}", s.io_message);
        // both files once more: they are there
        import(&mut s, 0, boss);
        import(&mut s, 0, &guests);
        assert_eq!(s.events.len(), 2);
        assert!(!s.io_failed && s.io_message.contains("1 were there already"), "{}", s.io_message);
    }
}

/// The list of calendars gets longer while a page names one of them by its place.
#[test]
fn the_calendar_that_was_chosen_stays_chosen() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, Vec::new());
    s.calendars.push(Calendar { id: event::new_event_id(), name: "Family".into(), colour: Colour::Teal });
    s.import_calendar = s.calendars.len() - 1;
    s.export_calendar = s.calendars.len();
    s.show(Vec::new());
    assert_eq!(s.calendars[s.import_calendar].name, "Family");
    assert_eq!(s.export_calendar, s.calendars.len(), "all of them");
}

#[test]
fn a_calendar_that_is_read_only_takes_nothing() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(2, "a", SERIES));
    let mut e = series(&s);
    e.title = "Mine".into();
    assert!(s.store_event(e.clone()).is_err());
    assert_eq!(series(&s).title, "Stand-up");
    e.id = event::new_event_id();
    assert!(s.store_event(e).is_err(), "nor a new one");
    assert!(steps(&s).is_empty());
}

/// The editor is open, a sync brings a new title: what the editor saves does not put the old title back.
#[test]
fn an_open_editor_saves_against_the_version_it_was_opened_from() {
    let dir = TempDir::create();
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    let mut e = series(&s);
    s.editor = Some(crate::editor::EditorForm::from_event(1, &e));
    let newer = SERIES.replace("Stand-up", "Stand-up, new");
    s.show(entries(0, "a", &newer));
    s.show(entries(0, "a", &newer));
    e.location = "Hall".into();
    s.store_event(e).unwrap();
    let all = steps(&s);
    let (_, _, Change::Save { seen, text, .. }) = &all[0].changes[0] else { panic!() };
    assert_eq!(seen, SERIES);
    assert!(text.contains("LOCATION:Hall") && text.contains("SUMMARY:Stand-up\r\n"), "the entry's own merge brings the title: {text}");
}

/// Another event is deleted while the editor is open: what the editor was filled from is still known.
#[test]
fn a_change_of_another_event_does_not_touch_the_open_editor() {
    let dir = TempDir::create();
    let tea = SERIES.replace("UID:s1", "UID:t1").replace("Stand-up", "Tea").replace("RRULE:FREQ=DAILY;COUNT=5\r\n", "");
    let both = |text: &str| entries(0, "a", text).into_iter().chain(entries(0, "b", &tea)).collect::<Vec<_>>();
    let mut s = with(&dir.0, both(SERIES));
    let mut e = series(&s);
    s.editor = Some(crate::editor::EditorForm::from_event(1, &e));
    s.show(both(&SERIES.replace("T090000", "T110000").replace("T100000", "T120000")));
    let other = s.events.iter().find(|e| e.title == "Tea").unwrap().id.clone();
    assert!(remove(&mut s, &other));
    e.location = "Hall".into();
    s.store_event(e.clone()).unwrap();
    let last = steps(&s).pop().unwrap();
    assert!(matches!(&last.changes[0].2, Change::Save { seen, .. } if seen == SERIES), "{last:?}");
    // the editor is closed and opened again: now it is filled from what is shown
    s.from_server.forget_base();
    e = series(&s);
    e.location = "Room".into();
    s.store_event(e).unwrap();
    let last = steps(&s).pop().unwrap();
    assert!(matches!(&last.changes[0].2, Change::Save { seen, .. } if seen != SERIES), "{last:?}");
}

/// Whoever may write into a shared calendar could name any address there, or the meeting server set here: this app registers
/// only links this person's devices made.
#[test]
fn a_strangers_pending_link_makes_the_app_call_nobody() {
    let dir = TempDir::create();
    let ours = "https://meet.example.org";
    let link = "X-AZCAL-MEETING:azlin://meet/a2h859hyqkfaa11nhzxfh3gd7f\r\nX-AZCAL-MEETING-PENDING:1\r\n";
    let with_server = |server: &str| SERIES.replacen("END:VEVENT", &format!("{link}X-AZCAL-MEETING-SERVER:{server}\r\nEND:VEVENT"), 1);
    for server in ["http://192.168.0.1:8080", ours] {
        let mut s = with(&dir.0, entries(0, "a", &with_server(server)));
        s.server = ours.into();
        assert!(s.events.iter().any(|e| e.meeting.as_ref().is_some_and(|m| m.pending)), "the event says so");
        assert_eq!(s.pending_links(), 0, "{server}");
        // a change of something else does not make it ours
        let mut e = series(&s);
        e.title = "Another".into();
        s.store_event(e).unwrap();
        assert_eq!(s.pending_links(), 0, "{server}");
    }
    // one made here, also after the next start
    let mut s = with(&dir.0, entries(0, "a", SERIES));
    s.server = ours.into();
    let mut e = series(&s);
    e.meeting = crate::new_meeting(ours);
    s.store_event(e).unwrap();
    assert_eq!(s.pending_links(), 1);
    let writes = s.data_writes.take().unwrap();
    let azul_pim::write_queue::Write::Put { key, bytes } = &writes[0] else { panic!("{writes:?}") };
    let file = dir.0.join("Azlin/calendar").join(key);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, bytes).unwrap();
    assert_eq!(state(&dir.0).from_server.own_links, s.from_server.own_links);
}
