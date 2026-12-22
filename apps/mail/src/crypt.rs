//! End-to-end encryption in the app: what azlin-mail-crypt does, with this account's files and the system
//! keyring. Everything that opens a secret key or decrypts runs on a Thread, and only for something the
//! person did: a message they opened, a message they send, a button of the key page. Nothing here runs
//! while mail is fetched or while the list scrolls, so a sender learns nothing from it.
//!
//! ```text
//! <AzMail folder>/<account>/keys/contacts.json   the contacts' public keys and what the person decided
//!                                own.json        the own keys, public half
//!                                <FPR>.key       an own secret key, sealed; its key is in the keyring
//! ```
//!
//! The text of an opened message lives in the window's state and in nothing else: no file, no index, no
//! notification. Where a message that is being written touches the disk or a server is listed at
//! [`Seal`].

use std::{collections::BTreeMap, sync::Arc};

use azmail_crypt::{
    address,
    armor::{self, Kind},
    autocrypt,
    custody::{own_keys, Custody, KeyFiles, OwnKey},
    display::{self, Bar, Lock, Quote, Rules},
    engine::{Certs, Engine, KeyId, NewKey, RevocationReason, Validity},
    keybook::{Choice, KeyBook, Offer, Source},
    mime::Entity,
    plan::{self, Party, Use},
    read::{self, Content, Look, Reader},
    recovery,
    rpgp::Rpgp,
    write::Writer,
    Cert, Error, Fingerprint, Limits, OsRng, SecretBytes, SecretText,
};
use azul_storage::{
    keyring::KeyringStore,
    lock::{HeldLock, LockDir},
};

use crate::{
    account,
    message::{self, MessageView},
    send::{OutgoingMail, SealedCopy, SealedMail},
    store::{DriveFolder, IndexEntry, MailStore},
};

/// The engine. It holds nothing: exchanging it is this line and azlin-mail-crypt's manifest.
pub(crate) static ENGINE: Rpgp = Rpgp;

const FOLDER: &str = "keys";
const BOOK: &str = "keys/contacts.json";
/// How long a writer of the key files waits for another one, who may be waiting for an answer of the system's keyring.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The key files of an account, through the one drive every file of AzMail is written through.
struct Files(MailStore);

impl KeyFiles for Files {
    fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        match self.0.get(&format!("{FOLDER}/{name}")) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.put(&format!("{FOLDER}/{name}"), bytes)
    }
    fn remove(&self, name: &str) -> std::io::Result<()> {
        match self.0.delete(&format!("{FOLDER}/{name}")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// The keys of an account as they are on disk, without any secret.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Known {
    pub(crate) book: KeyBook,
    pub(crate) own: Vec<OwnKey>,
    /// Why the files cannot be used. Nothing is written over them then.
    pub(crate) problem: Option<Error>,
}

/// A signature is looked up among the contacts' keys and the own ones.
impl Certs for Known {
    fn with_id(&self, id: KeyId) -> Vec<Cert> {
        let mut found = self.book.with_id(id);
        found.extend(self.own.iter().filter(|k| k.cert.has_id(id)).map(|k| k.cert.clone()));
        found
    }

    /// An own key signs for its one address, and for a contact whose key it is too; whoever made it can have written others
    /// into it.
    fn is_of(&self, cert: &Cert, address: &str) -> bool {
        match self.own.iter().find(|own| own.cert.fingerprint == cert.fingerprint) {
            Some(own) => {
                let held = self.book.contact(address).and_then(|contact| contact.key.as_ref());
                address::same(&own.address, address) || held.is_some_and(|held| held.cert.fingerprint == cert.fingerprint)
            }
            None => self.book.is_of(cert, address),
        }
    }
}

impl Known {
    /// The own key that is in use for an address.
    pub(crate) fn own_for(&self, wanted: &str, now: i64) -> Option<&OwnKey> {
        let valid = |k: &&OwnKey| {
            address::same(&k.address, wanted) && k.cert.for_encryption(now) == Validity::Valid && k.cert.for_signing(now) == Validity::Valid
        };
        self.own.iter().find(valid)
    }
}

/// The keys of every account the window has asked for, and what is only in memory.
#[derive(Default)]
pub(crate) struct Crypt {
    known: BTreeMap<String, Known>,
    /// The real subjects of the encrypted messages that were opened in this run ([`subject_key`]). The files of
    /// the folder keep `...`.
    pub(crate) subjects: BTreeMap<(String, String, String), String>,
    pub(crate) page: crate::ui_crypt::Page,
    /// What to do with the message that is being opened, once it is.
    pub(crate) then: Option<crate::compose::ComposeKind>,
    /// The path of a message the person opened that is still being downloaded.
    pub(crate) downloading: Option<String>,
}

/// The most real subjects kept in memory.
const SUBJECTS_MAX: usize = 5000;

impl Crypt {
    /// The keys of an account, read from its files the first time.
    pub(crate) fn known(&mut self, root: &DriveFolder, account_id: &str) -> &Known {
        self.known.entry(account_id.to_string()).or_insert_with(|| load(root, account_id))
    }

    /// The keys of an account, when they were read.
    pub(crate) fn seen(&self, account_id: &str) -> Option<&Known> {
        self.known.get(account_id)
    }

    /// A Thread changed the files.
    pub(crate) fn learn(&mut self, account_id: &str, known: Known) {
        self.known.insert(account_id.to_string(), known);
    }

    /// The subject to show for a message of the list.
    pub(crate) fn subject<'s>(&'s self, account_id: &str, entry: &'s IndexEntry) -> &'s str {
        self.subjects.get(&subject_key(account_id, entry)).map_or(entry.subject.as_str(), String::as_str)
    }

    fn remember_subject(&mut self, account_id: &str, entry: &IndexEntry, subject: &str) {
        if self.subjects.len() < SUBJECTS_MAX {
            self.subjects.insert(subject_key(account_id, entry), subject.to_string());
        }
    }
}

/// The message a subject belongs to: its file in its account, and its Message-ID, because a server may number its mail
/// anew. The Message-ID alone is written by the sender, who could give a mail the subject of another.
fn subject_key(account_id: &str, entry: &IndexEntry) -> (String, String, String) {
    (account_id.to_string(), entry.path.clone(), entry.message_id.clone())
}

/// Reads the key files of an account.
pub(crate) fn load(root: &DriveFolder, account_id: &str) -> Known {
    let limits = Limits::default();
    let store = MailStore::new(account::account_dir(root, account_id));
    let read = || -> Result<Known, Error> {
        let own = own_keys(&Files(store.clone()), &ENGINE, &limits)?;
        let book = match store.get(BOOK) {
            Ok(bytes) => {
                let (book, lost) = KeyBook::from_json(&bytes, &ENGINE, &limits)?;
                if lost > 0 {
                    eprintln!("[azmail] {lost} keys of contacts could not be read and are left out");
                }
                book
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => KeyBook::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Known { book, own, problem: None })
    };
    read().unwrap_or_else(|why| {
        eprintln!("[azmail] the keys of {account_id} cannot be read: {why}");
        Known { problem: Some(why), ..Known::default() }
    })
}

fn scope(account_id: &str) -> String {
    format!("{}/{account_id}", account::APP_DIR)
}

/// What a Thread needs to work with the keys of an account.
#[derive(Clone)]
pub(crate) struct Desk {
    pub(crate) root: DriveFolder,
    pub(crate) account_id: String,
    /// The person's keyring: the first use opens the app's gate, so it is held by what the person started only.
    pub(crate) ring: Arc<dyn KeyringStore>,
}

impl Desk {
    /// Runs `work` with the own keys.
    fn with_custody<T>(&self, work: impl FnOnce(&Custody<'_>) -> Result<T, Error>) -> Result<T, Error> {
        let limits = Limits::default();
        let files = Files(MailStore::new(account::account_dir(&self.root, &self.account_id)));
        work(&Custody { files: &files, ring: &*self.ring, engine: &ENGINE, scope: scope(&self.account_id), limits: &limits })
    }

    /// The one writer of the account's key files, among the Threads of this AzMail and among several AzMail on this
    /// computer.
    fn one_writer(&self) -> Result<HeldLock, Error> {
        let folder = account::account_dir(&self.root, &self.account_id).path().join(FOLDER);
        LockDir::new(folder).lock_best_effort(FOLDER, LOCK_WAIT).map_err(|why| {
            eprintln!("[azmail] {why}");
            Error::Io(std::io::ErrorKind::WouldBlock)
        })
    }

    /// Changes the contacts' keys: the file is read, changed and written while no other Thread does the same.
    /// Files that cannot be read are left as they are.
    pub(crate) fn change<T>(&self, change: impl FnOnce(&mut KeyBook) -> Result<T, Error>) -> Result<(T, Known), Error> {
        let _one = self.one_writer()?;
        let mut known = load(&self.root, &self.account_id);
        if let Some(why) = known.problem {
            return Err(why);
        }
        let before = known.book.clone();
        let done = change(&mut known.book)?;
        if known.book != before {
            let json = known.book.to_json(&Limits::default())?;
            MailStore::new(account::account_dir(&self.root, &self.account_id)).put(BOOK, &json)?;
        }
        Ok((done, known))
    }
}

// ==== opening a message ====

/// What the window shows of a message that is signed or encrypted.
pub(crate) struct Shown {
    pub(crate) bar: Option<Bar>,
    pub(crate) rules: Rules,
    /// The documents of the message, in its order.
    pub(crate) parts: Vec<Part>,
    /// It is being opened: the parts come from a Thread.
    pub(crate) busy: bool,
    /// The address lines that stand outside of its encryption only ([`read::Section::only_outside`]).
    pub(crate) only_outside: Vec<&'static str>,
}

/// One document of a message.
pub(crate) struct Part {
    pub(crate) view: MessageView,
    pub(crate) sanitized: Option<crate::html::Sanitized>,
    pub(crate) inline: Vec<message::InlinePicture>,
    /// The document as a message of its own (its attachments are read from here).
    pub(crate) bytes: Arc<SecretBytes>,
    pub(crate) encrypted: bool,
    pub(crate) signed: bool,
}

/// The message to open.
#[derive(Clone)]
pub(crate) struct Opening {
    pub(crate) path: String,
    pub(crate) raw: Arc<Vec<u8>>,
    /// The sender as the window shows it.
    pub(crate) from: String,
    /// The message's own date, seconds since 1970.
    pub(crate) sent: i64,
    /// Take the sender's key from it: not for spam, and not for a message of the own account.
    pub(crate) learn: bool,
}

/// What came of it.
pub(crate) struct Opened {
    pub(crate) path: String,
    pub(crate) shown: Result<Shown, Error>,
    /// The keys, when the message brought a new one.
    pub(crate) known: Option<Known>,
    pub(crate) offer: Option<Offer>,
}

/// Whether the message needs more than the usual reader: it is signed or encrypted, or brings a key.
#[must_use]
pub(crate) fn wants_opening(raw: &[u8]) -> bool {
    let look = look(raw);
    look.encrypted || look.signed || brings_key(raw)
}

/// Whether the header has an `Autocrypt` field.
fn brings_key(raw: &[u8]) -> bool {
    Entity::parse(raw, &Limits::default()).is_ok_and(|entity| entity.all("autocrypt").next().is_some())
}

/// The message seen from outside.
#[must_use]
pub(crate) fn look(raw: &[u8]) -> Look {
    read::look(raw, &Limits::default())
}

/// What is shown until the Thread answers, and of a message the list only scrolls past.
#[must_use]
pub(crate) fn closed(raw: &[u8], busy: bool) -> Option<Shown> {
    let look = look(raw);
    (look.encrypted || look.signed).then(|| Shown { bar: None, rules: Rules::from_outside(look), parts: Vec::new(), busy, only_outside: Vec::new() })
}

/// Opens a message (blocking; the keyring may ask).
pub(crate) fn open(desk: &Desk, asked: &Opening, now: i64) -> Opened {
    let limits = Limits::default();
    // Without the fields that programs read differently: the reader of the parts takes a header less strictly.
    let raw = crate::head::Head::read(&asked.raw).certain(&asked.raw);
    let (mut known, mut offer) = (load(&desk.root, &desk.account_id), None);
    let mut changed = false;
    // The key of the sender that the person compared.
    let compared = address::single(&asked.from)
        .and_then(|from| known.book.contact(&from)?.key.as_ref().filter(|held| held.verified.is_some()).map(|held| held.cert.fingerprint.clone()));
    if asked.learn && known.problem.is_none() {
        // The key in the message first: the signature may be made with it.
        let entity = azmail_crypt::text::crlf(&raw);
        let header = Entity::parse(&entity, &limits).ok().and_then(|entity| autocrypt::of_message(&entity, &limits));
        if let Some(from) = address::single(&asked.from) {
            match desk.change(|book| book.saw_message(&from, asked.sent, header.as_ref(), now, &ENGINE, &limits)) {
                Ok((news, new)) => {
                    changed = new.book != known.book;
                    (offer, known) = (news, new);
                }
                Err(why) => eprintln!("[azmail] the key in a message was not taken: {why}"),
            }
        }
    }
    let read = desk.with_custody(|custody| {
        let ask = Reader { engine: &ENGINE, own: custody, certs: &known, shown_from: &asked.from, now, limits: &limits };
        read::read(&raw, &ask, &mut OsRng)
    });
    let shown = read.map(|reading| {
        let look = look(&asked.raw);
        if let Some(inside) = reading.gossip_from.as_ref().filter(|_| asked.learn && is_signed_by(&reading, compared.as_ref())) {
            if let Some(new) = take_gossip(desk, inside, &asked.from, now) {
                changed |= new.book != known.book;
                known = new;
            }
        }
        let rules = Rules::of(&reading, look);
        let bar = display::bar(&reading, &known.book, &known.own);
        let mut parts = Vec::new();
        let only_outside = reading.sections.iter().filter(|s| s.encrypted).flat_map(|s| s.only_outside.clone()).collect();
        for section in reading.sections {
            let Content::Message(bytes) = section.content else {
                continue;
            };
            let Some(view) = message::parse_view(bytes.expose()) else {
                continue;
            };
            let inline = message::inline_pictures(bytes.expose());
            let options = crate::html::PictureOptions { web: false, inline: crate::pictures::content_ids(&inline), sheets: Vec::new() };
            let sanitized = view.html.as_deref().map(|part| crate::html::sanitize_mail(part, &options));
            parts.push(Part {
                view,
                sanitized,
                inline,
                bytes: Arc::new(bytes),
                encrypted: section.encrypted,
                signed: section.signature != read::Signature::None,
            });
        }
        Shown { bar, rules, parts, busy: false, only_outside }
    });
    // As it is now: reading took its time, and the keys may have changed meanwhile.
    let known = changed.then(|| load(&desk.root, &desk.account_id));
    Opened { path: asked.path.clone(), shown, known, offer }
}

/// Whether the whole message is signed by its sender with the key `known`, which the person compared. Anybody can write
/// "the key of BEN is this one" into an encrypted message, and bring a key of his own to sign it with, in the same message
/// or in one before.
fn is_signed_by(reading: &read::Reading, known: Option<&Fingerprint>) -> bool {
    !reading.sections.is_empty()
        && reading.sections.iter().all(|s| matches!(&s.signature, read::Signature::Sender(cert) if known == Some(&cert.fingerprint)) && !s.other_sender)
}

/// The keys of the other recipients inside an encrypted message; `inside` is what its signature covers.
fn take_gossip(desk: &Desk, inside: &SecretBytes, from: &str, now: i64) -> Option<Known> {
    let limits = Limits::default();
    let entity = Entity::parse(inside.expose(), &limits).ok()?;
    let named: Vec<String> = ["to", "cc"]
        .iter()
        .flat_map(|name| entity.all(name))
        .flat_map(|field| crate::compose::split_addresses(&field.value()))
        .filter_map(|entry| crate::compose::bare_address(&entry))
        .collect();
    let from = address::single(from)?;
    let headers = autocrypt::gossip(&entity, &named, &from, &limits);
    if headers.is_empty() {
        return None;
    }
    let taken = desk.change(|book| {
        for header in &headers {
            // One key that does not read takes nothing from the others.
            if let Ok(certs) = ENGINE.public_keys(&header.key, &limits) {
                let cert = certs.iter().find(|c| c.has_address(&header.address)).and_then(|c| ENGINE.only_address(c, &header.address, &limits).ok());
                if let Some(cert) = cert {
                    let _ = book.offer(&header.address, &cert, Source::Gossip, now, &ENGINE, &limits);
                }
            }
        }
        Ok(())
    });
    taken.ok().map(|((), known)| known)
}

impl Shown {
    /// The view answers, forwards and the head of the pane work with: the message itself when it is one document,
    /// else its header fields with no text when nothing may be quoted. Who it is from, and that this is not certain, is
    /// said by the message as it arrived (`outside`): a view made of its parts has lost the lines that programs read
    /// differently.
    pub(crate) fn main_view(&self, outside: Option<&MessageView>) -> Option<MessageView> {
        let first = self.parts.first()?;
        let mut view = first.view.clone();
        if let Some(outside) = outside {
            view.from = outside.from.clone();
            view.doubt = outside.doubt.clone().or(view.doubt);
        }
        view.attachments = self.parts.iter().flat_map(|part| part.view.attachments.clone()).collect();
        match self.rules.quote {
            Quote::Nothing => {
                view.text.clear();
                view.html = None;
            }
            Quote::All if self.parts.len() > 1 => {
                view.text = self.parts.iter().map(|part| part.view.text.trim_end()).collect::<Vec<_>>().join("\n\n");
                view.html = None;
            }
            Quote::All => {}
        }
        Some(view)
    }

    /// Whether the usual pane shows it: one document that was not encrypted (a signed message). Its pictures
    /// follow the usual rule then.
    pub(crate) fn is_usual(&self) -> bool {
        matches!(self.parts.as_slice(), [part] if !part.encrypted) && self.rules.remote == display::Remote::Usual
    }

    /// The document that holds the `index`-th attachment of [`Shown::main_view`], and its place in it.
    pub(crate) fn attachment(&self, mut index: usize) -> Option<(Arc<SecretBytes>, usize)> {
        for part in &self.parts {
            let count = part.view.attachments.len();
            if index < count {
                return Some((part.bytes.clone(), index));
            }
            index -= count;
        }
        None
    }
}

// ==== writing a message ====

/// How a message is sent, decided when Send was pressed: every key is chosen, so nothing is asked or
/// guessed on the Thread.
///
/// Where the message touches the disk or a server:
///
/// | place | encrypted message |
/// |---|---|
/// | `recovery/` (the copy a crash leaves) | encrypted to the own key ([`kept`]) |
/// | Drafts, here and on the server | encrypted to the own key |
/// | `outbox/<id>.eml` | the ciphertext that goes out |
/// | `outbox/<id>.own.eml`, then Sent, here and on the server | encrypted to the own key, with Bcc inside |
/// | `outbox/<id>.json`, `index.jsonl`, the list | `...` for the subject |
/// | search, spam check, sorting, notifications | read the files: they see the ciphertext and `...` |
#[derive(Clone)]
pub(crate) struct Seal {
    pub(crate) desk: Desk,
    pub(crate) sign: bool,
    pub(crate) encrypt: bool,
    /// The own key.
    pub(crate) own: Cert,
    /// The address of the own key.
    pub(crate) address: String,
    pub(crate) to_and_cc: Vec<Party>,
    pub(crate) bcc: Vec<Party>,
}

/// Why a message cannot be encrypted yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Missing {
    /// Recipients without a usable key.
    pub(crate) nobody: Vec<String>,
    /// Recipients whose key changed.
    pub(crate) changed: Vec<String>,
    /// Recipients with a key that nobody compared. The message can go out.
    pub(crate) unverified: Vec<String>,
}

impl Missing {
    /// Whether every recipient has a key to use.
    pub(crate) fn is_empty(&self) -> bool {
        self.nobody.is_empty() && self.changed.is_empty()
    }
}

/// The key of each address, or who has none.
pub(crate) fn parties(known: &Known, addresses: &[String], now: i64) -> (Vec<Party>, Missing) {
    let mut missing = Missing::default();
    let mut out = Vec::new();
    for address in addresses.iter().filter_map(|entry| crate::compose::bare_address(entry)) {
        let own = known.own_for(&address, now).map(|own| own.cert.clone());
        let cert = match (own, known.book.choose(&address, now)) {
            (Some(own), _) => Some(own),
            (None, Choice::Use { cert, verified }) => {
                if !verified {
                    missing.unverified.push(address.clone());
                }
                Some(cert)
            }
            (None, Choice::Ask { .. }) => {
                missing.changed.push(address.clone());
                None
            }
            (None, _) => {
                missing.nobody.push(address.clone());
                None
            }
        };
        out.push(Party { address, cert });
    }
    (out, missing)
}

fn writer<'a>(signer: Option<&'a azmail_crypt::SecretKey>, now: i64, limits: &'a Limits) -> Writer<'a> {
    Writer { engine: &ENGINE, signer, autocrypt: None, gossip: Vec::new(), now, limits }
}

/// A message as it is kept while it is written: encrypted to the own key alone. It needs no secret.
pub(crate) fn kept(own: &Cert, bytes: &[u8], now: i64) -> Result<Vec<u8>, Error> {
    let limits = Limits::default();
    writer(None, now, &limits).kept(bytes, own, &mut OsRng)
}

/// The message with a header field in front.
fn with_field(name: &str, value: &str, message: &[u8]) -> Vec<u8> {
    [format!("{name}: {value}\r\n").as_bytes(), message].concat()
}

/// The copies of a mail as they go out (blocking; signing asks the keyring).
///
/// # Errors
///
/// A key that cannot be used any more, the keyring, the engine's. Nothing was sent.
pub(crate) fn seal(order: &Seal, mail: &OutgoingMail, now: i64) -> Result<SealedMail, Error> {
    let limits = Limits::default();
    let message = crate::send::build_message(mail, now).bytes;
    let own_only = ENGINE.only_address(&order.own, &order.address, &limits)?;
    let field = autocrypt::field(&order.address, &own_only, true, &limits)?;
    let secret = if order.sign { Some(order.desk.with_custody(|custody| custody.open(&order.own.fingerprint))?) } else { None };
    let everybody: Vec<String> = mail.to.iter().chain(&mail.cc).chain(&mail.bcc).cloned().collect();
    if !order.encrypt {
        let bytes = if order.sign {
            Writer { autocrypt: Some(field), ..writer(secret.as_ref(), now, &limits) }.signed(&message, &mut OsRng)?
        } else {
            with_field("Autocrypt", &field, &message)
        };
        return Ok(SealedMail { from: mail.from.clone(), own: bytes.clone(), copies: vec![SealedCopy { recipients: everybody, bytes }] });
    }
    let copies = plan::copies(&order.to_and_cc, &order.bcc, &order.own).map_err(|_| Error::KeyMissing)?;
    // The recipients in To and Cc can answer each other encrypted. A Bcc recipient is named to nobody.
    let gossip = if order.to_and_cc.len() > 1 {
        order
            .to_and_cc
            .iter()
            .filter_map(|party| {
                let cert = ENGINE.only_address(party.cert.as_ref()?, &party.address, &limits).ok()?;
                autocrypt::gossip_line(&party.address, &cert, &limits).ok()
            })
            .collect()
    } else {
        Vec::new()
    };
    let out = Writer { autocrypt: Some(field), gossip, ..writer(secret.as_ref(), now, &limits) };
    let mut sealed = SealedMail { from: mail.from.clone(), copies: Vec::new(), own: Vec::new() };
    for copy in &copies {
        if copy.purpose == Use::Own {
            // What Sent keeps names the Bcc recipients, inside.
            let bcc: Vec<String> = mail.bcc.iter().filter_map(|entry| crate::compose::bare_address(entry)).collect();
            let message = if bcc.is_empty() { message.clone() } else { with_field("Bcc", &bcc.join(", "), &message) };
            sealed.own = kept(&order.own, &message, now)?;
        } else {
            let to: Vec<&Cert> = copy.encrypt_to.iter().collect();
            sealed.copies.push(SealedCopy { recipients: copy.deliver_to.clone(), bytes: out.encrypted(&message, &to, &mut OsRng)? });
        }
    }
    Ok(sealed)
}

// ==== the key page ====

/// What the key page asks the Thread for.
#[derive(Clone)]
pub(crate) enum KeyWork {
    /// A new key for the account's address.
    Create {
        user_id: String,
    },
    /// A key file: own secret keys, or a contact's public ones. `mine`: the person said that the secret keys are theirs.
    Import {
        file: Vec<u8>,
        passphrase: Option<Arc<SecretText>>,
        mine: bool,
    },
    /// The keys of a file for the addresses the person chose ([`KeyDone::Choose`]).
    Add {
        file: Vec<u8>,
        chosen: Vec<Named>,
    },
    /// The recovery file of an own key, with its code.
    Recovery(Fingerprint),
    /// The person has saved that file: the page does not remind them any more.
    Saved(Fingerprint),
    /// The own key expires at this time (`None`: never).
    Expiry(Fingerprint, Option<i64>),
    Revoke(Fingerprint),
    DeleteOwn(Fingerprint),
    /// The contact's changed key `seen` is taken, or the old one kept.
    Decide {
        address: String,
        seen: Fingerprint,
        take: bool,
    },
    /// The person compared the fingerprint.
    Verify {
        address: String,
        fingerprint: Fingerprint,
        on: bool,
    },
    Remove {
        address: String,
    },
    /// Ask the directories of these addresses' domains.
    LookUp {
        addresses: Vec<String>,
    },
}

/// A key of a file and one address it names. Whoever makes a key writes the addresses into it, also those of others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) address: String,
    pub(crate) fingerprint: Fingerprint,
}

/// What the Thread did.
pub(crate) enum KeyDone {
    Nothing,
    /// How many own keys came in, for which contacts one, and for which it waits beside the one they have.
    Imported {
        own: usize,
        contacts: Vec<String>,
        waiting: Vec<String>,
    },
    /// The file holds secret keys for the own address, which are not among the own ones: the person says whether they made
    /// them. Whoever gave them the file could read their mail otherwise. Nothing was changed.
    IsItMine(Vec<Named>),
    /// The file names several addresses: the person says for which of them its keys are taken. Nothing was changed.
    Choose(Vec<Named>),
    /// The file to save, and the code to show once.
    Recovery {
        key: Fingerprint,
        file: String,
        code: SecretText,
    },
    /// For how many addresses a key was found.
    Found {
        found: usize,
        asked: usize,
    },
}

/// Does it (blocking).
pub(crate) fn work(
    desk: &Desk,
    address: &str,
    work: &KeyWork,
    now: i64,
    fetch: &mut dyn azmail_crypt::wkd::Fetch,
) -> (Result<KeyDone, Error>, Known) {
    let done = do_work(desk, address, work, now, fetch);
    (done, load(&desk.root, &desk.account_id))
}

fn do_work(desk: &Desk, own_address: &str, work: &KeyWork, now: i64, fetch: &mut dyn azmail_crypt::wkd::Fetch) -> Result<KeyDone, Error> {
    let limits = Limits::default();
    match work {
        KeyWork::Create { user_id } => {
            let _one = desk.one_writer()?;
            let key = ENGINE.create(&NewKey { user_id: user_id.clone(), created: now, expires: None }, &mut OsRng)?;
            desk.with_custody(|custody| custody.keep(&key, own_address, &mut OsRng))?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::Import { file, passphrase, mine } => import(desk, own_address, file, passphrase.as_deref(), *mine, now),
        KeyWork::Add { file, chosen } => add(desk, &public_keys(file)?, chosen, now),
        KeyWork::Recovery(fingerprint) => {
            let made = desk.with_custody(|custody| recovery::make(&custody.open(fingerprint)?, &ENGINE, &mut OsRng))?;
            Ok(KeyDone::Recovery { key: fingerprint.clone(), file: made.file, code: made.code })
        }
        KeyWork::Saved(fingerprint) => {
            let _one = desk.one_writer()?;
            desk.with_custody(|custody| custody.mark_saved(fingerprint))?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::Expiry(fingerprint, expires) => {
            let _one = desk.one_writer()?;
            desk.with_custody(|custody| {
                let key = ENGINE.set_expiry(&custody.open(fingerprint)?, *expires, now, &mut OsRng)?;
                custody.keep(&key, own_address, &mut OsRng)
            })?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::Revoke(fingerprint) => {
            let _one = desk.one_writer()?;
            desk.with_custody(|custody| {
                let key = ENGINE.revoke(&custody.open(fingerprint)?, RevocationReason::Unspecified, now, &mut OsRng)?;
                custody.keep(&key, own_address, &mut OsRng)
            })?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::DeleteOwn(fingerprint) => {
            let _one = desk.one_writer()?;
            desk.with_custody(|custody| custody.delete(fingerprint))?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::Decide { address, seen, take } => {
            desk.change(|book| Ok(if *take { book.take_changed(address, seen) } else { book.keep_old(address, seen) }))?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::Verify { address, fingerprint, on } => {
            desk.change(|book| {
                if *on {
                    book.verify(address, fingerprint, now);
                } else {
                    book.unverify(address);
                }
                Ok(())
            })?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::Remove { address } => {
            desk.change(|book| Ok(book.remove(address)))?;
            Ok(KeyDone::Nothing)
        }
        KeyWork::LookUp { addresses } => {
            let mut found = 0;
            for address in addresses {
                match azmail_crypt::wkd::look_up(address, fetch, &ENGINE, &limits) {
                    Ok(Some(cert)) => {
                        desk.change(|book| book.offer(address, &cert, Source::Wkd, now, &ENGINE, &limits))?;
                        found += 1;
                    }
                    Ok(None) => {}
                    Err(why) => eprintln!("[azmail] no key from the directory of a recipient's domain: {why}"),
                }
            }
            Ok(KeyDone::Found { found, asked: addresses.len() })
        }
    }
}

/// A key file: every own key in it is kept. A public key goes to the contact it names; when the file names several
/// addresses the person is asked first.
fn import(desk: &Desk, own_address: &str, file: &[u8], passphrase: Option<&SecretText>, mine: bool, now: i64) -> Result<KeyDone, Error> {
    let limits = Limits::default();
    let is_secret = armor::blocks(file, &limits).is_ok_and(|blocks| blocks.iter().any(|b| b.kind == Kind::PrivateKey));
    // Binary data does not say what it is before it is read.
    let secret = match recovery::import(file, passphrase, &ENGINE, &limits) {
        Ok(keys) => keys,
        Err(why) if is_secret || why == Error::WrongPassphrase => return Err(why),
        Err(_) => Vec::new(),
    };
    if !secret.is_empty() {
        let own: Vec<_> = secret.iter().filter(|key| key.cert.has_address(own_address)).collect();
        if own.is_empty() {
            return Err(Error::Refused("user-id"));
        }
        let _one = desk.one_writer()?;
        let known = load(&desk.root, &desk.account_id).own;
        let new = own.iter().map(|key| &key.cert.fingerprint).filter(|key| known.iter().all(|own| own.cert.fingerprint != **key));
        let new: Vec<Named> = new.map(|key| Named { address: own_address.to_string(), fingerprint: key.clone() }).collect();
        if !mine && !new.is_empty() {
            return Ok(KeyDone::IsItMine(new));
        }
        desk.with_custody(|custody| own.iter().try_for_each(|key| custody.keep(key, own_address, &mut OsRng)))?;
        return Ok(KeyDone::Imported { own: own.len(), contacts: Vec::new(), waiting: Vec::new() });
    }
    let certs = public_keys(file)?;
    let mut named: Vec<Named> = Vec::new();
    for cert in &certs {
        for address in cert.user_ids.iter().filter_map(|id| address::of_user_id(id)) {
            let one = Named { address, fingerprint: cert.fingerprint.clone() };
            if !named.contains(&one) {
                named.push(one);
            }
        }
    }
    if named.len() > 1 { Ok(KeyDone::Choose(named)) } else { add(desk, &certs, &named, now) }
}

/// The public keys of a file.
fn public_keys(file: &[u8]) -> Result<Vec<Cert>, Error> {
    let limits = Limits::default();
    ENGINE.public_keys(&armor::data_of(file, Kind::PublicKey, &limits)?, &limits)
}

/// Offers each chosen key to the contact with the chosen address, and to no other.
fn add(desk: &Desk, certs: &[Cert], chosen: &[Named], now: i64) -> Result<KeyDone, Error> {
    let limits = Limits::default();
    let ((contacts, waiting), _) = desk.change(|book| {
        let (mut contacts, mut waiting): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for one in chosen {
            let Some(cert) = certs.iter().find(|cert| cert.fingerprint == one.fingerprint && cert.has_address(&one.address)) else {
                continue;
            };
            // What is kept names this address alone, so that nobody else is signed for by it.
            let kept = ENGINE.only_address(cert, &one.address, &limits)?;
            let list = match book.offer(&one.address, &kept, Source::Import, now, &ENGINE, &limits) {
                Ok(Offer::Changed) => &mut waiting,
                Ok(_) => &mut contacts,
                Err(_) => continue,
            };
            if !list.contains(&one.address) {
                list.push(one.address.clone());
            }
        }
        Ok((contacts, waiting))
    })?;
    if contacts.is_empty() && waiting.is_empty() {
        return Err(Error::Refused("key-not-usable"));
    }
    Ok(KeyDone::Imported { own: 0, contacts, waiting })
}

/// An own public key as a file for somebody else.
pub(crate) fn public_file(cert: &Cert) -> String {
    armor::write(Kind::PublicKey, &cert.data)
}

// ==== the window's side ====

/// Whether the message at `path` of this account is the one in the pane (two accounts can have the same path).
pub(crate) fn is_shown(s: &crate::MailApp, account_id: &str, path: &str) -> bool {
    s.current_account().is_some_and(|account| account.id == account_id) && s.open.as_ref().is_some_and(|open| open.entry.path == path)
}

/// The answer of the Thread that opened a message: it is shown when that message is still the one in the pane.
pub(crate) fn opened(s: &mut crate::MailApp, account_id: &str, answer: &mut Opened) {
    if let Some(known) = answer.known.take() {
        s.crypt.learn(account_id, known);
    }
    let shown = match std::mem::replace(&mut answer.shown, Err(Error::NoEngine)) {
        Ok(shown) => shown,
        Err(why) => Shown {
            bar: Some(Bar { lock: Lock::Closed(read::Closed::Error(why)), seal: display::Seal::None, partly_signed: false, other_sender: false }),
            rules: Rules::from_outside(Look { encrypted: true, signed: false }),
            parts: Vec::new(),
            busy: false,
            only_outside: Vec::new(),
        },
    };
    if !is_shown(s, account_id, &answer.path) {
        return;
    }
    let Some(open) = s.open.as_mut() else {
        return;
    };
    let view = shown.main_view(open.view.as_ref());
    if let Some(view) = view {
        if shown.parts.first().is_some_and(|part| part.encrypted) && view.subject != open.entry.subject {
            s.crypt.remember_subject(account_id, &open.entry, &view.subject);
        }
        if shown.is_usual() {
            let part = &shown.parts[0];
            (open.sanitized, open.inline, open.pictures) = (part.sanitized.clone(), part.inline.clone(), false);
        } else {
            // The pane draws the documents one by one, and "Download pictures" has nothing to work with.
            (open.sanitized, open.inline) = (None, Vec::new());
        }
        open.view = Some(view);
    } else if !shown.parts.is_empty() || shown.bar.is_some() {
        open.sanitized = None;
        if let Some(view) = open.view.as_mut() {
            view.text.clear();
            view.html = None;
        }
    }
    if shown.bar.is_some() || !shown.parts.is_empty() {
        open.crypt = Some(shown);
    } else {
        open.crypt = None;
    }
}

#[cfg(test)]
#[path = "crypt_test.rs"]
mod crypt_test;
