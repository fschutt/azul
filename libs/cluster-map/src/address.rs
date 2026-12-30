//! What a text that begins with `azlin://` means. There is this one reader for it, and its list is closed:
//!
//! ```text
//! azlin://203.0.113.7:12611/<key of the server>?map=<name of the root key>    a storage: an address with a port
//! azlin://203.0.113.7:12611/<key>?map=<root key>&account=<number>             the same, and an account there
//! azlin://203.0.113.7:12611/<key>?map=<root key>&account=<number>&person=<invitation>   an account that is there, for a new person in it
//! azlin://203.0.113.7:12611/<key>?map=<root key>&invite=<secret>&kind=team    the same, and a secret that opens an account there, for a team
//! azlin://meet/...   azlin://chat/...   azlin://drive/...                     one of our apps: a word
//! azlin://join/...   azlin://tasks/...  azlin://voucher/...
//! ```
//!
//! Everything else is refused, also a word that a later release may know. What stands behind the word of an app is for that app: it
//! reads the rest itself.
//!
//! **The text brings no trust.** Anybody can write one. It says where somebody can be reached and under which root key the map there
//! has to open ([`crate::open`]). Example: a mail has a text that leads to somebody else's server. The app gets a list there that is
//! signed under that somebody's root key, and shows his name and the short form of his key ([`fingerprint`]) before it goes on.
//!
//! The same servers stand in the DNS as TXT records ([`SeedRecord`]). A record has no root key in it: that one never comes from the DNS.

use std::fmt;
use std::net::{IpAddr, SocketAddr};

use azlin_seams::AccountKind;

use crate::names::{LinkId, RootId};

/// What every such text begins with.
pub const SCHEME: &str = "azlin://";

/// The UDP port of a storage server, when nobody chose another one.
pub const PORT: u16 = 12_611;

/// The longest text that is read. The longest one of ours is an invitation into a team, with an address in it.
pub const MOST: usize = 8 * 1024;

/// What an `azlin://` text means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AzlinText {
    /// A storage, by one of its servers.
    Storage(StorageAddress),
    /// A storage and an account in it: the square that a phone shows to a new laptop.
    Account(AccountAddress),
    /// An account in a storage, and the invitation of a new person into it. She gets no account of her own with it.
    Person(PersonAddress),
    /// A storage and the secret that opens an account in it: the operator has invited somebody.
    Invited(InvitedAddress),
    /// Something for one of our apps.
    App(AppText),
}

/// The apps that have such texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    /// A meeting.
    Meet,
    /// A room of the chat.
    Chat,
    /// Something in AzDrive.
    Drive,
    /// An invitation into a team.
    Join,
    /// A task of a project.
    Tasks,
    /// A code for storage that somebody has paid for, printed on paper.
    Voucher,
}

impl App {
    pub const ALL: [App; 6] = [
        App::Meet,
        App::Chat,
        App::Drive,
        App::Join,
        App::Tasks,
        App::Voucher,
    ];

    /// The word that stands for it in the text.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            App::Meet => "meet",
            App::Chat => "chat",
            App::Drive => "drive",
            App::Join => "join",
            App::Tasks => "tasks",
            App::Voucher => "voucher",
        }
    }
}

/// A text for an app: which one, and what stands behind its word.
#[derive(Clone, PartialEq, Eq)]
pub struct AppText {
    app: App,
    rest: String,
}

impl AppText {
    #[must_use]
    pub const fn app(&self) -> App {
        self.app
    }

    /// What stands behind `azlin://<word>/`, as it was written. It is never empty. Nobody has looked at it yet.
    #[must_use]
    pub fn rest(&self) -> &str {
        &self.rest
    }
}

/// Without the rest: for a meeting or an invitation that is the secret which opens it.
impl fmt::Debug for AppText {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("AppText")
            .field("app", &self.app)
            .finish_non_exhaustive()
    }
}

/// Writes the text again. Whoever shows it shows the secret in it too.
impl fmt::Display for AppText {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{SCHEME}{}/{}", self.app.word(), self.rest)
    }
}

/// Where a storage can be reached and who runs it: one server with the name of its key, and the name of the root key. The server is
/// only the way in. After the first contact the app knows the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageAddress {
    server: SocketAddr,
    key: LinkId,
    root: RootId,
}

impl StorageAddress {
    /// # Errors
    /// Nobody can be reached at `server` from another computer ([`NotRead::BadAddress`]).
    pub fn new(server: SocketAddr, key: LinkId, root: RootId) -> Result<StorageAddress, NotRead> {
        if !can_be_reached(&server) {
            return Err(NotRead::BadAddress);
        }
        Ok(StorageAddress { server, key, root })
    }

    /// Where the server listens (UDP).
    #[must_use]
    pub const fn server(&self) -> SocketAddr {
        self.server
    }

    /// The key that the server must prove.
    #[must_use]
    pub const fn key(&self) -> LinkId {
        self.key
    }

    /// The root key under which the map of the storage has to open.
    #[must_use]
    pub const fn root(&self) -> RootId {
        self.root
    }
}

/// The text of it: `azlin://203.0.113.7:12611/<key>?map=<root>`, and an IPv6 address in brackets.
impl fmt::Display for StorageAddress {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{SCHEME}{}/{}?map={}",
            self.server, self.key, self.root
        )
    }
}

/// The number of an account, as `AccountId` of libs/keys has it: 16 bytes, written as 32 hexadecimal digits in lower case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountNumber([u8; ACCOUNT_BYTES]);

const ACCOUNT_BYTES: usize = 16;

impl AccountNumber {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; ACCOUNT_BYTES]) -> AccountNumber {
        AccountNumber(bytes)
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8; ACCOUNT_BYTES] {
        &self.0
    }

    fn parse(text: &str) -> Option<AccountNumber> {
        let is_digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if text.len() != ACCOUNT_BYTES * 2 || !text.bytes().all(is_digit) {
            return None;
        }
        let number = u128::from_str_radix(text, 16).ok()?;
        Some(AccountNumber(number.to_be_bytes()))
    }
}

impl fmt::Display for AccountNumber {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{:032x}", u128::from_be_bytes(self.0))
    }
}

/// An account in a storage: `azlin://203.0.113.7:12611/<key>?map=<root>&account=<number>`.
///
/// The number says which account is meant and gives no right in it. Who gets in is for the devices that are in it already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountAddress {
    pub storage: StorageAddress,
    pub account: AccountNumber,
}

impl fmt::Display for AccountAddress {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}&account={}", self.storage, self.account)
    }
}

/// An invitation of a person into an account that is there: `azlin://203.0.113.7:12611/<key>?map=<root>&account=<number>&person=<invitation>`.
///
/// Example: Anna writes to Bob "come into my account" and puts this text into the mail. Bob's program asks him before it does anything,
/// and it opens no account for him. Whoever gets to see the text can answer in Bob's place, so Anna compares six words with Bob before
/// she lets anybody in, and a log never has the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonAddress {
    pub account: AccountAddress,
    pub invitation: PersonInvitation,
}

impl fmt::Display for PersonAddress {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}&person=", self.account)?;
        self.invitation
            .bytes()
            .iter()
            .try_for_each(|byte| write!(out, "{byte:02x}"))
    }
}

/// What an invitation of a person says, as `Invitation` of libs/storage-client writes it: from 50 to 98 bytes with a secret in them,
/// written as hexadecimal digits in lower case. This program part looks only at the length.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonInvitation(Vec<u8>);

/// The fewest and the most bytes of one.
const PERSON_BYTES: std::ops::RangeInclusive<usize> = 50..=98;

impl PersonInvitation {
    /// `None`: no invitation has so few or so many bytes.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Option<PersonInvitation> {
        PERSON_BYTES
            .contains(&bytes.len())
            .then_some(PersonInvitation(bytes))
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    fn parse(text: &str) -> Option<PersonInvitation> {
        // The length comes first: a long text is refused before anybody reads its digits.
        if text.len() % 2 != 0 || !PERSON_BYTES.contains(&(text.len() / 2)) {
            return None;
        }
        PersonInvitation::new(digits(text)?)
    }
}

/// Without the secret in it.
impl fmt::Debug for PersonInvitation {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("PersonInvitation(..)")
    }
}

/// The bytes of hexadecimal digits in lower case, two for each byte.
fn digits(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let pairs = text.as_bytes().chunks(2);
    pairs
        .map(|pair| match pair {
            [high, low] => Some(digit(*high)? << 4 | digit(*low)?),
            _ => None,
        })
        .collect()
}

/// An invitation to open an account in a storage: `azlin://203.0.113.7:12611/<key>?map=<root>&invite=<secret>&kind=<kind>`.
///
/// The operator has signed a plan for whoever shows this secret first, and `azctl account invite` shows the text. Whoever else gets to see
/// it can take the plan away from the one it is for, so a log never has it.
///
/// The app writes the first rules of the account before a server says anything about the plan, so the text says what the plan is for. Example:
/// the operator invites a company. Its account begins with the rules of a company: two admins for the large steps, and no files leave it. A
/// wrong word here gives nobody softer rules, because the servers compare the rules with the signed plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvitedAddress {
    pub storage: StorageAddress,
    pub secret: InvitationSecret,
    pub kind: AccountKind,
}

impl fmt::Display for InvitedAddress {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}&invite=", self.storage)?;
        self.secret
            .bytes()
            .iter()
            .try_for_each(|byte| write!(out, "{byte:02x}"))?;
        write!(out, "&kind={}", self.kind)
    }
}

/// The secret of an invitation, as `Voucher` of libs/wire has it: 32 random bytes, written as 64 hexadecimal digits in lower case.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct InvitationSecret([u8; INVITATION_BYTES]);

const INVITATION_BYTES: usize = 32;

impl InvitationSecret {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; INVITATION_BYTES]) -> InvitationSecret {
        InvitationSecret(bytes)
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8; INVITATION_BYTES] {
        &self.0
    }

    fn parse(text: &str) -> Option<InvitationSecret> {
        let is_digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if text.len() != INVITATION_BYTES * 2 || !text.bytes().all(is_digit) {
            return None;
        }
        let mut bytes = [0; INVITATION_BYTES];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
        }
        Some(InvitationSecret(bytes))
    }
}

/// Without the secret.
impl fmt::Debug for InvitationSecret {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("InvitationSecret(..)")
    }
}

/// Why a text is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotRead {
    /// It does not begin with [`SCHEME`]. Example: `https://example.org`.
    #[error("the text does not begin with {}", SCHEME)]
    OtherText,
    /// More than [`MOST`] bytes.
    #[error("the text is longer than {} characters", MOST)]
    TooLong,
    /// It has a space, a line break or another sign that shows nothing. A text that was copied in two pieces looks like this.
    #[error("the text has a space or a line break in it")]
    Broken,
    /// Neither an address with a port nor one of our words. Example: `azlin://example.org/a`.
    #[error("the text names neither a storage nor an app")]
    Unknown,
    /// One of our words, and nothing behind it.
    #[error("the text ends too early")]
    Empty,
    /// An address where no other computer is: port 0, `0.0.0.0`, one for many computers, or one that counts only on one computer.
    #[error("nobody can be reached at this address")]
    BadAddress,
    /// The name of the server's key is not there, or not whole.
    #[error("the key of the server is not whole")]
    NoKey,
    /// The name of the root key is not there, or not whole.
    #[error("the root key of the storage is not whole")]
    NoRoot,
    /// Behind the root key stands something else than one whole number of an account, with or without an invitation of a person behind it, or
    /// one whole secret of an invitation with the kind of the account behind it. Example: `&account=12`, `&new=1`, `&person=<invitation>` without
    /// an account before it, `&invite=<secret>` without `&kind=`.
    #[error("the text says something that this program does not know, or the number of the account or the invitation is not whole")]
    OddField,
}

impl AzlinText {
    /// Reads a text that somebody has pasted, scanned or clicked on. Space around it does not count. The word of an app and `azlin` may
    /// be in capitals: some programs that read a QR code hand them out like that.
    ///
    /// # Errors
    /// It is none of ours, or not whole.
    pub fn read(text: &str) -> Result<AzlinText, NotRead> {
        let text = text.trim();
        if text.len() > MOST {
            return Err(NotRead::TooLong);
        }
        let rest = after_scheme(text).ok_or(NotRead::OtherText)?;
        if rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(NotRead::Broken);
        }
        let (place, rest) = rest.split_once('/').unwrap_or((rest, ""));
        if let Ok(server) = place.parse::<SocketAddr>() {
            return storage(server, rest);
        }
        let app = App::ALL
            .into_iter()
            .find(|app| place.eq_ignore_ascii_case(app.word()))
            .ok_or(NotRead::Unknown)?;
        if rest.is_empty() {
            return Err(NotRead::Empty);
        }
        Ok(AzlinText::App(AppText {
            app,
            rest: rest.to_string(),
        }))
    }
}

/// What stands behind `azlin://`.
fn after_scheme(text: &str) -> Option<&str> {
    let (scheme, rest) = text.split_at_checked(SCHEME.len())?;
    scheme.eq_ignore_ascii_case(SCHEME).then_some(rest)
}

/// `<key>?map=<root>`, and behind it nothing, `&account=<number>`, `&account=<number>&person=<invitation>`, or `&invite=<secret>&kind=<kind>`. Each field
/// stands there once and in this order, so a text has one spelling. A field that this program does not know can be one that has to be kept to, so it does not go on
/// without it.
fn storage(server: SocketAddr, rest: &str) -> Result<AzlinText, NotRead> {
    let (key, fields) = rest.split_once('?').unwrap_or((rest, ""));
    let key = LinkId::parse(key).map_err(|_| NotRead::NoKey)?;
    let mut fields = fields.split('&');
    let root = fields.next().and_then(|field| field.strip_prefix("map="));
    let root = root.and_then(|root| RootId::parse(root).ok());
    let storage = StorageAddress::new(server, key, root.ok_or(NotRead::NoRoot)?)?;
    let Some(field) = fields.next() else {
        return Ok(AzlinText::Storage(storage));
    };
    let behind = fields.next();
    if fields.next().is_some() {
        return Err(NotRead::OddField);
    }
    let account = field
        .strip_prefix("account=")
        .and_then(AccountNumber::parse)
        .map(|account| AccountAddress { storage, account });
    let secret = field
        .strip_prefix("invite=")
        .and_then(InvitationSecret::parse);
    match (account, secret, behind) {
        (Some(account), _, None) => Ok(AzlinText::Account(account)),
        (Some(account), _, Some(person)) => {
            let invitation = person
                .strip_prefix("person=")
                .and_then(PersonInvitation::parse)
                .ok_or(NotRead::OddField)?;
            Ok(AzlinText::Person(PersonAddress {
                account,
                invitation,
            }))
        }
        (None, Some(secret), Some(kind)) => {
            let kind = kind
                .strip_prefix("kind=")
                .and_then(|kind| kind.parse().ok())
                .ok_or(NotRead::OddField)?;
            Ok(AzlinText::Invited(InvitedAddress {
                storage,
                secret,
                kind,
            }))
        }
        (None, Some(_), None) | (None, None, _) => Err(NotRead::OddField),
    }
}

/// Whether a packet to this address can arrive at one other computer. An address of this computer itself is fine: that is how a
/// storage is tried out.
fn can_be_reached(server: &SocketAddr) -> bool {
    let ip = server.ip().to_canonical();
    let is_for_one = match ip {
        IpAddr::V4(ip) => !ip.is_broadcast(),
        IpAddr::V6(_) => true,
    } && match server {
        SocketAddr::V4(_) => true,
        // The number of a network card means another card on each computer.
        SocketAddr::V6(server) => server.scope_id() == 0,
    };
    is_for_one && server.port() != 0 && !ip.is_unspecified() && !ip.is_multicast()
}

/// The short form of the name of a key, for a person who compares it with what somebody has told her:
/// `3F7A-91C2-0B5D-77E0-A41C`. Example: the name of a root key ([`RootId`]), which the operator tells his people, or the one of a key
/// that a server has made. A program never compares it, it has the whole name.
#[must_use]
pub fn fingerprint(name: &impl fmt::Display) -> String {
    let digits = name.to_string().to_uppercase();
    let groups: Vec<&str> = (0..5)
        .filter_map(|group| digits.get(group * 4..group * 4 + 4))
        .collect();
    groups.join("-")
}

/// One server of a storage as the DNS has it: `azlin1 s=203.0.113.7:12611 k=<key of the server>`, a TXT record.
///
/// A name has one record for each server that strangers may ask. The DNS is not believed: whoever writes the answer can only lead
/// the app to a server that does not get past the root key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedRecord {
    server: SocketAddr,
    key: LinkId,
}

/// The most servers that are taken out of the records of one name.
pub const MOST_RECORDS: usize = 16;

impl SeedRecord {
    /// # Errors
    /// Nobody can be reached at `server` from another computer ([`NotRead::BadAddress`]).
    pub fn new(server: SocketAddr, key: LinkId) -> Result<SeedRecord, NotRead> {
        if !can_be_reached(&server) {
            return Err(NotRead::BadAddress);
        }
        Ok(SeedRecord { server, key })
    }

    #[must_use]
    pub const fn server(&self) -> SocketAddr {
        self.server
    }

    /// The key that the server must prove.
    #[must_use]
    pub const fn key(&self) -> LinkId {
        self.key
    }

    /// The server in one record. `None` for a record of somebody else: a name can have several for other programs.
    #[must_use]
    pub fn read(text: &str) -> Option<SeedRecord> {
        let (server, key) = text.strip_prefix("azlin1 s=")?.split_once(" k=")?;
        SeedRecord::new(server.parse().ok()?, LinkId::parse(key).ok()?).ok()
    }

    /// The servers in all records of a name, each once, and at most [`MOST_RECORDS`].
    #[must_use]
    pub fn read_all(texts: &[String]) -> Vec<SeedRecord> {
        let mut found: Vec<SeedRecord> = Vec::new();
        for record in texts.iter().filter_map(|text| SeedRecord::read(text)) {
            if found.len() < MOST_RECORDS && !found.contains(&record) {
                found.push(record);
            }
        }
        found
    }
}

impl fmt::Display for SeedRecord {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "azlin1 s={} k={}", self.server, self.key)
    }
}

#[cfg(test)]
#[path = "address_test.rs"]
mod tests;
