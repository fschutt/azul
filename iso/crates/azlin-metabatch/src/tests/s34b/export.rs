//! What arrives is what left, or the account stays where it was.

use azlin_proto::control::ReadOnlyWhy;
use azlin_regbase::{AccountId, LogIndex};
use azlin_registry::testkit::FaultyRead;
use azlin_registry::{account_digest, MemRegistry, RegistryRead, StoreError};
use azlin_seams::Hash48;

use super::support::{account, company, hold, Rows};
use crate::export::{
    export_all, import_all, AccountPart, ExportError, ImportError, MoveManifest, PartBlob,
    PartError, PartName, RegistryPart, Stored,
};

const HELD: LogIndex = LogIndex::new(50);
const READ: LogIndex = LogIndex::new(51);

/// One group in which every part is a [`Rows`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group(Vec<Rows>);

impl Group {
    fn with(account: AccountId) -> Group {
        let rows = |name: PartName| Rows::with(name, account, &format!("rows of {}", name.name()));
        Group(PartName::ALL.into_iter().map(rows).collect())
    }

    fn empty() -> Group {
        Group(PartName::ALL.into_iter().map(Rows::empty).collect())
    }

    fn export(&self, account: AccountId) -> Result<(Vec<PartBlob>, MoveManifest), ExportError> {
        let parts: Vec<&dyn AccountPart> = self.0.iter().map(|p| p as &dyn AccountPart).collect();
        export_all(&parts, &account, READ, HELD)
    }

    fn import(
        &mut self,
        account: AccountId,
        blobs: &[PartBlob],
        manifest: &MoveManifest,
    ) -> Result<(), ImportError> {
        let mut parts: Vec<&mut dyn AccountPart> = self
            .0
            .iter_mut()
            .map(|p| p as &mut dyn AccountPart)
            .collect();
        import_all(&mut parts, &account, blobs, manifest)
    }
}

/// The hash is the same on both sides and in every release: this one was made with Python's hashlib over the same layout.
#[test]
fn the_hash_of_an_account_is_what_it_always_was() {
    let (_, manifest) = Group::with(account(1)).export(account(1)).unwrap();
    assert_eq!(
        manifest.total().to_string(),
        "e8d30d1a86b7af6059868ff60bb6e5747c42ce0ba212ce9b822273b989f592490d699d372ee29cdeae6f18ab0840f675"
    );
    let (_, again) = Group::with(account(1)).export(account(1)).unwrap();
    assert_eq!(manifest, again);
}

/// One changed byte in any part, another account, or the same rows under another part: each gives another hash.
#[test]
fn the_hash_covers_everything() {
    let whole = Group::with(account(1));
    let (_, manifest) = whole.export(account(1)).unwrap();
    let mut seen = vec![manifest.total()];
    for n in 0..PartName::ALL.len() {
        let mut other = whole.clone();
        let rows = other.0[n].of.get_mut(&account(1)).unwrap();
        rows[0] ^= 1;
        seen.push(other.export(account(1)).unwrap().1.total());
    }
    seen.push(
        Group::with(account(2))
            .export(account(2))
            .unwrap()
            .1
            .total(),
    );
    let mut swapped = whole.clone();
    let of = |n: usize| whole.0[n].of[&account(1)].clone();
    swapped.0[0].of.insert(account(1), of(1));
    swapped.0[1].of.insert(account(1), of(0));
    seen.push(swapped.export(account(1)).unwrap().1.total());
    let all = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), all, "two of them have the same hash");
}

/// A manifest whose parts were changed on the way does not become one.
#[test]
fn a_manifest_that_does_not_add_up_is_none() {
    let (_, manifest) = Group::with(account(1)).export(account(1)).unwrap();
    let received = |account: AccountId, parts: Vec<(PartName, Hash48)>| {
        MoveManifest::received(account, parts, manifest.total())
    };
    let parts = manifest.parts().to_vec();
    assert_eq!(received(account(1), parts.clone()), Some(manifest.clone()));
    assert_eq!(received(account(2), parts.clone()), None);
    let mut swapped = parts.clone();
    swapped.swap(0, 1);
    assert_eq!(received(account(1), swapped), None);
    let mut changed = parts.clone();
    changed[0].1 = parts[1].1;
    assert_eq!(received(account(1), changed), None);
    assert_eq!(received(account(1), parts[1..].to_vec()), None);
}

/// Entry 50 holds the writes back. A group that was read at entry 49 may miss the last file.
#[test]
fn what_was_read_before_the_hold_does_not_leave() {
    let group = Group::with(account(1));
    let parts: Vec<&dyn AccountPart> = group.0.iter().map(|p| p as &dyn AccountPart).collect();
    let export = |read: u64| export_all(&parts, &account(1), LogIndex::new(read), HELD);
    assert_eq!(
        export(49),
        Err(ExportError::BeforeTheHold {
            read: LogIndex::new(49),
            held: HELD
        })
    );
    assert!(export(50).is_ok());
    assert!(export(51).is_ok());
}

/// Nobody gets half an account: a part that is missing, or cannot be read, stops the export.
#[test]
fn half_an_account_does_not_leave() {
    let group = Group::with(account(1));
    let parts: Vec<&dyn AccountPart> = group.0.iter().map(|p| p as &dyn AccountPart).collect();
    let mut turned = parts.clone();
    turned.swap(0, 1);
    for wrong in [&parts[1..], &parts[..1], &turned[..], &[]] {
        assert_eq!(
            export_all(wrong, &account(1), READ, HELD),
            Err(ExportError::WrongParts)
        );
    }
    let mut without = group.clone();
    without.0[1] = Rows::empty(PartName::Objects);
    assert_eq!(
        without.export(account(1)),
        Err(ExportError::Part(
            PartName::Objects,
            PartError::NoSuchAccount
        ))
    );
}

/// Each way in which a transfer goes wrong. The new group is afterwards what it was before.
#[test]
fn every_part_is_checked_before_the_first_is_written() {
    let (blobs, manifest) = Group::with(account(1)).export(account(1)).unwrap();
    let last = PartName::Objects;
    let refused = |blobs: &[PartBlob], manifest: &MoveManifest| {
        let mut group = Group::empty();
        let why = group.import(account(1), blobs, manifest).unwrap_err();
        assert_eq!(group, Group::empty(), "something was written: {why}");
        why
    };

    let mut changed = blobs.clone();
    *changed[1].rows.last_mut().unwrap() ^= 1;
    assert_eq!(
        refused(&changed, &manifest),
        ImportError::HashMismatch(last)
    );
    assert_eq!(refused(&blobs[..1], &manifest), ImportError::WrongParts);
    let mut more = blobs.clone();
    more.push(blobs[1].clone());
    assert_eq!(refused(&more, &manifest), ImportError::WrongParts);
    let mut turned = blobs.clone();
    turned.swap(0, 1);
    assert_eq!(refused(&turned, &manifest), ImportError::WrongParts);

    let (others, of_another) = Group::with(account(2)).export(account(2)).unwrap();
    assert_eq!(refused(&blobs, &of_another), ImportError::OtherAccount);
    assert!(matches!(
        refused(&others, &manifest),
        ImportError::HashMismatch(_)
    ));

    // the last part is of another account, and its hash is right: only the part itself sees it
    let mut foreign = blobs.clone();
    foreign[1].rows = others[1].rows.clone();
    let parts: Vec<_> = foreign
        .iter()
        .map(|b| (b.part, b.hash(&account(1))))
        .collect();
    let honest = MoveManifest::received(account(1), parts.clone(), total(&parts)).unwrap();
    assert_eq!(
        refused(&foreign, &honest),
        ImportError::Part(last, PartError::Foreign)
    );
}

/// The hash over parts, as somebody else would make it.
fn total(parts: &[(PartName, Hash48)]) -> Hash48 {
    let mut hash = azlin_seams::Hash48Writer::new("azlin-account-move-v1");
    hash.part(account(1).as_bytes());
    for (name, part) in parts {
        hash.part(name.name().as_bytes());
        hash.part(part.as_bytes());
    }
    hash.finish()
}

/// The server failed after the first part. The same call again writes the other one.
#[test]
fn an_import_that_broke_off_goes_on() {
    let (blobs, manifest) = Group::with(account(1)).export(account(1)).unwrap();
    let mut group = Group::empty();
    group.0[0].import(&account(1), &blobs[0].rows).unwrap();
    assert_eq!(group.import(account(1), &blobs, &manifest), Ok(()));
    assert_eq!(group, Group::with(account(1)));
    // and once more, when only the answer was lost
    assert_eq!(group.import(account(1), &blobs, &manifest), Ok(()));
    assert_eq!(group, Group::with(account(1)));
}

/// The group has other rows of this account. They are not written over, and the parts before them are not written either.
#[test]
fn other_rows_of_the_account_are_not_written_over() {
    let (blobs, manifest) = Group::with(account(1)).export(account(1)).unwrap();
    let mut group = Group::empty();
    group.0[1] = Rows::with(PartName::Objects, account(1), "older files");
    let before = group.clone();
    assert_eq!(
        group.import(account(1), &blobs, &manifest),
        Err(ImportError::Part(PartName::Objects, PartError::Exists))
    );
    assert_eq!(group, before);
}

fn rows_of(registry: &mut MemRegistry, account: &AccountId) -> Vec<u8> {
    match RegistryPart::new(registry).stored(account).unwrap() {
        Stored::Rows(rows) => rows,
        Stored::Nothing => panic!("the registry has no such account"),
    }
}

/// A company with its members, devices and sessions moves as a whole.
#[test]
fn the_registry_gives_the_whole_account() {
    let (mut from, account) = company(true);
    let rows = rows_of(&mut from, &account);
    let mut to = MemRegistry::new();
    let mut part = RegistryPart::new(&mut to);
    assert_eq!(part.stored(&account), Ok(Stored::Nothing));
    assert_eq!(part.check(&account, &rows), Ok(()));
    assert_eq!(part.import(&account, &rows), Ok(()));
    assert_eq!(
        account_digest(&to, &account).unwrap(),
        account_digest(&from, &account).unwrap()
    );
    assert_eq!(rows_of(&mut to, &account), rows);
    let row = to.account(&account).unwrap().unwrap();
    assert!(
        row.holds.contains(ReadOnlyWhy::Moving),
        "the copy takes writes"
    );
    assert_eq!(
        RegistryPart::new(&mut to).import(&account, &rows),
        Err(PartError::Exists)
    );
}

/// Somebody signs in while the rows are read: the copy would be old. So an account that takes writes does not leave.
#[test]
fn an_account_that_takes_writes_does_not_leave() {
    let (mut from, account) = company(false);
    assert_eq!(
        RegistryPart::new(&mut from).stored(&account),
        Err(PartError::NotHeld)
    );
    // rows that somebody sends all the same
    let open = azlin_registry::dump_account(&from, &account)
        .unwrap()
        .to_bytes();
    let mut to = MemRegistry::new();
    assert_eq!(
        RegistryPart::new(&mut to).import(&account, &open),
        Err(PartError::NotHeld)
    );
    assert_eq!(to.account(&account), Ok(None));
    hold(&mut from, &account, true);
    assert!(RegistryPart::new(&mut from).stored(&account).is_ok());
}

/// A byte that was changed anywhere is found, and rows of another account are no rows of this one.
#[test]
fn the_registry_refuses_rows_that_were_changed() {
    let (mut from, account) = company(true);
    let rows = rows_of(&mut from, &account);
    let mut to = MemRegistry::new();
    let part = RegistryPart::new(&mut to);
    for at in (0..rows.len()).step_by(97) {
        let mut changed = rows.clone();
        changed[at] ^= 1;
        assert!(part.check(&account, &changed).is_err(), "byte {at}");
    }
    assert_eq!(
        part.check(&account, &rows[..rows.len() - 1]),
        Err(PartError::Malformed)
    );
    assert_eq!(
        part.check(&super::support::account(9), &rows),
        Err(PartError::Foreign)
    );
}

/// "Cannot be read" is no smaller account, and no missing one.
#[test]
fn a_registry_that_does_not_answer_gives_no_account() {
    let (from, account) = company(true);
    for nth in 1..4 {
        let broken = FaultyRead::new(from.clone(), nth);
        let why = azlin_registry::dump_account(&broken, &account).unwrap_err();
        assert_eq!(why, StoreError::Unavailable.into(), "read {nth}");
    }
}
