//! The credential with what belongs to it, in the memory and as the bytes of the [`Keep`].
//!
//! The bytes: `azs2`, the time at which it came (8 bytes, big endian), and the answer of the server without the
//! list of the devices ([`RefreshAnswerWire`]). Only this device reads it, so it is no format between two
//! machines.
//!
//! [`Keep`]: crate::Keep

use std::{fmt, sync::Arc};

use azlin_creds::{AccountNotice, Credential, CredentialClaims, Holder, RefreshAnswerWire};
use azlin_keys::Span;
use azlin_regbase::{Beside, CredentialNonce, LeaderTime, Place};

use crate::{
    answer::NotTaken,
    issuers::Issuers,
    keep::KeepFault,
    session::LocalTime,
    who::{Me, Who},
};

const MARK: &[u8; 4] = b"azs2";

/// A credential that this device may show.
#[derive(Clone)]
pub(crate) struct Grant {
    pub(crate) credential: Arc<[u8]>,
    /// What the servers said about the account with it.
    pub(crate) notice: Option<AccountNotice>,
    /// By the clock of the servers.
    pub(crate) issued: LeaderTime,
    /// How long it is good.
    pub(crate) life: Span,
    /// When it came here, by the clock of this device.
    pub(crate) came: LocalTime,
    /// The last entry of the team log that the servers had when they gave it out.
    pub(crate) place: Place,
    /// Its number. The next question names it.
    pub(crate) nonce: CredentialNonce,
}

/// The bytes in the place are no record of this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Damaged;

/// Prints times and lengths, never the credential.
impl fmt::Debug for Grant {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Grant")
            .field("issued", &self.issued)
            .field("life", &self.life)
            .field("came", &self.came)
            .field("credential_len", &self.credential.len())
            .finish_non_exhaustive()
    }
}

impl Grant {
    /// The credential that a server has sent just now, when it is one for `me` and the storage has given it
    /// out.
    pub(crate) fn sent(
        bytes: Vec<u8>,
        notice: Option<AccountNotice>,
        now: LocalTime,
        me: &Me,
        issuers: &dyn Issuers,
    ) -> Result<Grant, NotTaken> {
        let read = Credential::decode(&bytes).map_err(|_| NotTaken::Unreadable)?;
        let grant = Grant::of(&read, bytes, notice, now, me)?;
        issuers.gave_out(&read)?;
        Ok(grant)
    }

    /// The credential `read` out of `bytes`, which came at `came`, when it is one for `me`.
    fn of(
        read: &Credential,
        bytes: Vec<u8>,
        notice: Option<AccountNotice>,
        came: LocalTime,
        me: &Me,
    ) -> Result<Grant, NotTaken> {
        let claims = read.claims();
        if !is_for(me, claims) {
            return Err(NotTaken::ForSomebodyElse);
        }
        let life = claims
            .expires_at
            .elapsed_since(claims.issued_at)
            .filter(|life| *life > Span::ZERO)
            .ok_or(NotTaken::Unreadable)?;
        Ok(Grant {
            issued: claims.issued_at,
            life,
            came,
            place: claims.place,
            nonce: claims.nonce,
            credential: bytes.into(),
            notice,
        })
    }

    /// Whether this credential may take the place of `mine`.
    ///
    /// A server that somebody has taken over can keep a good credential back and give it out much later. So
    /// neither the list of the team nor the time of the servers goes backwards. The same second is no step
    /// back: the clock of the servers may stand still for a while. After a restore it may even be earlier,
    /// and there the number of the restore says which one is the later one.
    pub(crate) fn follows(&self, mine: &Grant) -> Result<(), NotTaken> {
        match self.place.beside(&mine.place) {
            Beside::OtherHash => Err(NotTaken::OtherHistory),
            Beside::Before | Beside::EarlierRestore => Err(NotTaken::OlderList),
            Beside::LaterRestore => Ok(()),
            Beside::Same | Beside::After if self.issued < mine.issued => Err(NotTaken::Older),
            Beside::Same | Beside::After => Ok(()),
        }
    }

    /// Whether the key that has signed this credential still counts. After a theft of the key it does not, and
    /// what the thief has signed with it says nothing about the present.
    pub(crate) fn still_counts(&self, issuers: &dyn Issuers) -> bool {
        Credential::decode(&self.credential).is_ok_and(|read| issuers.gave_out(&read).is_ok())
    }

    /// The bytes for the place.
    pub(crate) fn to_record(&self) -> Result<Vec<u8>, KeepFault> {
        let answer = RefreshAnswerWire::granted(self.credential.to_vec(), self.notice, Vec::new());
        let answer = answer.encode().map_err(|_| KeepFault::NotWritten)?;
        let came = self.came.as_secs().to_be_bytes();
        Ok([MARK.as_slice(), &came, &answer].concat())
    }

    pub(crate) fn from_record(bytes: &[u8], me: &Me) -> Result<Grant, Damaged> {
        let rest = bytes.strip_prefix(MARK).ok_or(Damaged)?;
        let (came, answer) = rest.split_first_chunk().ok_or(Damaged)?;
        let came = LocalTime::from_secs(u64::from_be_bytes(*came));
        let Ok(RefreshAnswerWire::Granted {
            credential, notice, ..
        }) = RefreshAnswerWire::decode(answer)
        else {
            return Err(Damaged);
        };
        // Its signature was checked before it was written down.
        let read = Credential::decode(&credential).map_err(|_| Damaged)?;
        Grant::of(&read, credential, notice, came, me).map_err(|_| Damaged)
    }
}

/// Whether the claims are the ones of this account, of the one who asks, and of his key.
fn is_for(me: &Me, claims: &CredentialClaims) -> bool {
    let (is_his, key) = match me.who {
        Who::Device { device, key } => (claims.device == Some(device), key),
        Who::App { member, key } | Who::Recovering { member, key, .. } => {
            (claims.device.is_none() && claims.member == member, key)
        }
    };
    claims.account == me.account && is_his && claims.holder == Holder::Key(key)
}

#[cfg(test)]
#[path = "record_test.rs"]
mod tests;
