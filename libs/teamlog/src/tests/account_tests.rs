//! The number of an account belongs to its first entry (`account.rs`).

use azlin_policy::Policy;
use azlin_seams::{AccountId, AccountKind, FakeSets};

use super::kit::{account, at, delegate_key, device, genesis_op, keys, member, names_key, random};
use super::signed::{newest, trusted, SignedKit};
use crate::account::{account_number, AccountRandom};
use crate::admit::Refusal;
use crate::codec::EntryCodec;
use crate::ops::Op;
use crate::proposal::Signer;
use crate::replay::replay;
use crate::state::TeamState;

/// Eve hears the number of the account that Anna is about to open, and sends its first entry before her. The
/// number says whose device opens it, so hers is refused, whatever she writes into it.
#[test]
fn the_number_of_an_account_is_the_hash_of_its_first_entry() {
    let empty = SignedKit::empty();
    let opens = |first: u8, random: AccountRandom| {
        let genesis = Op::Genesis {
            owner: member(1),
            device: device(first),
            member_keys: keys(101),
            device_keys: keys(first),
            random,
            policy: Policy::defaults(AccountKind::Team),
            names_key: names_key(),
        };
        let entry = empty.entry(Signer::Device(device(first)), genesis, &[], None);
        assert_eq!(entry.account, account(), "each of them names this account");
        empty.verdict(&entry)
    };
    assert_eq!(opens(1, random()), Ok(()));
    let mut other = *random().as_bytes();
    other[15] ^= 1;
    let other = AccountRandom::from_bytes(other);
    for (who, first, random) in [
        ("another device, the same random bytes", 2, random()),
        ("the same device, other random bytes", 1, other),
        ("another device, other random bytes", 2, other),
    ] {
        assert_eq!(opens(first, random), Err(Refusal::NotItsNumber), "{who}");
    }
}

/// The number, computed by hand from the text of the plan: SHA-384 over the name of the format, and over each part
/// with its length in front. The first 16 bytes of it.
#[test]
fn the_number_of_an_account_has_these_bytes() {
    let key = delegate_key(1);
    let again = azlin_seams::hash48(
        "azlin-account-v1",
        &[&[&[0u8, 3], key.keys()].concat(), random().as_bytes()],
    );
    let number = account_number(&key, &random());
    assert_eq!(number.as_bytes()[..], again.as_bytes()[..16]);
    assert_eq!(number, account());
}

/// A device that reads the log of an account computes the number as well. A server that shows it the log of
/// another account under this number is found out at the first entry.
#[test]
fn a_reader_refuses_the_log_of_another_account_under_this_number() {
    let kit = SignedKit::new(AccountKind::Team);
    let read = |number: AccountId| {
        let entries: Vec<_> = kit.log.iter().map(|(entry, _)| entry.clone()).collect();
        let stamps: Vec<_> = kit.log.iter().map(|(_, stamp)| *stamp).collect();
        let start = TeamState::empty(number);
        let head = newest(&stamps);
        replay(
            start,
            &entries,
            &FakeSets,
            &trusted(),
            &EntryCodec,
            &stamps,
            head,
        )
    };
    assert_eq!(
        read(account()).map(|state| state.state_hash()),
        Ok(kit.state.state_hash())
    );
    let another = AccountId::from_bytes([0x44; 16]);
    assert!(matches!(read(another), Err((0, Refusal::Chain(_)))));
    // The same entry, signed for that number: the signature holds, and the number does not.
    let mut forged = SignedKit::empty();
    forged.state = TeamState::empty(another);
    let entry = forged.entry_by(1, &[], genesis_op(AccountKind::Team));
    let state = TeamState::empty(another);
    let stamps = [at(1_010)];
    let found = replay(
        state,
        &[entry],
        &FakeSets,
        &trusted(),
        &EntryCodec,
        &stamps,
        at(1_010),
    );
    assert_eq!(found.err(), Some((0, Refusal::NotItsNumber)));
}
