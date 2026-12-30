//! Several orders in one entry.

use azlin_regbase::{
    AccountId, AnchorSet, DayStart, DeviceId, FamilyId, LeaderTime, MemberId, MetaGroupId,
    UserGroupId,
};
use azlin_seams::ByteCount;

use super::support::{credential_key, entry, refresh};
use crate::digest::registry_digest;
use crate::dispatch::{apply, apply_batch, Answer, Command, Stopped};
use crate::entries::{EntriesLimit, EntryKey, EntryRow, LogMark, LogOf};
use crate::error::StoreError;
use crate::rows::{
    AccountRow, DeviceRow, FamilyRow, GroupMemberRow, GroupPolicyRow, GroupRow, KeyEpochRow,
    KeyState, MemberRow, RevocationRow, RevocationSubject, VoterSet,
};
use crate::session::RefreshOutcome;
use crate::store::{
    Change, GroupMemberKey, KeyEpochKey, LogSeq, LoggedLine, MemRegistry, PageLimit, RegistryRead,
    RegistryStore,
};
use crate::testkit::{Fixture, TestToken};

/// Three refreshes of one device: a good one, one for a key that is not in use, and one with the
/// token that the first one gave out.
fn three(fx: &mut Fixture) -> Vec<Command> {
    let old = credential_key(fx, 1, KeyState::Previous);
    let now = credential_key(fx, 2, KeyState::Active);
    let first = TestToken::from_bytes([7; 32]);
    let second = TestToken::from_bytes([8; 32]);
    vec![
        refresh(fx, fx.token.hash, &first, now),
        refresh(fx, first.hash, &second, old),
        refresh(fx, first.hash, &second, now),
    ]
}

#[test]
fn each_order_sees_what_the_one_before_it_wrote() {
    let mut fx = Fixture::personal();
    let orders = three(&mut fx);
    let entry = entry(&fx, 10);

    let mut together = fx.reg.clone();
    let answers = apply_batch(&mut together, &entry, &orders).expect("the store answers");
    assert!(matches!(
        answers[0].answer,
        Answer::Refresh(RefreshOutcome::Granted(_))
    ));
    // the second is refused, and the third counts all the same
    assert_eq!(
        answers[1].answer,
        Answer::Stopped(Stopped::AnotherKeyIsActive)
    );
    assert!(matches!(
        answers[2].answer,
        Answer::Refresh(RefreshOutcome::Granted(_))
    ));

    // one after the other, each in an entry of its own, ends with the same registry
    let mut single = fx.reg.clone();
    for order in &orders {
        let applied = apply(&single, &entry, order).expect("the store answers");
        single.commit(&applied.changes).expect("the store takes it");
    }
    assert_eq!(registry_digest(&together), registry_digest(&single));
}

/// A registry whose disk is full after some commits.
struct FullAfter {
    reg: MemRegistry,
    commits: usize,
}

macro_rules! read_from_the_registry {
    ($($(#[$meta:meta])* fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        impl RegistryRead for FullAfter {
            $(
                fn $name(&self $(, $arg: $ty)*) -> Result<$ret, StoreError> {
                    self.reg.$name($($arg),*)
                }
            )*
        }
    };
}

// it writes out every read method here, so this file names the types of all of them
registry_read_methods!(read_from_the_registry);

impl RegistryStore for FullAfter {
    fn commit(&mut self, changes: &[Change]) -> Result<(), StoreError> {
        let Some(left) = self.commits.checked_sub(1) else {
            return Err(StoreError::Unavailable);
        };
        self.commits = left;
        self.reg.commit(changes)
    }
}

#[test]
fn a_disk_that_fails_ends_the_whole_batch() {
    let mut fx = Fixture::personal();
    let orders = three(&mut fx);
    let entry = entry(&fx, 10);
    for commits in 0..orders.len() {
        let mut store = FullAfter {
            reg: fx.reg.clone(),
            commits,
        };
        // no answers at all: nobody hears "granted" for something that is not stored
        assert_eq!(
            apply_batch(&mut store, &entry, &orders),
            Err(StoreError::Unavailable)
        );
    }
}
