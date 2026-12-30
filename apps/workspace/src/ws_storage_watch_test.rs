use azlin_client::{Looked, Sign};
use azlin_contract::silent::Heard;

use super::*;

fn server(number: u8) -> NodeAt {
    NodeAt {
        id: NodeId::parse(&format!("{number:02x}").repeat(48)).expect("an id"),
        address: ([192, 0, 2, number], 4433).into(),
    }
}

/// A round over the servers 1 to 3, of which these are silent.
fn round(silent: &[(u8, Miss)], news: Vec<News<NodeId>>) -> Looked {
    let sign = |number: u8| {
        let heard = match silent.iter().find(|(of, _)| *of == number) {
            None => Heard::Answer,
            Some((_, Miss::NoAnswer)) => Heard::Nothing,
            Some((_, Miss::NoProof)) => Heard::NoProof,
        };
        let at = server(number);
        (at.id, Sign { at, heard, health: None })
    };
    let named: Vec<_> = silent.iter().map(|(number, miss)| (server(*number).id, *miss)).collect();
    Looked {
        servers: (1..=3).map(sign).collect(),
        news,
        verdict: if named.is_empty() { Verdict::AllAnswer } else { Verdict::Silent(named) },
    }
}

#[test]
fn a_silent_server_has_one_notice_and_a_line_until_it_is_back() {
    let mut boards = Boards::default();
    let board = boards.open("eu1");
    assert_eq!((notices(&boards), lines(&boards)), (Vec::new(), Vec::new()));

    board.looked(round(&[(2, Miss::NoAnswer)], vec![News::Silent(server(2).id, Miss::NoAnswer)]));
    let first = notices(&boards);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].body.key, "azworkspace-node-silent-body");
    assert_eq!(first[0].body.get("server"), Some("020202020202"));
    board.looked(round(&[(2, Miss::NoAnswer)], Vec::new()));
    assert_eq!(notices(&boards), []);
    let shown = lines(&boards);
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].level, shown[0].source.as_str()), (Level::Warn, "eu1"));
    assert_eq!(shown[0].words.get("address"), Some("192.0.2.2:4433"));

    board.looked(round(&[], vec![News::Back(server(2).id)]));
    let back = notices(&boards);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].id, first[0].id, "it replaces the first notice");
    assert_eq!(lines(&boards), []);
}

#[test]
fn a_storage_that_answers_nowhere_is_one_line_and_not_one_for_each_server() {
    let mut boards = Boards::default();
    let missing = [(1, Miss::NoAnswer), (2, Miss::NoAnswer), (3, Miss::NoAnswer)];
    let none = Looked { verdict: Verdict::NobodyAnswers(Miss::NoAnswer), ..round(&missing, vec![News::NobodyAnswers(Miss::NoAnswer)]) };
    boards.open("eu1").looked(none);
    boards.open("us1").looked(round(&[(1, Miss::NoAnswer), (3, Miss::NoProof)], Vec::new()));
    let shown: Vec<_> = lines(&boards).into_iter().map(|line| (line.source, line.words.key, line.level)).collect();
    let line = |source: &str, key: &str, level| (source.to_string(), key.to_string(), level);
    assert_eq!(
        shown,
        [
            line("eu1", "azworkspace-node-none", Level::Fail),
            line("us1", "azworkspace-node-silent", Level::Warn),
            line("us1", "azworkspace-node-no-proof", Level::Warn),
        ]
    );
}

/// The laptop has left the Wi-Fi. The window says nothing about the servers.
#[test]
fn without_a_network_no_server_has_a_line() {
    let mut boards = Boards::default();
    let away = Looked { verdict: Verdict::NoNetwork, ..round(&[(1, Miss::NoAnswer)], Vec::new()) };
    boards.open("eu1").looked(away);
    assert_eq!((notices(&boards), lines(&boards)), (Vec::new(), Vec::new()));
}

#[test]
fn a_notice_holds_no_address() {
    for news in [
        News::Silent(server(1), Miss::NoAnswer),
        News::Silent(server(1), Miss::NoProof),
        News::Back(server(1)),
        News::NobodyAnswers(Miss::NoAnswer),
        News::NobodyAnswers(Miss::NoProof),
        News::SomebodyAnswers,
    ] {
        let notice = notice("eu1", &news);
        assert!(!format!("{notice:?}").contains("192.0.2.1"), "{notice:?}");
    }
}

/// The operator reads what a server says about its disks. A server that is well has no line, as always in this list.
#[test]
fn the_operator_reads_which_server_is_weak() {
    let line = |health| health_line("eu1", &server(3), health).map(|line| (line.words.key, line.level));
    assert_eq!(line(Health::Good), None);
    assert_eq!(line(Health::Weak), Some(("azworkspace-node-weak".to_string(), Level::Warn)));
    assert_eq!(line(Health::Leaving), Some(("azworkspace-node-leaving".to_string(), Level::Ok)));
}

/// Everybody else gets no word about it from the server, and the list makes none up.
#[test]
fn without_the_key_of_the_operator_a_server_that_answers_has_no_line() {
    let mut boards = Boards::default();
    boards.open("eu1").looked(round(&[], Vec::new()));
    assert_eq!(lines(&boards), []);
}
