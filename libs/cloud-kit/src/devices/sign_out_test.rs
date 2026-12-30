//! What stays on a computer whose account is closed. No server is asked: its answer stands in the test.

use azlin_client::{
    enroll::OwnDevice,
    first::{AccountAddress, AzlinText},
};
use azlin_session::{Closed, Said};
use azul_storage::footprint::Allow;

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
    let name = format!("azlin-sign-out-closed-{}", std::process::id());
    let state = StateDir::open(&std::env::temp_dir().join(name)).unwrap();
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
    std::fs::remove_dir_all(state.path()).unwrap();
}
