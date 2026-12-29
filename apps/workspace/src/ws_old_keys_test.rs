//! The keys of an earlier version: each comes to its account, none is lost on the way, and none goes to somebody because they signed in first.

use std::sync::atomic::{AtomicUsize, Ordering};

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    admin_model::{NewServer, ServerRole},
    signed_doc::{signing_keys, SIGNING_KEY_NAME},
    ssh_keys::KeyRef,
};

use super::*;
use crate::{
    ws_e2e::press,
    ws_keystore::KeyringKeys,
    ws_login::LoginAct,
    ws_mac_test::{texts, AtDialog, Mac, Person},
    ws_recovery::RecoveryAct,
};

const KEY_ID: &str = "00112233445566778899aabbccddeeff";
/// The key of Anna's server, as an earlier version kept it.
const SSH: &str = "azlin-workspace-ssh-web-00112233445566778899aabbccddeeff";
/// Access to a company, which has the same name in every workspace.
const HETZNER: &str = "azworkspace.provider.hetzner";
const BEN: &str = "77aa00112233445566778899aabbccdd";

fn login(ws: &mut Ws, act: LoginAct) {
    press(ws, Act::Login(act));
}

/// The list of the accounts as an earlier version wrote it: it does not say whose the keys are.
fn is_of_an_earlier_version(home: &TempDir) {
    let path = home.path().join(azworkspace_core::accounts_here::FILE);
    let mut list: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).expect("the list")).expect("a list");
    list.as_object_mut().expect("a list").remove("old_keys").expect("what this version adds");
    std::fs::write(&path, list.to_string()).expect("written");
}

/// A computer of an earlier version: Anna has an account and a server, and nobody is signed in. Her id.
fn anna(name: &str) -> (Mac, TempDir, String) {
    let (mac, home) = (Mac::new(), TempDir::new(name));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    let id = ws.login.signed_in_id().expect("signed in").to_string();
    let new = NewServer { name: "web".to_string(), host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] };
    ws.workspace.add_server(new, &Limits::default()).expect("a server");
    let key = KeyRef { label: "web".to_string(), path: String::new(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: Some(KEY_ID.to_string()), generated: true };
    assert_eq!(key.store_name().as_deref(), Some(SSH));
    ws.workspace.servers[0].key = Some(key);
    admin_model::save(&ws.dir, &ws.workspace, &Limits::default()).expect("saved");
    login(&mut ws, LoginAct::SignOut);
    is_of_an_earlier_version(&home);
    mac.put(SSH, "login of web");
    mac.put(HETZNER, "token of hetzner");
    (mac, home, id)
}

fn held(ws: &Ws, name: &str) -> Result<Option<String>, KeyringError> {
    ws.services.keyring.get(name)
}

fn troubles(ws: &Ws) -> Vec<(&str, Option<&Stays>)> {
    ws.old_keys.rows.iter().map(|row| (row.name.as_str(), row.trouble.as_ref())).collect()
}

fn said(ws: &Ws) -> Vec<String> {
    texts(&[sheet(ws, &RefAny::new(())).1])
}

/// Anna is alone on her computer and logs in after the update. The question of the login is the only one, and her servers have their keys.
#[test]
fn the_only_account_gets_its_keys_with_the_login() {
    let (mac, home, id) = anna("old-keys-one");
    let mut ws = mac.start(&home);
    let before = (mac.dialogs(), mac.questions());
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((mac.dialogs(), mac.questions()), (before.0 + 1, before.1));
    for (name, key) in [(SSH, "login of web"), (HETZNER, "token of hetzner")] {
        assert_eq!((mac.peek(&entry_of(&id, name)).as_deref(), mac.peek(name)), (Some(key), None), "{name}");
        assert_eq!(held(&ws, name).expect("read").as_deref(), Some(key), "{name}");
    }
    assert!(ws.sheet == Sheet::None && lines(&ws).is_empty());
}

/// Whoever is not Anna gets nothing: nobody logged in.
#[test]
fn nothing_moves_before_the_person_showed_who_they_are() {
    let (mac, home, _id) = anna("old-keys-stranger");
    let mut ws = mac.start(&home);
    for does in [AtDialog::Closes, AtDialog::IsAnother, AtDialog::CannotBeAsked] {
        mac.at_dialog(does);
        login(&mut ws, LoginAct::LogIn);
        assert!(ws.login.shown() && ws.old_keys == Found::default(), "{does:?}");
        assert_eq!((mac.peek(SSH).as_deref(), mac.peek(HETZNER).as_deref()), (Some("login of web"), Some("token of hetzner")), "{does:?}");
    }
}

/// Ben has an account on Anna's computer and logs in first. He is asked whose the access to Hetzner is, and until somebody says so he cannot use it, and
/// no second key is made in the place of one that waits. Anna's SSH key is hers once she says so.
#[test]
fn with_two_accounts_the_window_asks_and_nobody_gets_a_key_for_coming_first() {
    let _english = crate::l10n::in_english();
    let (mac, home, anna) = anna("old-keys-two");
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    let ben = ws.login.signed_in_id().expect("signed in").to_string();
    assert!(ben != anna && ws.sheet == Sheet::OldKeys, "an account that was made a moment ago is asked too");
    login(&mut ws, LoginAct::SignOut);
    is_of_an_earlier_version(&home);
    mac.put(SIGNING_KEY_NAME, "key that signs");

    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Choose(ben.clone()));
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(ws.login.signed_in_id(), Some(ben.as_str()));
    assert_eq!((&ws.sheet, troubles(&ws)), (&Sheet::OldKeys, vec![(SIGNING_KEY_NAME, None), (HETZNER, None)]), "his workspace does not name the server");
    assert!(said(&ws).iter().any(|text| text == "Access to hetzner"), "{:?}", said(&ws));
    for name in [SSH, HETZNER, SIGNING_KEY_NAME] {
        assert_eq!((held(&ws, name), mac.peek(&entry_of(&ben, name))), (Err(KeyringError::NotAsked), None), "{name}");
    }
    assert!(signing_keys(&KeyringKeys::new(ws.services.keyring.clone()), &mut azul_crypto::rng::OsRng).is_err());
    assert_eq!(mac.peek(&entry_of(&ben, SIGNING_KEY_NAME)), None, "no second key");

    // "Not now": the line at the foot opens the sheet again
    press(&mut ws, Act::CloseSheet);
    assert_eq!((lines(&ws).len(), mac.peek(HETZNER).as_deref()), (1, Some("token of hetzner")));
    press(&mut ws, Act::OldKeys(OldKeysAct::Open));
    press(&mut ws, Act::OldKeys(OldKeysAct::For { name: HETZNER.to_string(), whom: Whom::Account(anna.clone()) }));
    // the servers know one key that signs: whoever gives it to one account hears what the others lose
    let others_lose = |ws: &Ws| said(ws).iter().any(|text| text == "The other accounts can then no longer change the settings of your servers.");
    press(&mut ws, Act::OldKeys(OldKeysAct::For { name: SIGNING_KEY_NAME.to_string(), whom: Whom::Account(ben.clone()) }));
    assert!(others_lose(&ws));
    press(&mut ws, Act::OldKeys(OldKeysAct::For { name: SIGNING_KEY_NAME.to_string(), whom: Whom::All }));
    assert!(!others_lose(&ws));
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert!(ws.sheet == Sheet::None && lines(&ws).is_empty());
    assert_eq!((held(&ws, HETZNER), mac.peek(HETZNER), mac.peek(SIGNING_KEY_NAME)), (Ok(None), None, None));
    assert_eq!(mac.peek(&entry_of(&anna, HETZNER)).as_deref(), Some("token of hetzner"));
    for id in [&anna, &ben] {
        assert_eq!(mac.peek(&entry_of(id, SIGNING_KEY_NAME)).as_deref(), Some("key that signs"));
    }

    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::Choose(anna.clone()));
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(troubles(&ws), [(SSH, None)]);
    press(&mut ws, Act::OldKeys(OldKeysAct::For { name: SSH.to_string(), whom: Whom::Account(anna) }));
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert_eq!((held(&ws, SSH).expect("read").as_deref(), mac.peek(SSH)), (Some("login of web"), None));
}

/// Anna took the server out of her workspace, and AzCI on it goes on: only the list of AzCI names the key that opens it.
#[test]
fn a_key_that_only_another_list_names_gets_its_account_too() {
    const RUNNER: &str = "azlin-workspace-ssh-runner-ffeeddccbbaa99887766554433221100";
    let (mac, home, id) = anna("old-keys-lists");
    mac.put(RUNNER, "login of runner");
    let nodes = home.path().join("azci/nodes");
    std::fs::create_dir_all(&nodes).expect("a folder");
    std::fs::write(nodes.join("runner"), format!("login=me@203.0.113.9\nport=22\nkey=store:{RUNNER}\n")).expect("written");
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((mac.peek(&entry_of(&id, RUNNER)).as_deref(), mac.peek(RUNNER)), (Some("login of runner"), None));
    assert_eq!(held(&ws, RUNNER).expect("read").as_deref(), Some("login of runner"));
}

/// The list of AzCI, which is the same for every account of this computer, names the key of Anna's server.
fn azci_names_the_key(home: &TempDir) {
    let nodes = home.path().join("azci/nodes");
    std::fs::create_dir_all(&nodes).expect("a folder");
    std::fs::write(nodes.join("web"), format!("login=me@203.0.113.7\nport=22\nkey=store:{SSH}\n")).expect("written");
}

/// How many rows of the sheet say that this workspace uses the key, that it does not, and that nobody knows.
fn whose_it_looks(ws: &Ws) -> [usize; 3] {
    let sentences = [
        "Your workspace uses this key.",
        "Your workspace does not use this key. It may belong to another account.",
        "Your workspace could not be read completely, so it is not known whether it uses this key.",
    ];
    sentences.map(|sentence| said(ws).iter().filter(|text| *text == sentence).count())
}

/// Ben's sheet has the key of Anna's server too, and says that it may not be his. Who saved the access to Hetzner is not known in either window.
#[test]
fn the_key_of_somebody_else_is_named_as_one() {
    let _english = crate::l10n::in_english();
    let (mac, home, anna) = anna("old-keys-not-yours");
    azci_names_the_key(&home);
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    assert_eq!((troubles(&ws), whose_it_looks(&ws)), (vec![(SSH, None), (HETZNER, None)], [0, 1, 0]), "Ben");
    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::Choose(anna));
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((troubles(&ws), whose_it_looks(&ws)), (vec![(SSH, None), (HETZNER, None)], [1, 0, 0]), "Anna");
}

/// Anna's workspace file is damaged. Only the list names the key of her server now, and she is not told that it belongs to somebody else: she might
/// give it away. That holds at the next sign-in too, when a new workspace was saved beside the damaged file.
#[test]
fn a_workspace_that_was_not_read_says_nothing_about_its_keys() {
    let _english = crate::l10n::in_english();
    let (mac, home, anna) = anna("old-keys-damaged");
    azci_names_the_key(&home);
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    login(&mut ws, LoginAct::SignOut);
    std::fs::write(home.path().join("workspace.json"), "{").expect("written");

    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Choose(anna.clone()));
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((ws.login.signed_in_id(), whose_it_looks(&ws)), (Some(anna.as_str()), [0, 0, 1]));
    admin_model::save(&ws.dir, &ws.workspace, &Limits::default()).expect("saved");
    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((ws.login.signed_in_id(), whose_it_looks(&ws)), (Some(anna.as_str()), [0, 0, 1]));
}

/// Two windows are open. In one of them somebody gave the key to Ben, and in the other one Anna takes it for herself a moment later.
#[test]
fn a_key_that_another_window_gave_away_is_not_said_to_be_hers() {
    const ANNA: &str = "2f55aabbccddeeff00112233445566aa";
    let below = Arc::new(MemoryKeyring::new());
    below.set(&entry_of(BEN, SSH), "login of web").expect("kept");
    let both = To::all(&[ANNA.to_string(), BEN.to_string()]).expect("two accounts");
    for (to, went) in [(To::one(ANNA), Went::Elsewhere), (both, Went::Elsewhere), (To::one(BEN), Went::Moved)] {
        assert_eq!(give_until(&below, usize::MAX, SSH, &to), Ok(went), "{to:?}");
    }
    assert_eq!(below.get(&entry_of(ANNA, SSH)), Ok(None));
}

/// Anna presses "Not now", makes a recovery code and a backup, and wants to move to a new computer. The keys that wait are not in them. Each page on
/// that way says so before she relies on it, and once she said that they are hers, the next backup has them.
#[test]
fn a_backup_names_the_keys_that_are_not_in_it() {
    const MISSING: &str = "SSH key web, Access to hetzner";
    let _english = crate::l10n::in_english();
    let (mac, home, anna) = anna("old-keys-backup");
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    press(&mut ws, Act::CloseSheet);
    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::Choose(anna.clone()));
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(troubles(&ws), [(SSH, None), (HETZNER, None)]);
    press(&mut ws, Act::CloseSheet);

    let sentence = format!("Not included, because they belong to no account yet: {MISSING}");
    let on_the_sheet = |ws: &Ws| texts(&[crate::ws_recovery::sheet(ws, &RefAny::new(())).1]).contains(&sentence);
    let in_the_settings = |ws: &Ws| texts(&crate::ws_recovery::setting(ws, &RefAny::new(()))).contains(&sentence);
    press(&mut ws, Act::Recovery(RecoveryAct::Open));
    assert!(on_the_sheet(&ws), "before the code is written down");
    ws.drafts.recovery_code = ws.recovery.code.as_ref().expect("a code").to_string();
    press(&mut ws, Act::Recovery(RecoveryAct::Save));
    assert!(ws.recovery.problem.is_none() && ws.sheet == Sheet::Recovery && on_the_sheet(&ws), "before the backup is saved");
    let stick = TempDir::new("old-keys-backup-stick");
    let backup = |ws: &mut Ws| {
        ws.drafts.recovery_path = stick.path().display().to_string();
        press(ws, Act::Recovery(RecoveryAct::SaveCopy));
        let said = ws.notice.clone().expect("what became of it");
        (said.key.clone(), said.get("without").unwrap_or_default().to_string())
    };
    assert_eq!(backup(&mut ws), ("azworkspace-copy-saved-without".to_string(), MISSING.to_string()));
    assert!(in_the_settings(&ws));

    press(&mut ws, Act::Recovery(RecoveryAct::OpenCopy));
    press(&mut ws, Act::OldKeys(OldKeysAct::Open));
    assert_eq!(ws.sheet, Sheet::OldKeys, "the button beside the sentence");
    for name in [SSH, HETZNER] {
        press(&mut ws, Act::OldKeys(OldKeysAct::For { name: name.to_string(), whom: Whom::Account(anna.clone()) }));
    }
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert!(!in_the_settings(&ws));
    let file = recovery::load(&ws.dir).expect("read").expect("a recovery file");
    assert!([SSH, HETZNER].iter().all(|name| file.has(SHARED, name)), "the code brings them back from now on");
    press(&mut ws, Act::Recovery(RecoveryAct::OpenCopy));
    assert!(!on_the_sheet(&ws));
    assert_eq!(backup(&mut ws), ("azworkspace-copy-saved".to_string(), String::new()));
}

/// Anna's account goes from the computer after Ben said "Not now". He is the only one from then on, and he is asked all the same.
#[test]
fn whoever_is_left_does_not_inherit_the_keys() {
    let (mac, home, anna) = anna("old-keys-left");
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    press(&mut ws, Act::CloseSheet);
    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::Forget(anna.clone()));
    login(&mut ws, LoginAct::ForgetNow);
    let accounts = AccountsHere::load(home.path());
    assert!(accounts.get(&anna).is_none() && accounts.all().count() == 1);

    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::LogIn);
    assert!(ws.login.signed_in() && ws.sheet == Sheet::OldKeys);
    assert_eq!((troubles(&ws), mac.peek(HETZNER).as_deref()), (vec![(HETZNER, None)], Some("token of hetzner")));
}

/// The entry was made by a program with another signature, so the system asks. The page says so first, and a "no" of the person changes nothing.
#[test]
fn a_key_that_the_system_asks_about_moves_after_a_press_and_stays_after_a_no() {
    let _english = crate::l10n::in_english();
    let (mac, home, id) = anna("old-keys-asks");
    mac.of_another_build(SSH);
    let mut ws = mac.start(&home);
    let before = mac.questions();
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((mac.questions(), troubles(&ws)), (before, vec![(SSH, Some(&Stays::HasToAsk))]));
    assert!(ws.sheet == Sheet::OldKeys && said(&ws).iter().any(|text| text == "The keychain needs your permission for this key."), "{:?}", said(&ws));

    mac.person(Person::Refuses);
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert_eq!(troubles(&ws), [(SSH, Some(&Stays::NotRead(KeyringError::Denied)))]);
    assert_eq!((mac.peek(SSH).as_deref(), mac.peek(&entry_of(&id, SSH))), (Some("login of web"), None));

    mac.person(Person::Allows);
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert!(ws.sheet == Sheet::None && lines(&ws).is_empty());
    assert_eq!((held(&ws, SSH).expect("read").as_deref(), mac.peek(SSH)), (Some("login of web"), None));
}

/// The keychain takes no new entry, or does not let the old one go: the old one is there, and the window says so.
#[test]
fn a_step_that_fails_leaves_the_old_entry_and_the_window_says_so() {
    let _english = crate::l10n::in_english();
    let (mac, home, id) = anna("old-keys-fails");
    mac.of_another_build(&entry_of(&id, SSH));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(troubles(&ws), [(SSH, Some(&Stays::NotWritten(KeyringError::NotAsked)))]);
    assert_eq!(mac.peek(SSH).as_deref(), Some("login of web"));
    assert!(said(&ws).iter().any(|text| text.starts_with("This key could not be saved for the account.")), "{:?}", said(&ws));

    mac.holds_on(true);
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert_eq!(troubles(&ws), [(SSH, Some(&Stays::StillThere))]);
    assert_eq!((mac.peek(SSH).as_deref(), held(&ws, SSH).expect("read").as_deref()), (Some("login of web"), Some("login of web")), "it works already");
    assert_eq!(lines(&ws).len(), 1);

    mac.holds_on(false);
    press(&mut ws, Act::OldKeys(OldKeysAct::Assign));
    assert!(mac.peek(SSH).is_none() && lines(&ws).is_empty());
}

/// A keyring that answers so many calls and then none, as when the program is ended.
struct EndsAfter {
    below: Arc<MemoryKeyring>,
    last: usize,
    calls: AtomicUsize,
}

impl EndsAfter {
    fn call(&self) -> Result<(), KeyringError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) < self.last { Ok(()) } else { Err(KeyringError::Unavailable) }
    }
}

impl KeyringStore for EndsAfter {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.call()?;
        self.below.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.call()?;
        self.below.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.call()?;
        self.below.delete(key)
    }
}

fn over(ring: Arc<dyn KeyringStore>) -> Unnamed {
    Unnamed { asking: ring.clone(), quiet: ring, gate: KeyringGate::opened_for("a test"), records: Records::default() }
}

/// Gives `name` in a keyring that ends after `last` calls.
fn give_until(below: &Arc<MemoryKeyring>, last: usize, name: &str, to: &To) -> Result<Went, Stays> {
    let unnamed = over(Arc::new(EndsAfter { below: below.clone(), last, calls: AtomicUsize::new(0) }));
    give(unnamed.quiet.as_ref(), &unnamed, name, to)
}

#[test]
fn a_move_that_ends_at_any_moment_has_the_key_somewhere_and_goes_on_the_next_time() {
    let ids = ["2f55aabbccddeeff00112233445566aa".to_string(), BEN.to_string()];
    let to = To::all(&ids).expect("two accounts");
    let mut was_cut_off = 0;
    for last in 0..20 {
        let below = Arc::new(MemoryKeyring::new());
        below.set(SSH, "login of web").expect("kept");
        if give_until(&below, last, SSH, &to).is_err() {
            was_cut_off += 1;
        }
        let everybody_has_it = ids.iter().all(|id| below.get(&entry_of(id, SSH)).expect("read").as_deref() == Some("login of web"));
        assert!(everybody_has_it || below.get(SSH).expect("read").as_deref() == Some("login of web"), "ended after {last} calls");
        assert_eq!(give_until(&below, usize::MAX, SSH, &to), Ok(Went::Moved), "ended after {last} calls");
        assert!(ids.iter().all(|id| below.get(&entry_of(id, SSH)).expect("read").as_deref() == Some("login of web")) && below.get(SSH) == Ok(None));
    }
    assert!((1..20).contains(&was_cut_off), "{was_cut_off}");
}

/// An account that has a newer token goes on with it. The older one is beside it, and a third one stays where it is.
#[test]
fn a_newer_key_of_the_account_is_not_replaced_and_the_older_one_is_not_lost() {
    let below = Arc::new(MemoryKeyring::new());
    let to = To::one(BEN);
    below.set(HETZNER, "old").expect("kept");
    below.set(&entry_of(BEN, HETZNER), "new").expect("kept");
    assert_eq!(give_until(&below, usize::MAX, HETZNER, &to), Ok(Went::Beside));
    let there = || [entry_of(BEN, HETZNER), older_entry_of(BEN, HETZNER), HETZNER.to_string()].map(|entry| below.get(&entry).expect("read"));
    assert_eq!(there(), [Some("new".to_string()), Some("old".to_string()), None]);
    below.set(HETZNER, "a third").expect("kept");
    assert_eq!(give_until(&below, usize::MAX, HETZNER, &to), Err(Stays::NoPlace));
    assert_eq!(there(), [Some("new".to_string()), Some("old".to_string()), Some("a third".to_string())]);
}

/// A first start with a locked keychain: every name would look like a key that waits.
#[test]
fn a_keyring_that_does_not_answer_is_no_list_of_keys() {
    let (mac, home, _id) = anna("old-keys-locked");
    let mut ws = mac.start(&home);
    mac.lock(true);
    mac.person(Person::AllowsOnce);
    login(&mut ws, LoginAct::LogIn);
    assert!(ws.login.signed_in() && ws.old_keys == Found::default(), "{:?}", ws.old_keys);
    assert_eq!(mac.peek(SSH).as_deref(), Some("login of web"));
}
