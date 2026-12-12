use super::*;

fn room(title: &str, chat: bool, unread: usize, selected: bool) -> RoomEntry {
    RoomEntry {
        title: title.to_string(),
        chat,
        unread,
        selected,
        detail: String::new(),
    }
}

fn person(name: &str, presence: Option<Presence>) -> PersonEntry {
    PersonEntry {
        name: name.to_string(),
        presence,
        detail: String::new(),
    }
}

fn input<'a>(rooms: &'a [RoomEntry], people: &'a [PersonEntry]) -> NavInput<'a> {
    NavInput {
        rooms,
        people,
        rooms_title: String::from("Rooms"),
        people_title: String::from("People"),
        no_rooms: String::from("None yet."),
    }
}

#[test]
fn every_tag_names_what_it_stands_for_and_back() {
    for target in [NavTarget::Room(0), NavTarget::Room(199), NavTarget::Person(0), NavTarget::Person(7)] {
        assert_eq!(target_of(tag_of(target)), Some(target), "{target:?}");
    }
    assert_eq!(target_of(0), None);
    assert_eq!(target_of(999), None);
}

#[test]
fn the_rooms_come_first_with_their_kind_unread_count_and_selection() {
    let rooms = vec![room("Release night", false, 2, true), room("Design", true, 0, false)];
    let sections = plan(&input(&rooms, &[]));
    assert_eq!(sections.len(), 1, "no people, no section for them");
    let rows = &sections[0].rows;
    assert_eq!((rows[0].icon, rows[0].badge.as_str(), rows[0].selected), ("videocam", "2", true));
    assert_eq!((rows[1].icon, rows[1].badge.as_str(), rows[1].selected), ("forum", "", false));
    assert_eq!(target_of(rows[1].tag), Some(NavTarget::Room(1)));
}

#[test]
fn the_rail_shows_the_open_room_and_the_rooms_with_unread_messages_only() {
    let rooms = vec![
        room("Release night", false, 2, false),
        room("Design", true, 0, true),
        room("Support", true, 0, false),
        room("Archive", true, 0, false),
    ];
    let rows = &plan(&input(&rooms, &[]))[0].rows;
    let on_rail: Vec<bool> = rows.iter().map(|r| r.in_rail).collect();
    assert_eq!(on_rail, vec![true, true, false, false]);
}

#[test]
fn the_rail_has_room_for_six_rooms_however_many_have_unread_messages() {
    let rooms: Vec<RoomEntry> = (0..20).map(|i| room(&format!("R{i}"), true, 1, false)).collect();
    let rows = &plan(&input(&rooms, &[]))[0].rows;
    assert_eq!(rows.iter().filter(|r| r.in_rail).count(), MAX_RAIL_ROOMS);
    assert!(rows.iter().take(MAX_RAIL_ROOMS).all(|r| r.in_rail), "the first ones, in the list's order");
}

#[test]
fn the_people_of_the_room_are_a_section_of_their_own_with_who_is_here_and_never_in_the_rail() {
    let rooms = vec![room("Design", true, 0, true)];
    let people = vec![person("Anna", Some(Presence::Here)), person("Bernd", Some(Presence::Connecting)), person("Carla", None)];
    let sections = plan(&input(&rooms, &people));
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[1].title, "People");
    let presence: Vec<_> = sections[1].rows.iter().map(|r| r.presence).collect();
    assert_eq!(presence, vec![Some(Presence::Here), Some(Presence::Connecting), None]);
    assert!(sections[1].rows.iter().all(|r| r.icon == "person" && !r.in_rail));
    assert_eq!(target_of(sections[1].rows[2].tag), Some(NavTarget::Person(2)));
}

#[test]
fn a_badge_holds_up_to_99_and_says_more_beyond() {
    assert_eq!(unread_badge(0), "");
    assert_eq!(unread_badge(1), "1");
    assert_eq!(unread_badge(99), "99");
    assert_eq!(unread_badge(100), "99+");
    assert_eq!(unread_badge(usize::MAX), "99+");
}

#[test]
fn more_rooms_than_the_cap_are_left_out_and_counted() {
    let rooms: Vec<RoomEntry> = (0..MAX_ROOM_ROWS + 5).map(|i| room(&format!("R{i}"), true, 0, false)).collect();
    let sections = plan(&input(&rooms, &[]));
    assert_eq!(sections[0].rows.len(), MAX_ROOM_ROWS);
    assert_eq!(rooms_left_out(rooms.len()), 5);
    assert_eq!(rooms_left_out(3), 0);
}

fn at(at: Where, mic: bool, cam: bool, sharing: bool) -> Vec<QuickPlan> {
    quick_plan(QuickInput { at, mic, cam, sharing })
}

#[test]
fn the_rail_follows_where_the_user_is_and_ends_with_what_is_most_used() {
    let start = at(Where::Start, false, false, false);
    assert_eq!(start.iter().map(|q| q.quick).collect::<Vec<_>>(), vec![Quick::NewChat, Quick::NewMeeting]);
    let room = at(Where::Room { can_call: true }, false, false, false);
    assert_eq!(room.last().map(|q| (q.quick, q.state)), Some((Quick::JoinCall, QuickState::Plain)));
    let outsider = at(Where::Room { can_call: false }, false, false, false);
    assert_eq!(outsider.last().map(|q| q.state), Some(QuickState::Disabled), "a device that is no member cannot call");
    let waiting = at(Where::Waiting, true, false, false);
    assert_eq!(waiting.iter().map(|q| q.quick).collect::<Vec<_>>(), vec![Quick::Camera, Quick::Mic]);
    let call = at(Where::Call, true, true, false);
    assert_eq!(
        call.iter().map(|q| q.quick).collect::<Vec<_>>(),
        vec![Quick::Leave, Quick::Share, Quick::Camera, Quick::Mic],
        "the microphone is nearest the thumb"
    );
}

#[test]
fn a_device_button_says_what_a_tap_does_and_is_lit_while_it_is_on() {
    let call = at(Where::Call, true, false, true);
    let find = |q: Quick| call.iter().find(|p| p.quick == q).copied().unwrap();
    assert_eq!((find(Quick::Mic).state, find(Quick::Mic).icon, find(Quick::Mic).label), (QuickState::On, "mic", "azmeet-mute"));
    assert_eq!((find(Quick::Camera).state, find(Quick::Camera).icon), (QuickState::Off, "videocam_off"));
    assert_eq!(find(Quick::Camera).label, "azmeet-start-video");
    assert_eq!((find(Quick::Share).state, find(Quick::Share).label), (QuickState::On, "azmeet-stop-sharing"));
    assert_eq!(find(Quick::Leave).state, QuickState::Plain);
}

#[test]
fn every_button_has_a_tag_that_comes_back() {
    for q in [Quick::NewChat, Quick::NewMeeting, Quick::JoinCall, Quick::Mic, Quick::Camera, Quick::Share, Quick::Leave] {
        assert_eq!(quick_of(quick_tag(q)), Some(q), "{q:?}");
    }
    assert_eq!(quick_of(7), None);
}

fn sample(direct: bool, rtt_ms: f64) -> PathSample {
    PathSample { direct, rtt_ms }
}

#[test]
fn a_direct_short_connection_is_whole_and_a_relayed_slow_one_is_worth_little() {
    assert_eq!(path_score(sample(true, 20.0)), 100);
    assert_eq!(path_score(sample(true, 150.0)), 85);
    assert_eq!(path_score(sample(true, 900.0)), 60);
    assert_eq!(path_score(sample(false, 100.0)), 60);
    assert_eq!(path_score(sample(false, 250.0)), 45);
    assert_eq!(path_score(sample(false, 2_000.0)), 25);
    // a number that is no round trip counts as a very slow one
    assert_eq!(path_score(sample(true, f64::NAN)), 60);
    assert_eq!(path_score(sample(false, -1.0)), 25);
}

#[test]
fn in_a_call_the_link_is_the_mean_of_its_connections_else_the_servers_answer() {
    let call = link_strength(&[sample(true, 20.0), sample(false, 100.0)], ServerState::Silent);
    assert_eq!((call.percent, call.tone), (80, Tone::Good), "100 and 60");
    let weak = link_strength(&[sample(false, 500.0)], ServerState::Answering);
    assert_eq!((weak.percent, weak.tone), (25, Tone::Danger));
    let middling = link_strength(&[sample(false, 250.0)], ServerState::Answering);
    assert_eq!((middling.percent, middling.tone), (45, Tone::Warning));
    assert_eq!(link_strength(&[], ServerState::Answering), Strength { percent: 100, tone: Tone::Good });
    assert_eq!(link_strength(&[], ServerState::Asking).tone, Tone::Busy);
    assert_eq!(link_strength(&[], ServerState::Silent), Strength { percent: 0, tone: Tone::Danger });
    assert_eq!(link_strength(&[], ServerState::Unset).tone, Tone::Warning);
}

#[test]
fn a_battery_is_fine_while_it_charges_and_a_warning_when_it_runs_low() {
    assert_eq!(battery_tone(71, false, false), Tone::Good);
    assert_eq!(battery_tone(29, false, false), Tone::Warning);
    assert_eq!(battery_tone(14, false, false), Tone::Danger);
    assert_eq!(battery_tone(5, true, false), Tone::Good, "plugged in");
    assert_eq!(battery_tone(80, false, true), Tone::Warning, "low power mode");
}

#[test]
fn no_rooms_is_said_in_a_line_that_names_no_target() {
    let sections = plan(&input(&[], &[]));
    assert_eq!(sections.len(), 1);
    let rows = &sections[0].rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "None yet.");
    assert_eq!(target_of(rows[0].tag), None, "a press on it opens nothing");
    assert!(!rows[0].in_rail && !rows[0].selected && rows[0].badge.is_empty());
    // with a room there is no such line
    let rooms = vec![room("Design", true, 0, false)];
    assert_eq!(plan(&input(&rooms, &[]))[0].rows.len(), 1);
    assert_eq!(plan(&input(&rooms, &[]))[0].rows[0].label, "Design");
}
