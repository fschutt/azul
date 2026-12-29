//! The OS keyring as the storage layer sees it: one secret text per entry name ([`config::
//! keyring_key`](crate::config::keyring_key) for a drive), read and written BLOCKING, from any
//! thread. The apps' keyring is azul's (`AzulKeyring` of azlin-storage-azul: the same entries
//! `CallbackInfo::keyring_*` reads and writes on the UI thread), the tests' a map
//! ([`MemoryKeyring`], feature `testing`).
//!
//! What a worker thread needs it for: an Azlin drive's session is re-read before its drive token
//! is spent (another process may have spent it already) and written before anything else uses
//! the new one; azlin-cloud-kit does both under a lock every process shares. Nothing here logs a
//! secret or puts one in `Debug` output.

use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use zeroize::Zeroizing;

pub use crate::footprint::{Allow, Protection};

/// Why the keyring could not help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringError {
    /// The app has not opened its keyring gate yet ([`KeyringGate`]): nothing the person did needs
    /// the keyring so far, so no operation reached it. Not the system's answer: no prompt was
    /// shown, no entry was read.
    Deferred,
    /// The system refused: a rule of it, or the person who said no where the system does not tell which.
    Denied,
    /// The system would have to ask the person, and nobody was asked: a quiet operation.
    NotAsked,
    /// The person closed the question of the system, or said no to it.
    Closed,
    /// The person answered the question, and the password or the finger was not accepted. The login keychain of a Mac gives this
    /// answer for a program it does not let in, too.
    WrongPassword,
    /// Too many wrong answers: the system asks nobody for a while.
    LockedOut,
    /// There is no keyring on this system (none installed, none running).
    Unavailable,
    /// The keyring failed: why (locked, an I/O error, an answer that is no text).
    Failed(String),
}

impl fmt::Display for KeyringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyringError::Deferred => f.write_str(
                "the keyring is not opened yet (it opens with the first action that needs it)",
            ),
            KeyringError::Denied => f.write_str("the keyring refused (the prompt was declined)"),
            KeyringError::NotAsked => f.write_str("the keyring would have to ask, and nobody was asked"),
            KeyringError::Closed => f.write_str("the question of the keyring was closed or declined"),
            KeyringError::WrongPassword => f.write_str("the keyring did not accept the password"),
            KeyringError::LockedOut => f.write_str("the keyring is locked after too many wrong answers"),
            KeyringError::Unavailable => f.write_str("no keyring is available on this system"),
            KeyringError::Failed(why) => write!(f, "the keyring failed: {why}"),
        }
    }
}

impl std::error::Error for KeyringError {}

/// Which keyring service an app's entries live in (azul's `KeyringNamespace`): an app sees
/// only the entries of the namespaces it names. The Azlin apps (AzDrive, AzMail, the bridge,
/// the CLI) share theirs - the drive sessions, the S3 credentials, the open checkouts - in
/// [`KeyringNamespace::azlin_shared`]; any other app keeps its own ([`KeyringNamespace::app`],
/// its app id), so a program built on azul does not read them by accident.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyringNamespace(String);

impl KeyringNamespace {
    /// The name of the entries the Azlin apps share ([`crate::keyring_places`] says in which service each of them is).
    pub const AZLIN_SHARED: &'static str = crate::keyring_places::OTHERS;

    /// The entries every Azlin app reads and writes.
    #[must_use]
    pub fn azlin_shared() -> Self {
        KeyringNamespace(Self::AZLIN_SHARED.to_string())
    }

    /// The app's own namespace: its app id, which azul fills in.
    #[must_use]
    pub fn app() -> Self {
        KeyringNamespace(String::new())
    }

    /// The namespace `service` (reverse-DNS, `org.example.Editor`); a blank one is the app's own.
    #[must_use]
    pub fn named(service: &str) -> Self {
        KeyringNamespace(service.trim().to_string())
    }

    /// The service name; empty for the app's own namespace.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How an entry is made anew ([`KeyringStore::remake`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Remake {
    /// The person confirms from now on that it is read. A system deletes such an entry when the password of the computer is taken away, and
    /// it does not go to a new computer: only for a key that can be brought back.
    pub is_bound: bool,
    /// The caller read the entry a moment ago, with a question of the system.
    pub is_just_read: bool,
}

/// The keyring: one secret text per entry name. Blocking: call it from a worker thread, never
/// from a UI callback (a read may wait for the system's unlock prompt).
pub trait KeyringStore: Send + Sync {
    /// The text under `key`; `None` when there is no such entry.
    ///
    /// # Errors
    ///
    /// When the keyring cannot be read.
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError>;

    /// Stores `secret` under `key`, replacing what was there.
    ///
    /// # Errors
    ///
    /// When the keyring does not take it.
    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError>;

    /// Removes the entry `key` (an entry that is not there is no error).
    ///
    /// # Errors
    ///
    /// When the keyring cannot remove it.
    fn delete(&self, key: &str) -> Result<(), KeyringError>;

    /// What the person calls what the entry `key` holds, for the system's list and its question about it, and `reason`: why it is
    /// read, for the sheet of a system that shows the program's own words ("sign in to ..."). Counts from the next operation on.
    fn called(&self, _key: &str, _name: &str, _reason: &str) {}

    /// Makes the entry `key`, which holds `secret` (the caller has just read it, so the system asks nothing), anew: with the name of
    /// [`KeyringStore::called`], as an entry of this program, and bound to the person when `how` says so. At no moment is it nowhere. A
    /// store without names does nothing.
    ///
    /// # Errors
    ///
    /// When the keyring does not take it: the entry or a copy of it is there.
    fn remake(&self, _key: &str, _secret: &str, _how: Remake) -> Result<(), KeyringError> {
        Ok(())
    }

    /// Whether the system could bind the entry `key` to the person (Touch ID, the password of the computer) and has not.
    fn could_be_bound(&self, _key: &str) -> bool {
        false
    }

    /// What keeps the entries safe from the other programs of this device
    /// ([`Protection`]). A store that keeps nothing on disk (a test's) is
    /// [`Protection::Memory`], which is the default; every store that does keep entries says
    /// what it is (`footprint_gate` reads for that).
    fn protection(&self) -> Protection {
        Protection::Memory
    }

    /// Holds the entry `key` while the caller reads it, decides and writes it back (a member key
    /// made when there is none, a pin added to it): one holder at a time among the threads of this
    /// process, and - where the store knows the folder of the locks every process of the user
    /// shares - in every process, so two windows or two apps enrolling at once do not make two
    /// member keys (AZ-K19). The default holds in this process only.
    ///
    /// # Errors
    ///
    /// When the entry stays held by someone else for [`ENTRY_LOCK_WAIT`], or its lock cannot be
    /// taken.
    fn hold(&self, key: &str) -> Result<crate::lock::HeldLock, KeyringError> {
        crate::lock::in_process(key, ENTRY_LOCK_WAIT)
            .map_err(|e| KeyringError::Failed(e.to_string()))
    }
}

/// Whether an app may touch the system keyring yet.
///
/// One gate per app. It is made closed at the app's root and cloned into everything that holds a
/// keyring. The clones share one state.
///
/// A normal start of an app does no keyring operation at all: no read, no write, no delete, no
/// quiet read. The keychain asks the person for a password on the first one, and nobody has asked
/// for anything yet. The gate guarantees it. Every keyring an app reaches the system through is a
/// [`GatedKeyring`] over this gate, and a closed gate answers [`KeyringError::Deferred`] without
/// calling the system.
///
/// The app opens the gate ([`KeyringGate::open`]) from the person's first action that needs a
/// credential: Unlock, Sync now, a drive added, a payment claimed. Opening is idempotent. Only the
/// first call answers `true`, and that caller starts the background work that waited for the
/// keyring.
///
/// A sign-out closes the gate ([`KeyringGate::close`]) and ends its session. From then on only an
/// explicit [`KeyringGate::open`] (the press of "Sign in") opens it: a keyring that opens the gate
/// by itself ([`GatedKeyring::opening_for`]) does so before the first close and never after one, so a
/// job that is still running cannot open it. A keyring of one session ([`KeyringGate::for_this_session`])
/// stays shut for good once its session ended, also after the next sign-in.
///
/// Somebody may leave while his work runs ([`KeyringGate::leave`]): then the keyrings of his session that were made for work
/// ([`GatedKeyring::of_this_session`]) go on, and give out everything but the key of the account, until [`KeyringGate::work_is_over`].
/// For everybody else the gate is closed.
///
/// An app that asks who the person is before it opens anything uses [`KeyringGate::open_for_proof`] at the press: until
/// [`KeyringGate::proven`] only the keyrings behind [`KeyringGate::for_proof`] go through, which are those of the question. Example: at a
/// locked window somebody presses "Log in" and does not know the password of the computer. Nothing but the question has read the keyring.
///
/// The system is asked once for an entry whose content never changes while a program runs
/// ([`crate::keyring_places::is_steady`]: the account key, an SSH key): its question comes once, not at each use. What it gave
/// is kept in the memory of this program until the gate closes.
///
/// The counts are for tests and diagnostics. [`KeyringGate::refused`] counts what a closed gate
/// turned away. An app that works as designed has none: it never asks before the person acts.
/// [`KeyringGate::admitted`] counts what an open gate let through.
#[derive(Clone, Debug)]
pub struct KeyringGate {
    state: Arc<GateState>,
    serves: Serves,
}

/// Whom the keyrings behind a [`KeyringGate`] serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Serves {
    /// The person who opened the gate.
    Person,
    /// The question who that is ([`KeyringGate::for_proof`]).
    Proof,
}

/// What became of the question who the person is ([`KeyringGate::proven`]).
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterProof {
    /// The gate is open.
    Opened,
    /// The gate was closed since the question was put: the answer comes too late, and the gate stays closed.
    TooLate,
}

#[derive(Debug, Default)]
struct GateState {
    door: Mutex<Door>,
    /// The entries the system is not asked for again, in the session of [`Door::session`].
    known: Known,
    refused: AtomicUsize,
    admitted: AtomicUsize,
}

/// Entries and what they hold; never printed.
#[derive(Default)]
struct Known(Mutex<BTreeMap<String, Zeroizing<String>>>);

impl fmt::Debug for Known {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Known(..)")
    }
}

/// How far a gate is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stands {
    #[default]
    Shut,
    /// This action needs to know who the person is, and there is no answer yet.
    ForProof(&'static str),
    /// This action opened it.
    Open(&'static str),
}

/// What decides an operation, read and changed as one.
#[derive(Debug, Default)]
struct Door {
    stands: Stands,
    /// Raised by every close.
    session: u64,
    /// The last change was a close: only [`KeyringGate::open`] or [`KeyringGate::proven`] opens the gate again.
    ended: bool,
    /// The sessions whose person left while his work ran.
    at_work: Vec<u64>,
}

/// What the gate decides about an operation of a keyring of one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// The gate is open, and this is its session.
    Person,
    /// The person left, and his work goes on.
    Work,
    No,
}

/// One session of a [`KeyringGate`]: from its start, or from a close, to the next close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateSession(u64);

impl KeyringGate {
    /// A closed gate: the state of an app at its start.
    #[must_use]
    pub fn closed() -> KeyringGate {
        KeyringGate {
            state: Arc::new(GateState::default()),
            serves: Serves::Person,
        }
    }

    /// A gate that is open from the start, for a program whose whole run is one explicit action
    /// (a command line tool the person typed, a test): `why` names the action.
    #[must_use]
    pub fn opened_for(why: &'static str) -> KeyringGate {
        let gate = KeyringGate::closed();
        gate.open(why);
        gate
    }

    /// Opens the gate, from the person's action `why` (a short name for diagnostics: "unlock",
    /// "add drive"). Answers `true` for the call that opened it and `false` for every later one:
    /// the caller that sees `true` starts the background work that waited. While the person is asked who
    /// they are ([`KeyringGate::open_for_proof`]) it opens nothing: only their answer does.
    pub fn open(&self, why: &'static str) -> bool {
        let mut door = self.door();
        match door.stands {
            Stands::ForProof(_) | Stands::Open(_) => false,
            Stands::Shut => {
                door.stands = Stands::Open(why);
                door.ended = false;
                true
            }
        }
    }

    /// The person's action `why` needs to know who they are: until [`KeyringGate::proven`] only the keyrings behind
    /// [`KeyringGate::for_proof`] go through, and for all others the gate is as closed as before. An open gate stays open.
    pub fn open_for_proof(&self, why: &'static str) {
        let mut door = self.door();
        match door.stands {
            Stands::Shut | Stands::ForProof(_) => door.stands = Stands::ForProof(why),
            Stands::Open(_) => {}
        }
    }

    /// This gate for the keyrings of the work that finds out who the person is. They never open it.
    #[must_use]
    pub fn for_proof(&self) -> KeyringGate {
        KeyringGate {
            state: self.state.clone(),
            serves: Serves::Proof,
        }
    }

    /// The person showed who they are: the gate opens for everything, unless it was closed since the question was put.
    pub fn proven(&self) -> AfterProof {
        let mut door = self.door();
        match door.stands {
            Stands::Shut => AfterProof::TooLate,
            Stands::Open(_) => AfterProof::Opened,
            Stands::ForProof(why) => {
                door.stands = Stands::Open(why);
                door.ended = false;
                AfterProof::Opened
            }
        }
    }

    /// Opens the gate for an operation that opens it by itself: not after a close, and not while the person is asked who they are.
    fn open_unless_ended(&self, why: &'static str) {
        let mut door = self.door();
        if door.stands == Stands::Shut && !door.ended && self.serves == Serves::Person {
            door.stands = Stands::Open(why);
        }
    }

    /// Whether the keyrings behind this gate go through while it stands as `door` says.
    fn lets(&self, door: &Door) -> bool {
        match (door.stands, self.serves) {
            (Stands::Open(_), Serves::Person | Serves::Proof) | (Stands::ForProof(_), Serves::Proof) => true,
            (Stands::Shut, Serves::Person | Serves::Proof) | (Stands::ForProof(_), Serves::Person) => false,
        }
    }

    /// The same, as it stands now.
    fn lets_now(&self) -> bool {
        let door = self.door();
        self.lets(&door)
    }

    fn door(&self) -> std::sync::MutexGuard<'_, Door> {
        self.state.door.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Closes the gate (on sign-out or session expiry), refusing later keyring operations until
    /// another explicit action calls [`KeyringGate::open`], and ends the session: the keyrings of
    /// [`KeyringGate::for_this_session`] made before stay shut for good. An operation that is inside
    /// the system at this moment ends there; what it read is not handed out by a keyring of the
    /// ended session. Answers `true` when this call closed an open gate and `false` when it was
    /// already closed (the session ends in both cases).
    pub fn close(&self) -> bool {
        self.end(false)
    }

    /// The person is not here any more, and his work goes on: the gate closes as with [`KeyringGate::close`], and the keyrings that belong to
    /// the session ([`GatedKeyring::of_this_session`]) still work for what runs, but never give out the key of an account
    /// ([`crate::keyring_places::is_account_key`]). A gate that was closed has no work.
    pub fn leave(&self) -> bool {
        self.end(true)
    }

    /// The work of everybody who left ([`KeyringGate::leave`]) is over: their keyrings are shut for good.
    pub fn work_is_over(&self) {
        self.door().at_work.clear();
    }

    fn end(&self, works_on: bool) -> bool {
        let mut door = self.door();
        let was_open = match std::mem::take(&mut door.stands) {
            Stands::Open(_) => true,
            Stands::Shut | Stands::ForProof(_) => false,
        };
        if works_on && was_open {
            let session = door.session;
            door.at_work.push(session);
        }
        door.session = door.session.wrapping_add(1);
        door.ended = true;
        // under the door: nothing of the ended session is put in after this
        self.known_entries().clear();
        was_open
    }

    /// Whether an operation on `key` of a keyring that belongs to `session` goes through now.
    fn pass(&self, session: GateSession, key: &str) -> Pass {
        let door = self.door();
        if door.session == session.0 {
            return if self.lets(&door) { Pass::Person } else { Pass::No };
        }
        if door.at_work.contains(&session.0) && !crate::keyring_places::is_account_key(key) { Pass::Work } else { Pass::No }
    }

    /// The next read of `key` asks the system again, also when it was read in this session: for a moment in which the person has to
    /// show anew who it is.
    pub fn forget(&self, key: &str) {
        self.known_entries().remove(key);
    }

    fn known_entries(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Zeroizing<String>>> {
        self.state.known.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keeps what the system said about the steady entry `key`, in the session it was asked in.
    fn know(&self, session: GateSession, key: &str, secret: Option<&str>) {
        if !crate::keyring_places::is_steady(key) {
            return;
        }
        let door = self.door();
        if door.session == session.0 {
            match secret {
                Some(secret) => self.known_entries().insert(key.to_string(), Zeroizing::new(secret.to_string())),
                None => self.known_entries().remove(key),
            };
        }
    }

    /// The session that runs now.
    #[must_use]
    pub fn session(&self) -> GateSession {
        GateSession(self.door().session)
    }

    /// `keyring` for the work of the session that runs now: what a job is given, and what the
    /// services made at a sign-in hold. Once the session ended ([`KeyringGate::close`]) every
    /// operation answers [`KeyringError::Deferred`] and opens nothing, also when somebody has
    /// signed in again since. `keyring` is one behind this gate.
    #[must_use]
    pub fn for_this_session(&self, keyring: Arc<dyn KeyringStore>) -> Arc<dyn KeyringStore> {
        Arc::new(SessionKeyring {
            inner: keyring,
            gate: self.clone(),
            session: self.session(),
        })
    }

    /// Whether the gate is open. While the person is asked who they are it is not.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.opened_by().is_some()
    }

    /// The action that opened the gate (`None` while it is closed).
    #[must_use]
    pub fn opened_by(&self) -> Option<&'static str> {
        match self.door().stands {
            Stands::Open(why) => Some(why),
            Stands::Shut | Stands::ForProof(_) => None,
        }
    }

    /// How many operations the closed gate turned away.
    #[must_use]
    pub fn refused(&self) -> usize {
        self.state.refused.load(Ordering::SeqCst)
    }

    /// How many operations the open gate let through.
    #[must_use]
    pub fn admitted(&self) -> usize {
        self.state.admitted.load(Ordering::SeqCst)
    }

    /// Counts and decides one operation `op` (`get`, `set`, `delete`).
    ///
    /// # Errors
    ///
    /// [`KeyringError::Deferred`] while the gate is closed.
    pub fn admit(&self, op: &str) -> Result<(), KeyringError> {
        if self.lets_now() {
            self.state.admitted.fetch_add(1, Ordering::SeqCst);
            return Ok(());
        }
        Err(self.turn_away(op))
    }

    /// Counts and says one operation that is turned away.
    fn turn_away(&self, op: &str) -> KeyringError {
        let before = self.state.refused.fetch_add(1, Ordering::SeqCst);
        // The first few say where the app asked too early; a loop of them says it once.
        if before < REFUSALS_SAID {
            eprintln!(
                "[keyring] {op} turned away: no action of the person has opened the keyring yet"
            );
        }
        KeyringError::Deferred
    }
}

/// How many turned-away operations are said on stderr.
const REFUSALS_SAID: usize = 3;

/// A keyring behind a [`KeyringGate`]: every `get`, `set` and `delete` asks the gate first, and a
/// closed one answers [`KeyringError::Deferred`] without calling `inner`. The system's keyring is
/// never reachable in any other way.
pub struct GatedKeyring<K> {
    inner: K,
    gate: KeyringGate,
    /// The person's action this keyring serves: its first operation opens the gate.
    opens: Option<&'static str>,
    /// The session it belongs to; `None`: whichever runs.
    session: Option<GateSession>,
}

impl<K> GatedKeyring<K> {
    /// `inner` behind `gate`. It never opens the gate: it is the keyring of work that runs by
    /// itself (a timer, a retry), which waits until the person opened it.
    #[must_use]
    pub fn new(inner: K, gate: KeyringGate) -> Self {
        GatedKeyring {
            inner,
            gate,
            opens: None,
            session: None,
        }
    }

    /// This keyring as the one of what the person does: its first operation IS the person's action
    /// `why` reaching for a credential, so it opens the gate (once; later ones change nothing). A gate
    /// that was closed by a sign-out stays closed: only [`KeyringGate::open`] opens that one.
    /// Work that runs by itself must never hold this one.
    #[must_use]
    pub fn opening_for(mut self, why: &'static str) -> Self {
        self.opens = Some(why);
        self
    }

    /// This keyring as one of the session that runs now: once that ended it answers [`KeyringError::Deferred`], also when somebody has
    /// signed in again since; the work of somebody who left goes on with it ([`KeyringGate::leave`]).
    #[must_use]
    pub fn of_this_session(mut self) -> Self {
        self.session = Some(self.gate.session());
        self
    }

    /// Decides the operation `op` on `key`, and says for whom it goes through.
    fn admit(&self, op: &str, key: &str) -> Result<Pass, KeyringError> {
        let Some(session) = self.session else {
            self.open_first();
            return self.gate.admit(op).map(|()| Pass::Person);
        };
        if self.gate.session() == session {
            self.open_first();
        }
        match self.gate.pass(session, key) {
            Pass::No => Err(self.gate.turn_away(op)),
            pass @ (Pass::Person | Pass::Work) => {
                self.gate.state.admitted.fetch_add(1, Ordering::SeqCst);
                Ok(pass)
            }
        }
    }

    /// The session whose memory an operation of this keyring uses: its own, else the one that runs now.
    fn own_session(&self) -> GateSession {
        self.session.unwrap_or_else(|| self.gate.session())
    }

    fn open_first(&self) {
        if let Some(why) = self.opens {
            self.gate.open_unless_ended(why);
        }
    }

    /// Whether what was read for a keyring of a session may still be handed out: the session may have ended while the system asked.
    fn still(&self, op: &str, key: &str) -> Result<(), KeyringError> {
        match self.session.map(|session| self.gate.pass(session, key)) {
            None | Some(Pass::Person | Pass::Work) => Ok(()),
            Some(Pass::No) => Err(self.gate.turn_away(op)),
        }
    }

    /// The gate this keyring asks.
    #[must_use]
    pub fn gate(&self) -> &KeyringGate {
        &self.gate
    }

    /// The keyring behind the gate: for what the gate does not decide (its namespace, whether it
    /// is quiet). Its operations are not reachable from here without the gate: a caller that
    /// holds it already has the key to the system.
    #[must_use]
    pub fn inner(&self) -> &K {
        &self.inner
    }
}

impl<K> fmt::Debug for GatedKeyring<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatedKeyring")
            .field("open", &self.gate.is_open())
            .finish_non_exhaustive()
    }
}

impl<K: KeyringStore> KeyringStore for GatedKeyring<K> {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let session = self.own_session();
        match self.admit("get", key)? {
            Pass::Person => {
                if let Some(known) = self.gate.known_entries().get(key) {
                    return Ok(Some(known.to_string()));
                }
            }
            Pass::Work | Pass::No => {}
        }
        let found = self.inner.get(key)?;
        self.still("get", key)?;
        self.gate.know(session, key, found.as_deref());
        Ok(found)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        let session = self.own_session();
        let _pass = self.admit("set", key)?;
        // what a write that fails leaves in the system is asked for again
        self.gate.forget(key);
        let kept = self.inner.set(key, secret);
        // also by the session that runs now, when this is the work of one before: it may have read the old value meanwhile
        self.gate.forget(key);
        kept?;
        self.gate.know(session, key, Some(secret));
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        let _pass = self.admit("delete", key)?;
        self.gate.forget(key);
        let gone = self.inner.delete(key);
        self.gate.forget(key);
        gone
    }

    fn called(&self, key: &str, name: &str, reason: &str) {
        self.inner.called(key, name, reason);
    }

    fn remake(&self, key: &str, secret: &str, how: Remake) -> Result<(), KeyringError> {
        let _pass = self.admit("set", key)?;
        self.inner.remake(key, secret, how)
    }

    fn could_be_bound(&self, key: &str) -> bool {
        self.gate.lets_now() && self.still("get", key).is_ok() && self.inner.could_be_bound(key)
    }

    fn protection(&self) -> Protection {
        self.inner.protection()
    }

    fn hold(&self, key: &str) -> Result<crate::lock::HeldLock, KeyringError> {
        // A hold is a lock file of this user, not an operation on the system's keyring.
        self.inner.hold(key)
    }
}

/// A keyring of one session of a gate ([`KeyringGate::for_this_session`]).
struct SessionKeyring {
    inner: Arc<dyn KeyringStore>,
    gate: KeyringGate,
    session: GateSession,
}

impl SessionKeyring {
    fn check(&self, op: &str) -> Result<(), KeyringError> {
        if self.gate.session() == self.session {
            Ok(())
        } else {
            Err(self.gate.turn_away(op))
        }
    }
}

impl KeyringStore for SessionKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.check("get")?;
        let answer = self.inner.get(key);
        // the session may have ended while the system asked the person
        self.check("get")?;
        answer
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.check("set")?;
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.check("delete")?;
        self.inner.delete(key)
    }

    fn called(&self, key: &str, name: &str, reason: &str) {
        self.inner.called(key, name, reason);
    }

    fn remake(&self, key: &str, secret: &str, how: Remake) -> Result<(), KeyringError> {
        self.check("set")?;
        self.inner.remake(key, secret, how)
    }

    fn could_be_bound(&self, key: &str) -> bool {
        self.check("get").is_ok() && self.inner.could_be_bound(key)
    }

    fn protection(&self) -> Protection {
        self.inner.protection()
    }

    fn hold(&self, key: &str) -> Result<crate::lock::HeldLock, KeyringError> {
        self.inner.hold(key)
    }
}

/// Holds the entry `key` of `service` in every process of this user: the lock that the apps' keyring of the same service takes, for
/// a [`KeyringStore::hold`] of a keyring that is reached another way.
///
/// # Errors
///
/// As [`KeyringStore::hold`].
pub fn hold_entry_of(service: &str, key: &str) -> Result<crate::lock::HeldLock, KeyringError> {
    use crate::lock;
    match lock::user_config_dir() {
        Some(config) => lock::LockDir::new(lock::keyring_lock_root(&config).join(lock::namespace_folder(service))).lock(key, ENTRY_LOCK_WAIT),
        None => lock::in_process(key, ENTRY_LOCK_WAIT),
    }
    .map_err(|e| KeyringError::Failed(e.to_string()))
}

/// How long a holder of a keyring entry ([`KeyringStore::hold`]) waits for another: the entries
/// changed in several steps are changed in a blink, not across a network call.
pub const ENTRY_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether a keyring read may ask the user (the system's unlock or "allow" dialog, Touch ID).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asking {
    /// The user asked for what the read serves (opened a drive, chose "Unlock").
    User,
    /// Background work (a start, a timer): a keyring that never asks (azul's quiet ops) answers
    /// [`KeyringError::Denied`] where it would have had to.
    Never,
}

/// Reads `keys` one after the other, each once, and answers each (in order). Asking the user,
/// their first refusal ends the round: the entries after it answer [`KeyringError::Denied`]
/// unread, so one "No" is never followed by one more prompt per entry. A quiet round (`keyring`
/// never asks) reads every entry: one that would need the user does not hold back the rest.
pub fn read_entries(
    keyring: &dyn KeyringStore,
    keys: &[String],
    asking: Asking,
) -> Vec<(String, Result<Option<String>, KeyringError>)> {
    let mut refused = false;
    keys.iter()
        .map(|key| {
            let answer = if refused {
                Err(KeyringError::Denied)
            } else {
                keyring.get(key)
            };
            if asking == Asking::User && answer == Err(KeyringError::Denied) {
                refused = true;
            }
            (key.clone(), answer)
        })
        .collect()
}

/// A keyring in a map, for tests: what every clone of an `Arc` of it shares. `Debug` shows the
/// entry names, never a text.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct MemoryKeyring {
    entries: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
}

#[cfg(any(test, feature = "testing"))]
impl MemoryKeyring {
    /// An empty keyring.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The names of the entries (never a text), in order: what a test that looks for the
    /// traces of a drive walks.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.entries().keys().cloned().collect()
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<String, String>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(any(test, feature = "testing"))]
impl fmt::Debug for MemoryKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<String> = self.entries().keys().cloned().collect();
        f.debug_struct("MemoryKeyring")
            .field("entries", &names)
            .finish()
    }
}

#[cfg(any(test, feature = "testing"))]
impl KeyringStore for MemoryKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        Ok(self.entries().get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.entries().insert(key.to_string(), secret.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.entries().remove(key);
        Ok(())
    }

    fn protection(&self) -> Protection {
        Protection::Memory
    }
}

/// A keyring in a map that counts every operation, for tests of the lifecycle: an app that must
/// not touch the keyring at its start asserts [`CountingKeyring::operations`] is zero. `Debug`
/// shows the counts, never a text.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct CountingKeyring {
    inner: MemoryKeyring,
    gets: AtomicUsize,
    sets: AtomicUsize,
    deletes: AtomicUsize,
}

#[cfg(any(test, feature = "testing"))]
impl CountingKeyring {
    /// An empty keyring that has seen no operation.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads, writes and removals, in this order.
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.gets.load(Ordering::SeqCst),
            self.sets.load(Ordering::SeqCst),
            self.deletes.load(Ordering::SeqCst),
        )
    }

    /// Every operation seen: reads, writes and removals.
    #[must_use]
    pub fn operations(&self) -> usize {
        let (gets, sets, deletes) = self.counts();
        gets + sets + deletes
    }

    /// The names of the entries (never a text).
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.inner.names()
    }
}

#[cfg(any(test, feature = "testing"))]
impl fmt::Debug for CountingKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CountingKeyring")
            .field("counts", &self.counts())
            .finish_non_exhaustive()
    }
}

#[cfg(any(test, feature = "testing"))]
impl KeyringStore for CountingKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.sets.fetch_add(1, Ordering::SeqCst);
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        self.inner.delete(key)
    }

    fn protection(&self) -> Protection {
        Protection::Memory
    }
}

/// A shared keyring is a keyring: a test keeps its handle on the counter while the gate owns a clone.
impl<T: KeyringStore + ?Sized> KeyringStore for Arc<T> {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        (**self).get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        (**self).set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        (**self).delete(key)
    }

    fn protection(&self) -> Protection {
        (**self).protection()
    }

    fn hold(&self, key: &str) -> Result<crate::lock::HeldLock, KeyringError> {
        (**self).hold(key)
    }

    fn called(&self, key: &str, name: &str, reason: &str) {
        (**self).called(key, name, reason);
    }

    fn remake(&self, key: &str, secret: &str, how: Remake) -> Result<(), KeyringError> {
        (**self).remake(key, secret, how)
    }

    fn could_be_bound(&self, key: &str) -> bool {
        (**self).could_be_bound(key)
    }
}

#[cfg(test)]
mod keyring_gate_tests {
    use super::*;

    #[test]
    fn closing_an_open_gate_refuses_operations_and_allows_reopening() {
        let gate = KeyringGate::closed();
        assert!(!gate.close(), "already closed");
        assert!(gate.open("sign in"));
        assert!(gate.is_open());
        assert_eq!(gate.opened_by(), Some("sign in"));
        assert!(gate.admit("get").is_ok());
        assert_eq!(gate.admitted(), 1);

        assert!(gate.close(), "was open");
        assert!(!gate.is_open());
        assert_eq!(gate.opened_by(), None);
        assert_eq!(gate.admit("get"), Err(KeyringError::Deferred));
        assert_eq!(gate.refused(), 1);

        assert!(gate.open("sign in again"));
        assert!(gate.is_open());
        assert_eq!(gate.opened_by(), Some("sign in again"));
        assert!(gate.admit("get").is_ok());
    }
}
