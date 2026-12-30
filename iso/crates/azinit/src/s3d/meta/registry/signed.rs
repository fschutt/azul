//! What the operator has signed: the orders about an account and the word that a key has ended.
//!
//! The text of an order comes from the control database, where many programs may write. Every server of the group reads it
//! again when the order applies, and checks the signature with the map keys that the registry holds then. So whoever can
//! write into that database, and even one server of the group that is in the hands of somebody else, brings no order into
//! the registry that the operator did not sign.
//!
//! Example: somebody adds a row to the control database that locks Anna's account. The leader leaves it out, because no map
//! key signed it. Is the leader himself the thief, the other servers of the group refuse the order, and Anna goes on
//! writing.

use azlin_keycert::{Role, SignerRevocation};
use azlin_oprows::{AccountOrder, Does};
use azlin_proto::placement::sign::{MapTrust, RestoreSigRefusal};
use azlin_regbase::{LeaderTime, SignedBytes};
use azlin_registry::account::{
    KeyRevocationFacts, KeyRevocationVerifier, OperatorAction, OperatorError, OperatorFacts,
    OperatorVerifier, RevokedKind,
};
use azlin_registry::share_rows::LinkBlock;
use azlin_registry::AccountDoor;

/// The check of both. It keeps no answer: the next entry can come after a change of the map keys.
pub struct SignedByTheOperator;

impl OperatorVerifier for SignedByTheOperator {
    fn verify(
        &self,
        signed: &SignedBytes,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        let order = AccountOrder::parse(text(signed)?).map_err(|_| OperatorError::Malformed)?;
        let said = order.check(trust, seconds(now)).map_err(refused)?;
        Ok(OperatorFacts {
            account: said.account,
            action: action(said.does),
            seq: said.number.get(),
            signed_at: said.day,
        })
    }
}

impl KeyRevocationVerifier for SignedByTheOperator {
    fn verify(
        &self,
        signed: &SignedBytes,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError> {
        let word = SignerRevocation::parse(text(signed)?).map_err(|_| OperatorError::Malformed)?;
        word.check(trust, seconds(now)).map_err(refused)?;
        let from = u64::try_from(word.from.get()).map_err(|_| OperatorError::Malformed)?;
        Ok(KeyRevocationFacts {
            of: match word.role {
                Role::Payments => RevokedKind::Payments,
                Role::Group => RevokedKind::Group,
            },
            key: word.key,
            from: LeaderTime::from_secs(from),
        })
    }
}

fn text(signed: &SignedBytes) -> Result<&str, OperatorError> {
    std::str::from_utf8(signed.as_bytes()).map_err(|_| OperatorError::Malformed)
}

/// A time behind the last one that the other form can hold is that last one. No key is good then.
pub(super) fn seconds(now: LeaderTime) -> i64 {
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

fn refused(why: RestoreSigRefusal) -> OperatorError {
    match why {
        // the root key vouches for it, but not for orders: here it is as good as no key
        RestoreSigRefusal::UnknownKey { .. } | RestoreSigRefusal::NotItsUse { .. } => {
            OperatorError::UnknownKey
        }
        RestoreSigRefusal::BadSignature { .. } => OperatorError::BadSignature,
        RestoreSigRefusal::RetiredKey { .. } => OperatorError::KeyWindow,
    }
}

const fn action(does: Does) -> OperatorAction {
    match does {
        Does::Lock => OperatorAction::Lock,
        Does::Unlock => OperatorAction::Unlock,
        Does::Ban { until } => OperatorAction::Ban { until },
        Does::Unban => OperatorAction::Unban,
        Does::Close => OperatorAction::Door(AccountDoor::Closed),
        Does::Reopen => OperatorAction::Door(AccountDoor::Open),
        Does::LinksOff => OperatorAction::LinksDisabled(true),
        Does::LinksOn => OperatorAction::LinksDisabled(false),
        Does::BlockLink { link } => OperatorAction::Link {
            link,
            is: LinkBlock::Blocked,
        },
        Does::UnblockLink { link } => OperatorAction::Link {
            link,
            is: LinkBlock::NotBlocked,
        },
        Does::Archive => OperatorAction::ArchiveMark,
        Does::Unarchive => OperatorAction::ArchiveRelease,
        Does::EraseAgain { day } => OperatorAction::EraseAgain { day },
    }
}

#[cfg(test)]
#[path = "signed_test.rs"]
mod tests;
