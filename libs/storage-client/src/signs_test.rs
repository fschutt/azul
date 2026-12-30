use azlin_contract::{native::Status, silent::Miss};
use azlin_mesh::proof::NoProof;
use azlin_regbase::SmallText;
use azlin_wire::{
    values::{Told, Uptime},
    verbs::{HasMap, Load},
};

use super::*;

/// 100 servers and programs of every kind: each program asks 16, always the same ones, and nobody is left out.
#[test]
fn all_programs_together_ask_every_server() {
    let servers: Vec<u32> = (0..100).collect();
    let mut asked = vec![false; servers.len()];
    for byte in 0..=u8::MAX {
        let share = Share(byte).of(servers.clone());
        assert_eq!(share.len(), MOST);
        assert_eq!(share, Share(byte).of(servers.clone()));
        for server in share {
            asked[server as usize] = true;
        }
    }
    assert!(asked.iter().all(|is| *is));
}

#[test]
fn a_small_storage_is_asked_whole() {
    let servers: Vec<u32> = (0..16).collect();
    for byte in [0, 7, 255] {
        assert_eq!(Share(byte).of(servers.clone()), servers);
    }
    assert_eq!(Share(3).of(Vec::<u32>::new()), Vec::<u32>::new());
}

/// Who has proved nothing never counts as an answer, whatever he says. And what this computer could not do says nothing
/// about a server.
#[test]
fn only_a_server_that_has_proved_its_key_is_there() {
    for why in [
        NoLink::OtherNode,
        NoLink::OtherVersion,
        NoLink::NoProof(NoProof::NotSigned),
    ] {
        assert_eq!(shown(&why), Shown::Heard(Heard::NoProof), "{why:?}");
    }
    for why in [NoLink::Silent, NoLink::Full] {
        assert_eq!(shown(&why), Shown::Heard(Heard::Nothing), "{why:?}");
    }
    for why in [NoLink::Ended, NoLink::TurnedAway(Status::Overloaded)] {
        assert_eq!(shown(&why), Shown::Unclear, "{why:?}");
    }
    for why in [
        NoLink::NoneKnown,
        NoLink::BadAddress,
        NoLink::Network(std::io::ErrorKind::NetworkUnreachable),
    ] {
        assert_eq!(shown(&why), Shown::Heard(Heard::NotAsked), "{why:?}");
    }
    assert_eq!(
        shown(&NoLink::NoCredential),
        Shown::Heard(Heard::Answer),
        "this device cannot say who it is, and the server is there"
    );
}

/// Each of the three ends only when all of them have begun. One after the other they would wait for ever.
#[tokio::test]
async fn all_are_asked_at_the_same_time() {
    let all = Arc::new(tokio::sync::Barrier::new(3));
    let one = |number: u8| -> Boxed<'static, u8> {
        let all = Arc::clone(&all);
        Box::pin(async move {
            all.wait().await;
            number
        })
    };
    let asked = all_of(vec![one(1), one(2), one(3)]);
    let asked = tokio::time::timeout(Duration::from_secs(60), asked).await;
    let mut done = asked.expect("they wait for each other");
    done.sort_unstable();
    assert_eq!(done, [1, 2, 3]);
    let nobody = all_of(Vec::<Boxed<'static, u8>>::new()).await;
    assert_eq!(nobody, Vec::<u8>::new());
}

/// A window that is closed for a while: the timer does not run, and the rounds go on.
#[test]
fn the_board_keeps_the_news_and_drops_what_is_over() {
    let server = |number: u8| NodeAt {
        id: NodeId::parse(&format!("{number:02x}").repeat(48)).unwrap(),
        address: ([192, 0, 2, number], 4433).into(),
    };
    let (one, two) = (server(1), server(2));
    let sign = |at, heard| Sign {
        at,
        heard,
        health: None,
    };
    let round = |news: Vec<News<NodeId>>| Looked {
        servers: BTreeMap::from([
            (one.id, sign(one, Heard::Answer)),
            (two.id, sign(two, Heard::Nothing)),
        ]),
        news,
        verdict: Verdict::Silent(vec![(two.id, Miss::NoAnswer)]),
    };
    let board = Board::default();
    assert_eq!(board.standing(), None);
    assert_eq!(board.network(), Network::NotKnown);
    board.set_network(Network::Gone);
    assert_eq!(board.network(), Network::Gone);

    board.looked(round(vec![News::Silent(one.id, Miss::NoAnswer)]));
    board.looked(round(vec![
        News::Back(one.id),
        News::Silent(two.id, Miss::NoAnswer),
    ]));
    board.looked(round(vec![News::NobodyAnswers(Miss::NoAnswer)]));
    board.looked(round(vec![News::SomebodyAnswers]));
    assert_eq!(board.take_news(), [News::Silent(two, Miss::NoAnswer)]);
    assert_eq!(board.take_news(), []);

    // The person has heard that the second one is silent, so he hears that it is back.
    board.looked(round(vec![News::Back(two.id)]));
    assert_eq!(board.take_news(), [News::Back(two)]);
    let standing = board.standing().expect("a round");
    assert_eq!(
        standing.verdict,
        Verdict::Silent(vec![(two.id, Miss::NoAnswer)])
    );
    assert_eq!(standing.servers.len(), 2);
}

/// Only the credential of the operator gets a word about the health of a server, and that is taken as the server gives it.
#[test]
fn health_is_what_the_server_tells_the_operator() {
    let answer = |says| PingAnswer {
        load: Load::Free,
        says,
        time: Told::NotThere,
    };
    assert_eq!(health_in(&answer(NodeSays::Alive)), None);
    let operator = NodeSays::Operator {
        node: azlin_wire::ids::NodeId::from_bytes([7; 48]),
        map: HasMap::Never,
        release: SmallText::new("0.3.1").unwrap(),
        uptime: Uptime::new(90_000).unwrap(),
        health: Health::Weak,
        last: Told::NotThere,
    };
    let health = health_in(&answer(operator));
    assert_eq!(health.as_ref().map(Claimed::to_show), Some(&Health::Weak));
}

/// AzDrive starts without a network and opens a second storage later: both boards know it.
#[test]
fn every_board_knows_the_network_and_the_news_name_their_storage() {
    let mut boards = Boards::default();
    let first = boards.open("eu1");
    boards.set_network(Network::Gone);
    let second = boards.open("us1");
    assert_eq!(
        (first.network(), second.network()),
        (Network::Gone, Network::Gone)
    );
    assert!(boards.standings().is_empty());

    second.looked(Looked {
        servers: BTreeMap::new(),
        news: vec![News::NobodyAnswers(Miss::NoAnswer)],
        verdict: Verdict::NobodyAnswers(Miss::NoAnswer),
    });
    assert_eq!(
        boards.take_news(),
        [("us1".to_string(), News::NobodyAnswers(Miss::NoAnswer))]
    );
    assert_eq!(boards.take_news(), []);
    let verdict = |storage| boards.standing(storage).map(|standing| standing.verdict);
    assert_eq!(verdict("us1"), Some(Verdict::NobodyAnswers(Miss::NoAnswer)));
    assert_eq!(verdict("eu1"), None);
    assert_eq!(boards.standings().len(), 1);

    boards.close("us1");
    assert!(boards.standings().is_empty());
}
