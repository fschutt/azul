//! Which certificate authorities the clients of this crate believe, and which keys may sign nothing.
//!
//! A client of ours that builds its own TLS configuration had the public roots, whatever the person had set in the
//! shared config (`trust`, crate azlin-trust): an authority that was blocked still counted there. [`Trust`] is what
//! every such client takes now, in one piece.
//!
//! **Blocked means the key, not the certificate.** Taking a root out of the list of roots does not help against an
//! intermediate of it that another root has signed as well, and an intermediate is in no list at all. The one place
//! every chain goes through is the signature check: rustls asks the crypto provider whether the key of an
//! issuer has signed the next certificate. A provider that went through [`Blocked::guard`] answers "no" for a blocked key, so
//! nothing it signed is believed: a root, an intermediate, any cross-signed copy of either, and a server that
//! holds the key itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{Arc, Mutex, PoisonError},
};

use rustls::{
    crypto::{CryptoProvider, WebPkiSupportedAlgorithms},
    pki_types::{
        pem::PemObject, AlgorithmIdentifier, CertificateDer, InvalidSignature,
        SignatureVerificationAlgorithm,
    },
};

/// The public keys (the value of `subjectPublicKey`) that may sign nothing.
type Keys = Arc<BTreeSet<Vec<u8>>>;

/// Keys nobody of ours believes any more. A clone shares them.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Blocked {
    list: List,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum List {
    These(Keys),
    /// The list could not be read, so no key is believed ([`Blocked::everything`]).
    Everything,
    /// What a shared config says at the moment somebody asks.
    #[cfg(feature = "shared-config")]
    Followed(Arc<Followed>),
}

impl Default for List {
    fn default() -> List {
        List::These(Keys::default())
    }
}

/// Whose shared config it is.
#[cfg(feature = "shared-config")]
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    ThisPerson,
    #[cfg(test)]
    File(String),
}

/// A shared config, read again when one of its files changed. Two of the same source are the same list.
#[cfg(feature = "shared-config")]
struct Followed {
    source: Source,
    seen: Mutex<Option<Seen>>,
}

/// What a shared config said the last time it was read.
#[cfg(feature = "shared-config")]
struct Seen {
    stamp: azlin_trust::Stamp,
    /// The blocked keys, or why nobody can say which they are.
    list: Result<Keys, String>,
    /// How often the list was another one than before.
    turn: u64,
    /// The reason was written to the standard error stream.
    is_said: bool,
}

#[cfg(feature = "shared-config")]
impl Followed {
    /// Asks the list as it is now. A look at the files' names costs some microseconds, and a handshake asks a few times.
    fn now<T>(&self, ask: impl FnOnce(&mut Seen) -> T) -> T {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let current = match seen.take() {
            Some(seen) if seen.stamp.is_current() => seen,
            before => {
                let (said, stamp) = match &self.source {
                    Source::ThisPerson => azlin_trust::stamped_trust_of_this_person(),
                    #[cfg(test)]
                    Source::File(path) => azlin_trust::stamped_trust(Some(path), None),
                };
                let list = said.and_then(|said| keys_of(&said.distrusted));
                match before {
                    Some(before) if before.list == list => Seen { stamp, ..before },
                    Some(before) => Seen { stamp, list, turn: before.turn + 1, is_said: false },
                    None => Seen { stamp, list, turn: 0, is_said: false },
                }
            }
        };
        ask(seen.insert(current))
    }
}

#[cfg(feature = "shared-config")]
impl PartialEq for Followed {
    fn eq(&self, other: &Followed) -> bool {
        self.source == other.source
    }
}

#[cfg(feature = "shared-config")]
impl Eq for Followed {}

#[cfg(feature = "shared-config")]
impl PartialOrd for Followed {
    fn partial_cmp(&self, other: &Followed) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(feature = "shared-config")]
impl Ord for Followed {
    fn cmp(&self, other: &Followed) -> std::cmp::Ordering {
        self.source.cmp(&other.source)
    }
}

impl fmt::Debug for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.list {
            List::These(keys) => write!(f, "Blocked({} keys)", keys.len()),
            List::Everything => f.write_str("Blocked(every key)"),
            #[cfg(feature = "shared-config")]
            List::Followed(_) => f.write_str("Blocked(what the shared config says)"),
        }
    }
}

impl Blocked {
    /// No key.
    #[must_use]
    pub fn none() -> Blocked {
        Blocked::default()
    }

    /// Every key: no server is believed. What a client has when the list exists and cannot be read, and there is nobody to
    /// give the error to.
    #[must_use]
    pub fn everything() -> Blocked {
        Blocked { list: List::Everything }
    }

    /// What the person this process runs as has blocked in the shared config of the Azlin apps, at each moment: the config is
    /// read again when it changed, so a service that runs for months follows it. While it cannot be read no key is believed,
    /// and the reason is said on the standard error stream ([`Blocked::unreadable`] has it too).
    #[cfg(feature = "shared-config")]
    #[must_use]
    pub fn of_this_person() -> Blocked {
        Blocked::following(Source::ThisPerson)
    }

    #[cfg(feature = "shared-config")]
    fn following(source: Source) -> Blocked {
        Blocked { list: List::Followed(Arc::new(Followed { source, seen: Mutex::new(None) })) }
    }

    /// [`Blocked::of_this_person`] for a client that can return an error.
    ///
    /// # Errors
    ///
    /// The list exists and cannot be read now.
    #[cfg(feature = "shared-config")]
    pub fn read_of_this_person() -> Result<Blocked, String> {
        let blocked = Blocked::of_this_person();
        match blocked.unreadable() {
            Some(why) => Err(why),
            None => Ok(blocked),
        }
    }

    fn holds(&self, key: &[u8]) -> bool {
        match &self.list {
            List::These(keys) => keys.contains(key),
            List::Everything => true,
            #[cfg(feature = "shared-config")]
            List::Followed(followed) => followed.now(|seen| match &seen.list {
                Ok(keys) => keys.contains(key),
                Err(why) => {
                    if !seen.is_said {
                        eprintln!("[tls] {why}: every TLS connection is refused");
                        seen.is_said = true;
                    }
                    true
                }
            }),
        }
    }

    /// Why nobody is believed now: the list that is followed cannot be read.
    #[must_use]
    pub fn unreadable(&self) -> Option<String> {
        match &self.list {
            List::These(_) | List::Everything => None,
            #[cfg(feature = "shared-config")]
            List::Followed(followed) => followed.now(|seen| seen.list.as_ref().err().cloned()),
        }
    }

    /// Another number each time the list changed. A connection that was made before may not be taken up again: a server that is
    /// remembered (a TLS session) signs nothing, so nobody would ask about its key.
    #[must_use]
    pub fn turn(&self) -> u64 {
        match &self.list {
            List::These(_) | List::Everything => 0,
            #[cfg(feature = "shared-config")]
            List::Followed(followed) => followed.now(|seen| seen.turn),
        }
    }

    /// The keys of all certificates in `pems`: roots, intermediates, whatever the person names, also a root of the time
    /// before version 3 (azul's own connections read them the same way).
    ///
    /// # Errors
    ///
    /// A text without a certificate, or with one that does not parse. The caller then makes no connection: a list that
    /// cannot be read blocks nothing.
    pub fn keys_of(pems: &[String]) -> Result<Blocked, String> {
        Ok(Blocked { list: List::These(keys_of(pems)?) })
    }

    /// Whether no key is blocked now.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match &self.list {
            List::These(keys) => keys.is_empty(),
            List::Everything => false,
            #[cfg(feature = "shared-config")]
            List::Followed(followed) => followed.now(|seen| seen.list.as_ref().is_ok_and(|keys| keys.is_empty())),
        }
    }

    /// `provider`, which believes no signature of a blocked key.
    #[must_use]
    pub fn guard(&self, mut provider: CryptoProvider) -> CryptoProvider {
        // a list that is followed can be empty now and hold a key tomorrow: it is asked every time
        let is_nothing = matches!(&self.list, List::These(keys) if keys.is_empty());
        if !is_nothing {
            provider.signature_verification_algorithms =
                guarded(self, provider.signature_verification_algorithms);
        }
        provider
    }
}

fn keys_of(pems: &[String]) -> Result<Keys, String> {
    let mut keys = BTreeSet::new();
    for (i, pem) in pems.iter().enumerate() {
        for certificate in certificates(pem).map_err(|why| format!("blocked certificate {}: {why}", i + 1))? {
            let anchor = webpki::anchor_from_trusted_cert(&certificate)
                .map_err(|why| format!("blocked certificate {}: {why:?}", i + 1))?;
            let key = key_in(&anchor.subject_public_key_info)
                .ok_or_else(|| format!("blocked certificate {}: its key cannot be read", i + 1))?;
            keys.extend(short_form(key));
            keys.insert(key.to_vec());
        }
    }
    Ok(Arc::new(keys))
}

/// The certificates of a PEM text.
pub(crate) fn certificates(pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let all = CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|why| format!("no PEM text: {why}"))?;
    if all.is_empty() {
        return Err(String::from("no certificate in it"));
    }
    Ok(all)
}

/// The key in the content of a `SubjectPublicKeyInfo` as the check of a signature gets it: the content of the BIT STRING
/// behind the algorithm, without the count of unused bits, which is 0 for every key.
fn key_in(info: &[u8]) -> Option<&[u8]> {
    let (_, rest) = element(0x30, info)?;
    let (bits, _) = element(0x03, rest)?;
    match bits.split_first()? {
        (0, key) => Some(key),
        _ => None,
    }
}

/// The same point of an elliptic curve in its short form (2 or 3, then one coordinate): a second certificate for a key can
/// have it that way. Nothing for a key that is no point in the long form (4, then both coordinates of the same length).
fn short_form(key: &[u8]) -> Option<Vec<u8>> {
    let (&4, point) = key.split_first()? else {
        return None;
    };
    let (x, y) = point.split_at_checked(point.len() / 2)?;
    if x.len() != y.len() || !matches!(x.len(), 32 | 48 | 66) {
        return None;
    }
    Some([&[2 | (y.last()? & 1)], x].concat())
}

/// The content of the DER element with this tag at the start of `der`, and what follows the element.
fn element(tag: u8, der: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&found, rest) = der.split_first()?;
    let (&first, rest) = rest.split_first()?;
    if found != tag {
        return None;
    }
    let (len, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let (len, rest) = rest.split_at_checked(usize::from(first & 0x7F))?;
        if len.is_empty() || len.len() > 4 {
            return None;
        }
        (
            len.iter()
                .fold(0, |sum, byte| sum << 8 | usize::from(*byte)),
            rest,
        )
    };
    rest.split_at_checked(len)
}

/// A check of signatures that knows the blocked keys.
struct Guarded {
    inner: &'static dyn SignatureVerificationAlgorithm,
    blocked: Blocked,
}

impl fmt::Debug for Guarded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} without {:?}", self.inner, self.blocked)
    }
}

impl SignatureVerificationAlgorithm for Guarded {
    fn verify_signature(
        &self,
        public_key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), InvalidSignature> {
        if self.blocked.holds(public_key) {
            return Err(InvalidSignature);
        }
        self.inner.verify_signature(public_key, message, signature)
    }

    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        self.inner.public_key_alg_id()
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        self.inner.signature_alg_id()
    }

    fn fips(&self) -> bool {
        self.inner.fips()
    }
}

/// `plain` with every check guarded. rustls wants these tables for the life of the program (`'static`), so each is made
/// once for a set of keys and a table and kept: a program has one list, and the one it follows stays the same when the person
/// changes what is in it.
fn guarded(blocked: &Blocked, plain: WebPkiSupportedAlgorithms) -> WebPkiSupportedAlgorithms {
    type Made = BTreeMap<(Blocked, usize, usize), WebPkiSupportedAlgorithms>;
    static MADE: Mutex<Made> = Mutex::new(BTreeMap::new());

    let guard = |inner: &'static dyn SignatureVerificationAlgorithm| -> &'static dyn SignatureVerificationAlgorithm {
        Box::leak(Box::new(Guarded { inner, blocked: blocked.clone() }))
    };
    // Two providers of ours differ in their key exchange and share these tables: the address says which it is.
    let of = (
        blocked.clone(),
        plain.all.as_ptr() as usize,
        plain.mapping.as_ptr() as usize,
    );
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    *made.entry(of).or_insert_with(|| WebPkiSupportedAlgorithms {
        all: Box::leak(plain.all.iter().map(|inner| guard(*inner)).collect()),
        mapping: Box::leak(
            plain
                .mapping
                .iter()
                .map(|(scheme, checks)| {
                    (
                        *scheme,
                        &*Box::leak(
                            checks
                                .iter()
                                .map(|inner| guard(*inner))
                                .collect::<Box<[_]>>(),
                        ),
                    )
                })
                .collect(),
        ),
    })
}

/// What a client of ours believes: the roots, and the keys that count no more. Both halves are needed, so a
/// client takes them in one piece and hands `blocked` to [`crate::ClientTls::blocking`].
#[cfg(feature = "ureq")]
#[derive(Debug, Clone)]
pub struct Trust {
    /// The roots of a ureq agent.
    pub roots: ureq::tls::RootCerts,
    pub blocked: Blocked,
}

#[cfg(feature = "ureq")]
impl Trust {
    /// The public roots, and no key blocked: for a client that is told so, never because a config could not be
    /// read.
    #[must_use]
    pub fn public() -> Trust {
        Trust {
            roots: ureq::tls::RootCerts::WebPki,
            blocked: Blocked::none(),
        }
    }

    /// The roots `pinned` (none: the public ones) without what the keys of `distrusted` have signed.
    ///
    /// # Errors
    ///
    /// A certificate that does not parse, named by its place in its list.
    pub fn of(pinned: Option<&[String]>, distrusted: &[String]) -> Result<Trust, String> {
        let blocked = Blocked::keys_of(distrusted)?;
        let Some(pinned) = pinned else {
            return Ok(Trust {
                blocked,
                ..Trust::public()
            });
        };
        let mut roots = Vec::new();
        for (i, pem) in pinned.iter().enumerate() {
            let found = certificates(pem).map_err(|why| format!("pinned root {}: {why}", i + 1))?;
            roots.extend(
                found
                    .iter()
                    .map(|root| ureq::tls::Certificate::from_der(root).to_owned()),
            );
        }
        Ok(Trust {
            roots: ureq::tls::RootCerts::Specific(Arc::new(roots)),
            blocked,
        })
    }

    /// What the person this process runs as has set in the shared config of the Azlin apps: only for a client that talks to
    /// servers the person names (the secret stores: a company's own Vault has a company's own authority).
    ///
    /// # Errors
    ///
    /// The config, or a certificate it names, cannot be read. The client then makes no connection.
    #[cfg(feature = "shared-config")]
    pub fn of_this_person() -> Result<Trust, String> {
        let blocked = Blocked::read_of_this_person()?;
        let pinned = azlin_trust::trust_of_this_person()?.pinned;
        Ok(Trust { blocked, ..Trust::of(pinned.as_deref(), &[])? })
    }

    /// The public roots without what that person has blocked: for every other program. `pinned_roots` do not count
    /// here. The config can take an authority away and cannot bring one, because whoever writes that file and names a proxy
    /// would then stand between a drive token and its server (`azul_storage::trust::public_among`); and a company
    /// that pins the authority of an internal server still needs its backups, its tools and its certificates.
    ///
    /// The config is followed while the program runs, and nobody is believed while it cannot be read
    /// ([`Blocked::of_this_person`]).
    #[cfg(feature = "shared-config")]
    #[must_use]
    pub fn public_of_this_person() -> Trust {
        Trust { blocked: Blocked::of_this_person(), ..Trust::public() }
    }
}

#[cfg(test)]
#[path = "trust_test.rs"]
mod trust_test;
