use azul_storage::{
    keyring::{KeyringGate, MemoryKeyring},
    keyring_places::entry_of,
    testing::TempDir,
};
use azworkspace_core::{admin_model::Role, limits::Limits};

use super::*;
use crate::{
    ws::{Maker, Services},
    ws_actions::reduce as press_one,
    ws_e2e::press,
    ws_keystore::Owner,
    ws_login::{LoginAct, Refusal, Step},
    ws_old_keys::Unnamed,
};

/// The keyrings of one computer: they outlive the runs of the program.
struct Computer {
    shared: Arc<MemoryKeyring>,
    owner: Arc<MemoryKeyring>,
    ci: Arc<MemoryKeyring>,
}

impl Computer {
    fn new() -> Computer {
        Computer { shared: Arc::new(MemoryKeyring::new()), owner: Arc::new(MemoryKeyring::new()), ci: Arc::new(MemoryKeyring::new()) }
    }

    /// The program as it starts for users on the folder `dir`, with the keyrings of this computer.
    fn start(&self, dir: &TempDir) -> Ws {
        let (shared, owner, ci, person) = (self.shared.clone(), self.owner.clone(), self.ci.clone(), crate::ws_mac_test::somebody());
        let maker: Maker = Arc::new(move |gate, dir, owner_of_it| {
            let (proven, of_account) = (Proven::default(), OfAccount::new(shared.clone(), shared.clone(), owner_of_it));
            let copy = |keyring, service| WithCopy::new(keyring, service, dir.to_path_buf(), proven.clone());
            Services {
                sample_dns: None,
                keyring: copy(of_account.clone(), SHARED),
                timer_keyring: of_account,
                owner_keyring: copy(owner.clone(), OWNER),
                timer_owner: owner.clone(),
                unnamed: Some(Unnamed { asking: shared.clone(), quiet: shared.clone(), gate: gate.clone(), records: Records { azproxy: Some(dir.join("proxy")), azci: None } }),
                ci_keyring: Some(ci.clone()),
                gate: gate.clone(),
                proven: proven.clone(),
                proxy_home: Some(dir.join("proxy")),
                secrets: crate::ws_secrets::SecretServices { system: Some(person.clone()), ..crate::ws_secrets::SecretServices::sample() },
                ..Services::sample()
            }
        });
        let services = Services { maker: Some(maker.clone()), ..maker(&KeyringGate::closed(), dir.path(), &Owner::not_yet()) };
        Ws::open(dir.path().to_path_buf(), services)
    }
}

/// Anna with a server, a login for it, and the key that signs her pages.
fn anna(computer: &Computer, dir: &TempDir) -> Ws {
    let mut ws = computer.start(dir);
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.add_domain("example.org", &Limits::default()).unwrap();
    press_one(&mut ws, Act::AddMyself);
    ws.drafts.person_local = "anna".to_string();
    press_one(&mut ws, Act::AddPerson);
    ws.running = 0;
    computer.owner.set(azproxy::keychain::CONTROL_ITEM, "control").unwrap();
    azworkspace_core::admin_model::save(dir.path(), &ws.workspace, &Limits::default()).unwrap();
    assert_eq!(ws.actor_role(), Some(Role::Owner));
    ws
}

/// Makes a code as a person does; the code.
fn write_down(ws: &mut Ws) -> String {
    press(ws, Act::Recovery(RecoveryAct::Open));
    let code = ws.recovery.code.as_ref().unwrap().to_string();
    ws.drafts.recovery_code = code.to_lowercase().replace('-', " ");
    press(ws, Act::Recovery(RecoveryAct::Save));
    assert_eq!(ws.recovery.problem, None);
    assert_eq!((ws.recovery.is_made, &ws.recovery.code), (Some(true), &None));
    code
}

/// The Mac is gone. A copy of the folder and the code on a new computer: the same person, with every key.
#[test]
fn the_code_and_a_copy_of_the_folder_bring_the_owner_and_the_keys_back() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-back"));
    let mut ws = anna(&mac, &dir);
    let before = ws.login.signed_in_id().unwrap().to_string();
    assert_eq!(ws.code_need(), Some(CodeNeed::Missing));
    let code = write_down(&mut ws);
    assert!(ws.recovery_line().is_none());
    // a key that is made after the code was written down is copied too, and one that goes is forgotten
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    ws.services.keyring.set("azlin-workspace-ssh-old-1", "login of old").unwrap();
    ws.services.keyring.delete("azlin-workspace-ssh-old-1").unwrap();
    // a file that names a key of somebody else on the next computer
    let of_somebody_else = entry_of("77aa00112233445566778899aabbccdd", "azlin-workspace-ssh-web-1");
    ws.services.keyring.set(&of_somebody_else, "forged").unwrap();
    drop(ws);

    let other = Computer::new();
    let mut ws = other.start(&dir);
    assert!(ws.login.shown() && ws.recovery.is_there);
    press(&mut ws, Act::Login(LoginAct::AskCode));
    ws.drafts.recovery_code = "0000".to_string();
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert!(matches!(&ws.login.step, Step::Refused(Refusal::Code(words)) if words.key == "azworkspace-recovery-no-code"));
    ws.drafts.recovery_code = code;
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert_eq!((ws.login.signed_in_id(), ws.actor_role()), (Some(before.as_str()), Some(Role::Owner)));
    assert!(ws.drafts.recovery_code.is_empty() && ws.recovery_line().is_none());
    assert_eq!(other.shared.get(&entry_of(&before, "azlin-workspace-ssh-web-1")).unwrap().as_deref(), Some("login of web"));
    assert_eq!(other.shared.get(&entry_of(&before, "azlin-workspace-ssh-old-1")).unwrap(), None);
    assert_eq!(other.shared.get(&of_somebody_else).unwrap(), None, "a recovery file writes nothing into another account");
    assert_eq!(other.owner.get(azproxy::keychain::CONTROL_ITEM).unwrap().as_deref(), Some("control"));
}

/// The Mac is gone with everything on it. One file and the code, on a computer that has nothing.
#[test]
fn one_file_and_the_code_bring_everything_back_on_an_empty_computer() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-copy-from"));
    let mut ws = anna(&mac, &dir);
    let before = ws.login.signed_in_id().unwrap().to_string();
    let code = write_down(&mut ws);
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    // the sheet goes on to the copy
    assert!(ws.sheet == Sheet::Recovery && ws.recovery.page == Page::Copy);
    let stick = TempDir::new("recovery-copy-stick");
    ws.drafts.recovery_path = stick.path().join("nothing").display().to_string();
    press(&mut ws, Act::Recovery(RecoveryAct::SaveCopy));
    assert_eq!(ws.recovery.problem.as_ref().map(|words| words.key.as_str()), Some("azworkspace-copy-no-folder"));
    for n in 0..2 {
        ws.drafts.recovery_path = stick.path().display().to_string();
        press(&mut ws, Act::Recovery(RecoveryAct::OpenCopy));
        press(&mut ws, Act::Recovery(RecoveryAct::SaveCopy));
        assert_eq!((ws.notice.as_ref().map(|words| words.key.as_str()), &ws.sheet), (Some("azworkspace-copy-saved"), &Sheet::None), "{n}");
    }
    let copy = stick.path().join("AzWorkspace.azworkspace");
    assert!(copy.exists() && stick.path().join("AzWorkspace-2.azworkspace").exists(), "an older copy stays");
    let people = ws.workspace.people.clone();
    drop(ws);

    let (other, home) = (Computer::new(), TempDir::new("recovery-copy-to"));
    let mut ws = other.start(&home);
    assert!(ws.login.shown() && !ws.recovery.is_there && ws.workspace.is_empty());
    press(&mut ws, Act::Login(LoginAct::AskCopy));
    ws.drafts.recovery_path = copy.display().to_string();
    ws.drafts.recovery_code = recovery::new_code(&mut OsRng).unwrap().to_string();
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert!(matches!(&ws.login.step, Step::Refused(Refusal::Code(words)) if words.key == "azworkspace-recovery-other-code"));
    assert!(!home.path().join(azworkspace_core::admin_model::FILE).exists());
    ws.drafts.recovery_code = code;
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert_eq!((ws.login.signed_in_id(), ws.actor_role()), (Some(before.as_str()), Some(Role::Owner)));
    assert_eq!((&ws.workspace.people, ws.domains.len(), ws.running), (&people, 1, 0));
    assert_eq!(other.shared.get(&entry_of(&before, "azlin-workspace-ssh-web-1")).unwrap().as_deref(), Some("login of web"));
    assert!(ws.recovery_line().is_none());
    // and it is so after a restart
    drop(ws);
    let mut ws = other.start(&home);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert_eq!(ws.actor_role(), Some(Role::Owner));
}

/// He made an account on the new computer and looked around before he thought of the copy: its key stays, and it is on the list.
#[test]
fn a_copy_takes_the_place_of_an_empty_workspace() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-copy-full"));
    let mut ws = anna(&mac, &dir);
    let before = ws.login.signed_in_id().unwrap().to_string();
    let code = write_down(&mut ws);
    let stick = TempDir::new("recovery-copy-stick-2");
    ws.drafts.recovery_path = stick.path().display().to_string();
    press(&mut ws, Act::Recovery(RecoveryAct::SaveCopy));
    drop(ws);

    let (other, home) = (Computer::new(), TempDir::new("recovery-copy-empty"));
    let mut ws = other.start(&home);
    press(&mut ws, Act::Login(LoginAct::Create));
    let made = ws.login.signed_in_id().unwrap().to_string();
    press(&mut ws, Act::Login(LoginAct::SignOut));
    press(&mut ws, Act::Login(LoginAct::AskCopy));
    ws.drafts.recovery_path = stick.path().join("AzWorkspace.azworkspace").display().to_string();
    ws.drafts.recovery_code = code;
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert_eq!((ws.login.signed_in_id(), ws.actor_role()), (Some(before.as_str()), Some(Role::Owner)), "{:?}", ws.login.step);
    assert!(other.shared.get(&account::own_entry(&made)).unwrap().is_some());
    assert!(ws.login.accounts.get(&made).is_some_and(|known| known.is_apart));
    // a workspace that is there takes no copy
    press(&mut ws, Act::Login(LoginAct::SignOut));
    assert!(!crate::ws_host_login::takes_copy(&ws));
}

/// The key was gone and he made a new account first: the old one is on the list, the code brings it back, and the new key is not lost.
#[test]
fn somebody_who_made_another_account_comes_back_with_the_code() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-another"));
    let mut ws = anna(&mac, &dir);
    let before = ws.login.signed_in_id().unwrap().to_string();
    let code = write_down(&mut ws);
    drop(ws);
    let other = Computer::new();
    let mut ws = other.start(&dir);
    press(&mut ws, Act::Login(LoginAct::Create));
    let made = ws.login.signed_in_id().unwrap().to_string();
    assert!(!ws.is_stranger() && ws.workspace.people.is_empty(), "a workspace of its own");
    press(&mut ws, Act::Login(LoginAct::SignOut));
    press(&mut ws, Act::Login(LoginAct::Choose(before.clone())));
    assert!(ws.recovery.is_there);
    ws.drafts.recovery_code = code;
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert_eq!((ws.login.signed_in_id(), ws.is_stranger()), (Some(before.as_str()), false));
    assert!(other.shared.get(&account::own_entry(&made)).unwrap().is_some());
    // whoever has a role here is not asked for a code
    assert!(press_one(&mut ws, Act::Login(LoginAct::Recover)).is_empty() && ws.login.signed_in());
}

/// The code counts when it was typed again. Until then the line at the foot stands for it: without a code no key is in a backup.
#[test]
fn a_code_that_was_not_typed_again_is_none() {
    let _english = crate::l10n::in_english();
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-typed"));
    let mut ws = anna(&mac, &dir);
    press(&mut ws, Act::Recovery(RecoveryAct::Open));
    ws.drafts.recovery_code = "wrong".to_string();
    press(&mut ws, Act::Recovery(RecoveryAct::Save));
    assert!(ws.recovery.problem.is_some() && ws.code_need() == Some(CodeNeed::Missing) && !dir.path().join(recovery::FILE).exists());
    press(&mut ws, Act::CloseSheet);
    assert!(ws.recovery.code.is_none() && ws.drafts.recovery_code.is_empty());
    let is_backup = |line: &Line| line.place == Place::Backup;
    let line = ws.lines().into_iter().find(is_backup).expect("the foot says that the keys are only here");
    assert_eq!((line.words.key.as_str(), line.button()), ("azworkspace-line-keys-backup", "azworkspace-copy-save"));
    assert!(ws.recovery_line().is_none(), "one line, not two");
    // its button opens the sheet of the code
    press(&mut ws, Act::Fix(line.id));
    assert_eq!(ws.sheet, Sheet::Recovery);
    press(&mut ws, Act::CloseSheet);
    write_down(&mut ws);
    assert_eq!(ws.code_need(), None);
    // after a restart too, on the page that signs in and behind it
    drop(ws);
    let mut ws = mac.start(&dir);
    assert!(ws.login.shown() && ws.recovery_line().is_none());
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert!(ws.login.signed_in() && ws.recovery_line().is_none());
}

/// Anna's only computer goes, and she has no website and no server yet: nobody else can let her into her own workspace again. So the key of the account
/// is an open point from the first day, and each key after it that nobody can get again. A token that she makes anew at its provider is none.
#[test]
fn every_key_that_nobody_can_get_again_is_an_open_point_until_it_is_in_a_backup() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-every-key"));
    let mut ws = anna(&mac, &dir);
    let open = |ws: &Ws| ws.lines().iter().any(|line| line.id == "keys:backup");
    assert!(open(&ws), "the key of the account");
    let stick = TempDir::new("recovery-every-stick");
    let save = |ws: &mut Ws| {
        ws.drafts.recovery_path = stick.path().display().to_string();
        press(ws, Act::Recovery(RecoveryAct::SaveCopy));
    };
    write_down(&mut ws);
    assert!(open(&ws), "the code alone saves nothing outside of this computer");
    save(&mut ws);
    assert!(!open(&ws));
    for name in ["azlin-workspace-ssh-web-1", azworkspace_core::signed_doc::SIGNING_KEY_NAME, "azlin-workspace-page-p1"] {
        ws.services.keyring.set(name, "a new key").unwrap();
        let _next = apply(&mut ws, Answer { done: Done::Copies, left: Vec::new(), result: Ok(None) });
        assert!(open(&ws), "{name}");
        save(&mut ws);
        assert!(!open(&ws), "{name}");
    }
    ws.services.keyring.set("azworkspace.provider.hetzner", "a new token").unwrap();
    ws.look_keys();
    assert!(!open(&ws), "the provider gives another one");
    // one that the keyring did not give for a copy
    ws.recovery.left = vec![HeldKey::of(SHARED, "azworkspace.provider.hetzner")];
    ws.look_keys();
    assert!(!open(&ws));
    ws.recovery.left = vec![HeldKey::of(SHARED, "azlin-workspace-ssh-web-1")];
    ws.look_keys();
    assert!(open(&ws));
}

/// The window looks again after every job that kept a key or took one away.
#[test]
fn a_key_that_a_job_made_is_noticed_once() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-noticed"));
    let ws = anna(&mac, &dir);
    let _of_the_login = ws.services.proven.take_changed();
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    assert!(ws.services.proven.take_changed());
    assert!(!ws.services.proven.take_changed());
    ws.services.keyring.delete("azlin-workspace-ssh-web-1").unwrap();
    assert!(ws.services.proven.take_changed());
}

/// The key that signs the websites was made with the first one. It is an open point until a backup has it.
#[test]
fn the_keys_of_the_servers_are_an_open_point_until_they_are_in_a_backup() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-keys-backup"));
    let mut ws = anna(&mac, &dir);
    let open = |ws: &mut Ws| {
        ws.look_keys();
        ws.lines().iter().any(|line| line.id == "keys:backup")
    };
    // the button of the line shows a new code, and the sheet goes on to the backup
    press(&mut ws, Act::Fix("keys:backup".to_string()));
    assert!(ws.sheet == Sheet::Recovery && ws.recovery.code.is_some());
    write_down(&mut ws);
    press(&mut ws, Act::CloseSheet);
    press(&mut ws, Act::Fix("keys:backup".to_string()));
    assert!(ws.sheet == Sheet::Recovery && ws.recovery.page == Page::Copy);
    let stick = TempDir::new("recovery-keys-stick");
    let save = |ws: &mut Ws| {
        ws.drafts.recovery_path = stick.path().display().to_string();
        press(ws, Act::Recovery(RecoveryAct::SaveCopy));
    };
    save(&mut ws);
    assert!(!open(&mut ws));
    // azproxy made its key at its own start: the workspace did not keep it, and its note names it
    let proxy = azproxy::home::Home::new(ws.services.proxy_home.clone().unwrap());
    mac.owner.set(azproxy::keychain::OWNER_ITEM, "owner").unwrap();
    std::fs::create_dir_all(proxy.dir()).unwrap();
    std::fs::write(proxy.dir().join("owner.key.ref"), "azlin-key-ref 1\n").unwrap();
    assert!(open(&mut ws));
    save(&mut ws);
    assert!(!ws.lines().iter().any(|line| line.id == "keys:backup") && !open(&mut ws));
    // another key, or another code: the backup of before does not help
    ws.services.owner_keyring.set(azproxy::keychain::OWNER_ITEM, "another owner").unwrap();
    assert!(open(&mut ws));
    press(&mut ws, Act::Recovery(RecoveryAct::OpenCopy));
    save(&mut ws);
    assert!(!open(&mut ws));
    write_down(&mut ws);
    assert!(open(&mut ws));
}

/// The code is made at a later start than the account.
#[test]
fn a_code_is_saved_at_once_after_the_next_sign_in() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-next-start"));
    drop(anna(&mac, &dir));
    let mut ws = mac.start(&dir);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    write_down(&mut ws);
    assert!(ws.recovery.problem.is_none() && matches!(ws.login.step, Step::SignedIn(_)));
}

/// A key that only the older file has does not go with a new code: the older file stays, and he hears of it.
#[test]
fn a_new_code_loses_no_copy() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-new-code"));
    let mut ws = anna(&mac, &dir);
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    let old = write_down(&mut ws);
    ws.services.keyring.set("azlin-workspace-ssh-db-1", "login of db").unwrap();
    // another program took it out of the keyring
    mac.shared.delete(&entry_of(ws.login.signed_in_id().unwrap(), "azlin-workspace-ssh-db-1")).unwrap();
    let new = write_down(&mut ws);
    let said = ws.notice.clone().unwrap();
    assert_eq!((said.key.as_str(), said.get("keys")), ("azworkspace-recovery-left", Some("azlin-workspace-ssh-db-1")));
    let older = dir.path().join(said.get("file").unwrap());
    let older: RecoveryFile = serde_json::from_slice(&std::fs::read(older).unwrap()).unwrap();
    let names = |file: &RecoveryFile, code: &str| file.open(code, (SHARED, ACCOUNT_KEY_NAME)).unwrap().keys.into_iter().map(|key| key.name).collect::<Vec<_>>();
    assert!(names(&older, &old).contains(&"azlin-workspace-ssh-db-1".to_string()));
    let newest = recovery::load(dir.path()).unwrap().unwrap();
    assert!(!names(&newest, &new).contains(&"azlin-workspace-ssh-db-1".to_string()) && newest.has(OWNER, azproxy::keychain::CONTROL_ITEM));
    assert!(newest.open(&old, (SHARED, ACCOUNT_KEY_NAME)).is_err());
    // when the newest file has everything the older one goes: somebody may have seen its code
    let files = || std::fs::read_dir(dir.path()).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with("recovery")).count();
    let before = files();
    write_down(&mut ws);
    assert_eq!((files(), ws.notice.as_ref().map(|words| words.key.as_str())), (before, Some("azworkspace-recovery-made")));
}

/// A copy that was damaged on the disk is made again at the next sign-in: the keyring has the key.
#[test]
fn a_damaged_copy_is_made_again() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-damaged"));
    let mut ws = anna(&mac, &dir);
    let code = write_down(&mut ws);
    drop(ws);
    let mut file = recovery::load(dir.path()).unwrap().unwrap();
    for kept in &mut file.kept {
        kept.sealed = "AAAA".to_string();
    }
    recovery::save(dir.path(), &file).unwrap();
    let mut ws = mac.start(&dir);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    let opened = recovery::load(dir.path()).unwrap().unwrap().open(&code, (SHARED, ACCOUNT_KEY_NAME)).unwrap();
    assert!(opened.broken.is_empty() && opened.keys.iter().any(|key| key.name == azproxy::keychain::CONTROL_ITEM));
}

/// A keyring that takes some keys and refuses the others: nobody is signed in, and the code is asked for again.
#[test]
fn half_a_way_back_does_not_look_like_a_whole_one() {
    struct Full(Arc<MemoryKeyring>);
    impl KeyringStore for Full {
        fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
            self.0.get(key)
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
            Err(KeyringError::Denied)
        }
        fn delete(&self, key: &str) -> Result<(), KeyringError> {
            self.0.delete(key)
        }
    }
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-half"));
    let code = write_down(&mut anna(&mac, &dir));
    let (shared, owner) = (Arc::new(MemoryKeyring::new()), Arc::new(MemoryKeyring::new()));
    let broken = Keyrings { shared: shared.clone(), owner: Arc::new(Full(owner.clone())), ci: None };
    assert!(restore(dir.path(), dir.path(), &code, &broken, &broken, Asking::User).is_err());
    assert_eq!(shared.get(ACCOUNT_KEY_NAME).unwrap(), None);
    let whole = Keyrings { owner: owner.clone(), ..broken };
    owner.set(azproxy::keychain::CONTROL_ITEM, "of another program").unwrap();
    let said = restore(dir.path(), dir.path(), &code, &whole, &whole, Asking::User).unwrap().unwrap();
    assert_eq!((said.key.as_str(), said.get("keys")), ("azworkspace-recovery-not-back", Some(azproxy::keychain::CONTROL_ITEM)));
    assert_eq!(owner.get(azproxy::keychain::CONTROL_ITEM).unwrap().as_deref(), Some("of another program"), "it is not replaced");
    assert!(shared.get(ACCOUNT_KEY_NAME).unwrap().is_some());
}

/// The servers know the key of the code. The one that this computer had is put aside and not lost, and the window asks for a new one.
#[test]
fn the_signing_key_of_the_code_counts_and_the_one_that_is_here_is_put_aside() {
    use azworkspace_core::signing_change::{self, Noted};
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-signing"));
    let mut ws = anna(&mac, &dir);
    ws.services.keyring.set(SIGNING_KEY_NAME, "of the lost computer").unwrap();
    let code = write_down(&mut ws);
    let id = ws.login.account().unwrap().key_id.clone();
    let before = |shared: &dyn KeyringStore| signing_change::names_before().filter_map(|name| shared.get(&name).unwrap()).collect::<Vec<_>>();
    for (own, aside) in [(None, vec![]), (Some("of this one"), vec!["of this one".to_string()])] {
        signing_change::forget(dir.path());
        let (shared, owner) = (Arc::new(MemoryKeyring::new()), Arc::new(MemoryKeyring::new()));
        let mine = OfAccount::coming_back(shared.clone(), &id);
        if let Some(own) = own {
            mine.set(SIGNING_KEY_NAME, own).unwrap();
        }
        let keyrings = Keyrings { shared: shared.clone(), owner, ci: None };
        let _said = restore(dir.path(), dir.path(), &code, &keyrings, &keyrings, Asking::User).unwrap();
        assert_eq!(mine.get(SIGNING_KEY_NAME).unwrap().as_deref(), Some("of the lost computer"));
        assert_eq!((before(&*mine), signing_change::noted(dir.path())), (aside.clone(), Noted::CameBack));
        // once more: it is here already, and it takes no second place
        signing_change::forget(dir.path());
        let _said = restore(dir.path(), dir.path(), &code, &keyrings, &keyrings, Asking::User).unwrap();
        assert_eq!((before(&*mine), signing_change::noted(dir.path())), (aside, Noted::No));
    }
}

/// Somebody brings the file of an older code back, to read what comes from now on.
#[test]
fn an_older_file_is_not_taken_for_the_newest() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-older"));
    let mut ws = anna(&mac, &dir);
    write_down(&mut ws);
    let mut older = recovery::load(dir.path()).unwrap().unwrap();
    older.made = 5;
    let text = Secret::from_string(mac.shared.get(ACCOUNT_KEY_NAME).unwrap().unwrap());
    let older = RecoveryFile { kept: older.kept, ..RecoveryFile::new(&recovery::new_code(&mut OsRng).unwrap(), &older.account, &keys_of_text(&text).unwrap(), &mut OsRng, 5).unwrap() };
    recovery::save(dir.path(), &older).unwrap();
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    assert!(!recovery::load(dir.path()).unwrap().unwrap().has(SHARED, "azlin-workspace-ssh-web-1"));
    ws.look_recovery();
    assert_eq!(ws.code_need(), Some(CodeNeed::Dead));
    // a damaged one is told of too, and a new code gets him out
    std::fs::write(dir.path().join(recovery::FILE), "{").unwrap();
    ws.look_recovery();
    assert_eq!(ws.code_need(), Some(CodeNeed::Dead));
    write_down(&mut ws);
    assert!(ws.recovery_line().is_none());
}

/// The folder has the account file of another account than the keyring, and the workspace names neither: he is not shut out.
#[test]
fn an_account_file_that_the_workspace_does_not_name_shuts_nobody_out() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-two-accounts"));
    let id = anna(&mac, &dir).login.signed_in_id().unwrap().to_string();
    let (other, elsewhere) = (Computer::new(), TempDir::new("recovery-two-accounts-2"));
    drop(anna(&other, &elsewhere));
    let fresh = TempDir::new("recovery-two-accounts-3");
    std::fs::copy(elsewhere.path().join(account::ACCOUNT_FILE), fresh.path().join(account::ACCOUNT_FILE)).unwrap();
    let mut ws = mac.start(&fresh);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
    // one that the workspace names is another thing
    let mut ws = mac.start(&elsewhere);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert!(matches!(&ws.login.step, Step::Refused(Refusal::OtherKey)));
}

/// Somebody who can write into the folder puts his own file there: no key is sealed for him.
#[test]
fn no_key_is_copied_into_a_file_of_somebody_else() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-foreign"));
    let mut ws = anna(&mac, &dir);
    write_down(&mut ws);
    let (mallory, hers) = (Computer::new(), TempDir::new("recovery-foreign-2"));
    let mut other = anna(&mallory, &hers);
    write_down(&mut other);
    for file in [recovery::FILE, account::ACCOUNT_FILE] {
        std::fs::copy(hers.path().join(file), dir.path().join(file)).unwrap();
    }
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    assert!(!recovery::load(dir.path()).unwrap().unwrap().has(SHARED, "azlin-workspace-ssh-web-1"));
}

#[test]
fn the_sheet_shows_the_code_and_the_field() {
    let _english = crate::l10n::in_english();
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-sheet"));
    let mut ws = anna(&mac, &dir);
    press(&mut ws, Act::Recovery(RecoveryAct::Open));
    let app = RefAny::new(());
    let (_, dom) = sheet(&ws, &app);
    for id in ["workspace-recovery-shown", "workspace-recovery-code", "workspace-recovery-save"] {
        assert!(crate::has_id(&dom, id), "{id}");
    }
}

/// "You can restore the account with your recovery code": one can, with every other key, after this computer forgot the account.
#[test]
fn an_account_that_was_removed_from_this_computer_comes_back_with_the_code() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-removed"));
    let mut ws = anna(&mac, &dir);
    let id = ws.login.signed_in_id().unwrap().to_string();
    let code = write_down(&mut ws);
    ws.services.keyring.set("azlin-workspace-ssh-web-1", "login of web").unwrap();
    press(&mut ws, Act::Login(LoginAct::Forget(id.clone())));
    press(&mut ws, Act::Login(LoginAct::ForgetNow));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-forget-done"));
    assert_eq!(mac.shared.get(ACCOUNT_KEY_NAME).unwrap(), None);
    assert_eq!(mac.shared.get(&entry_of(&id, "azlin-workspace-ssh-web-1")).unwrap().as_deref(), Some("login of web"), "no other key went");
    assert!(ws.login.shown() && ws.recovery.is_there);
    assert!(ws.login.file.is_none());
    ws.drafts.recovery_code = code;
    press(&mut ws, Act::Login(LoginAct::Recover));
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
}

/// The list of the accounts is lost: the accounts are found by their folders, and each signs in.
#[test]
fn a_lost_list_loses_no_account() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-list"));
    let mut ws = anna(&mac, &dir);
    let first = ws.login.signed_in_id().unwrap().to_string();
    press(&mut ws, Act::Login(LoginAct::SignOut));
    press(&mut ws, Act::Login(LoginAct::Create));
    let second = ws.login.signed_in_id().unwrap().to_string();
    press(&mut ws, Act::Login(LoginAct::SignOut));
    std::fs::remove_file(dir.path().join(azworkspace_core::accounts_here::FILE)).unwrap();
    for id in [second, first] {
        let mut ws = mac.start(&dir);
        press(&mut ws, Act::Login(LoginAct::Choose(id.clone())));
        press(&mut ws, Act::Login(LoginAct::LogIn));
        assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
        press(&mut ws, Act::Login(LoginAct::SignOut));
    }
}

/// What the question before a removal says of the code: it works, there is none, or nobody can say.
#[test]
fn whether_a_code_works_is_said_and_never_guessed() {
    struct Mute;
    impl KeyringStore for Mute {
        fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
            Err(KeyringError::NotAsked)
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
            Err(KeyringError::NotAsked)
        }
        fn delete(&self, _key: &str) -> Result<(), KeyringError> {
            Err(KeyringError::NotAsked)
        }
    }
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-way-back"));
    let mut ws = anna(&mac, &dir);
    let file = ws.login.file.clone().unwrap();
    let way = |keyring: &dyn KeyringStore| way_back(dir.path(), &file, keyring);
    assert_eq!(way(mac.shared.as_ref()), WayBack::None, "no code was made");
    write_down(&mut ws);
    assert_eq!(way(mac.shared.as_ref()), WayBack::Works);
    assert_eq!(way(&Mute), WayBack::NotKnown, "the keyring does not say which code is the newest");
    mac.shared.set(NEWEST, "1").unwrap();
    assert_eq!(way(mac.shared.as_ref()), WayBack::None, "the file is the one of an older code");
    mac.shared.set(NEWEST, "x").unwrap();
    assert_eq!(way(mac.shared.as_ref()), WayBack::NotKnown);
    std::fs::write(dir.path().join(recovery::FILE), "no file of ours").unwrap();
    assert_eq!(way(mac.shared.as_ref()), WayBack::NotKnown, "a file that cannot be read");
}

/// Another window took the account away and made a new one: this window, which still shows the old one, removes nothing.
#[test]
fn a_window_that_shows_an_older_account_removes_no_key() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-stale"));
    let mut old = anna(&mac, &dir);
    let id = old.login.signed_in_id().unwrap().to_string();
    let mut other = mac.start(&dir);
    press(&mut other, Act::Login(LoginAct::Forget(id.clone())));
    press(&mut other, Act::Login(LoginAct::ForgetNow));
    press(&mut other, Act::Login(LoginAct::Create));
    let made = other.login.signed_in_id().unwrap().to_string();
    let key = mac.shared.get(ACCOUNT_KEY_NAME).unwrap().expect("the new key");
    press(&mut old, Act::Login(LoginAct::Forget(id)));
    assert_eq!(old.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-forget-done"));
    press(&mut old, Act::Login(LoginAct::ForgetNow));
    assert_eq!(mac.shared.get(ACCOUNT_KEY_NAME).unwrap(), Some(key));
    assert!(old.login.shown() && old.login.accounts.get(&made).is_some(), "it shows who is here now");
}

/// What lies in the entry of the account and is no key is put aside, each time under a name of its own.
#[test]
fn two_keys_nobody_can_read_are_both_kept() {
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-unreadable"));
    let code = write_down(&mut anna(&mac, &dir));
    let shared = Arc::new(MemoryKeyring::new());
    let keyrings = Keyrings { shared: shared.clone(), owner: Arc::new(MemoryKeyring::new()), ci: None };
    for damaged in ["no key", "no key either"] {
        shared.set(ACCOUNT_KEY_NAME, damaged).unwrap();
        let _said = restore(dir.path(), dir.path(), &code, &keyrings, &keyrings, Asking::Never).unwrap();
    }
    let kept = shared.names().into_iter().filter(|name| name.contains("unreadable")).count();
    assert_eq!(kept, 2);
}

/// A key the system does not show without a question: the page says first what comes, and until then nothing is changed.
#[test]
fn the_way_back_asks_nothing_that_was_not_announced() {
    struct Asks;
    impl KeyringStore for Asks {
        fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
            Err(KeyringError::NotAsked)
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
            Err(KeyringError::NotAsked)
        }
        fn delete(&self, _key: &str) -> Result<(), KeyringError> {
            Err(KeyringError::NotAsked)
        }
    }
    let (mac, dir) = (Computer::new(), TempDir::new("recovery-announced"));
    let code = write_down(&mut anna(&mac, &dir));
    let (shared, owner) = (Arc::new(MemoryKeyring::new()), Arc::new(MemoryKeyring::new()));
    let keyrings = Keyrings { shared: shared.clone(), owner: owner.clone(), ci: None };
    let quiet = Keyrings { shared: Arc::new(Asks), owner: Arc::new(Asks), ci: None };
    assert!(matches!(restore(dir.path(), dir.path(), &code, &keyrings, &quiet, Asking::Never), Err(NotBack::HasToAsk(KeyringError::NotAsked))));
    assert!(shared.names().is_empty() && owner.names().is_empty());
    // announced: the account is back, and no other entry is asked about
    let said = restore(dir.path(), dir.path(), &code, &keyrings, &quiet, Asking::User).unwrap().unwrap();
    assert_eq!(said.key, "azworkspace-recovery-not-back");
    assert!(shared.get(ACCOUNT_KEY_NAME).unwrap().is_some());
}

/// What stays out of a copy and what was put aside is said once, together with the keys that did not come back.
#[test]
fn what_a_copy_left_out_is_said_with_the_keys() {
    let keys = Words::new("azworkspace-recovery-not-back").arg("keys", "ssh-web");
    assert_eq!(words_of_back(&Back::default(), None), None);
    assert_eq!(words_of_back(&Back::default(), Some(keys.clone())), Some(keys.clone()));
    let back = Back { stays: vec!["ci/a.db".to_string(), "ci/stores.json".to_string()], aside: Vec::new() };
    let said = words_of_back(&back, None).unwrap();
    assert_eq!((said.key.as_str(), said.get("stays"), said.get("aside"), said.get("keys")), ("azworkspace-copy-back", Some("ci/a.db, ci/stores.json"), Some("none"), Some("none")));
    let said = words_of_back(&Back { stays: Vec::new(), aside: vec!["kept-until-11-account.json".to_string()] }, Some(keys)).unwrap();
    assert_eq!((said.get("stays"), said.get("aside"), said.get("keys")), (Some("none"), Some("kept-until-11-account.json"), Some("ssh-web")));
}
