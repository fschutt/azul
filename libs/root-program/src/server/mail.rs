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

mod link;

use std::path::{Path, PathBuf};

use azlin_known::Read;
use azlin_orders::{
    server::{account, Account, Carried, Content, Place, Right},
    Left, Rng, SecretText,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

pub use self::link::Posted;
use self::link::{administration, ask_the_kernel, Link};
use crate::mail::{Address, Done, NewPassword, No, Order, Password};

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
/// The random bytes of a password that the server makes. It is written with 48 letters and digits.
const RANDOM: usize = 24;

/// The mail server on this machine. A test has another one.
pub trait MailServer {
    /// Sends one request to its administration, signed in with `login` (`Basic ...`). `user` is the account that has to be at the other end.
    fn post(&self, user: u32, login: &str, body: &[u8]) -> Posted;
}

/// The one that listens on this machine.
pub struct Real {
    /// `/proc`
    pub proc: PathBuf,
}

impl MailServer for Real {
    fn post(&self, user: u32, login: &str, body: &[u8]) -> Posted {
        Link { to: administration(), user, other_end: &ask_the_kernel(&self.proc) }.post("/jmap", login, body)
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
    using: [&'static str; 2],
    #[serde(rename = "methodCalls")]
    calls: C,
}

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
    name: String,
    #[serde(rename = "domainId")]
    domain: String,
}

/// `{"create": {"new": {"@type": "User", ...}}}`
#[derive(Serialize)]
struct Create<'a> {
    create: New<'a>,
}

#[derive(Serialize)]
struct New<'a> {
    new: User<'a>,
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

/// What the mail server says about a new object. It is in one of the two, under the name that the request gave it.
#[derive(Deserialize)]
struct Created {
    created: Option<OneNew<Value>>,
    #[serde(rename = "notCreated")]
    not: Option<OneNew<Problem>>,
}

#[derive(Deserialize)]
struct OneNew<T> {
    new: Option<T>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(rename = "type")]
    kind: String,
}

/// The body of a request. It can hold a password, so no copy of it stays in the memory.
fn body(calls: impl Serialize) -> Result<Zeroizing<Vec<u8>>, No> {
    // large enough for the longest password, also when each of its characters is written as `\u0000`: a vector that grows leaves its old bytes behind
    let mut body = Zeroizing::new(Vec::with_capacity(6 * PASSWORD_MOST + 4096));
    let request = Request { using: ["urn:ietf:params:jmap:core", "urn:stalwart:jmap"], calls };
    serde_json::to_writer(&mut *body, &request).map_err(|_| No::Answer)?;
    Ok(body)
}

/// `Basic ...` for the header of a request.
fn login(place: &Place) -> Result<Zeroizing<String>, No> {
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
    let pair = Zeroizing::new(format!("{}:{}", value("STALWART_USER=")?, value("STALWART_PASSWORD=")?));
    let mut login = Zeroizing::new(String::with_capacity(6 + pair.len().div_ceil(3) * 4));
    login.push_str("Basic ");
    STANDARD.encode_string(pair.as_bytes(), &mut login);
    Ok(login)
}

impl<'a> Administered<'a> {
    fn new(server: &'a dyn MailServer, place: &Place) -> Result<Administered<'a>, No> {
        let login = login(place)?;
        match account(place, MAIL_USER) {
            Read::Known(Account { user, .. }) => Ok(Administered { server, user, login }),
            Read::NotThere => Err(No::NotThere),
            Read::NotKnown(_) => Err(No::ListenerNotKnown),
        }
    }

    fn post(&self, body: &[u8]) -> Posted {
        self.server.post(self.user, &self.login, body)
    }

    /// The id of the domain of `address`, when nobody has the address yet.
    fn free(&self, address: &Address) -> Result<String, No> {
        let calls = json!([
            ["x:Domain/get", { "ids": null, "properties": ["name"] }, "d"],
            ["x:Account/query", { "filter": { "name": address.local() } }, "q"],
            ["x:Account/get", { "#ids": { "resultOf": "q", "name": "x:Account/query", "path": "/ids" }, "properties": ["name", "domainId"] }, "a"],
        ]);
        let answer = match self.post(&body(calls)?) {
            Posted::Answer(answer) => answer,
            Posted::No(no) => return Err(no),
            // it was only asked, so nothing has changed
            Posted::NotKnown => return Err(No::Answer),
        };
        let mut answers = Answers::read(&answer)?;
        let domains: List<Domain> = answers.take("x:Domain/get", "d")?;
        let named: List<Named> = answers.take("x:Account/get", "a")?;
        let mut domains = domains.list.into_iter().filter(|domain| domain.name.eq_ignore_ascii_case(address.domain()));
        let domain = match (domains.next(), domains.next()) {
            (Some(domain), None) => domain.id,
            (None, _) => return Err(No::NoDomain),
            (Some(_), Some(_)) => return Err(No::Answer),
        };
        if named.list.iter().any(|found| found.domain == domain && found.name.eq_ignore_ascii_case(address.local())) {
            return Err(No::AddressTaken);
        }
        Ok(domain)
    }

    /// Makes the mailbox. The answer decides, and an answer that says neither yes nor no is none.
    fn create(&self, address: &Address, domain: &str, password: &str) -> Posted {
        let user = User::User { name: address.local(), domain, credentials: Credentials { first: Credential::Password { secret: password } } };
        let body = match body([("x:Account/set", Create { create: New { new: user } }, "s")]) {
            Ok(body) => body,
            Err(no) => return Posted::No(no),
        };
        let answer = match self.post(&body) {
            Posted::Answer(answer) => answer,
            other @ (Posted::No(_) | Posted::NotKnown) => return other,
        };
        let Ok(mut answers) = Answers::read(&answer) else { return Posted::NotKnown };
        let Ok(Created { created, not }) = answers.take::<Created>("x:Account/set", "s") else { return Posted::NotKnown };
        match (created.and_then(|created| created.new), not.and_then(|not| not.new)) {
            (Some(_), None) => Posted::Answer(answer),
            // somebody was faster, or the address is another name of a mailbox
            (None, Some(problem)) if ["primaryKeyViolation", "alreadyExists"].contains(&problem.kind.as_str()) => Posted::No(No::AddressTaken),
            (None, Some(_)) => Posted::No(No::Refused),
            (Some(_), Some(_)) | (None, None) => Posted::NotKnown,
        }
    }
}

/// A new password: 48 letters and digits.
fn made(rng: &mut dyn Rng) -> Result<SecretText, No> {
    let mut random = Zeroizing::new([0_u8; RANDOM]);
    rng.fill(&mut *random).map_err(|_| No::NoRandom)?;
    let mut text = String::with_capacity(2 * RANDOM);
    for byte in random.iter() {
        for half in [byte >> 4, byte & 15] {
            text.push(char::from(b"0123456789abcdef"[usize::from(half)]));
        }
    }
    Ok(SecretText::new(text))
}

/// Writes the password down for the program that copies the mail into the drive, when the server has it.
fn keep(place: &Place, file: &Path, password: &str) -> Result<(), No> {
    let owner = match account(place, COPY_USER) {
        Read::Known(owner) => owner,
        Read::NotThere => return Ok(()),
        Read::NotKnown(_) => return Err(No::NotStored),
    };
    let content = Content { bytes: Zeroizing::new(password.as_bytes().to_vec()), mode: 0o600 };
    place
        .make_folder(Path::new("/etc/azlin"), 0o755)
        // each account may go through this folder and none may list it
        .and_then(|()| place.make_folder(Path::new(SECRETS), 0o711))
        .and_then(|()| place.put_for(file, &content, owner))
        .map_err(|_| No::NotStored)
}

fn add_mailbox(server: &dyn MailServer, place: &Place, address: &Address, password: NewPassword, rng: &mut dyn Rng) -> Carried<Done, No> {
    let ready = || {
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
        let domain = mail.free(address)?;
        Ok((mail, domain, password, says))
    };
    let (mail, domain, password, says) = match ready() {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    // The file comes first. After the mailbox a full disk would leave a password that is in force and written down nowhere. Nobody has the address, so a
    // file that is there already belongs to a mailbox that is gone.
    let file = Path::new(SECRETS).join(format!("{address}.secret"));
    if let Err(no) = keep(place, &file, password.expose()) {
        return Carried::No(no);
    }
    match mail.create(address, &domain, password.expose()) {
        Posted::Answer(_) => Carried::Done(Done::Added(says)),
        Posted::No(why) => match place.remove(&file) {
            Ok(()) => Carried::No(why),
            Err(_) => Carried::Stopped { why, left: Left::Changed },
        },
        // the mailbox may be there, so its file stays
        Posted::NotKnown => Carried::NotSeen,
    }
}

/// What an order needs beyond the files of root.
#[must_use]
pub fn rights(order: &Order) -> &'static [Right] {
    match order {
        // the file with the password belongs to the program that reads it
        Order::AddMailbox { .. } => &[Right::Files],
    }
}

/// Carries the order out.
pub fn carry_out(order: Order, server: &dyn MailServer, place: &Place, rng: &mut dyn Rng) -> Carried<Done, No> {
    match order {
        Order::AddMailbox { address, password } => add_mailbox(server, place, &address, password, rng),
    }
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod mail_test;
