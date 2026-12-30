//! The window that locks by itself: nobody comes in without showing himself, the person finds his place again, and no secret stays.

use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    keyring_places::entry_of,
    testing::TempDir,
};
use azworkspace_core::{account::ACCOUNT_KEY_NAME, accounts_here::AccountsHere, secret_stores::Zeroizing};

use super::*;
use crate::{
    has_id,
    ws_access::LastSave,
    ws_actions::{reduce, Act},
    ws_cloudflare::PastedKey,
    ws_e2e::press,
    ws_flow::Flow,
    ws_login::{LoginAct, Refusal, Step},
    ws_mac_test::{arrives, begin, next_start_asks, page, AtDialog, Mac},
    ws_nav::Section,
    ws_recovery::RecoveryAct,
};

/// What stands for every secret.
const SECRET: &str = "Kestrel-Lagoon-7";
/// The login of a server, as the workspace names it.
const SSH: &str = "azlin-workspace-ssh-web-1";

/// A form with texts in it.
fn form() -> Sheet {
    Sheet::ChangeServer { id: "server-1".to_string() }
}

fn login(ws: &mut Ws, act: LoginAct) {
    press(ws, Act::Login(act));
}

/// Somebody with an account of his own, signed in; the id of the account.
fn signed_in(name: &str) -> (Mac, TempDir, Ws, String) {
    let (mac, home) = (Mac::new(), TempDir::new(name));
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::Create);
    let id = ws.login.signed_in_id().expect("signed in").to_string();
    (mac, home, ws, id)
}

/// Makes a recovery code and keeps it.
fn write_down(ws: &mut Ws) -> String {
    press(ws, Act::Recovery(RecoveryAct::Open));
    let code = ws.recovery.code.as_ref().expect("a code").to_string();
    ws.drafts.recovery_code = code.clone();
    press(ws, Act::Recovery(RecoveryAct::Save));
    assert_eq!(ws.recovery.is_made, Some(true));
    code
}

fn said(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

/// Every reason locks, once, and only the person himself opens the window again.
#[test]
fn whatever_took_the_person_away_the_window_locks_once() {
    let _english = crate::l10n::in_english();
    for why in [Why::Away, Why::Suspended] {
        let (mac, home, mut ws, id) = signed_in("lock-why");
        assert!(ws.person_left(why) == Locked::Now);
        assert!(ws.login.shown() && ws.actor_role().is_none() && !ws.services.gate.is_open(), "{why:?}");
        assert_eq!((ws.login.locked, ws.login.step.clone()), (Some(why), Step::Idle));
        assert!(ws.person_left(Why::Away) == Locked::AsBefore && ws.person_left(Why::Suspended) == Locked::AsBefore, "the same absence is told twice");
        assert_eq!(ws.login.locked, Some(why));
        assert_eq!(ws.services.keyring.get(ACCOUNT_KEY_NAME), Err(KeyringError::Deferred), "the program itself does not get the key");
        assert_eq!(ws.services.timer_keyring.get(ACCOUNT_KEY_NAME), Err(KeyringError::Deferred));
        assert!(reduce(&mut ws, Act::AddServerSheet).is_empty() && ws.flows.shown().is_none(), "no button of the workspace works");
        assert!(next_start_asks(&mac, &home));

        // somebody else sits there
        mac.at_dialog(AtDialog::IsAnother);
        login(&mut ws, LoginAct::LogIn);
        assert!(ws.login.shown() && !ws.services.gate.is_open());
        assert_eq!(ws.login.locked, Some(why), "it is locked as before");
        mac.at_dialog(AtDialog::ShowsHimself);
        let before = mac.dialogs();
        login(&mut ws, LoginAct::LogIn);
        assert_eq!((ws.login.signed_in_id(), ws.login.locked, mac.dialogs()), (Some(id.as_str()), None, before + 1));
    }
}

/// Somebody else presses a button of the locked window. Before the question is answered, and after a wrong answer, the window and its timers get
/// nothing from the keychain: the press opened it for the question alone. It opens when the person showed who they are.
#[test]
fn a_press_at_the_locked_window_opens_the_keychain_for_the_question_alone() {
    let _english = crate::l10n::in_english();
    let (mac, _home, mut ws, id) = signed_in("lock-press");
    mac.put(&entry_of(&id, SSH), "login of web");
    let code = write_down(&mut ws);
    assert!(ws.person_left(Why::Away) == Locked::Now);
    let is_shut = |ws: &Ws| {
        assert!(ws.login.shown() && !ws.services.gate.is_open());
        for keyring in [&ws.services.keyring, &ws.services.timer_keyring] {
            assert_eq!((keyring.get(SSH), keyring.get(ACCOUNT_KEY_NAME)), (Err(KeyringError::Deferred), Err(KeyringError::Deferred)));
        }
    };
    mac.at_dialog(AtDialog::IsAnother);
    for act in [LoginAct::LogIn, LoginAct::Create, LoginAct::Recover, LoginAct::Forget(id.clone())] {
        login(&mut ws, LoginAct::AskCode);
        ws.drafts.recovery_code = code.clone();
        let quiet = begin(&mut ws, Act::Login(act)).expect("the work of the press");
        is_shut(&ws);
        let asked = arrives(&mut ws, quiet).expect("the work with the question");
        is_shut(&ws);
        assert!(arrives(&mut ws, asked).is_none());
        is_shut(&ws);
    }
    login(&mut ws, LoginAct::Cancel);

    mac.at_dialog(AtDialog::ShowsHimself);
    let quiet = begin(&mut ws, Act::Login(LoginAct::LogIn)).expect("the work of the press");
    let asked = arrives(&mut ws, quiet).expect("the work with the question");
    is_shut(&ws);
    let _what_follows_a_sign_in = arrives(&mut ws, asked);
    assert!(ws.login.signed_in() && ws.services.gate.is_open());
    assert_eq!(ws.services.keyring.get(SSH).unwrap().as_deref(), Some("login of web"));
}

/// Somebody else at the locked window has the recovery code from a note, or wants an account of his own: he is asked who he is, as with "Log
/// in". The keyring holds more than the key of one account.
#[test]
fn a_new_account_and_a_recovery_code_ask_who_it_is() {
    let _english = crate::l10n::in_english();
    let (mac, home, mut ws, id) = signed_in("lock-beside");
    assert_eq!(mac.dialogs(), 0, "the first account of a computer is nobody's yet");
    let code = write_down(&mut ws);
    let before = mac.dialogs();
    assert_eq!(before, 1, "the code is a secret, and was asked for");
    assert!(ws.person_left(Why::Away) == Locked::Now);

    mac.at_dialog(AtDialog::IsAnother);
    login(&mut ws, LoginAct::Create);
    assert!(ws.login.shown() && ws.login.refusal().is_some() && !ws.services.gate.is_open());
    assert_eq!(AccountsHere::load(home.path()).all().count(), 1, "none was made");
    login(&mut ws, LoginAct::AskCode);
    ws.drafts.recovery_code = code.clone();
    login(&mut ws, LoginAct::Recover);
    assert!(ws.login.shown() && ws.login.refusal().is_some() && !ws.services.gate.is_open());
    assert_eq!((mac.dialogs(), ws.login.locked), (before + 2, Some(Why::Away)));

    mac.at_dialog(AtDialog::ShowsHimself);
    ws.drafts.recovery_code = code;
    login(&mut ws, LoginAct::Recover);
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
}

/// The reader for a finger is broken, so nobody can be asked: the person comes in with the code of his account. "Log in", a new account and the
/// code of somebody else do not let anybody in, and neither does the right code after a no.
#[test]
fn where_the_question_does_not_work_the_code_is_the_way_in() {
    for (computer, refusal) in [(AtDialog::IsBroken, Refusal::NotAsked), (AtDialog::CannotBeAsked, Refusal::NobodyAsks)] {
        only_his_code_comes_in(computer, &refusal);
    }
}

fn only_his_code_comes_in(computer: AtDialog, refusal: &Refusal) {
    let _english = crate::l10n::in_english();
    let (mac, home, mut ws, id) = signed_in("lock-broken");
    let code = write_down(&mut ws);
    let (_other_mac, other_home, mut other, _other_id) = signed_in("lock-broken-other");
    let other_code = write_down(&mut other);
    let file = |home: &TempDir| home.path().join(azworkspace_core::recovery::FILE);
    let (his, key) = (std::fs::read(file(&home)).unwrap(), mac.peek(ACCOUNT_KEY_NAME));
    assert!(ws.person_left(Why::Away) == Locked::Now);
    let with_code = |ws: &mut Ws, code: &str| {
        login(ws, LoginAct::AskCode);
        ws.drafts.recovery_code = code.to_string();
        login(ws, LoginAct::Recover);
    };

    for no in [AtDialog::IsAnother, AtDialog::Closes] {
        mac.at_dialog(no);
        with_code(&mut ws, &code);
        assert!(ws.login.shown(), "{no:?}");
    }
    mac.at_dialog(computer);
    for act in [LoginAct::LogIn, LoginAct::Create] {
        login(&mut ws, act.clone());
        assert_eq!(ws.login.refusal(), Some(refusal), "{act:?}");
    }
    std::fs::copy(file(&other_home), file(&home)).unwrap();
    with_code(&mut ws, &other_code);
    assert!(ws.login.shown() && mac.peek(ACCOUNT_KEY_NAME) == key, "a file that somebody brought");
    std::fs::write(file(&home), his).unwrap();
    with_code(&mut ws, &code);
    assert_eq!(ws.login.signed_in_id(), Some(id.as_str()));
}

/// What could not be written yet is in this window only, and so is what running work has to say: nobody takes that away with an account of
/// his own. The one who left it comes in.
#[test]
fn another_account_waits_for_changes_and_for_work() {
    let _english = crate::l10n::in_english();
    let (_mac, home, mut ws, anna) = signed_in("lock-unsaved");
    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::Create);
    let berta = ws.login.signed_in_id().expect("signed in").to_string();
    ws.drafts.server_name = "vps1".to_string();
    assert!(ws.person_left(Why::Away) == Locked::Now);
    let failed = || LastSave::Failed { at: 0, why: Words::new("azworkspace-login-not-kept") };
    let is_here = |ws: &Ws| ws.login.shown() && ws.login.locked == Some(Why::Away) && ws.drafts.server_name == "vps1" && ws.login.file.as_ref().is_some_and(|file| file.key_id() == berta);
    let refused = |ws: &mut Ws, expected: &str| {
        for act in [LoginAct::Create, LoginAct::Choose(anna.clone()), LoginAct::Forget(anna.clone())] {
            ws.notice = None;
            login(ws, act.clone());
            assert!(is_here(ws) && !ws.login.is_busy(), "{expected}: {act:?}");
            assert_eq!(said(ws), Some(expected), "{act:?}");
            assert!(has_id(&page(ws).0, "workspace-login-said"), "{expected}: {act:?}");
        }
        ws.notice = None;
    };
    ws.access_ui.last_save = failed();
    refused(&mut ws, "azworkspace-login-wait-unsaved");
    ws.access_ui.last_save = LastSave::Kept;
    ws.saving = true;
    refused(&mut ws, "azworkspace-login-wait-save");
    ws.saving = false;
    (ws.running, ws.holds) = (1, true);
    refused(&mut ws, "azworkspace-login-wait-work");
    (ws.running, ws.holds) = (0, false);

    // a save fails while the new account is on its way: it is in the list, and the window stays where it is
    let first = begin(&mut ws, Act::Login(LoginAct::Create)).expect("the work of the press");
    let asked = arrives(&mut ws, first).expect("the work with the question");
    ws.access_ui.last_save = failed();
    assert!(arrives(&mut ws, asked).is_none());
    assert!(is_here(&ws) && !ws.services.gate.is_open());
    assert_eq!((said(&ws), ws.login.accounts.all().count()), (Some("azworkspace-login-wait-unsaved"), 3));
    assert_eq!(AccountsHere::load(home.path()).all().count(), 3);

    // he who left it comes in, and finds it
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((ws.login.signed_in_id(), ws.drafts.server_name.as_str()), (Some(berta.as_str()), "vps1"));
}

/// What is copied for a minute is marked as a secret, and "Sign out" takes it off the clipboard.
#[test]
fn a_secret_on_the_clipboard_is_one() {
    let (_mac, _home, mut ws, _id) = signed_in("lock-clipboard");
    let secret = |text: &str| Effect::CopySecret(Zeroizing::new(text.to_string()));
    press(&mut ws, Act::Recovery(RecoveryAct::Open));
    let code = ws.recovery.code.as_ref().expect("a code on the page").to_string();
    assert!(reduce(&mut ws, Act::Recovery(RecoveryAct::Copy)).contains(&secret(&code)));
    ws.sheet = Sheet::Password { address: "anna@example.org".to_string(), password: SECRET.to_string(), ended: None };
    assert!(reduce(&mut ws, Act::CopyPassword).contains(&secret(SECRET)));
    ws.sheet = Sheet::None;
    assert!(reduce(&mut ws, Act::CopyPassword).is_empty());
    assert!(reduce(&mut ws, Act::Login(LoginAct::SignOut)).contains(&Effect::ForgetCopied));
}

/// The question of the system takes the focus of the window. Even if that were told as an absence, the sign-in it belongs to goes on.
#[test]
fn a_sign_in_on_its_way_is_not_ended_by_an_absence() {
    let (_mac, _home, mut ws, _id) = signed_in("lock-on-its-way");
    assert!(ws.person_left(Why::Away) == Locked::Now);
    let _quiet = begin(&mut ws, Act::Login(LoginAct::LogIn)).expect("the quiet read");
    assert!(ws.person_left(Why::Away) == Locked::AsBefore && ws.person_left(Why::Suspended) == Locked::AsBefore);
    assert!(ws.login.is_busy() && ws.running == 1);
}

#[test]
fn the_person_finds_his_place_and_what_he_typed() {
    let _english = crate::l10n::in_english();
    let (_mac, _home, mut ws, _id) = signed_in("lock-place");
    ws.open_section(Section::Servers);
    ws.sheet = form();
    ws.drafts.server_name = "vps1".to_string();
    ws.drafts.server_host = "203.0.113.7".to_string();
    ws.workspace.name = "Garden shop".to_string();
    let is_as_it_was = |ws: &Ws| (ws.section, &ws.sheet, ws.drafts.server_name.as_str(), ws.drafts.server_host.as_str()) == (Section::Servers, &form(), "vps1", "203.0.113.7");
    assert!(ws.person_left(Why::Away) == Locked::Now);
    let (dom, texts) = page(&ws);
    assert!(has_id(&dom, "workspace-login-log-in"));
    assert!(!texts.iter().any(|text| ["vps1", "203.0.113.7"].iter().any(|what| text.contains(what))), "only the name of the workspace is on the page: {texts:?}");
    login(&mut ws, LoginAct::LogIn);
    assert!(is_as_it_was(&ws), "{:?} {:?}", ws.section, ws.sheet);

    // "Sign out" is another thing: he is done
    login(&mut ws, LoginAct::SignOut);
    assert!(ws.login.locked.is_none() && ws.sheet == Sheet::None && ws.drafts.server_name.is_empty());
}

/// The field with a pasted key loses the keyboard when the window locks, and hands in its text once more. The fields of the page that signs in are
/// typed into as before.
#[test]
fn a_field_that_hands_in_its_text_after_the_lock_brings_no_secret_back() {
    let (_mac, _home, mut ws, _id) = signed_in("lock-late-field");
    assert!(ws.takes_text_of(&Field::KeyText));
    assert!(ws.person_left(Why::Away) == Locked::Now);
    for late in [Field::KeyText, Field::TeamCode, Field::MoveKey, Field::ServerName] {
        assert!(!ws.takes_text_of(&late), "{late:?}");
    }
    for his in [Field::RecoveryCode, Field::RecoveryPath, Field::LocalPassword] {
        assert!(ws.takes_text_of(&his), "{his:?}");
    }
    login(&mut ws, LoginAct::LogIn);
    assert!(ws.takes_text_of(&Field::KeyText));
}

#[test]
fn no_secret_stays_in_the_memory_of_a_locked_window() {
    let (_mac, _home, mut ws, _id) = signed_in("lock-secrets");
    let owner = crate::ws_cloudflare::KeyFor { domain: "example.org".to_string(), company: crate::ws_cloudflare::Company::Cloudflare };
    let secret = || SECRET.to_string();
    ws.drafts.key_text = secret();
    ws.drafts.recovery_code = secret();
    ws.drafts.team_code = secret();
    ws.drafts.cf_token = PastedKey::typed(&owner, SECRET);
    ws.drafts.move_key.0 = secret();
    ws.drafts.buy.key = secret();
    ws.drafts.drive.upload_secret.0 = secret();
    (ws.drafts.mail.token, ws.drafts.mail.relay_secret) = (secret(), secret());
    (ws.drafts.mail.ovh_app, ws.drafts.mail.ovh_secret, ws.drafts.mail.ovh_consumer) = (secret(), secret(), secret());
    (ws.drafts.secrets.store_token, ws.drafts.secrets.value, ws.drafts.secrets.new_value) = (secret(), secret(), secret());
    ws.drafts.secrets.name = "NPM_TOKEN".to_string();
    ws.drafts.domain = "example.org".to_string();
    (ws.ssh_ui.drafts.password, ws.ssh_ui.drafts.name) = (secret(), "Laptop".to_string());
    ws.connect_ui.drafts.token = secret().into();
    ws.connect_ui.drafts.provider_key = secret().into();
    ws.connect_ui.drafts.owner_key = secret().into();
    ws.connect_ui.drafts.host = "www.example.org".to_string();
    ws.zone_ui.token = secret().into();
    ws.zone_ui.search = "mail".to_string();
    assert!(ws.person_left(Why::Suspended) == Locked::Now);

    let (drafts, connect) = (&ws.drafts, &ws.connect_ui.drafts);
    let gone = [
        &drafts.key_text,
        &drafts.recovery_code,
        &drafts.team_code,
        &drafts.move_key.0,
        &drafts.buy.key,
        &drafts.drive.upload_secret.0,
        &drafts.mail.token,
        &drafts.mail.relay_secret,
        &drafts.mail.ovh_app,
        &drafts.mail.ovh_secret,
        &drafts.mail.ovh_consumer,
        &drafts.secrets.store_token,
        &drafts.secrets.value,
        &drafts.secrets.new_value,
        &ws.ssh_ui.drafts.password,
        &*connect.token,
        &*connect.provider_key,
        &*connect.owner_key,
        &*ws.zone_ui.token,
    ];
    for (n, text) in gone.into_iter().enumerate() {
        assert!(text.is_empty(), "the secret number {n}");
    }
    assert!(matches!(drafts.cf_token, PastedKey::None));
    let stays = (drafts.secrets.name.as_str(), drafts.domain.as_str(), connect.host.as_str(), ws.zone_ui.search.as_str(), ws.ssh_ui.drafts.name.as_str());
    assert_eq!(stays, ("NPM_TOKEN", "example.org", "www.example.org", "mail", "Laptop"));
}

/// An invitation lets in whoever has it: neither the one that was made nor the one that was pasted stays.
#[test]
fn no_invitation_stays_in_a_locked_window() {
    let (_mac, _home, mut ws, _id) = signed_in("lock-invitation");
    for flow in [Flow::Invite, Flow::Join] {
        ws.flows.open(flow);
        ws.drafts.team_code = SECRET.to_string();
        assert!(ws.person_left(Why::Away) == Locked::Now);
        assert!(ws.flows.shown().is_none() && ws.team.code.is_none() && ws.join.found.is_none() && ws.drafts.team_code.is_empty(), "{flow:?}");
        login(&mut ws, LoginAct::LogIn);
    }
}

/// Anna makes a mailbox for Ben and reads something in her browser. The window signed her out, and then the server answers with the password. It is
/// nowhere in the locked window: whoever reads its memory finds none. Anna signs in again, and is told to make another one.
#[test]
fn a_password_that_arrives_in_a_locked_window_is_not_kept() {
    let _english = crate::l10n::in_english();
    let (_mac, _home, mut ws, _id) = signed_in("lock-late-password");
    ws.running = 1;
    assert!(ws.person_left(Why::Away) == Locked::Now);
    let password = azworkspace_core::stalwart_plan::Secret::from_string(SECRET.to_string());
    let made = crate::ws_jobs::WsResult::MailboxMade { domain: "example.org".to_string(), local: "ben".to_string(), result: Ok(Some(password)), ended: None };
    let turn = ws.turn;
    let next = crate::ws_jobs::answered(&mut ws, Some(turn), made);
    assert!(next.save, "the mailbox is there, and that is written down");
    assert_eq!(ws.sheet, Sheet::None);
    let (_dom, texts) = page(&ws);
    assert!(!texts.iter().any(|text| text.contains("mailbox")), "the page that signs in says nothing of it: {texts:?}");

    login(&mut ws, LoginAct::LogIn);
    assert_eq!((said(&ws), &ws.sheet), (Some("azworkspace-left-mailbox-password"), &Sheet::None));
    for key in ["azworkspace-mailbox-made-log", "azworkspace-left-mailbox-password"] {
        assert!(ws.activity.iter().any(|one| one.words.key == key), "{key} is in the activity");
    }
}

/// The same for every other secret that work brings once: the password of a website, a key that publishes one, an invitation, the link of a preview, and
/// the key of a seller. After the button "Sign out" it is no different.
#[test]
fn no_secret_that_is_shown_once_waits_for_the_sign_in() {
    use crate::{
        ws_buy::Seller,
        ws_deploy::ShownLink,
        ws_newsite::{Made as Site, Ordered},
        ws_sign_out::Left,
        ws_site_keys::Made as SiteKey,
        ws_team::TeamSheet,
        ws_team_work::{ForWhom, Made as Invitation},
    };
    use azworkspace_core::{new_site::OrderEnd, stalwart_plan::Secret};
    let _english = crate::l10n::in_english();
    for signs_out in [false, true] {
        let (_mac, _home, mut ws, _id) = signed_in("lock-late-secrets");
        if signs_out {
            login(&mut ws, LoginAct::SignOut);
        } else {
            assert!(ws.person_left(Why::Away) == Locked::Now);
        }
        let text = |text: &str| text.to_string();
        let comes_with = |ws: &mut Ws, sheet: Sheet| {
            ws.sheet = sheet;
            let mut next = crate::ws_jobs::Next::nothing();
            crate::ws_sign_out::hold_back(ws, &mut next);
        };
        ws.newsite_ui.made = Some(Site { host: text("shop.example.org"), admin: text("ada"), admin_url: text("https://shop.example.org/wp-admin/"), page: None, password: Some(Secret::from_string(text(SECRET))), what: Ordered::Password(OrderEnd::Done) });
        comes_with(&mut ws, Sheet::NewSite(NewSheet::Made));
        assert!(ws.newsite_ui.made.as_ref().is_some_and(|made| made.password.is_none()));
        assert_eq!(ws.sheet, Sheet::NewSite(NewSheet::Made), "the sheet still says how the order ended");

        ws.site_ui.keys.shown = Some(SiteKey { id: text("1"), name: text("GitHub"), key: text(SECRET).into(), missed: Vec::new() });
        comes_with(&mut ws, Sheet::SiteKeys(KeySheet::Shown));
        assert!(ws.site_ui.keys.shown.is_none() && ws.sheet == Sheet::None);

        ws.team.code = Some(Invitation { id: text("1"), for_whom: ForWhom::OwnComputer, code: text(SECRET).into(), until: 1_800_000_000 });
        comes_with(&mut ws, Sheet::Team(TeamSheet::Code));
        assert!(ws.team.code.is_none() && ws.sheet == Sheet::None);

        ws.deploy_ui.shown = vec![ShownLink { network: text("home"), url: text(SECRET).into(), until: 1_800_000_000 }];
        ws.buy.session = Some((Seller::Epik, Secret::from_string(text(SECRET))));
        comes_with(&mut ws, Sheet::None);
        assert!(ws.deploy_ui.shown.is_empty() && ws.buy.session.is_none());

        assert_eq!(ws.left_off, [Left::SitePassword, Left::SiteKey, Left::Invitation], "each is told with the next sign-in");
    }
}

/// Whoever comes back finds the form he had open. A sheet that shows a secret, and a question whose answer cannot be taken back, are closed.
#[test]
fn a_sheet_with_a_secret_or_a_question_closes_and_a_form_stays() {
    let closes = [
        Sheet::Password { address: "ada@example.org".to_string(), password: SECRET.to_string(), ended: None },
        Sheet::Recovery,
        Sheet::ForgetAccount,
        Sheet::OldKeys,
        Sheet::Question(Box::new(Act::RemoveServer("server-1".to_string()))),
        Sheet::Secrets(SecretSheet::Shown),
        Sheet::Secrets(SecretSheet::Edit),
        Sheet::Secrets(SecretSheet::DeleteStore("store-1".to_string())),
        Sheet::SiteKeys(KeySheet::Shown),
        Sheet::Ssh(SshSheet::Key(SshKeySheet::Delete { key: "key-1".to_string() })),
        Sheet::NewSite(NewSheet::Made),
        Sheet::Vm(VmSheet::End { seq: 1 }),
        Sheet::Buy(BuySheet::Confirm),
    ];
    let stays = [Sheet::None, form(), Sheet::Rule, Sheet::Key, Sheet::Ssh(SshSheet::Key(SshKeySheet::New)), Sheet::Secrets(SecretSheet::New), Sheet::SiteKeys(KeySheet::New), Sheet::NewSite(NewSheet::From), Sheet::NewSite(NewSheet::Form)];
    for (sheets, expected) in [(closes.to_vec(), AfterLock::Closes), (stays.to_vec(), AfterLock::Stays)] {
        for sheet in sheets {
            assert_eq!(after_lock(&sheet), expected, "{sheet:?}");
            let (_mac, _home, mut ws, _id) = signed_in("lock-sheets");
            ws.sheet = sheet.clone();
            assert!(ws.person_left(Why::Away) == Locked::Now);
            let left = match expected {
                AfterLock::Closes => Sheet::None,
                AfterLock::Stays => sheet,
            };
            assert_eq!(ws.sheet, left);
        }
    }
}

/// An install runs on a server when the person goes: it has the login of the server to its end, and the key of the account never.
#[test]
fn work_goes_on_with_the_keys_of_its_own_session() {
    let _english = crate::l10n::in_english();
    let (mac, _home, mut ws, id) = signed_in("lock-work");
    mac.put(&entry_of(&id, SSH), "login of web");
    let his = ws.services.clone();
    ws.running = 1;
    assert!(ws.person_left(Why::Away) == Locked::Now);
    assert!(ws.works_on() && !ws.services.gate.is_open());
    assert!(has_id(&page(&ws).0, "workspace-login-work"), "the page says that it goes on");
    assert_eq!(his.keyring.get(SSH).unwrap().as_deref(), Some("login of web"));
    assert_eq!(his.keyring.get(ACCOUNT_KEY_NAME), Err(KeyringError::Deferred), "whoever has the key of the account is signed in");
    assert_eq!(his.keyring.delete(ACCOUNT_KEY_NAME), Err(KeyringError::Deferred));
    assert_eq!(ws.services.keyring.get(SSH), Err(KeyringError::Deferred), "whoever sits here now has none of it");
    assert!(ws.with_his_keys(|ws| ws.services.keyring.get(SSH)).is_ok(), "the next piece of the work has it too");
    assert_eq!(ws.services.keyring.get(SSH), Err(KeyringError::Deferred));

    // he comes back before it is done, and it is not disturbed
    login(&mut ws, LoginAct::LogIn);
    assert!(ws.login.signed_in() && !ws.works_on() && ws.running == 1);
    assert!(his.keyring.get(SSH).is_ok());
    ws.one_less();
    assert_eq!(his.keyring.get(SSH), Err(KeyringError::Deferred), "it is over, and so are its keys");
    assert!(ws.services.keyring.get(SSH).is_ok(), "those of the person are not");
}

/// It ends behind the page that signs in; or somebody presses "Sign out", or goes to another account: then nothing goes on.
#[test]
fn the_keys_of_work_end_with_it() {
    let (mac, _home, mut ws, id) = signed_in("lock-work-ends");
    mac.put(&entry_of(&id, SSH), "login of web");
    let leaves_work = |ws: &mut Ws| {
        let his = ws.services.clone();
        ws.running = 1;
        assert!(ws.person_left(Why::Away) == Locked::Now && ws.works_on() && his.keyring.get(SSH).is_ok());
        his
    };
    let his = leaves_work(&mut ws);
    ws.one_less();
    assert!(!ws.works_on());
    assert_eq!(his.keyring.get(SSH), Err(KeyringError::Deferred));

    login(&mut ws, LoginAct::LogIn);
    let his = leaves_work(&mut ws);
    login(&mut ws, LoginAct::LogIn);
    login(&mut ws, LoginAct::SignOut);
    assert_eq!(his.keyring.get(SSH), Err(KeyringError::Deferred), "\"Sign out\" ends it");
    assert!(!ws.works_on());

    ws.running = 0;
    login(&mut ws, LoginAct::Create);
    let his = leaves_work(&mut ws);
    login(&mut ws, LoginAct::Choose(id));
    assert_eq!(his.keyring.get(SSH), Err(KeyringError::Deferred), "another account ends it");
}

/// The mailbox was made while nobody was there: the page that signs in says nothing of it, and the person hears it when he is back.
#[test]
fn what_there_is_to_say_waits_for_the_person() {
    let _english = crate::l10n::in_english();
    let (_mac, _home, mut ws, _id) = signed_in("lock-aside");
    ws.notice = Some(Words::new("azworkspace-pages-done-deploy"));
    assert!(ws.person_left(Why::Away) == Locked::Now);
    assert!(ws.notice.is_none() && !has_id(&page(&ws).0, "workspace-login-said"));
    ws.notice = Some(Words::new("azworkspace-file-no-servers"));
    ws.put_aside();
    assert!(ws.notice.is_none());
    login(&mut ws, LoginAct::LogIn);
    assert_eq!((said(&ws), ws.aside.is_none()), (Some("azworkspace-file-no-servers"), true));
    assert!(ws.activity.iter().any(|one| one.words.key == "azworkspace-pages-done-deploy"), "the older one is in the activity");
}

#[test]
fn the_sentence_about_the_lock_is_said_once() {
    let _english = crate::l10n::in_english();
    let (mac, home, mut ws, _id) = signed_in("lock-told");
    assert_eq!(said(&ws), None);
    for expected in [Some(TOLD), None] {
        assert!(ws.person_left(Why::Away) == Locked::Now);
        login(&mut ws, LoginAct::LogIn);
        assert_eq!(said(&ws), expected);
        press(&mut ws, Act::Dismiss);
    }
    let mut ws = mac.start(&home);
    login(&mut ws, LoginAct::LogIn);
    assert!(ws.person_left(Why::Suspended) == Locked::Now);
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(said(&ws), None, "nor after the next start");
}

/// Anna went away in the middle of a form, and Berta signs in at the same window, or somebody makes a new account there.
#[test]
fn another_account_finds_nothing_of_the_one_who_left() {
    let (_mac, _home, mut ws, berta) = signed_in("lock-another");
    login(&mut ws, LoginAct::SignOut);
    login(&mut ws, LoginAct::Create);
    let anna = ws.login.signed_in_id().expect("signed in").to_string();
    let leaves_a_form = |ws: &mut Ws| {
        ws.workspace.name = "Garden shop".to_string();
        ws.sheet = form();
        ws.drafts.server_name = "vps1".to_string();
        ws.notice = Some(Words::new("azworkspace-pages-done-deploy"));
        assert!(ws.person_left(Why::Away) == Locked::Now);
    };
    let is_clean = |ws: &Ws| ws.sheet == Sheet::None && ws.drafts.server_name.is_empty() && ws.aside.is_none() && ws.notice.as_ref().is_none_or(|words| words.key == TOLD) && ws.workspace.name != "Garden shop";
    leaves_a_form(&mut ws);
    login(&mut ws, LoginAct::Choose(berta.clone()));
    login(&mut ws, LoginAct::LogIn);
    assert_eq!(ws.login.signed_in_id(), Some(berta.as_str()));
    assert!(is_clean(&ws));

    leaves_a_form(&mut ws);
    login(&mut ws, LoginAct::Create);
    let third = ws.login.signed_in_id().expect("signed in").to_string();
    assert!(third != anna && third != berta && is_clean(&ws));
}
