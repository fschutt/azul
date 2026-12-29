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

#[test]
fn another_form_is_not_read() {
    let board = Board { v: FORM + 1, ..Board::default() };
    assert!(Board::parse(&board.to_json()).is_err());
}

#[test]
fn boards_of_two_servers_make_one() {
    let row = |id: &str, life| ServerRow { id: id.into(), name: id.into(), life, approved: Approved::NotYet };
    let alert = |id: &str, came_ms: u64, rings: bool| AlertRow { id: id.into(), server: "a".into(), about: "a".into(), at_ms: 1, came_ms, weight: Weight::Critical, kind: "added".into(), sentence: String::new(), times: 1, is_seen: !rings, rings };
    let more = |count| MoreRow { id: "a".into(), server: "web1".into(), count, since_ms: NOW, weight: Weight::Critical };
    let one = Board { v: FORM, network: "n".into(), servers: vec![row("a", Life::ThisServer), row("b", Life::Heard { ms_ago: 1 })], alerts: vec![alert("1", 5, true), alert("2", 9, true)], more: vec![more(3)] };
    let two = Board { v: FORM, network: "n".into(), servers: vec![row("a", Life::Silent { since_ms: 1 }), row("b", Life::Off)], alerts: vec![alert("1", 4, false)], more: vec![more(312)] };
    let board = Board::merged(vec![one, two]);
    assert_eq!(board.servers.iter().map(|server| server.life).collect::<Vec<_>>(), [Life::ThisServer, Life::Off]);
    assert_eq!(board.alerts.iter().map(|alert| (alert.id.as_str(), alert.rings, alert.came_ms)).collect::<Vec<_>>(), [("2", true, 9), ("1", false, 4)]);
    assert_eq!(board.more, [more(312)]);
    assert!(board.lines(NOW).contains(&"* critical web1: and 312 more since 2027-01-15 08:00 UTC".to_string()), "{:?}", board.lines(NOW));
}
