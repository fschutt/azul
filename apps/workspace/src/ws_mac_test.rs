//! A Mac for the tests of the sign-in: a keychain that plays every answer of the system, the window of a real run on it, and what the
//! page says. It outlives the runs of the program.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use azul::prelude::{Dom, RefAny};
use azul_storage::{
    keyring::{GatedKeyring, KeyringError, KeyringGate, KeyringStore, Remake},
    testing::TempDir,
};
use azworkspace_core::account::ACCOUNT_KEY_NAME;

use crate::{
    ws::{Maker, Services, Ws},
    ws_actions::{reduce, Act, Effect},
    ws_jobs::WsJob,
    ws_keystore::OfAccount,
    ws_recovery::{Proven, WithCopy, SHARED},
};

/// The service the keys of the account were kept under before: nothing looks there.
pub(crate) const OLD_PLACE: &str = "io.azlin.shared";

/// What the person does with a question of the system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Person {
    /// "Always Allow".
    #[default]
    Allows,
    /// "Allow": this once.
    AllowsOnce,
    /// Nobody: a rule of the system says no.
    Refuses,
    /// Closes the question, or "Deny".
    Closes,
    /// Types a password that is not the one.
    Mistypes,
}

#[derive(Default)]
struct State {
    /// Service and entry, and what is in it.
    entries: BTreeMap<(String, String), String>,
    /// The entries that another program made: the quiet read is refused, the other one puts a question.
    foreign: BTreeSet<(String, String)>,
    person: Person,
    is_locked: bool,
    /// An entry that says it was removed and is there all the same.
    holds_on: bool,
    /// An entry that goes, and an error is said all the same.
    complains: bool,
    questions: usize,
    /// What another window does while the system stores a key once more.
    meanwhile: Option<Box<dyn FnOnce() + Send>>,
}

/// One service of the keychain.
#[derive(Clone)]
pub(crate) struct Mac {
    state: Arc<Mutex<State>>,
    service: &'static str,
    is_quiet: bool,
}

impl Mac {
    pub(crate) fn new() -> Mac {
        Mac { state: Arc::default(), service: SHARED, is_quiet: false }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn at(&self, key: &str) -> (String, String) {
        (self.service.to_string(), key.to_string())
    }

    pub(crate) fn of(&self, service: &'static str) -> Mac {
        Mac { service, ..self.clone() }
    }

    pub(crate) fn person(&self, person: Person) {
        self.state().person = person;
    }

    pub(crate) fn lock(&self, is_locked: bool) {
        self.state().is_locked = is_locked;
    }

    pub(crate) fn holds_on(&self, holds_on: bool) {
        self.state().holds_on = holds_on;
    }

    pub(crate) fn complains(&self, complains: bool) {
        self.state().complains = complains;
    }

    pub(crate) fn meanwhile(&self, does: impl FnOnce() + Send + 'static) {
        self.state().meanwhile = Some(Box::new(does));
    }

    /// The entry `key` is one of another build of the program from now on.
    pub(crate) fn of_another_build(&self, key: &str) {
        let at = self.at(key);
        self.state().foreign.insert(at);
    }

    /// What is in the entry, whoever may read it.
    pub(crate) fn peek(&self, key: &str) -> Option<String> {
        self.state().entries.get(&self.at(key)).cloned()
    }

    /// Puts something in without a question.
    pub(crate) fn put(&self, key: &str, secret: &str) {
        let at = self.at(key);
        self.state().entries.insert(at, secret.to_string());
    }

    pub(crate) fn drop_entry(&self, key: &str) {
        let at = self.at(key);
        self.state().entries.remove(&at);
    }

    /// How often the system asked the person.
    pub(crate) fn questions(&self) -> usize {
        self.state().questions
    }

    /// Whether the program may use the entry `key`: the system asks the person when it has to.
    fn admits(&self, key: &str) -> Result<(), KeyringError> {
        let at = self.at(key);
        let mut state = self.state();
        if !state.is_locked && !state.foreign.contains(&at) {
            return Ok(());
        }
        if self.is_quiet {
            return Err(KeyringError::NotAsked);
        }
        state.questions += 1;
        match state.person {
            Person::Allows => {
                state.is_locked = false;
                state.foreign.remove(&at);
                Ok(())
            }
            Person::AllowsOnce => Ok(()),
            Person::Refuses => Err(KeyringError::Denied),
            Person::Closes => Err(KeyringError::Closed),
            Person::Mistypes => Err(KeyringError::WrongPassword),
        }
    }

    /// The services of a real run of the program, behind a closed gate.
    pub(crate) fn services(&self, home: &Path) -> Services {
        let mac = self.clone();
        let maker: Maker = Arc::new(move |gate, dir, entry| {
            let keyring = |service: &'static str, is_quiet: bool| -> Arc<dyn KeyringStore> {
                let gated = GatedKeyring::new(Mac { is_quiet, ..mac.of(service) }, gate.clone());
                gate.for_this_session(if is_quiet { Arc::new(gated) } else { Arc::new(gated.opening_for("a workspace action")) })
            };
            let (proven, owner) = (Proven::default(), azproxy::keychain::OWNER_SERVICE);
            let with_copy = |keyring, service| WithCopy::new(keyring, service, dir.to_path_buf(), proven.clone());
            Services {
                sample_dns: None,
                keyring: with_copy(OfAccount::new(keyring(SHARED, false), entry), SHARED),
                timer_keyring: OfAccount::new(keyring(SHARED, true), entry),
                owner_keyring: with_copy(keyring(owner, false), owner),
                timer_owner: keyring(owner, true),
                gate: gate.clone(),
                proven: proven.clone(),
                ..Services::sample()
            }
        });
        Services { maker: Some(maker.clone()), ..maker(&KeyringGate::closed(), home, ACCOUNT_KEY_NAME) }
    }

    /// The program as it starts for a person.
    pub(crate) fn start(&self, home: &TempDir) -> Ws {
        Ws::open(home.path().to_path_buf(), self.services(home.path()))
    }
}

impl KeyringStore for Mac {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        if !self.state().is_locked && self.peek(key).is_none() {
            return Ok(None);
        }
        self.admits(key)?;
        Ok(self.peek(key))
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.admits(key)?;
        self.put(key, secret);
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        if self.peek(key).is_some() {
            self.admits(key)?;
            if !self.state().holds_on {
                self.drop_entry(key);
            }
        }
        if self.state().complains {
            return Err(KeyringError::Failed(String::from("the note beside the key could not be removed")));
        }
        Ok(())
    }

    fn remake(&self, key: &str, _secret: &str, _how: Remake) -> Result<(), KeyringError> {
        self.admits(key)?;
        let does = self.state().meanwhile.take();
        if let Some(does) = does {
            does();
        }
        Ok(())
    }
}

/// The page that signs in, and every text on it.
pub(crate) fn page(ws: &Ws) -> (Dom, Vec<String>) {
    let dom = crate::ws_login_ui::screen(ws, &RefAny::new(()));
    let said = texts(std::slice::from_ref(&dom));
    (dom, said)
}

pub(crate) fn texts(doms: &[Dom]) -> Vec<String> {
    fn walk(dom: &Dom, out: &mut Vec<String>) {
        out.extend(dom.root.node_type.get_text().into_option().map(|text| text.as_str().to_string()));
        dom.children.as_slice().iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    doms.iter().for_each(|dom| walk(dom, &mut out));
    out
}

/// A press whose work has begun and not ended.
pub(crate) fn begin(ws: &mut Ws, act: Act) -> Option<WsJob> {
    reduce(ws, act).into_iter().find_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None })
}

/// The answer of `job` arrives, as `ws_jobs::on_result` puts it into the window; the work that follows it.
pub(crate) fn arrives(ws: &mut Ws, job: WsJob) -> Option<WsJob> {
    let turn = ws.turn;
    let answer = crate::ws_jobs::run(job, &ws.limits.clone());
    crate::ws_jobs::answered(ws, Some(turn), answer).jobs.into_iter().next()
}
