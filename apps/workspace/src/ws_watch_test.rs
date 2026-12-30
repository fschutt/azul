use azlin_watch::{
    alert::Weight,
    board::{AlertRow, Approved, Life, ServerRow, FORM},
    room::Room,
};

use super::*;
use crate::ws_site_backend::SampleSite;

fn kept(from: Origin, id: &str, server: &str) -> Kept {
    let alert = AlertRow { id: id.to_string(), server: server.to_string(), about: server.to_string(), at_ms: 1, came_ms: 2, weight: Weight::Critical, kind: "added".to_string(), room: Room::PortOfRoot, sentence: "a new port".to_string(), times: 1, line: None, is_seen: false, rings: true };
    let row = ServerRow { id: server.to_string(), name: server.to_string(), life: Life::Heard { ms_ago: 3 }, approved: Approved::NotYet };
    Kept { from, board: Board { v: FORM, network: "n".to_string(), servers: vec![row], alerts: vec![alert], ..Board::default() } }
}

#[test]
fn a_network_that_does_not_answer_keeps_its_last_board_and_a_seen_alert_rings_no_more() {
    let boards = Boards::default();
    boards.keep(vec![kept(Origin::Here, "a", "one"), kept(Origin::Network("main".to_string()), "b", "two")]);
    boards.keep(vec![kept(Origin::Here, "c", "one")]);
    let ids = |boards: &Boards| boards.all().into_iter().map(|one| (one.board.alerts[0].id.clone(), one.board.alerts[0].rings)).collect::<Vec<_>>();
    assert_eq!(ids(&boards), [("c".to_string(), true), ("b".to_string(), true)]);
    boards.see("b");
    assert_eq!(ids(&boards), [("c".to_string(), true), ("b".to_string(), false)]);
}

#[test]
fn a_word_about_an_alert_goes_where_its_board_was_read() {
    let own: Own = |words| Ok(words.join(" "));
    let job = |from: Origin, wish: Wish| run(Job { site: Arc::new(SampleSite::new(0, false)), own, from, wish }).said;
    assert_eq!(job(Origin::Here, Wish::Seen { alert: "a".to_string() }), Ok("seen a".to_string()));
    assert_eq!(job(Origin::Here, Wish::CopyPrompt { alert: "a".to_string() }), Ok("prompt a".to_string()));
    assert_eq!(job(Origin::Network("main".to_string()), Wish::Seen { alert: "a".to_string() }).unwrap_err().key, "azworkspace-gap-watch-none", "the sample has no servers");
}
