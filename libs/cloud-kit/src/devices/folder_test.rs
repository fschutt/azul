//! What is in the folder and in the keychain of a computer. No server is asked.

use azlin_seams::OsEntropy;
use azul_storage::footprint::Allow;

use super::*;

const ANNA: MemberId = MemberId::from_bytes([7; 16]);

fn address(account: u8) -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = format!("{account:02x}").repeat(16);
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match AzlinText::read(&line).unwrap() {
        AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}

fn draw() -> Result<OwnDevice, Fault> {
    Ok(OwnDevice::draw(&mut OsEntropy)?)
}

/// A state folder of its own for each test. The secrets lie in a file of it.
fn state(test: &str) -> StateDir {
    let name = format!("azlin-folder-{test}-{}", std::process::id());
    let state = StateDir::open(&std::env::temp_dir().join(name)).unwrap();
    state.allowing_plain_secrets(Allow::PlainSecrets)
}

/// A computer of Anna, in this account.
fn comes_in(folder: &AccountFolder, account: u8) -> OwnDevice {
    let own = draw().unwrap();
    folder
        .is_in(address(account), (&own, ANNA), Vec::new())
        .unwrap();
    std::fs::write(folder.credential(), "a credential").unwrap();
    let Here::In(there) = here(folder).unwrap() else {
        panic!("the folder belongs to the account");
    };
    assert_eq!(there.member, ANNA);
    own
}

/// The next owner of the laptop reads its disk. RED when a key or the credential stays.
#[test]
fn nothing_of_the_account_stays_after_signing_out() {
    let state = state("leaves");
    let folder = AccountFolder::of(&state);
    comes_in(&folder, 1);
    folder.leaves().unwrap();
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
    assert!(folder.own_device(&address(1)).is_err());
    assert!(!folder.credential().exists());
    std::fs::remove_dir_all(state.path()).unwrap();
}

/// The battery is empty while somebody signs out: the folder has its other name, and the keys are still in the keychain. RED when the next account on
/// this computer leaves them there, and when the same account loses its new keys to the tidying up.
#[test]
fn a_program_that_ended_while_signing_out_leaves_no_keys_and_takes_none() {
    let state = state("ends");
    let folder = AccountFolder::of(&state);
    comes_in(&folder, 1);
    folder.lays_aside().unwrap();
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
    assert!(folder.own_device(&address(1)).is_ok(), "they go after that");
    folder.begin_back(&address(2), draw).unwrap();
    assert!(folder.own_device(&address(1)).is_err());
    assert_eq!(here(&folder).unwrap(), Here::Back(address(2)));

    folder.forgets_back(&address(2)).unwrap();
    comes_in(&folder, 3);
    folder.lays_aside().unwrap();
    let again = comes_in(&folder, 3);
    assert!(matches!(
        folder.begin_back(&address(3), draw),
        Err(Fault::HasAccount)
    ));
    folder.finishes_leaving().unwrap();
    assert_eq!(folder.own_device(&address(3)).unwrap().id(), again.id());
    std::fs::remove_dir_all(state.path()).unwrap();
}

/// AzDrive and AzMail of one person are two devices in one account and share a keychain. RED when the second one writes its keys over those of the first.
#[test]
fn two_programs_in_one_account_keep_their_own_keys() {
    let (drive, mail) = (state("drive"), state("mail"));
    let keychain: Arc<dyn KeyringStore> = Arc::new(drive.secrets());
    let of_drive = AccountFolder::of(&drive).with_keys(Arc::clone(&keychain));
    let of_mail = AccountFolder::of(&mail)
        .with_keys(keychain)
        .of_program("azmail");
    let first = comes_in(&of_drive, 1);
    let second = comes_in(&of_mail, 1);
    assert_ne!(first.id(), second.id());
    let kept = |folder: &AccountFolder| folder.own_device(&address(1)).unwrap().id();
    assert_eq!(kept(&of_drive), first.id());
    assert_eq!(kept(&of_mail), second.id());

    of_mail.leaves().unwrap();
    assert_eq!(kept(&of_drive), first.id());
    for state in [drive, mail] {
        std::fs::remove_dir_all(state.path()).unwrap();
    }
}

/// Bob has let Anna's new laptop in, and it counts tomorrow. She closes the program and opens it again. RED when the laptop has other keys then: it
/// would wait anew each day. A second code that somebody shows meanwhile does not take the place of the first.
#[test]
fn a_computer_that_has_to_wait_has_the_same_keys_tomorrow() {
    let state = state("waits");
    let own = draw().unwrap();
    AccountFolder::of(&state).waits(&address(1), &own).unwrap();

    let folder = AccountFolder::of(&state);
    assert_eq!(here(&folder).unwrap(), Here::LetIn(address(1)));
    assert_eq!(folder.own_device(&address(1)).unwrap().id(), own.id());
    assert_eq!(folder.waits(&address(1), &own), Ok(()));
    for other in [address(1), address(2)] {
        let refused = folder.waits(&other, &draw().unwrap());
        assert_eq!(refused, Err(Fault::HasAccount));
    }
    assert_eq!(folder.own_device(&address(1)).unwrap().id(), own.id());

    folder.is_in(address(1), (&own, ANNA), Vec::new()).unwrap();
    assert!(matches!(here(&folder).unwrap(), Here::In(_)));
    std::fs::remove_dir_all(state.path()).unwrap();
}
