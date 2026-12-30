//! The credential with what belongs to it, in the memory and as the bytes of the [`Keep`].
//!
//! The bytes: `azs1`, the time at which it came (8 bytes), whether a question is on its way (1 byte
//! and 8 bytes), and the answer of the server as it was sent, without the words for the program. The
//! numbers are big endian. Only this device reads it, so it is no format between two machines.
//!
//! [`Keep`]: crate::Keep

use std::{fmt, sync::Arc};

use azlin_creds::{Credential, CredentialClaims, FamilyToken, Holder, RefreshAnswerWire};
use azlin_keys::Span;
use azlin_regbase::{DayStart, LeaderTime, Place, SmallText};
use zeroize::Zeroizing;

use crate::{
    answer::NotTaken,
    keep::KeepFault,
    session::LocalTime,
    who::{Me, Proves, Who},
};

const MARK: &[u8; 4] = b"azs1";
const HEAD: usize = 4 + 8 + 1 + 8;

/// A credential that this device may show.
pub(crate) struct Grant {
    pub(crate) credential: Arc<[u8]>,
    /// By the clock of the servers. Of two credentials the later one counts.
    pub(crate) issued: LeaderTime,
    /// How long it is good.
    pub(crate) life: Span,
    /// When it came here, by the clock of this device.
    pub(crate) came: LocalTime,
    /// The last entry of the team log that the servers had when they gave it out.
    pub(crate) place: Place,
    pub(crate) next: Next,
}

/// What the next question is asked with.
pub(crate) enum Next {
    Key,
    Token {
        token: FamilyToken,
        /// The day on which the token ends when it is not used.
        ends: Option<DayStart>,
    },
}

/// Whether a question with the token may be on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    No,
    At(LocalTime),
}

#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) grant: Grant,
    pub(crate) asked: Asked,
}

/// Prints times and lengths, never the credential or the token.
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

/// A second copy of a token. Each copy is wiped when it is dropped.
pub(crate) fn copy_of(token: &FamilyToken) -> FamilyToken {
    FamilyToken::new(token.family(), token.secret().duplicate())
}

impl Grant {
    /// The credential of an answer that came at `came`, when it is one for `me`, and what the server wants
    /// the person to hear.
    ///
    /// Its signature is not checked. A false credential opens nothing, and this device has no part in
    /// deciding that: each server checks it.
    pub(crate) fn of(
        answer: RefreshAnswerWire,
        came: LocalTime,
        me: &Me,
    ) -> Result<(Grant, Vec<SmallText>), NotTaken> {
        let bytes = answer.credential.ok_or(NotTaken::Unreadable)?;
        let read = Credential::decode(&bytes).map_err(|_| NotTaken::Unreadable)?;
        let claims = read.claims();
        if !is_for(me, claims) {
            return Err(NotTaken::ForSomebodyElse);
        }
        let life = claims
            .expires_at
            .elapsed_since(claims.issued_at)
            .filter(|life| *life > Span::ZERO)
            .ok_or(NotTaken::Unreadable)?;
        let next = match me.who.proves() {
            // It never shows a token, so it keeps none that somebody could steal.
            Proves::WithKey => Next::Key,
            Proves::WithToken => Next::Token {
                token: answer.token.ok_or(NotTaken::NoToken)?,
                ends: answer.family_expires_at,
            },
        };
        let grant = Grant {
            issued: claims.issued_at,
            life,
            came,
            place: claims.place,
            next,
            credential: bytes.into(),
        };
        Ok((grant, answer.notices))
    }

    /// The bytes for the place. The secret of the token goes only through buffers that are wiped.
    pub(crate) fn to_bytes(&self, asked: Asked) -> Result<Zeroizing<Vec<u8>>, KeepFault> {
        let (token, ends) = match &self.next {
            Next::Key => (None, None),
            Next::Token { token, ends } => (Some(copy_of(token)), *ends),
        };
        let answer = RefreshAnswerWire::granted(self.credential.to_vec(), token, ends, Vec::new());
        let answer = answer.encode().map_err(|_| KeepFault::NotWritten)?;
        let (is_asked, at) = match asked {
            Asked::No => (0, 0),
            Asked::At(at) => (1, at.as_secs()),
        };
        // It has its whole length from the start: a buffer that grows leaves copies behind.
        let mut out = Zeroizing::new(Vec::with_capacity(HEAD.saturating_add(answer.len())));
        out.extend_from_slice(MARK);
        out.extend_from_slice(&self.came.as_secs().to_be_bytes());
        out.push(is_asked);
        out.extend_from_slice(&at.to_be_bytes());
        out.extend_from_slice(&answer);
        Ok(out)
    }
}

impl Record {
    pub(crate) fn read(bytes: &[u8], me: &Me) -> Result<Record, KeepFault> {
        let rest = bytes.strip_prefix(MARK).ok_or(KeepFault::Damaged)?;
        let (came, rest) = rest.split_first_chunk().ok_or(KeepFault::Damaged)?;
        let (is_asked, rest) = rest.split_first().ok_or(KeepFault::Damaged)?;
        let (at, answer) = rest.split_first_chunk().ok_or(KeepFault::Damaged)?;
        let asked = match (is_asked, u64::from_be_bytes(*at)) {
            (0, 0) => Asked::No,
            (1, at) => Asked::At(LocalTime::from_secs(at)),
            _ => return Err(KeepFault::Damaged),
        };
        let answer = RefreshAnswerWire::decode(answer).map_err(|_| KeepFault::Damaged)?;
        let came = LocalTime::from_secs(u64::from_be_bytes(*came));
        let (grant, _) = Grant::of(answer, came, me).map_err(|_| KeepFault::Damaged)?;
        Ok(Record { grant, asked })
    }
}

/// Whether the claims are the ones of this account, of the one who asks, and of his key.
fn is_for(me: &Me, claims: &CredentialClaims) -> bool {
    claims.account == me.account
        && match me.who {
            Who::Device { device, key } => {
                claims.device == Some(device) && claims.holder == Holder::Key(key)
            }
            Who::App { member, key } | Who::Recovering { member, key, .. } => {
                claims.device.is_none()
                    && claims.member == member
                    && claims.holder == Holder::Key(key)
            }
            // It has no key, so it cannot say whether the credential names the right one.
            Who::WithoutKey { device } => claims.device == Some(device),
        }
}

#[cfg(test)]
#[path = "record_test.rs"]
mod tests;
