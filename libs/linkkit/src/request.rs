//! The file request of a link: where a visitor puts files, and the key to which he seals them.
//!
//! Example: Anna sends Ben a link to an offer and lets him send the signed offer back. The storage tells Ben's program the
//! number of Anna's file request. If it told the key too, it could name one of its own and read what Ben sends. So Anna
//! has sealed the key with the one behind the `#`, which the storage never sees.
//!
//! It is the key of the address alone, without the password and without a key of named people: whoever asks to be let in
//! has nothing else yet. Nothing secret is in here. The seal says only that it comes from somebody who knew the whole
//! address.

use azlin_keys::Entropy;
use azlin_regbase::{RequestId, SealPublic};
use azlin_wire::{
    values::{SealedRequestKey, Setting},
    verbs::LinkRequest,
};
use azul_crypto::kdf::Context;

use crate::sealed::{open, seal, NotSealed};

const KEY: Context = Context("azlin-linkkit key of the file request v1");

/// A file request, and the key to which files for it are sealed (`azlin_requests::sealed::seal`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendTo {
    /// The number of the request.
    pub request: RequestId,
    /// Its public key.
    pub key: SealPublic,
}

/// Whether a visitor can send files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendBack {
    /// The link takes none.
    No,
    /// To this request.
    To(Box<SendTo>),
    /// The link names a request, and its key does not come from whoever made the link. No file is sent, and the storage
    /// is not asked for another key.
    Broken,
}

impl SendTo {
    /// The request for a new link, sealed with the key of its address.
    pub(crate) fn seal(
        &self,
        address: &[u8; 32],
        entropy: &mut dyn Entropy,
    ) -> Result<LinkRequest, NotSealed> {
        let id = self.request;
        let sealed = seal(&KEY, address, id.as_bytes(), &self.key.to_bytes(), entropy)?;
        let key = SealedRequestKey::new(sealed).ok_or(NotSealed)?;
        Ok(LinkRequest { id, key })
    }
}

impl SendBack {
    /// What the storage says about the request of a link, opened with the key of its address.
    #[must_use]
    pub fn open(address: &[u8; 32], told: &Setting<LinkRequest>) -> SendBack {
        let told = match told {
            Setting::Unset => return SendBack::No,
            Setting::Is(told) => told,
        };
        open(&KEY, address, told.id.as_bytes(), told.key.as_bytes())
            .and_then(|key| SealPublic::from_bytes(&key).ok())
            .map_or(SendBack::Broken, |key| {
                SendBack::To(Box::new(SendTo {
                    request: told.id,
                    key,
                }))
            })
    }
}

#[cfg(test)]
#[path = "request_test.rs"]
mod request_test;
