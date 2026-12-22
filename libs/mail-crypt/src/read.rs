//! Reading a message: which parts of it are signed or encrypted, by whom, and what is outside.
//!
//! The result is a list of sections in the order of the message. A section is one document. Text that was
//! encrypted never stands in one document with text that was not, and text that is not covered by a
//! signature is a section of its own: a message cannot put words around a signed text, and it
//! cannot send a decrypted text away (EFAIL).
//!
//! Followed are: PGP/MIME at the top or inside `multipart/mixed` (a mailing list wraps a message and adds
//! a footer), PGP in a plain text part, and one signed part inside an encrypted one. Everything else (an
//! encrypted part inside HTML's `multipart/related`, a second encryption inside the first) is shown
//! closed, as the attachment it is.

use azul_crypto::Rng;

use crate::{
    address,
    armor::{self, Kind},
    engine::{Cert, Certs, Engine, Fingerprint, Found, KeyId, SecretKey, Status},
    error::Error,
    inline::{self, Piece},
    limits::Limits,
    mime::{ContentType, Entity},
    protect::{as_message, has_protected_fields, only_outside},
    secret::SecretBytes,
    text::crlf,
};

/// The own keys, as the reader needs them.
pub trait OwnKeys {
    /// The own keys that have one of these IDs. Does not ask the keyring.
    ///
    /// # Errors
    ///
    /// When the list of the own keys does not read.
    fn with_ids(&self, ids: &[KeyId]) -> Result<Vec<Fingerprint>, Error>;
    /// Every own key, the one in use first. Does not ask the keyring.
    ///
    /// # Errors
    ///
    /// When the list of the own keys does not read.
    fn all(&self) -> Result<Vec<Fingerprint>, Error>;
    /// Opens one. This may ask the keyring.
    ///
    /// # Errors
    ///
    /// When it cannot be opened.
    fn open(&self, key: &Fingerprint) -> Result<SecretKey, Error>;
}

/// What the reader needs besides the message.
pub struct Reader<'a> {
    pub engine: &'a dyn Engine,
    pub own: &'a dyn OwnKeys,
    pub certs: &'a dyn Certs,
    /// The sender as the window shows it. A signature counts as the sender's only for this address, and only
    /// when the message has exactly one `From` with exactly this address.
    pub shown_from: &'a str,
    pub now: i64,
    pub limits: &'a Limits,
}

/// What a message has, seen from outside, without any key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    /// Something in it is encrypted, at any depth. When in doubt this is `true`: it only switches
    /// things off (pictures from the net, previews, the search index).
    pub encrypted: bool,
    pub signed: bool,
}

/// One document of a message.
#[derive(Debug)]
pub struct Section {
    pub content: Content,
    /// Whether it was encrypted.
    pub encrypted: bool,
    pub signature: Signature,
    /// Whether the header fields of the message (the subject) come from inside this section.
    pub has_fields: bool,
    /// Another sender is named inside than outside. The text was written by or for somebody else.
    pub other_sender: bool,
    /// The sender outside is named inside too, among the protected fields.
    pub names_sender: bool,
    /// The address lines (`reply-to`, `to`, `cc`, `bcc`) that stand outside only. Whoever sends on a message that he cannot read
    /// writes them: an answer with the opened text must not go there.
    pub only_outside: Vec<&'static str>,
}

/// What there is to show of a section.
#[derive(Debug)]
pub enum Content {
    /// A message of its own: header fields, `Content-Type`, body. The app shows it with the reader it shows
    /// every message with.
    Message(SecretBytes),
    /// Encrypted, and not opened.
    Closed(Closed),
}

/// Why an encrypted section is not opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closed {
    /// None of the own keys: the message is for these.
    NoKey(Vec<KeyId>),
    /// Anything else, by its reason.
    Error(Error),
}

/// The signature of a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    None,
    /// Good, and the key has the sender's address.
    Sender(Cert),
    /// Good, but by a key of somebody else.
    Other(Cert),
    /// The key was expired when it signed, or the signature is expired.
    Expired(Cert),
    Revoked(Cert),
    /// It does not fit the text.
    Bad,
    UnknownKey(Option<KeyId>),
    /// Over a hash that can be forged: it says nothing.
    WeakHash,
    Unsupported,
}

/// A message that was read.
#[derive(Debug, Default)]
pub struct Reading {
    /// Empty for a message without signatures and encryption: it is shown as always.
    pub sections: Vec<Section>,
    /// The sender's address, when the message has one that is clear.
    pub sender: Option<String>,
    /// Public keys that came in the text (blocks, not checked).
    pub keys: Vec<Vec<u8>>,
    /// What the signature of the encrypted message covers, else all of its inside, for its `Autocrypt-Gossip` fields. Around
    /// a part that is signed inside anybody can write fields.
    pub gossip_from: Option<SecretBytes>,
}

/// The words that only an encrypted message has.
static MARKS: [&[u8]; 4] = [b"application/pgp-encrypted", b"-----begin pgp message-----", b"application/pkcs7-mime", b"application/x-pkcs7-mime"];

/// Looks at a message from outside. Never fails: what does not read is judged by its words.
#[must_use]
pub fn look(raw: &[u8], limits: &Limits) -> Look {
    let mut out = Look { encrypted: MARKS.iter().any(|mark| contains(raw, mark)), signed: contains(raw, b"application/pgp-signature") };
    if out.encrypted {
        return out;
    }
    if raw.len() <= limits.message {
        look_inside(&crlf(raw), limits, 0, &mut out);
    }
    out
}

/// The words may be hidden in a transfer encoding: the text parts are decoded and looked at.
fn look_inside(raw: &[u8], limits: &Limits, depth: usize, out: &mut Look) {
    let Ok(entity) = Entity::parse(raw, limits) else {
        return;
    };
    let kind = entity.content_type().map(|ct| ct.kind).unwrap_or_default();
    if kind.starts_with("multipart/") {
        if depth < limits.mime_depth {
            for part in entity.parts(limits).unwrap_or_default() {
                look_inside(part, limits, depth + 1, out);
            }
        }
    } else if kind == "message/rfc822" {
        if depth < limits.mime_depth {
            look_inside(&entity.decoded().unwrap_or_default(), limits, depth + 1, out);
        }
    } else if kind.starts_with("text/") || kind.is_empty() {
        let text = entity.decoded().unwrap_or_default();
        out.encrypted |= contains(&text, b"-----begin pgp message-----");
        out.signed |= contains(&text, b"-----begin pgp signed message-----");
    }
}

/// Whether `text` has `word` (in lower case) in any case.
fn contains(text: &[u8], word: &[u8]) -> bool {
    let Some(first) = word.first() else {
        return true;
    };
    text.windows(word.len()).any(|w| w.first().is_some_and(|b| b.eq_ignore_ascii_case(first)) && w.eq_ignore_ascii_case(word))
}

struct State<'r, 'm> {
    ask: &'r Reader<'r>,
    outer: &'r Entity<'m>,
    /// The sender's address, when it is clear.
    sender: Option<String>,
    out: Reading,
    /// How many encrypted parts were opened or tried.
    opened: usize,
    parts: usize,
    /// Whether anything is signed or encrypted. Without it the message is shown as always.
    found: bool,
}

/// Reads a message. This opens encrypted parts, so it is called for a message the person opens, never in the
/// background: the time it takes, and that it happens at all, must not answer a sender's question.
///
/// # Errors
///
/// `TooLarge` or `Malformed` for a message that does not read at all. Whatever is wrong with one part is
/// said in its section.
pub fn read(raw: &[u8], ask: &Reader<'_>, rng: &mut dyn Rng) -> Result<Reading, Error> {
    let message = crlf(raw);
    let outer = Entity::parse(&message, ask.limits)?;
    let named = outer.one("from").ok().flatten().and_then(|from| address::single(&from.value()));
    let sender = named.filter(|named| address::single(ask.shown_from).as_ref() == Some(named));
    let out = Reading { sender: sender.clone(), ..Reading::default() };
    let mut state = State { ask, outer: &outer, sender, out, opened: 0, parts: 0, found: false };
    state.part(&message, 0, rng)?;
    if !state.found {
        state.out.sections.clear();
    }
    Ok(state.out)
}

impl State<'_, '_> {
    fn part(&mut self, raw: &[u8], depth: usize, rng: &mut dyn Rng) -> Result<(), Error> {
        self.parts += 1;
        crate::error::cap("mime-parts", self.parts, self.ask.limits.mime_parts)?;
        let entity = Entity::parse(raw, self.ask.limits)?;
        let Ok(kind) = entity.content_type() else {
            self.outside(&entity);
            return Ok(());
        };
        match kind.kind.as_str() {
            "multipart/encrypted" if kind.param_is("protocol", "application/pgp-encrypted") => self.encrypted(&entity, rng),
            "multipart/signed" if kind.param_is("protocol", "application/pgp-signature") => self.signed(&entity, depth, rng),
            "multipart/mixed" if depth < self.ask.limits.mime_depth && self.has_pgp(&entity, depth) => {
                for part in entity.parts(self.ask.limits)? {
                    self.part(part, depth + 1, rng)?;
                }
                Ok(())
            }
            // The same text twice, as text and as HTML: the text is read, the HTML is left out.
            "multipart/alternative" if depth < self.ask.limits.mime_depth => {
                let parts = entity.parts(self.ask.limits).unwrap_or_default();
                match parts.into_iter().find(|part| self.is_pgp_text(part)) {
                    Some(text) => self.part(text, depth + 1, rng),
                    None => {
                        self.outside(&entity);
                        Ok(())
                    }
                }
            }
            "text/plain" => match entity.decoded() {
                Ok(text) if inline::has_pgp(&text) => self.inline(&text, &kind, rng),
                _ => {
                    self.outside(&entity);
                    Ok(())
                }
            },
            other => {
                if other == "application/pgp-keys" {
                    if let Ok(data) = entity.decoded().and_then(|key| armor::data_of(&key, Kind::PublicKey, self.ask.limits)) {
                        self.out.keys.push(data);
                    }
                }
                self.outside(&entity);
                Ok(())
            }
        }
    }

    /// Whether a part directly inside this one, or inside a `multipart/mixed` of it, is PGP.
    fn has_pgp(&self, entity: &Entity<'_>, depth: usize) -> bool {
        entity.parts(self.ask.limits).unwrap_or_default().into_iter().any(|part| {
            let Ok(entity) = Entity::parse(part, self.ask.limits) else {
                return false;
            };
            match entity.content_type().map(|ct| ct.kind).unwrap_or_default().as_str() {
                "multipart/encrypted" | "multipart/signed" => true,
                "multipart/mixed" => depth < self.ask.limits.mime_depth && self.has_pgp(&entity, depth + 1),
                "multipart/alternative" => entity.parts(self.ask.limits).unwrap_or_default().iter().any(|part| self.is_pgp_text(part)),
                _ => self.is_pgp_text(part),
            }
        })
    }

    fn is_pgp_text(&self, part: &[u8]) -> bool {
        Entity::parse(part, self.ask.limits).is_ok_and(|entity| {
            entity.content_type().is_ok_and(|ct| ct.kind == "text/plain") && entity.decoded().is_ok_and(|text| inline::has_pgp(&text))
        })
    }

    fn push(&mut self, content: Content, encrypted: bool, signature: Signature) {
        let only_outside = only_outside(self.outer, None);
        self.out.sections.push(Section { content, encrypted, signature, has_fields: false, other_sender: false, names_sender: false, only_outside });
    }

    /// A part without protection.
    fn outside(&mut self, entity: &Entity<'_>) {
        let message = as_message(self.outer, entity, false);
        self.push(Content::Message(SecretBytes::new(message)), false, Signature::None);
    }

    /// Text without a MIME header of its own.
    fn text(&self, text: &[u8], charset: Option<&str>) -> SecretBytes {
        let charset = charset
            .filter(|c| !c.is_empty() && c.len() <= 40 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b)))
            .unwrap_or("utf-8");
        let part = [format!("Content-Type: text/plain; charset=\"{charset}\"\r\nContent-Transfer-Encoding: 8bit\r\n\r\n").as_bytes(), text].concat();
        // The part was just written: it reads.
        let part = zeroize::Zeroizing::new(part);
        SecretBytes::new(Entity::parse(&part, self.ask.limits).map(|entity| as_message(self.outer, &entity, false)).unwrap_or_default())
    }

    fn inline(&mut self, text: &[u8], kind: &ContentType, rng: &mut dyn Rng) -> Result<(), Error> {
        let charset = kind.param("charset");
        for piece in inline::pieces(text, self.ask.limits)? {
            match piece {
                Piece::Text(text) | Piece::Broken(text, _) => {
                    let text = self.text(&text, charset);
                    self.push(Content::Message(text), false, Signature::None);
                }
                Piece::Signed(signed) => {
                    self.found = true;
                    let signature =
                        self.judge(self.ask.engine.verify(&signed.text, &signed.signature, self.ask.certs, self.ask.now, self.ask.limits));
                    let text = self.text(&signed.text, charset);
                    self.push(Content::Message(text), false, signature);
                }
                Piece::Message(block) => {
                    self.found = true;
                    match self.open(&block.data, rng) {
                        Ok(opened) => {
                            let signature = self.judge(Ok(opened.signatures));
                            let text = self.text(opened.plain.expose(), block.charset.as_deref());
                            self.push(Content::Message(text), true, signature);
                        }
                        Err(closed) => self.push(Content::Closed(closed), true, Signature::None),
                    }
                }
                Piece::Key(block) => {
                    self.found = true;
                    self.out.keys.push(block.data);
                }
            }
        }
        Ok(())
    }

    fn signed(&mut self, entity: &Entity<'_>, depth: usize, rng: &mut dyn Rng) -> Result<(), Error> {
        self.found = true;
        let parts = entity.parts(self.ask.limits)?;
        let [content, signature] = parts.as_slice() else {
            self.outside(entity);
            return Ok(());
        };
        let part = Entity::parse(content, self.ask.limits)?;
        // A signature around an encrypted part says who sent the bytes, not who wrote the text: the part
        // is read as if the signature were not there.
        let wraps = part.content_type().is_ok_and(|ct| ct.kind == "multipart/encrypted") || self.is_pgp_text(content) || self.has_pgp(&part, depth);
        if wraps && depth < self.ask.limits.mime_depth {
            return self.part(content, depth + 1, rng);
        }
        let signature = self.check(content, signature);
        self.push_part(&part, false, signature);
        Ok(())
    }

    /// Checks the signature part over exactly the bytes of `content`.
    fn check(&self, content: &[u8], signature: &[u8]) -> Signature {
        let limits = self.ask.limits;
        let read = || {
            let part = Entity::parse(signature, limits)?;
            if part.content_type()?.kind != "application/pgp-signature" {
                return Err(Error::Malformed("signature-part"));
            }
            let packets = armor::data_of(&part.decoded()?, Kind::Signature, limits)?;
            self.ask.engine.verify(content, &packets, self.ask.certs, self.ask.now, limits)
        };
        self.judge(read())
    }

    /// Adds a part whose header fields may be the message's.
    fn push_part(&mut self, part: &Entity<'_>, encrypted: bool, signature: Signature) {
        // Inside a signed part the fields count only when the signature is the sender's.
        let has_fields = has_protected_fields(part) && (encrypted || matches!(signature, Signature::Sender(_)));
        let inner = part.one("from").ok().flatten().map(|from| address::single(&from.value()));
        let names_sender = has_protected_fields(part) && self.sender.is_some() && inner.as_ref() == Some(&self.sender);
        let other_sender = has_protected_fields(part) && inner.is_some_and(|inner| inner.is_none() || inner != self.sender);
        let only_outside = only_outside(self.outer, Some(part).filter(|_| has_fields));
        let message = SecretBytes::new(as_message(self.outer, part, has_fields));
        self.out.sections.push(Section { content: Content::Message(message), encrypted, signature, has_fields, other_sender, names_sender, only_outside });
    }

    fn encrypted(&mut self, entity: &Entity<'_>, rng: &mut dyn Rng) -> Result<(), Error> {
        self.found = true;
        let closed = |state: &mut Self, why| state.push(Content::Closed(Closed::Error(why)), true, Signature::None);
        let parts = entity.parts(self.ask.limits)?;
        let [version, data] = parts.as_slice() else {
            closed(self, Error::Malformed("encrypted-parts"));
            return Ok(());
        };
        let read = || {
            if Entity::parse(version, self.ask.limits)?.content_type()?.kind != "application/pgp-encrypted" {
                return Err(Error::Malformed("encrypted-parts"));
            }
            armor::data_of(&Entity::parse(data, self.ask.limits)?.decoded()?, Kind::Message, self.ask.limits)
        };
        let opened = match read().map_err(Closed::Error).and_then(|data| self.open(&data, rng)) {
            Ok(opened) => opened,
            Err(why) => {
                self.push(Content::Closed(why), true, Signature::None);
                return Ok(());
            }
        };
        let payload = SecretBytes::new(crlf(opened.plain.expose()));
        let part = match Entity::parse(payload.expose(), self.ask.limits) {
            Ok(part) => part,
            Err(why) => {
                closed(self, why);
                return Ok(());
            }
        };
        let signature = self.judge(Ok(opened.signatures));
        // Signed first, encrypted after (RFC 3156, section 6.1): the signature is a part inside.
        let inner_signed = part.content_type().is_ok_and(|ct| ct.kind == "multipart/signed" && ct.param_is("protocol", "application/pgp-signature"));
        let mut signed_part = None;
        if signature == Signature::None && inner_signed {
            if let Some([content, inner]) = part.parts(self.ask.limits).ok().as_deref() {
                if let Ok(content_part) = Entity::parse(content, self.ask.limits) {
                    let signature = self.check(content, inner);
                    self.push_part(&content_part, true, signature);
                    signed_part = Some(SecretBytes::new(content.to_vec()));
                }
            }
        }
        if signed_part.is_none() {
            self.push_part(&part, true, signature);
        }
        if self.out.gossip_from.is_none() {
            self.out.gossip_from = signed_part.or(Some(payload));
        }
        Ok(())
    }

    /// Opens encrypted data with the own keys it names, or tries some when it hides them.
    fn open(&mut self, data: &[u8], rng: &mut dyn Rng) -> Result<crate::engine::Opened, Closed> {
        let limits = self.ask.limits;
        self.opened += 1;
        crate::error::cap("encrypted-parts", self.opened, limits.encrypted_parts).map_err(Closed::Error)?;
        let recipients = self.ask.engine.recipients(data, limits).map_err(Closed::Error)?;
        crate::error::cap("recipients", recipients.ids.len() + recipients.hidden, limits.recipients).map_err(Closed::Error)?;
        let mut keys = self.ask.own.with_ids(&recipients.ids).map_err(Closed::Error)?;
        if recipients.hidden > 0 {
            for key in self.ask.own.all().map_err(Closed::Error)? {
                if keys.len() < limits.hidden_tries && !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        for key in keys {
            let key = match self.ask.own.open(&key) {
                Ok(key) => key,
                // A key whose file or entry is gone: another one may do.
                Err(Error::KeyMissing) => continue,
                Err(why) => return Err(Closed::Error(why)),
            };
            match self.ask.engine.open(data, &key, self.ask.certs, self.ask.now, limits, rng) {
                Err(Error::KeyMissing) => {}
                Err(why) => return Err(Closed::Error(why)),
                Ok(opened) => return Ok(opened),
            }
        }
        Err(Closed::NoKey(recipients.ids))
    }

    /// One answer for the signatures of one text.
    fn judge(&self, found: Result<Vec<Found>, Error>) -> Signature {
        let found = match found {
            Ok(found) => found,
            Err(Error::Malformed(_) | Error::TooLarge { .. }) => return Signature::Bad,
            Err(_) => return Signature::Unsupported,
        };
        let each = found.into_iter().map(|one| match one.status {
            Status::Good(cert) if self.sender.as_ref().is_some_and(|sender| self.ask.certs.is_of(&cert, sender)) => Signature::Sender(cert),
            Status::Good(cert) => Signature::Other(cert),
            Status::Expired(cert) => Signature::Expired(cert),
            Status::Revoked(cert) => Signature::Revoked(cert),
            Status::Bad => Signature::Bad,
            Status::UnknownKey => Signature::UnknownKey(one.issuer.id.or(one.issuer.fingerprint.map(|f| f.key_id()))),
            Status::WeakHash => Signature::WeakHash,
            Status::Unsupported => Signature::Unsupported,
        });
        each.min_by_key(rank).unwrap_or(Signature::None)
    }
}

/// Which of several signatures is shown: a good one of the sender, a good one, then the worst news.
fn rank(signature: &Signature) -> u8 {
    match signature {
        Signature::Sender(_) => 0,
        Signature::Other(_) => 1,
        Signature::Bad => 2,
        Signature::Revoked(_) => 3,
        Signature::Expired(_) => 4,
        Signature::WeakHash => 5,
        Signature::UnknownKey(_) => 6,
        Signature::Unsupported => 7,
        Signature::None => 8,
    }
}

#[cfg(test)]
#[path = "read_test.rs"]
mod read_test;
