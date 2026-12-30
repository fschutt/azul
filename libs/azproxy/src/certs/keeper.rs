//! The certificates of the sites of the running server: which one a connection gets, and the look at the files of a site that puts a new one
//! into the table.

use std::{
    os::unix::fs::MetadataExt,
    sync::{Arc, Mutex},
    time::SystemTime,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::hex;

use super::{bundle_cap, check, unvouched_file, CertStatus, State};
use crate::{
    limits::Limits,
    selfsigned,
    server::Mode,
    store::Store,
    tls::{Certificates, Policy},
};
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
    /// What the last look saw of the bundle file (its date, its length and its number: a file that is put in place has another one, also within the same tick of the clock) and the status it wrote.
    last: Mutex<Option<(Option<(SystemTime, u64, u64)>, CertStatus)>>,
    /// The folders in which the certificate of the host is looked for, the first one that has a file counts. Empty: the folder of the site alone.
    places: Vec<Store>,
    /// The leaf of the self-signed pair that was put into the table; `None` while a certificate serves.
    own: Mutex<Option<[u8; 32]>>,
}

impl Keeper {
    #[must_use]
    pub fn new(certificates: Arc<Certificates>, policy: Policy, host: String) -> Keeper {
        Keeper { certificates, policy, host, last: Mutex::new(None), places: Vec::new(), own: Mutex::new(None) }
    }

    /// For a site with a copy in another folder: until the new one has a certificate, the one of before is shown ([`crate::store::served`]).
    #[must_use]
    pub fn from_places(self, places: Vec<Store>) -> Keeper {
        Keeper { places, ..self }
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
    /// A bundle file that is the one of the last look, while the certificate in use has not run out, is not read and
    /// proved again (the proof of the key is the costly part), and the status is written only when it differs from the one written last
    /// (the time of the look aside).
    pub fn look(&self, store: &Store, limits: &Limits, now: u64) -> (CertStatus, Option<String>) {
        let source = self.places.iter().map(Store::bundle_file).find(|file| file.is_file()).unwrap_or_else(|| store.bundle_file());
        let mut log = None;
        let mut note = String::new();
        let mut refused = false;
        let stamp = std::fs::metadata(&source).ok().and_then(|meta| meta.modified().ok().map(|time| (time, meta.len(), meta.ino())));
        let held_before = self.certificates.get(&self.host);
        let unchanged = stamp.is_some()
            && held_before.as_ref().is_some_and(|loaded| loaded.facts.not_after > now)
            && self.last.lock().ok().and_then(|last| last.as_ref().map(|(seen, written)| (*seen, written.state))).is_some_and(|(seen, state)| seen == stamp && state == State::Serving);
        match if unchanged { Err(Failure::new(exit::OK, "file-missing", "not read again")) } else { perm::read_capped(&source, bundle_cap(limits) as u64 + 1) } {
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
