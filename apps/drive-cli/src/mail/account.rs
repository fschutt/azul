//! The key with which this server signs in at the storage: the file `key` of `drive.json`.
//!
//! ```json
//! { "version": 2, "account": "<32 digits>", "member": "<32 digits>", "key": "<132 digits>" }
//! ```
//!
//! The server is not one of the devices of a person. It is a member of the team of its own, an app, and its only right is to put files
//! into one file request of one space. An example: somebody breaks into the server and takes this file. He can put files into that
//! request until an admin takes the member out, and he can read nothing in the storage.
//!
//! A storage lets it in with a credential that is good for some hours. The server asks for the next one with this key, so nothing else has
//! to be kept.

use std::{
    fmt,
    fs::File,
    io::Read,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use azlin_client::{Account, ClientVersion, HelloNeeds, Holder, Introduction, NoCredential, Renewal, Renewed};
use azlin_creds::refresh::{RefreshAnswerWire, RefreshRequest};
use azlin_keys::OsEntropy;
use azlin_regbase::{AccountId, DocumentKey, Exporter, HelloProof, MemberId};
use azlin_session::{
    Answered, Issuers, Keep, KeepFault, LocalTime, Me, NotAlone, NotNow, NotTaken, Question, QuestionNumber, Session, Show, Signs, Stored, Turn, Who,
};
use azlin_wire::values::CredentialBytes;
use serde::Deserialize;
use zeroize::Zeroizing;

/// The version of the file that this program reads.
pub const KEY_VERSION: u32 = 2;
/// The most bytes of it that are read.
const MAX_FILE_BYTES: u64 = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    version: u32,
    account: String,
    member: String,
    key: String,
}

/// Why the file gives no key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoKey {
    Missing,
    /// It is there, and this program has no right to read it, or the disk does not give it.
    Unreadable,
    /// It holds something else, for example the key of a bucket.
    Unfit,
}

impl NoKey {
    /// The stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            NoKey::Missing => "key-missing",
            NoKey::Unreadable => "key-unreadable",
            NoKey::Unfit => "key-bad",
        }
    }
}

/// The key of a mail server at its storage.
pub struct ServerKey {
    pub account: AccountId,
    pub member: MemberId,
    pub key: DocumentKey,
}

/// The ids, and never the key.
impl fmt::Debug for ServerKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "ServerKey({}, {}, ***)", self.account, self.member)
    }
}

impl ServerKey {
    /// The key in digits, as the file has it.
    #[must_use]
    pub fn digits(&self) -> Zeroizing<String> {
        let secret = self.key.secret();
        // As long as it gets, from the beginning: a text that grows leaves its older bytes in the memory.
        let mut key = Zeroizing::new(String::with_capacity(2 * secret.len()));
        for byte in secret.iter() {
            for digit in [byte >> 4, byte & 15] {
                key.extend(char::from_digit(digit.into(), 16));
            }
        }
        key
    }

    /// The text of the file. Whoever has it can sign in as this server.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let key = self.digits();
        let (account, member) = (self.account, self.member);
        let mut text = Zeroizing::new(String::with_capacity(key.len() + 200));
        text.push_str(&format!(r#"{{"version":{KEY_VERSION},"account":"{account}","member":"{member}","key":""#));
        text.push_str(&key);
        text.push_str("\"}\n");
        text
    }

    /// Reads the text of the file.
    ///
    /// # Errors
    ///
    /// [`NoKey::Unfit`].
    pub fn parse(bytes: &[u8]) -> Result<ServerKey, NoKey> {
        let text: Text = serde_json::from_slice(bytes).map_err(|_| NoKey::Unfit)?;
        let secret = bytes_of(&Zeroizing::new(text.key)).ok_or(NoKey::Unfit)?;
        if text.version != KEY_VERSION {
            return Err(NoKey::Unfit);
        }
        Ok(ServerKey {
            account: text.account.parse().map_err(|_| NoKey::Unfit)?,
            member: text.member.parse().map_err(|_| NoKey::Unfit)?,
            key: DocumentKey::from_secret(&secret).map_err(|_| NoKey::Unfit)?,
        })
    }

    /// Reads the file.
    ///
    /// # Errors
    ///
    /// It gives no key.
    pub fn read(path: &Path) -> Result<ServerKey, NoKey> {
        let file = File::open(path).map_err(|why| match why.kind() {
            std::io::ErrorKind::NotFound => NoKey::Missing,
            _ => NoKey::Unreadable,
        })?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_FILE_BYTES as usize));
        file.take(MAX_FILE_BYTES).read_to_end(&mut bytes).map_err(|_| NoKey::Unreadable)?;
        ServerKey::parse(&bytes)
    }
}

/// The bytes of lower-case hex digits.
fn bytes_of(digits: &str) -> Option<Zeroizing<Vec<u8>>> {
    let digits = digits.as_bytes();
    let value = |digit: &u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let mut bytes = Zeroizing::new(Vec::with_capacity(digits.len() / 2));
    for pair in digits.chunks(2) {
        let [high, low] = pair else { return None };
        bytes.push(value(high)? << 4 | value(low)?);
    }
    Some(bytes)
}

/// Where the credential is kept between two starts of the program: in no place. The server has its key, and asks for a new one.
struct InMemory;

impl Keep for InMemory {
    type Alone = ();

    fn alone(&self) -> Result<(), NotAlone> {
        Ok(())
    }

    fn read(&self) -> Result<Stored, KeepFault> {
        Ok(Stored::Nothing)
    }

    fn write(&self, _alone: &(), _record: &[u8]) -> Result<(), KeepFault> {
        Ok(())
    }
}

/// This server, as the client of the storage speaks for it.
pub struct ServerAccount {
    key: DocumentKey,
    session: Session<InMemory>,
    version: ClientVersion,
}

fn now() -> LocalTime {
    // A clock before 1970 makes the credential look new or old. The storage says when it is too old.
    LocalTime::from_secs(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs()))
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ServerAccount {
    #[must_use]
    pub fn new(key: ServerKey, version: ClientVersion) -> ServerAccount {
        let ServerKey { account, member, key } = key;
        let who = Who::App {
            member,
            key: key.public().id(),
        };
        ServerAccount {
            key,
            session: Session::open(Me { account, who }, InMemory),
            version,
        }
    }

    /// What it would show to a server of the storage now.
    pub fn show(&self) -> Show {
        self.session.show(now())
    }
}

impl ServerAccount {
    /// The proof that this program has the key of the server, for a `hello` on the connection with this exporter.
    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential> {
        self.session.me().hello(exporter, Signs::Key(&self.key), &mut OsEntropy).map_err(|_| NoCredential)
    }
}

impl Account for ServerAccount {
    fn hello_needs(&self) -> HelloNeeds {
        HelloNeeds::Nothing
    }

    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        let credential = match self.show() {
            Show::This(credential) | Show::ThisAndRenew(credential) => credential,
            Show::RenewFirst => return Err(NoCredential),
        };
        Ok(Introduction {
            credential: CredentialBytes::new(credential.to_vec()).ok_or(NoCredential)?,
            holder: Holder::Key(self.proves(exporter)?),
        })
    }
}

/// One renewal of the credential, from the first server that is asked to the one whose answer counts.
pub struct Renews {
    account: Arc<ServerAccount>,
    turn: Turn<InMemory>,
    /// The question that went out last. An answer to an earlier one comes too late.
    last: Mutex<Option<QuestionNumber>>,
}

impl Renews {
    /// # Errors
    ///
    /// Another part of this program asks already.
    pub fn of(account: Arc<ServerAccount>) -> Result<Renews, NotNow> {
        Ok(Renews {
            turn: account.session.begin()?,
            account,
            last: Mutex::new(None),
        })
    }
}

impl Renewal for Renews {
    type Answered = Result<Answered, NotTaken>;

    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential> {
        let ServerAccount { key, version, .. } = &*self.account;
        let asked = self.turn.question(exporter, *version, Signs::Key(key), &mut OsEntropy);
        let Question { request, number } = asked.map_err(|_| NoCredential)?;
        *held(&self.last) = Some(number);
        Ok(request)
    }

    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential> {
        self.account.proves(exporter)
    }

    fn answered(&self, answer: RefreshAnswerWire, issuers: &dyn Issuers) -> Renewed<Self::Answered> {
        // The client gives an answer only to a question that went out.
        let Some(number) = held(&self.last).take() else {
            return Renewed::AskAnother;
        };
        match self.turn.answered(number, answer, issuers, now()) {
            // The fault of this server, or a count that this program has caught up with now. The next server can give an answer that counts.
            Ok(Answered::AskAgain)
            | Err(
                NotTaken::Unreadable | NotTaken::ForSomebodyElse | NotTaken::NotGivenOut(_) | NotTaken::Older | NotTaken::OlderList,
            ) => Renewed::AskAnother,
            answer @ (Ok(Answered::Renewed { .. } | Answered::Refused(_)) | Err(NotTaken::OtherHistory | NotTaken::GivenUp)) => {
                Renewed::Over(answer)
            }
        }
    }
}

#[cfg(test)]
#[path = "account_test.rs"]
mod tests;
