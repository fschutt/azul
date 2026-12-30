//! How this computer proves who it is, and how it gets its next credential.
//!
//! A credential is a paper of the servers: "this key belongs to a device of this account, until eight o'clock". On each new connection the
//! computer shows it and signs a number of that connection with the key. When half of its time is over, and after a server has refused it, the
//! computer asks for the next one. [`azlin_session`] has the rules; here are the file, the key and the way to the servers.

use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_client::{
    enroll::{NoKeys, OwnDevice, WayBack},
    Account, Client, ClientVersion, HelloNeeds, Holder, Introduction, Lost, NoCredential, NotDone,
    Renewal, Renewed,
};
use azlin_creds::{OwnDevice as Seen, RefreshAnswerWire, RefreshRequest};
use azlin_regbase::{DocumentKey, Exporter, HelloProof};
use azlin_seams::{AccountId, OsEntropy};
use azlin_session::{
    AccountNotice, Answered, Issuers, Keep, KeepFault, LocalTime, Me, NotAlone, NotNow, NotTaken,
    QuestionNumber, Session, Show, Signs, Stored, Turn, Who,
};
use azlin_wire::values::CredentialBytes;
use azul_storage::runtime::block_on;

use super::{fault::Fault, folder::AccountFolder};
use crate::{
    lock::{HeldLock, LockDir},
    state::write_atomic,
};

/// The lock of the program that asks for a credential now.
const ASKS: &str = "asks";
/// A file longer than this is none that this program has written.
const MOST: u64 = 1024 * 1024;
/// How long this program waits for another one that asks already.
const OTHER_ASKS: Duration = Duration::from_secs(20);
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// Where the credential is between two questions.
pub(super) enum Credential {
    /// In a file that all programs of this computer share. It is no secret: the credential names a key, and only that key makes it worth
    /// something.
    InFile { file: PathBuf, locks: LockDir },
    /// In the memory of this program and nowhere else. A computer that comes with the paper has it for ten minutes.
    InMemory,
}

/// Held by the one program that asks.
pub(super) enum Alone {
    Locked {
        _until_dropped: HeldLock,
    },
    /// No other program shares the credential.
    Always,
}

impl Keep for Credential {
    type Alone = Alone;

    fn alone(&self) -> Result<Alone, NotAlone> {
        match self {
            Credential::InMemory => Ok(Alone::Always),
            Credential::InFile { locks, .. } => match locks.lock(ASKS, Duration::ZERO) {
                Ok(held) => Ok(Alone::Locked {
                    _until_dropped: held,
                }),
                Err(why) if why.is_busy() => Err(NotAlone::Taken),
                Err(_no_right_or_no_disk) => Err(NotAlone::Fault(KeepFault::NotWritten)),
            },
        }
    }

    fn read(&self) -> Result<Stored, KeepFault> {
        let Credential::InFile { file, .. } = self else {
            return Ok(Stored::Nothing);
        };
        let file = match File::open(file) {
            Ok(file) => file,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Stored::Nothing),
            Err(_no_right_or_no_disk) => return Err(KeepFault::NotRead),
        };
        let mut record = Vec::new();
        let read = file.take(MOST).read_to_end(&mut record);
        read.map_err(|_| KeepFault::NotRead)?;
        Ok(Stored::Record(record))
    }

    fn write(&self, _alone: &Alone, record: &[u8]) -> Result<(), KeepFault> {
        match self {
            Credential::InMemory => Ok(()),
            Credential::InFile { file, .. } => {
                write_atomic(file, record, true).map_err(|_| KeepFault::NotWritten)
            }
        }
    }
}

/// This computer, as the servers hear it: as a device of the account, or as somebody who has only the paper.
pub(super) struct Voice {
    session: Session<Credential>,
    key: Arc<DocumentKey>,
    version: ClientVersion,
    /// What the servers said about the devices of the person with the last credential that this program got.
    seen: Mutex<Vec<Seen>>,
}

impl Voice {
    /// With the credential that an earlier start has left, or without one.
    pub(super) fn new(
        folder: &AccountFolder,
        account: AccountId,
        own: &OwnDevice,
        version: ClientVersion,
    ) -> Result<Voice, Fault> {
        let key = own.signing_key()?;
        let who = Who::Device {
            device: own.id(),
            key: key.public().id(),
        };
        let keep = Credential::InFile {
            file: folder.credential(),
            locks: folder.locks(),
        };
        Ok(Voice::of(Me { account, who }, key, keep, version))
    }

    /// Whoever has the paper speaks with the key that comes out of its code. The servers let this key read the team log and add a computer, for
    /// ten minutes, and do nothing else.
    pub(super) fn by_paper(way: &WayBack, version: ClientVersion) -> Result<Voice, Fault> {
        let key = DocumentKey::from_secret(&way.signing_key().secret()).map_err(NoKeys::from)?;
        let who = Who::Recovering {
            member: way.member(),
            way: way.way(),
            key: key.public().id(),
        };
        let account = way.account();
        Ok(Voice::of(
            Me { account, who },
            key,
            Credential::InMemory,
            version,
        ))
    }

    fn of(me: Me, key: DocumentKey, keep: Credential, version: ClientVersion) -> Voice {
        Voice {
            session: Session::open(me, keep),
            key: Arc::new(key),
            version,
            seen: Mutex::new(Vec::new()),
        }
    }

    /// The devices of the person with the day on which each was seen last. Empty until this program has got a credential itself.
    pub(super) fn seen(&self) -> MutexGuard<'_, Vec<Seen>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the servers said about the account with the credential that is here now, whichever program of this computer got it.
    pub(super) fn notice(&self) -> Option<AccountNotice> {
        self.session.notice()
    }

    /// The key with which this computer signs, also the entries of its spaces.
    pub(super) const fn key(&self) -> &Arc<DocumentKey> {
        &self.key
    }

    /// The signature that belongs to this connection. It says who asks, also while there is no credential.
    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential> {
        let me = self.session.me();
        me.hello(exporter, Signs::Key(&self.key), &mut OsEntropy)
            .map_err(|_| NoCredential)
    }

    /// Whether it is time to ask for the next credential. A program that runs all day looks at this now and then.
    pub(super) fn renews(&self) -> Renews {
        match self.session.show(local_time()) {
            Show::This(_) => Renews::Later,
            Show::ThisAndRenew(_) => Renews::Soon,
            Show::RenewFirst => Renews::First,
        }
    }
}

/// When the next credential is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Renews {
    /// This one is good for a while.
    Later,
    /// This one still counts, and it is time to ask.
    Soon,
    /// There is none that counts. Without a new one no server answers.
    First,
}

impl Account for Voice {
    /// The key is in the memory of the program as long as the account is open.
    fn hello_needs(&self) -> HelloNeeds {
        HelloNeeds::Nothing
    }

    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        let credential = match self.session.show(local_time()) {
            Show::This(credential) | Show::ThisAndRenew(credential) => credential,
            Show::RenewFirst => return Err(NoCredential),
        };
        Ok(Introduction {
            credential: CredentialBytes::new(credential.to_vec()).ok_or(NoCredential)?,
            holder: Holder::Key(self.proves(exporter)?),
        })
    }
}

/// Asks the servers for the next credential.
///
/// # Errors
///
/// [`Fault::SignedOut`]: the servers do not take this computer any more. The credential that it has can still be good for some minutes.
pub(super) fn renew(client: &Client, voice: &Arc<Voice>) -> Result<(), Fault> {
    let began = Instant::now();
    let turn = loop {
        match voice.session.begin() {
            Ok(turn) => break turn,
            // Another program of this computer has just got one, and this one has it now too.
            Err(NotNow::Renewed) => return Ok(()),
            Err(NotNow::OnItsWay) if began.elapsed() < OTHER_ASKS => std::thread::sleep(LOOK_AGAIN),
            Err(NotNow::OnItsWay) => return Err(Fault::Busy),
        }
    };
    let asks = Asks {
        voice: Arc::clone(voice),
        turn,
        last: Mutex::new(None),
    };
    match block_on(client.refresh(asks))??? {
        Answered::Renewed { own, .. } => {
            *voice.seen() = own;
            Ok(())
        }
        Answered::Refused(why) => Err(why.into()),
        // `Asks` goes to the next server with it, so nobody hears of it here.
        Answered::AskAgain => Err(Fault::NoAnswer(NotDone::Unknown(Lost::Odd))),
    }
}

/// One renewal, from the first server that is asked to the one that answers.
struct Asks {
    voice: Arc<Voice>,
    turn: Turn<Credential>,
    /// The question that went out last. Only its answer counts.
    last: Mutex<Option<QuestionNumber>>,
}

impl Asks {
    fn last(&self) -> MutexGuard<'_, Option<QuestionNumber>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Renewal for Asks {
    type Answered = Result<Answered, NotTaken>;

    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential> {
        let Voice { key, version, .. } = self.voice.as_ref();
        let asked = self
            .turn
            .question(exporter, *version, Signs::Key(key), &mut OsEntropy);
        let asked = asked.map_err(|_| NoCredential)?;
        *self.last() = Some(asked.number);
        Ok(asked.request)
    }

    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential> {
        self.voice.proves(exporter)
    }

    fn answered(
        &self,
        answer: RefreshAnswerWire,
        issuers: &dyn Issuers,
    ) -> Renewed<Result<Answered, NotTaken>> {
        // The client gives an answer only to a question that went out.
        let Some(number) = *self.last() else {
            return Renewed::Over(Err(NotTaken::Unreadable));
        };
        match self.turn.answered(number, answer, issuers, local_time()) {
            // One server says something that does not count, and the others may be well.
            Ok(Answered::AskAgain)
            | Err(
                NotTaken::Unreadable
                | NotTaken::ForSomebodyElse
                | NotTaken::NotGivenOut(_)
                | NotTaken::Older
                | NotTaken::OlderList,
            ) => Renewed::AskAnother,
            over @ (Ok(Answered::Renewed { .. } | Answered::Refused(_))
            | Err(NotTaken::OtherHistory | NotTaken::GivenUp)) => Renewed::Over(over),
        }
    }
}

fn local_time() -> LocalTime {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    // A clock before 1970 says nothing about the age of a credential, and then a new one is asked for.
    LocalTime::from_secs(since.map_or(0, |since| since.as_secs()))
}
