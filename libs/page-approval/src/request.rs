//! The request: "let this page on the servers", signed by the publisher of the page.

use azlin_sdt::{json::Json, proxy::valid_host, text::hex, OwnerKeys};
use azul_crypto::Rng;

use crate::{
    plain,
    signed::{self, object, words, Fields},
    Refused,
};

const HEADER: &str = "azlin-page-request 1";
const WITHDRAWN: &str = "azlin-page-withdrawal 1";
/// The most bytes of the name of a person.
pub const MAX_NAME: usize = 80;
/// The most bytes of the note.
pub const MAX_NOTE: usize = 500;
/// The days a request may wait, as the form offers them.
pub static DAYS: [u64; 4] = [1, 7, 14, 30];
/// The longest time a request may wait: 30 days.
pub const MAX_SECONDS: u64 = 30 * 86_400;
/// How far ahead of this clock a request may be dated.
pub const MAX_SKEW_SECONDS: u64 = 3_600;
/// The largest text of statements that goes with a request.
pub const MAX_STATEMENTS_BYTES: u64 = 8 * 1024 * 1024;

/// The number of a request: 16 random bytes, in digits the name of its folder.
pub type Id = [u8; 16];

/// What a person asks an admin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: Id,
    /// The fingerprint of the admin it is for ([`crate::admin::fingerprint`]).
    pub to: String,
    /// The first host of the page.
    pub host: String,
    pub version: u64,
    /// The root of the build: the hash of its signed `sdt.toml`.
    pub build: [u8; 32],
    /// The SHA-256 of the file as it lies on the drive.
    pub file: [u8; 32],
    pub size: u64,
    /// The SHA-256 and the size of the text of the statements, when it goes with the page.
    pub statements: Option<([u8; 32], u64)>,
    /// What the sender calls themself. A claim: a person is known by the key.
    pub name: String,
    pub note: String,
    pub issued: u64,
    pub until: u64,
}

/// A request whose signature holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRequest {
    pub request: Request,
    /// The id of the publisher that signed it.
    pub publisher: [u8; 32],
}

impl Request {
    /// A new random number for a request.
    ///
    /// # Errors
    ///
    /// `not-signed` when the random source fails.
    pub fn new_id(rng: &mut dyn Rng) -> Result<Id, Refused> {
        let mut id = [0u8; 16];
        rng.fill(&mut id).map_err(|_| Refused::new("not-signed", "the random source did not answer"))?;
        Ok(id)
    }

    fn check(&self) -> Result<(), Refused> {
        let bad = |why: &str| Err(Refused::new("malformed", why));
        if !valid_host(&self.host) {
            return bad("the host is no host name");
        }
        if self.version == 0 || self.size == 0 {
            return bad("a request names a version and a file");
        }
        if self.until <= self.issued || self.until - self.issued > MAX_SECONDS {
            return bad("a request waits from one second to 30 days");
        }
        if self.statements.is_some_and(|(_, size)| size == 0 || size > MAX_STATEMENTS_BYTES) {
            return bad("the text of the statements is too large");
        }
        if plain(&self.name, MAX_NAME) != self.name || plain(&self.note, MAX_NOTE) != self.note {
            return bad("the name and the note are plain words");
        }
        Ok(())
    }

    /// The signed text of the request.
    ///
    /// # Errors
    ///
    /// `malformed` for a request that a reader would refuse, `not-signed` when the key or the random source fails.
    pub fn sign(&self, owner: &OwnerKeys, rng: &mut dyn Rng) -> Result<String, Refused> {
        self.check()?;
        let (statements, statements_size) = self.statements.map_or((String::new(), 0), |(digest, size)| (hex(&digest), size));
        let value = object(vec![
            ("v", Json::Int(1)),
            ("id", words(&hex(&self.id))),
            ("to", words(&self.to)),
            ("host", words(&self.host)),
            ("version", Json::Int(self.version)),
            ("build", words(&hex(&self.build))),
            ("file", words(&hex(&self.file))),
            ("size", Json::Int(self.size)),
            ("statements", words(&statements)),
            ("statements_size", Json::Int(statements_size)),
            ("name", words(&self.name)),
            ("note", words(&self.note)),
            ("issued", Json::Int(self.issued)),
            ("until", Json::Int(self.until)),
        ]);
        signed::by_publisher(HEADER, &value, owner, rng)
    }

    /// Reads a signed request.
    ///
    /// # Errors
    ///
    /// `malformed` for a text that is none, `signature` when the signature does not hold.
    pub fn open(text: &str) -> Result<SignedRequest, Refused> {
        let (value, publisher) = signed::open_publisher(HEADER, text)?;
        let fields = Fields::of(&value, &["v", "id", "to", "host", "version", "build", "file", "size", "statements", "statements_size", "name", "note", "issued", "until"])?;
        if fields.number("v")? != 1 {
            return Err(Refused::new("malformed", "a request of another version"));
        }
        let statements = match (fields.text("statements", 64)?, fields.number("statements_size")?) {
            ("", 0) => None,
            (_, size) => Some((fields.digits("statements")?, size)),
        };
        let request = Request {
            id: fields.digits("id")?,
            to: hex(&fields.digits::<16>("to")?),
            host: fields.text("host", 253)?.to_string(),
            version: fields.number("version")?,
            build: fields.digits("build")?,
            file: fields.digits("file")?,
            size: fields.number("size")?,
            statements,
            name: fields.words("name", MAX_NAME)?,
            note: fields.words("note", MAX_NOTE)?,
            issued: fields.number("issued")?,
            until: fields.number("until")?,
        };
        request.check()?;
        Ok(SignedRequest { request, publisher })
    }
}

/// The signed text that takes the request `id` back.
///
/// # Errors
///
/// `not-signed` when the key or the random source fails.
pub fn withdrawal(id: &Id, owner: &OwnerKeys, rng: &mut dyn Rng) -> Result<String, Refused> {
    signed::by_publisher(WITHDRAWN, &object(vec![("id", words(&hex(id)))]), owner, rng)
}

/// Whether `text` takes the request `id` back, signed by `publisher`.
#[must_use]
pub fn is_withdrawn(text: &str, id: &Id, publisher: &[u8; 32]) -> bool {
    let Ok((value, signer)) = signed::open_publisher(WITHDRAWN, text) else { return false };
    signer == *publisher && Fields::of(&value, &["id"]).and_then(|fields| fields.digits::<16>("id")).is_ok_and(|named| named == *id)
}

#[cfg(test)]
#[path = "request_test.rs"]
mod tests;
