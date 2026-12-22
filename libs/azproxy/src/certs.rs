//! The certificate of a site: where it is kept, how one is put in place, how it is looked at again, and what
//! `azproxy status` says about it.
//!
//! The source in this version is a file: `sites/<host>/tls/bundle.pem` in the state folder (mode 0600), the chain and
//! the private key in one PEM file, put there by `azproxy cert` (which checks the pair first, so a pair that would not
//! serve is never written). A certificate belongs to one site and is only served for a host it names: a pair that does
//! not name the host of its site is refused ([`check`], code `certificate-host`), also when it is a good certificate of
//! another host. A certificate for several sites (a wildcard) is put in place once for each site. A certificate authority that is asked over
//! ACME ([`crate::acme_serve`]) writes the same file. The file is written whole and renamed into place, so a look never sees half of one.
//!
//! Rotation: every look of the loop that follows the place also reads the file again ([`refresh`]). A bundle that
//! loads and differs from the one in use is swapped in; the handshakes that follow use it and the connections that
//! are open keep theirs. A bundle that does not load (it ran out, the key does not match, the file is damaged) is
//! left where it is: the old certificate keeps serving, and the line of `state/certificate.txt` says why the new one
//! was not taken. So a bad rotation costs a line in the status, never the site.
//!
//! A site that has no certificate that serves has the self-signed pair of [`crate::selfsigned`], made by the look that finds none:
//! HTTPS answers from the first minute. The state `self-signed` of the status says so, and the first good bundle takes its place.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex};

use crate::{
    limits::Limits,
    selfsigned,
    server::Mode,
    store::Store,
    strict::Lines,
    tls::{self, Certificates, Loaded, Policy},
};

/// The first line of `state/certificate.txt`.
pub const HEADER: &str = "azproxy-certificate 1";

/// The most bytes of a bundle: a chain, a key and the lines around them.
#[must_use]
pub fn bundle_cap(limits: &Limits) -> usize {
    limits.chain_bytes.saturating_add(limits.key_bytes)
}

fn bad(code: &str, message: String) -> Failure {
    Failure::new(exit::INTEGRITY, code, message)
}

/// Takes the certificates and the private key out of PEM text, in any order, and says which is which. Blocks of
/// other kinds (parameters, comments) are left out.
///
/// # Errors
///
/// An integrity failure (65) for text that is not PEM, a block that is not closed, more than one private key, a key
/// that is encrypted, or a file over the caps.
pub fn split_bundle(bytes: &[u8], limits: &Limits) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    if bytes.len() > bundle_cap(limits) {
        return Err(bad("certificate-too-big", format!("the certificate and key text is {} bytes; the most is {} (settings chain-bytes and key-bytes)", bytes.len(), bundle_cap(limits))));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad("certificate-bad", "the certificate and key file is not text: it is PEM, not DER (openssl x509 -inform der -out cert.pem converts it)".to_string()))?;
    let (mut chain, mut key) = (String::new(), String::new());
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN ") {
        let after = &rest[start + "-----BEGIN ".len()..];
        let label_end = after.find("-----").ok_or_else(|| bad("certificate-bad", "a line that begins with -----BEGIN does not end with -----".to_string()))?;
        let label = &after[..label_end];
        let end_marker = format!("-----END {label}-----");
        let block_end = rest[start..].find(&end_marker).ok_or_else(|| bad("certificate-bad", format!("the block {label:?} is not closed (no {end_marker})")))? + start + end_marker.len();
        let block = &rest[start..block_end];
        match label {
            "CERTIFICATE" => {
                chain.push_str(block);
                chain.push('\n');
            }
            "ENCRYPTED PRIVATE KEY" => return Err(bad("certificate-bad", "the private key is encrypted. Take the password off first: openssl pkcs8 -in key.pem -out plain.pem".to_string())),
            label if label.ends_with("PRIVATE KEY") => {
                if !key.is_empty() {
                    return Err(bad("certificate-bad", "the file holds more than one private key".to_string()));
                }
                key.push_str(block);
                key.push('\n');
            }
            _ => {}
        }
        rest = &rest[block_end..];
    }
    if chain.is_empty() {
        return Err(bad("certificate-bad", "the file holds no certificate (a block that begins with -----BEGIN CERTIFICATE-----)".to_string()));
    }
    if key.is_empty() {
        return Err(bad("certificate-bad", "the file holds no private key (a block that begins with -----BEGIN PRIVATE KEY-----)".to_string()));
    }
    Ok((chain.into_bytes(), key.into_bytes()))
}

/// The bundle as one text: the chain, then the key.
#[must_use]
pub fn join_bundle(chain: &[u8], key: &[u8]) -> Vec<u8> {
    let mut bundle = chain.to_vec();
    if !bundle.ends_with(b"\n") {
        bundle.push(b'\n');
    }
    bundle.extend_from_slice(key);
    if !bundle.ends_with(b"\n") {
        bundle.push(b'\n');
    }
    bundle
}

/// Reads a bundle and checks that the pair would serve, and, when `host` is given, that the certificate names that
/// host (a name of the certificate, or a wildcard that covers it).
///
/// # Errors
///
/// A usage failure (64) for a `host` that is no host name, the failures of [`split_bundle`] and [`tls::load`], and an
/// integrity failure (65) `certificate-host` for a certificate that does not name `host`.
pub fn check(bundle: &[u8], limits: &Limits, policy: Policy, now: u64, host: Option<&str>) -> Result<Loaded, Failure> {
    if let Some(host) = host.filter(|host| !crate::store::valid_site_name(host)) {
        return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let (chain, key) = split_bundle(bundle, limits)?;
    let loaded = tls::load(&chain, &key, limits, policy, now)?;
    match host {
        Some(host) if !loaded.names_host(host) => Err(bad("certificate-host", format!("the certificate is for {} and not for {host}: a certificate is only served for a host it names", loaded.facts.names.join(", ")))),
        _ => Ok(loaded),
    }
}

/// Checks a bundle against the host of a site and puts it in place in the folder of that site.
///
/// # Errors
///
/// The failures of [`check`], a usage failure (64) for a store that is not the store of a site, and an IO failure (74).
pub fn import(store: &Store, bundle: &[u8], limits: &Limits, policy: Policy, now: u64) -> Result<Loaded, Failure> {
    let host = store.site_name().ok_or_else(|| Failure::usage("a certificate belongs to a site: name it with --site HOST"))?;
    let loaded = check(bundle, limits, policy, now, Some(&host))?;
    if loaded.facts.self_issued && store.acme_file().is_file() {
        return Err(on_acme(&host));
    }
    let (chain, key) = split_bundle(bundle, limits)?;
    perm::make_private_dir(&store.tls_dir())?;
    // A certificate that a person puts here is this site's own from now on: nobody waits for another one, and what the tries for the one before
    // it found is not about it.
    crate::acme_site::Request::withdraw(store);
    for path in [crate::acme_site::Origin::file(store), store.acme_state_file()] {
        let _ = std::fs::remove_file(path);
    }
    perm::write_file(&store.bundle_file(), &join_bundle(&chain, &key), 0o600, true)?;
    Ok(loaded)
}

/// The refusal of a file that is its own issuer for a site that is kept by ACME: the proxy counts it as no certificate and would put the next
/// one of the authority over it, with its key, within seconds.
#[must_use]
pub fn on_acme(host: &str) -> Failure {
    Failure::new(exit::REFUSED, "certificate-on-acme", format!("{host} is kept by ACME, and this certificate is its own issuer: the authority's would take its place at once. Take the site off ACME first: azproxy acme off {host}"))
}

/// The line for a certificate of a person that was put on a site that is kept by ACME.
#[must_use]
pub fn acme_goes_on(host: &str) -> String {
    format!("{host} is kept by ACME: the authority's next certificate takes the place of this one. To keep yours: azproxy acme off {host}")
}

/// What the status of the certificate is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// A certificate is in use, and the file says the same.
    Serving,
    /// There is no certificate and the self-signed pair could not be made: the HTTPS listener has nothing to say a handshake with.
    None,
    /// There is no certificate of an authority or of the person yet: the self-signed pair of this server is in use.
    SelfSigned,
    /// A certificate is in use, and the file holds one that was not taken (its reason is in the note).
    Kept,
}

impl State {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            State::Serving => "serving",
            State::None => "none",
            State::SelfSigned => "self-signed",
            State::Kept => "kept-old",
        }
    }

    fn from_word(word: &str) -> Option<State> {
        [State::Serving, State::None, State::SelfSigned, State::Kept].into_iter().find(|state| state.word() == word)
    }
}

/// `state/certificate.txt`: what the last look at the certificate found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertStatus {
    /// Seconds since 1970 of the look.
    pub checked: u64,
    pub state: State,
    /// The SHA-256 of the leaf in use.
    pub sha256: Option<[u8; 32]>,
    /// Seconds since 1970 at which the leaf in use runs out; 0 when there is none.
    pub not_after: u64,
    pub names: Vec<String>,
    pub policy: Policy,
    /// Handshakes since the start with a hybrid key exchange, and with a classical one.
    pub hybrid: u64,
    pub classical: u64,
    pub note: String,
}

impl CertStatus {
    /// Whole days from `now` until the certificate in use runs out.
    #[must_use]
    pub fn days_left(&self, now: u64) -> u64 {
        self.not_after.saturating_sub(now) / 86_400
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let note: String = self.note.chars().filter(|c| !c.is_control()).take(400).collect();
        format!(
            "{HEADER}\nchecked {}\nstate {}\nsha256 {}\nnot-after {}\nnames {}\ngroups {}\nhybrid {}\nclassical {}\nnote {}\n",
            self.checked,
            self.state.word(),
            self.sha256.map_or_else(|| "-".to_string(), |sha| hex(&sha)),
            self.not_after,
            if self.names.is_empty() { "-".to_string() } else { self.names.join(",") },
            self.policy.word(),
            self.hybrid,
            self.classical,
            if note.is_empty() { "-" } else { &note },
        )
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not a certificate status.
    pub fn parse(text: &str) -> Result<CertStatus, Failure> {
        let mut lines = Lines::new("the certificate status file", text, HEADER)?;
        let bad = || Failure::config("file-line", "the certificate status file has a value that is not what its line holds");
        let checked = lines.line("checked")?.parse().map_err(|_| bad())?;
        let state = State::from_word(lines.line("state")?).ok_or_else(bad)?;
        let sha256 = match lines.line("sha256")? {
            "-" => None,
            text => Some(unhex::<32>(text).ok_or_else(bad)?),
        };
        let not_after = lines.line("not-after")?.parse().map_err(|_| bad())?;
        let names = match lines.line("names")? {
            "-" => Vec::new(),
            text => text.split(',').map(str::to_string).collect(),
        };
        let policy = Policy::from_word(lines.line("groups")?).ok_or_else(bad)?;
        let hybrid = lines.line("hybrid")?.parse().map_err(|_| bad())?;
        let classical = lines.line("classical")?.parse().map_err(|_| bad())?;
        let note = match lines.line("note")? {
            "-" => String::new(),
            text => text.to_string(),
        };
        lines.end()?;
        Ok(CertStatus { checked, state, sha256, not_after, names, policy, hybrid, classical, note })
    }

    /// Writes the file (mode 0600, replacing the old one).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::write_file(&store.certificate_file(), self.to_text().as_bytes(), 0o600, true)
    }

    /// Reads the file; `None` when HTTPS has not been looked at (no file).
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file.
    pub fn load(store: &Store) -> Result<Option<CertStatus>, Failure> {
        let path = store.certificate_file();
        if !path.is_file() {
            return Ok(None);
        }
        CertStatus::parse(&Store::read_text(&path)?).map(Some)
    }
}

/// What `cert-check` prints for a pair that would serve (for `host`, when it is given).
///
/// # Errors
///
/// The failures of [`check`], and an IO failure (74).
pub fn check_report(bundle: &[u8], limits: &Limits, now: u64, host: Option<&str>, out: &mut dyn std::io::Write) -> Result<(), Failure> {
    let loaded = check(bundle, limits, Policy::Hybrid, now, host)?;
    let text = format!("AZ-CERT-SHA256={}\nAZ-CERT-NAMES={}\nAZ-CERT-NOT-AFTER={}\nAZ-CERT-DAYS={}\nAZ-CERT-SELF={}\n", hex(&loaded.leaf_sha256), loaded.facts.names.join(","), loaded.facts.not_after, loaded.days_left(now), if loaded.facts.self_issued { "yes" } else { "no" });
    out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

/// The file of a site that is there while the certificate in use is its own issuer: the self-signed pair of the server, or a file that was
/// made by hand. Written and taken away by [`Keeper::look`], for the parts that know the folder of a version and not the table.
fn unvouched_file(state_dir: &Path) -> PathBuf {
    state_dir.join("self-issued")
}

/// Whether the certificate of the site that `version` (the folder of one of its versions, `sites/HOST/versions/N`) belongs to is vouched for
/// by another than itself. Strict-Transport-Security is a promise for months that a visitor meets a good certificate: a CDN that takes any
/// certificate of the origin would hand it on, and a visitor who comes directly later could not get past the warning.
#[must_use]
pub fn vouched(version: &Path) -> bool {
    version.ancestors().nth(2).is_none_or(|site| !unvouched_file(&site.join("state")).exists())
}

/// The same for a connection: the certificate that this listener shows for the name of the handshake. False without TLS.
#[must_use]
pub fn vouched_over(mode: &Mode, server_name: Option<&str>) -> bool {
    match mode {
        Mode::Tls { certificates, .. } => !server_name.and_then(|name| certificates.get(name)).is_some_and(|loaded| loaded.facts.self_issued),
        _ => false,
    }
}

/// What the loop that follows the place of one site needs to look at its certificate again.
pub struct Keeper {
    pub certificates: Arc<Certificates>,
    pub policy: Policy,
    /// The host of the site: the name its certificate must carry and the entry of the table it replaces.
    pub host: String,
    /// What the last look saw of the bundle file (its date and length) and the status it wrote.
    last: Mutex<Option<(Option<(SystemTime, u64)>, CertStatus)>>,
    /// The leaf of the self-signed pair that was put into the table; `None` while a certificate serves.
    own: Mutex<Option<[u8; 32]>>,
}

impl Keeper {
    #[must_use]
    pub fn new(certificates: Arc<Certificates>, policy: Policy, host: String) -> Keeper {
        Keeper { certificates, policy, host, last: Mutex::new(None), own: Mutex::new(None) }
    }

    /// Whether the pair in use is the self-signed one of this server.
    fn serves_own(&self) -> bool {
        let own = self.own.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        own.is_some() && self.certificates.get(&self.host).map(|loaded| loaded.leaf_sha256) == *own
    }

    /// Puts the self-signed pair into the table when nothing else serves the host, and a new one when the one in use nears its end.
    /// Returns the line for the log when a pair was put there, or why there is none.
    fn stand_in(&self, store: &Store, limits: &Limits, now: u64) -> Result<Option<String>, Failure> {
        let in_use = self.certificates.get(&self.host);
        let good = in_use.as_ref().is_some_and(|loaded| !self.serves_own() || loaded.days_left(now) > selfsigned::RENEW_DAYS);
        if good {
            return Ok(None);
        }
        let loaded = selfsigned::ensure(store, &self.host, limits, self.policy, now, &mut azul_crypto::rng::OsRng)?;
        let line = format!("no certificate yet: a self-signed pair answers HTTPS for {} ({})", self.host, &hex(&loaded.leaf_sha256)[..16]);
        *self.own.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(loaded.leaf_sha256);
        self.certificates.set(&self.host, loaded);
        Ok(Some(line))
    }

    /// One look: reads the bundle of the site, takes it if it loads, names the host and differs from the one in use, and
    /// writes `state/certificate.txt`. Returns the line for the log when something changed.
    ///
    /// A bundle file that has the date and the length of the last look, while the certificate in use has not run out, is not read and
    /// proved again (the proof of the key is the costly part), and the status is written only when it differs from the one written last
    /// (the time of the look aside).
    pub fn look(&self, store: &Store, limits: &Limits, now: u64) -> (CertStatus, Option<String>) {
        let mut log = None;
        let mut note = String::new();
        let mut refused = false;
        let stamp = std::fs::metadata(store.bundle_file()).ok().and_then(|meta| meta.modified().ok().map(|time| (time, meta.len())));
        let held_before = self.certificates.get(&self.host);
        let unchanged = stamp.is_some()
            && held_before.as_ref().is_some_and(|loaded| loaded.facts.not_after > now)
            && self.last.lock().ok().and_then(|last| last.as_ref().map(|(seen, written)| (*seen, written.state))).is_some_and(|(seen, state)| seen == stamp && state == State::Serving);
        match if unchanged { Err(Failure::new(exit::OK, "file-missing", "not read again")) } else { perm::read_capped(&store.bundle_file(), bundle_cap(limits) as u64 + 1) } {
            Ok(bytes) => match check(&bytes, limits, self.policy, now, Some(&self.host)) {
                Ok(loaded) => {
                    let in_use = self.certificates.get(&self.host);
                    if in_use.as_ref().map(|in_use| in_use.leaf_sha256) != Some(loaded.leaf_sha256) {
                        log = Some(format!("certificate {} for {} ({} days left)", &hex(&loaded.leaf_sha256)[..16], loaded.facts.names.join(", "), loaded.days_left(now)));
                        self.certificates.set(&self.host, loaded);
                    }
                }
                Err(failure) => {
                    refused = true;
                    note = failure.message.clone();
                    log = Some(format!("the certificate file is not taken: {}", failure.message));
                }
            },
            Err(failure) if failure.code == "file-missing" => {}
            Err(failure) => {
                refused = true;
                note = failure.message;
            }
        }
        match self.stand_in(store, limits, now) {
            // Why a file was not taken is said before what stands in for it.
            Ok(line) => log = log.or(line),
            Err(failure) if note.is_empty() => note = failure.message,
            Err(_) => {}
        }
        let in_use = self.certificates.get(&self.host);
        let own = self.serves_own();
        let (unvouched, marked) = (in_use.as_ref().is_some_and(|loaded| loaded.facts.self_issued), unvouched_file(&store.state_dir()));
        if unvouched != marked.exists() {
            let _ = if unvouched { perm::write_file(&marked, b"", 0o600, true) } else { std::fs::remove_file(&marked).map_err(|error| Failure::io("state/self-issued", &error)) };
        }
        let (hybrid, classical) = self.certificates.handshakes(&self.host);
        let state = match (&in_use, refused) {
            (None, _) => State::None,
            (Some(_), _) if own => State::SelfSigned,
            (Some(_), true) => State::Kept,
            (Some(_), false) => State::Serving,
        };
        if matches!(state, State::None | State::SelfSigned) && note.is_empty() {
            note = format!("no certificate yet: ask for one with azproxy cert {} --acme, or put one in place with azproxy cert --site {}", self.host, self.host);
        }
        let held = in_use.as_ref().filter(|_| !own).map(|loaded| crate::acme_site::Held::of(&loaded.facts));
        if let Some(text) = crate::acme_site::note_of_site(store, limits, now, held.as_ref()) {
            // A site that is kept by ACME says how its renewal is going; a file that was not taken comes after it.
            note = if refused && !note.is_empty() { format!("{text} The file was not taken: {note}") } else { text };
        } else if let (Some(loaded), Some(held)) = (&in_use, &held) {
            let days = loaded.days_left(now);
            if state == State::Serving && days < crate::acme_site::renew_point(limits, held) / crate::acme_site::DAY {
                let unit = if days == 1 { "day" } else { "days" };
                note = if days == 0 {
                    "the certificate has run out: put a new one in place with azproxy cert".to_string()
                } else if limits.renew_days > 0 {
                    format!("{days} {unit} left, under renew-days {}: put a new certificate in place with azproxy cert", limits.renew_days)
                } else {
                    format!("{days} {unit} left, under a third of its lifetime: put a new certificate in place with azproxy cert")
                };
            }
        }
        let status = CertStatus {
            checked: now,
            state,
            sha256: in_use.as_ref().map(|loaded| loaded.leaf_sha256),
            not_after: in_use.as_ref().map_or(0, |loaded| loaded.facts.not_after),
            names: in_use.as_ref().map(|loaded| loaded.facts.names.clone()).unwrap_or_default(),
            policy: self.policy,
            hybrid,
            classical,
            note,
        };
        let same_as_written = self.last.lock().ok().and_then(|last| last.as_ref().map(|(_, written)| CertStatus { checked: status.checked, ..written.clone() })).is_some_and(|written| written == status);
        if !same_as_written {
            let _ = status.save(store);
        }
        if let Ok(mut last) = self.last.lock() {
            *last = Some((stamp, status.clone()));
        }
        (status, log)
    }
}

#[cfg(feature = "install")]
pub use remote_cert::cert_remote;

#[cfg(feature = "install")]
pub(crate) mod remote_cert {
    use std::io::Write;

    use azdrive_cli::tools::exit::Failure;
    use azul_crypto::Rng;
    use azworkspace_core::ssh::{SshTransport, Target};

    use super::{hex, Loaded};
    use crate::{
        home::{split_login, Home},
        random::hex_token,
        remote::{pick, picked_site, site_fragment, trust_host, Remote, FILE_FUNCTIONS, SCRIPT_SECONDS},
        unit::Instance,
    };

    /// The seconds the script waits for the proxy to take the certificate: its look is every `poll-seconds` (the
    /// default is in `limits.rs`).
    pub const TAKE_SECONDS: u64 = 90;

    /// The script: the bundle arrives in the text itself (the standard input of `sh -s`, never an argument), inside a
    /// here-document whose end marker is a random word that is not in the text. The server checks the pair with its own
    /// clock before it writes anything.
    ///
    /// # Errors
    ///
    /// A failure (1) when the random source does not answer, a usage failure (64) for a site that is no host name.
    pub fn cert_script(bundle: &[u8], short: &str, site: Option<&str>, instance: &Instance, rng: &mut dyn Rng) -> Result<String, Failure> {
        let text = String::from_utf8_lossy(bundle);
        let marker = loop {
            let word = format!("AZPROXY_END_{}", hex_token(rng, 8)?.to_ascii_uppercase());
            if !text.contains(&word) {
                break word;
            }
        };
        let (root, config) = (instance.root(), instance.config_flag());
        let chosen = site_fragment(site)?;
        Ok(format!(
            "set -eu\n{privilege}ROOT={root}\nBIN={binary}\nif [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n{chosen}{FILE_FUNCTIONS}TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\nchmod 0700 \"$TMP\"\ncat > \"$TMP/bundle\" <<'{marker}'\n{text}{newline}{marker}\n\
             if ! \"$BIN\" cert-check --site \"$SITE\" < \"$TMP/bundle\" > \"$TMP/check\" 2> \"$TMP/why\"; then echo \"AZ-ERROR=$(head -c 400 \"$TMP/why\" | tr '\\n' ' ')\" >&2; exit 43; fi\n\
             if $AS test -f \"$ROOT/sites/$SITE/acme.txt\"; then\n  if grep -qx 'AZ-CERT-SELF=yes' \"$TMP/check\"; then echo 'AZ-ERROR=on-acme' >&2; exit 48; fi\n  echo 'AZ-ACME=yes'\nfi\n\
             az_dir \"$ROOT/sites\" \"$ROOT/sites/$SITE\" \"$ROOT/sites/$SITE/tls\"\n\
             az_rm \"$ROOT/sites/$SITE/tls/from\" \"$ROOT/sites/$SITE/state/acme.txt\" \"$ROOT/sites/$SITE/state/acme-now\" \"$ROOT/sites/$SITE/state/acme-open\"\n\
             az_put 0600 \"$ROOT/sites/$SITE/tls/bundle.pem\" < \"$TMP/bundle\"\n\
             cat \"$TMP/check\"\n\
             LINE=''\n\
             for _ in $(seq 1 {tries}); do\n  LINE=$($AS \"$BIN\" status{config} --root \"$ROOT\" --site \"$SITE\" | sed -n 's/^certificate  *//p' | head -n 1) || true\n  case \"$LINE\" in *{short}*) break ;; esac\n  sleep 2\ndone\n\
             case \"$LINE\" in *{short}*) echo 'AZ-TAKEN=yes' ;; *) echo 'AZ-TAKEN=no' ;; esac\n\
             echo \"AZ-CERTIFICATE=$LINE\"\n\
             echo \"AZ-SITE=$SITE\"\n\
             echo 'AZ-STATE=changed'\n",
            newline = if text.ends_with('\n') { "" } else { "\n" },
            tries = TAKE_SECONDS / 2,
            privilege = instance.privilege(),
            binary = instance.binary(),
        ))
    }

    /// Puts `bundle` (already checked here as `loaded`) on the proxy `name`.
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a connection that does not work, a host key that is not the one that was
    /// confirmed (77), a proxy that is not installed, or a pair the server refuses (65, with its reason).
    #[allow(clippy::too_many_arguments)]
    pub fn cert_remote(ssh: &dyn SshTransport, home: &Home, name: &str, site: Option<&str>, bundle: &[u8], loaded: &Loaded, now: u64, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let say = |err: &mut dyn Write, line: String| {
            let _ = writeln!(err, "{line}");
        };
        say(err, format!("[1/3] checking the host key of {host}"));
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let names = loaded.facts.names.join(", ");
        say(err, format!("[2/3] sending the certificate for {names} to {name}"));
        let short = hex(&loaded.leaf_sha256)[..16].to_string();
        let instance = record.server()?;
        let script = cert_script(bundle, &short, site, &instance, rng)?;
        let poll = crate::limits::Limits::default().poll_seconds;
        let service = instance.service();
        say(
            err,
            format!(
                "[3/3] waiting for {service} to take it (it looks every poll-seconds, {poll} s by default; I wait up to {TAKE_SECONDS} s)"
            ),
        );
        let output = remote.run_ok(&script, SCRIPT_SECONDS + TAKE_SECONDS, "certificate")?;
        let taken = pick(&output, "AZ-TAKEN").is_some_and(|word| word == "yes");
        let _ = writeln!(out, "certificate for {names}: {} days left", loaded.days_left(now));
        if taken {
            let _ = writeln!(out, "{name} serves it now: {}", pick(&output, "AZ-CERTIFICATE").unwrap_or_default());
        } else {
            let _ = writeln!(out, "it is in place; {name} has not taken it yet (its look is every poll-seconds). See: azproxy status --proxy {name}");
        }
        let served = picked_site(&output, site).unwrap_or_default();
        if pick(&output, "AZ-ACME").is_some_and(|word| word == "yes") {
            let _ = writeln!(out, "{}", super::acme_goes_on(&served));
        }
        let _ = writeln!(out, "Next: open https://{served}/");
        Ok(())
    }
}

#[cfg(test)]
#[path = "certs_test.rs"]
mod tests;
