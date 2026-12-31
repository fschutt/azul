//! A new account on this computer, before a server hears of it.

use azlin_client::first::AzlinText;
use azlin_client::new_keys::names::Name;
use azul_storage::footprint::Allow;

use super::*;
use crate::state::StateDir;

fn storage() -> StorageAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}");
    match AzlinText::read(&line).unwrap() {
        AzlinText::Storage(storage) => storage,
        other => panic!("{other:?}"),
    }
}

fn anna() -> EntryNames {
    EntryNames::Person {
        name: Name::new("Anna").unwrap(),
        mail: None,
        device: None,
    }
}

/// The storage has said that this account can only be one of a family, and Anna had chosen one of a team. She takes that. The paper with her code is
/// printed already. RED when her second choice changes nothing, or when it draws another account.
#[test]
fn another_kind_keeps_the_account_and_the_paper() {
    let name = format!("azlin-sign-up-{}", std::process::id());
    let state = StateDir::open(&std::env::temp_dir().join(name)).unwrap();
    let state = state.allowing_plain_secrets(Allow::PlainSecrets);
    let folder = AccountFolder::of(&state);
    let begins = |kind| SignUp::begin(&folder, &storage(), kind, &anna()).unwrap();
    // The bytes on the disk have the first entry with the rules in them.
    let rules = |sign_up: &SignUp| sign_up.new.to_secret_bytes().unwrap();

    let team = begins(AccountKind::Team);
    let family = begins(AccountKind::Family);
    assert_eq!(*family.paper(), *team.paper());
    assert_eq!(family.address(), team.address());
    assert_ne!(*rules(&family), *rules(&team));

    // The program ends here. The next start finds what she has chosen last, and the same choice changes nothing.
    let (_, kept) = folder.begin(&storage(), || Err(Fault::HasAccount)).unwrap();
    assert_eq!(*kept.to_secret_bytes().unwrap(), *rules(&family));
    assert_eq!(*rules(&begins(AccountKind::Family)), *rules(&family));
    std::fs::remove_dir_all(state.path()).unwrap();
}
