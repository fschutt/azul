//! The first word to a program on a new machine: whose orders it takes from now on.
//!
//! The person signed in with what the provider of the server gave, and the app copied the program there. The program takes the public key of the
//! owner once. After that only an order that this owner signed can name another one ([`crate::frame::Order::NewOwner`]). Whoever has lost the key
//! removes the folder of the program as root, at the console of the provider.

use std::io::Read;

use azul_crypto::{
    ids::SuiteId,
    policy::Policy,
    sig::VerifyKeys,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    sealed::{length, part},
    Digest, Ended, HexBytes, NotRead, ServerId,
};

const MAGIC: &[u8; 8] = b"AZCLAIM1";
const CLAIM_MOST: usize = 64 << 10;

/// The public key of the owner: the number of the kind of key in `azlin-crypto`, for example 3 for Ed25519 together with ML-DSA-87, and its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerKey {
    pub suite: u16,
    pub key: HexBytes,
}

/// Why these bytes are no key of an owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoKey {
    /// A kind of key that is too weak today, or that this program does not know.
    Kind,
    /// Another length than a key of this kind has.
    Length,
}

impl OwnerKey {
    #[must_use]
    pub fn of(keys: &VerifyKeys) -> OwnerKey {
        OwnerKey { suite: keys.suite.0, key: HexBytes(keys.to_bytes()) }
    }

    /// # Errors
    ///
    /// [`NoKey`].
    pub fn read(&self) -> Result<VerifyKeys, NoKey> {
        let suite = SuiteId(self.suite);
        if !Policy::strongest().accept.contains(&suite) {
            return Err(NoKey::Kind);
        }
        VerifyKeys::from_bytes(suite, &self.key.0).map_err(|_| NoKey::Length)
    }
}

/// What the app says to a program that it has just copied to a machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// The digest of the file that the app sent. The program compares it with its own file, so a copy that broke off does not become the program.
    pub program: Digest,
    pub owner: OwnerKey,
}

impl Claim {
    /// The bytes for the standard input of the program. `None` when it is longer than a claim may be.
    #[must_use]
    pub fn to_bytes(&self) -> Option<Zeroizing<Vec<u8>>> {
        let json = serde_json::to_vec(self).ok().filter(|json| json.len() <= CLAIM_MOST)?;
        let mut bytes = Zeroizing::new(MAGIC.to_vec());
        bytes.extend_from_slice(&u32::try_from(json.len()).ok()?.to_be_bytes());
        bytes.extend_from_slice(&json);
        Some(bytes)
    }

    /// # Errors
    ///
    /// [`NotRead`].
    pub fn read(from: &mut dyn Read) -> Result<Claim, NotRead> {
        if part(from, MAGIC.len())?.as_slice() != MAGIC {
            return Err(NotRead::NoOrder);
        }
        let length = length(from, CLAIM_MOST)?;
        serde_json::from_slice(&part(from, length)?).map_err(|_| NotRead::NoOrder)
    }
}

/// The machine has this owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Claimed {
    New { server: ServerId },
    /// It had the same owner before. The claim can be sent again after a connection that broke. `program` is the file that runs there now, which can be
    /// an older one: a claim replaces no program, an order does.
    Already { server: ServerId, program: Digest },
}

impl Claimed {
    #[must_use]
    pub fn server(&self) -> ServerId {
        match self {
            Claimed::New { server } | Claimed::Already { server, .. } => *server,
        }
    }
}

/// Why a claim changed nothing. The reasons that orders have too are in [`crate::Refusal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClaimNo {
    /// Somebody else owns this machine.
    OtherOwner,
    /// The program is another file than the app sent.
    OtherProgram { found: Digest },
    /// The program cannot read its own file.
    OwnFile,
    Key(NoKey),
    /// The program could not be put into its place, or its record could not be written.
    NotPlaced,
    /// The system gives no random bytes.
    NoRandom,
}

/// The answer to a claim.
pub type ClaimEnded = Ended<Claimed, ClaimNo>;

#[cfg(test)]
#[path = "claim_test.rs"]
mod claim_test;
