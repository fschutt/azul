//! The sign-in as a person meets it: whatever lies in the keychain and whatever the person answers, he ends in his workspace, or at one
//! plain sentence with a button that works. And nothing the system leaves unanswered holds the page up.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::OnceLock,
    time::Instant,
};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    account::{self, own_entry, ACCOUNT_KEY_NAME},
    accounts_here::folder_of,
    admin_model,
    limits::Limits,
};

use crate::{
    has_id,
    ws::Ws,
    ws_actions::Act,
    ws_e2e::press,
    ws_login::{LoginAct, Open, Refusal, Step, LATE},
    ws_mac_test::{arrives, begin, next_start_asks, page, AtDialog, Mac, Person, OLD_PLACE},
    ws_recovery::RecoveryAct,
};

fn login(act: LoginAct) -> Act {
    Act::Login(act)
}

/// Creates an account, as a person does; its id.
fn create(ws: &mut Ws) -> String {
    press(ws, login(LoginAct::Create));
    ws.login.signed_in_id().unwrap_or_else(|| panic!("not signed in: {:?}", ws.login.step)).to_string()
}

fn save(ws: &Ws) {
    admin_model::save(&ws.dir, &ws.workspace, &Limits::default()).unwrap();
}

/// Writes a recovery code down.
fn write_down(ws: &mut Ws) -> String {
    press(ws, Act::Recovery(RecoveryAct::Open));
    let code = ws.recovery.code.as_ref().unwrap().to_string();
    ws.drafts.recovery_code = azul_crypto::SecretText::new(code.clone());
    press(ws, Act::Recovery(RecoveryAct::Save));
    assert_eq!(ws.recovery.is_made, Some(true));
    code
}

fn step_words(ws: &Ws) -> String {
    match &ws.login.step {
        Step::Refused(refusal) => refusal.words().key,
        step => format!("{step:?}"),
    }
}

/// The page is one a person can go on from: the buttons are there, and a refusal is a sentence of ours.
fn is_open(ws: &Ws, cell: &str) {
    let (dom, said) = page(ws);
    assert!(ws.login.shown() && ws.running == 0 && ws.busy.is_none(), "{cell}: {} still runs", ws.running);
    assert!(has_id(&dom, "workspace-login-create") && has_id(&dom, "workspace-login-log-in"), "{cell}: {said:?}");
    assert!(!said.iter().any(|text| text.contains("azworkspace-")), "{cell}: a text is missing: {said:?}");
    if matches!(ws.login.step, Step::Refused(_)) {
        assert!(has_id(&dom, "workspace-login-problem"), "{cell}: no reason: {said:?}");
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        if entry.path().is_dir() {
            copy(&entry.path(), &to.join(entry.file_name()));
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

/// A computer with two accounts, the first with a recovery code; both are signed out.
struct Family {
    home: TempDir,
    first: String,
    second: String,
    code: String,
    keys: BTreeMap<String, String>,
    /// The key of an account that was never here.
    stray: String,
}

fn family() -> &'static Family {
    static FAMILY: OnceLock<Family> = OnceLock::new();
    FAMILY.get_or_init(|| {
        let (mac, home) = (Mac::new(), TempDir::new("ways-family"));
        let mut ws = mac.start(&home);
        let first = create(&mut ws);
        ws.workspace.add_domain("anna.example", &Limits::default()).unwrap();
        save(&ws);
        let code = write_down(&mut ws);
        press(&mut ws, login(LoginAct::SignOut));
        let second = create(&mut ws);
        press(&mut ws, login(LoginAct::SignOut));
        let keys = [ACCOUNT_KEY_NAME.to_string(), own_entry(&second)].map(|entry| (entry.clone(), mac.peek(&entry).expect("a key")));
        let (elsewhere, other) = (Mac::new(), TempDir::new("ways-stray"));
        create(&mut elsewhere.start(&other));
        Family { home, first, second, code, keys: keys.into_iter().collect(), stray: elsewhere.peek(ACCOUNT_KEY_NAME).unwrap() }
    })
}

/// What lies under the entry of the first account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lies {
    Here,
    /// Only under the service of an earlier version.
    InTheOldPlace,
    /// A mark of an earlier version, no key.
    AMark,
    Nothing,
    /// Another build made it, and the person refuses the question.
    Refused,
    /// Another build made it, and the person closes the question.
    Closed,
    /// Another build made it, and the person types a wrong password.
    Mistyped,
    OfAnotherBuild,
    OfAnotherAccount,
    /// The keychain is locked, and the person refuses to open it.
    Locked,
}

const ALL: [Lies; 10] = [Lies::Here, Lies::InTheOldPlace, Lies::AMark, Lies::Nothing, Lies::Refused, Lies::Closed, Lies::Mistyped, Lies::OfAnotherBuild, Lies::OfAnotherAccount, Lies::Locked];

/// One cell: a computer as it lies before the person starts the program.
#[derive(Clone, Copy, Debug)]
struct Cell {
    has_file: bool,
    lies: Lies,
    has_code: bool,
    is_several: bool,
}

impl Cell {
    fn computer(self) -> (Mac, TempDir) {
        let family = family();
        let (mac, home) = (Mac::new(), TempDir::new("ways-cell"));
        copy(family.home.path(), home.path());
        let gone = |name: &str| std::fs::remove_file(home.path().join(name)).unwrap();
        if !self.has_file {
            gone(account::ACCOUNT_FILE);
        }
        if !self.has_code {
            gone(azworkspace_core::recovery::FILE);
        }
        if self.is_several {
            mac.put(&own_entry(&family.second), &family.keys[&own_entry(&family.second)]);
        } else {
            gone(azworkspace_core::accounts_here::FILE);
            std::fs::remove_dir_all(home.path().join(azworkspace_core::accounts_here::FOLDERS)).unwrap();
        }
        let key = family.keys[ACCOUNT_KEY_NAME].as_str();
        match self.lies {
            Lies::Nothing => {}
            Lies::InTheOldPlace => mac.of(OLD_PLACE).put(ACCOUNT_KEY_NAME, key),
            Lies::AMark => mac.put(ACCOUNT_KEY_NAME, "azlin-moved-to:azlin"),
            Lies::OfAnotherAccount => mac.put(ACCOUNT_KEY_NAME, &family.stray),
            Lies::Here | Lies::Refused | Lies::Closed | Lies::Mistyped | Lies::OfAnotherBuild | Lies::Locked => mac.put(ACCOUNT_KEY_NAME, key),
        }
        match self.lies {
            Lies::Refused => mac.person(Person::Refuses),
            Lies::Closed => mac.person(Person::Closes),
            Lies::Mistyped => mac.person(Person::Mistypes),
            Lies::Locked => {
                mac.person(Person::Refuses);
                mac.lock(true);
            }
            _ => {}
        }
        if matches!(self.lies, Lies::Refused | Lies::Closed | Lies::Mistyped | Lies::OfAnotherBuild) {
            mac.of_another_build(ACCOUNT_KEY_NAME);
        }
        (mac, home)
    }

    /// The window at its start, with the first account chosen where there are two.
    fn start(self, mac: &Mac, home: &TempDir) -> Ws {
        let mut ws = mac.start(home);
        if self.is_several {
            press(&mut ws, login(LoginAct::Choose(family().first.clone())));
        }
        ws
    }

    /// What "Log in" comes to: "" is signed in.
    fn expected(self) -> &'static str {
        // the list of several accounts names the first one also when its file is lost
        let is_known = self.has_file || self.is_several;
        match self.lies {
            Lies::Here | Lies::OfAnotherBuild => "",
            Lies::InTheOldPlace | Lies::Nothing if is_known => "azworkspace-login-key-gone",
            Lies::InTheOldPlace | Lies::Nothing => "azworkspace-login-no-key",
            Lies::AMark => "azworkspace-login-key-bad",
            Lies::OfAnotherAccount if is_known => "azworkspace-login-other-key",
            // nobody is named here, and a key is: its account signs in
            Lies::OfAnotherAccount => "",
            Lies::Closed => "azworkspace-login-closed",
            Lies::Mistyped => "azworkspace-login-wrong-password",
            Lies::Refused | Lies::Locked => "azworkspace-login-not-read",
        }
    }
}

/// {account file or none} x {what lies in the keychain} x {recovery code or none} x {one account or several}: 80 computers. On each: "Log
/// in"; then another account, when there is one; the recovery code, when there is one; and a new account, always.
#[test]
fn from_every_state_of_the_computer_there_is_a_way_on() {
    let _english = crate::l10n::in_english();
    let family = family();
    for (has_file, lies, has_code, is_several) in [true, false].into_iter().flat_map(|file| ALL.into_iter().flat_map(move |lies| [(true, true), (true, false), (false, true), (false, false)].map(|(code, several)| (file, lies, code, several)))) {
        let cell = Cell { has_file, lies, has_code, is_several };
        let name = format!("{cell:?}");
        let (mac, home) = cell.computer();
        let before = mac.peek(ACCOUNT_KEY_NAME);
        let mut ws = cell.start(&mac, &home);
        is_open(&ws, &name);
        assert_eq!(mac.questions(), 0, "{name}: nothing is asked before a press");

        press(&mut ws, login(LoginAct::LogIn));
        assert!(mac.questions() <= 1, "{name}: one press, one question at most: {}", mac.questions());
        if cell.expected().is_empty() {
            assert!(ws.login.signed_in(), "{name}: {}", step_words(&ws));
            continue;
        }
        assert_eq!(step_words(&ws), cell.expected(), "{name}");
        is_open(&ws, &name);
        assert_eq!(mac.peek(ACCOUNT_KEY_NAME), before, "{name}: a refusal changes nothing");

        if is_several && lies != Lies::Locked {
            press(&mut ws, login(LoginAct::Choose(family.second.clone())));
            press(&mut ws, login(LoginAct::LogIn));
            assert_eq!(ws.login.signed_in_id(), Some(family.second.as_str()), "{name}: the other account: {}", step_words(&ws));
            press(&mut ws, login(LoginAct::SignOut));
        }
        by_code(cell, &name);

        // a new account, whatever is wrong with the one that is here
        let mut ws = cell.start(&mac, &home);
        press(&mut ws, login(LoginAct::Create));
        if ws.login.refusal() == Some(&Refusal::Exists) {
            is_open(&ws, &name);
            press(&mut ws, login(LoginAct::Create));
        }
        if lies == Lies::Locked {
            assert_eq!(step_words(&ws), "azworkspace-login-not-kept", "{name}");
            is_open(&ws, &name);
            // the person opens the keychain, and the same button works
            mac.person(Person::Allows);
            press(&mut ws, login(LoginAct::Create));
        }
        let made = ws.login.signed_in_id().unwrap_or_else(|| panic!("{name}: a new account: {}", step_words(&ws))).to_string();
        assert!(made != family.first && made != family.second, "{name}");
        if before.is_some() {
            assert_eq!(mac.peek(ACCOUNT_KEY_NAME), before, "{name}: the new key replaced none");
        }
        if lies == Lies::InTheOldPlace {
            assert!(mac.of(OLD_PLACE).peek(ACCOUNT_KEY_NAME).is_some(), "{name}: the old entry is untouched");
        }
    }
}

/// A key and no file at all: a new account is offered after the one sentence about the key, and leaves the key alone.
#[test]
fn a_key_without_files_is_said_once_and_a_new_account_goes_beside_it() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-key-only"));
    let key = family().keys[ACCOUNT_KEY_NAME].clone();
    mac.put(ACCOUNT_KEY_NAME, &key);
    mac.of_another_build(ACCOUNT_KEY_NAME);
    let mut ws = mac.start(&home);
    press(&mut ws, login(LoginAct::Create));
    assert_eq!(step_words(&ws), "azworkspace-login-exists");
    assert_eq!(mac.questions(), 0, "to see that there is a key nothing is asked");
    is_open(&ws, "a key without files");
    let made = create(&mut ws);
    assert_eq!(ws.dir, folder_of(home.path(), &made));
    assert_eq!(mac.peek(ACCOUNT_KEY_NAME), Some(key));
}

/// The recovery code on a computer in the state of `cell`: the first account is back.
fn by_code(cell: Cell, name: &str) {
    let family = family();
    let (mac, home) = cell.computer();
    let mut ws = cell.start(&mac, &home);
    assert_eq!(has_id(&page(&ws).0, "workspace-login-code"), cell.has_code, "{name}: the way back is shown when there is one");
    if !cell.has_code {
        return;
    }
    press(&mut ws, login(LoginAct::AskCode));
    ws.drafts.recovery_code = azul_crypto::SecretText::new("0000");
    press(&mut ws, login(LoginAct::Recover));
    is_open(&ws, name);
    ws.drafts.recovery_code = azul_crypto::SecretText::new(family.code.clone());
    press(&mut ws, login(LoginAct::Recover));
    if matches!(cell.lies, Lies::Refused | Lies::Closed | Lies::Mistyped | Lies::Locked) {
        is_open(&ws, name);
        mac.person(Person::Allows);
        press(&mut ws, login(LoginAct::Recover));
    }
    assert_eq!(ws.login.signed_in_id(), Some(family.first.as_str()), "{name}: with the code: {}", step_words(&ws));
}

/// A new computer. "Log in" says where an account of another computer comes from; "Restore workspace" says which field is empty, and closes again.
#[test]
fn a_new_computer_shows_the_way_on_and_the_way_back() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-new-computer"));
    let mut ws = mac.start(&home);
    press(&mut ws, login(LoginAct::LogIn));
    let (dom, said) = page(&ws);
    assert_eq!(step_words(&ws), "azworkspace-login-no-key");
    assert!(has_id(&dom, "workspace-login-way") && has_id(&dom, "workspace-login-copy") && !has_id(&dom, "workspace-login-details"), "{said:?}");
    press(&mut ws, login(LoginAct::AskCopy));
    for (path, code, words) in [("", "", "azworkspace-copy-no-file"), ("", "1234", "azworkspace-copy-no-file"), ("/nowhere/AzWorkspace.azworkspace", " ", "azworkspace-recovery-not-typed")] {
        ws.drafts.recovery_path = path.to_string();
        ws.drafts.recovery_code = azul_crypto::SecretText::new(code.to_string());
        press(&mut ws, login(LoginAct::Recover));
        assert_eq!(step_words(&ws), words);
        is_open(&ws, words);
        assert!(has_id(&page(&ws).0, "workspace-login-fields-cancel") && !ws.services.gate.is_open());
    }
    press(&mut ws, login(LoginAct::Cancel));
    let (dom, said) = page(&ws);
    assert!(!has_id(&dom, "workspace-login-recover") && !has_id(&dom, "workspace-login-problem") && has_id(&dom, "workspace-login-copy"), "as at the start: {said:?}");
    assert!(ws.drafts.recovery_code.is_empty() && ws.drafts.recovery_path.is_empty());
}

/// Two people at one computer: each has a workspace of his own, the one who was here last is chosen, and a key that is gone is one person's
/// trouble only.
#[test]
fn several_accounts_live_beside_each_other() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-several"));
    let mut ws = mac.start(&home);
    assert!(!has_id(&page(&ws).0, "workspace-login-account"), "nobody is known yet");
    let anna = create(&mut ws);
    ws.workspace.add_domain("anna.example", &Limits::default()).unwrap();
    save(&ws);
    ws.login.accounts.call(&anna, "Anna").unwrap();
    ws.login.accounts.save(home.path(), &Limits::default()).unwrap();
    press(&mut ws, login(LoginAct::SignOut));

    // one account: its name as text, no list
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-account") && !has_id(&dom, "workspace-login-accounts"), "{said:?}");
    assert!(said.contains(&"Anna".to_string()), "{said:?}");

    // the second person makes her own: one press, and nothing of Anna's is in it
    let berta = create(&mut ws);
    assert_ne!(anna, berta);
    assert!(ws.workspace.domains.is_empty() && !ws.is_stranger(), "a workspace of her own");
    assert_eq!(ws.dir, folder_of(home.path(), &berta));
    ws.workspace.add_domain("berta.example", &Limits::default()).unwrap();
    save(&ws);
    press(&mut ws, login(LoginAct::SignOut));

    // the next start has the one who was here last
    let mut ws = mac.start(&home);
    assert_eq!(ws.login.file.as_ref().map(|file| file.key_id()), Some(berta.as_str()));
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-accounts") && !has_id(&dom, "workspace-login-account"), "{said:?}");

    // Anna chooses herself: her workspace, her key
    press(&mut ws, login(LoginAct::Choose(anna.clone())));
    assert!(ws.login.shown(), "choosing signs nobody in");
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!(ws.login.signed_in_id(), Some(anna.as_str()));
    assert_eq!(ws.workspace.domains.iter().map(|domain| domain.name.as_str()).collect::<Vec<_>>(), ["anna.example"]);
    press(&mut ws, login(LoginAct::SignOut));
    assert_eq!(mac.start(&home).login.file.map(|file| file.key_id().to_string()), Some(anna.clone()), "now she is the first");

    // Anna's key is gone: Berta signs in as ever
    mac.drop_entry(ACCOUNT_KEY_NAME);
    let mut ws = mac.start(&home);
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!(step_words(&ws), "azworkspace-login-key-gone");
    press(&mut ws, login(LoginAct::Choose(berta.clone())));
    assert_eq!(ws.login.step, Step::Idle, "the trouble of the one is not shown with the other");
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!(ws.login.signed_in_id(), Some(berta.as_str()));
    assert_eq!(ws.workspace.domains.iter().map(|domain| domain.name.as_str()).collect::<Vec<_>>(), ["berta.example"]);
}

/// A computer with one account whose key another build made, on the page that signs in.
fn asks(name: &str) -> (Mac, TempDir, Ws, String) {
    let (mac, home) = (Mac::new(), TempDir::new(name));
    let mut ws = mac.start(&home);
    let id = create(&mut ws);
    press(&mut ws, login(LoginAct::SignOut));
    mac.of_another_build(ACCOUNT_KEY_NAME);
    let ws = mac.start(&home);
    (mac, home, ws, id)
}

/// The program is closed while somebody is signed in, and started again: the key lies in the keychain, this program reads it in silence, and
/// all the same nobody is in before he shows himself. Each time.
#[test]
fn a_double_click_on_the_program_lets_nobody_in() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-double-click"));
    let id = create(&mut mac.start(&home));
    for (does, words) in [(AtDialog::Closes, "azworkspace-login-closed"), (AtDialog::IsAnother, "azworkspace-login-wrong-password")] {
        mac.at_dialog(does);
        let mut ws = mac.start(&home);
        assert!(ws.login.shown() && ws.actor_role().is_none(), "nobody is in");
        let before = mac.dialogs();
        press(&mut ws, login(LoginAct::LogIn));
        assert_eq!((step_words(&ws).as_str(), mac.dialogs()), (words, before + 1));
        is_open(&ws, words);
        assert!(!ws.services.gate.is_open());
    }
    mac.at_dialog(AtDialog::ShowsHimself);
    for n in 0..2 {
        let mut ws = mac.start(&home);
        let before = mac.dialogs();
        press(&mut ws, login(LoginAct::LogIn));
        assert_eq!((ws.login.signed_in_id(), mac.dialogs()), (Some(id.as_str()), before + 1), "start {n}");
    }
    assert_eq!(mac.questions(), 0, "one question, and not two");
}

/// He goes away while the dialog is open, and somebody else presses "Log in" again: no second dialog, and nobody is in.
#[test]
fn a_dialog_that_is_still_open_counts_for_its_own_press_only() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-still-open"));
    create(&mut mac.start(&home));
    mac.at_dialog(AtDialog::Leaves);
    let mut ws = mac.start(&home);
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).expect("the quiet read");
    let asking = arrives(&mut ws, quiet).expect("the work that waits for the dialog");
    assert!(matches!(ws.login.step, Step::Asking(_)) && has_id(&page(&ws).0, "workspace-login-asks"));
    press(&mut ws, login(LoginAct::Cancel));
    assert!(arrives(&mut ws, asking).is_none());
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!(step_words(&ws), "azworkspace-kept-check-open");
    is_open(&ws, "the older dialog is open");
    // it is answered at last: that yes signs nobody in, and the next press asks anew
    mac.at_dialog(AtDialog::ShowsHimself);
    while ws.services.secrets.system.as_ref().is_some_and(|system| system.is_open()) {
        std::thread::yield_now();
    }
    assert!(ws.login.shown());
    let before = mac.dialogs();
    press(&mut ws, login(LoginAct::LogIn));
    assert!(ws.login.signed_in() && mac.dialogs() == before + 1);
}

/// Where the program may bind an entry to the person it does so at the first sign-in, for every account: from then on the system itself asks
/// before it hands out the key, and no other program of this person reads it in silence either.
#[test]
fn a_signed_program_binds_the_key_to_the_person() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-bound"));
    let first = create(&mut mac.start(&home));
    let quiet = |entry: &str| azul_storage::keyring::KeyringStore::get(&mac.quiet(), entry);
    assert!(quiet(ACCOUNT_KEY_NAME).is_ok(), "a program without a signature cannot bind it");
    mac.is_signed();
    let mut ws = mac.start(&home);
    press(&mut ws, login(LoginAct::LogIn));
    assert!(ws.login.signed_in() && quiet(ACCOUNT_KEY_NAME).is_err(), "bound at the next sign-in");
    press(&mut ws, login(LoginAct::SignOut));
    let second = create(&mut ws);
    assert!(quiet(&own_entry(&second)).is_err(), "a new one from the beginning");
    press(&mut ws, login(LoginAct::SignOut));
    let (dialogs, questions) = (mac.dialogs(), mac.questions());
    press(&mut ws, login(LoginAct::Choose(first.clone())));
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!((ws.login.signed_in_id(), mac.dialogs(), mac.questions()), (Some(first.as_str()), dialogs, questions + 1), "the system asks, and nobody else");
    mac.person(Person::Closes);
    let mut ws = mac.start(&home);
    press(&mut ws, login(LoginAct::LogIn));
    assert!(ws.login.shown() && step_words(&ws) == "azworkspace-login-closed");
}

/// A computer that has no way to ask, no finger and no password: nobody comes in, and the page says what helps.
#[test]
fn a_computer_that_cannot_ask_signs_nobody_in() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-cannot-ask"));
    create(&mut mac.start(&home));
    mac.at_dialog(AtDialog::CannotBeAsked);
    for _ in 0..2 {
        let mut ws = mac.start(&home);
        press(&mut ws, login(LoginAct::LogIn));
        assert!(ws.login.shown() && step_words(&ws) == "azworkspace-kept-check-unavailable");
    }
}

/// "Cancel" in every moment of a login. What comes later signs nobody in, and the next press works.
#[test]
fn cancel_gives_the_page_back_at_every_moment() {
    let _english = crate::l10n::in_english();
    let (mac, home, mut ws, id) = asks("ways-cancel");

    // while the key is read quietly
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).expect("the quiet read");
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-cancel") && !has_id(&dom, "workspace-login-log-in"), "{said:?}");
    press(&mut ws, login(LoginAct::Cancel));
    is_open(&ws, "cancelled in the quiet read");
    assert_eq!(ws.login.step, Step::Cancelled);
    assert!(arrives(&mut ws, quiet).is_none(), "nothing follows");
    is_open(&ws, "the answer came late");
    assert_eq!(mac.questions(), 0, "the system was not made to ask");

    // while the question of the system is on the screen: it is left open, and answered with yes when nobody waits any more
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).expect("the quiet read");
    let asking = arrives(&mut ws, quiet).expect("the read that asks");
    assert!(matches!(ws.login.step, Step::Asking(_)) && ws.running == 1);
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-asks") && has_id(&dom, "workspace-login-cancel"), "{said:?}");
    let (turn, answer) = (ws.turn, crate::ws_jobs::run(asking, &Limits::default()));
    assert_eq!(mac.questions(), 1);
    press(&mut ws, login(LoginAct::Cancel));
    is_open(&ws, "cancelled while the system asks");
    assert!(crate::ws_jobs::answered(&mut ws, Some(turn), answer).jobs.is_empty());
    is_open(&ws, "answered after Cancel");
    assert!(next_start_asks(&mac, &home), "nobody is signed in at the next start either");

    // cancelled before the question came: it does not come any more
    mac.of_another_build(ACCOUNT_KEY_NAME);
    let mut ws = mac.start(&home);
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).unwrap();
    let asking = arrives(&mut ws, quiet).unwrap();
    press(&mut ws, login(LoginAct::Cancel));
    assert!(arrives(&mut ws, asking).is_none());
    assert_eq!(mac.questions(), 1, "no second one");

    // and the button works as before
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
}

/// The answer to a press that was given up does not sign in the one after it, and does not end its work.
#[test]
fn an_answer_belongs_to_its_own_press() {
    let (_mac, _home, mut ws, id) = asks("ways-own-press");
    let first = begin(&mut ws, login(LoginAct::LogIn)).unwrap();
    press(&mut ws, login(LoginAct::Cancel));
    let second = begin(&mut ws, login(LoginAct::LogIn)).unwrap();
    assert!(arrives(&mut ws, first).is_none());
    assert!(ws.login.is_busy() && ws.running == 1, "the second one still runs");
    let asking = arrives(&mut ws, second).expect("the read that asks");
    assert!(arrives(&mut ws, asking).is_none_or(|job| job.name() != "login"));
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
}

/// 20 seconds without an answer: a sentence, and "Try again". The question of before may still be open.
#[test]
fn a_question_nobody_answers_is_said_and_can_be_asked_again() {
    let _english = crate::l10n::in_english();
    let (_mac, _home, mut ws, id) = asks("ways-late");
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).unwrap();
    let asking = arrives(&mut ws, quiet).unwrap();
    assert!(!crate::ws_host_login::tick(&mut ws, Instant::now()) && !has_id(&page(&ws).0, "workspace-login-late"));
    let then = Instant::now() + LATE;
    assert!(crate::ws_host_login::tick(&mut ws, then), "the page is drawn anew");
    assert!(matches!(ws.login.step, Step::NoAnswer(_, Open::Question(_))), "{:?}", ws.login.step);
    assert!(!crate::ws_host_login::tick(&mut ws, then), "once");
    let (dom, said) = page(&ws);
    for id in ["workspace-login-late", "workspace-login-again", "workspace-login-cancel"] {
        assert!(has_id(&dom, id), "{id}: {said:?}");
    }
    // the first question is answered at last, with yes, after the second press: its answer does not count, and he is asked once more
    let (turn, answer) = (ws.turn, crate::ws_jobs::run(asking, &Limits::default()));
    let quiet = begin(&mut ws, login(LoginAct::Again)).expect("the same press once more");
    assert!(!has_id(&page(&ws).0, "workspace-login-late") && ws.running == 1);
    crate::ws_jobs::answered(&mut ws, Some(turn), answer);
    assert!(ws.login.is_busy() && ws.running == 1);
    let asking = arrives(&mut ws, quiet).expect("the read after the question");
    let _copies = arrives(&mut ws, asking);
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
}

/// The key of a new account: cancelled before it is made there is none, cancelled after it the account is listed and nobody is signed in.
#[test]
fn a_new_account_that_is_given_up_leaves_no_riddle() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-create-cancel"));
    let mut ws = mac.start(&home);
    let job = begin(&mut ws, login(LoginAct::Create)).unwrap();
    press(&mut ws, login(LoginAct::Cancel));
    assert!(arrives(&mut ws, job).is_none());
    is_open(&ws, "given up before the key was made");
    assert!(mac.peek(ACCOUNT_KEY_NAME).is_none() && ws.login.file.is_none());

    // the key is made, and its answer meets a page that does not wait for it
    let job = begin(&mut ws, login(LoginAct::Create)).unwrap();
    let answer = crate::ws_jobs::run(job, &Limits::default());
    press(&mut ws, login(LoginAct::Cancel));
    let turn = ws.turn;
    crate::ws_jobs::answered(&mut ws, Some(turn), answer);
    is_open(&ws, "given up after the key was made");
    assert!(ws.login.file.is_some() && next_start_asks(&mac, &home), "the account is there, and waits for its login");
    press(&mut ws, login(LoginAct::LogIn));
    assert!(ws.login.signed_in());
}

/// What went wrong stands under "Details" and in the file a person can send, and neither has a secret or the whole id.
#[test]
fn details_and_the_log_say_the_step_and_what_the_system_said() {
    let _english = crate::l10n::in_english();
    let (mac, home, mut ws, id) = asks("ways-details");
    mac.person(Person::Refuses);
    assert!(!has_id(&page(&ws).0, "workspace-login-details"), "only with an error");
    press(&mut ws, login(LoginAct::LogIn));
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-details") && !has_id(&dom, "workspace-login-letters"), "{said:?}");
    press(&mut ws, login(LoginAct::Details));
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-letters") && has_id(&dom, "workspace-login-details-copy"));
    assert!(said.iter().any(|text| text.contains("Denied")) && said.iter().any(|text| text.ends_with("sign-in.log")), "{said:?}");
    let log = std::fs::read_to_string(home.path().join(crate::ws_login_log::FILE)).unwrap();
    assert!(log.contains("log in") && log.contains("Denied") && log.contains(&format!("[{}]", &id[..4])), "{log}");
    let key = mac.peek(ACCOUNT_KEY_NAME).unwrap();
    assert!(!log.contains(&id) && !log.contains(&key), "{log}");
}

/// The person gives up, and answers the question of the system after it: what it brings is not kept for the next one who sits here.
#[test]
fn what_a_question_brings_after_cancel_is_not_kept() {
    let _english = crate::l10n::in_english();
    let (mac, _home, mut ws, id) = asks("ways-not-kept");
    mac.person(Person::AllowsOnce);
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).unwrap();
    let asking = arrives(&mut ws, quiet).unwrap();
    let (turn, answer) = (ws.turn, crate::ws_jobs::run(asking, &Limits::default()));
    press(&mut ws, login(LoginAct::Cancel));
    crate::ws_jobs::answered(&mut ws, Some(turn), answer);
    assert!(ws.login.shown() && !ws.services.gate.is_open());
    assert_eq!(mac.questions(), 1);
    press(&mut ws, login(LoginAct::LogIn));
    assert_eq!((ws.login.signed_in_id(), mac.questions()), (Some(id.as_str()), 2), "asked anew");
}

/// The window has gone to another account when the answer comes: nobody is signed in by it.
#[test]
fn an_answer_for_the_account_of_before_signs_nobody_in() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("ways-older-turn"));
    let mut ws = mac.start(&home);
    let anna = create(&mut ws);
    press(&mut ws, login(LoginAct::SignOut));
    let berta = create(&mut ws);
    press(&mut ws, login(LoginAct::SignOut));
    press(&mut ws, login(LoginAct::Choose(anna)));
    let quiet = begin(&mut ws, login(LoginAct::LogIn)).unwrap();
    let asking = arrives(&mut ws, quiet).expect("the read after the question");
    let (turn, answer) = (ws.turn, crate::ws_jobs::run(asking, &Limits::default()));
    press(&mut ws, login(LoginAct::Cancel));
    press(&mut ws, login(LoginAct::Choose(berta.clone())));
    assert_ne!(ws.turn, turn);
    assert!(crate::ws_jobs::answered(&mut ws, Some(turn), answer).jobs.is_empty());
    assert!(ws.login.shown() && ws.login.file.as_ref().map(|file| file.key_id()) == Some(berta.as_str()));
    assert!(next_start_asks(&mac, &home));
}

/// Two windows make the first account of a computer in the same moment: one of them does, and no key is written over another.
#[test]
fn two_first_accounts_at_once_are_one_account() {
    let (mac, home) = (Mac::new(), TempDir::new("ways-at-once"));
    let mut jobs = Vec::new();
    for _ in 0..2 {
        let Some(crate::ws_jobs::WsJob::Login(job)) = begin(&mut mac.start(&home), login(LoginAct::Create)) else { panic!("no job") };
        jobs.push(*job);
    }
    let answers: Vec<_> = jobs.into_iter().map(|job| std::thread::spawn(move || crate::ws_login::run(job, &Limits::default()))).collect();
    for answer in answers {
        let _done = answer.join().unwrap();
    }
    let mut ws = mac.start(&home);
    press(&mut ws, login(LoginAct::LogIn));
    assert!(ws.login.signed_in(), "the key is the one of the account that is listed: {}", step_words(&ws));
    assert_eq!(ws.login.accounts.all().count(), 1);
}
