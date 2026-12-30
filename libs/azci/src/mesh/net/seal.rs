//! The secrets of a job on their way to the machine that runs it. The link is encrypted with a hybrid key exchange already; the
//! secrets are sealed once more, to a key of this one job, so that they open for this job on this machine and nowhere else, whatever comes of the link:
//!
//! ```text
//! sender -> machine   Ask::SealKey   a nonce
//! machine -> sender   Said::SealKey  the key and the signature of the machine
//! sender -> machine   the job, whose signed body names the key and the digest of the sealed bytes; the sealed bytes behind it
//! ```
//!
//! The machine makes the key for this one job and keeps it in memory only. It is used once and is gone after two minutes, so nothing on
//! any disk opens the bytes later. The signature binds the key to the machine, to the sender and to the nonce; the sealed bytes are bound to
//! both machines, to the files and to the question of the job, so they open for this job and no other.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;
use azul_crypto::{
    kem::{kem_keygen, KemPublic, KemSecret},
    rng::OsRng,
    seal,
};
use serde_json::json;

use super::{
    blobs::id_of_bytes,
    keys::{self, Identity, MAX_KEYS_BYTES, MAX_SIG_BYTES, SUITE},
    link::Link,
    talk::{Ask, Said},
    util::{hex, s, unhex},
};

const DOMAIN_SEAL: &str = "azci-mesh-seal-key-v1";
/// How long a key waits for its job.
const KEY_LIVES: Duration = Duration::from_secs(120);
/// The most keys that wait, and the most of one sender.
const MAX_KEYS: usize = 64;
const MAX_KEYS_PER_MEMBER: usize = 16;
/// The most bytes of the secrets of one job, packed: they travel behind the envelope of the job.
pub const MAX_SEALED: usize = 256 << 10;

/// What the signature of the machine covers. Both machines write this text for themselves, and they can have two builds: the map of the one with the window
/// keeps the order of the writing, so the names are sorted here.
fn statement(machine: &str, sender: &str, nonce: &str, public: &KemPublic) -> Vec<u8> {
    let mut said = json!({"v": 1, "machine": machine, "sender": sender, "nonce": nonce, "suite": public.suite.0, "key": hex(&public.bytes)});
    said.sort_all_objects();
    said.to_string().into_bytes()
}

/// What the sealed bytes are bound to.
fn context(machine: &str, sender: &str, key: &str, tree: &str, spec: &str) -> Result<Vec<u8>, String> {
    Ok(json!(["azci-mesh-secrets-v1", machine, sender, key, tree, id_of_bytes(spec.as_bytes())?]).to_string().into_bytes())
}

fn name_of(public: &KemPublic) -> String {
    hex(&public.key_id().0)
}

/// The keys a machine made and has not used yet.
#[derive(Default)]
pub struct Keys(HashMap<String, (Instant, String, KemSecret)>);

impl Keys {
    /// A key for one job of `sender`, signed.
    pub fn offer(&mut self, identity: &Identity, sender: &str, nonce: &str) -> Result<Said, String> {
        self.0.retain(|_, (made, ..)| made.elapsed() < KEY_LIVES);
        if self.0.len() >= MAX_KEYS || self.0.values().filter(|(_, of, _)| of == sender).count() >= MAX_KEYS_PER_MEMBER {
            return Err("too many jobs with secrets wait: try again in two minutes".to_string());
        }
        unhex(nonce, 32)?;
        let (public, secret) = kem_keygen(SUITE, &mut OsRng).map_err(s)?;
        let signature = keys::sign(identity, DOMAIN_SEAL, &statement(&identity.id_text(), sender, nonce, &public))?;
        self.0.insert(name_of(&public), (Instant::now(), sender.to_string(), secret));
        Ok(Said::SealKey { key: hex(&public.bytes), sig: hex(&signature) })
    }

    /// Opens the secrets of a job. The key is gone afterwards, whatever came of it.
    pub fn open(&mut self, machine: &str, sender: &str, sealed: &Sealed, bytes: &[u8], tree: &str, spec: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        let (made, of, secret) = self.0.remove(&sealed.key).ok_or("the key for the secrets of the job is not here (it lives for two minutes and is used once)")?;
        if of != sender || made.elapsed() >= KEY_LIVES {
            return Err("the key for the secrets of the job is not this sender's, or too old".to_string());
        }
        if id_of_bytes(bytes)? != sealed.digest {
            return Err("the sealed secrets are not the ones the job was signed with".to_string());
        }
        seal::open(&keys::policy(), &secret, &context(machine, sender, &sealed.key, tree, spec)?, bytes).map_err(|e| format!("the secrets of the job do not open: {e}"))
    }
}

/// What the signed body of a job says of its secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    /// The id of the key.
    pub key: String,
    /// The digest of the sealed bytes.
    pub digest: String,
}

/// Asks the machine at the other end of `link` for a key and checks that it is the machine's: `machine` are its public keys, `me` is the id of this one.
pub async fn ask_key(link: &Link, me: &str, machine: &azul_crypto::sig::VerifyKeys) -> Result<KemPublic, String> {
    let nonce = hex(&super::pair::nonce()?);
    let (answer, _) = link.ask(&Ask::SealKey { n: nonce.clone() }, &[], 0, Duration::from_secs(20)).await?;
    match &answer {
        Said::SealKey { key, sig } => check_key(key, sig, me, &link.peer().to_string(), &nonce, machine),
        other => Err(format!("no key for the secrets: {}", other.instead_of("a key for the secrets"))),
    }
}

/// The key of an answer, when the machine signed it for this sender and this nonce.
pub fn check_key(key: &str, sig: &str, me: &str, machine: &str, nonce: &str, verify: &azul_crypto::sig::VerifyKeys) -> Result<KemPublic, String> {
    let public = KemPublic { suite: SUITE, bytes: unhex(key, MAX_KEYS_BYTES)? };
    keys::verify(verify, DOMAIN_SEAL, &statement(machine, me, nonce, &public), &unhex(sig, MAX_SIG_BYTES)?)?;
    public.validate().map_err(s)?;
    Ok(public)
}

/// Seals the packed secrets of a job to `public`.
pub fn seal_for(public: &KemPublic, me: &str, machine: &str, tree: &str, spec: &str, pack: &[u8]) -> Result<(Sealed, Vec<u8>), String> {
    if pack.len() > MAX_SEALED {
        return Err(format!("the secrets of the job are {} bytes; the most to another machine is {MAX_SEALED}", pack.len()));
    }
    let key = name_of(public);
    let bytes = seal::seal_to(&keys::policy(), public, &context(machine, me, &key, tree, spec)?, pack, &mut OsRng).map_err(s)?;
    Ok((Sealed { digest: id_of_bytes(&bytes)?, key }, bytes))
}

#[cfg(test)]
#[path = "seal_test.rs"]
mod tests;
