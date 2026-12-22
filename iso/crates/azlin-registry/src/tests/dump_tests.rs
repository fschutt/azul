//! S9A-10 `dump_load_roundtrip`: an account moves between groups whole (planning/architecture.md
//! section 2.4). Dump, load into an empty registry: the same account digest; rows of other accounts
//! are not in the dump; a changed byte is refused; an existing account is not overwritten; an account
//! with more rows than one page is complete.

use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, DayStart, MemberId, SealedBlob, SmallText};

use crate::digest::{account_digest, registry_digest};
use crate::dump::{dump_account, load_dump, AccountDump, DUMP_MAGIC};
use crate::error::{CanonError, DumpError};
use crate::rows::{LogAction, LogLine, RevocationRow, RevocationSubject, RevokeReason};
use crate::testkit::{golden_registry, FaultyRead, Fixture};
use crate::{Change, DeviceState, MemRegistry, MemberState, PageLimit, RegistryRead, StoreError};

fn day(n: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(1_800_000_000 + n * 86_400))
}

/// A business account with members, devices, families, revocations, a log and an OPAQUE setup, and
/// a second account that must stay out of its dump.
fn two_accounts() -> (Fixture, AccountId, AccountId) {
    let mut f = Fixture::business(2, 4);
    let a = f.account;
    let devices = f.reg.devices_page(&a, None, PageLimit::MAX).unwrap();
    let mut changes = Vec::new();
    for (index, device) in devices.iter().enumerate() {
        if index % 2 == 0 {
            let (family, _) = f.add_family(device.device).unwrap();
            changes.push(Change::PutRevocation(RevocationRow {
                subject: RevocationSubject::Family(family),
                at: day(1),
                reason: RevokeReason::Reuse,
                prune_after: None,
            }));
        }
    }
    changes.push(Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Device(devices[0].device),
        at: day(2),
        reason: RevokeReason::DeviceRemoved,
        prune_after: None,
    }));
    changes.push(Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Member(a, f.members[0]),
        at: day(2),
        reason: RevokeReason::MemberRemoved,
        prune_after: None,
    }));
    // revocations that belong to no account: a credential nonce and a key epoch
    changes.push(Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::CredentialNonce(crate::base::CredentialNonce::from_bytes(
            [1; 16],
        )),
        at: day(2),
        reason: RevokeReason::Operator,
        prune_after: Some(day(3)),
    }));
    for n in 0..7u64 {
        changes.push(Change::AppendLog(LogLine {
            account: a,
            at: day(n),
            action: LogAction::Lockdown,
            by: None,
            detail: SmallText::new("note").unwrap(),
        }));
    }
    f.reg.seed(&changes);
    let mut row = f.reg.account(&a).unwrap().unwrap();
    row.opaque_setup = Some(SealedBlob::from_slice(&[0xa5; 100]).unwrap());
    f.reg.seed(&[Change::PutAccount(row)]);

    // the second account
    let b = AccountId::from_bytes([0xb0; 16]);
    let owner_b = MemberId::from_bytes([0xb1; 16]);
    let account_b = f.account_row(b, crate::base::AccountKind::Personal);
    let member_b = f.member_row(
        b,
        owner_b,
        crate::base::AccountRole::Owner,
        MemberState::Active,
    );
    f.reg
        .seed(&[Change::PutAccount(account_b), Change::PutMember(member_b)]);
    let device_b = f.add_device(b, owner_b, DeviceState::Active);
    let (family_b, _) = f.add_family(device_b).unwrap();
    f.reg.seed(&[Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Family(family_b),
        at: day(1),
        reason: RevokeReason::Idle,
        prune_after: None,
    })]);
    (f, a, b)
}

/// S9A-10: dump then load gives the same digest; the other account is not in the dump.
#[test]
fn s9a_10_dump_load_roundtrip() {
    let (f, a, b) = two_accounts();
    let dump = dump_account(&f.reg, &a).unwrap();
    assert_eq!(dump.account.account, a);
    assert_eq!(dump.members.len(), 1 + 2 + 4);
    assert!(!dump.devices.is_empty() && !dump.families.is_empty());
    assert_eq!(dump.log.len(), 7);
    assert_eq!(dump.digest, account_digest(&f.reg, &a).unwrap());
    assert_eq!(dump.rows_digest(), dump.digest);
    // rows of the other account are not in it
    assert!(dump.members.iter().all(|r| r.account == a));
    assert!(dump.devices.iter().all(|r| r.account == a));
    assert!(dump.families.iter().all(|r| r.account == a));
    assert!(dump.log.iter().all(|r| r.account == a));
    // the revocations are the ones tied to the account's families, devices and members
    assert!(dump
        .revocations
        .iter()
        .any(|r| matches!(r.subject, RevocationSubject::Member(..))));
    assert!(dump
        .revocations
        .iter()
        .any(|r| matches!(r.subject, RevocationSubject::Device(..))));
    assert!(dump
        .revocations
        .iter()
        .any(|r| matches!(r.subject, RevocationSubject::Family(..))));
    assert!(!dump
        .revocations
        .iter()
        .any(|r| matches!(r.subject, RevocationSubject::CredentialNonce(..))));
    let b_families: Vec<_> = f.reg.families_page(&b, None, PageLimit::MAX).unwrap();
    for family in &b_families {
        assert!(!dump
            .revocations
            .iter()
            .any(|r| r.subject == RevocationSubject::Family(family.family)));
    }

    // loaded into an empty registry: the same account digest, the same rows, the OPAQUE setup byte for byte
    let mut empty = MemRegistry::new();
    load_dump(&mut empty, &dump).unwrap();
    assert_eq!(account_digest(&empty, &a).unwrap(), dump.digest);
    assert_eq!(empty.account(&a).unwrap(), f.reg.account(&a).unwrap());
    assert_eq!(
        empty
            .account(&a)
            .unwrap()
            .unwrap()
            .opaque_setup
            .unwrap()
            .as_bytes(),
        &[0xa5; 100][..]
    );
    assert_eq!(
        empty.account(&b).unwrap(),
        None,
        "the other account was not moved"
    );
    assert_eq!(empty.account_count(), 1);
    // the loaded registry dumps to the same dump
    let again = dump_account(&empty, &a).unwrap();
    assert_eq!(again.digest, dump.digest);
    assert_eq!(again.members, dump.members);
    assert_eq!(again.devices, dump.devices);
    assert_eq!(again.families, dump.families);
    assert_eq!(again.revocations, dump.revocations);
    assert_eq!(again.log, dump.log);

    // a whole registry of two accounts is the same state as the two moved one by one
    let dump_b = dump_account(&f.reg, &b).unwrap();
    let mut both = MemRegistry::new();
    load_dump(&mut both, &dump).unwrap();
    load_dump(&mut both, &dump_b).unwrap();
    assert_eq!(account_digest(&both, &b).unwrap(), dump_b.digest);
    assert_eq!(both.account_count(), 2);
    assert_ne!(
        registry_digest(&both).unwrap(),
        registry_digest(&empty).unwrap()
    );
    // the byte form round-trips and loads
    let bytes = dump.to_bytes();
    assert!(bytes
        .windows(DUMP_MAGIC.len())
        .any(|w| w == DUMP_MAGIC.as_bytes()));
    let decoded = AccountDump::from_bytes(&bytes).unwrap();
    assert_eq!(decoded, dump);
    let mut third = MemRegistry::new();
    load_dump(&mut third, &decoded).unwrap();
    assert_eq!(account_digest(&third, &a).unwrap(), dump.digest);
}

/// A dump with one changed byte is refused: a changed field is a `DigestMismatch`; a changed byte of
/// the byte form is a malformed dump or a digest mismatch, never a loaded account.
#[test]
fn s9a_10_a_changed_byte_is_refused() {
    let (f, a, _) = two_accounts();
    let dump = dump_account(&f.reg, &a).unwrap();
    let mut empty = MemRegistry::new();

    // a field changed in the typed dump
    let mut changed = dump.clone();
    changed.account.seats += 1;
    assert_eq!(
        load_dump(&mut empty, &changed),
        Err(DumpError::DigestMismatch)
    );
    let mut changed = dump.clone();
    let blob = changed.account.opaque_setup.clone().unwrap();
    let mut bytes = blob.as_bytes().to_vec();
    bytes[0] ^= 0x01;
    changed.account.opaque_setup = Some(SealedBlob::new(bytes).unwrap());
    assert_eq!(
        load_dump(&mut empty, &changed),
        Err(DumpError::DigestMismatch),
        "one flipped byte of the setup"
    );
    let mut changed = dump.clone();
    changed.digest[31] ^= 0x01;
    assert_eq!(
        load_dump(&mut empty, &changed),
        Err(DumpError::DigestMismatch),
        "one flipped byte of the digest"
    );
    let mut changed = dump.clone();
    changed.members.pop();
    assert_eq!(
        load_dump(&mut empty, &changed),
        Err(DumpError::DigestMismatch),
        "a missing row"
    );
    let mut changed = dump.clone();
    changed.log.reverse();
    assert_eq!(
        load_dump(&mut empty, &changed),
        Err(DumpError::DigestMismatch),
        "the log in another order"
    );
    assert_eq!(
        empty.account_count(),
        0,
        "nothing was written by a refused dump"
    );

    // the byte form: every position of a sample, one bit each
    let bytes = dump.to_bytes();
    let step = (bytes.len() / 1_500).max(1);
    let mut refused = 0;
    for position in (0..bytes.len()).step_by(step) {
        let mut flipped = bytes.clone();
        flipped[position] ^= 0x04;
        match AccountDump::from_bytes(&flipped) {
            Err(DumpError::Malformed(_)) => refused += 1,
            Ok(decoded) => {
                let result = load_dump(&mut empty, &decoded);
                assert!(
                    matches!(
                        result,
                        Err(DumpError::DigestMismatch | DumpError::ForeignRow)
                    ),
                    "byte {position}: {result:?}"
                );
                refused += 1;
            }
            Err(other) => panic!("byte {position}: {other:?}"),
        }
    }
    assert!(refused >= 100);
    assert_eq!(empty.account_count(), 0);
    // the bytes must be all there and none left over
    assert!(matches!(
        AccountDump::from_bytes(&bytes[..bytes.len() - 1]),
        Err(DumpError::Malformed(CanonError::Truncated))
    ));
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(matches!(
        AccountDump::from_bytes(&longer),
        Err(DumpError::Malformed(CanonError::TrailingBytes))
    ));
    assert!(matches!(
        AccountDump::from_bytes(&[]),
        Err(DumpError::Malformed(_))
    ));
}

/// Loading an existing account is refused, and so is a row that belongs to another account or a
/// device or family that already exists; nothing is overwritten and nothing is written.
#[test]
fn s9a_10_loading_an_existing_account_is_refused() {
    let (f, a, b) = two_accounts();
    let dump = dump_account(&f.reg, &a).unwrap();
    let mut target = f.reg.clone();
    let before = registry_digest(&target).unwrap();
    assert_eq!(load_dump(&mut target, &dump), Err(DumpError::Exists));
    assert_eq!(registry_digest(&target).unwrap(), before);
    // the account is not there but one of its devices is (it belongs to another account there)
    let mut other = MemRegistry::new();
    let stolen = dump.devices[0].clone();
    other.seed(&[Change::PutDevice(crate::DeviceRow {
        account: b,
        ..stolen
    })]);
    assert_eq!(load_dump(&mut other, &dump), Err(DumpError::Exists));
    assert_eq!(other.account_count(), 0);
    // a dump whose rows are of another account is refused even when its digest was made to match
    let mut forged = dump.clone();
    forged.members[0].account = b;
    forged.digest = forged.rows_digest();
    assert_eq!(
        load_dump(&mut MemRegistry::new(), &forged),
        Err(DumpError::ForeignRow)
    );
    let mut forged = dump.clone();
    forged.revocations.push(RevocationRow {
        subject: RevocationSubject::CredentialNonce(crate::base::CredentialNonce::from_bytes(
            [9; 16],
        )),
        at: day(1),
        reason: RevokeReason::Operator,
        prune_after: None,
    });
    forged.digest = forged.rows_digest();
    assert_eq!(
        load_dump(&mut MemRegistry::new(), &forged),
        Err(DumpError::ForeignRow)
    );
    // there is nothing to dump for an account that is not there
    assert_eq!(
        dump_account(&f.reg, &AccountId::from_bytes([0xee; 16])),
        Err(DumpError::NotFound)
    );
    // a failed read while dumping is an error, never a smaller dump
    let faulty = FaultyRead::new(&f.reg, 3);
    assert_eq!(
        dump_account(&faulty, &a),
        Err(DumpError::Store(StoreError::Unavailable))
    );
}

/// Every check of `load_dump` stands on its own. A registry that holds ONE row of the account (the
/// account's row, a member, a device or a family: the other rows are not there to say so) refuses the
/// dump as `Exists`. A dump with ONE row of another account in one place (a member, a device, a
/// family, a log line, or a revocation that is not tied to the account) is a `ForeignRow` even when
/// its digest was made to match. A refusal writes nothing.
#[test]
fn s9a_10_every_check_of_load_dump_stands_on_its_own() {
    use crate::base::{CredentialNonce, DeviceId, FamilyId, KeyEpoch, MetaGroupId};

    let (f, a, b) = two_accounts();
    let dump = dump_account(&f.reg, &a).unwrap();
    let nothing = format!("{:?}", MemRegistry::new());

    let one_row = [
        (
            "the account's row",
            Change::PutAccount(dump.account.clone()),
        ),
        ("a member", Change::PutMember(dump.members[0].clone())),
        ("a device", Change::PutDevice(dump.devices[0].clone())),
        ("a family", Change::PutFamily(dump.families[0].clone())),
    ];
    for (what, change) in one_row {
        let mut target = MemRegistry::new();
        target.seed(&[change]);
        let before = format!("{target:?}");
        assert_eq!(
            load_dump(&mut target, &dump),
            Err(DumpError::Exists),
            "{what} alone"
        );
        assert_eq!(format!("{target:?}"), before, "{what}: nothing was written");
    }

    let refuses = |what: &str, mut forged: AccountDump| {
        forged.digest = forged.rows_digest();
        let mut target = MemRegistry::new();
        assert_eq!(
            load_dump(&mut target, &forged),
            Err(DumpError::ForeignRow),
            "{what}"
        );
        assert_eq!(
            format!("{target:?}"),
            nothing,
            "{what}: nothing was written"
        );
    };
    let mut forged = dump.clone();
    forged.members[0].account = b;
    refuses("a member of another account", forged);
    let mut forged = dump.clone();
    forged.devices[0].account = b;
    refuses("a device of another account", forged);
    let mut forged = dump.clone();
    forged.families[0].account = b;
    refuses("a family of another account", forged);
    let mut forged = dump.clone();
    forged.log[0].account = b;
    refuses("a log line of another account", forged);
    for (what, subject) in [
        (
            "a family that is not in the dump",
            RevocationSubject::Family(FamilyId::from_bytes([0xf1; 16])),
        ),
        (
            "a device that is not in the dump",
            RevocationSubject::Device(DeviceId::from_bytes([0xd1; 16])),
        ),
        (
            "a member of another account",
            RevocationSubject::Member(b, f.members[0]),
        ),
        (
            "a key epoch",
            RevocationSubject::KeyEpoch(MetaGroupId::FIRST, KeyEpoch::new(1)),
        ),
        (
            "a credential nonce",
            RevocationSubject::CredentialNonce(CredentialNonce::from_bytes([7; 16])),
        ),
    ] {
        let mut forged = dump.clone();
        forged.revocations.push(RevocationRow {
            subject,
            at: day(1),
            reason: RevokeReason::Operator,
            prune_after: None,
        });
        refuses(&format!("a revocation of {what}"), forged);
    }
    // the dump itself, with every one of its own rows, loads
    let mut target = MemRegistry::new();
    load_dump(&mut target, &dump).unwrap();
    assert_eq!(account_digest(&target, &a).unwrap(), dump.digest);
}

/// A dump of an account with more rows than one page is complete (the account move is whole).
#[test]
fn s9a_10_a_dump_of_an_account_with_more_rows_than_a_page_is_complete() {
    let mut f = Fixture::business(1, 1);
    let (account, owner) = (f.account, f.owner);
    let mut changes = Vec::new();
    for _ in 0..2_150 {
        let member = MemberId::from_bytes(f.rng.bytes::<16>());
        changes.push(Change::PutMember(f.member_row(
            account,
            member,
            crate::base::AccountRole::Member,
            MemberState::Active,
        )));
    }
    for _ in 0..2_050 {
        let device = crate::base::DeviceId::from_bytes(f.rng.bytes::<16>());
        let row = f.device_row(account, owner, device, DeviceState::Active);
        let token = crate::base::TokenHash::from_bytes(f.rng.bytes::<32>());
        let family = crate::family::first(
            account,
            owner,
            device,
            crate::base::FamilyId::from_bytes(f.rng.bytes::<16>()),
            token,
            day(0),
        );
        changes.push(Change::PutDevice(row));
        changes.push(Change::PutFamily(family));
    }
    f.reg.seed(&changes);
    // the owner has 2,050 devices: the reads of one member's devices are bounded, but the account
    // dump pages by account and is complete
    let dump = dump_account(&f.reg, &account).unwrap();
    assert_eq!(dump.members.len(), 3 + 2_150);
    assert_eq!(dump.devices.len(), 5 + 2_050);
    assert_eq!(dump.families.len(), 2_050);
    let mut target = MemRegistry::new();
    load_dump(&mut target, &dump).unwrap();
    assert_eq!(account_digest(&target, &account).unwrap(), dump.digest);
    assert_eq!(
        target
            .members_page(&account, None, PageLimit::MAX)
            .unwrap()
            .len(),
        1_000
    );
    // the golden registry round-trips too (every kind of row)
    let golden = golden_registry();
    let id = golden
        .accounts_page(None, PageLimit::ONE)
        .unwrap()
        .remove(0)
        .account;
    let golden_dump = dump_account(&golden, &id).unwrap();
    let mut moved = MemRegistry::new();
    load_dump(&mut moved, &golden_dump).unwrap();
    assert_eq!(
        account_digest(&moved, &id).unwrap(),
        account_digest(&golden, &id).unwrap()
    );
}
