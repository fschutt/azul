//! The two signed statements a map key makes about the keys below it, and their strict text form
//! (planning/architecture.md 1.2 rule 7, 2.11, 2.19, 4.1, 5.3; COMMANDS2 0.4 and `keys rotate`; PRICES 1;
//! build unit S45, lane W1-S45a).
//!
//! - A [`Cert`] says: "this public key is the `role` key of generation `generation`, valid from
//!   `not_before` (inclusive) to `not_after` (exclusive; none until revoked or superseded), called `name`".
//!   A map key generation, named by `voucher`, signs it under the domain [`CERT_DOMAIN`].
//! - A [`SignerRevocation`] says: "the `role` key with this id is believed compromised since `from`". A map key
//!   generation signs it under the domain [`REVOKE_DOMAIN`].
//!
//! Both are text, one `key=value` per line in one fixed order, every line ending in LF, `sig=` last. The
//! signed message is the text up to `sig=`; both signatures of the set cover `domain || 0x00 || message`
//! ([`signing_input`](crate::signing_input)). The text is canonical: a text is accepted only when the value
//! it decodes to writes back to the same text, so a statement has exactly one spelling and an unsigned
//! re-spelling of a signed one does not exist. Decoding refuses, each with its own [`TextError`]: an unknown
//! key, a repeated key, a key out of order, a missing key or `sig=`, text after `sig=`, a carriage return, a
//! NUL, a name outside printable ASCII, a number that is not canonical decimal, a window that is empty, a
//! base64 that is not canonical, a key of another suite or length than a document is signed with, a set that
//! lacks one of its two signatures, and an empty or over-long input.
//!
//! The certificate text (`MAX_TEXT` bounds both texts):
//!
//! ```text
//! azlin-key-v1
//! role=payments
//! generation=3
//! key=<base64 of the suite and the public keys of all its algorithms>
//! not_before=<unix seconds>
//! not_after=<unix seconds | none>
//! name=<name>
//! voucher=<map key id>
//! sig=<base64 of the signature set>
//! ```
//!
//! The revocation text:
//!
//! ```text
//! azlin-key-revoke-v1
//! role=payments
//! key=<96 hex digits: the key id>
//! from=<unix seconds>
//! voucher=<map key id>
//! sig=<base64 of the signature set>
//! ```

use azlin_proto::units::{AnyClock, ByteSize, UnixSecs};
use azlin_regbase::{BoundError, Domain, SetError, SignatureSet, SignerId, SignerPublic};

use crate::ids::{
    key_from_text, key_id_from_text, key_id_text, key_text, signature_from_text, signature_text,
    IdError, MapKeyId,
};
use crate::signer::{KeySigner, SignError};

/// The domain of a certificate's signature, and the first line of its text.
///
/// Caller: [`Cert::signed_text`] and [`Cert::issue`] in this crate; S42-INT's `MapKeys` implementation checks it.
pub const CERT_DOMAIN: Domain = Domain::new("azlin-key-v1");

/// The domain of a revocation's signature, and the first line of its text. Not [`CERT_DOMAIN`]: a signature
/// of one is never a signature of the other.
///
/// Caller: [`SignerRevocation::signed_text`] and [`SignerRevocation::issue`] in this crate; S42-INT's `MapKeys` implementation
/// checks it.
pub const REVOKE_DOMAIN: Domain = Domain::new("azlin-key-revoke-v1");

/// The most bytes of a [`Name`]: printable ASCII, so also its most characters.
///
/// Caller: [`Name::new`] in this crate.
pub const MAX_NAME: usize = 64;

/// The most bytes of a certificate or revocation text. A certificate has about 10,100: the public key is 3,504
/// characters and the two signatures are 6,356. A longer input is refused before it is split into lines.
///
/// Caller: the strict reader of [`Cert::parse`] and [`SignerRevocation::parse`] in this crate.
pub const MAX_TEXT: ByteSize = ByteSize::kib(16);

const CERT_KEYS: [&str; 8] = [
    "role",
    "generation",
    "key",
    "not_before",
    "not_after",
    "name",
    "voucher",
    "sig",
];
const REVOCATION_KEYS: [&str; 5] = ["role", "key", "from", "voucher", "sig"];
const SIG: &str = "sig";

/// What a key is for. Adding a role is a plan change (a new row in COMMANDS2 0.4), never a string.
///
/// One `Operator` role covers everything the operator key signs (link blocks, bans, holds and revocations:
/// architecture 4.1; `node_config` rows and leases: COMMANDS2 0.4; the payments service's admin requests:
/// PRICES 1); the owner decides whether a purpose needs its own role (drift row X-DELTA-W1S45A-1).
///
/// Seam: first caller is S13a (`Role::Payments`), S13c (`Role::Operator`) and S45d (`Role::Operator`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// The operator key: signs what takes access away and what the operator asks the services to do.
    Operator,
    /// The payments key: signs entitlements. It never signs maps (architecture 2.11), so a stolen
    /// payments key cannot add a server.
    Payments,
    /// The identity key of a metadata group, which certifies the keys that sign credentials. The signed map names it, so it has no
    /// certificate; it has a role because the operator can end it: a key that was stolen would otherwise sign credentials until the
    /// next map is on every server.
    Group,
}

/// Seam: first caller of these functions is S45-INT's `ctl.key_certs` loaders (the words of a stored text) and
/// S13a, S13c and S45d (which name the role they check).
impl Role {
    /// Every role.
    pub const ALL: [Role; 3] = [Role::Operator, Role::Payments, Role::Group];

    /// The word of the text form: `operator`, `payments` or `group`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Role::Operator => "operator",
            Role::Payments => "payments",
            Role::Group => "group",
        }
    }

    /// The role of a word of the text form; none for any other text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Role> {
        match text {
            "operator" => Some(Role::Operator),
            "payments" => Some(Role::Payments),
            "group" => Some(Role::Group),
            _ => None,
        }
    }
}

impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a [`Name`] is not one.
///
/// Seam: the error of [`Name::new`]; first caller is AzCtl's `keys rotate` (S45-INT).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    /// A name has at least one character.
    #[error("a name has at least one character")]
    Empty,
    /// A name is printable ASCII: letters, digits, punctuation and inner spaces.
    #[error("a name is printable ASCII (letters, digits, punctuation, inner spaces)")]
    NotPrintable,
    /// A name has at most [`MAX_NAME`] characters.
    #[error("a name has at most 64 characters")]
    TooLong,
    /// A name does not start or end with a space.
    #[error("a name does not start or end with a space")]
    EdgeSpace,
}

/// The name a key goes by (`payments-2027`, `ops laptop`): 1 to [`MAX_NAME`] printable ASCII characters, no
/// space at either end. For people; the directory never looks a key up by it.
///
/// Seam: first caller is AzCtl's `keys rotate payments|operator` (S45-INT), which names the new key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(String);

/// Seam: first caller of these functions is AzCtl's `keys rotate payments|operator` (S45-INT), which names the new
/// key, and the loaders that parse `name=`.
impl Name {
    /// The name `text`.
    ///
    /// # Errors
    ///
    /// [`NameError`], the first rule `text` breaks: empty, not printable ASCII, longer than [`MAX_NAME`], a
    /// space at an end.
    pub fn new(text: &str) -> Result<Name, NameError> {
        if text.is_empty() {
            return Err(NameError::Empty);
        }
        if !text.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Err(NameError::NotPrintable);
        }
        if text.len() > MAX_NAME {
            return Err(NameError::TooLong);
        }
        if text.starts_with(' ') || text.ends_with(' ') {
            return Err(NameError::EdgeSpace);
        }
        Ok(Name(text.to_owned()))
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a text is not a [`Cert`] or a [`SignerRevocation`], or why a value has no text: each refusal of the strict
/// decode has its own variant, so a test (and an operator reading a log) can tell them apart.
///
/// Seam: first caller is S45-INT's `ctl.key_certs` loaders, which report a refused row by its variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    /// The input is empty.
    #[error("the text is empty")]
    Empty,
    /// The input is longer than [`MAX_TEXT`].
    #[error("the text is longer than 16 KiB")]
    TooLong,
    /// The input holds a NUL byte.
    #[error("the text holds a NUL byte")]
    Nul,
    /// The input holds a carriage return: lines end in LF alone.
    #[error("the text holds a carriage return (lines end in LF alone)")]
    Crlf,
    /// The last line does not end in a newline.
    #[error("the text does not end in a newline")]
    NoFinalNewline,
    /// The first line is not the format line of this text (`azlin-key-v1` or `azlin-key-revoke-v1`).
    #[error("the first line is not the format line of this text")]
    WrongFormat,
    /// A line is not `key=value` of a key this text has.
    #[error("a line is not a key=value line of a known key")]
    UnknownKey,
    /// A key stands twice.
    #[error("{0}= stands twice")]
    DuplicateKey(&'static str),
    /// A key stands where another is due.
    #[error("{expected}= is due here, found {found}=")]
    OutOfOrder {
        /// The key the format puts here.
        expected: &'static str,
        /// The key that stands here.
        found: &'static str,
    },
    /// A key is missing.
    #[error("{0}= is missing")]
    MissingKey(&'static str),
    /// The text ends before its `sig=` line.
    #[error("sig= is missing")]
    MissingSig,
    /// There is text after the `sig=` line.
    #[error("there is text after the sig= line")]
    TrailingText,
    /// `role=` is no word of a [`Role`].
    #[error("the role is not operator, payments or group")]
    UnknownRole,
    /// A number is not canonical decimal (digits, no sign, no leading zero) or does not fit.
    #[error("{0}= is not a canonical decimal number that fits")]
    BadNumber(&'static str),
    /// `not_after` is not after `not_before`: the window holds no second.
    #[error("not_after is not after not_before")]
    EmptyWindow,
    /// The name is not a [`Name`].
    #[error("the name: {0}")]
    Name(#[from] NameError),
    /// A base64 value is not canonical standard base64.
    #[error("{0}= is not canonical base64")]
    BadBase64(&'static str),
    /// `key=` is no public key: a suite no document may be signed under, or another length than it says.
    #[error("key= is no public key: {0}")]
    Key(BoundError),
    /// `sig=` is no signature set, or one of its two signatures is missing.
    #[error("sig= is no signature set: {0}")]
    Signature(SetError),
    /// `voucher=` is not a [`MapKeyId`].
    #[error("voucher= is not a map key id")]
    BadVoucher,
    /// `key=` of a revocation is not 96 lower-case hex digits.
    #[error("key= is not a key id (96 lower-case hex digits)")]
    BadKeyId,
    /// The text decoded, but the value does not write back to it. No text of this crate's grammar does this
    /// (every field is checked against its one spelling); the check is the structure's own proof of the rule
    /// "a statement has exactly one text".
    #[error("the text is not the one spelling of the statement it decodes to")]
    NotCanonical,
}

/// Why a statement was not issued.
///
/// Seam: first caller is AzCtl's `keys rotate` and `keys revoke` (S45-INT).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IssueError {
    /// The statement has no valid text (an empty window, a negative time).
    #[error("{0}")]
    Text(#[from] TextError),
    /// The map key's signer made no signature.
    #[error("{0}")]
    Sign(#[from] SignError),
}

/// What a map key generation vouches for: that `key` is the `role` key of `generation`, valid at the times
/// `not_before <= t < not_after`.
///
/// `not_before` is inclusive and `not_after` exclusive; `None` means "until revoked or superseded". A rotation
/// is two statements with overlapping windows (the old key's ends where the new one's overlap has run its
/// course); the directory accepts a signature from either inside the overlap.
///
/// Seam: first caller is AzCtl's `keys rotate payments|operator` (S45-INT), which builds one and has the map
/// key sign it through [`Cert::issue`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    /// What the key is for.
    pub role: Role,
    /// Which generation of the role's key this is (a rotation makes the next one).
    pub generation: u32,
    /// The public key, one of each algorithm of its suite.
    pub key: SignerPublic,
    /// The first second the key is valid (inclusive).
    pub not_before: UnixSecs<AnyClock>,
    /// The first second the key is no longer valid (exclusive); `None`: until revoked or superseded.
    pub not_after: Option<UnixSecs<AnyClock>>,
    /// The name the key goes by.
    pub name: Name,
}

/// Caller: [`Cert::signed_text`] and [`Directory`](crate::Directory) in this crate.
impl Statement {
    /// Whether the statement can be written as text: times are not negative and the window holds a second.
    ///
    /// # Errors
    ///
    /// [`TextError::BadNumber`] for a negative time, [`TextError::EmptyWindow`] for `not_after` at or before
    /// `not_before`.
    pub fn validate(&self) -> Result<(), TextError> {
        if self.not_before.get() < 0 {
            return Err(TextError::BadNumber("not_before"));
        }
        if let Some(end) = self.not_after {
            if end.get() < 0 {
                return Err(TextError::BadNumber("not_after"));
            }
            if end <= self.not_before {
                return Err(TextError::EmptyWindow);
            }
        }
        Ok(())
    }

    /// Whether `at` is inside the window: `not_before <= at < not_after`.
    ///
    /// Seam: first caller is [`Directory::check`](crate::Directory::check).
    #[must_use]
    pub fn covers(&self, at: UnixSecs<AnyClock>) -> bool {
        self.not_before <= at
            && match self.not_after {
                Some(end) => at < end,
                None => true,
            }
    }
}

/// A [`Statement`] and the map key generation that vouches for it.
///
/// Text form: see the module. The signed message is [`Cert::signed_text`]; the signature covers
/// [`CERT_DOMAIN`] `|| 0x00 ||` that message.
///
/// A role key cannot vouch for itself: the voucher is a [`MapKeyId`], and a [`SignerId`] is no such thing (K8).
///
/// ```compile_fail,E0308
/// fn vouch_for_itself(cert: &mut azlin_keycert::Cert, role_key: azlin_keycert::SignerId) {
///     cert.voucher = role_key;
/// }
/// ```
///
/// The control: a map key's id is accepted where the voucher stands.
///
/// ```
/// fn vouch(cert: &mut azlin_keycert::Cert, map_key: azlin_keycert::MapKeyId) {
///     cert.voucher = map_key;
/// }
/// ```
///
/// Seam: first caller is [`Directory::add_cert`](crate::Directory::add_cert), called by the loaders of
/// `ctl.key_certs` (S45-INT: AzCtl writes the table, the payments service and the registry read it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cert {
    /// What is vouched for.
    pub statement: Statement,
    /// The map key generation that signed it. A [`MapKeyId`], never a role key's [`SignerId`]: a role key cannot
    /// vouch for itself.
    pub voucher: MapKeyId,
    /// The voucher's signatures over [`CERT_DOMAIN`] `|| 0x00 ||` [`Cert::signed_text`].
    pub sig: SignatureSet,
}

/// Seam: first caller of `issue` and `to_text` is AzCtl's `keys rotate` (S45-INT); of `parse`, the `ctl.key_certs`
/// loaders (S45-INT); `signed_text` is called by [`Directory::add_cert`](crate::Directory::add_cert) in this crate.
impl Cert {
    /// The text up to `sig=`: what the voucher signs.
    ///
    /// # Errors
    ///
    /// [`TextError`] when the statement has no valid text ([`Statement::validate`]).
    pub fn signed_text(&self) -> Result<String, TextError> {
        cert_text(&self.statement, &self.voucher)
    }

    /// The whole text: [`Cert::signed_text`] and the `sig=` line.
    ///
    /// # Errors
    ///
    /// [`TextError`] when the statement has no valid text.
    pub fn to_text(&self) -> Result<String, TextError> {
        let mut text = self.signed_text()?;
        text.push_str("sig=");
        text.push_str(&signature_text(&self.sig));
        text.push('\n');
        Ok(text)
    }

    /// The certificate of `statement`, signed by `signer` (a map key generation named `voucher`).
    ///
    /// # Errors
    ///
    /// [`IssueError`]: the statement has no valid text, or `signer` made no signature.
    ///
    /// Seam: first caller is AzCtl's `keys rotate` (S45-INT), with the map key's Keychain signer.
    pub fn issue(
        statement: Statement,
        voucher: MapKeyId,
        signer: &dyn KeySigner,
    ) -> Result<Cert, IssueError> {
        let text = cert_text(&statement, &voucher)?;
        let sig = signer.sign(&CERT_DOMAIN, text.as_bytes())?;
        Ok(Cert {
            statement,
            voucher,
            sig,
        })
    }

    /// The certificate of a text, strictly: see the module for what is refused.
    ///
    /// # Errors
    ///
    /// The [`TextError`] of the first thing wrong with `text`, reading it top to bottom.
    pub fn parse(text: &str) -> Result<Cert, TextError> {
        let split = split_text(text, CERT_DOMAIN.as_str(), &CERT_KEYS)?;
        let mut values = split.values.into_iter();
        let role = Role::parse(take(&mut values, "role")?).ok_or(TextError::UnknownRole)?;
        let generation = number_u32(take(&mut values, "generation")?, "generation")?;
        let key = public_key(take(&mut values, "key")?)?;
        let not_before = UnixSecs::new(number_i64(take(&mut values, "not_before")?, "not_before")?);
        let not_after = match take(&mut values, "not_after")? {
            "none" => None,
            other => Some(UnixSecs::new(number_i64(other, "not_after")?)),
        };
        let name = Name::new(take(&mut values, "name")?)?;
        let voucher =
            MapKeyId::new(take(&mut values, "voucher")?).map_err(|_| TextError::BadVoucher)?;
        let sig = signature(take(&mut values, "sig")?)?;
        let statement = Statement {
            role,
            generation,
            key,
            not_before,
            not_after,
            name,
        };
        statement.validate()?;
        let cert = Cert {
            statement,
            voucher,
            sig,
        };
        // the one spelling: what was read writes back to the text that was signed
        if cert.signed_text()? != split.signed {
            return Err(TextError::NotCanonical);
        }
        Ok(cert)
    }
}

/// The text of a certificate up to `sig=`: what the voucher signs.
fn cert_text(statement: &Statement, voucher: &MapKeyId) -> Result<String, TextError> {
    statement.validate()?;
    let not_after = match statement.not_after {
        Some(end) => end.get().to_string(),
        None => "none".to_owned(),
    };
    Ok(format!(
        "{}\nrole={}\ngeneration={}\nkey={}\nnot_before={}\nnot_after={not_after}\nname={}\nvoucher={voucher}\n",
        CERT_DOMAIN.as_str(),
        statement.role,
        statement.generation,
        key_text(&statement.key),
        statement.not_before.get(),
        statement.name.as_str(),
    ))
}

/// "The `role` key with this id is believed compromised since `from`": an operator-wide statement of the map
/// key, retroactive by design. A key is invalid at every time from `from` on, so a signature the key made
/// before `from` still verifies at a time before `from`, and none verifies at or after it (planning
/// 4.1, 5.3; the plan describes the revocation of a payments or operator key nowhere else, drift row
/// X-DELTA-W1S45A-3).
///
/// It is not the `Revocation` of azlin-proto. That one is a row of a drive: it ends the credentials of a member, and it is dated a few
/// seconds ahead, because the servers may just have made one. Here somebody else can hold the key, so `from` can lie in the past and
/// nothing is added to it.
///
/// Text form: see the module. The signed message is [`SignerRevocation::signed_text`]; the signature covers
/// [`REVOKE_DOMAIN`] `|| 0x00 ||` that message.
///
/// Seam: first caller is [`Directory::add_revocation`](crate::Directory::add_revocation), called by the
/// loaders of `ctl.key_certs` (S45-INT) and written by AzCtl's `keys revoke` (S45-INT).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerRevocation {
    /// The role of the revoked key.
    pub role: Role,
    /// The revoked key.
    pub key: SignerId,
    /// The first second the key is invalid (inclusive).
    pub from: UnixSecs<AnyClock>,
    /// The map key generation that signed it.
    pub voucher: MapKeyId,
    /// The voucher's signatures over [`REVOKE_DOMAIN`] `|| 0x00 ||` [`SignerRevocation::signed_text`].
    pub sig: SignatureSet,
}

/// Seam: first caller of `issue` and `to_text` is AzCtl's `keys revoke` (S45-INT); of `parse`, the `ctl.key_certs`
/// loaders (S45-INT); `signed_text` is called by [`Directory::add_revocation`](crate::Directory::add_revocation) in
/// this crate.
impl SignerRevocation {
    /// The text up to `sig=`: what the voucher signs.
    ///
    /// # Errors
    ///
    /// [`TextError::BadNumber`] for a negative `from`: it has no text.
    pub fn signed_text(&self) -> Result<String, TextError> {
        revocation_text(self.role, &self.key, self.from, &self.voucher)
    }

    /// The whole text: [`SignerRevocation::signed_text`] and the `sig=` line.
    ///
    /// # Errors
    ///
    /// [`TextError`] when the revocation has no valid text.
    pub fn to_text(&self) -> Result<String, TextError> {
        let mut text = self.signed_text()?;
        text.push_str("sig=");
        text.push_str(&signature_text(&self.sig));
        text.push('\n');
        Ok(text)
    }

    /// The revocation of the `role` key `key` from `from`, signed by `signer` (a map key generation named
    /// `voucher`).
    ///
    /// # Errors
    ///
    /// [`IssueError`]: the revocation has no valid text, or `signer` made no signature.
    ///
    /// Seam: first caller is AzCtl's `keys revoke` (S45-INT), with the map key's Keychain signer.
    pub fn issue(
        role: Role,
        key: SignerId,
        from: UnixSecs<AnyClock>,
        voucher: MapKeyId,
        signer: &dyn KeySigner,
    ) -> Result<SignerRevocation, IssueError> {
        let text = revocation_text(role, &key, from, &voucher)?;
        let sig = signer.sign(&REVOKE_DOMAIN, text.as_bytes())?;
        Ok(SignerRevocation {
            role,
            key,
            from,
            voucher,
            sig,
        })
    }

    /// The revocation of a text, strictly: see the module for what is refused.
    ///
    /// # Errors
    ///
    /// The [`TextError`] of the first thing wrong with `text`, reading it top to bottom.
    pub fn parse(text: &str) -> Result<SignerRevocation, TextError> {
        let split = split_text(text, REVOKE_DOMAIN.as_str(), &REVOCATION_KEYS)?;
        let mut values = split.values.into_iter();
        let role = Role::parse(take(&mut values, "role")?).ok_or(TextError::UnknownRole)?;
        let key = key_id_from_text(take(&mut values, "key")?).map_err(|_| TextError::BadKeyId)?;
        let from = UnixSecs::new(number_i64(take(&mut values, "from")?, "from")?);
        let voucher =
            MapKeyId::new(take(&mut values, "voucher")?).map_err(|_| TextError::BadVoucher)?;
        let sig = signature(take(&mut values, "sig")?)?;
        let revocation = Self {
            role,
            key,
            from,
            voucher,
            sig,
        };
        // the one spelling: what was read writes back to the text that was signed
        if revocation.signed_text()? != split.signed {
            return Err(TextError::NotCanonical);
        }
        Ok(revocation)
    }
}

/// The text of a revocation up to `sig=`: what the voucher signs.
fn revocation_text(
    role: Role,
    key: &SignerId,
    from: UnixSecs<AnyClock>,
    voucher: &MapKeyId,
) -> Result<String, TextError> {
    if from.get() < 0 {
        return Err(TextError::BadNumber("from"));
    }
    Ok(format!(
        "{}\nrole={role}\nkey={}\nfrom={}\nvoucher={voucher}\n",
        REVOKE_DOMAIN.as_str(),
        key_id_text(key),
        from.get(),
    ))
}

// ---- the strict reader ------------------------------------------------------------------------------

/// A text split into the values of its keys.
struct Split<'a> {
    /// The value of each key, in the order of the key list; the last is `sig=`'s.
    values: Vec<&'a str>,
    /// The text up to `sig=`: what the voucher signed.
    signed: &'a str,
}

/// The values of `text`, which must be `format`, then every key of `keys` once, in order, `key=value` per line,
/// each line ending in LF, nothing after the last. The bound on the input comes first, so a large text is never
/// split.
fn split_text<'a>(
    text: &'a str,
    format: &'static str,
    keys: &'static [&'static str],
) -> Result<Split<'a>, TextError> {
    if text.is_empty() {
        return Err(TextError::Empty);
    }
    if ByteSize::of_len(text.len()) > MAX_TEXT {
        return Err(TextError::TooLong);
    }
    if text.contains('\0') {
        return Err(TextError::Nul);
    }
    if text.contains('\r') {
        return Err(TextError::Crlf);
    }
    let Some(body) = text.strip_suffix('\n') else {
        return Err(TextError::NoFinalNewline);
    };
    let lines: Vec<&str> = body.split('\n').collect();
    let Some((first, rest)) = lines.split_first() else {
        return Err(TextError::Empty);
    };
    if *first != format {
        return Err(TextError::WrongFormat);
    }
    let mut values = Vec::with_capacity(keys.len());
    for (index, expected) in keys.iter().enumerate() {
        let Some(line) = rest.get(index) else {
            return Err(if *expected == SIG {
                TextError::MissingSig
            } else {
                TextError::MissingKey(expected)
            });
        };
        let Some((key, value)) = line.split_once('=') else {
            return Err(TextError::UnknownKey);
        };
        if key != *expected {
            return Err(misplaced(key, index, expected, keys, rest));
        }
        values.push(value);
    }
    if rest.len() > keys.len() {
        return Err(TextError::TrailingText);
    }
    let Some(sig) = values.last() else {
        return Err(TextError::MissingSig);
    };
    let tail = format!("{SIG}={sig}\n");
    let Some(signed) = text.strip_suffix(tail.as_str()) else {
        return Err(TextError::MissingSig);
    };
    Ok(Split { values, signed })
}

/// Why the line with key `found` is not the key `expected` that is due at `index`: no key of the format, a key
/// already seen, a key due later (out of order), or the due key is missing altogether.
fn misplaced(
    found: &str,
    index: usize,
    expected: &'static str,
    keys: &'static [&'static str],
    rest: &[&str],
) -> TextError {
    let Some(known) = keys.iter().find(|k| **k == found) else {
        return TextError::UnknownKey;
    };
    if keys.iter().take(index).any(|k| k == known) {
        return TextError::DuplicateKey(known);
    }
    let due_later = rest
        .iter()
        .skip(index)
        .filter_map(|line| line.split_once('='))
        .any(|(key, _)| key == expected);
    if due_later {
        TextError::OutOfOrder {
            expected,
            found: known,
        }
    } else {
        TextError::MissingKey(expected)
    }
}

/// The next value of the split, which has one per key of the format (a missing one is the key's own error).
fn take<'a>(
    values: &mut std::vec::IntoIter<&'a str>,
    key: &'static str,
) -> Result<&'a str, TextError> {
    values.next().ok_or(TextError::MissingKey(key))
}

/// Digits only, no sign, no leading zero (`0` alone is fine).
fn canonical_decimal(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

fn number_u32(text: &str, key: &'static str) -> Result<u32, TextError> {
    if !canonical_decimal(text) {
        return Err(TextError::BadNumber(key));
    }
    text.parse::<u32>().map_err(|_| TextError::BadNumber(key))
}

fn number_i64(text: &str, key: &'static str) -> Result<i64, TextError> {
    if !canonical_decimal(text) {
        return Err(TextError::BadNumber(key));
    }
    text.parse::<i64>().map_err(|_| TextError::BadNumber(key))
}

fn public_key(text: &str) -> Result<SignerPublic, TextError> {
    key_from_text(text).map_err(|e| match e {
        IdError::Key(why) => TextError::Key(why),
        IdError::Base64 | IdError::Signature(_) | IdError::KeyIdHex | IdError::MapKeyId => {
            TextError::BadBase64("key")
        }
    })
}

fn signature(text: &str) -> Result<SignatureSet, TextError> {
    signature_from_text(text).map_err(|e| match e {
        IdError::Signature(why) => TextError::Signature(why),
        IdError::Base64 | IdError::Key(_) | IdError::KeyIdHex | IdError::MapKeyId => {
            TextError::BadBase64("sig")
        }
    })
}
