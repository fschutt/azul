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
    let app = ChatApp::new(RefAny::new(()), &AppArgs::default());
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
    app.visible = 1;
    actions::show_row(&mut app, &ids[0]);
    assert!(app.visible >= ids.len());
    assert_eq!(app.scroll, Some(ScrollTo::Row(0)));
    app.scroll = None;
    actions::show_row(&mut app, "no such message");
    assert_eq!(app.scroll, None);
}
