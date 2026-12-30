//! A restore on its way: `azlin_chain` makes and signs it, it is sent as a document, and `azlin_chain` checks what the device has read.

use std::num::NonZeroU64;

use azlin_chain::{
    verify_record, ChainId, Head, LogEnd, RestoreNotice, RestoreRecord, RestoreRow, RestoreRows,
    RestoreSig, RestoreSigVerifier, RestoreSigner, RowName, StrictTrust, VerifiedRestore,
    RESTORE_RECORD_V2,
};
use azlin_merkle::Hash;
use azlin_seams::{
    hash48, signing_input, AccountId, ChainSeq, FakeScheme, Hash48, KeyId, RestoreEpoch, SigAlg,
    SignatureVerifier, SpaceId, Stamp, VerifyError,
};
use azlin_wire::{
    head::Header,
    ids::HeadNumber,
    limits::{RESTORE_SIGNERS_MOST, SIGNATURES_MOST},
    restore::NotSendable,
    values::Switch,
    verbs::{RestoreAsOf, RestoreOf, Restoring, SignedRestore},
};

fn account(byte: u8) -> AccountId {
    AccountId::from_bytes([byte; 16])
}

fn space(byte: u8) -> SpaceId {
    SpaceId::from_bytes([byte; 16])
}

fn chain(chain: ChainId, seq: u64, before: RestoreEpoch) -> RestoreRow {
    RestoreRow::Chain {
        head: Head {
            chain,
            seq: ChainSeq::new(seq),
            hash: Hash48::from_bytes([seq as u8; 48]),
        },
        before,
    }
}

/// The first and the third space were brought back once before, by the first restore, and their lists go on from there.
const OLDER: RestoreEpoch = RestoreEpoch::new(1);

/// The last entry of a log, number 6.
const SIXTH: LogEnd = LogEnd::Entry {
    number: NonZeroU64::new(6).unwrap(),
    hash: Hash48::from_bytes([0x66; 48]),
};

/// What the copy of a storage had: two accounts and three spaces, one of them empty.
fn copy() -> RestoreRows {
    let none = RestoreEpoch::ZERO;
    let log = |id, end, before| RestoreRow::Log {
        space: space(id),
        end,
        before,
    };
    RestoreRows::new([
        chain(ChainId::team_log(account(1)), 11, none),
        chain(ChainId::team_log(account(2)), 12, none),
        chain(ChainId::space(space(1)), 21, OLDER),
        chain(ChainId::space(space(2)), 22, none),
        chain(ChainId::space(space(3)), 23, OLDER),
        log(1, SIXTH, OLDER),
        log(2, LogEnd::Empty, none),
        log(3, SIXTH, OLDER),
    ])
    .unwrap()
}

fn map_key() -> KeyId {
    KeyId::from_bytes([0xa1; 32])
}

fn name_of(key: &KeyId) -> Hash48 {
    hash48("a key of this test", &[key.as_bytes()])
}

fn signature(record: &RestoreRecord, by: RestoreSigner) -> RestoreSig {
    let key = match by {
        RestoreSigner::MapKey => map_key(),
        RestoreSigner::Group => KeyId::from_bytes([0xb2; 32]),
    };
    RestoreSig {
        by,
        key: name_of(&key),
        sig: FakeScheme::sign(
            &key,
            &signing_input(&RESTORE_RECORD_V2, &record.signed_bytes()),
        ),
    }
}

/// The third restore of this storage, with the rows that somebody may see.
fn restore(may_see: impl Fn(&RowName) -> bool) -> RestoreNotice {
    let rows = copy();
    let mut record = rows
        .record(RestoreEpoch::new(3), Stamp::from_secs(1_798_520_400))
        .unwrap();
    record.signatures = vec![signature(&record, RestoreSigner::MapKey)];
    RestoreNotice {
        record,
        rows: rows.show(may_see).unwrap(),
    }
}

/// The rows of a space that a guest gets.
fn of_space(byte: u8) -> impl Fn(&RowName) -> bool {
    move |name| {
        *name == RowName::Chain(ChainId::space(space(byte))) || *name == RowName::Log(space(byte))
    }
}

/// The rows that a member of the first account gets for its first space.
fn of_a_member(name: &RowName) -> bool {
    of_space(1)(name) || *name == RowName::Chain(ChainId::team_log(account(1)))
}

/// The device knows the map key, and nobody else.
struct Known;

impl RestoreSigVerifier for Known {
    fn verify_signature(
        &self,
        record: &RestoreRecord,
        one: &RestoreSig,
    ) -> Result<(), VerifyError> {
        if one.by != RestoreSigner::MapKey || one.key != name_of(&map_key()) {
            return Err(VerifyError::BadKey);
        }
        FakeScheme.verify(
            SigAlg::Ed25519,
            &FakeScheme::public_key(&map_key()),
            &signing_input(&RESTORE_RECORD_V2, &record.signed_bytes()),
            &one.sig,
        )
    }
}

fn sent(notice: RestoreNotice) -> Vec<u8> {
    SignedRestore::try_from(notice).unwrap().encode().unwrap()
}

/// What a device makes of the bytes: nothing, when they are no document or when the restore in it does not count.
fn believed(bytes: &[u8]) -> Option<VerifiedRestore> {
    let notice = RestoreNotice::from(SignedRestore::decode(bytes).ok()?);
    verify_record(&notice, &StrictTrust::new(&Known)).ok()
}

#[test]
fn a_restore_still_counts_after_its_way() {
    let restore_of_member = restore(of_a_member);
    let before: Vec<RestoreEpoch> = restore_of_member
        .rows
        .iter()
        .map(|shown| shown.row.before())
        .collect();
    assert!(before.contains(&OLDER) && before.contains(&RestoreEpoch::ZERO));
    let read = SignedRestore::decode(&sent(restore_of_member.clone())).unwrap();
    assert_eq!(RestoreNotice::from(read), restore_of_member);

    let member = believed(&sent(restore_of_member)).unwrap();
    assert_eq!(member.epoch(), RestoreEpoch::new(3));
    assert_eq!(member.at(), Stamp::from_secs(1_798_520_400));
    assert_eq!(member.log(&space(1)), Some(SIXTH));
    let seq = |restore: &VerifiedRestore, chain| restore.position(&chain).map(|head| head.seq);
    assert_eq!(
        seq(&member, ChainId::team_log(account(1))),
        Some(ChainSeq::new(11))
    );
    assert_eq!(
        seq(&member, ChainId::space(space(1))),
        Some(ChainSeq::new(21))
    );

    // The second space was empty in the copy. Its guest reads that, and nothing about anybody else.
    let guest = believed(&sent(restore(of_space(2)))).unwrap();
    assert_eq!(guest.log(&space(2)), Some(LogEnd::Empty));
    assert_eq!(guest.log(&space(1)), None);
    assert!(!guest.covers(&ChainId::team_log(account(1))));
}

/// A server that changes anything in the document, such as the number of the last entry, gets nothing by it.
#[test]
fn a_restore_with_one_changed_bit_does_not_count() {
    let bytes = sent(restore(of_a_member));
    assert!(believed(&bytes).is_some());
    for at in 0..bytes.len() {
        for bit in 0..8 {
            let mut changed = bytes.clone();
            changed[at] ^= 1 << bit;
            assert!(believed(&changed).is_none(), "byte {at}, bit {bit}");
        }
    }
}

/// The operator sets one space back: he makes a record with one row, and the node reads the entry out of it.
#[test]
fn a_restore_of_one_space_counts_and_names_its_entry() {
    let rows = RestoreRows::of_space(space(1), SIXTH, OLDER).unwrap();
    let mut record = rows
        .record(RestoreEpoch::new(4), Stamp::from_secs(1_798_520_400))
        .unwrap();
    record.signatures = vec![signature(&record, RestoreSigner::MapKey)];
    let bytes = sent(RestoreNotice {
        record,
        rows: rows.show(|_| true).unwrap(),
    });

    let ask = |byte| RestoreAsOf {
        space: space(byte),
        what: Restoring::SetBack {
            now: HeadNumber::new(9).unwrap(),
            hash: Hash48::from_bytes([9; 48]),
            from: HeadNumber::new(6).unwrap(),
            without_the_gone: Switch::Off,
        },
    };
    let document = SignedRestore::decode(&bytes).unwrap();
    let entry = ask(1).entry(&document).unwrap();
    assert_eq!(
        LogEnd::Entry {
            number: entry.number.non_zero(),
            hash: entry.hash
        },
        SIXTH
    );
    assert_eq!(entry.before, OLDER);
    assert!(ask(2).entry(&document).is_err());

    let restore = believed(&bytes).unwrap();
    assert_eq!(restore.log(&space(1)), Some(SIXTH));
    assert!(!restore.covers(&ChainId::space(space(1))));

    // The signature is over what was set back. A server that calls it a restore of the whole storage, or of another space, gets nothing by it.
    for of in [RestoreOf::Storage, RestoreOf::Space { space: space(2) }] {
        let other = SignedRestore {
            of,
            ..document.clone()
        };
        assert!(!document.says_the_same(&other), "{of:?}");
        assert!(believed(&other.encode().unwrap()).is_none(), "{of:?}");
    }
}

#[test]
fn the_signature_of_the_group_is_not_sent() {
    let mut notice = restore(of_a_member);
    let group = signature(&notice.record, RestoreSigner::Group);
    let with_the_map_key = notice.clone();
    notice.record.signatures.insert(0, group.clone());
    let read = SignedRestore::decode(&sent(notice.clone())).unwrap();
    assert_eq!(RestoreNotice::from(read), with_the_map_key);

    notice.record.signatures = vec![group];
    assert_eq!(
        SignedRestore::try_from(notice),
        Err(NotSendable::NoMapKey),
        "whoever holds the servers has the key of the group"
    );
}

#[test]
fn what_no_device_would_take_is_not_sent() {
    let refused = |change: fn(&mut RestoreNotice)| {
        let mut notice = restore(of_a_member);
        change(&mut notice);
        SignedRestore::try_from(notice).unwrap_err()
    };
    assert_eq!(
        refused(|notice| notice.record.root = Hash::from([7_u8; 32])),
        NotSendable::WeakTree
    );
    assert_eq!(
        refused(|notice| notice.rows[0].path[0] = Hash::from([7_u8; 32])),
        NotSendable::WeakTree
    );
    assert_eq!(
        refused(|notice| notice.record.at = Stamp::from_secs(u64::MAX)),
        NotSendable::Time
    );
    assert_eq!(
        refused(|notice| {
            notice.record.signatures[0].sig = vec![1; SIGNATURES_MOST as usize + 1];
        }),
        NotSendable::Signature
    );
    assert_eq!(
        refused(|notice| {
            let one = notice.record.signatures[0].clone();
            notice.record.signatures = vec![one; RESTORE_SIGNERS_MOST as usize + 1];
        }),
        NotSendable::TooManySigners
    );
    assert_eq!(
        SignedRestore::try_from(restore(|_| true)).unwrap_err(),
        NotSendable::TooManyRows,
        "nobody gets the rows of all spaces"
    );
}
