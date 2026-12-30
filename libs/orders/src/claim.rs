//! The first word to a program on a new machine: whose orders it takes from now on.
//!
//! The person signed in with what the provider of the server gave, and the app copied the program there. The program takes the public key of this
//! computer once, as the first owner in its list ([`crate::Keys::first`]). After that only an order of an owner changes the list
//! ([`crate::frame::Order::SetKeys`]). When the keys of all owners are lost, somebody removes the folder of the program as root, at the console of the
//! provider.

use std::io::Read;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    sealed::{length, part},
    Digest, Ended, NoKey, NotRead, PublicKey, ServerId, Shown,
};

const MAGIC: &[u8; 8] = b"AZCLAIM1";
const CLAIM_MOST: usize = 64 << 10;

/// What the app says to a program that it has just copied to a machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// The digest of the file that the app sent. The program compares it with its own file, so a copy that broke off does not become the program.
    pub program: Digest,
    /// The computer that sends this, for example `Anna, laptop`.
    pub name: Shown,
    pub key: PublicKey,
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

/// The machine takes orders of the computer that sent the claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Claimed {
    /// It belonged to nobody. The computer is its owner now.
    New { server: ServerId },
    /// The key was in its list before, as an owner or an admin, and nothing was changed. So the claim can be sent again after a connection that broke,
    /// and a computer that forgot the machine finds it. `program` is the file that runs there now, which can be an older one: a claim replaces no
    /// program, an order does.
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
    /// Others own this machine, and this key is not in their list.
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
