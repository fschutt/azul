//! The device key of a machine, and what is signed with it.
//!
//! One file, `node.key` (mode 0600, made on the first use of a mesh command, never at program start):
//!
//! ```text
//! azci-node-key 1
//! suite=3
//! iroh=<64 hex>        the secret of the id on the network (the id is its public key)
//! sign=<hex>           the seeds of the signing key of azlin-crypto's suite 3
//! ```
//!
//! The id on the network (iroh) proves WHO is at the other end of a connection. The signing key of azlin-crypto signs
//! what a machine asks for or hands out (a job, a list of devices); suite 3 is the hardest suite for signatures
//! (a classical and a post-quantum signature, both must verify). No primitive of any crate is named here: the
//! signatures go through `azul_crypto::sig`, the randomness through its `OsRng`.
//!
//! The owner of a mesh has a second key, `owner.key`, that only the founder holds: it signs the list of members and nothing
//! else. It is a file of its own so that it can move to another machine one day without moving the identity of the first.

use crate::fsio::write_private;
use azul_crypto::{
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    SuiteId,
};
use iroh::{EndpointId, SecretKey};

use crate::cache_trust::{parse_key_file, NODE_KEY_HEADER};
use crate::clock::now_s;
use crate::fsio::read_capped;

use super::util::{check_private, hex, s, unhex, unhex32, Home};

/// The domain of the signature of a job. A signature of one domain never verifies in another.
pub const DOMAIN_JOB: &str = "azci-mesh-job-v1";
/// The domain of the signature of a message that follows or stops a job that was sent.
pub const DOMAIN_CONTROL: &str = "azci-mesh-control-v1";
/// The domain of the signature of the list of members.
pub const DOMAIN_LIST: &str = "azci-mesh-member-list-v1";
/// The domain of the signature of a request to join.
pub const DOMAIN_JOIN: &str = "azci-mesh-join-v1";
/// The domain of the signature of a release of azci (the file for the machines of the mesh).
pub const DOMAIN_RELEASE: &str = "azci-mesh-release-v1";
/// The domain of the signature of the message of a machine that leaves its network.
pub const DOMAIN_LEAVE: &str = "azci-mesh-leave-v1";
/// The suite the mesh signs with.
pub const SUITE: SuiteId = SUITE_STRONG_1024;
/// The largest bundle of public keys read from a peer or a file, in bytes.
pub const MAX_KEYS_BYTES: usize = 16 << 10;
/// The first line of an `owner.key` file.
const OWNER_KEY_HEADER: &str = "azci-owner-key 1";
/// The largest signature set read from a peer, in bytes.
pub const MAX_SIG_BYTES: usize = 32 << 10;

/// A device: the secret of its id on the network and its signing key.
pub struct Identity {
    pub secret: SecretKey,
    pub signing: SigningKeys,
    pub verify: VerifyKeys,
}

impl Identity {
    pub fn id(&self) -> EndpointId {
        self.secret.public()
    }

    pub fn id_hex(&self) -> String {
        self.id().to_string()
    }

    /// A new device, from the operating system's randomness.
    pub fn generate() -> Result<Identity, String> {
        let mut rng = OsRng;
        let mut seed = [0u8; 32];
        azul_crypto::Rng::fill(&mut rng, &mut seed).map_err(|_| "the system gave no randomness".to_string())?;
        let secret = SecretKey::from_bytes(&seed);
        let (verify, signing) = sig::sig_keygen(SUITE, &mut rng).map_err(s)?;
        Ok(Identity { secret, signing, verify })
    }

    pub fn to_text(&self) -> String {
        format!(
            "{NODE_KEY_HEADER}\nsuite={}\niroh={}\nsign={}\n",
            self.signing.suite().0,
            hex(&self.secret.to_bytes()),
            hex(&self.signing.to_bytes())
        )
    }

    pub fn parse(text: &str) -> Result<Identity, String> {
        let signing = parse_key_file(text, NODE_KEY_HEADER, "the key file")?;
        let iroh = text.lines().find_map(|line| line.strip_prefix("iroh=")).ok_or("the key file has no iroh key")?;
        let seed = unhex32(iroh.trim())?;
        let verify = signing.verify_keys();
        Ok(Identity { secret: SecretKey::from_bytes(&seed), signing, verify })
    }
}

/// The key of this machine: read, or made and kept on the first use.
pub fn load_or_create(home: &Home) -> Result<Identity, String> {
    let path = home.key_file();
    home.ensure()?;
    if path.is_file() {
        check_private(&path)?;
        let bytes = read_capped(&path, MAX_KEYS_BYTES)?;
        let text = String::from_utf8(bytes).map_err(|_| format!("{} is not text", path.display()))?;
        return Identity::parse(&text).map_err(|why| format!("{}: {why}", path.display()));
    }
    let identity = Identity::generate()?;
    write_private(&path, identity.to_text().as_bytes())?;
    Ok(identity)
}

/// The policy of the mesh: the strongest suites only, the time of this machine.
pub fn policy() -> Policy {
    Policy::strongest().at(now_s())
}

/// Signs `message` in `domain`. The binary signature set.
pub fn sign(identity: &Identity, domain: &str, message: &[u8]) -> Result<Vec<u8>, String> {
    sign_with(&identity.signing, domain, message)
}

/// Signs `message` in `domain` with `signing`.
pub fn sign_with(signing: &SigningKeys, domain: &str, message: &[u8]) -> Result<Vec<u8>, String> {
    let mut rng = OsRng;
    let set = sig::sign(&policy(), signing, domain, message, &mut rng).map_err(s)?;
    Ok(set.to_bytes())
}

/// The key of the owner of a mesh: it signs the list of members.
pub struct Owner {
    pub signing: SigningKeys,
    pub verify: VerifyKeys,
}

impl Owner {
    pub fn generate() -> Result<Owner, String> {
        let mut rng = OsRng;
        let (verify, signing) = sig::sig_keygen(SUITE, &mut rng).map_err(s)?;
        Ok(Owner { signing, verify })
    }

    pub fn to_text(&self) -> String {
        format!("{OWNER_KEY_HEADER}\nsuite={}\nsign={}\n", self.signing.suite().0, hex(&self.signing.to_bytes()))
    }

    pub fn parse(text: &str) -> Result<Owner, String> {
        let signing = parse_key_file(text, OWNER_KEY_HEADER, "the owner key file")?;
        let verify = signing.verify_keys();
        Ok(Owner { signing, verify })
    }

    /// Signs `message` in `domain`.
    pub fn sign(&self, domain: &str, message: &[u8]) -> Result<Vec<u8>, String> {
        sign_with(&self.signing, domain, message)
    }
}

/// The owner key of this machine; `None` on a machine that is not the founder.
pub fn load_owner(home: &Home) -> Result<Option<Owner>, String> {
    let path = home.owner_key_file();
    if !path.is_file() {
        return Ok(None);
    }
    check_private(&path)?;
    let bytes = read_capped(&path, MAX_KEYS_BYTES)?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} is not text", path.display()))?;
    Owner::parse(&text).map(Some).map_err(|why| format!("{}: {why}", path.display()))
}

/// Makes the owner key of a new mesh and keeps it (mode 0600).
pub fn create_owner(home: &Home) -> Result<Owner, String> {
    home.ensure()?;
    let owner = Owner::generate()?;
    write_private(&home.owner_key_file(), owner.to_text().as_bytes())?;
    Ok(owner)
}

/// Whether `signature` is a good signature of `message` in `domain` by the owner of `keys`.
pub fn verify(keys: &VerifyKeys, domain: &str, message: &[u8], signature: &[u8]) -> Result<(), String> {
    let policy = policy();
    let set = SigSet::from_bytes(signature, &policy.limits).map_err(|e| format!("the signature is malformed: {e}"))?;
    if set.suite != keys.suite {
        return Err(format!("the signature is of suite {}, the key of suite {}", set.suite.0, keys.suite.0));
    }
    match sig::verify(&policy, keys, domain, message, &set) {
        sig::Verdict::Verified(_) => Ok(()),
        sig::Verdict::Unverified(failure) => Err(format!("the signature does not verify ({:?})", failure.reason)),
    }
}

/// The public keys of a device from the text of a list (the suite number and the hex of the bundle).
pub fn verify_keys_of(suite: u16, keys_hex: &str) -> Result<VerifyKeys, String> {
    let bytes = unhex(keys_hex, MAX_KEYS_BYTES)?;
    VerifyKeys::from_bytes(SuiteId(suite), &bytes).map_err(s)
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
