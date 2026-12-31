//! Which keys sign a credential that counts, and who asks the leader about one. What else a credential has to be is in
//! session_test.rs.

use azlin_creds::AppPerms;
use azlin_registry::keys::Pinned;
use azlin_registry::rows::KeyState;
use azlin_registry::{Change, MemRegistry};
use azlin_wire::refuse::{Forbidden, NotReady, Overloaded, Refusal, WhyForbidden, WhyWait};
use azlin_wire::values::List;
use tokio::sync::oneshot;

use super::super::between::After;
use super::super::test_bed::*;
use super::*;
use crate::util::logging::{tap, tapped};

const NOT_PROVEN: Refusal = Refusal::Forbidden(Forbidden {
    why: WhyForbidden::NotProven,
});
const EXPIRED: Refusal = Refusal::Forbidden(Forbidden {
    why: WhyForbidden::Expired,
});

/// "Another server can say it."
fn elsewhere() -> Refusal {
    let others = List::new(Vec::new()).unwrap();
    Overloaded { others }.into()
}

/// What Alice hears who comes with a credential of this authority.
async fn hears(bed: &Bed, authority: &Authority) -> (Got, After) {
    let alice = authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let (guest, exporter) = bed.stranger();
    let heard = bed.hello(&guest, &alice.shows(exporter)).await;
    assert_eq!(guest.session().is_some(), heard.1 == After::Known);
    heard
}

async fn is_in(bed: &Bed, authority: &Authority) -> bool {
    hears(bed, authority).await.1 == After::Known
}

async fn refused(bed: &Bed, authority: &Authority) -> Refusal {
    hears(bed, authority).await.0.refused()
}

/// Server 4 was a voter and had the identity key of the group. The operator takes it out, and it certifies a key of its own.
/// RED when a certificate of the identity key is enough: whoever has server 4 then gets into every account. RED too when the
/// operator hears of it only for one of the two numbers: the thief then takes the other one.
#[tokio::test]
async fn a_key_that_a_removed_voter_certified_itself_is_refused_and_the_operator_hears_of_it() {
    let bed = Bed::new();
    // it gives its key the number of the real one, or one that the group never had
    for number in [1, 900] {
        let thief = bed.authority.with_another_key(number);
        tap();
        // he comes as often as he likes, and the log has room for something else
        for _ in 0..3 {
            assert_eq!(refused(&bed, &thief).await, NOT_PROVEN, "{number}");
        }
        let told = about_keys();
        assert_eq!(told.len(), 1, "{number}: {told:?}");
        assert!(told[0].contains(&format!("as number {number}")), "{told:?}");
    }
    // anybody makes up an identity key, so that is no news
    tap();
    assert_eq!(refused(&bed, &Authority::new()).await, NOT_PROVEN);
    assert!(is_in(&bed, &bed.authority).await);
    assert_eq!(about_keys(), Vec::<String>::new());
}

/// Anybody can write a credential that begins tomorrow, because its times are looked at before its signatures. RED when each one brings a line: the
/// events of the disks then find no place in the log.
#[test]
fn a_credential_that_begins_tomorrow_is_told_once_a_minute() {
    let told = Told::default();
    tap();
    for _ in 0..3 {
        assert_eq!(refusal(&told, CredError::NotYetValid), Refused::Busy);
    }
    assert_eq!(tapped().len(), 1);
}

/// What the operator has heard about the keys of the group since [`tap`].
fn about_keys() -> Vec<String> {
    let told = tapped().into_iter();
    let told = told.filter(|event| event.kind == "group_keys");
    told.map(|event| event.message).collect()
}

/// The group has a new leader, and it has not read its own newest rows: by them the key still waits. RED when the device
/// hears "not proven", because it then throws its newest credential away.
#[tokio::test]
async fn a_key_that_signs_nothing_yet_by_the_rows_of_the_leader_is_no_proof_against_anybody() {
    let bed = Bed::new();
    let next = bed.authority.with_another_key(2);
    for waits in [KeyState::Staged, KeyState::Probed] {
        let row = Change::PutKeyEpoch(next.key(waits));
        bed.desk.around().keys.seed(&[row]);
        assert_eq!(refused(&bed, &next).await, elsewhere(), "{waits:?}");
    }
}

/// The group has a new key since a moment, and this server has not read of it. RED when it is refused without another look:
/// the device then throws the newest credential away.
#[tokio::test]
async fn a_key_of_a_moment_ago_is_known_after_a_look_at_the_leader() {
    let bed = Bed::new();
    let next = bed.authority.with_another_key(2);
    for before in [None, Some(KeyState::Staged), Some(KeyState::Probed)] {
        if let Some(state) = before {
            let row = Change::PutKeyEpoch(next.key(state));
            bed.desk.around().keys.seed(&[row]);
        }
        // nobody leads the group, so this server reads no further, and says that another one may know more
        bed.desk.around().fault = Some(Fault::NoLeader);
        assert_eq!(refused(&bed, &next).await, elsewhere(), "{before:?}");
        bed.desk.around().fault = None;
    }
    bed.desk.around().late_keys = vec![
        Change::PutKeyEpoch(bed.authority.key(KeyState::Previous)),
        Change::PutKeyEpoch(next.key(KeyState::Active)),
    ];
    assert!(is_in(&bed, &next).await);
    assert!(is_in(&bed, &bed.authority).await, "the key before it");
}

/// The same for a new identity key: the operator has signed map 4 with it.
#[tokio::test]
async fn an_identity_key_of_a_moment_ago_is_known_after_a_look_at_the_leader() {
    let bed = Bed::new();
    let new = Authority::new();
    let map = || Change::PutAnchors(new.anchors(4));
    let key = Change::PutKeyEpoch(new.key(KeyState::Active));
    bed.desk.around().fault = Some(Fault::NoLeader);
    assert_eq!(refused(&bed, &new).await, elsewhere());
    bed.desk.around().fault = None;
    bed.desk.around().late_keys = vec![map(), key];
    assert!(is_in(&bed, &new).await);
    // the credentials of the old identity key end with it
    assert_eq!(refused(&bed, &bed.authority).await, NOT_PROVEN);
}

/// Somebody has stolen the identity key. The operator signs map 4 without it, and the group has no leader who takes the
/// map. This server has read it. RED when a server goes by the map in its registry alone.
#[tokio::test]
async fn a_dropped_identity_key_opens_nothing_although_the_registry_names_it() {
    let bed = Bed::new();
    assert!(is_in(&bed, &bed.authority).await);
    let new = Authority::new();
    bed.desk.around().own_keys = Some(new.anchors(4));
    assert_eq!(refused(&bed, &bed.authority).await, NOT_PROVEN);
}

/// A device whose credential was signed with a key that is over asks for a new one. "Not proven" would tell it that it is
/// nobody.
#[tokio::test]
async fn a_credential_ends_with_the_key_that_signed_it() {
    let bed = Bed::new();
    for state in [KeyState::Revoked, KeyState::Retired] {
        let row = Change::PutKeyEpoch(bed.authority.key(state));
        bed.desk.around().keys.seed(&[row]);
        assert_eq!(refused(&bed, &bed.authority).await, EXPIRED, "{state:?}");
    }
}

/// The database was set back to a day on which key 1 counted, and this server remembers that keys count from 2 on. RED when
/// the rows alone decide: a stolen key counts again after each restore.
#[tokio::test]
async fn a_server_that_remembers_more_than_its_rows_lets_nobody_in() {
    let bed = Bed::new();
    bed.desk.around().key_numbers = numbers_from(2);
    assert_eq!(refused(&bed, &bed.authority).await, elsewhere());
    bed.desk.around().key_numbers = Pinned::Missing;
    assert_eq!(refused(&bed, &bed.authority).await, elsewhere());
}

/// RED when "I cannot read it" becomes "you are nobody".
#[tokio::test]
async fn a_server_that_cannot_read_its_rows_says_nothing_about_the_credential() {
    let bed = Bed::new();
    bed.desk.around().fault = Some(Fault::NoKeyRows);
    let (got, _) = hears(&bed, &bed.authority).await;
    assert_eq!(got.waits(), WhyWait::Node);

    // it has its rows, and neither they nor the server know a signed map
    let bed = Bed::new();
    bed.desk.around().keys = MemRegistry::new();
    let refusal = refused(&bed, &bed.authority).await;
    assert!(
        matches!(refusal, Refusal::NotReady(NotReady { .. })),
        "{refusal:?}"
    );
}

/// Four devices come with a credential of a new key, and the leader is asked for the first one. RED when the others hear at
/// once that this server is busy: a stranger who comes without a break then keeps everybody out who has a new key. RED too
/// when they go by the look that had begun before they came, and when each of them asks the leader.
#[tokio::test]
async fn whoever_comes_in_the_middle_of_a_look_goes_by_the_next_one() {
    let looks = Looks::new();
    let asked = Cell::new(0);
    let (ends, ended) = oneshot::channel::<()>();
    let first = looks.look(&HERE, async {
        asked.set(asked.get() + 1);
        ended.await.unwrap();
        Looked::NoAnswer
    });
    let later = || {
        looks.look(&HERE, async {
            asked.set(asked.get() + 1);
            tokio::task::yield_now().await;
            Looked::Answered
        })
    };
    let goes_on = async {
        assert_eq!(asked.get(), 1, "one at a time");
        ends.send(()).unwrap();
    };
    let heard = tokio::join!(first, later(), later(), later(), goes_on);
    let yes = Looked::Answered;
    assert_eq!(heard, (Looked::NoAnswer, yes, yes, yes, ()));
    assert_eq!(asked.get(), 2, "one for all who waited");
}

/// The second one hangs up in the middle of his look. RED when the third one goes by it: it has no answer.
#[tokio::test(start_paused = true)]
async fn a_look_that_was_broken_off_counts_for_nobody() {
    let looks = Looks::new();
    let (ends, ended) = oneshot::channel::<()>();
    let first = looks.look(&HERE, async {
        ended.await.unwrap();
        Looked::Answered
    });
    let second = looks.look(&HERE, std::future::pending());
    let hangs_up = tokio::time::timeout(FOR_HIS_TURN / 2, second);
    let third = looks.look(&HERE, async { Looked::Answered });
    let goes_on = async { ends.send(()).unwrap() };
    let (_, broken_off, heard, ()) = tokio::join!(first, hangs_up, third, goes_on);
    assert!(broken_off.is_err());
    assert_eq!(heard, Looked::Answered);
}

/// The leader does not answer, and strangers come without a break. RED when any number of them may wait, or without an end:
/// each holds a place of the door meanwhile.
#[tokio::test(start_paused = true)]
async fn only_some_wait_for_their_turn_and_not_for_long() {
    let looks = Arc::new(Looks::new());
    let comes = |from: ComesFrom| {
        let looks = Arc::clone(&looks);
        tokio::spawn(async move { looks.look(&from, std::future::pending()).await })
    };
    let began = tokio::time::Instant::now();
    let asks = comes(network(0));
    // so many networks that none of them has more than its share
    let wait: Vec<_> = (1..AT_THE_LEADER)
        .map(|n| comes(network((n % 8) as u8)))
        .collect();
    let one_too_many = comes(network(9)).await.unwrap();
    assert_eq!(one_too_many, Looked::NoAnswer);
    assert_eq!(began.elapsed(), Duration::ZERO);
    for one in wait {
        assert_eq!(one.await.unwrap(), Looked::NoAnswer);
    }
    assert!((FOR_HIS_TURN..FOR_HIS_TURN * 2).contains(&began.elapsed()));
    assert!(!asks.is_finished());
}

fn network(number: u8) -> ComesFrom {
    ComesFrom::from_bytes([number; ComesFrom::LEN])
}

/// RED when one network takes the whole line, or when a place is not given back: somebody with many connections then keeps everybody out.
#[test]
fn one_network_leaves_room_in_the_line_for_the_others() {
    let (one, two, three) = (network(1), network(2), network(3));
    let line = Line::new(3, 2);
    let first = line.enter(&one).expect("the line is empty");
    let _second = line.enter(&one).expect("two of one network");
    assert!(line.enter(&one).is_none(), "a third one of it");
    let _other = line.enter(&two).expect("another network");
    assert!(line.enter(&three).is_none(), "the line is full");
    drop(first);
    assert!(line.enter(&three).is_some());
    assert!(line.enter(&one).is_some());
}

/// A server asks the leader because of one credential, and the leader takes his time. RED when the device keeps its place in the line meanwhile: a
/// few of them then keep everybody out whose credential this server knows.
#[tokio::test]
async fn whoever_waits_for_the_leader_stands_in_no_line() {
    let bed = Bed::new();
    let judge = Judge {
        line: Line::new(1, 1),
        ..Judge::new()
    };
    let link = Link {
        exporter: [7; 64],
        from: HERE,
    };
    let shows = |authority: &Authority| {
        let alice = authority.app(ALICE, &[(HERS, AppPerms::READ)]);
        alice.shows(link.exporter)
    };
    let next = bed.authority.with_another_key(2);
    let free = &bed.verbs.inner().free;
    bed.desk.around().fault = Some(Fault::Silent(READS_ON));
    let waits = judge.check(free, &link, shows(&next));
    let comes = async {
        bed.desk.met_silence().await;
        let known = judge.check(free, &link, shows(&bed.authority)).await;
        bed.desk.speak();
        known
    };
    let (waited, known) = tokio::join!(waits, comes);
    assert_eq!(known.err(), None);
    // the leader has no such key
    assert_eq!(waited.err(), Some(Refused::NotProven));
}
