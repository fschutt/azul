//! What a deploy key signs for one upload, or for one question about its site.
//!
//! ```text
//! azproxy-deploy 1
//! {"v":1,"site":"shop.example.org","do":"live","build":"64 HEX","version":12,"bytes":48211,"issued":1800000000,"nonce":"32 HEX","token":"","until":0,"commit":"1f2e3d4c5b6a"}
//! suite 3
//! signer HEX
//! signature HEX
//! ```
//!
//! `build` is the root of the package, so the ticket is for these bytes and no others. `token` is the hash of the secret in the link of a preview
//! and `until` its end; the link itself is made and known on the computer of the key only.
//!
//! A ticket is good for [`FRESH_SECONDS`] at the door of a server. The servers of a site hand it to each other later, and check it again.

use azlin_sdt::{
    json::{self, Json},
    text::{hex, unhex, unhex_vec},
    Suite,
};
use azul_crypto::Rng;

use super::{refused, Secret};
use crate::{
    plan::{HASH_BYTES, MAX_GRANT_SECONDS, MIN_GRANT_SECONDS},
    records::Refusal,
};

/// The first line of a ticket.
pub const HEADER: &str = "azproxy-deploy 1";
/// The label under which the hash of a ticket is signed.
const DOMAIN: &[u8] = b"azproxy-deploy-1 ticket";
/// The most bytes of a ticket.
pub const MAX_BYTES: usize = 24 * 1024;
/// How far the time of a ticket may be from the clock of the server that takes it.
pub const FRESH_SECONDS: u64 = 900;
/// The most characters of the commit.
pub const MAX_COMMIT: usize = 64;

/// What the key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Which version is live, which number is next. No file comes with it.
    Look,
    /// A version that only a browser with the link sees.
    Preview,
    /// A version that waits for a person.
    Ask,
    /// A version that is live at once.
    Live,
    /// The one-off setup of a site that is not set up yet ([`crate::firstrun`]): the order comes in place of a package, and `build` is its hash.
    Setup,
}

static WORDS: [(Do, &str); 5] = [(Do::Look, "look"), (Do::Preview, "preview"), (Do::Ask, "ask"), (Do::Live, "live"), (Do::Setup, "setup")];

impl Do {
    #[must_use]
    pub fn word(self) -> &'static str {
        WORDS.iter().find(|(what, _)| *what == self).map_or("look", |(_, word)| word)
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Do> {
        WORDS.iter().find(|(_, known)| *known == word).map(|(what, _)| *what)
    }
}

/// The preview that a ticket asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The hash of the secret of the link ([`crate::plan::token_hash`]).
    pub token: [u8; HASH_BYTES],
    /// Seconds since 1970 when the link ends.
    pub until: u64,
}

/// What is signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub site: String,
    pub what: Do,
    /// The root of the package; zero for a look.
    pub build: [u8; 32],
    pub version: u64,
    /// The size of the package.
    pub bytes: u64,
    pub issued: u64,
    pub nonce: [u8; 16],
    /// There for a preview and for nothing else.
    pub link: Option<Link>,
    /// The commit that the version was built from, for the list of the owner. Nothing is decided by it.
    pub commit: String,
}

/// Whether `text` can stand as a commit: what a forge writes, and nothing that a list would show wrongly.
#[must_use]
pub fn valid_commit(text: &str) -> bool {
    text.len() <= MAX_COMMIT && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

fn malformed(text: &str) -> Refusal {
    Refusal::new("deploy-ticket", text)
}

impl Ticket {
    /// A question about the site.
    #[must_use]
    pub fn look(site: &str, now: u64, nonce: [u8; 16]) -> Ticket {
        Ticket { site: site.to_string(), what: Do::Look, build: [0; 32], version: 0, bytes: 0, issued: now, nonce, link: None, commit: String::new() }
    }

    fn line(&self) -> String {
        let text = |text: &str| Json::Str(text.to_string());
        let link = self.link.as_ref();
        json::to_text(&Json::Obj(vec![
            ("v".to_string(), Json::Int(1)),
            ("site".to_string(), text(&self.site)),
            ("do".to_string(), text(self.what.word())),
            ("build".to_string(), Json::Str(hex(&self.build))),
            ("version".to_string(), Json::Int(self.version)),
            ("bytes".to_string(), Json::Int(self.bytes)),
            ("issued".to_string(), Json::Int(self.issued)),
            ("nonce".to_string(), Json::Str(hex(&self.nonce))),
            ("token".to_string(), Json::Str(link.map_or_else(String::new, |link| hex(&link.token)))),
            ("until".to_string(), Json::Int(link.map_or(0, |link| link.until))),
            ("commit".to_string(), text(&self.commit)),
        ]))
    }

    fn body(&self) -> String {
        format!("{HEADER}\n{}\n", self.line())
    }

    fn from_line(line: &str) -> Result<Ticket, Refusal> {
        let value = json::parse(line.as_bytes(), MAX_BYTES).map_err(|_| malformed("the ticket is no strict JSON"))?;
        let int = |name: &str| value.get(name).and_then(Json::as_int).ok_or_else(|| malformed("a number is missing in the ticket"));
        let text = |name: &str| value.get(name).and_then(Json::as_str).ok_or_else(|| malformed("a text is missing in the ticket"));
        if int("v")? != 1 {
            return Err(malformed("this program reads version 1 of a ticket"));
        }
        let link = match (text("token")?, int("until")?) {
            ("", 0) => None,
            (token, until) => Some(Link { token: unhex(token).ok_or_else(|| malformed("the token of a preview is a hash"))?, until }),
        };
        let ticket = Ticket {
            site: text("site")?.to_string(),
            what: Do::from_word(text("do")?).ok_or_else(|| malformed("a ticket is for look, preview, ask, live or setup"))?,
            build: unhex(text("build")?).ok_or_else(|| malformed("the build of a ticket is 64 hexadecimal digits"))?,
            version: int("version")?,
            bytes: int("bytes")?,
            issued: int("issued")?,
            nonce: unhex(text("nonce")?).ok_or_else(|| malformed("the nonce of a ticket is 32 hexadecimal digits"))?,
            link,
            commit: text("commit")?.to_string(),
        };
        let spans = |link: &Link| (MIN_GRANT_SECONDS..=MAX_GRANT_SECONDS).contains(&link.until.saturating_sub(ticket.issued));
        let good = match ticket.what {
            Do::Preview => ticket.link.as_ref().is_some_and(spans),
            _ => ticket.link.is_none(),
        };
        if !good || !valid_commit(&ticket.commit) || (ticket.what == Do::Look) != (ticket.bytes == 0) || !crate::store::valid_site_name(&ticket.site) {
            return Err(malformed("the parts of the ticket do not go together"));
        }
        if ticket.line() != line {
            return Err(malformed("the ticket is not written the one way it is written"));
        }
        Ok(ticket)
    }
}

/// A ticket with its signature, read and not yet checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub ticket: Ticket,
    /// The id of the key that says it signed: true only when [`Signed::holds`] is.
    pub key: [u8; 32],
    pub text: String,
    suite: Suite,
    signer: Vec<u8>,
    signature: Vec<u8>,
}

/// What is signed: the hash of the label and the first two lines.
fn message(suite: Suite, body: &str) -> [u8; 32] {
    suite.digest(&[DOMAIN, body.as_bytes()])
}

/// The text of `ticket`, signed with `secret`.
///
/// # Errors
///
/// `deploy-key` when the signature role refuses.
pub fn sign(ticket: &Ticket, secret: &Secret, rng: &mut dyn Rng) -> Result<String, Refusal> {
    let (suite, body) = (secret.suite(), ticket.body());
    let signer = suite.signer_public(secret.seed()).map_err(|error| refused(&error.detail))?;
    let signature = suite.sign(secret.seed(), &message(suite, &body), rng).map_err(|error| refused(&error.detail))?;
    Ok(format!("{body}suite {}\nsigner {}\nsignature {}\n", suite.id(), hex(&signer), hex(&signature)))
}

/// Reads the text of a ticket. Nothing is checked of its signature yet.
///
/// # Errors
///
/// `deploy-ticket`.
pub fn read(text: &str) -> Result<Signed, Refusal> {
    if text.len() > MAX_BYTES {
        return Err(malformed("the ticket is too long"));
    }
    let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or("").split('\n').collect();
    let [header, line, suite, signer, signature] = lines.as_slice() else { return Err(malformed("a ticket has five lines")) };
    let field = |line: &str, name: &str| line.strip_prefix(name).and_then(|rest| rest.strip_prefix(' ')).map(str::to_string).ok_or_else(|| malformed("a line of the ticket is out of place"));
    if *header != HEADER {
        return Err(malformed("a ticket begins with azproxy-deploy 1"));
    }
    let suite = field(suite, "suite")?.parse().ok().and_then(|id| Suite::from_id(id).ok()).filter(|suite| *suite == Suite::DEFAULT).ok_or_else(|| malformed("the suite of the ticket is none that deploy keys have"))?;
    let signer = unhex_vec(&field(signer, "signer")?).filter(|bytes| bytes.len() == suite.signer_public_bytes()).ok_or_else(|| malformed("the signer of the ticket is no key"))?;
    let signature = unhex_vec(&field(signature, "signature")?).filter(|bytes| bytes.len() == suite.signature_bytes()).ok_or_else(|| malformed("the signature of the ticket is none"))?;
    Ok(Signed { ticket: Ticket::from_line(line)?, key: suite.publisher_id(&signer), text: text.to_string(), suite, signer, signature })
}

impl Signed {
    /// Whether the key [`Signed::key`] signed it.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.suite.verify(&self.signer, &message(self.suite, &self.ticket.body()), &self.signature)
    }

    /// The name of its file: a hash of the text, so that one ticket has one file.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!("{}.txt", hex(&azul_crypto::hash::blake3_256(self.text.as_bytes())[..16]))
    }
}

#[cfg(all(test, unix))]
#[path = "ticket_test.rs"]
mod tests;
