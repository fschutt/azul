//! What a mail program decides before it asks a server. The way through the servers is tested in `azlin-cloud-kit` (`tests/`), with the same
//! functions.

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

use super::*;

const PROGRAM: Program = Program {
    name: "Azlin Bridge",
    keys: "bridge",
    version: "1.2.3",
};

/// A storage that no test reaches: 203.0.113.0/24 is for examples.
fn storage_line() -> String {
    format!("azlin://203.0.113.7:12611/{}?map={}", "a1".repeat(48), "5c".repeat(48))
}

/// The state folder of a program, with a keychain of its own.
fn computer(dir: &TempDir) -> (StateDir, Arc<dyn KeyringStore>) {
    (StateDir::open(&dir.0).unwrap(), Arc::new(MemoryKeyring::new()))
}

/// What the program finds in its folder when it starts again.
fn write_record(dir: &TempDir, record: &str) {
    std::fs::create_dir_all(dir.0.join("account")).unwrap();
    std::fs::write(dir.0.join("account/account.json"), record).unwrap();
}

fn record(dir: &TempDir) -> String {
    std::fs::read_to_string(dir.0.join("account/account.json")).unwrap()
}

/// An account at this stage. No server knows it.
fn an_account(stage: &str) -> String {
    let line = format!("{}&account={}", storage_line(), "07".repeat(16));
    format!(r#"{{"form": 1, "line": "{line}", "stage": "{stage}", "member": null, "spaces": [], "making": null}}"#)
}

#[test]
fn a_folder_without_an_account_has_no_mailbox_and_that_is_no_error() {
    let dir = TempDir::new("space-account-nobody");
    let (state, keys) = computer(&dir);
    assert!(Mailbox::open(&state, &keys, PROGRAM).unwrap().is_none());
}

#[test]
fn a_folder_that_cannot_be_read_is_never_taken_for_an_empty_one() {
    let dir = TempDir::new("space-account-odd");
    let (state, keys) = computer(&dir);
    write_record(&dir, r#"{"form": 99}"#);
    assert!(Mailbox::open(&state, &keys, PROGRAM).is_err());
    let mut was_shown = false;
    let joined = join(&state, &keys, PROGRAM, |_| {
        was_shown = true;
        Ok(storage_line())
    });
    assert!(matches!(joined, Err(NotIn::Fault(_))), "{joined:?}");
    assert!(!was_shown, "no code is shown for a folder that may have an account");
}

/// The keys of such an account can be the only ones of a person, so no program that asks for a code of its own takes their place.
#[test]
fn an_account_that_somebody_has_begun_here_stays() {
    for stage in ["opening", "coming", "back"] {
        let dir = TempDir::new(&format!("space-account-{stage}"));
        let (state, keys) = computer(&dir);
        write_record(&dir, &an_account(stage));
        assert!(matches!(Mailbox::open(&state, &keys, PROGRAM), Err(NotOpened::Fault(Fault::HasAccount))), "{stage}");
        assert_eq!(Coming::begin(&state, &keys, PROGRAM).unwrap_err(), Fault::HasAccount, "{stage}");
        for if_closed in [IfClosed::Ask, IfClosed::RemoveAnyway] {
            assert!(leave(&state, &keys, PROGRAM, if_closed).is_err(), "{stage}, {if_closed:?}");
            assert!(leaves_if_out(&state, &keys, PROGRAM).is_err(), "{stage}");
        }
        assert_eq!(record(&dir), an_account(stage));
    }
}

/// A colleague let the program in, and tomorrow it counts. A second code would be a second device.
#[test]
fn a_program_that_waits_shows_no_other_code_and_can_be_taken_out() {
    let dir = TempDir::new("space-account-waits");
    let (state, keys) = computer(&dir);
    write_record(&dir, &an_account("let_in"));
    assert_eq!(Coming::begin(&state, &keys, PROGRAM).unwrap_err(), Fault::HasAccount);

    assert_eq!(leave(&state, &keys, PROGRAM, IfClosed::Ask), Ok(Left::Nothing));
    let free = || here(&PROGRAM.folder(&state, &keys)).unwrap();
    assert_eq!(free(), Here::Nobody);
    assert_eq!(leave(&state, &keys, PROGRAM, IfClosed::Ask), Ok(Left::Nothing), "there is no account any more");
    assert_eq!(leaves_if_out(&state, &keys, PROGRAM), Ok(Stand::Out));
    assert!(Coming::begin(&state, &keys, PROGRAM).is_ok());
}

/// The other computer would let a device in whose keys are nowhere afterwards.
#[test]
fn a_computer_without_a_place_for_the_keys_shows_no_code() {
    let dir = TempDir::new("space-account-plain");
    let state = StateDir::open(&dir.0).unwrap();
    let keys: Arc<dyn KeyringStore> = Arc::new(state.secrets());
    assert!(matches!(Coming::begin(&state, &keys, PROGRAM), Err(Fault::PlainSecrets(_))));
}

#[test]
fn the_other_computer_gets_a_code_and_six_words_and_only_a_line_for_a_device_counts() {
    let dir = TempDir::new("space-account-lines");
    let (state, keys) = computer(&dir);
    let try_with = |line: Result<String, String>| {
        join(&state, &keys, PROGRAM, |shown| {
            assert!(!shown.code.is_empty());
            assert_eq!(shown.words.split_whitespace().count(), 6, "{}", shown.words);
            line
        })
        .unwrap_err()
    };
    assert_eq!(try_with(Ok(storage_line())), NotIn::NoAccountInIt);
    assert_eq!(try_with(Ok(String::from("azlin://drive/x"))), NotIn::NoAccountInIt);
    assert!(matches!(try_with(Ok(String::new())), NotIn::BadLine(_)));
    assert!(matches!(try_with(Ok(String::from("https://example.org"))), NotIn::BadLine(_)));
    assert_eq!(try_with(Err(String::from("the window was closed"))), NotIn::NoLine(String::from("the window was closed")));
    // The folder is as before, so the next try can begin.
    assert_eq!(here(&PROGRAM.folder(&state, &keys)).unwrap(), Here::Nobody);
}

#[test]
fn a_program_names_its_version_and_an_odd_one_is_the_oldest() {
    assert_eq!(PROGRAM.version(), ClientVersion::new(1, 2, 3));
    let odd = Program {
        version: "next",
        ..PROGRAM
    };
    assert_eq!(odd.version(), ClientVersion::new(0, 0, 0));
}

/// Bob types his address and his password. The server comes from the log of the team, and AzMail shows it before the password goes there.
#[test]
fn the_mailbox_of_a_colleague_sends_through_the_server_of_the_team() {
    use crate::{
        account::{Account, AuthKind, AzlinLink, DriveAt, Protocol, Server},
        send::{SendRoute, SendSettings, TlsPolicy},
        server_settings::{adopt, Adopted},
    };
    let bob = Account {
        id: String::from("bob"),
        email: String::from("Bob@example.org"),
        name: String::new(),
        username: String::new(),
        imap: Server { host: String::new(), port: 0 },
        smtp: Server { host: String::new(), port: 0 },
        security: crate::account::Security::Tls,
        auth: AuthKind::Password,
        protocol: Protocol::Imap,
        folder: None,
        azlin: Some(AzlinLink { at: DriveAt::Servers, token_url: String::new(), drive_id: String::new() }),
    };
    let of = |server: MailAddress| settings_from(AddressIs::At(vec![server]), &bob.email).unwrap();
    let ours = of(MailAddress::of("example.org", None).unwrap()).unwrap();
    let Adopted::Changed(changed) = adopt(&bob, &SendSettings::default(), &ours) else {
        panic!("he still sends from his computer");
    };
    let (account, send) = *changed;
    assert_eq!((account.smtp.host.as_str(), account.smtp.port), ("mail.example.org", 465));
    assert!(send.route == SendRoute::Submission && send.azlin_submission && send.tls == TlsPolicy::Implicit);

    // His password goes to no server that is not at his domain, also when an admin has written it.
    let mut elsewhere = MailAddress::of("example.org", None).unwrap();
    elsewhere.send.host = String::from("mail.example.net");
    let elsewhere = of(elsewhere).unwrap();
    assert!(matches!(adopt(&bob, &SendSettings::default(), &elsewhere), Adopted::ServerElsewhere(_)));
    let another = MailAddress::of("example.com", None).unwrap();
    assert_eq!(of(another.clone()), None, "the server of other addresses");
    let both = AddressIs::At(vec![another, MailAddress::of("example.org", None).unwrap()]);
    assert_eq!(settings_from(both, &bob.email), Ok(Some(ours)));
    assert_eq!(settings_from(AddressIs::Nowhere, &bob.email), Ok(None));
    let newer = AddressIs::NotReadable(azcloud_kit::devices::BadAddress::Newer { format: 2 });
    assert!(settings_from(newer, &bob.email).is_err());
}

/// "Use for the whole team": the ID of a colleague stays until the person says "Replace".
#[test]
fn what_a_colleague_has_left_for_the_team_stays_unless_the_person_replaces_it() {
    let (stays, goes) = (|_: &[u8]| true, |_: &[u8]| false);
    assert_eq!(becomes(None, b"mine", &stays), SettingsPut::Written);
    assert_eq!(becomes(Some(b"theirs"), b"mine", &stays), SettingsPut::Kept);
    assert_eq!(becomes(Some(b"theirs"), b"mine", &goes), SettingsPut::Written);
    // An entry stays in the log for good, so the same one is not written twice.
    assert_eq!(becomes(Some(b"mine"), b"mine", &goes), SettingsPut::Same);
}
