//! How this computer proves who it is, and how it gets its next credential.
//!
//! A credential is a paper of the servers: "this key belongs to a device of this account, until eight o'clock". On each new connection the
//! computer shows it and signs a number of that connection with the key. When half of its time is over, and after a server has refused it, the
//! computer asks for the next one. [`azlin_session`] has the rules; here are the file, the key and the way to the servers.

use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_client::{
    enroll::OwnDevice, Account, Client, ClientVersion, HelloNeeds, Holder, Introduction,
    NoCredential, Renewal,
};
use azlin_creds::refresh::{RefreshAnswerWire, RefreshRequest};
use azlin_regbase::{DocumentKey, Exporter};
use azlin_seams::{AccountId, OsEntropy};
use azlin_session::{
    Answered, Keep, KeepFault, LocalTime, Me, NotAlone, NotNow, NotTaken, Sent, Session, Show,
    Signs, Stored, Turn, Who,
};
use azlin_wire::values::CredentialBytes;
use azul_storage::runtime::block_on;
use zeroize::Zeroizing;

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

/// The file with the credential. It is no secret: the credential names a key, and only that key makes it worth something.
pub(super) struct Credential {
    file: PathBuf,
    locks: LockDir,
}

impl Keep for Credential {
    type Alone = HeldLock;

    fn alone(&self) -> Result<HeldLock, NotAlone> {
        self.locks.lock(ASKS, Duration::ZERO).map_err(|why| {
            if why.is_busy() {
                NotAlone::Taken
            } else {
                NotAlone::Fault(KeepFault::NotWritten)
            }
        })
    }

    fn read(&self) -> Result<Stored, KeepFault> {
        let file = match File::open(&self.file) {
            Ok(file) => file,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Stored::Nothing),
            Err(_no_right_or_no_disk) => return Err(KeepFault::NotRead),
        };
        let mut record = Zeroizing::new(Vec::new());
        let read = file.take(MOST).read_to_end(&mut record);
        read.map_err(|_| KeepFault::NotRead)?;
        Ok(Stored::Record(record))
    }

    fn write(&self, _alone: &HeldLock, record: &[u8]) -> Result<(), KeepFault> {
        write_atomic(&self.file, record, true).map_err(|_| KeepFault::NotWritten)
    }
}

/// This computer, as the servers hear it.
pub(super) struct Voice {
    session: Session<Credential>,
    key: Arc<DocumentKey>,
    version: ClientVersion,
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
        let me = Me {
            account,
            who: Who::Device {
                device: own.id(),
                key: key.public().id(),
            },
        };
        let keep = Credential {
            file: folder.credential(),
            locks: folder.locks(),
        };
        Ok(Voice {
            session: Session::open(me, keep)?,
            key: Arc::new(key),
            version,
        })
    }

    /// The key with which this computer signs, also the entries of its spaces.
    pub(super) const fn key(&self) -> &Arc<DocumentKey> {
        &self.key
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
        let proof = self
            .session
            .me()
            .hello(exporter, Signs::Key(&self.key), &mut OsEntropy);
        Ok(Introduction {
            credential: CredentialBytes::new(credential.to_vec()).ok_or(NoCredential)?,
            holder: Holder::Key(proof.map_err(|_| NoCredential)?),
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
        match voice.session.begin(local_time()) {
            Ok(turn) => break turn,
            // Another program of this computer has just got one, and this one has it now too.
            Err(NotNow::Renewed) => return Ok(()),
            Err(NotNow::OnItsWay) if began.elapsed() < OTHER_ASKS => std::thread::sleep(LOOK_AGAIN),
            Err(NotNow::OnItsWay | NotNow::Until(_)) => return Err(Fault::Busy),
            Err(why @ NotNow::SignInFirst) => return Err(Fault::Computer(why.to_string())),
            Err(NotNow::Keep(why)) => return Err(why.into()),
        }
    };
    let asks = Asks {
        voice: Arc::clone(voice),
        step: Mutex::new(Step::Before(turn)),
    };
    let answered = block_on(client.refresh(asks))??;
    match answered? {
        Answered::Renewed { .. } => Ok(()),
        Answered::Refused(why) => Err(why.into()),
    }
}

/// One renewal, from the first server that is asked to the one that answers.
struct Asks {
    voice: Arc<Voice>,
    step: Mutex<Step>,
}

enum Step {
    /// No question is on its way.
    Before(Turn<Credential>),
    /// One is.
    Asked(Sent<Credential>),
    /// The last question could not be made.
    Over,
}

impl Renewal for Asks {
    type Answered = Result<Answered, NotTaken>;

    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential> {
        let mut step = self.step.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = match std::mem::replace(&mut *step, Step::Over) {
            Step::Before(turn) => turn,
            // The server before gave no answer. A question that is signed with a key can go to the next one at once.
            Step::Asked(sent) => sent.nothing_done(),
            Step::Over => return Err(NoCredential),
        };
        let Voice { key, version, .. } = self.voice.as_ref();
        let asked = turn.question(
            exporter,
            *version,
            Signs::Key(key),
            &mut OsEntropy,
            local_time(),
        );
        let (question, sent) = asked.map_err(|_| NoCredential)?;
        *step = Step::Asked(sent);
        Ok(question)
    }

    fn answered(self, answer: RefreshAnswerWire) -> Result<Answered, NotTaken> {
        match self
            .step
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
        {
            Step::Asked(sent) => sent.answered(answer, local_time()),
            // There is no answer without a question.
            Step::Before(_) | Step::Over => Err(NotTaken::Unreadable),
        }
    }
}

fn local_time() -> LocalTime {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    // A clock before 1970 says nothing about the age of a credential, and then a new one is asked for.
    LocalTime::from_secs(since.map_or(0, |since| since.as_secs()))
}
