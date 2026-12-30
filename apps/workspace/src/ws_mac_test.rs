//! A Mac for the tests of the sign-in: a keychain that plays every answer of the system, the window of a real run on it, and what the
//! page says. It outlives the runs of the program.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use azul::{
    biometric::BiometricResult,
    prelude::{Dom, RefAny},
};
use azul_storage::{
    keyring::{GatedKeyring, KeyringError, KeyringGate, KeyringStore, Remake},
    testing::TempDir,
};

use crate::{
    ws::{Maker, Services, Ws},
    ws_actions::{reduce, Act, Effect},
    ws_jobs::WsJob,
    ws_key_records::Records,
    ws_keystore::{OfAccount, Owner},
    ws_old_keys::Unnamed,
    ws_person::SystemCheck,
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

/// What the person does with the dialog that this program opens before it uses a key ([`SystemCheck`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AtDialog {
    /// The finger, or the password of the computer.
    #[default]
    ShowsHimself,
    Closes,
    /// Another finger, another password.
    IsAnother,
    /// Goes away, and the dialog stays open.
    Leaves,
    /// Nobody can be asked: a computer without a password.
    CannotBeAsked,
    /// The question does not work: a broken reader.
    IsBroken,
}

/// Somebody sits at the computer and answers each dialog as `does` says, as long as the window is there.
fn sits_there(mut does: impl FnMut() -> AtDialog + Send + 'static) -> Arc<SystemCheck> {
    let system = Arc::new(SystemCheck::default());
    let seen = Arc::downgrade(&system);
    std::thread::spawn(move || {
        while let Some(system) = seen.upgrade() {
            if system.is_open() {
                match does() {
                    AtDialog::ShowsHimself => system.answered(BiometricResult::Authenticated),
                    AtDialog::Closes => system.answered(BiometricResult::Cancelled),
                    AtDialog::IsAnother => system.answered(BiometricResult::Failed),
                    AtDialog::CannotBeAsked => system.answered(BiometricResult::Unavailable),
                    AtDialog::IsBroken => system.answered(BiometricResult::Error),
                    AtDialog::Leaves => {}
                }
            }
            drop(system);
            std::thread::sleep(Duration::from_micros(200));
        }
    });
    system
}

/// The person whose computer it is: he answers each dialog with his finger.
pub(crate) fn somebody() -> Arc<SystemCheck> {
    sits_there(|| AtDialog::ShowsHimself)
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
    /// An entry that goes with an error, and from then on every question about an entry gets one too.
    breaks_down: bool,
    is_down: bool,
    questions: usize,
    at_dialog: AtDialog,
    /// How often the dialog of this program was answered.
    dialogs: usize,
    /// The program has a signature that lets it bind an entry to the person.
    is_signed: bool,
    /// The entries that the system hands out only to the person, each time.
    bound: BTreeSet<(String, String)>,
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

    /// The same keychain, read so that the system asks nobody.
    pub(crate) fn quiet(&self) -> Mac {
        Mac { is_quiet: true, ..self.clone() }
    }

    pub(crate) fn person(&self, person: Person) {
        self.state().person = person;
    }

    pub(crate) fn at_dialog(&self, does: AtDialog) {
        self.state().at_dialog = does;
    }

    /// The program is a signed one from now on: it can bind a key to the person.
    pub(crate) fn is_signed(&self) {
        self.state().is_signed = true;
    }

    /// How often the dialog of this program was answered.
    pub(crate) fn dialogs(&self) -> usize {
        self.state().dialogs
    }

    /// The person at this computer ([`Mac::at_dialog`]).
    fn person_there(&self) -> Arc<SystemCheck> {
        let mac = self.clone();
        sits_there(move || {
            let mut state = mac.state();
            match state.at_dialog {
                AtDialog::Leaves => {}
                AtDialog::ShowsHimself | AtDialog::Closes | AtDialog::IsAnother | AtDialog::CannotBeAsked | AtDialog::IsBroken => state.dialogs += 1,
            }
            state.at_dialog
        })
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

    /// The next removal of an entry takes it, says an error, and then the keychain answers nobody.
    pub(crate) fn breaks_down(&self) {
        self.state().breaks_down = true;
    }

    /// The keychain answers again.
    pub(crate) fn is_up(&self) {
        let mut state = self.state();
        (state.breaks_down, state.is_down) = (false, false);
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
        if !state.is_locked && !state.foreign.contains(&at) && !state.bound.contains(&at) {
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
        let (mac, person) = (self.clone(), self.person_there());
        let records = Records { azproxy: Some(home.join("proxy")), azci: Some(home.join("azci")) };
        let maker: Maker = Arc::new(move |gate, dir, owner| {
            let keyring = |service: &'static str, is_quiet: bool| -> Arc<dyn KeyringStore> {
                Arc::new(GatedKeyring::new(Mac { is_quiet, ..mac.of(service) }, gate.clone()).of_this_session())
            };
            let (proven, pages) = (Proven::default(), azproxy::keychain::OWNER_SERVICE);
            let (asking, quiet) = (keyring(SHARED, false), keyring(SHARED, true));
            let with_copy = |keyring, service| WithCopy::new(keyring, service, dir.to_path_buf(), proven.clone());
            Services {
                sample_dns: None,
                keyring: with_copy(OfAccount::new(asking.clone(), quiet.clone(), owner), SHARED),
                timer_keyring: OfAccount::new(quiet.clone(), quiet.clone(), owner),
                owner_keyring: with_copy(keyring(pages, false), pages),
                timer_owner: keyring(pages, true),
                unnamed: Some(Unnamed { asking, quiet, gate: gate.clone(), records: records.clone() }),
                gate: gate.clone(),
                proven: proven.clone(),
                secrets: crate::ws_secrets::SecretServices { system: Some(person.clone()), ..crate::ws_secrets::SecretServices::sample() },
                ..Services::sample()
            }
        });
        Services { maker: Some(maker.clone()), ..maker(&KeyringGate::closed(), home, &Owner::not_yet()) }
    }

    /// The program as it starts for a person.
    pub(crate) fn start(&self, home: &TempDir) -> Ws {
        Ws::open(home.path().to_path_buf(), self.services(home.path()))
    }
}

impl KeyringStore for Mac {
    fn could_be_bound(&self, key: &str) -> bool {
        let at = self.at(key);
        let state = self.state();
        state.is_signed && !state.bound.contains(&at)
    }

    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        if self.state().is_down {
            return Err(KeyringError::Unavailable);
        }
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
        let mut state = self.state();
        if state.breaks_down {
            state.is_down = true;
            return Err(KeyringError::Unavailable);
        }
        if state.complains {
            return Err(KeyringError::Failed(String::from("the note beside the key could not be removed")));
        }
        Ok(())
    }

    fn remake(&self, key: &str, _secret: &str, how: Remake) -> Result<(), KeyringError> {
        self.admits(key)?;
        if how.is_bound {
            let at = self.at(key);
            self.state().bound.insert(at);
        }
        let does = self.state().meanwhile.take();
        if let Some(does) = does {
            does();
        }
        Ok(())
    }
}

/// Whether the next start of the program on this computer begins with the page that signs in.
pub(crate) fn next_start_asks(mac: &Mac, home: &TempDir) -> bool {
    mac.start(home).login.shown()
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
