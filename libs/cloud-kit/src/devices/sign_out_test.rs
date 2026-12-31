//! What stays on a computer whose account is closed. No server is asked: its answer stands in the test.

use azlin_client::{
    enroll::OwnDevice,
    first::{AccountAddress, AzlinText},
    proof::OrderedBy,
};
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch, Stamp};
use azlin_session::{Closed, Said};
use azul_storage::footprint::Allow;
use azul_testroom::Room;

use super::*;
use crate::state::StateDir;

const ANNA: MemberId = MemberId::from_bytes([7; 16]);

fn address() -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = "03".repeat(16);
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match AzlinText::read(&line).unwrap() {
        AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}

/// Anna deleted her account three weeks ago, and her laptop still has the keys. RED when nobody can get them off the laptop, and when they go on the
/// word of a server alone: one that was broken into would throw everybody out with it.
#[test]
fn an_account_that_is_gone_can_be_removed_from_this_computer() {
    let room = Room::new("sign-out-closed");
    let state = StateDir::open(&room).unwrap();
    let state = state.allowing_plain_secrets(Allow::PlainSecrets);
    let folder = AccountFolder::of(&state);
    let own = OwnDevice::draw(&mut OsEntropy).unwrap();
    folder.is_in(address(), (&own, ANNA), Vec::new()).unwrap();
    let is_there =
        || matches!(here(&folder).unwrap(), Here::In(_)) && folder.own_device(&address()).is_ok();
    let says = |why: Refused| Err(Fault::NoCredential(why));

    for closed in [Closed::Locked, Closed::Banned] {
        let came = ends(&folder, says(Refused::Closed(closed)), IfClosed::Ask);
        assert_eq!(came, Ok(SignedOut::AccountClosed));
        assert!(is_there(), "she was not asked yet");
    }
    // Her yes is for a closed account, and for no other reason.
    let old = || {
        says(Refused::Update {
            at_least: Said::Nothing,
        })
    };
    assert_eq!(ends(&folder, old(), IfClosed::RemoveAnyway), old());
    assert!(
        is_there(),
        "the program is too old, and the account is open"
    );

    let closed = says(Refused::Closed(Closed::Locked));
    let came = ends(&folder, closed, IfClosed::RemoveAnyway);
    assert_eq!(came, Ok(SignedOut::LeftClosed));
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
    assert!(folder.own_device(&address()).is_err());
}

/// An administrator wants a lost laptop erased, and whoever found it presses "Sign out". RED when the keys go with that: the files would stay, and
/// the laptop could not follow the order any more.
#[test]
fn a_click_on_sign_out_does_not_get_around_an_order_to_erase() {
    let room = Room::new("sign-out-erase");
    let state = StateDir::open(&room).unwrap();
    let state = state.allowing_plain_secrets(Allow::PlainSecrets);
    let folder = AccountFolder::of(&state);
    let own = OwnDevice::draw(&mut OsEntropy).unwrap();
    folder.is_in(address(), (&own, ANNA), Vec::new()).unwrap();
    let ordered = |disk| {
        Ok(SignedOut::Done(Out {
            entry: Place {
                seq: ChainSeq::new(9),
                hash: Hash48::ZERO,
                restores: RestoreEpoch::ZERO,
            },
            by: OrderedBy::Member(MemberId::from_bytes([8; 16])),
            at: Stamp::from_secs(1_800_000_000),
            what: What::Device { disk },
        }))
    };

    for disk in [Disk::Erase, Disk::EraseInADay] {
        let came = ends(&folder, ordered(disk), IfClosed::RemoveAnyway);
        assert_eq!(came, Err(Fault::SignedOut(Ended::TakenOut)));
        assert!(folder.own_device(&address()).is_ok());
    }
    let came = ends(&folder, ordered(Disk::Keep), IfClosed::Ask);
    assert_eq!(came, ordered(Disk::Keep));
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
}
