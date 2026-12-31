use super::*;
use crate::{
    alert::What,
    help::{alert, id, Net, NET, NOW},
    item::Items,
    signed::{Baseline, Beat, Signed},
};

fn row<'a>(board: &'a Board, name: &str) -> &'a ServerRow {
    board.servers.iter().find(|server| server.name == name).unwrap()
}

#[test]
fn a_board_shows_who_is_heard_and_what_rings_and_reads_back() {
    let net = Net::new();
    let (desk, one) = (net.desk_two(), id(&net.one));
    let board = Board::of(&desk, NOW).unwrap();
    assert_eq!((row(&board, "one").life, row(&board, "two").life), (Life::NeverHeard, Life::Off));
    assert_eq!(board.worst(), None);

    let beat = Beat { server: one.to_string(), network: NET.into(), boot: 1, number: 1, at_ms: NOW, baseline: None, alerts: 0, version: String::new() };
    let question = serde_json::to_vec(&crate::desk::Question::Beat { signed: Signed::sign(&beat, &net.one).unwrap() }).unwrap();
    assert!(desk.answer(&one, &question, NOW).starts_with(b"{\"t\":\"taken\""));
    desk.take_alert(&Signed::sign(&alert(&net.two, 1, What::Silent { server: one.to_string(), since_ms: 1 }), &net.two).unwrap(), NOW).unwrap();
    let board = Board::of(&desk, NOW + 2_000).unwrap();
    assert_eq!(row(&board, "one").life, Life::Heard { ms_ago: 2_000 });
    assert_eq!((board.alerts[0].about.as_str(), board.alerts[0].sentence.as_str()), ("one", "one is silent"));
    assert_eq!(board.worst(), Some(Weight::Critical));
    assert_eq!(Board::parse(&board.to_json()).unwrap(), board);
    assert!(matches!(row(&Board::of(&desk, NOW + 60_000).unwrap(), "one").life, Life::Silent { .. }));

    // it says that it goes by no state, and the owner signed one
    assert_eq!(row(&board, "one").approved, Approved::NotYet);
    let baseline = Baseline { server: one.to_string(), network: NET.into(), serial: 1, at_ms: NOW, items: Items::default() };
    desk.take_baseline(&Signed::sign(&baseline, &net.owner).unwrap()).unwrap();
    assert_eq!(row(&Board::of(&desk, NOW).unwrap(), "one").approved, Approved::Other);
}

/// A network of one server has no other one that calls it silent. So its own board does, but not for a watch that the owner switched off.
#[test]
fn a_server_whose_watch_ended_by_itself_is_silent_on_its_own_board() {
    let net = Net::new();
    let desk = net.desk_two();
    let life = |now| row(&Board::of(&desk, now).unwrap(), "two").life;
    let began = |ended: &str| {
        let text = serde_json::json!({"server": 1_000, "boot": NOW, "program": null, "ended": ended});
        crate::desk::write_json(&desk.own_folder().join("began.json"), &text).unwrap();
    };
    crate::desk::write_json(&desk.own_folder().join("state.json"), &crate::desk::State { at_ms: NOW, is_whole: true, items: Items::default(), left_out: Vec::new() }).unwrap();
    began("killed");
    assert_eq!(life(NOW + 59_999), Life::ThisServer);
    assert_eq!(life(NOW + 60_000), Life::Silent { since_ms: NOW });
    began("asked");
    assert_eq!(life(NOW + 60_000), Life::Off);
}

#[test]
fn another_form_is_not_read() {
    let board = Board { v: FORM + 1, ..Board::default() };
    assert!(Board::parse(&board.to_json()).is_err());
    let of_an_older_server = r#"{"v":1,"network":"n","servers":[],"alerts":[],"more":[]}"#;
    assert!(Board::parse(of_an_older_server).unwrap().holes_wait.is_empty());
}

/// The lookout reads no list while fewer than [`lookout::ONE_BY_ONE`] places are free. A person who does not know that takes the list for whole.
#[test]
fn a_room_that_is_full_of_holes_says_that_more_of_them_wait() {
    let net = Net::new();
    let desk = net.desk_two();
    let hole = |number: u64| What::Hole { program: "mail".into(), version: "1.0".into(), id: format!("H-{number}"), is_sure: true, fixed: None };
    let take = |number: u64| desk.take_alert(&Signed::sign(&alert(&net.two, number, hole(number)), &net.two).unwrap(), NOW).unwrap();
    let last = (Room::Hole.places() - lookout::ONE_BY_ONE) as u64;
    for number in 1..=last {
        take(number);
    }
    assert!(Board::of(&desk, NOW).unwrap().holes_wait.is_empty());
    take(last + 1);
    let board = Board::of(&desk, NOW).unwrap();
    assert_eq!(board.holes_wait, ["two"]);
    assert!(board.lines(NOW).contains(&"* warning  two: more holes are told when the ones here are seen".to_string()), "{:?}", board.lines(NOW));
    desk.see_all().unwrap();
    assert!(Board::of(&desk, NOW).unwrap().holes_wait.is_empty());
}

/// The number of the row is the time at which it came.
fn alert_in(server: &str, room: Room, came_ms: u64, is_seen: bool, rings: bool) -> AlertRow {
    let (id, server) = (format!("{server}-{came_ms}"), server.to_string());
    AlertRow { id, about: server.clone(), server, at_ms: came_ms, came_ms, weight: Weight::Critical, kind: String::new(), room, sentence: String::new(), times: 1, line: None, is_seen, rings }
}

fn board_of(mut alerts: Vec<AlertRow>) -> Board {
    alerts.sort_by_key(|alert| std::cmp::Reverse(alert.came_ms));
    Board { v: FORM, alerts, ..Board::default() }
}

fn ids<'a>(page: &Page<'a>) -> Vec<&'a str> {
    page.shown.iter().map(|alert| alert.id.as_str()).collect()
}

#[test]
fn a_flood_of_an_app_hides_neither_a_new_sign_in_nor_what_needs_more_rights() {
    let mut alerts = vec![alert_in("web1", Room::SignIn, 1, false, false), alert_in("web1", Room::Key, 2, false, true)];
    for (at, room) in (0_u64..).zip([Room::Child, Room::SetuidOfAccount, Room::PortOfAccount, Room::Refused]) {
        alerts.extend((0..50).map(|number| alert_in("web1", room, 1_000 + at * 100 + number, false, true)));
    }
    let board = board_of(alerts);
    let page = board.page(100);
    assert_eq!((page.shown.len(), page.left), (100, 102));
    // the key, then the newest one of each room that the app can fill, and behind the critical ones the sign-in
    assert_eq!(ids(&page)[..5], ["web1-2", "web1-1349", "web1-1249", "web1-1149", "web1-1049"]);
    assert_eq!(ids(&page).last(), Some(&"web1-1"));
}

#[test]
fn critical_alerts_and_new_sign_ins_both_have_places_and_the_rest_gets_what_is_left() {
    let rows = |critical: u64, sign_ins: u64, rest: u64| {
        let of = |room: Room, from: u64, count: u64, rings: bool| (from..from + count).map(move |number| alert_in("web1", room, number, false, rings)).collect::<Vec<_>>();
        board_of([of(Room::Child, 1_000, critical, true), of(Room::SignIn, 2_000, sign_ins, false), of(Room::Program, 3_000, rest, false)].concat())
    };
    let counts = |board: &Board| {
        let page = board.page(100);
        let of = |room: Room| page.shown.iter().filter(|alert| alert.room == room).count();
        (of(Room::Child), of(Room::SignIn), of(Room::Program), page.left)
    };
    assert_eq!(counts(&rows(200, 60, 50)), (75, 25, 0, 210));
    assert_eq!(counts(&rows(200, 3, 50)), (97, 3, 0, 153));
    assert_eq!(counts(&rows(10, 60, 50)), (10, 60, 30, 20));
    assert_eq!(counts(&rows(0, 200, 50)), (0, 100, 0, 150));
}

#[test]
fn each_server_has_its_sign_in_there_and_what_was_seen_comes_last() {
    let mut alerts: Vec<AlertRow> = (0..50).map(|number| alert_in("web1", Room::SignIn, 100 + number, false, true)).collect();
    alerts.push(alert_in("web2", Room::SignIn, 5, false, true));
    alerts.push(alert_in("web2", Room::Key, 900, true, false));
    let board = board_of(alerts);
    assert_eq!(ids(&board.page(3)), ["web1-149", "web2-5", "web1-148"]);
    assert_eq!(ids(&board.page(100)).last(), Some(&"web2-900"));
    assert_eq!(board.page(100).left, 0);
}

#[test]
fn a_line_that_two_servers_know_is_one_row_with_the_first_and_the_last_time() {
    let row = |came_ms: u64, times: u64| {
        let line = Line { name: "felix at home".into(), first_ms: NOW, last_ms: came_ms, times };
        AlertRow { line: Some(line), sentence: "sign-in: felix from 203.0.113.5".into(), weight: Weight::Note, ..alert_in("web1", Room::SignIn, came_ms, false, false) }
    };
    let single = AlertRow { times: 3, ..alert_in("web1", Room::Child, NOW, false, true) };
    let board = Board::merged(vec![board_of(vec![row(NOW + 3_600_000, 36), single]), board_of(vec![row(NOW + 7_200_000, 37)])]);
    let often: Vec<String> = board.alerts.iter().map(AlertRow::often).collect();
    assert_eq!(often, [" (37x, 2027-01-15 08:00 UTC - 2027-01-15 10:00 UTC)", " (3x)"]);
}

#[test]
fn only_what_rings_has_the_mark_among_the_counted_ones() {
    let more = |weight| MoreRow { id: "a".into(), server: "web1".into(), count: 12, since_ms: NOW, weight };
    let one = Board { more: vec![more(Weight::Critical), more(Weight::Note)], ..board_of(Vec::new()) };
    let board = Board::merged(vec![one.clone(), one]);
    let lines = board.lines(NOW);
    assert!(lines.contains(&"* critical web1: and 12 more since 2027-01-15 08:00 UTC".to_string()), "{lines:?}");
    assert!(lines.contains(&"  note     web1: and 12 more since 2027-01-15 08:00 UTC".to_string()), "{lines:?}");
    assert_eq!((board.more.len(), board.worst()), (2, Some(Weight::Critical)));
}

#[test]
fn a_room_of_a_newer_version_is_read() {
    let text = board_of(vec![alert_in("web1", Room::SignIn, 1, false, true)]).to_json().replace("\"sign-in\"", "\"of-later\"");
    assert_eq!(Board::parse(&text).unwrap().alerts[0].room, Room::NotKnown);
}

#[test]
fn boards_of_two_servers_make_one() {
    let row = |id: &str, life| ServerRow { id: id.into(), name: id.into(), life, approved: Approved::NotYet };
    let alert = |id: &str, came_ms: u64, rings: bool| AlertRow { id: id.into(), server: "a".into(), about: "a".into(), at_ms: 1, came_ms, weight: Weight::Critical, kind: "added".into(), room: Room::PortOfRoot, sentence: String::new(), times: 1, line: None, is_seen: !rings, rings };
    let more = |count| MoreRow { id: "a".into(), server: "web1".into(), count, since_ms: NOW, weight: Weight::Critical };
    let one = Board { v: FORM, network: "n".into(), servers: vec![row("a", Life::ThisServer), row("b", Life::Heard { ms_ago: 1 })], alerts: vec![alert("1", 5, true), alert("2", 9, true)], more: vec![more(3)], holes_wait: vec!["a".into()] };
    let two = Board { v: FORM, network: "n".into(), servers: vec![row("a", Life::Silent { since_ms: 1 }), row("b", Life::Off)], alerts: vec![alert("1", 4, false)], more: vec![more(312)], holes_wait: vec!["a".into(), "b".into()] };
    let board = Board::merged(vec![one, two]);
    assert_eq!(board.servers.iter().map(|server| server.life).collect::<Vec<_>>(), [Life::ThisServer, Life::Off]);
    assert_eq!(board.alerts.iter().map(|alert| (alert.id.as_str(), alert.rings, alert.came_ms)).collect::<Vec<_>>(), [("2", true, 9), ("1", false, 4)]);
    assert_eq!(board.more, [more(312)]);
    assert_eq!(board.holes_wait, ["a", "b"]);
    assert!(board.lines(NOW).contains(&"* critical web1: and 312 more since 2027-01-15 08:00 UTC".to_string()), "{:?}", board.lines(NOW));
}
