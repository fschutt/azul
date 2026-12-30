use azlin_client::{Looked, NodeId, Sign};
use azlin_contract::silent::Heard;
use azul_appkit::l10n::{keep, set_locale, t_text};

use super::*;
use crate::l10n::sources;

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
        (
            at.id,
            Sign {
                at,
                heard,
                health: None,
            },
        )
    };
    let named: Vec<_> = silent
        .iter()
        .map(|(number, miss)| (server(*number).id, *miss))
        .collect();
    Looked {
        servers: (1..=3).map(sign).collect(),
        news,
        verdict: if named.is_empty() {
            Verdict::AllAnswer
        } else {
            Verdict::Silent(named)
        },
    }
}

#[test]
fn a_silent_server_is_named_once_and_the_status_line_says_it_until_it_is_back() {
    let _words = keep(&sources());
    let _language = set_locale("en-US");
    let mut boards = Boards::default();
    let board = boards.open("eu1");
    assert_eq!(
        (notices(&boards), status(&boards, "eu1")),
        (Vec::new(), None)
    );

    board.looked(round(
        &[(2, Miss::NoAnswer)],
        vec![News::Silent(server(2).id, Miss::NoAnswer)],
    ));
    let first = notices(&boards);
    let words: Vec<String> = first.iter().map(|notice| t_text(&notice.body)).collect();
    assert_eq!(
        words,
        ["Storage server 020202020202 (192.0.2.2:4433) is silent"]
    );
    assert_eq!(
        first[0].marker,
        "AZDRIVE_SERVER_SILENT eu1 020202020202 at 192.0.2.2:4433"
    );
    board.looked(round(&[(2, Miss::NoAnswer)], Vec::new()));
    assert_eq!(notices(&boards), []);
    let line = status(&boards, "eu1").map(|text| t_text(&text));
    assert_eq!(line.as_ref(), words.first());
    assert_eq!(status(&boards, "another storage"), None);

    board.looked(round(&[], vec![News::Back(server(2).id)]));
    let back = notices(&boards);
    assert_eq!(back.len(), 1);
    assert_eq!(
        back[0].id, first[0].id,
        "it replaces the first notification"
    );
    assert_eq!(status(&boards, "eu1"), None, "that all is quiet is no news");
}

#[test]
fn several_silent_servers_are_counted_in_the_status_line() {
    let _words = keep(&sources());
    let _language = set_locale("en-US");
    let mut boards = Boards::default();
    let board = boards.open("eu1");
    board.looked(round(
        &[(1, Miss::NoAnswer), (3, Miss::NoProof)],
        Vec::new(),
    ));
    let line = status(&boards, "eu1").map(|text| t_text(&text));
    assert_eq!(line.as_deref(), Some("2 storage servers are silent"));
}

/// The laptop has left the Wi-Fi. The person hears nothing about the servers.
#[test]
fn without_a_network_nothing_is_said_about_a_server() {
    let mut boards = Boards::default();
    let board = boards.open("eu1");
    board.looked(Looked {
        verdict: Verdict::NoNetwork,
        ..round(&[(1, Miss::NoAnswer)], Vec::new())
    });
    assert_eq!(
        (notices(&boards), status(&boards, "eu1")),
        (Vec::new(), None)
    );
}

/// Only the operator hears how a server is. So no text may sound as if AzDrive knew.
#[test]
fn no_text_speaks_of_health() {
    let _words = keep(&sources());
    for (language, forbidden) in [
        ("en-US", ["health", "fine", "works"]),
        ("de-DE", ["gesund", "ordnung", "funktioniert"]),
    ] {
        let _language = set_locale(language);
        for news in [
            News::Silent(server(1), Miss::NoAnswer),
            News::Silent(server(1), Miss::NoProof),
            News::Back(server(1)),
            News::NobodyAnswers(Miss::NoAnswer),
            News::NobodyAnswers(Miss::NoProof),
            News::SomebodyAnswers,
        ] {
            let said = t_text(&said(&news)).to_lowercase();
            assert!(!forbidden.iter().any(|word| said.contains(word)), "{said}");
        }
    }
}
