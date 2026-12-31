//! An order that came from somebody else as a text, before anybody knows what it is.
//!
//! *Example.* Bob finds a text in his chat and pastes it. It can be an order that he signs beside Anna ([`AdminOrder`]), or the new paper of Carol, whom
//! he helps ([`NewSet`]). His program finds out which, shows him what it does, and then he signs. All steps in between are the same for both, so they
//! stand here once. Only the last one is not: an order of an admin is sent by one of those who signed it, and new ways back by the device that has
//! made them, because the key of the person goes along.

use std::collections::BTreeSet;

use azlin_enroll::squares::{read_text, What};
use azlin_seams::{Entropy, Hash48, MemberId};
use azlin_teamlog::Op;
use azlin_webauthn::PasskeyAnswer;
use azlin_wire::{body::Body, verbs::TeamChange};

use super::{
    entry::{Inside, NoEntry},
    new_set::{NewSet, NoNewSet},
    rules::{text_of, AdminOrder, NotOrdered},
    with_passkey::ToAsk,
};

/// See the head of this file.
#[derive(Clone, Debug)]
pub enum SentOrder {
    Order(AdminOrder),
    NewWays(NewSet),
}

/// Why nothing was done with it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotTaken {
    /// The rules of the log do not take it. Example: [`Refusal::ChangedSince`](azlin_teamlog::Refusal::ChangedSince).
    #[error(transparent)]
    Entry(NoEntry),
    #[error(transparent)]
    Order(NotOrdered),
    #[error(transparent)]
    NewWays(NoNewSet),
}

impl From<NoEntry> for NotTaken {
    fn from(why: NoEntry) -> NotTaken {
        NotTaken::Entry(why)
    }
}

impl From<NotOrdered> for NotTaken {
    fn from(why: NotOrdered) -> NotTaken {
        match why {
            NotOrdered::Entry(why) => NotTaken::Entry(why),
            why @ (NotOrdered::Outside(_)
            | NotOrdered::TooNew(_)
            | NotOrdered::Empty
            | NotOrdered::NotAnOrder
            | NotOrdered::Text(_)
            | NotOrdered::OtherOrder
            | NotOrdered::OtherNote
            | NotOrdered::SignedAlready
            | NotOrdered::EnoughSigned
            | NotOrdered::DoesNotCount) => NotTaken::Order(why),
        }
    }
}

impl From<NoNewSet> for NotTaken {
    fn from(why: NoNewSet) -> NotTaken {
        match why {
            NoNewSet::Entry(why) => NotTaken::Entry(why),
            why @ (NoNewSet::NotASet
            | NoNewSet::Yourself
            | NoNewSet::SignedAlready
            | NoNewSet::OtherDevice
            | NoNewSet::OtherSet) => NotTaken::NewWays(why),
        }
    }
}

impl SentOrder {
    /// Reads the text of [`AdminOrder::squares`] or of [`NewSet::squares`]. The signatures in it are checked, and whether it still counts. Whoever
    /// pastes it has not said yes to anything yet.
    ///
    /// # Errors
    ///
    /// It is another text, or as for [`AdminOrder::read`] and [`NewSet::read`].
    pub fn from_text(inside: &Inside<'_>, text: &str) -> Result<SentOrder, NotTaken> {
        let sent = read_text(What::Order, text).map_err(NotOrdered::from)?;
        let sent = TeamChange::read(&sent).map_err(|_| NotOrdered::NotAnOrder)?;
        SentOrder::read(inside, &sent)
    }

    /// The same for a message.
    ///
    /// # Errors
    ///
    /// As for [`SentOrder::from_text`].
    pub fn read(inside: &Inside<'_>, sent: &TeamChange) -> Result<SentOrder, NotTaken> {
        let first = sent.entries.as_slice().first();
        let first = first.ok_or(NotOrdered::NotAnOrder)?;
        let says = text_of(first).map_err(NoEntry::from)?;
        Ok(match says.op {
            Op::RecoverySet { .. } => SentOrder::NewWays(NewSet::read(sent, inside)?),
            _another_order => SentOrder::Order(AdminOrder::read(inside, sent)?),
        })
    }

    /// The text for the next person: one row for each square that a camera reads.
    ///
    /// # Errors
    ///
    /// It has more signatures than fit into the squares.
    pub fn squares(&self) -> Result<Vec<String>, NotTaken> {
        Ok(match self {
            SentOrder::Order(order) => order.squares()?,
            SentOrder::NewWays(set) => set.squares()?,
        })
    }

    /// What everybody has signed, and what a passkey is asked about. [`TeamLog::became`](crate::signed_in::TeamLog::became) finds the order by it.
    #[must_use]
    pub fn hash(&self) -> Hash48 {
        match self {
            SentOrder::Order(order) => order.hash(),
            SentOrder::NewWays(set) => set.hash(),
        }
    }

    /// Who has signed it first. `None`: his device is not in the log.
    #[must_use]
    pub fn asked_by(&self, inside: &Inside<'_>) -> Option<MemberId> {
        match self {
            SentOrder::Order(order) => order.asked_by(inside),
            SentOrder::NewWays(set) => Some(set.whose()),
        }
    }

    /// The people whose signatures it has, the first one too.
    #[must_use]
    pub fn signed_by(&self, inside: &Inside<'_>) -> BTreeSet<MemberId> {
        match self {
            SentOrder::Order(order) => order.signed_by(inside),
            SentOrder::NewWays(set) => set.signed_by(inside),
        }
    }

    /// Whom the system asks for a passkey now, on this computer.
    ///
    /// # Errors
    ///
    /// The rules of the log do not take the order.
    pub fn to_ask(&self, inside: &Inside<'_>) -> Result<ToAsk, NotTaken> {
        Ok(match self {
            SentOrder::Order(order) => order.to_ask(inside)?,
            SentOrder::NewWays(set) => set.to_ask(inside)?,
        })
    }

    /// The person of this device signs beside the others.
    ///
    /// # Errors
    ///
    /// As for [`AdminOrder::sign_beside`] and [`NewSet::sign_beside`].
    pub fn sign_beside(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<SentOrder, NotTaken> {
        Ok(match self {
            SentOrder::Order(order) => SentOrder::Order(order.sign_beside(inside, ent)?),
            SentOrder::NewWays(set) => SentOrder::NewWays(set.sign_beside(inside, ent)?),
        })
    }

    /// The order with the answer that the system gave to [`SentOrder::to_ask`].
    ///
    /// # Errors
    ///
    /// As for [`AdminOrder::answered`].
    pub fn answered(
        &self,
        inside: &Inside<'_>,
        answer: PasskeyAnswer,
    ) -> Result<SentOrder, NotTaken> {
        Ok(match self {
            SentOrder::Order(order) => SentOrder::Order(order.answered(inside, answer)?),
            SentOrder::NewWays(set) => SentOrder::NewWays(set.answered(inside, answer)?),
        })
    }

    /// The order with the signatures and passkeys of another copy as well.
    ///
    /// # Errors
    ///
    /// The other one is a copy of another order ([`NotOrdered::OtherOrder`]).
    pub fn together_with(
        &self,
        inside: &Inside<'_>,
        other: &SentOrder,
    ) -> Result<SentOrder, NotTaken> {
        Ok(match (self, other) {
            (SentOrder::Order(one), SentOrder::Order(other)) => {
                SentOrder::Order(one.together_with(inside, other)?)
            }
            (SentOrder::NewWays(one), SentOrder::NewWays(other)) => {
                SentOrder::NewWays(one.together_with(inside, other)?)
            }
            (SentOrder::Order(_), SentOrder::NewWays(_))
            | (SentOrder::NewWays(_), SentOrder::Order(_)) => {
                return Err(NotOrdered::OtherOrder.into())
            }
        })
    }
}

#[cfg(test)]
#[path = "sent_order_test.rs"]
mod tests;
