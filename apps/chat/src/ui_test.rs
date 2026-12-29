use super::*;

#[test]
fn a_record_is_never_written_with_the_time_of_the_one_before() {
    assert_eq!(next_stamp(100, 0), 100, "the clock when it moved on");
    assert_eq!(next_stamp(100, 100), 101, "a second record in the same tick of the clock is a tick later");
    assert_eq!(next_stamp(100, 250), 251, "a clock that went back (or a fixed one) does not date a record before the last");
    assert_eq!(next_stamp(7, u64::MAX), u64::MAX, "the end of the range does not wrap");
}

#[test]
fn a_window_that_starts_without_a_key_is_locked_and_the_keyring_is_not_asked() {
    let mut app = ChatApp::new(RefAny::new(()), &AppArgs::default());
    app.kept = false;
    assert!(app.waits_for_key() && !app.locked(), "a first start has nothing to unlock");
    app.kept = true;
    assert!(app.locked(), "the start shows the Unlock view: the device's key is not read");
    assert!(!app.gate.is_open(), "nothing opened the gate in front of the keyring");
    assert!(app.gate.admit("get").is_err(), "a read of the keyring would be refused");
    assert_eq!((app.gate.admitted(), app.gate.refused()), (0, 1));
    let sample = ChatApp::new(RefAny::new(()), &AppArgs { sample: true, ..AppArgs::default() });
    assert!(!sample.locked(), "a sample run has no key to wait for");
}

/// The app with the sample's conversations and no window.
fn sample_app() -> ChatApp {
    let mut app = ChatApp::new(RefAny::new(()), &AppArgs { sample: true, ..AppArgs::default() });
    load_sample(&mut app);
    app
}

/// Another conversation than the open one, with a message to edit or answer in the open one.
fn another(app: &ChatApp) -> String {
    let open = app.current.clone();
    app.index.spaces.iter().map(|sp| sp.id.clone()).find(|id| Some(id) != open.as_ref()).expect("the sample has more than one")
}

#[test]
fn a_half_typed_message_is_there_again_when_the_conversation_is_opened_again() {
    let mut app = sample_app();
    let (first, second) = (app.current.clone().expect("open"), another(&app));
    app.draft = String::from("half a sen");
    app.open(&second);
    assert_eq!(app.draft, "", "the other conversation has its own field");
    app.draft = String::from("   ");
    app.open(&first);
    assert_eq!(app.draft, "half a sen");
    assert!(app.fields_changed, "the live field is set to it");
    app.open(&first);
    assert_eq!(app.draft, "half a sen", "a second click on the row loses nothing");
    app.open(&second);
    assert_eq!(app.draft, "", "blanks are no draft");
}

#[test]
fn an_answer_begun_in_one_thread_never_stands_in_another() {
    let mut app = sample_app();
    app.show_thread(Some(String::from("m1")));
    app.thread_draft = String::from("for the first");
    app.show_thread(Some(String::from("m2")));
    assert_eq!(app.thread_draft, "");
    app.show_thread(None);
    app.show_thread(Some(String::from("m1")));
    assert_eq!(app.thread_draft, "for the first");
}

#[test]
fn an_edit_gives_the_composer_back_what_was_typed_before_it() {
    let mut app = sample_app();
    app.draft = String::from("typed before");
    actions::begin_edit(&mut app, "m1", "the old text");
    actions::begin_edit(&mut app, "m2", "another old text");
    assert_eq!(app.draft, "another old text");
    app.end_edit();
    assert_eq!((app.draft.as_str(), app.editing.is_none()), ("typed before", true));
    app.end_edit();
    assert_eq!(app.draft, "typed before", "without an edit nothing ends");
}

#[test]
fn a_message_past_the_limit_is_not_cut_and_not_sent() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    let listed = app.current_log().map_or(0, Log::len);
    app.draft = "x".repeat(limits::MAX_MESSAGE_BYTES + 1);
    actions::send_draft(&mut app);
    assert_eq!(app.current_log().map_or(0, Log::len), listed);
    assert_eq!(app.draft.len(), limits::MAX_MESSAGE_BYTES + 1, "the text stays in the field");
    assert!(!app.notice.is_empty(), "the notice says why");
    app.draft = String::from("short enough");
    actions::send_draft(&mut app);
    assert_eq!(app.current_log().map_or(0, Log::len), listed + 1);
    assert_eq!(app.draft, "");
}

#[test]
fn an_opened_conversation_counts_nothing_as_new_and_its_line_stays_until_it_is_left() {
    let mut app = sample_app();
    let unread = |app: &ChatApp, id: &str| {
        let read = app.index.find(id).map(|sp| sp.read.clone()).unwrap_or_default();
        app.logs.get(id).map_or(0, |l| l.unread(&read, &app.me).count)
    };
    let new = app
        .index
        .spaces
        .iter()
        .map(|sp| sp.id.clone())
        .find(|id| Some(id) != app.current.as_ref() && unread(&app, id) > 0)
        .expect("the sample has an unread conversation");
    let line = app.index.find(&new).map(|sp| sp.read.clone()).expect("listed");
    app.open(&new);
    assert_eq!(unread(&app, &new), 0, "it is on the screen: a restart does not count it again");
    assert_eq!(app.read_marker(), line, "the line of the new messages stands where the person had read to");
    app.mark_read();
    assert_ne!(app.read_marker(), line);
}

#[test]
fn a_new_message_scrolls_only_a_list_that_stands_at_its_end() {
    let mut app = sample_app();
    let room = app.current.clone().expect("open");
    app.scroll = None;
    let before = app.read_marker();
    crate::engine::follow(&mut app, true, false);
    assert_eq!((app.scroll.clone(), app.read_marker()), (None, before.clone()), "the person reads further up");
    crate::engine::follow(&mut app, false, true);
    assert_eq!(app.scroll, None, "the window is behind another one");
    crate::engine::follow(&mut app, true, true);
    assert_eq!(app.scroll, Some(ScrollTo::End));
    assert!(app.is_reading(&room, true));
    assert!(!app.is_reading(&room, false), "a window behind another one announces the message");
    app.reading = Reading::Storage;
    assert!(!app.is_reading(&room, true), "another screen stands in front of the conversation");
    assert!(at_end(0.0, 0.0) && at_end(950.0, 1000.0));
    assert!(!at_end(500.0, 1000.0));
}

#[test]
fn a_search_hit_past_the_listed_messages_brings_the_older_ones() {
    let mut app = sample_app();
    let ids: Vec<String> = app.current_log().map(|l| l.top_level(limits::MAX_LISTED).iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    app.at_end = true;
    actions::show_row(&mut app, &ids[0]);
    assert!(!app.at_end && !app.win.follows, "the list no longer stands at its end");
    assert_eq!(app.win.first, 0, "the row is built");
    assert_eq!(app.scroll, Some(ScrollTo::Row(0)));
    app.scroll = None;
    actions::show_row(&mut app, "no such message");
    assert_eq!(app.scroll, None);
}

#[test]
fn the_column_of_a_team_and_the_direct_messages_hold_different_rows() {
    let app = sample_app();
    let facts = Facts::of(&app);
    let titles = |team: Option<&str>| facts.column(team).map(|r| r.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(app.team.as_deref()), vec!["general", "design", "releases", "random"]);
    assert_eq!(titles(None), vec!["Mika", "Anna", "Chiara, Dmitri", "Bernd"]);
    assert_eq!(facts.unread_in(None), (3, 3), "a request and two words of Anna");
    assert_eq!(facts.rows.len(), app.index.spaces.len(), "every conversation is in a column");
}

#[test]
fn a_new_team_has_a_first_channel_and_a_channel_and_a_voice_channel_join_it() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    let make = |app: &mut ChatApp, kind: NewKind, name: &str| {
        app.reading = Reading::New(NewForm { name: name.to_string(), ..NewForm::of(kind) });
        actions::create(app);
    };
    make(&mut app, NewKind::Team, "Garden");
    let team = app.current_team().cloned().expect("the new team is shown");
    assert_eq!(team.name, "Garden");
    make(&mut app, NewKind::Channel, "#seeds");
    make(&mut app, NewKind::Voice, "Shed");
    let names: Vec<String> = app.index.channels_of(&team.id).iter().map(|sp| sp.title.clone()).collect();
    assert_eq!(names, vec!["general", "seeds"]);
    assert_eq!(app.current_team().map(|t| t.voice.len()), Some(1));
    let link = app.current_team().and_then(|t| t.voice.first().map(|v| v.link.clone())).expect("a link");
    assert!(azul_chat_core::space::read_meet_link(&link).is_some(), "{link}");
    // somebody else who reads the home gets the same team
    let mut theirs = Index::default();
    theirs.put(Space::new(&team.id, SpaceKind::Channel, ""));
    theirs.take_places(&team.id, app.logs[&team.id].places());
    assert_eq!(theirs.channels_of(&team.id).len(), 2);
    let spaces = app.index.spaces.len();
    app.over = Over::Leave(team.id.clone());
    actions::leave(&mut app, &team.id);
    assert_eq!((app.index.spaces.len(), app.index.team(&team.id).is_none()), (spaces - 2, true));
    assert!(app.current.is_some(), "another conversation is open");
}

/// "Delete channel" of one member erased what every other member kept of it.
#[test]
fn a_channel_somebody_else_deletes_leaves_the_team_and_keeps_its_messages() {
    use azul_room_core::entry::place;

    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    let make = |app: &mut ChatApp, kind: NewKind, name: &str| {
        app.reading = Reading::New(NewForm { name: name.to_string(), ..NewForm::of(kind) });
        actions::create(app);
        app.current.clone().expect("it is open")
    };
    let home = make(&mut app, NewKind::Team, "Garden");
    let empty = make(&mut app, NewKind::Channel, "empty");
    let seeds = make(&mut app, NewKind::Channel, "seeds");
    app.write(Entry::message("Peas are in", None, 0)).expect("written");
    let taken_away = |app: &mut ChatApp, room: &str| {
        let link = app.index.find(room).map(|sp| sp.link.clone()).expect("a channel");
        let mut entry = Entry::place(place::TEXT, "", "", Some(&link), false, 0);
        entry.ts = app.last_stamp + 1;
        app.last_stamp = entry.ts;
        let record = Record { id: format!("off-{room}"), sender: String::from("dev-bernd"), entry };
        app.logs.get_mut(&home).expect("the home").apply(&record);
        crate::engine::take_places(app, &home);
    };
    app.notice.clear();
    taken_away(&mut app, &empty);
    assert!(app.index.find(&empty).is_none(), "nothing was said in it");
    assert_eq!((app.current.as_deref(), app.notice.as_str()), (Some(seeds.as_str()), ""));
    taken_away(&mut app, &seeds);
    assert_eq!(app.index.find(&seeds).map(|sp| (sp.team.as_str(), sp.title.as_str())), Some(("", "seeds")));
    assert_eq!(app.logs.get(&seeds).map(Log::len), Some(1));
    assert_eq!((app.current.as_deref(), app.team.as_deref()), (Some(seeds.as_str()), None), "it goes on outside the team");
    assert!(app.notice.contains("seeds"));
    app.open(&home);
    // the one who deletes it asked for it
    let own = make(&mut app, NewKind::Channel, "own");
    app.write(Entry::message("Beans too", None, 0)).expect("written");
    actions::remove_channel(&mut app, &own);
    assert!(app.index.find(&own).is_none() && !app.logs.contains_key(&own));
    assert_eq!(app.current.as_deref(), Some(home.as_str()));
}

/// A device keeps at most so many conversations up to date. What was written into another one was listed and never sent.
#[test]
fn what_is_written_into_a_conversation_that_is_not_live_goes_out_once_it_is() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    app.identity = Identity::generate().ok();
    app.net = Net::new("http://meet.test");
    let make = |app: &mut ChatApp, kind: NewKind, name: &str| {
        // the one touched the longest time ago is let go
        app.fixed_now = app.fixed_now.map(|now| now + 1);
        app.reading = Reading::New(NewForm { name: name.to_string(), ..NewForm::of(kind) });
        actions::create(app);
        app.current.clone().expect("it is open")
    };
    let home = make(&mut app, NewKind::Team, "Garden");
    assert!(app.net.is_live(&home));
    app.team = None;
    for i in 0..limits::MAX_LIVE_ROOMS {
        make(&mut app, NewKind::Channel, &format!("loose {i}"));
        app.team = None;
    }
    assert!(!app.net.is_live(&home), "the others pushed it out");
    let id = app.write_in(&home, Entry::message("Peas are in", None, 0)).expect("written");
    let waits = |app: &ChatApp, room: &str, id: &str| app.unsent.get(room).is_some_and(|all| all.iter().any(|r| r.id == id));
    assert!(waits(&app, &home, &id), "it is said not to be sent");
    crate::engine::settle_unsent(&mut app, &home);
    assert!(waits(&app, &home, &id));
    // a new channel is told through the home: it is live again, and what waited is on its way
    app.team = Some(home.clone());
    make(&mut app, NewKind::Channel, "seeds");
    assert!(app.net.is_live(&home));
    let told = app.unsent.get(&home).map(|all| all.iter().filter(|r| r.entry.title == "seeds").count());
    assert_eq!(told, Some(1), "the others will hear of the channel");
    assert!(waits(&app, &home, &id));
    // without a service nothing is said to wait
    app.net = Net::new("");
    let kept = app.write_in(&home, Entry::message("Only here", None, 0)).expect("written");
    assert!(!waits(&app, &home, &kept));
}

#[test]
fn a_stranger_whose_request_waits_is_not_told_that_anybody_is_here() {
    let mut app = sample_app();
    let request = app.index.spaces.iter().find(|sp| sp.state == SpaceState::Request).map(|sp| sp.id.clone()).expect("the sample has a request");
    let open = app.index.spaces.iter().find(|sp| sp.state == SpaceState::Active).map(|sp| sp.id.clone()).expect("and conversations");
    let faces = |app: &ChatApp, room: &str| app.logs.get(room).and_then(|l| l.places().face(&app.me)).map(str::to_string);
    let before = faces(&app, &request);
    app.own_face = Some(azul_pim::data_uri::encode_base64(b"another picture"));
    crate::face::tell(&mut app, &request);
    crate::face::tell(&mut app, &open);
    assert_eq!(faces(&app, &request), before);
    assert_eq!(faces(&app, &open), app.own_face);
}

#[test]
fn a_blocked_person_is_not_heard_in_a_channel_and_is_again_when_unblocked() {
    let mut app = sample_app();
    let listed = |app: &ChatApp| app.current_log().map_or(0, |l| l.top_level(limits::MAX_LISTED).len());
    let before = listed(&app);
    app.typing.push((app.current.clone().expect("open"), String::from("dev-bernd"), u64::MAX));
    assert_eq!(app.who_types(), vec!["Bernd"]);
    app.index.block("dev-bernd");
    app.prepare();
    assert!(listed(&app) < before);
    assert!(app.who_types().is_empty());
    actions::unblock(&mut app, "dev-bernd");
    app.prepare();
    assert_eq!(listed(&app), before);
    let direct = app.index.spaces.iter().find(|sp| sp.kind == SpaceKind::Direct && sp.people.iter().any(|p| p.device == "dev-bernd"));
    assert_eq!(direct.map(|sp| sp.state), Some(SpaceState::Active), "the direct message is back too");
}

#[test]
fn a_long_list_builds_some_dozen_rows_however_long_it_is() {
    let mut app = sample_app();
    assert_eq!(crate::e2e_ops::fill(&mut app, 10_000, false).map(|n| n > 10_000), Some(true));
    app.prepare();
    assert!(app.win.end - app.win.first <= crate::list_window::MOST);
    assert!(app.win.top > 100_000.0, "the room over the rows stands for the others");
}

#[test]
fn the_menu_of_a_message_offers_what_its_writer_may_do() {
    use crate::{over::MenuOf, ui_over::keys_of};
    let app = sample_app();
    let id_of = |mine: bool| {
        app.current_log().and_then(|l| l.messages().find(|m| (m.sender == app.me) == mine && !m.deleted && !m.text.is_empty()).map(|m| m.id.clone()))
    };
    let mine = keys_of(&app, &MenuOf::Message(id_of(true).expect("mine")));
    let theirs = keys_of(&app, &MenuOf::Message(id_of(false).expect("theirs")));
    assert!(mine.contains(&"azchat-tool-edit") && mine.contains(&"azchat-tool-delete") && !mine.contains(&"azchat-tool-report"));
    assert!(theirs.contains(&"azchat-tool-report") && !theirs.contains(&"azchat-tool-edit"));
    let team = keys_of(&app, &MenuOf::Team);
    for key in ["azchat-invite", "azchat-new-channel", "azchat-new-voice", "azchat-mark-read", "azchat-leave-team"] {
        assert!(team.contains(&key), "{key}");
    }
    assert!(keys_of(&app, &MenuOf::Me).contains(&"azchat-storage-title"));
    assert!(keys_of(&app, &MenuOf::Person(String::from("dev-anna"))).contains(&"azchat-block"));
}

#[test]
fn up_edits_the_last_message_only_when_nothing_is_typed() {
    use crate::ui_composer::edit_last;
    let mut app = sample_app();
    app.draft = String::from("half");
    assert!(!edit_last(&mut app), "the caret goes up in the text");
    app.draft.clear();
    assert!(edit_last(&mut app));
    let last = app.current_log().and_then(|l| l.last_own(&app.me)).map(|m| m.id.clone());
    assert_eq!((app.editing.clone(), app.draft.is_empty()), (last, false));
    assert!(!edit_last(&mut app), "one at a time");
}

#[test]
fn the_jump_field_lights_one_row_after_the_other() {
    use crate::ui_over::light_row;
    let mut app = sample_app();
    app.over = Over::Jump { query: String::from("e"), row: 0 };
    assert!(light_row(&mut app, true));
    assert!(matches!(app.over, Over::Jump { row: 1, .. }));
    assert!(light_row(&mut app, false) && !light_row(&mut app, false), "the first is the first");
    for _ in 0..20 {
        light_row(&mut app, true);
    }
    assert!(matches!(&app.over, Over::Jump { row, .. } if *row < 9), "it stays among the rows that are shown");
}

/// "Message" on a person made a conversation they never heard of: only the link brings them in, so it is on the screen.
#[test]
fn a_new_direct_message_ends_with_the_link_to_send() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    actions::write_to(&mut app, "dev-elif");
    assert_eq!(app.current_space().map(|sp| sp.kind), Some(SpaceKind::Direct));
    assert!(matches!(app.reading, Reading::Members) && actions::invite_link(&app).is_some());
    // the conversation that is there already opens without it
    app.reading = Reading::Conversation;
    actions::write_to(&mut app, "dev-anna");
    assert!(matches!(app.reading, Reading::Conversation));
}

/// The bar of a stranger's request stood over a blocked person's messages: its Delete took the conversation away without a question.
#[test]
fn only_a_request_is_thrown_away_by_the_bar_of_a_request() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    let request = app.index.spaces.iter().find(|sp| sp.state == SpaceState::Request).map(|sp| sp.id.clone()).expect("the sample has a request");
    app.open(&request);
    assert_eq!(actions::open_request(&app), Some(request));
    actions::write_to(&mut app, "dev-anna");
    app.index.block("dev-anna");
    assert_eq!(app.current_space().map(|sp| sp.state), Some(SpaceState::Blocked));
    assert_eq!(actions::open_request(&app), None);
}

#[test]
fn what_came_below_while_the_person_read_further_up_stays_new_when_they_leave() {
    let mut app = sample_app();
    let (left, other) = (app.current.clone().expect("open"), another(&app));
    let ts = app.current_log().map_or(0, |l| l.marker_at_end(app.now_ms()).ts) + 1;
    let record = Record { id: String::from("late"), sender: String::from("dev-anna"), entry: Entry::message("Down here", None, ts) };
    let unread = |app: &ChatApp| app.logs[&left].unread(&app.index.find(&left).expect("listed").read, &app.me).count;
    let before = unread(&app);
    app.logs.get_mut(&left).expect("its log").apply(&record);
    app.at_end = false;
    app.leave_behind();
    app.open(&other);
    assert_eq!(unread(&app), before + 1);
    app.open(&left);
    app.leave_behind();
    assert_eq!(unread(&app), 0, "at the end it is read");
}

#[test]
fn escape_closes_a_dialog_before_the_edit_under_it() {
    let _words = crate::l10n::in_english();
    let mut app = sample_app();
    app.draft = String::from("half a word");
    actions::begin_edit(&mut app, "m", "the message");
    app.draft = String::from("the message, longer");
    app.reading = Reading::Join(String::new());
    actions::escape(&mut app, false);
    assert!(matches!(app.reading, Reading::Conversation) && app.editing.is_some());
    assert_eq!(app.draft, "the message, longer");
    actions::escape(&mut app, false);
    assert_eq!((app.editing.is_none(), app.draft.as_str()), (true, "half a word"));
}

#[test]
fn a_report_says_who_wrote_what_where_and_why() {
    let _words = crate::l10n::in_english();
    let app = sample_app();
    let (message, sender, text) = {
        let log = app.current_log().expect("an open conversation");
        let m = log.messages().find(|m| m.sender != app.me && !m.text.is_empty()).expect("a message of somebody else");
        (m.id.clone(), m.sender.clone(), m.text.clone())
    };
    let report = crate::actions::report_of(&app, &ReportForm { message: message.clone(), sender: sender.clone(), reason: 1, block: false });
    assert_eq!((report.app, report.person.as_str(), report.message.as_str(), report.text.as_str()), ("AzChat", sender.as_str(), message.as_str(), text.as_str()));
    assert_eq!(Some(report.room.as_str()), app.current.as_deref());
    assert!(!report.name.is_empty() && !report.reason.starts_with("azchat-"), "{report:?}");
    assert!(azul_appkit::abuse::link(&report).starts_with("mailto:abuse@azlin.io?"));
}
