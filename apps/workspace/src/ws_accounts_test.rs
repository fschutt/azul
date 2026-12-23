//! The accounts on the page that signs in: named before the system asks, asked for once, and never lost or replaced by the window itself.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
};

use azul_storage::{
    keyring::{KeyringError, KeyringGate},
    testing::TempDir,
};

use super::*;
use crate::{has_id, ws::Services, ws_e2e::press};

/// A Mac's keychain whose entries belong to another program: the quiet handle is refused, the asking one puts a question.
#[derive(Clone, Default)]
struct Mac {
    entries: Arc<Mutex<BTreeMap<String, String>>>,
    questions: Arc<AtomicUsize>,
    /// The entries are this program's: no question.
    is_trusted: Arc<AtomicBool>,
    is_refused: Arc<AtomicBool>,
    is_quiet: bool,
}

impl KeyringStore for Mac {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let found = self.entries.lock().unwrap().get(key).cloned();
        if found.is_none() || self.is_trusted.load(Ordering::SeqCst) {
            return Ok(found);
        }
        if self.is_quiet {
            return Err(KeyringError::Denied);
        }
        self.questions.fetch_add(1, Ordering::SeqCst);
        if self.is_refused.load(Ordering::SeqCst) { Err(KeyringError::Denied) } else { Ok(found) }
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.entries.lock().unwrap().insert(key.to_string(), secret.to_string());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.entries.lock().unwrap().remove(key);
        Ok(())
    }
}

/// The window of a real run on `dir` over `mac`.
fn window(dir: &TempDir, mac: &Mac) -> Ws {
    let gate = KeyringGate::closed();
    let mut services = Services::sample();
    let behind = |keyring: Mac, why: Option<&'static str>| {
        let keyring = azul_storage::keyring::GatedKeyring::new(keyring, gate.clone());
        let keyring: Arc<dyn KeyringStore> = match why {
            Some(why) => Arc::new(keyring.opening_for(why)),
            None => Arc::new(keyring),
        };
        crate::ws_keystore::OfAccount::new(keyring, services.chosen.clone())
    };
    let person = behind(mac.clone(), Some("a workspace action"));
    let timer = behind(Mac { is_quiet: true, ..mac.clone() }, None);
    (services.keyring, services.timer_keyring, services.gate, services.sample_dns) = (person, timer, gate, None);
    Ws::open(dir.path().to_path_buf(), services)
}

/// A computer with an account, signed out. The entries are another program's from now on.
fn computer(name: &str) -> (TempDir, Mac, String) {
    let dir = TempDir::new(name);
    let mac = Mac::default();
    mac.is_trusted.store(true, Ordering::SeqCst);
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::Create));
    let id = ws.login.signed_in_id().expect("signed in with one press").to_string();
    press(&mut ws, Act::Login(LoginAct::SignOut));
    mac.is_trusted.store(false, Ordering::SeqCst);
    (dir, mac, id)
}

fn texts(doms: &[Dom]) -> Vec<String> {
    fn walk(dom: &Dom, out: &mut Vec<String>) {
        out.extend(dom.root.node_type.get_text().into_option().map(|text| text.as_str().to_string()));
        dom.children.as_slice().iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    doms.iter().for_each(|dom| walk(dom, &mut out));
    out
}

fn page(ws: &Ws) -> (Dom, Vec<String>) {
    let dom = crate::ws_login_ui::screen(ws, &RefAny::new(()));
    let said = texts(std::slice::from_ref(&dom));
    (dom, said)
}

#[test]
fn the_page_names_the_account_before_anything_is_asked() {
    let _english = crate::l10n::in_english();
    let (dir, mac, id) = computer("accounts-named");
    let ws = window(&dir, &mac);
    let (dom, said) = page(&ws);
    let four: String = id.chars().take(4).collect();
    assert!(said.contains(&format!("Account {four}")), "{said:?}");
    assert!(said.contains(&format!("Sign in with account {four}")), "{said:?}");
    assert!(said.iter().any(|text| text.contains("Last used today")), "{said:?}");
    assert!(!said.iter().any(|text| text.contains(&account::short_id(&id))), "the letters of the key only under Details: {said:?}");
    assert!(!has_id(&dom, "workspace-login-create"), "a known account: no new one is offered beside it");
    assert_eq!(mac.questions.load(Ordering::SeqCst), 0);
}

#[test]
fn a_name_is_given_on_the_page_and_stands_in_the_button() {
    let _english = crate::l10n::in_english();
    let (dir, mac, id) = computer("accounts-alias");
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::Naming));
    assert!(has_id(&page(&ws).0, "workspace-login-name-field"));
    ws.drafts.account_name = "Anna's work".to_string();
    press(&mut ws, Act::Login(LoginAct::SaveName));
    let said = page(&ws).1;
    assert!(said.contains(&"Anna's work".to_string()) && said.contains(&"Sign in as Anna's work".to_string()), "{said:?}");
    let four: String = id.chars().take(4).collect();
    assert!(said.iter().any(|text| text.starts_with(&format!("Account {four} \u{b7}"))), "the letters are small: {said:?}");
    // it is kept on this computer, and not in what the workspace saves and sends
    assert_eq!(window(&dir, &mac).login.accounts.get(&id).and_then(|known| known.name.clone()).as_deref(), Some("Anna's work"));
    let elsewhere = std::fs::read_dir(dir.path()).unwrap().flatten().filter(|file| file.file_name() != azworkspace_core::accounts_here::FILE);
    for file in elsewhere.filter(|file| file.path().is_file()) {
        assert!(!String::from_utf8_lossy(&std::fs::read(file.path()).unwrap()).contains("Anna's work"), "{}", file.path().display());
    }
    assert_eq!(mac.questions.load(Ordering::SeqCst), 0, "a name needs no key");
}

#[test]
fn the_window_says_what_comes_and_the_system_asks_once() {
    let _english = crate::l10n::in_english();
    let (dir, mac, _id) = computer("accounts-once");
    let mut ws = window(&dir, &mac);
    let effects = crate::ws_actions::reduce(&mut ws, Act::Login(LoginAct::LogIn));
    let Some(Effect::Job(quiet)) = effects.into_iter().next() else { panic!("no job") };
    let answer = crate::ws_jobs::run(*quiet, &Limits::default());
    assert_eq!(mac.questions.load(Ordering::SeqCst), 0, "first quietly");
    let next = crate::ws_jobs::apply(&mut ws, answer);
    assert!(matches!(ws.login.step, Step::Asking(_)));
    let (dom, said) = page(&ws);
    assert!(has_id(&dom, "workspace-login-asks"), "the line is there before the question: {said:?}");
    assert_eq!(mac.questions.load(Ordering::SeqCst), 0);
    for job in next.jobs {
        let answer = crate::ws_jobs::run(job, &Limits::default());
        crate::ws_jobs::apply(&mut ws, answer);
    }
    assert!(ws.login.signed_in());
    assert_eq!(mac.questions.load(Ordering::SeqCst), 1, "exactly one entry, once");
}

#[test]
fn a_refusal_is_one_sentence_with_a_way_on_and_no_second_question() {
    let _english = crate::l10n::in_english();
    let (dir, mac, _id) = computer("accounts-refused");
    mac.is_refused.store(true, Ordering::SeqCst);
    let before = mac.entries.lock().unwrap().clone();
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert_eq!(mac.questions.load(Ordering::SeqCst), 1);
    assert!(ws.login.shown());
    let (dom, said) = page(&ws);
    assert!(said.contains(&"AzWorkspace could not read your account key.".to_string()), "{said:?}");
    assert!(said.contains(&"Try again".to_string()) && !has_id(&dom, "workspace-login-create"), "{said:?}");
    assert_eq!(*mac.entries.lock().unwrap(), before, "nothing was written or made");
    // the person tries again and allows it
    mac.is_refused.store(false, Ordering::SeqCst);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert!(ws.login.signed_in());
}

#[test]
fn a_key_that_is_gone_is_said_calmly_and_no_account_is_made() {
    let _english = crate::l10n::in_english();
    let (dir, mac, id) = computer("accounts-gone");
    mac.entries.lock().unwrap().clear();
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    let (_, said) = page(&ws);
    assert!(said.contains(&"The key of this account is no longer on this computer.".to_string()), "{said:?}");
    assert!(mac.entries.lock().unwrap().is_empty(), "nothing is made by itself");
    assert_eq!(account::load_file(dir.path()).unwrap().map(|file| file.key_id().to_string()), Some(id), "the account stays known");
}

#[test]
fn one_account_of_several_is_chosen_before_the_system_asks() {
    let _english = crate::l10n::in_english();
    let (dir, mac, first) = computer("accounts-several");
    // the key of another account lies beside it, under its own name
    let other_store = azworkspace_core::key_store::MemoryKeyStore::new();
    let other = account::create_now(&other_store, 1_798_000_000).unwrap();
    let entry = format!("{ACCOUNT_KEY_NAME}-{}", other.key_id);
    let key = azworkspace_core::key_store::KeyStore::get(&other_store, ACCOUNT_KEY_NAME).unwrap().unwrap();
    mac.set(&entry, key.expose()).unwrap();
    let mut here = AccountsHere::load(dir.path());
    here.know(&other.file, &entry, false);
    here.save(dir.path(), &Limits::default()).unwrap();

    let mut ws = window(&dir, &mac);
    assert!(has_id(&page(&ws).0, "workspace-login-others"));
    press(&mut ws, Act::Login(LoginAct::Choose(other.key_id.clone())));
    assert_eq!(mac.questions.load(Ordering::SeqCst), 0);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert_eq!(ws.login.signed_in_id(), Some(other.key_id.as_str()), "{:?}", ws.login.step);
    assert_eq!(mac.questions.load(Ordering::SeqCst), 1, "only the key of the one that was chosen");
    // both keys are where they were, and the first account signs in again (a sign-out ends the keyrings of the window: a new one is opened)
    press(&mut ws, Act::Login(LoginAct::SignOut));
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::Choose(first.clone())));
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert_eq!(ws.login.signed_in_id(), Some(first.as_str()));
}

#[test]
fn an_account_is_removed_only_with_a_code_that_brings_it_back() {
    let _english = crate::l10n::in_english();
    let (dir, mac, id) = computer("accounts-forget");
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    press(&mut ws, Act::Login(LoginAct::AskForget));
    let first = texts(&[sheet(&ws, &RefAny::new(())).1]);
    assert!(first.iter().any(|text| text.starts_with("Write down the recovery code first.")), "{first:?}");
    press(&mut ws, Act::Login(LoginAct::Forget));
    assert!(mac.entries.lock().unwrap().contains_key(ACCOUNT_KEY_NAME), "without a code nothing is removed");
    ws.recovery.is_made = Some(true);
    let sure = texts(&[sheet(&ws, &RefAny::new(())).1]);
    let four: String = id.chars().take(4).collect();
    assert!(sure.iter().any(|text| text.starts_with(&format!("Account {four} will be removed")) && text.contains("stay as they are")), "{sure:?}");
    // the window says that there is a code, and the file that belongs to it is not there: the key stays
    press(&mut ws, Act::Login(LoginAct::Forget));
    assert!(mac.entries.lock().unwrap().contains_key(ACCOUNT_KEY_NAME));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-recovery-dead"));
}

/// The answer to a new name ended the count of another job: the window closed in the middle of it without a question.
#[test]
fn a_name_saved_while_other_work_runs_leaves_that_work_counted() {
    let _english = crate::l10n::in_english();
    let dir = TempDir::new("accounts-count");
    let mac = Mac::default();
    mac.is_trusted.store(true, Ordering::SeqCst);
    let mut ws = window(&dir, &mac);
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.running = 1;
    ws.drafts.account_name = "Anna's work".to_string();
    press(&mut ws, Act::Login(LoginAct::SaveName));
    let id = ws.login.signed_in_id().expect("signed in").to_string();
    assert_eq!(ws.login.accounts.get(&id).and_then(|known| known.name.clone()).as_deref(), Some("Anna's work"));
    assert_eq!(ws.running, 1);
}
