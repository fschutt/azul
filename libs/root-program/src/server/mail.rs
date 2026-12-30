//! The work behind the orders about the mail server.
//!
//! The mail server is Stalwart, as AzWorkspace sets it up. It is asked as its administrator, with JSON over its own interface (JMAP, RFC 8620). A value
//! of an order becomes a JSON text there and nothing else:
//!
//! ```text
//! AddMailbox anna@example.org
//!   -> x:Domain/get, x:Account/query, x:Account/get       is the domain there, and is the address free?
//!   -> /etc/azlin/mailboxes/anna@example.org.secret       for the program that copies the mail into the drive
//!   -> x:Account/set { create: { new: { name: "anna", ... } } }
//! ```

mod administrator;
mod deliveries;
#[cfg(test)]
mod fake;
mod hand_in;
mod link;
#[cfg(test)]
mod live_test;
mod lock;
mod password;
pub mod program;
mod relays;
mod reports;
mod sending;
mod trial;
mod uploads;
mod ways;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::{
    server::{account, Account, Carried, Content, FileOf, Place, Right},
    Does, Left, Rng, SecretText,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

pub use self::{hand_in::HandedIn, link::Posted};
pub(super) use self::{deliveries::deliveries, reports::reports};
use self::link::{administration, ask_the_kernel, Link, PATIENCE};
use super::system::System;
use crate::mail::{Address, Done, DriveCopy, NewPassword, No, Order, Password};

/// The account that the mail server runs as.
const MAIL_USER: &str = "stalwart";
/// The account of the program that copies the mail into the drive. A server without a drive does not have it.
const COPY_USER: &str = "azlin-deliver";
/// The name and the password of the mail server's administrator: `STALWART_USER=...` and `STALWART_PASSWORD=...`, one on each line.
const ADMINISTRATOR: &str = "/etc/stalwart/cli.env";
const ADMINISTRATOR_MOST: u64 = 16 << 10;
/// The passwords of the mailboxes that are copied into the drive. The folder is root's, and each file belongs to [`COPY_USER`].
const SECRETS: &str = "/etc/azlin/mailboxes";
/// Longer than any password that a person types.
const PASSWORD_MOST: usize = 1024;
/// How many objects one request changes or deletes. The mail server takes no more than 500.
const AT_ONCE: usize = 100;
/// The random bytes of a password that the server makes. It is written with 48 letters and digits.
const RANDOM: usize = 24;

/// The mail server on this machine. A test has another one.
pub trait MailServer {
    /// Sends one request to its administration, signed in with `login` (`Basic ...`). `user` is the account that has to be at the other end.
    fn post(&self, user: u32, login: &str, body: &[u8]) -> Posted;

    /// Gives it a message for one of its mailboxes, as another mail server does.
    fn hand_in(&self, _user: u32, _to: &Address, _message: &str) -> HandedIn {
        HandedIn::No(No::NotUp)
    }

    /// A moment until it is asked again, while it starts.
    fn wait(&self) {
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The one that listens on this machine.
pub struct Real {
    /// `/proc`
    pub proc: PathBuf,
}

impl MailServer for Real {
    fn post(&self, user: u32, login: &str, body: &[u8]) -> Posted {
        Link { to: administration(), user, other_end: &ask_the_kernel(&self.proc), patience: PATIENCE }.post("/jmap", login, body)
    }

    fn hand_in(&self, user: u32, to: &Address, message: &str) -> HandedIn {
        hand_in::hand_in(&Link { to: hand_in::door(), user, other_end: &ask_the_kernel(&self.proc), patience: PATIENCE }, to, message)
    }
}

/// The mail server with the name and the password of its administrator.
struct Administered<'a> {
    server: &'a dyn MailServer,
    user: u32,
    login: Zeroizing<String>,
}

/// A request: some calls, each with its name, what it is asked, and a mark by which its answer is found.
#[derive(Serialize)]
struct Request<C> {
    using: &'static [&'static str],
    #[serde(rename = "methodCalls")]
    calls: C,
}

/// The parts of the interface that the administrator uses.
const ADMINISTRATION: &[&str] = &["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:sieve", "urn:ietf:params:jmap:vacationresponse", "urn:stalwart:jmap"];

#[derive(Deserialize)]
struct Answers {
    #[serde(rename = "methodResponses")]
    answers: Vec<(String, Value, String)>,
}

impl Answers {
    fn read(bytes: &[u8]) -> Result<Answers, No> {
        serde_json::from_slice(bytes).map_err(|_| No::Answer)
    }

    /// The answer to the call with this name and this mark. A call that failed has `error` as its name.
    fn take<T: DeserializeOwned>(&mut self, name: &str, mark: &str) -> Result<T, No> {
        let at = self.answers.iter().position(|(_, _, found)| found == mark).ok_or(No::Answer)?;
        let (found, answer, _) = self.answers.swap_remove(at);
        if found != name || self.answers.iter().any(|(_, _, found)| found == mark) {
            return Err(No::Answer);
        }
        serde_json::from_value(answer).map_err(|_| No::Answer)
    }

    fn list<T: DeserializeOwned>(&mut self, name: &str, mark: &str) -> Result<Vec<T>, No> {
        self.take::<List<T>>(name, mark).map(|all| all.list)
    }
}

#[derive(Deserialize)]
struct List<T> {
    list: Vec<T>,
}

#[derive(Deserialize)]
struct Domain {
    id: String,
    name: String,
}

/// A mailbox, a group or a list. Its address is the name and the domain together: `anna` can be there once for each domain.
#[derive(Deserialize)]
struct Named {
    id: String,
    name: String,
    #[serde(rename = "domainId")]
    domain: String,
    #[serde(rename = "@type")]
    kind: String,
    /// The name of the person, for example.
    #[serde(default)]
    description: Option<String>,
    /// The ways to sign in, each with a number. The mail server leaves the secrets out. A group has none.
    #[serde(default)]
    credentials: Option<BTreeMap<String, WayIn>>,
}

#[derive(Deserialize)]
struct WayIn {
    #[serde(rename = "@type")]
    kind: String,
}

/// Who has an address.
enum Holder {
    Nobody,
    Has(Named),
}

/// `{"create": {"new": {"@type": "User", ...}}}`
#[derive(Serialize)]
struct Create<'a> {
    create: BTreeMap<&'static str, User<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "@type")]
enum User<'a> {
    User {
        name: &'a str,
        #[serde(rename = "domainId")]
        domain: &'a str,
        credentials: Credentials<'a>,
    },
}

/// One password, and no other way to sign in.
#[derive(Serialize)]
struct Credentials<'a> {
    #[serde(rename = "0")]
    first: Credential<'a>,
}

#[derive(Serialize)]
#[serde(tag = "@type")]
enum Credential<'a> {
    Password { secret: &'a str },
}

/// What the mail server says about the objects that a request makes or changes, by their names in the request.
#[derive(Deserialize)]
struct Changes {
    created: Option<BTreeMap<String, Value>>,
    updated: Option<BTreeMap<String, Value>>,
    #[serde(rename = "notCreated")]
    not_created: Option<BTreeMap<String, Problem>>,
    #[serde(rename = "notUpdated")]
    not_updated: Option<BTreeMap<String, Problem>>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(rename = "type")]
    kind: String,
}

/// What came of a change. An answer that says neither yes nor no, or both, is none.
#[must_use]
enum Changed {
    Made,
    No(No),
    NotKnown,
}

impl Changes {
    fn of(self, name: &str) -> Changed {
        let made = [self.created, self.updated].into_iter().flatten().any(|all| all.contains_key(name));
        let not = [self.not_created, self.not_updated].into_iter().flatten().find_map(|mut all| all.remove(name));
        match (made, not) {
            (true, None) => Changed::Made,
            // somebody was faster, or the address is another name of a mailbox
            (false, Some(problem)) if ["primaryKeyViolation", "alreadyExists"].contains(&problem.kind.as_str()) => Changed::No(No::AddressTaken),
            (false, Some(_)) => Changed::No(No::Refused),
            (true, Some(_)) | (false, None) => Changed::NotKnown,
        }
    }
}

/// The body of a request. It can hold a password, so no copy of it stays in the memory.
fn body(using: &'static [&'static str], calls: impl Serialize) -> Result<Zeroizing<Vec<u8>>, No> {
    // large enough for the longest password, also when each of its characters is written as `\u0000`: a vector that grows leaves its old bytes behind
    let mut body = Zeroizing::new(Vec::with_capacity(6 * PASSWORD_MOST + 4096));
    serde_json::to_writer(&mut *body, &Request { using, calls }).map_err(|_| No::Answer)?;
    Ok(body)
}

/// `Basic ...` for the header of a request.
fn basic(user: &str, password: &str) -> Zeroizing<String> {
    let pair = Zeroizing::new(format!("{user}:{password}"));
    let mut login = Zeroizing::new(String::with_capacity(6 + pair.len().div_ceil(3) * 4));
    login.push_str("Basic ");
    STANDARD.encode_string(pair.as_bytes(), &mut login);
    login
}

/// The name and the password of the administrator.
fn administrator(place: &Place) -> Result<(String, SecretText), No> {
    let file = match place.read(Path::new(ADMINISTRATOR), ADMINISTRATOR_MOST) {
        Read::Known(file) => file,
        Read::NotThere => return Err(No::NotThere),
        Read::NotKnown(_) => return Err(No::Administrator),
    };
    let text = std::str::from_utf8(&file.bytes).map_err(|_| No::Administrator)?;
    // a shell reads this file too: only a file that means the same to a shell and to this program counts
    if text.lines().any(|line| !line.starts_with("STALWART_")) {
        return Err(No::Administrator);
    }
    let value = |name: &str| {
        let mut values = text.lines().filter_map(|line| line.strip_prefix(name));
        match (values.next(), values.next()) {
            (Some(value), None) if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-+/=@".contains(&byte)) => Ok(value),
            _ => Err(No::Administrator),
        }
    };
    Ok((value("STALWART_USER=")?.to_string(), SecretText::new(value("STALWART_PASSWORD=")?.to_string())))
}

impl<'a> Administered<'a> {
    fn new(server: &'a dyn MailServer, place: &Place) -> Result<Administered<'a>, No> {
        let (name, password) = administrator(place)?;
        let login = basic(&name, password.expose());
        match account(place, MAIL_USER) {
            Read::Known(Account { user, .. }) => Ok(Administered { server, user, login }),
            Read::NotThere => Err(No::NotThere),
            Read::NotKnown(_) => Err(No::ListenerNotKnown),
        }
    }

    /// Asks something that changes nothing.
    fn ask(&self, calls: &Value) -> Result<Answers, No> {
        self.ask_as(&self.login, ADMINISTRATION, calls)
    }

    fn ask_as(&self, login: &str, using: &'static [&'static str], calls: &Value) -> Result<Answers, No> {
        match self.server.post(self.user, login, &body(using, calls)?) {
            Posted::Answer(answer) => Answers::read(&answer),
            Posted::No(no) => Err(no),
            Posted::NotKnown => Err(No::Answer),
        }
    }

    /// Makes or changes one object with a call like `x:Account/set`. `name` is its name in the request.
    fn set(&self, call: &str, name: &str, what: impl Serialize) -> Changed {
        self.send(call, what).map_or_else(|not| not, |changes| changes.of(name))
    }

    /// What the mail server says about a change. Without an answer nobody knows whether it was made.
    fn send(&self, call: &str, what: impl Serialize) -> Result<Changes, Changed> {
        let body = body(ADMINISTRATION, [(call, what, "s")]).map_err(Changed::No)?;
        match self.server.post(self.user, &self.login, &body) {
            Posted::Answer(answer) => Answers::read(&answer).and_then(|mut answers| answers.take(call, "s")).map_err(|_| Changed::NotKnown),
            Posted::No(no) => Err(Changed::No(no)),
            Posted::NotKnown => Err(Changed::NotKnown),
        }
    }

    /// The id of the domain of `address`, and who has the address.
    fn find(&self, address: &Address) -> Result<(String, Holder), No> {
        let mut answers = self.ask(&json!([
            ["x:Domain/get", { "ids": null, "properties": ["name"] }, "d"],
            ["x:Account/query", { "filter": { "name": address.local() } }, "q"],
            ["x:Account/get", {
                "#ids": { "resultOf": "q", "name": "x:Account/query", "path": "/ids" },
                "properties": ["name", "domainId", "description", "credentials", "@type"],
            }, "a"],
        ]))?;
        let domains: Vec<Domain> = answers.list("x:Domain/get", "d")?;
        let named: Vec<Named> = answers.list("x:Account/get", "a")?;
        let mut domains = domains.into_iter().filter(|domain| domain.name.eq_ignore_ascii_case(address.domain()));
        let domain = match (domains.next(), domains.next()) {
            (Some(domain), None) => domain.id,
            (None, _) => return Err(No::NoDomain),
            (Some(_), Some(_)) => return Err(No::Answer),
        };
        let mut named = named.into_iter().filter(|found| found.domain == domain && found.name.eq_ignore_ascii_case(address.local()));
        match (named.next(), named.next()) {
            (None, _) => Ok((domain, Holder::Nobody)),
            (Some(found), None) => Ok((domain, Holder::Has(found))),
            (Some(_), Some(_)) => Err(No::Answer),
        }
    }
}

/// How many messages wait until they can leave the mail server.
pub(super) fn waiting(server: &dyn MailServer, place: &Place) -> Result<u64, No> {
    #[derive(Deserialize)]
    struct Count {
        total: u64,
    }
    // `limit`: only the count is wanted, and not the ids
    let mut answers = Administered::new(server, place)?.ask(&json!([["x:QueuedMessage/query", { "calculateTotal": true, "limit": 1 }, "q"]]))?;
    answers.take::<Count>("x:QueuedMessage/query", "q").map(|found| found.total)
}

fn random<const N: usize>(rng: &mut dyn Rng) -> Result<Zeroizing<[u8; N]>, No> {
    let mut random = Zeroizing::new([0_u8; N]);
    rng.fill(&mut *random).map_err(|_| No::NoRandom)?;
    Ok(random)
}

/// A new password: 48 letters and digits.
fn made(rng: &mut dyn Rng) -> Result<SecretText, No> {
    let mut text = String::with_capacity(2 * RANDOM);
    for byte in random::<RANDOM>(rng)?.iter() {
        for half in [byte >> 4, byte & 15] {
            text.push(char::from(b"0123456789abcdef"[usize::from(half)]));
        }
    }
    Ok(SecretText::new(text))
}

/// The file in which the program that copies the mail into the drive finds the password.
pub(super) fn copy_file(address: &Address) -> PathBuf {
    Path::new(SECRETS).join(format!("{address}.secret"))
}

/// Writes the password down for the program that copies the mail into the drive, when the server has it.
fn write_copy(place: &Place, file: &Path, password: &str) -> DriveCopy {
    let owner = match account(place, COPY_USER) {
        Read::Known(owner) => owner,
        Read::NotThere => return DriveCopy::NoCopy,
        Read::NotKnown(_) => return DriveCopy::NotWritten,
    };
    let content = Content { bytes: Zeroizing::new(password.as_bytes().to_vec()), mode: 0o600 };
    let written = place
        .make_folder(Path::new("/etc/azlin"), 0o755)
        // each account may go through this folder and none may list it
        .and_then(|()| place.make_folder(Path::new(SECRETS), 0o711))
        .and_then(|()| place.put_for(file, &content, owner));
    match written {
        Ok(()) => DriveCopy::Written,
        Err(_) => DriveCopy::NotWritten,
    }
}

fn add_mailbox(server: &dyn MailServer, place: &Place, address: &Address, password: NewPassword, rng: &mut dyn Rng) -> Carried<Done, No> {
    let ready = || -> Result<_, No> {
        let (password, says) = match password {
            NewPassword::FromServer => {
                let made = made(rng)?;
                (made.clone(), Password::Made { password: made })
            }
            NewPassword::Is { password } => {
                let text = password.expose();
                if text.is_empty() || text.len() > PASSWORD_MOST || text.chars().any(char::is_control) {
                    return Err(No::NoPassword);
                }
                (password, Password::AsTyped)
            }
        };
        let mail = Administered::new(server, place)?;
        match mail.find(address)? {
            (domain, Holder::Nobody) => Ok((mail, domain, password, says)),
            (_, Holder::Has(_)) => Err(No::AddressTaken),
        }
    };
    let (mail, domain, password, says) = match ready() {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    // The file comes first. After the mailbox a full disk would leave a password that is in force and written down nowhere. Nobody has the address, so a
    // file that is there already belongs to a mailbox that is gone.
    let file = copy_file(address);
    match write_copy(place, &file, password.expose()) {
        DriveCopy::Written | DriveCopy::NoCopy => {}
        DriveCopy::NotWritten => return Carried::No(No::NotStored),
    }
    let user = User::User { name: address.local(), domain: &domain, credentials: Credentials { first: Credential::Password { secret: password.expose() } } };
    match mail.set("x:Account/set", "new", Create { create: BTreeMap::from([("new", user)]) }) {
        Changed::Made => Carried::Done(Done::Added(says)),
        Changed::No(why) => match place.remove(&file) {
            Ok(()) => Carried::No(why),
            Err(_) => Carried::Stopped { why, left: Left::Changed },
        },
        // the mailbox may be there, so its file stays
        Changed::NotKnown => Carried::NotSeen,
    }
}

/// An order that changes nothing.
fn listed(list: Result<Done, No>) -> Carried<Done, No> {
    list.map_or_else(Carried::No, Carried::Done)
}

/// What an order needs beyond the files of root.
#[must_use]
pub fn rights(order: &Order) -> &'static [Right] {
    match order {
        // a file with a password belongs to the program that reads it, or to its group. The password of the administrator is one of them
        Order::AddMailbox { .. }
        | Order::NewPassword { .. }
        | Order::LockMailbox { .. }
        | Order::ListMailboxes { .. }
        | Order::ListServer
        | Order::EndWays { .. }
        | Order::NewAdministrator
        | Order::SetRelays { .. }
        | Order::SetUploads { .. }
        | Order::TryMailbox { .. } => &[Right::Files],
        Order::Program(order) => program::rights(order),
    }
}

/// The machine that an order is about, with the mail server on it.
#[derive(Clone, Copy)]
pub struct Here<'a> {
    pub server: &'a dyn MailServer,
    pub system: &'a dyn System,
    pub place: &'a Place,
    /// `/proc`
    pub proc: &'a Path,
}

/// Carries the order out. `file` is the one that came with it.
pub fn carry_out(order: Order, here: Here<'_>, file: &FileOf, rng: &mut dyn Rng) -> Carried<Done, No> {
    let Here { server, system, place, proc: _ } = here;
    if order.does() == Does::Changes {
        // the new version may go again with everything that is made in it now
        if let Err(no) = program::upgrade::may_change(place) {
            return Carried::No(No::Program(no));
        }
    }
    match order {
        Order::AddMailbox { address, password } => add_mailbox(server, place, &address, password, rng),
        Order::NewPassword { address, others } => password::renew(server, place, &address, others, rng),
        Order::LockMailbox { address } => lock::lock(server, place, &address, rng),
        Order::ListMailboxes { page } => listed(Administered::new(server, place).and_then(|mail| mail.mailboxes(&page)).map(Done::Mailboxes)),
        Order::ListServer => listed(Administered::new(server, place).and_then(|mail| mail.whole_server(place)).map(Done::WholeServer)),
        Order::EndWays { ways } => ways::end(server, place, &ways),
        Order::NewAdministrator => administrator::renew(server, system, place, rng),
        Order::SetRelays { relays } => relays::set(server, place, &relays, rng),
        Order::SetUploads { uploads } => uploads::set(server, system, place, uploads),
        Order::TryMailbox { address, password } => trial::try_mailbox(server, place, &address, &password, rng),
        Order::Program(order) => program::carry_out(order, here, file, rng),
    }
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod mail_test;
