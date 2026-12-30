//! One server shows something that nobody can go by, and the others are right.

mod common;

use std::sync::Arc;

use azlin_chain::{Signed, TeamHead};
use azlin_client::{Client, LogPart, Lost, NoWord, NotDone, Teller};
use azlin_contract::native::Verb;
use azlin_regbase::{AccountId, Place};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use azlin_wire::{
    body::Body,
    ids::{LogName, RecordNumber},
    values::{List, Rows},
    verbs::{LogGetAnswer, LogPage, Reading, Records, RecordsOf, Rest, TeamLogGetAnswer, TeamRow},
};
use azul_testroom::Room;
use common::{
    device::settings,
    group::NOW,
    person::ACCOUNT,
    storage::{Fate, Storage},
    SPACE,
};

/// A device beside so many servers.
struct Beside {
    storage: Storage,
    client: Client,
    _folder: Room,
}

impl Beside {
    async fn servers(count: usize) -> Beside {
        let storage = Storage::start(count);
        let folder = Room::new("client");
        let client = Client::start(settings(&storage, &folder)).await.unwrap();
        client.sign_in(Arc::new(storage.person().clone()));
        Beside {
            storage,
            client,
            _folder: folder,
        }
    }

    fn fates(&self, verb: Verb, fates: impl IntoIterator<Item = Fate>) {
        for fate in fates {
            self.storage.state().fate(verb, fate);
        }
    }

    /// Which server was asked each time.
    fn asked(&self, verb: Verb) -> Vec<usize> {
        let state = self.storage.state();
        let asked = state.asked.iter().filter(|(_, of)| *of == verb);
        asked.map(|(node, _)| *node).collect()
    }

    async fn records(&self, teller: &mut Teller) -> Result<LogPart, NotDone> {
        let of = RecordsOf::Named {
            log: LogName::from_bytes([7; 16]),
        };
        let from = RecordNumber::FIRST;
        let part = self.client.records_by(SPACE, of, from, teller).await;
        part.map(|part| part.to_show().clone())
    }

    async fn team_log(&self) -> Result<Vec<TeamRow>, NotDone> {
        let part = self
            .client
            .team_log(ACCOUNT, ChainSeq::MIN, Reading::Member)
            .await;
        part.map(|part| part.rows)
    }
}

fn no_records() -> Fate {
    let page = LogPage::Records { rest: Rest::End };
    let records = List::new(Vec::new()).unwrap();
    let body = Records { records }.write().unwrap();
    Fate::says_with(LogGetAnswer { page }, &body)
}

/// Bytes that are no records.
fn rubbish() -> Fate {
    let page = LogPage::Records { rest: Rest::End };
    Fate::says_with(LogGetAnswer { page }, b"rubbish")
}

/// Three servers, and the one beside the laptop was set back to the disk of Friday. The laptop has read record 41, and this server shows another
/// one. When the laptop doubts it, the next server is asked. Otherwise it would hear Friday's record for ever, because a client stays at the
/// server that has answered it last.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_is_doubted_is_not_asked_again() {
    let beside = Beside::servers(3).await;
    beside.fates(Verb::LogGet, (0..4).map(|_| no_records()));
    let mut teller = Teller::default();
    beside.records(&mut teller).await.unwrap();
    beside.records(&mut teller).await.unwrap();
    teller.doubt();
    beside.records(&mut teller).await.unwrap();
    teller.doubt();
    beside.records(&mut teller).await.unwrap();
    let asked = beside.asked(Verb::LogGet);
    assert_eq!(asked[0], asked[1], "the parts of one log belong together");
    assert_ne!(asked[1], asked[2]);
    assert!(!asked[..3].contains(&asked[3]), "{asked:?}");
    beside.client.stop().await;
}

/// A server that sends rubbish for this one question answers every other one well, so nobody would leave it.
#[tokio::test(flavor = "multi_thread")]
async fn rubbish_from_one_server_is_asked_at_the_next_one() {
    let beside = Beside::servers(3).await;
    beside.fates(Verb::LogGet, [rubbish(), no_records()]);
    let part = beside.records(&mut Teller::default()).await;
    let rest = Rest::End;
    let records = Vec::new();
    assert_eq!(part, Ok(LogPart::Records { records, rest }));
    let asked = beside.asked(Verb::LogGet);
    assert_ne!(asked[0], asked[1]);

    // All of them do it. That is said after three, and not asked for ever.
    beside.fates(Verb::LogGet, (0..9).map(|_| rubbish()));
    let part = beside.records(&mut Teller::default()).await;
    assert_eq!(part, Err(NotDone::NoAnswer(Lost::Odd)));
    assert_eq!(beside.asked(Verb::LogGet).len(), 2 + 3);
    beside.client.stop().await;
}

/// The end of the team log is signed by the metadata group. A server that shows the end of another account's log does not get past the check,
/// and the next one has the right one.
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_end_that_does_not_count_is_asked_at_the_next_server() {
    let beside = Beside::servers(2).await;
    let head = |account: AccountId| -> Signed<TeamHead> {
        beside.storage.state().group.sign(TeamHead {
            account,
            place: Place {
                seq: ChainSeq::MIN,
                hash: Hash48::from_bytes([3; 48]),
                restores: RestoreEpoch::ZERO,
            },
            state: Hash48::from_bytes([1; 48]),
            times: Hash48::from_bytes([2; 48]),
            signed: NOW,
        })
    };
    let says = |head| {
        let (rows, rest) = (Rows::new(0).unwrap(), Rest::End);
        Fate::says(TeamLogGetAnswer { head, rows, rest })
    };
    let (ours, other) = (head(ACCOUNT), head(AccountId::from_bytes([0xee; 16])));
    let fates = [says(other.clone()), says(ours)];
    beside.fates(Verb::TeamLogGet, fates);
    assert_eq!(beside.team_log().await, Ok(Vec::new()));
    let asked = beside.asked(Verb::TeamLogGet);
    assert_ne!(asked[0], asked[1]);

    beside.fates(Verb::TeamLogGet, (0..9).map(|_| says(other.clone())));
    let told = beside.team_log().await;
    let is_refused = matches!(told, Err(NotDone::NoWord(NoWord::Refused(_))));
    assert!(is_refused, "{told:?}");
    beside.client.stop().await;
}
