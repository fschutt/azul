//! The accounts of a computer: named before the system asks, asked for once, given a name inside, and removed only by whoever can log in.

use azul_storage::testing::TempDir;
use azworkspace_core::{account::own_entry, accounts_here::folder_of};

use super::*;
use crate::{
    has_id,
    ws_e2e::press,
    ws_lock::{Locked, Why},
    ws_login::LATE,
    ws_mac_test::{arrives, begin as begins, page, texts, AtDialog, Mac, Person},
};

/// Anna in the home folder and Berta beside her, both signed out. Berta was here last.
struct Two {
    mac: Mac,
    home: TempDir,
    anna: String,
    berta: String,
    ws: Ws,
}

fn login(ws: &mut Ws, act: LoginAct) {
    press(ws, Act::Login(act));
}

fn two(name: &str) -> Two {
    let (mac, home) = (Mac::new(), TempDir::new(name));
    let mut ws = mac.start(&home);
    let mut ids = Vec::new();
    for name in ["Anna", "Berta"] {
        login(&mut ws, LoginAct::Create);
        ws.workspace.add_domain(&format!("{}.example", name.to_lowercase()), &Limits::default()).unwrap();
        azworkspace_core::admin_model::save(&ws.dir, &ws.workspace, &Limits::default()).unwrap();
        login(&mut ws, LoginAct::Naming);
        ws.drafts.account_name = name.to_string();
        login(&mut ws, LoginAct::SaveName);
        ids.push(ws.login.signed_in_id().expect("signed in").to_string());
        login(&mut ws, LoginAct::SignOut);
    }
    let berta = ids.pop().unwrap();
    Two { mac, home, anna: ids.pop().unwrap(), berta, ws }
}

impl Two {
    /// Every key and every file of Berta is there.
    fn has_berta(&self) -> bool {
        let is_listed = AccountsHere::load(self.home.path()).get(&self.berta).is_some();
        let has_key = self.mac.peek(&own_entry(&self.berta)).is_some();
        let has_files = folder_of(self.home.path(), &self.berta).join("workspace.json").exists();
        assert!(is_listed == has_key && has_key == has_files, "all or nothing: listed {is_listed}, key {has_key}, files {has_files}");
        is_listed
    }

    /// The key of Berta is gone and she has no recovery code. Her line and her files are there.
    fn has_berta_without_key(&self) -> bool {
        AccountsHere::load(self.home.path()).get(&self.berta).is_some() && folder_of(self.home.path(), &self.berta).join("workspace.json").exists()
    }

    fn has_anna(&self) -> bool {
        AccountsHere::load(self.home.path()).get(&self.anna).is_some() && self.mac.peek(ACCOUNT_KEY_NAME).is_some() && self.home.path().join("workspace.json").exists()
    }
}

fn stage(ws: &Ws) -> Stage {
    ws.accounts_ui.removal.as_ref().expect("a removal").stage.clone()
}

fn refusal(ws: &Ws) -> String {
    match stage(ws) {
        Stage::Refused(stays) => stays.words().key,
        stage => format!("{stage:?}"),
    }
}

#[test]
fn the_page_names_the_account_before_anything_is_asked() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("accounts-named"));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    let id = ws.login.signed_in_id().unwrap().to_string();
    login(&mut ws, LoginAct::SignOut);
    mac.of_another_build(ACCOUNT_KEY_NAME);
    let ws = mac.start(&home);
    let (dom, said) = page(&ws);
    assert!(said.contains(&format!("Account {}", &id[..4])), "{said:?}");
    assert!(said.contains(&"Log in".to_string()) && said.contains(&"Create new account".to_string()), "{said:?}");
    assert!(said.iter().any(|text| text.contains("Last used today")), "{said:?}");
    assert!(!said.iter().any(|text| text.contains(&account::short_id(&id))), "the letters of the key only under Details: {said:?}");
    assert!(!has_id(&dom, "workspace-login-name-it") && !has_id(&dom, "workspace-login-accounts") && !has_id(&dom, "workspace-login-cancel"), "{said:?}");
    assert_eq!(mac.questions(), 0);
}

#[test]
fn a_name_is_given_in_the_settings_and_stands_on_the_page() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("accounts-alias"));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Naming);
    assert!(!ws.accounts_ui.naming, "not on the page that signs in");
    login(&mut ws, LoginAct::Create);
    let id = ws.login.signed_in_id().unwrap().to_string();
    login(&mut ws, LoginAct::Naming);
    let app = RefAny::new(());
    assert!(setting(&ws, &app).iter().any(|dom| has_id(dom, "workspace-login-name-field")));
    ws.drafts.account_name = "Anna's work".to_string();
    login(&mut ws, LoginAct::SaveName);
    login(&mut ws, LoginAct::SignOut);
    let said = page(&ws).1;
    assert!(said.contains(&"Anna's work".to_string()), "{said:?}");
    assert!(said.iter().any(|text| text.starts_with(&format!("Account {} \u{b7}", &id[..4]))), "the letters are small: {said:?}");
    // it is kept on this computer, and not in what the workspace saves and sends
    assert_eq!(mac.start(&home).login.accounts.get(&id).and_then(|known| known.name.clone()).as_deref(), Some("Anna's work"));
    let elsewhere = std::fs::read_dir(home.path()).unwrap().flatten().filter(|file| file.file_name() != azworkspace_core::accounts_here::FILE);
    for file in elsewhere.filter(|file| file.path().is_file()) {
        assert!(!String::from_utf8_lossy(&std::fs::read(file.path()).unwrap()).contains("Anna's work"), "{}", file.path().display());
    }
}

#[test]
fn the_window_says_what_comes_and_the_system_asks_once() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-once");
    two.mac.of_another_build(&own_entry(&two.berta));
    let quiet = begins(&mut two.ws, Act::Login(LoginAct::LogIn)).expect("a job");
    let asking = arrives(&mut two.ws, quiet).expect("the read that asks");
    assert_eq!(two.mac.questions(), 0, "first quietly");
    assert!(matches!(two.ws.login.step, Step::Asking(_)));
    let (dom, said) = page(&two.ws);
    assert!(has_id(&dom, "workspace-login-asks"), "the line is there before the question: {said:?}");
    let _copies = arrives(&mut two.ws, asking);
    assert_eq!(two.ws.login.signed_in_id(), Some(two.berta.as_str()));
    assert_eq!(two.mac.questions(), 1, "exactly one entry, once");
}

#[test]
fn the_list_has_the_accounts_and_the_one_that_was_used_last_first() {
    let _english = crate::l10n::in_english();
    let two = two("accounts-list");
    let (dom, _) = page(&two.ws);
    for id in ["workspace-login-accounts", "workspace-login-log-in", "workspace-login-create", "workspace-login-forget"] {
        assert!(has_id(&dom, id), "{id}");
    }
    let ids: Vec<String> = two.ws.login.accounts.all().map(|known| known.id().to_string()).collect();
    assert_eq!(ids, [two.berta.clone(), two.anna.clone()]);
}

/// Each account goes from the page that signs in, the last one too, and then the page is the one of a new computer. Before the click it says what
/// goes and what stays, and the click starts one piece of work, the one on this computer.
#[test]
fn the_last_account_can_be_removed_on_the_page_that_signs_in() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-all");
    let stays = [(two.berta.clone(), "The servers, the drives and the other accounts stay as they are."), (two.anna.clone(), "The servers and the drives stay as they are.")];
    for (id, stays) in stays {
        assert!(has_id(&page(&two.ws).0, "workspace-login-forget"), "{id}");
        login(&mut two.ws, LoginAct::Forget(id));
        assert!(matches!(stage(&two.ws), Stage::Sure(_)));
        let (dom, said) = page(&two.ws);
        assert!(has_id(&dom, "workspace-forget-what") && has_id(&dom, "workspace-forget-stays-here") && said.iter().any(|text| text == stays), "{said:?}");
        let effects = crate::ws_actions::reduce(&mut two.ws, Act::Login(LoginAct::ForgetNow));
        let mut jobs: Vec<WsJob> = effects.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
        assert!(matches!(jobs.as_slice(), [WsJob::Account(_)]), "no work on a server: {}", jobs.len());
        assert!(arrives(&mut two.ws, jobs.remove(0)).is_none());
    }
    let (dom, said) = page(&two.ws);
    assert!(two.ws.login.file.is_none() && AccountsHere::load(two.home.path()).all().next().is_none());
    assert!(has_id(&dom, "workspace-login-create") && !has_id(&dom, "workspace-login-forget") && !has_id(&dom, "workspace-login-account"), "{said:?}");
}

/// The window is English, the system German: what is ours in the dialog of the system is German, and the window stays English.
#[test]
fn what_the_dialog_of_the_system_says_is_in_the_language_of_the_system() {
    let _english = crate::l10n::in_english();
    let two = two("accounts-language");
    let accounts = &two.ws.login.accounts;
    let (named, bare) = (reason_to_remove(accounts, &two.berta), reason_to_remove(accounts, "2f55aa"));
    {
        let _system = azul_appkit::l10n::for_system_dialog("de-DE");
        assert_eq!(say(&named), "Berta von diesem Computer zu entfernen");
        assert_eq!(say(&bare), "Konto 2f55 von diesem Computer zu entfernen");
        assert_eq!(say(&reason_to_log_in(accounts, Some("2f55aa"))), "Sie mit Konto 2f55 anzumelden");
    }
    assert_eq!(say(&bare), "remove account 2f55 from this computer");
}

/// The whole way: the login, the one question with the name, then the account is gone, and nothing of anybody else.
#[test]
fn an_account_goes_after_its_login_and_takes_nothing_of_the_others() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-forget");
    two.mac.of(azproxy::keychain::OWNER_SERVICE).put(azproxy::keychain::OWNER_ITEM, "the key of the pages");
    let berta = two.berta.clone();
    login(&mut two.ws, LoginAct::Forget(berta));
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::None));
    assert!(two.has_berta(), "a question is no answer");
    let (dom, said) = page(&two.ws);
    assert!(has_id(&dom, "workspace-forget-yes") && has_id(&dom, "workspace-forget-code-first") && has_id(&dom, "workspace-login-cancel"), "{said:?}");
    assert!(said.contains(&"This removes Berta from this computer: its key and its files here.".to_string()), "{said:?}");
    assert!(said.contains(&"There is no recovery code. Without one nobody can bring this account back.".to_string()), "{said:?}");
    assert!(!has_id(&dom, "workspace-login-log-in"), "one thing at a time: {said:?}");
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(!two.has_berta() && two.has_anna());
    assert!(!folder_of(two.home.path(), &two.berta).exists());
    assert!(two.mac.of(azproxy::keychain::OWNER_SERVICE).peek(azproxy::keychain::OWNER_ITEM).is_some());
    let (dom, said) = page(&two.ws);
    assert!(has_id(&dom, "workspace-login-said") && said.contains(&"Anna".to_string()), "the page shows who is left: {said:?}");
    login(&mut two.ws, LoginAct::LogIn);
    assert_eq!(two.ws.login.signed_in_id(), Some(two.anna.as_str()));
}

/// The page and the password of a site that is made now are shown in this workspace only.
#[test]
fn another_account_waits_until_a_site_is_made() {
    let mut two = two("accounts-site");
    let (anna, berta) = (two.anna.clone(), two.berta.clone());
    assert_eq!(two.ws.login.file.as_ref().map(AccountFile::key_id), Some(berta.as_str()));
    two.ws.newsite_ui.making = true;
    login(&mut two.ws, LoginAct::Choose(anna.clone()));
    assert_eq!(two.ws.login.file.as_ref().map(AccountFile::key_id), Some(berta.as_str()));
    assert_eq!(two.ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-newsite-wait"));
    for id in [&berta, &anna] {
        login(&mut two.ws, LoginAct::Forget(id.clone()));
        assert!(two.ws.accounts_ui.removal.is_none(), "none is removed in the middle");
    }
    login(&mut two.ws, LoginAct::Choose(berta.clone()));
    assert_eq!(two.ws.login.file.as_ref().map(AccountFile::key_id), Some(berta.as_str()));
    two.ws.newsite_ui.making = false;
    login(&mut two.ws, LoginAct::Choose(anna.clone()));
    assert_eq!(two.ws.login.file.as_ref().map(AccountFile::key_id), Some(anna.as_str()));
}

/// Anna is signed in and her key was read in this run: for the removal the system is asked again. Refused, nothing goes.
#[test]
fn a_removal_wants_the_login_anew_and_a_refusal_changes_nothing() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-anew");
    let (anna, berta) = (two.anna.clone(), two.berta.clone());
    login(&mut two.ws, LoginAct::Choose(anna.clone()));
    login(&mut two.ws, LoginAct::LogIn);
    assert_eq!(two.ws.login.signed_in_id(), Some(anna.as_str()));
    two.mac.of_another_build(ACCOUNT_KEY_NAME);
    for (person, said_so) in [(Person::Refuses, "azworkspace-login-not-read"), (Person::Closes, "azworkspace-login-closed"), (Person::Mistypes, "azworkspace-login-wrong-password")] {
        let before = two.mac.questions();
        two.mac.person(person);
        login(&mut two.ws, LoginAct::Forget(anna.clone()));
        assert_eq!((refusal(&two.ws).as_str(), two.mac.questions()), (said_so, before + 1));
        let (title, dom) = sheet(&two.ws, &RefAny::new(()));
        let said = texts(std::slice::from_ref(&dom));
        assert!(title == "azworkspace-forget-title" && has_id(&dom, "workspace-forget-needs-login") && has_id(&dom, "workspace-login-again") && !has_id(&dom, "workspace-forget-yes"), "{said:?}");
        login(&mut two.ws, LoginAct::ForgetNow);
        assert!(two.has_anna() && two.has_berta(), "the question was never there: yes is no answer to it");
        login(&mut two.ws, LoginAct::Cancel);
        assert!(two.ws.accounts_ui.removal.is_none() && two.ws.sheet == Sheet::None && two.ws.login.signed_in(), "back in the settings");
    }
    // she allows it, and is signed out before her files go
    two.mac.person(Person::Allows);
    login(&mut two.ws, LoginAct::Forget(anna.clone()));
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::None));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.ws.login.shown() && !two.ws.services.gate.is_open() && !two.has_anna() && two.has_berta());
    assert_eq!(two.ws.login.file.as_ref().map(AccountFile::key_id), Some(berta.as_str()));
    assert!(!two.home.path().join(account::ACCOUNT_FILE).exists());
}

/// Berta shows on the page that signs in that her account is hers, so that it goes from this computer. That is no sign-in: the window and its
/// timers get nothing from the keychain, and whoever sits down before the click finds it closed.
#[test]
fn a_removal_opens_the_keychain_for_itself_alone() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-remove-gate");
    let berta = two.berta.clone();
    let is_shut = |ws: &Ws| {
        assert!(ws.login.shown() && !ws.services.gate.is_open());
        for keyring in [&ws.services.keyring, &ws.services.timer_keyring] {
            assert_eq!(keyring.get(ACCOUNT_KEY_NAME), Err(KeyringError::Deferred));
        }
    };
    login(&mut two.ws, LoginAct::Forget(berta));
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::None));
    is_shut(&two.ws);
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(!two.has_berta() && two.has_anna());
    is_shut(&two.ws);
}

/// Berta's line is chosen, and under her entry lies the key of somebody else, or something that is no key: nobody showed that the account is his,
/// and nobody is asked for less.
#[test]
fn who_cannot_log_in_removes_nothing() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-others");
    let (berta, entry) = (two.berta.clone(), own_entry(&two.berta));
    let hers = two.mac.peek(&entry).unwrap();
    two.mac.put(&entry, &two.mac.peek(ACCOUNT_KEY_NAME).unwrap());
    login(&mut two.ws, LoginAct::Forget(berta.clone()));
    assert_eq!(refusal(&two.ws), "azworkspace-login-other-key");
    two.mac.put(&entry, "no key");
    let before = two.mac.dialogs();
    login(&mut two.ws, LoginAct::Again);
    assert_eq!((refusal(&two.ws).as_str(), two.mac.dialogs()), ("azworkspace-login-key-bad", before));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.has_berta_without_key());
    let (dom, said) = page(&two.ws);
    assert!(!has_id(&dom, "workspace-forget-code"), "there is no code: {said:?}");
    two.mac.put(&entry, &hers);
    login(&mut two.ws, LoginAct::Cancel);
    assert!(two.has_berta() && two.ws.login.shown() && has_id(&page(&two.ws).0, "workspace-login-create"));
}

/// Berta's key is gone and she has no recovery code: nobody can log in to show that the account is his. Whoever sits at the computer and does not
/// say who he is removes nothing, and neither does a computer that cannot ask.
#[test]
fn without_a_yes_to_the_computer_an_account_without_a_login_stays() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-no-login");
    let berta = two.berta.clone();
    two.mac.drop_entry(&own_entry(&berta));
    let answers = [
        (AtDialog::Closes, "azworkspace-forget-not-confirmed"),
        (AtDialog::IsAnother, "azworkspace-login-wrong-password"),
        (AtDialog::CannotBeAsked, "azworkspace-kept-check-unavailable"),
        (AtDialog::IsBroken, "azworkspace-login-not-asked"),
    ];
    for (does, words) in answers {
        let before = two.mac.dialogs();
        two.mac.at_dialog(does);
        login(&mut two.ws, LoginAct::Forget(berta.clone()));
        assert_eq!((refusal(&two.ws).as_str(), two.mac.dialogs()), (words, before + 1), "{does:?}");
        let (dom, said) = page(&two.ws);
        assert!(has_id(&dom, "workspace-forget-needs-person") && has_id(&dom, "workspace-login-again") && !has_id(&dom, "workspace-forget-yes"), "{does:?}: {said:?}");
        login(&mut two.ws, LoginAct::ForgetNow);
        assert!(two.has_berta_without_key() && two.has_anna(), "{does:?}: the question was never there, so yes is no answer to it");
        login(&mut two.ws, LoginAct::Cancel);
    }

    // the dialog is open, and he goes away: a press meanwhile is no answer, and a yes after "Cancel" comes too late
    two.mac.at_dialog(AtDialog::Leaves);
    let look = begins(&mut two.ws, Act::Login(LoginAct::Forget(berta.clone()))).expect("the look for the key");
    let asking = arrives(&mut two.ws, look).expect("the work that waits for the answer");
    assert_eq!(stage(&two.ws), Stage::Runs(During::Asking));
    assert!(begins(&mut two.ws, Act::Login(LoginAct::ForgetNow)).is_none());
    login(&mut two.ws, LoginAct::Cancel);
    two.mac.at_dialog(AtDialog::ShowsHimself);
    assert!(arrives(&mut two.ws, asking).is_none() && two.ws.accounts_ui.removal.is_none());
    assert!(two.has_berta_without_key());

    // a window that has no dialogs asks nobody
    two.ws.services.secrets.system = None;
    login(&mut two.ws, LoginAct::Forget(berta.clone()));
    assert_eq!(refusal(&two.ws), "azworkspace-login-not-asked");
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.has_berta_without_key());
}

/// The computer confirmed the person. The page says what is lost before the click, no work goes to a server, and after the last account comes the
/// page of a first start.
#[test]
fn an_account_without_a_login_goes_after_a_yes_to_the_computer() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-no-login-goes");
    two.mac.of(azproxy::keychain::OWNER_SERVICE).put(azproxy::keychain::OWNER_ITEM, "the key of the pages");
    two.mac.drop_entry(&own_entry(&two.berta));
    two.mac.drop_entry(ACCOUNT_KEY_NAME);
    let stays = [(two.berta.clone(), "The servers, the drives and the other accounts stay as they are."), (two.anna.clone(), "The servers and the drives stay as they are.")];
    for (id, stays) in stays {
        let before = two.mac.dialogs();
        login(&mut two.ws, LoginAct::Forget(id));
        assert_eq!((stage(&two.ws), two.mac.dialogs()), (Stage::SureWithoutKey, before + 1));
        let (dom, said) = page(&two.ws);
        let is_said = |id: &str, part: &str| has_id(&dom, id) && said.iter().any(|text| text.contains(part));
        assert!(is_said("workspace-forget-lost", "it is lost for good") && is_said("workspace-forget-lost-files", "are deleted for good") && is_said("workspace-forget-stays", stays), "{said:?}");
        assert!(!has_id(&dom, "workspace-forget-code-first"), "nobody can log in to make one: {said:?}");
        let effects = crate::ws_actions::reduce(&mut two.ws, Act::Login(LoginAct::ForgetNow));
        let mut jobs: Vec<WsJob> = effects.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
        assert!(matches!(jobs.as_slice(), [WsJob::Account(_)]), "no work on a server: {}", jobs.len());
        assert!(arrives(&mut two.ws, jobs.remove(0)).is_none());
    }
    assert!(AccountsHere::load(two.home.path()).all().next().is_none() && !folder_of(two.home.path(), &two.berta).exists() && !two.home.path().join("workspace.json").exists());
    assert!(two.mac.of(azproxy::keychain::OWNER_SERVICE).peek(azproxy::keychain::OWNER_ITEM).is_some());
    let (dom, said) = page(&two.ws);
    assert!(has_id(&dom, "workspace-login-create") && !has_id(&dom, "workspace-login-forget") && !has_id(&dom, "workspace-login-account"), "{said:?}");
}

/// The yes to the computer was good for an account that nobody can log in to. Between it and the click something turns up that a login could use, or
/// that nobody can read: the account stays, and so does what turned up.
#[test]
fn a_login_that_turns_up_before_the_click_keeps_the_account() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-login-again");
    let (berta, entry) = (two.berta.clone(), own_entry(&two.berta));
    let hers = two.mac.peek(&entry).unwrap();
    let code_file = folder_of(two.home.path(), &berta).join(azworkspace_core::recovery::FILE);
    let confirmed = |two: &mut Two| {
        login(&mut two.ws, LoginAct::Cancel);
        two.mac.drop_entry(&entry);
        login(&mut two.ws, LoginAct::Forget(berta.clone()));
        assert_eq!(stage(&two.ws), Stage::SureWithoutKey);
    };

    // her own key, brought back by another window, and one that is not hers
    for key in [hers.clone(), two.mac.peek(ACCOUNT_KEY_NAME).unwrap()] {
        confirmed(&mut two);
        two.mac.put(&entry, &key);
        login(&mut two.ws, LoginAct::ForgetNow);
        assert_eq!(stage(&two.ws), Stage::Refused(Stays::HasLogin(LoginLeft::Key)));
        assert!(two.has_berta() && two.mac.peek(&entry) == Some(key));
    }

    // the keychain does not answer
    confirmed(&mut two);
    two.mac.breaks_down();
    assert!(two.mac.delete("an entry of nobody").is_err());
    login(&mut two.ws, LoginAct::ForgetNow);
    assert_eq!((stage(&two.ws), refusal(&two.ws).as_str()), (Stage::Refused(Stays::HasLogin(LoginLeft::NotKnown)), "azworkspace-login-not-read"));
    two.mac.is_up();
    assert!(two.has_berta_without_key());

    // a file for the recovery code that nobody can read may be the only way back, also before the question
    confirmed(&mut two);
    std::fs::write(&code_file, "half of a file").unwrap();
    login(&mut two.ws, LoginAct::ForgetNow);
    assert_eq!(stage(&two.ws), Stage::Refused(Stays::HasLogin(LoginLeft::NotKnown)));
    let before = two.mac.dialogs();
    login(&mut two.ws, LoginAct::Again);
    assert_eq!((refusal(&two.ws).as_str(), two.mac.dialogs()), ("azworkspace-login-key-gone", before));
    assert!(two.has_berta_without_key() && code_file.exists());

    // the key is back: it is the login, and the account goes with it as every other one
    std::fs::remove_file(&code_file).unwrap();
    two.mac.put(&entry, &hers);
    login(&mut two.ws, LoginAct::Again);
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::None));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(!two.has_berta() && two.has_anna());
}

/// Cancel while the system asks, and before the work of the removal began.
#[test]
fn a_removal_can_be_given_up_at_every_moment() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-given-up");
    let berta = two.berta.clone();
    two.mac.of_another_build(&own_entry(&berta));
    let quiet = begins(&mut two.ws, Act::Login(LoginAct::Forget(berta.clone()))).unwrap();
    let asking = arrives(&mut two.ws, quiet).expect("the read that asks passes the page that signs in");
    assert_eq!(stage(&two.ws), Stage::Runs(During::Asking));
    assert!(has_id(&page(&two.ws).0, "workspace-login-asks"));
    assert!(crate::ws_host_login::tick(&mut two.ws, Instant::now() + LATE));
    let (dom, said) = page(&two.ws);
    assert!(has_id(&dom, "workspace-login-late") && has_id(&dom, "workspace-login-again") && has_id(&dom, "workspace-login-cancel"), "{said:?}");
    let answer = crate::ws_jobs::run(asking, &Limits::default());
    login(&mut two.ws, LoginAct::Cancel);
    let turn = two.ws.turn;
    crate::ws_jobs::answered(&mut two.ws, Some(turn), answer);
    assert!(two.ws.accounts_ui.removal.is_none() && two.ws.running == 0 && has_id(&page(&two.ws).0, "workspace-login-log-in"));

    login(&mut two.ws, LoginAct::Forget(berta.clone()));
    let going = begins(&mut two.ws, Act::Login(LoginAct::ForgetNow)).unwrap();
    assert_eq!(stage(&two.ws), Stage::Runs(During::Going));
    login(&mut two.ws, LoginAct::Cancel);
    assert!(arrives(&mut two.ws, going).is_none());
    assert!(two.has_berta() && two.has_anna() && two.ws.running == 0);

    // too late: it went, and the page says so
    login(&mut two.ws, LoginAct::Forget(berta));
    let going = begins(&mut two.ws, Act::Login(LoginAct::ForgetNow)).unwrap();
    let answer = crate::ws_jobs::run(going, &Limits::default());
    login(&mut two.ws, LoginAct::Cancel);
    let turn = two.ws.turn;
    crate::ws_jobs::answered(&mut two.ws, Some(turn), answer);
    assert!(!two.has_berta() && two.ws.running == 0);
    assert_eq!(two.ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-forget-done"));
    assert_eq!(two.ws.login.file.as_ref().map(AccountFile::key_id), Some(two.anna.as_str()));
}

/// The system says that the key went, and it is there; the program ends in the middle; it goes on at the next start.
#[test]
fn a_removal_that_is_cut_off_leaves_the_account_whole_or_goes_on() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-cut-off");
    let berta = two.berta.clone();
    two.mac.holds_on(true);
    login(&mut two.ws, LoginAct::Forget(berta.clone()));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert_eq!(refusal(&two.ws), "azworkspace-forget-failed");
    assert!(two.has_berta(), "nothing was changed");
    two.mac.holds_on(false);

    // another window is at a removal still: this one does nothing
    let turn = account_remove::turn(two.home.path(), Duration::ZERO).unwrap();
    login(&mut two.ws, LoginAct::Cancel);
    login(&mut two.ws, LoginAct::Forget(berta.clone()));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert_eq!(stage(&two.ws), Stage::Refused(Stays::NotItsTurn(LockFailure::Busy)));
    assert!(two.has_berta());
    drop(turn);

    // the power went after the mark, before the key and the files
    let mut accounts = AccountsHere::load(two.home.path());
    accounts.removes(&berta);
    accounts.save(two.home.path(), &Limits::default()).unwrap();
    let mut ws = two.mac.start(&two.home);
    assert!(!folder_of(two.home.path(), &berta).exists(), "the files go at the start");
    assert_eq!((two.mac.questions(), two.mac.peek(&own_entry(&berta)).is_some()), (0, true), "the keychain waits for a press");
    let said = page(&ws).1;
    assert!(said.contains(&"Anna".to_string()) && !said.iter().any(|text| text.contains("Berta")), "{said:?}");
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(ws.login.signed_in_id(), Some(two.anna.as_str()));
    assert!(two.mac.peek(&own_entry(&berta)).is_none() && AccountsHere::load(two.home.path()).going().next().is_none());
    assert!(two.has_anna());
}

/// "Create recovery code first": the account logs in, and the sheet with a new code opens.
#[test]
fn a_recovery_code_can_be_made_before_an_account_goes() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-code-first");
    let anna = two.anna.clone();
    login(&mut two.ws, LoginAct::Choose(anna.clone()));
    login(&mut two.ws, LoginAct::Forget(anna.clone()));
    login(&mut two.ws, LoginAct::ForgetCodeFirst);
    assert_eq!((two.ws.login.signed_in_id(), &two.ws.sheet), (Some(anna.as_str()), &Sheet::Recovery));
    let code = two.ws.recovery.code.as_ref().expect("a code").to_string();
    two.ws.drafts.recovery_code = code.clone();
    press(&mut two.ws, Act::Recovery(RecoveryAct::Save));
    press(&mut two.ws, Act::CloseSheet);

    // now the question says that the code brings it back. The key itself is lost: the code is the login
    two.mac.drop_entry(ACCOUNT_KEY_NAME);
    let before = two.mac.dialogs();
    login(&mut two.ws, LoginAct::Forget(anna.clone()));
    assert_eq!((refusal(&two.ws).as_str(), two.mac.dialogs()), ("azworkspace-login-key-gone", before), "the finger is no way round the code");
    login(&mut two.ws, LoginAct::ForgetWithCode);
    assert_eq!(stage(&two.ws), Stage::Code);
    two.ws.drafts.recovery_code = "0000".to_string();
    login(&mut two.ws, LoginAct::Recover);
    assert_eq!(refusal(&two.ws), "azworkspace-recovery-no-code");
    login(&mut two.ws, LoginAct::ForgetWithCode);
    two.ws.drafts.recovery_code = code.clone();
    login(&mut two.ws, LoginAct::Recover);
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::Works));
    let said = texts(&[sheet(&two.ws, &RefAny::new(())).1]);
    assert!(said.contains(&"You can restore the account with your recovery code. Keep the code.".to_string()), "{said:?}");
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.ws.login.accounts.get(&anna).is_none() && two.has_berta());

    // and it does
    login(&mut two.ws, LoginAct::AskCode);
    two.ws.drafts.recovery_code = code;
    login(&mut two.ws, LoginAct::Recover);
    assert_eq!(two.ws.login.signed_in_id(), Some(anna.as_str()));
}

/// Somebody found Anna's recovery code on a note, and sits at the locked window. The code says whose account it is, and not who they are: the
/// computer asks, and nothing goes. Where it cannot ask, the code is the login.
#[test]
fn a_found_recovery_code_removes_no_account() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-found-code");
    let anna = two.anna.clone();
    login(&mut two.ws, LoginAct::Choose(anna.clone()));
    login(&mut two.ws, LoginAct::Forget(anna.clone()));
    login(&mut two.ws, LoginAct::ForgetCodeFirst);
    let code = two.ws.recovery.code.as_ref().expect("a code").to_string();
    two.ws.drafts.recovery_code = code.clone();
    press(&mut two.ws, Act::Recovery(RecoveryAct::Save));
    press(&mut two.ws, Act::CloseSheet);
    assert!(two.ws.person_left(Why::Away) == Locked::Now);
    let by_code = |two: &mut Two| {
        login(&mut two.ws, LoginAct::Forget(anna.clone()));
        login(&mut two.ws, LoginAct::ForgetWithCode);
        two.ws.drafts.recovery_code = code.clone();
        login(&mut two.ws, LoginAct::Recover);
    };
    for (does, words) in [(AtDialog::Closes, "azworkspace-login-closed"), (AtDialog::IsAnother, "azworkspace-login-wrong-password")] {
        two.mac.at_dialog(does);
        by_code(&mut two);
        assert_eq!(refusal(&two.ws), words, "{does:?}");
        login(&mut two.ws, LoginAct::ForgetNow);
        assert!(two.has_anna() && two.has_berta(), "{does:?}");
        login(&mut two.ws, LoginAct::Cancel);
    }
    two.mac.at_dialog(AtDialog::CannotBeAsked);
    by_code(&mut two);
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::Works));
}

/// The only account goes: the page is the one of a first start.
#[test]
fn after_the_last_account_the_page_is_a_first_start() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("accounts-last"));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    let id = ws.login.signed_in_id().unwrap().to_string();
    std::fs::write(home.path().join("azlin.json"), "{}").unwrap();
    login(&mut ws, LoginAct::Forget(id));
    login(&mut ws, LoginAct::ForgetNow);
    assert!(ws.login.shown() && ws.login.file.is_none() && ws.login.accounts.all().next().is_none());
    assert!(mac.peek(ACCOUNT_KEY_NAME).is_none() && home.path().join("azlin.json").exists(), "the settings of the programs stay");
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-create") && !has_id(&dom, "workspace-login-account") && !has_id(&dom, "workspace-login-code"), "{said:?}");
    // the logins of the servers are still in the keychain: the next account is not made without a question
    let before = mac.dialogs();
    login(&mut ws, LoginAct::Create);
    assert!(ws.login.signed_in() && ws.dir == home.path());
    assert_eq!(mac.dialogs(), before + 1);
}

/// Ben deletes the folder `~/.azlin`, and from the keychain the note that somebody was here and the keys of the accounts: the system asks nobody before
/// an entry is deleted. The key that controls the servers is still there, and he wants to use it: so the computer asks who sits there.
#[test]
fn whoever_deletes_the_notes_too_is_asked_as_long_as_there_is_a_key_to_get() {
    let mut two = two("accounts-notes-gone");
    login(&mut two.ws, LoginAct::SignOut);
    let pages = two.mac.of(azproxy::keychain::OWNER_SERVICE);
    pages.put(azproxy::keychain::CONTROL_ITEM, "controls the servers");
    for entry in [SOMEBODY.to_string(), ACCOUNT_KEY_NAME.to_string(), own_entry(&two.anna), own_entry(&two.berta)] {
        two.mac.drop_entry(&entry);
    }
    let empty = TempDir::new("accounts-notes-gone-2");
    let mut ws = two.mac.start(&empty);
    two.mac.at_dialog(AtDialog::IsAnother);
    login(&mut ws, LoginAct::Create);
    assert!(ws.login.shown() && ws.login.refusal().is_some(), "{:?}", ws.login.step);
    assert_eq!(ws.services.owner_keyring.get(azproxy::keychain::CONTROL_ITEM), Err(KeyringError::Deferred));
    assert!(two.mac.peek(ACCOUNT_KEY_NAME).is_none(), "no account was made");

    // without that key there is nothing left to get, and the first account of a computer is made without a question
    pages.drop_entry(azproxy::keychain::CONTROL_ITEM);
    let before = two.mac.dialogs();
    login(&mut ws, LoginAct::Create);
    assert!(ws.login.signed_in() && two.mac.dialogs() == before);
}

/// Anna took her account off the computer and Berta signed out, and the computer is not locked. Ben deletes the folder `~/.azlin`, so that the program
/// finds no account, and presses "Create new account". The login of Berta's server is still in the keychain. The computer asks who sits there, and
/// Ben has neither her finger nor her password: no account is made, and the keychain stays closed.
#[test]
fn whoever_deletes_the_files_is_asked_who_they_are() {
    const LOGIN_OF_WEB: &str = "azlin-workspace-ssh-web-1";
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-files-gone");
    two.mac.put(LOGIN_OF_WEB, "login of web");
    login(&mut two.ws, LoginAct::Forget(two.anna.clone()));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.has_berta() && two.mac.peek(ACCOUNT_KEY_NAME).is_none());

    let empty = TempDir::new("accounts-files-gone-2");
    let mut ws = two.mac.start(&empty);
    for does in [AtDialog::IsAnother, AtDialog::Closes, AtDialog::CannotBeAsked] {
        two.mac.at_dialog(does);
        login(&mut ws, LoginAct::Create);
        assert!(ws.login.shown() && ws.login.refusal().is_some(), "{does:?}: {:?}", ws.login.step);
        assert_eq!(ws.services.keyring.get(LOGIN_OF_WEB), Err(KeyringError::Deferred), "{does:?}");
        assert!(AccountsHere::load(empty.path()).all().next().is_none() && two.mac.peek(ACCOUNT_KEY_NAME).is_none(), "{does:?}: none was made");
    }

    // Berta can: it is her finger
    two.mac.at_dialog(AtDialog::ShowsHimself);
    login(&mut ws, LoginAct::Create);
    assert!(ws.login.signed_in());
}

/// The system reports an error, and the key is gone all the same: the account goes, and nobody is told that nothing was changed.
#[test]
fn a_key_that_went_with_an_error_is_gone() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-error");
    two.mac.complains(true);
    login(&mut two.ws, LoginAct::Forget(two.berta.clone()));
    login(&mut two.ws, LoginAct::ForgetNow);
    assert_eq!(two.ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-forget-done"));
    assert!(!two.has_berta() && two.has_anna());
}

/// The keychain breaks down while it removes the key: the account stays listed, and nobody can show its key any more. Whoever showed it at the first
/// try can remove the rest at the next one. For an account whose key went in another way the computer asks who he is.
#[test]
fn an_account_whose_key_went_with_its_removal_can_still_go() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-key-may-be-gone");
    let (anna, berta) = (two.anna.clone(), two.berta.clone());
    login(&mut two.ws, LoginAct::Forget(berta.clone()));
    two.mac.breaks_down();
    login(&mut two.ws, LoginAct::ForgetNow);
    assert_eq!(refusal(&two.ws), "azworkspace-forget-key-unknown");
    assert!(AccountsHere::load(two.home.path()).get(&berta).is_some() && folder_of(two.home.path(), &berta).join("workspace.json").exists());
    two.mac.is_up();
    assert!(two.mac.peek(&own_entry(&berta)).is_none(), "the key went");
    // the program was closed in between
    let mut ws = two.mac.start(&two.home);
    login(&mut ws, LoginAct::Forget(berta.clone()));
    assert!(matches!(stage(&ws), Stage::Sure(_)), "{:?}", stage(&ws));
    login(&mut ws, LoginAct::ForgetNow);
    assert!(AccountsHere::load(two.home.path()).get(&berta).is_none() && !folder_of(two.home.path(), &berta).exists());

    two.mac.drop_entry(ACCOUNT_KEY_NAME);
    two.mac.at_dialog(AtDialog::Closes);
    login(&mut ws, LoginAct::Forget(anna.clone()));
    assert_eq!(refusal(&ws), "azworkspace-forget-not-confirmed");
    assert!(AccountsHere::load(two.home.path()).get(&anna).is_some());
}

/// Anna shows with her recovery code that the account is hers, and in its entry lies the key of somebody else by now: that one stays.
#[test]
fn a_removal_with_the_code_leaves_the_key_of_another_account() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-foreign-key");
    let anna = two.anna.clone();
    login(&mut two.ws, LoginAct::Choose(anna.clone()));
    login(&mut two.ws, LoginAct::LogIn);
    press(&mut two.ws, Act::Recovery(RecoveryAct::Open));
    let code = two.ws.recovery.code.as_ref().expect("a code").to_string();
    two.ws.drafts.recovery_code = code.clone();
    press(&mut two.ws, Act::Recovery(RecoveryAct::Save));
    login(&mut two.ws, LoginAct::SignOut);
    let (elsewhere, other) = (Mac::new(), TempDir::new("accounts-foreign-key-2"));
    login(&mut elsewhere.start(&other), LoginAct::Create);
    let foreign = elsewhere.peek(ACCOUNT_KEY_NAME).unwrap();
    two.mac.put(ACCOUNT_KEY_NAME, &foreign);
    two.mac.of_another_build(ACCOUNT_KEY_NAME);

    // she closes the question about the key: nobody has seen yet whose it is
    two.mac.person(Person::Closes);
    login(&mut two.ws, LoginAct::Forget(anna.clone()));
    assert_eq!(refusal(&two.ws), "azworkspace-login-closed");
    two.mac.person(Person::Allows);
    login(&mut two.ws, LoginAct::ForgetWithCode);
    two.ws.drafts.recovery_code = code;
    login(&mut two.ws, LoginAct::Recover);
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::Works));

    // the page says first that the system asks whose key it is
    let before = two.mac.questions();
    let look = begins(&mut two.ws, Act::Login(LoginAct::ForgetNow)).unwrap();
    let asking = arrives(&mut two.ws, look).expect("the look that asks");
    assert_eq!((stage(&two.ws), two.mac.questions()), (Stage::Runs(During::Asking), before));
    assert!(arrives(&mut two.ws, asking).is_none());
    assert_eq!(two.mac.questions(), before + 1);
    assert!(two.ws.login.accounts.get(&anna).is_none() && two.has_berta());
    assert_eq!(two.mac.peek(ACCOUNT_KEY_NAME), Some(foreign), "the key of somebody else");
}

/// Two windows after a removal that was cut off. One brings the account back; the press in the other one, which was drawn before, takes nothing.
#[test]
fn a_window_that_was_drawn_before_removes_no_account_that_came_back() {
    let _english = crate::l10n::in_english();
    let two = two("accounts-came-back");
    let mut accounts = AccountsHere::load(two.home.path());
    accounts.removes(&two.berta);
    accounts.save(two.home.path(), &Limits::default()).unwrap();
    // drawn while the files are held by the window that removes
    let turn = account_remove::turn(two.home.path(), Duration::ZERO).unwrap();
    let mut older = two.mac.start(&two.home);
    drop(turn);
    assert_eq!(older.login.accounts.going().count(), 1);
    accounts.keeps(&two.berta);
    accounts.save(two.home.path(), &Limits::default()).unwrap();
    login(&mut older, LoginAct::LogIn);
    assert_eq!(older.login.signed_in_id(), Some(two.anna.as_str()));
    assert!(two.has_berta() && two.has_anna());
}

/// The one question is on the screen, and the computer sleeps: who wakes it up did not show that the account is his.
#[test]
fn the_question_before_a_removal_does_not_outlast_a_sleep() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-slept");
    login(&mut two.ws, LoginAct::Forget(two.berta.clone()));
    assert_eq!(stage(&two.ws), Stage::Sure(WayBack::None));
    assert!(two.ws.person_left(Why::Suspended) == Locked::Now);
    assert!(two.ws.accounts_ui.removal.is_none() && !two.ws.services.gate.is_open());
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.has_berta() && two.ws.person_left(Why::Suspended) == Locked::AsBefore);

    // the same when the computer confirmed the person, because there is no login any more
    two.mac.drop_entry(&own_entry(&two.berta));
    login(&mut two.ws, LoginAct::Forget(two.berta.clone()));
    assert_eq!(stage(&two.ws), Stage::SureWithoutKey);
    assert!(two.ws.person_left(Why::Suspended) == Locked::Now && two.ws.accounts_ui.removal.is_none());
    login(&mut two.ws, LoginAct::ForgetNow);
    assert!(two.has_berta_without_key());
}

/// A removal that was cut off, and in the entry of every first account lies a key that the system does not show: it stays.
#[test]
fn a_removal_that_goes_on_takes_no_key_it_cannot_see() {
    let _english = crate::l10n::in_english();
    let two = two("accounts-unseen");
    let (elsewhere, other) = (Mac::new(), TempDir::new("accounts-unseen-2"));
    login(&mut elsewhere.start(&other), LoginAct::Create);
    let foreign = elsewhere.peek(ACCOUNT_KEY_NAME).unwrap();
    two.mac.put(ACCOUNT_KEY_NAME, &foreign);
    two.mac.of_another_build(ACCOUNT_KEY_NAME);
    let mut accounts = AccountsHere::load(two.home.path());
    accounts.removes(&two.anna);
    accounts.save(two.home.path(), &Limits::default()).unwrap();
    let mut ws = two.mac.start(&two.home);
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((ws.login.signed_in_id(), two.mac.questions()), (Some(two.berta.as_str()), 0));
    assert_eq!(two.mac.peek(ACCOUNT_KEY_NAME), Some(foreign));
    assert_eq!(AccountsHere::load(two.home.path()).going().count(), 1, "its line stays, and the next press looks again");
}

/// The answer to a new name ended the count of another job: the window closed in the middle of it without a question.
#[test]
fn a_name_saved_while_other_work_runs_leaves_that_work_counted() {
    let _english = crate::l10n::in_english();
    let (mac, home) = (Mac::new(), TempDir::new("accounts-count"));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    ws.running = 1;
    ws.drafts.account_name = "Anna's work".to_string();
    login(&mut ws, LoginAct::SaveName);
    let id = ws.login.signed_in_id().expect("signed in").to_string();
    assert_eq!(ws.login.accounts.get(&id).and_then(|known| known.name.clone()).as_deref(), Some("Anna's work"));
    assert_eq!(ws.running, 1);
}

/// The system stores the key once more under the new name, and another window writes the list in that moment: what it wrote stays.
#[test]
fn a_new_name_writes_nothing_of_an_older_list() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-label");
    login(&mut two.ws, LoginAct::LogIn);
    two.ws.drafts.account_name = "Berta's work".to_string();
    let label = begins(&mut two.ws, Act::Login(LoginAct::SaveName)).expect("a job");
    let (home, anna) = (two.home.path().to_path_buf(), two.anna.clone());
    two.mac.meanwhile(move || {
        let mut accounts = AccountsHere::load(&home);
        accounts.removes(&anna);
        accounts.save(&home, &Limits::default()).unwrap();
    });
    assert!(arrives(&mut two.ws, label).is_none());
    let accounts = AccountsHere::load(two.home.path());
    assert_eq!(accounts.going().map(Known::id).collect::<Vec<_>>(), [two.anna.as_str()], "the mark of the other window stays");
    assert_eq!(accounts.get(&two.berta).and_then(|known| known.labelled.clone()).as_deref(), Some("Berta's work"));
}

/// Nobody said that a new name needs a question of the system: the label waits when there would be one.
#[test]
fn a_new_name_asks_nobody() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-label-quiet");
    login(&mut two.ws, LoginAct::LogIn);
    let entry = two.ws.login.entry();
    two.ws.services.gate.forget(&entry);
    two.mac.of_another_build(&entry);
    let before = two.mac.questions();
    login(&mut two.ws, LoginAct::Naming);
    two.ws.drafts.account_name = "Berta's work".to_string();
    login(&mut two.ws, LoginAct::SaveName);
    assert_eq!(two.mac.questions(), before);
    assert_eq!(two.ws.login.accounts.get(&two.berta).and_then(|known| known.name.clone()).as_deref(), Some("Berta's work"));
}

/// A recovery code that was typed is on the page only while the person who typed it is there.
#[test]
fn a_typed_code_goes_with_cancel_and_with_a_sleep() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-typed-code");
    login(&mut two.ws, LoginAct::AskCode);
    two.ws.drafts.recovery_code = "1234".to_string();
    let _never_ends = begins(&mut two.ws, Act::Login(LoginAct::Recover));
    login(&mut two.ws, LoginAct::Cancel);
    assert!(two.ws.drafts.recovery_code.is_empty());
    two.ws.drafts.recovery_code = "1234".to_string();
    assert!(two.ws.person_left(Why::Suspended) == Locked::Now, "the page is drawn anew");
    assert!(two.ws.drafts.recovery_code.is_empty() && two.ws.person_left(Why::Suspended) == Locked::AsBefore, "once");
}

/// The computer slept while the work with the code ran. "Again" would send an empty one, and the page would call it no recovery code.
#[test]
fn a_sleep_ends_the_work_that_needs_the_typed_code_again() {
    let _english = crate::l10n::in_english();
    let mut two = two("accounts-code-slept");
    login(&mut two.ws, LoginAct::AskCode);
    two.ws.drafts.recovery_code = "1234".to_string();
    let work = begins(&mut two.ws, Act::Login(LoginAct::Recover)).expect("a job");
    assert!(two.ws.person_left(Why::Suspended) == Locked::Now);
    assert_eq!((two.ws.login.is_busy(), two.ws.running), (false, 0));
    assert!(arrives(&mut two.ws, work).is_none() && two.ws.login.shown());

    // the same for a removal with the code
    let berta = two.berta.clone();
    login(&mut two.ws, LoginAct::Forget(berta));
    login(&mut two.ws, LoginAct::ForgetWithCode);
    two.ws.drafts.recovery_code = "1234".to_string();
    let work = begins(&mut two.ws, Act::Login(LoginAct::Recover)).expect("a job");
    assert!(two.ws.person_left(Why::Suspended) == Locked::Now);
    assert!(two.ws.accounts_ui.removal.is_none() && two.ws.running == 0);
    assert!(arrives(&mut two.ws, work).is_none() && two.has_berta());

    // and for one whose code was refused
    let berta = two.berta.clone();
    login(&mut two.ws, LoginAct::Forget(berta));
    login(&mut two.ws, LoginAct::ForgetWithCode);
    two.ws.drafts.recovery_code = "1234".to_string();
    login(&mut two.ws, LoginAct::Recover);
    assert!(matches!(stage(&two.ws), Stage::Refused(_)));
    assert!(two.ws.person_left(Why::Suspended) == Locked::Now && two.ws.accounts_ui.removal.is_none());
}
