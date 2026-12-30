//! The recovery kit: one text that brings a cluster back when every server and every computer of the operator is gone.
//!
//! It is printed when the cluster is founded, and again when the off-site copy moves, and lies in a safe. It holds:
//! - the **root key**, which vouches for a new map key, so the apps accept the maps of the new servers;
//! - the **next map key** and the **key of the approver**, so the operator signs maps and names a new phone at once;
//! - the **off-site copy**: its address, a login that can only read, and the key that seals the names of its files. Without that key no
//!   file of the copy has a name any more;
//! - the key that opens the daily **export of the databases**, which lies in the same copy, and the secrets repository.
//!
//! **Whoever has the sheet has the cluster.** It never goes to a server, into a log or into a mail. The login in it can only read, so a
//! thief who finds the sheet cannot also delete the copy.
//!
//! **What it cannot do.** The data of the customers stays encrypted with their own keys: the kit gives back the packs, not their content.

use std::fmt;

use azlin_proto::keys::STRONG;
use azlin_proto::placement::names::{ClusterName, RootId};
use azlin_proto::placement::sign::{Issuer, MapTrust, PublicKeys, RootKey};
use azlin_proto::time::{day_start, days_from_civil, ymd};
use azlin_proto::units::UnixSecs;
use azlin_proto::{b64, b64_decode};
use azul_crypto::kdf::{kdf, Context};
use azul_crypto::recovery_code::code_from_text;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::SigningKeys;
use azul_crypto::{CryptoError, Rng, Secret};
use zeroize::Zeroizing;

use crate::keys::each;
use crate::kit_text::{self, code, letters, plain, Lines};

/// The bytes of the secret that a root key, a map key or the approver's key is made from.
const SEED_BYTES: usize = 32;

/// The most bytes that a sheet has.
pub const SHEET_MAX: usize = kit_text::TEXT_MAX;

each! {
    /// A line of the kit, in the order of the sheet.
    Part {
        /// The name of the cluster.
        Cluster,
        /// The day the kit was made: of two sheets the newer one counts.
        Made,
        Root,
        NextMapKey,
        Approver,
        /// Where the off-site copy lies, or `none`.
        CopyUrl,
        CopyUser,
        CopyPassword,
        /// The key that seals the names and the lists of the copy.
        CopySeal,
        /// The certificates by which the provider of the copy is known, when it is not one of the usual ones.
        CopyRoots,
        /// The strong key that opens the export of the databases and the secrets repository.
        Export,
        /// The age key from before it.
        ExportOlder,
    }
}

impl Part {
    /// The word on the sheet.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Part::Cluster => "cluster",
            Part::Made => "made",
            Part::Root => "root",
            Part::NextMapKey => "next-map-key",
            Part::Approver => "approver",
            Part::CopyUrl => "copy-url",
            Part::CopyUser => "copy-user",
            Part::CopyPassword => "copy-password",
            Part::CopySeal => "copy-key",
            Part::CopyRoots => "copy-certificates",
            Part::Export => "databases",
            Part::ExportOlder => "databases-older",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Part> {
        let named = |part: &&Part| part.name().eq_ignore_ascii_case(name);
        Part::ALL.iter().find(named).copied()
    }
}

/// Why a kit cannot be made, or a text is no kit. It never repeats what the text says, which is secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KitError {
    #[error("this is no recovery kit: its first line is azlin-recovery-kit-1")]
    NotAKit,
    #[error("this recovery kit was made by another version of AzCtl: open it with that one")]
    OtherVersion,
    #[error("this is too long for a recovery kit")]
    TooLong,
    #[error("the line `{}` has a typing error", .0.name())]
    Mistyped(Part),
    #[error("the line `{}` is missing", .0.name())]
    Missing(Part),
    #[error("the line `{}` is there twice", .0.name())]
    Twice(Part),
    /// A cluster without an off-site copy has no line about one.
    #[error("the line `{}` belongs to an off-site copy, and the kit says that there is none", .0.name())]
    Unexpected(Part),
    /// [`Typing::line`].
    #[error("a line begins with one of the words of the sheet and a colon, such as `root:`")]
    UnknownLine,
    #[error("a line is missing, or lines of two sheets are mixed: the last line does not fit the ones above it")]
    NotWhole,
    #[error("`{}` is empty", .0.name())]
    Empty(Part),
    #[error("this login of the off-site copy can also write: whoever finds the sheet could delete the copy. Make a login at the provider that can only read")]
    LoginWrites,
    #[error("whether this login of the off-site copy can only read is not known, because the provider did not answer")]
    LoginNotTried,
    #[error("this is no key for the export of the databases (`s3:` and 32 bytes as base64, or AGE-SECRET-KEY-1 and 58 letters and digits)")]
    NotAnExportKey,
    /// [`RecoveryKit::from_codes`].
    #[error("code {nr} of {of} is missing")]
    CodeMissing { nr: usize, of: usize },
    #[error("these codes are of two different sheets")]
    CodesMixed,
    /// [`RecoveryKit::new_map_key`]. An empty list is a list that was not read, not a cluster without a map key.
    #[error("no map key that the root key vouches for is known, so the number of the next one is not known either: read the table map_keys out of the export, or give the highest number that an app or a server names")]
    NoKeyKnown,
    #[error("there is no number left for another map key")]
    NumbersUsedUp,
    #[error("{0}")]
    Crypto(CryptoError),
}

impl From<CryptoError> for KitError {
    fn from(why: CryptoError) -> KitError {
        KitError::Crypto(why)
    }
}

impl From<azul_crypto::error::RngError> for KitError {
    fn from(why: azul_crypto::error::RngError) -> KitError {
        KitError::Crypto(why.into())
    }
}

/// What the provider said when the login tried to write a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteTried {
    /// It refused: the login can only read.
    Refused,
    /// It took the file.
    Taken,
    /// It did not answer, or with something else.
    NoAnswer,
}

/// A login at the provider of the off-site copy that can only read.
#[derive(Clone, PartialEq, Eq)]
pub struct ReadOnlyLogin {
    user: String,
    password: Zeroizing<String>,
}

impl ReadOnlyLogin {
    /// The login, once somebody has tried to write with it.
    ///
    /// # Errors
    /// It can write, or nobody knows; the user or the password is empty.
    pub fn proven(
        user: &str,
        password: &str,
        tried: WriteTried,
    ) -> Result<ReadOnlyLogin, KitError> {
        match tried {
            WriteTried::Refused => {}
            WriteTried::Taken => return Err(KitError::LoginWrites),
            WriteTried::NoAnswer => return Err(KitError::LoginNotTried),
        }
        not_empty(Part::CopyUser, user)?;
        not_empty(Part::CopyPassword, password)?;
        Ok(ReadOnlyLogin {
            user: user.to_string(),
            password: Zeroizing::new(password.to_string()),
        })
    }

    #[must_use]
    pub fn user(&self) -> &str {
        &self.user
    }

    #[must_use]
    pub fn password(&self) -> &str {
        &self.password
    }
}

impl fmt::Debug for ReadOnlyLogin {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "ReadOnlyLogin({}, ..)", self.user)
    }
}

/// How the off-site copy is opened.
#[derive(Debug, PartialEq, Eq)]
pub struct OffsiteCopy {
    /// The address of the copy, as `[offsite] url` in node.toml has it.
    pub url: String,
    pub login: ReadOnlyLogin,
    /// The key that seals the names and the lists of the copy, as `[offsite] key` in node.toml has it.
    pub seal: Secret<32>,
    /// The certificates by which the provider is known, as `[offsite] roots` in node.toml has them. Empty for the usual ones.
    pub roots: Vec<String>,
}

/// Whether the cluster keeps an off-site copy.
#[derive(Debug, PartialEq, Eq)]
pub enum OffSite {
    /// It keeps none: with this kit come the keys, and no file.
    None,
    At(Box<OffsiteCopy>),
}

/// What opens the export of the databases: the private half of a key that the servers seal the export to. It is the identity of the
/// operator's computer, which opens the secrets repository too.
#[derive(PartialEq, Eq)]
pub enum ExportKey {
    /// The strong key (P-384 with ML-KEM-1024) that `azctl secrets init` makes, as the 32 bytes it is made from.
    Strong(Secret<32>),
    /// A key of the program age. The servers seal to it for as long as one computer of the operator has only such a key.
    Older(AgeKey),
    /// The strong one, and the one before it: exports that were made before the change open only with the older key.
    Both(Secret<32>, AgeKey),
}

/// A private key of the program age.
#[derive(PartialEq, Eq)]
pub struct AgeKey(Zeroizing<String>);

impl AgeKey {
    /// Reads the form of the program age: `AGE-SECRET-KEY-1` and 58 letters and digits.
    ///
    /// # Errors
    /// Any other text. Whether the key opens anything is for the caller to try.
    pub fn parse(text: &str) -> Result<AgeKey, KitError> {
        const HEAD: &str = "AGE-SECRET-KEY-1";
        const LETTERS: &str = "QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7L";
        let text = Zeroizing::new(text.trim().to_ascii_uppercase());
        match text.strip_prefix(HEAD) {
            Some(rest) if rest.len() == 58 && rest.chars().all(|c| LETTERS.contains(c)) => {
                Ok(AgeKey(text))
            }
            _ => Err(KitError::NotAnExportKey),
        }
    }

    /// The text that the program age reads.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl ExportKey {
    /// Reads the identity as the keychain of the operator's computer has it: the strong key, the age key, or both with a space between.
    ///
    /// # Errors
    /// It is empty, a word of it is no key, or a kind of key is there twice.
    pub fn parse(entry: &str) -> Result<ExportKey, KitError> {
        let mut strong = None;
        let mut older = None;
        for word in entry.split_whitespace() {
            let twice = match word.strip_prefix(STRONG) {
                Some(seed) => strong.replace(strong_seed(seed)?).is_some(),
                None => older.replace(AgeKey::parse(word)?).is_some(),
            };
            if twice {
                return Err(KitError::NotAnExportKey);
            }
        }
        ExportKey::of(strong, older).ok_or(KitError::NotAnExportKey)
    }

    fn of(strong: Option<Secret<32>>, older: Option<AgeKey>) -> Option<ExportKey> {
        match (strong, older) {
            (Some(strong), Some(older)) => Some(ExportKey::Both(strong, older)),
            (Some(strong), None) => Some(ExportKey::Strong(strong)),
            (None, Some(older)) => Some(ExportKey::Older(older)),
            (None, None) => None,
        }
    }

    #[must_use]
    pub const fn strong(&self) -> Option<&Secret<32>> {
        match self {
            ExportKey::Strong(strong) | ExportKey::Both(strong, _) => Some(strong),
            ExportKey::Older(_) => None,
        }
    }

    #[must_use]
    pub const fn older(&self) -> Option<&AgeKey> {
        match self {
            ExportKey::Older(older) | ExportKey::Both(_, older) => Some(older),
            ExportKey::Strong(_) => None,
        }
    }

    /// The entry for the keychain of a new computer, as [`ExportKey::parse`] reads it.
    #[must_use]
    pub fn entry(&self) -> Zeroizing<String> {
        // room for both at once: a text that grows leaves its older, shorter self behind in memory
        let mut out = Zeroizing::new(String::with_capacity(160));
        if let Some(strong) = self.strong() {
            out.push_str(STRONG);
            out.push_str(&Zeroizing::new(b64(strong.expose())));
        }
        if let Some(older) = self.older() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(older.expose());
        }
        out
    }
}

fn strong_seed(text: &str) -> Result<Secret<32>, KitError> {
    let bytes = Zeroizing::new(b64_decode(text).ok_or(KitError::NotAnExportKey)?);
    let seed = <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| KitError::NotAnExportKey)?;
    Ok(Secret::new(seed))
}

impl fmt::Debug for AgeKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("AgeKey(..)")
    }
}

impl fmt::Debug for ExportKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            ExportKey::Strong(_) => "ExportKey(strong)",
            ExportKey::Older(_) => "ExportKey(age)",
            ExportKey::Both(..) => "ExportKey(strong, age)",
        })
    }
}

/// What a kit is made from, beside the keys.
#[derive(Debug)]
pub struct About {
    pub cluster: ClusterName,
    pub made: UnixSecs,
    pub copy: OffSite,
    pub export: ExportKey,
}

/// The kit itself. It is wiped from memory when it goes, and `{:?}` shows the names of the cluster and the root key only.
pub struct RecoveryKit {
    cluster: ClusterName,
    /// The first second of the day.
    made: UnixSecs,
    root: RootKey,
    next_map_key: Secret<SEED_BYTES>,
    approver: Secret<SEED_BYTES>,
    copy: OffSite,
    export: ExportKey,
}

impl fmt::Debug for RecoveryKit {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "RecoveryKit({}, {})", self.cluster, self.root.id())
    }
}

/// The bytes of a QR code of the kit. The codes of AzCtl hold 666 bytes at most.
const CODE_BYTES_MAX: usize = 600;
/// The first word of such a code.
const CODE_HEAD: &str = "azlin-kit-code-1";

/// What a line does to the sheet that somebody types in.
#[derive(Debug)]
pub enum Typed {
    /// The line is right, and there are more.
    GoesOn,
    /// It was the last one, and all of them fit together.
    Whole(Box<RecoveryKit>),
}

/// A sheet that a person types in, one line after the other. Each line is held against its own digits at once, so a typing error costs one
/// line and not the whole sheet.
///
/// *Example:* he types the line `root:` and has read an 8 as a B. He hears that this line is wrong and types it once more; the two lines
/// above it stay.
#[derive(Default)]
pub struct Typing {
    lines: Vec<(Part, Zeroizing<String>)>,
}

impl Typing {
    /// Takes one line. One that was left out may come later: the lines are put into the order of the sheet. A line that is typed once more
    /// takes the place of the one before, and the first line of a sheet begins anew. So whoever has mixed two sheets gets out of it.
    ///
    /// # Errors
    /// What is wrong with this line. It was not taken, and those before it stay.
    pub fn line(&mut self, typed: &str) -> Result<Typed, KitError> {
        match kit_text::line(typed)? {
            kit_text::Line::Empty => Ok(Typed::GoesOn),
            kit_text::Line::Head => {
                self.lines.clear();
                Ok(Typed::GoesOn)
            }
            kit_text::Line::Of(part) => {
                self.lines.retain(|(before, _)| *before != part);
                self.lines.push((part, Zeroizing::new(typed.to_string())));
                self.lines.sort_by_key(|(part, _)| *part);
                Ok(Typed::GoesOn)
            }
            kit_text::Line::All => {
                let lines = self.lines.iter().map(|(_, line)| line.as_str());
                let size = lines.clone().map(|line| line.len() + 1).sum::<usize>();
                let whole = kit_text::HEAD.len() + 1 + size + typed.len();
                let mut text = Zeroizing::new(String::with_capacity(whole));
                for line in std::iter::once(kit_text::HEAD).chain(lines) {
                    text.push_str(line);
                    text.push('\n');
                }
                text.push_str(typed);
                RecoveryKit::from_text(&text).map(|kit| Typed::Whole(Box::new(kit)))
            }
        }
    }
}

/// How many lines there are, and no line.
impl fmt::Debug for Typing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Typing({} lines)", self.lines.len())
    }
}

impl RecoveryKit {
    /// A kit for a cluster whose root key is at hand: at the founding, or again, when the off-site copy has moved.
    ///
    /// # Errors
    /// A value is empty, the kit gets too long for a sheet, or the random source fails.
    pub fn make(about: About, root: RootKey, rng: &mut dyn Rng) -> Result<RecoveryKit, KitError> {
        let kit = RecoveryKit {
            cluster: about.cluster,
            made: UnixSecs::new(day_start(about.made.get())),
            root,
            next_map_key: random_seed(rng)?,
            approver: random_seed(rng)?,
            copy: about.copy,
            export: about.export,
        };
        kit.checked()
    }

    fn checked(self) -> Result<RecoveryKit, KitError> {
        match &self.copy {
            OffSite::None => {}
            OffSite::At(copy) => {
                not_empty(Part::CopyUrl, &copy.url)?;
                for root in &copy.roots {
                    not_empty(Part::CopyRoots, root)?;
                }
            }
        }
        if self.to_text().len() > kit_text::TEXT_MAX {
            return Err(KitError::TooLong);
        }
        Ok(self)
    }

    #[must_use]
    pub const fn cluster(&self) -> ClusterName {
        self.cluster
    }

    /// The name of the root key with that of the cluster: whom a reader of maps believes.
    #[must_use]
    pub fn issuer(&self) -> Issuer {
        Issuer {
            root: self.root(),
            cluster: self.cluster,
        }
    }

    /// The first second of the day on which it was made.
    #[must_use]
    pub const fn made(&self) -> UnixSecs {
        self.made
    }

    /// The name of the root key: the same one that stands in the connection texts of the cluster.
    #[must_use]
    pub fn root(&self) -> RootId {
        self.root.id()
    }

    /// The root key itself, for the steps that vouch or settle.
    #[must_use]
    pub const fn root_key(&self) -> &RootKey {
        &self.root
    }

    #[must_use]
    pub const fn copy(&self) -> &OffSite {
        &self.copy
    }

    #[must_use]
    pub const fn export(&self) -> &ExportKey {
        &self.export
    }

    pub(crate) const fn next_map_key(&self) -> &Secret<SEED_BYTES> {
        &self.next_map_key
    }

    /// The key that stands in for the paired phone when no phone is left.
    ///
    /// # Errors
    /// The crypto library does not take the setup (a test of every build would show it).
    pub fn approver(&self) -> Result<SigningKeys, KitError> {
        let mut both = Zeroizing::new([0u8; 64]);
        kdf(
            &Context("azlin cluster approver recovery key 1"),
            &[self.approver.expose().as_slice()],
            both.as_mut_slice(),
        )?;
        Ok(SigningKeys::from_bytes(SUITE_STRONG_1024, both.as_slice())?)
    }

    /// The public half of [`RecoveryKit::approver`], which stands in the list of approvers from the founding on.
    ///
    /// # Errors
    /// As [`RecoveryKit::approver`].
    pub fn approver_public(&self) -> Result<PublicKeys, KitError> {
        public_of(&self.approver()?)
    }

    /// The text of the sheet.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut lines: Lines = vec![
            (Part::Cluster, letters(self.cluster.as_str())),
            (Part::Made, letters(&ymd(self.made.get()))),
            (Part::Root, code(self.root.seed())),
            (Part::NextMapKey, code(self.next_map_key.expose())),
            (Part::Approver, code(self.approver.expose())),
        ];
        match &self.copy {
            OffSite::None => lines.push((Part::CopyUrl, letters(NO_COPY))),
            OffSite::At(copy) => {
                lines.push((Part::CopyUrl, letters(&copy.url)));
                lines.push((Part::CopyUser, letters(copy.login.user())));
                lines.push((Part::CopyPassword, letters(copy.login.password())));
                lines.push((Part::CopySeal, code(copy.seal.expose())));
                if !copy.roots.is_empty() {
                    lines.push((Part::CopyRoots, letters(&copy.roots.join("\n"))));
                }
            }
        }
        if let Some(strong) = self.export.strong() {
            lines.push((Part::Export, code(strong.expose())));
        }
        if let Some(older) = self.export.older() {
            lines.push((Part::ExportOlder, letters(older.expose())));
        }
        kit_text::write(&lines)
    }

    /// Reads a sheet that a person typed or a camera read.
    ///
    /// # Errors
    /// Which line is wrong or missing. A sheet with one wrong letter gives no kit at all.
    pub fn from_text(text: &str) -> Result<RecoveryKit, KitError> {
        let mut lines = kit_text::read(text)?;
        let cluster = take_text(&mut lines, Part::Cluster)?;
        let made = take_text(&mut lines, Part::Made)?;
        let root = take_code(&mut lines, Part::Root)?;
        let next_map_key = take_code(&mut lines, Part::NextMapKey)?;
        let approver = take_code(&mut lines, Part::Approver)?;
        let url = take_text(&mut lines, Part::CopyUrl)?;
        let copy = if *url == NO_COPY {
            OffSite::None
        } else {
            let login = ReadOnlyLogin {
                user: take_text(&mut lines, Part::CopyUser)?.to_string(),
                password: take_text(&mut lines, Part::CopyPassword)?,
            };
            OffSite::At(Box::new(OffsiteCopy {
                url: url.to_string(),
                login,
                seal: take_code(&mut lines, Part::CopySeal)?,
                roots: match take(&mut lines, Part::CopyRoots) {
                    Some(roots) => {
                        certificates(&plain(&roots).ok_or(KitError::Mistyped(Part::CopyRoots))?)
                    }
                    None => Vec::new(),
                },
            }))
        };
        let strong = take(&mut lines, Part::Export)
            .map(|written| code_from_text(&written).map_err(|_| KitError::Mistyped(Part::Export)))
            .transpose()?;
        let older = take(&mut lines, Part::ExportOlder)
            .map(|written| {
                plain(&written)
                    .ok_or(KitError::Mistyped(Part::ExportOlder))
                    .and_then(|text| AgeKey::parse(&text))
            })
            .transpose()?;
        let export = ExportKey::of(strong, older).ok_or(KitError::Missing(Part::Export))?;
        if let Some((part, _)) = lines.first() {
            return Err(KitError::Unexpected(*part));
        }
        RecoveryKit {
            cluster: ClusterName::parse(&cluster).map_err(|_| KitError::Mistyped(Part::Cluster))?,
            made: day_of(&made).ok_or(KitError::Mistyped(Part::Made))?,
            root: RootKey::from_seed(root.expose())?,
            next_map_key,
            approver,
            copy,
            export,
        }
        .checked()
    }

    /// Reads what a person put into one field: the text of the sheet, or its codes as the camera of a phone reads them, one on each line.
    ///
    /// # Errors
    /// As [`RecoveryKit::from_text`] and [`RecoveryKit::from_codes`].
    pub fn read(typed: &str) -> Result<RecoveryKit, KitError> {
        if !typed.trim_start().starts_with(CODE_HEAD) {
            return RecoveryKit::from_text(typed);
        }
        let codes: Vec<&str> = typed
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        RecoveryKit::from_codes(&codes)
    }

    /// The text in pieces that fit into one QR code each. In every piece stands which one of how many it is, and of which sheet.
    #[must_use]
    pub fn to_codes(&self) -> Vec<Zeroizing<String>> {
        let text = self.to_text();
        let sheet = sheet_of(&text);
        let mut pieces: Vec<Zeroizing<String>> = vec![piece()];
        for word in text.split_whitespace() {
            // only a certificate is longer than a code: it is cut, and the reader puts it together again
            for bytes in word.as_bytes().chunks(CODE_BYTES_MAX) {
                let part = std::str::from_utf8(bytes).unwrap_or_default();
                if pieces
                    .last()
                    .is_some_and(|last| last.len() + part.len() + 1 > CODE_BYTES_MAX)
                {
                    pieces.push(piece());
                }
                if let Some(last) = pieces.last_mut() {
                    last.push(' ');
                    last.push_str(part);
                }
            }
        }
        let of = pieces.len();
        pieces
            .iter()
            .enumerate()
            .map(|(at, piece)| {
                let head = format!("{CODE_HEAD} {} {of} {sheet}", at + 1);
                let mut out = Zeroizing::new(String::with_capacity(head.len() + piece.len()));
                out.push_str(&head);
                out.push_str(piece);
                out
            })
            .collect()
    }

    /// Reads the codes of one sheet, in any order; one that was read twice counts once.
    ///
    /// # Errors
    /// One is missing, or they are of two sheets; then as [`RecoveryKit::from_text`].
    pub fn from_codes(codes: &[&str]) -> Result<RecoveryKit, KitError> {
        let mut read: Vec<CodeRead<'_>> = Vec::new();
        for code in codes {
            let code = CodeRead::of(code).ok_or(KitError::NotAKit)?;
            if read
                .first()
                .is_some_and(|first| first.of != code.of || first.sheet != code.sheet)
            {
                return Err(KitError::CodesMixed);
            }
            read.push(code);
        }
        let of = read.first().ok_or(KitError::NotAKit)?.of;
        let mut text = Zeroizing::new(String::with_capacity(of.min(64) * CODE_BYTES_MAX));
        for nr in 1..=of {
            let code = read
                .iter()
                .find(|code| code.nr == nr)
                .ok_or(KitError::CodeMissing { nr, of })?;
            text.push(' ');
            text.push_str(code.rest);
        }
        RecoveryKit::from_text(&text)
    }
}

/// The address that says "this cluster keeps no copy".
const NO_COPY: &str = "none";

fn piece() -> Zeroizing<String> {
    Zeroizing::new(String::with_capacity(CODE_BYTES_MAX + 64))
}

fn sheet_of(text: &str) -> String {
    let mark = kit_text::mark(text).unwrap_or_default();
    mark.chars().take(6).collect()
}

struct CodeRead<'a> {
    nr: usize,
    of: usize,
    sheet: &'a str,
    rest: &'a str,
}

impl<'a> CodeRead<'a> {
    fn of(code: &'a str) -> Option<CodeRead<'a>> {
        let rest = code.trim_start().strip_prefix(CODE_HEAD)?.trim_start();
        let (nr, rest) = rest.split_once(' ')?;
        let (of, rest) = rest.split_once(' ')?;
        let (sheet, rest) = rest.split_once(' ')?;
        let (nr, of): (usize, usize) = (nr.parse().ok()?, of.parse().ok()?);
        (nr >= 1 && nr <= of).then_some(CodeRead {
            nr,
            of,
            sheet,
            rest,
        })
    }
}

/// `2026-12-30` as its first second.
fn day_of(text: &str) -> Option<UnixSecs> {
    let mut parts = text.splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let first = days_from_civil(year, month, day) * 86_400;
    // the 31st of February comes back as a day in March
    (ymd(first) == text).then_some(UnixSecs::new(first))
}

/// The certificates of a PEM text, one entry each.
fn certificates(pem: &str) -> Vec<String> {
    const END: &str = "-----END CERTIFICATE-----";
    let mut out: Vec<String> = Vec::new();
    let mut rest = pem;
    while let Some(at) = rest.find(END) {
        let (one, after) = rest.split_at(at + END.len());
        out.push(one.trim_start().to_string());
        rest = after;
    }
    if !rest.trim().is_empty() {
        out.push(rest.trim().to_string());
    }
    out
}

pub(crate) fn random_seed(rng: &mut dyn Rng) -> Result<Secret<SEED_BYTES>, KitError> {
    let mut seed = Zeroizing::new([0u8; SEED_BYTES]);
    rng.fill(seed.as_mut_slice())?;
    Ok(Secret::new(*seed))
}

pub(crate) fn public_of(keys: &SigningKeys) -> Result<PublicKeys, KitError> {
    PublicKeys::from_bytes(&keys.verify_keys().to_bytes())
        .map_err(|_| KitError::Crypto(CryptoError::BadKey("public-key")))
}

fn not_empty(part: Part, value: &str) -> Result<(), KitError> {
    if value.trim().is_empty() {
        Err(KitError::Empty(part))
    } else {
        Ok(())
    }
}

fn take(lines: &mut Lines, part: Part) -> Option<Zeroizing<String>> {
    let at = lines.iter().position(|(name, _)| *name == part)?;
    Some(lines.remove(at).1)
}

fn take_text(lines: &mut Lines, part: Part) -> Result<Zeroizing<String>, KitError> {
    let written = take(lines, part).ok_or(KitError::Missing(part))?;
    plain(&written).ok_or(KitError::Mistyped(part))
}

fn take_code(lines: &mut Lines, part: Part) -> Result<Secret<32>, KitError> {
    let written = take(lines, part).ok_or(KitError::Missing(part))?;
    code_from_text(&written).map_err(|_| KitError::Mistyped(part))
}

/// The cluster as it is now, against which a kit in a safe is held once in a while.
#[derive(Debug)]
pub struct Now<'a> {
    pub issuer: Issuer,
    /// The map keys that the root key vouches for, as the operator's computer believes them.
    pub map_keys: &'a MapTrust,
    pub copy: CopyNow<'a>,
    pub export: ExportNow,
}

/// The off-site copy as the servers have it.
#[derive(Debug)]
pub enum CopyNow<'a> {
    None,
    At {
        url: &'a str,
        seal: &'a Secret<32>,
        /// What the provider said to the login of the kit.
        login: LoginNow,
    },
}

/// What the provider of the copy says to the login of the kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginNow {
    Reads,
    Refused,
    NoAnswer,
}

/// Whether the key of the kit opens the newest export of the databases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportNow {
    Opens,
    StaysClosed,
    /// There was no export to try it with, or it could not be read.
    NotTried,
}

/// Why a kit would not bring the cluster back as it is today. For each of them a new kit is made and the old sheet burnt, except for those
/// that only could not be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Misfit {
    #[error("the kit is of another cluster")]
    OtherCluster,
    #[error("the kit has another root key: no app of this cluster takes a map that it leads to")]
    OtherRoot,
    /// It still brings the cluster back, with a map key made on the day.
    #[error("the map key of the kit is in use already")]
    MapKeyUsed,
    #[error("no map key of the cluster could be read, so whether the one of the kit is in use is not known")]
    MapKeysNotRead,
    #[error("the kit names no off-site copy, and the cluster has one")]
    CopyNotNamed,
    #[error("the cluster keeps no off-site copy any more, and the kit names one")]
    CopyGone,
    #[error("the off-site copy lies at another address")]
    CopyMoved,
    #[error("the names in the off-site copy are sealed with another key")]
    OtherSeal,
    #[error("the provider refuses the login of the kit")]
    LoginRefused,
    #[error("the provider did not answer, so the login of the kit is not checked")]
    LoginNotTried,
    #[error("the kit does not open the export of the databases")]
    ExportStaysClosed,
    #[error("there was no export of the databases to try the kit with")]
    ExportNotTried,
}

impl RecoveryKit {
    /// Everything in which this kit does not fit the cluster of today. An empty list is the only good answer, and what could not be
    /// checked stands in the list.
    #[must_use]
    pub fn misfits(&self, now: &Now<'_>) -> Vec<Misfit> {
        let mut out = Vec::new();
        if self.cluster != now.issuer.cluster {
            out.push(Misfit::OtherCluster);
        }
        if self.root() != now.issuer.root {
            out.push(Misfit::OtherRoot);
        }
        if now.map_keys.newest().is_none() {
            out.push(Misfit::MapKeysNotRead);
        } else if self.next_is_used(now.map_keys) {
            out.push(Misfit::MapKeyUsed);
        }
        match (&self.copy, &now.copy) {
            (OffSite::None, CopyNow::None) => {}
            (OffSite::None, CopyNow::At { .. }) => out.push(Misfit::CopyNotNamed),
            (OffSite::At(_), CopyNow::None) => out.push(Misfit::CopyGone),
            (OffSite::At(kept), CopyNow::At { url, seal, login }) => {
                if kept.url != *url {
                    out.push(Misfit::CopyMoved);
                }
                if kept.seal != **seal {
                    out.push(Misfit::OtherSeal);
                }
                match login {
                    LoginNow::Reads => {}
                    LoginNow::Refused => out.push(Misfit::LoginRefused),
                    LoginNow::NoAnswer => out.push(Misfit::LoginNotTried),
                }
            }
        }
        match now.export {
            ExportNow::Opens => {}
            ExportNow::StaysClosed => out.push(Misfit::ExportStaysClosed),
            ExportNow::NotTried => out.push(Misfit::ExportNotTried),
        }
        out
    }
}

#[cfg(test)]
#[path = "kit_test.rs"]
mod tests;
