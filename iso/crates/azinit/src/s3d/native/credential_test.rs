//! Which keys sign a credential that counts. What else a credential has to be is in session_test.rs.

use azlin_creds::AppPerms;
use azlin_registry::keys::Pinned;
use azlin_registry::rows::KeyState;
use azlin_registry::{Change, MemRegistry};
use azlin_wire::refuse::{Forbidden, NotReady, Overloaded, Refusal, WhyForbidden, WhyWait};
use azlin_wire::values::List;

use super::super::between::After;
use super::super::test_bed::*;
use super::*;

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
/// RED when a certificate of the identity key is enough: whoever has server 4 then gets into every account.
#[tokio::test]
async fn a_key_that_a_removed_voter_certified_itself_is_refused() {
    let bed = Bed::new();
    // it gives its key the number of the real one, or the next number
    for number in [1, 2] {
        let thief = bed.authority.with_another_key(number);
        assert_eq!(refused(&bed, &thief).await, NOT_PROVEN, "{number}");
    }
    assert!(is_in(&bed, &bed.authority).await);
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
