//! The passkeys of a person: she sets one up, and she takes one out.
//!
//! A passkey counts only when it stands in her signed list, because every program can make one. So the list is an order in the log
//! like every other one (`passkeys_set`), and it names all passkeys that she has from then on.
//!
//! *Example.* Anna has none.
//!
//! 1. Her laptop asks the system for one ([`NewPasskey::draw`], [`NewPasskey::question`]). She puts a finger on the sensor.
//! 2. [`NewPasskey::made`] checks what came back, and [`Passkey::add`] signs the list with the new one in it.
//! 3. Nothing has confirmed that list, because she had no passkey before. So it counts a day later, and until then each of her
//!    devices shows it with a button to stop it. A second passkey that the first one confirms counts at once.
//!
//! To take one out needs nobody's yes, for it may be the one on a stolen phone ([`Passkey::take_out`]). But a program could take them all
//! out and let its own device in a second later. So for a day after that, a device that nobody has confirmed waits.

use std::collections::BTreeMap;

use azlin_regbase::PasskeyId;
use azlin_seams::{Entropy, MemberId, Stamp};
use azlin_teamlog::{Op, PasskeyKey, PasskeyParty, TeamState, MOST_PASSKEYS};
use azlin_webauthn::{
    check_registration_of, Expected, NewPasskeyAnswer, NewPasskeyQuestion, WebauthnError,
};

use super::{
    entry::{Inside, NoEntry},
    own_keys::NoKeys,
    rules::AdminOrder,
};

/// The bytes of the challenge for a new passkey.
const CHALLENGE_BYTES: usize = 32;

/// Why there is no such list of passkeys.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoPasskey {
    #[error(transparent)]
    Entry(#[from] NoEntry),
    /// She has as many as one person can have. She takes one out first.
    #[error("one person has at most {MOST_PASSKEYS} passkeys")]
    TooMany,
    /// Another list of hers waits until this time. A new one would end it, and with it the passkey that she has set up on her phone an
    /// hour ago. When she knows nothing of it, somebody else has given that order: she stops it first.
    #[error("another change of your passkeys waits")]
    AnotherWaits { until: Stamp },
    /// The list has no such passkey, or it has the new one already.
    #[error("the list of your passkeys would stay as it is")]
    NoChange,
    /// What the system gave is no passkey of ours, or its key has an algorithm that no server checks.
    #[error("this passkey cannot be used: {0}")]
    Unusable(WebauthnError),
}

/// A passkey that the system is about to make.
#[derive(Clone, Debug)]
pub struct NewPasskey {
    question: NewPasskeyQuestion,
}

impl NewPasskey {
    /// `called` is what the system writes beside the passkey, for example "anna@example.com". It goes to nobody.
    ///
    /// # Errors
    ///
    /// She has enough, or another list waits.
    pub fn draw(
        inside: &Inside<'_>,
        called: &str,
        ent: &mut dyn Entropy,
    ) -> Result<NewPasskey, NoPasskey> {
        let me = inside.own()?.member;
        let has = may_add(&inside.log, &me)?;
        let mut challenge = [0; CHALLENGE_BYTES];
        ent.fill(&mut challenge)
            .map_err(|why| NoEntry::from(NoKeys::from(why)))?;
        Ok(NewPasskey {
            question: NewPasskeyQuestion {
                party: PasskeyParty::of_our_apps().name,
                challenge: challenge.to_vec(),
                number: me.as_bytes().to_vec(),
                called: called.to_owned(),
                has: has.keys().map(|id| id.as_bytes().to_vec()).collect(),
            },
        })
    }

    /// What the system is asked for.
    #[must_use]
    pub const fn question(&self) -> &NewPasskeyQuestion {
        &self.question
    }

    /// Checks what the system gave: it answers to this question, it was made for our domain, and a person was there with a finger, a
    /// face or a PIN.
    ///
    /// # Errors
    ///
    /// [`NoPasskey::Unusable`].
    pub fn made(&self, answer: &NewPasskeyAnswer) -> Result<Passkey, NoPasskey> {
        let party = PasskeyParty::of_our_apps();
        // Each kind of program names itself in another way. The answer has to name one of them.
        let mut said = Err(WebauthnError::Origin);
        for origin in &party.origins {
            let expected = Expected {
                rp_id: &party.name,
                origin,
                challenge: &self.question.challenge,
                user_verified: true,
            };
            said = check_registration_of(
                &answer.client_data,
                &answer.auth_data,
                &answer.key,
                answer.algorithm,
                &expected,
            );
            if said != Err(WebauthnError::Origin) {
                break;
            }
        }
        said.map_err(NoPasskey::Unusable)?;
        let unusable = NoPasskey::Unusable(WebauthnError::Key);
        let id = PasskeyId::new(answer.passkey.clone()).map_err(|_| unusable.clone())?;
        let key = PasskeyKey::new(&answer.key).map_err(|_| unusable)?;
        Ok(Passkey { id, key })
    }
}

/// A passkey that the system has made and that stands in no list yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passkey {
    id: PasskeyId,
    key: PasskeyKey,
}

impl Passkey {
    /// The list with this one in it. When she has another passkey, that one says yes to the order, and it counts at once.
    ///
    /// # Errors
    ///
    /// See [`NoPasskey`].
    pub fn add(&self, inside: &Inside<'_>, ent: &mut dyn Entropy) -> Result<AdminOrder, NoPasskey> {
        let me = inside.own()?.member;
        let mut list = may_add(&inside.log, &me)?;
        if list.insert(self.id.clone(), self.key.clone()).is_some() {
            return Err(NoPasskey::NoChange);
        }
        Ok(AdminOrder::make(inside, set(me, list), ent)?)
    }

    /// The list without this one. It counts at once. A list of hers that waits ends with it.
    ///
    /// # Errors
    ///
    /// [`NoPasskey::NoChange`]: it does not stand in the list.
    pub fn take_out(
        id: &PasskeyId,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<AdminOrder, NoPasskey> {
        let me = inside.own()?.member;
        let mut list = counts(&inside.log, &me)?;
        if list.remove(id).is_none() {
            return Err(NoPasskey::NoChange);
        }
        Ok(AdminOrder::make(inside, set(me, list), ent)?)
    }
}

/// How the passkeys of a person stand in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passkeys {
    /// Those that confirm something now.
    pub count: Vec<PasskeyId>,
    /// A list that waits, and what it adds.
    pub waits: Option<PasskeysWait>,
}

/// A list of passkeys that does not count yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeysWait {
    pub new: Vec<PasskeyId>,
    pub until: Stamp,
}

impl Passkeys {
    /// # Errors
    ///
    /// This device is not in the account.
    pub fn of(inside: &Inside<'_>) -> Result<Passkeys, NoEntry> {
        let me = inside.own()?.member;
        let count = counts(&inside.log, &me)?;
        let waits = waits(&inside.log, &me).map(|(list, until)| PasskeysWait {
            new: list
                .keys()
                .filter(|id| !count.contains_key(id))
                .cloned()
                .collect(),
            until,
        });
        Ok(Passkeys {
            count: count.into_keys().collect(),
            waits,
        })
    }
}

type Listed = BTreeMap<PasskeyId, PasskeyKey>;

const fn set(member: MemberId, passkeys: Listed) -> Op {
    Op::PasskeysSet { member, passkeys }
}

fn counts(log: &TeamState, of: &MemberId) -> Result<Listed, NoEntry> {
    let member = log.member(of).ok_or(NoEntry::NotIn)?;
    Ok(member.passkeys.clone())
}

/// The list that waits, and until when. A newer one takes the place of the one before, so there is one at most.
fn waits<'a>(log: &'a TeamState, of: &MemberId) -> Option<(&'a Listed, Stamp)> {
    log.waiting().find_map(|waiting| {
        let Op::PasskeysSet { member, passkeys } = &waiting.order else {
            return None;
        };
        (member == of).then_some((passkeys, waiting.counts_from))
    })
}

/// Her list, when one more can go into it.
fn may_add(log: &TeamState, of: &MemberId) -> Result<Listed, NoPasskey> {
    if let Some((_, until)) = waits(log, of) {
        return Err(NoPasskey::AnotherWaits { until });
    }
    let list = counts(log, of)?;
    if list.len() >= MOST_PASSKEYS {
        return Err(NoPasskey::TooMany);
    }
    Ok(list)
}

#[cfg(test)]
#[path = "passkeys_test.rs"]
mod tests;
