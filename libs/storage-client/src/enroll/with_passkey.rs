//! A person confirms an order with a passkey, before the order goes out.
//!
//! A program signs with the key of the laptop while its owner makes coffee, and it has no finger. So an order that gives something
//! away waits for a day unless a passkey says yes to it, and a few orders are not taken without one at all.
//!
//! *Example.* Anna makes Carol an admin.
//!
//! 1. Her laptop signs the order. [`AdminOrder::needs`] says "counts from tomorrow, 14:00, on; at once with your passkey".
//! 2. [`AdminOrder::to_ask`] gives the question for the system: the hash of this order, and the passkeys that stand in the signed
//!    list for Anna. The window shows what she confirms, in words that it makes from [`AdminOrder::order`]. The dialog of the
//!    system shows only the domain.
//! 3. She puts a finger on the sensor. [`AdminOrder::answered`] checks the answer with the function by which the servers check it.
//!    The time counts from now on again: when she has looked for her key for eleven minutes, the log is read again first.
//! 4. [`AdminOrder::needs`] says what is still missing. A company can ask for two people, and then it waits for the second one all
//!    the same. The program says that, and never "done".
//! 5. [`AdminOrder::to_send`] is what the servers get. When Bob has written something else into the log meanwhile, the device
//!    reads on and calls it again: the same order goes in inside another entry, and Anna hears nothing of that.
//!
//! Her answer ends when somebody has changed what the order is about, or after a day. Then [`AskAgain`] says why, and the program
//! shows that to the person before it asks her again. No function here asks twice by itself.
//!
//! She can also say no, or have no sensor ([`NotConfirmed`](azlin_webauthn::NotConfirmed)). The order is still there then. If
//! [`AdminOrder::needs`] says that it can wait, she may send it without a passkey, and that is for her to say.

use azlin_regbase::{CosignedBy, PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature};
use azlin_seams::{Entropy, Hash48, MemberId};
use azlin_teamlog::{Op, PasskeyParty, PasskeyRefusal, Refusal, TeamState};
use azlin_webauthn::{PasskeyAnswer, PasskeyQuestion, WebauthnError};
use azlin_wire::verbs::TeamEntry;

use super::{
    entry::{Inside, NoEntry, WithKey},
    join::{NotLetIn, Vouched},
    new_set::{NewSet, NoNewSet, SetCounts, SetSooner},
    note::DeviceNote,
    person::{change_of, older_of, person_in, seal},
    rules::{AdminOrder, Needs, NotOrdered, Sooner, ToSend},
};

/// Whether the person at this computer is asked for a passkey about an order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToAsk {
    /// She is. Her yes makes the order count earlier, or the servers do not take it without.
    Her(PasskeyQuestion),
    /// It would help, and she has no passkey in the signed list. She can set one up ([`NewPasskey`](super::NewPasskey)). The first
    /// one counts after a day, because a program could have made it.
    SheHasNone,
    /// Her passkey changes nothing now: the order counts at once without one, it waits in every case, she has confirmed it already,
    /// other people have to sign first, or she is not among those who signed.
    Nobody,
}

/// Why the answer of a passkey is good for nothing any more. The program says it to the person before it asks her once more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskAgain {
    /// Since the order was signed, somebody else has changed what it is about: Carol, one of those who signed, or the rules. It is
    /// made again behind that change, and it can mean something else now. So the program shows it again too.
    SomebodyElse,
    /// It was signed more than a day ago. Nobody knows whether she still wants it.
    TooOld,
    /// The storage came back from a copy since it was signed. An entry that was lost with that may have counted already, so
    /// everybody signs again.
    CameBack,
    /// The end of the log was read more than ten minutes ago, and somebody could have been taken out since then. The program reads
    /// the log again.
    TooLate,
}

impl AskAgain {
    /// `None`: it failed for another reason, and to ask again would not help.
    ///
    /// The caller looks for [`AdminOrder::hash`] in the log first ([`TeamLog::has`](crate::signed_in::TeamLog::has)). When only the answer
    /// of the servers got lost, the order itself is what stands behind the place for which it was signed. Without that look she would hear
    /// that somebody has changed the account, and put her finger on the sensor once more for the same thing.
    #[must_use]
    pub const fn why(why: &NoEntry) -> Option<AskAgain> {
        match why {
            // What somebody else wrote and is about something else ends no order: its device carries it ([`AdminOrder::to_send`]).
            // A set of ways back is not carried, so it ends with every entry.
            NoEntry::Refused(Refusal::Chain(_) | Refusal::ChangedSince { .. }) => {
                Some(AskAgain::SomebodyElse)
            }
            NoEntry::Refused(Refusal::OrderTooOld) => Some(AskAgain::TooOld),
            NoEntry::Refused(Refusal::NotOfThisLog | Refusal::EpochNotAnnounced { .. }) => {
                Some(AskAgain::CameBack)
            }
            NoEntry::LogOld => Some(AskAgain::TooLate),
            NoEntry::Refused(_)
            | NoEntry::Empty
            | NoEntry::Full
            | NoEntry::NotIn
            | NoEntry::NoWayBack
            | NoEntry::NoChange(_)
            | NoEntry::TooLong(_)
            | NoEntry::Keys(_)
            | NoEntry::Names(_) => None,
        }
    }
}

/// What the system gave back, as it goes along with an entry.
///
/// # Errors
///
/// A part of it is empty or longer than a passkey makes it.
pub(crate) fn proof_of(answer: PasskeyAnswer) -> Result<PasskeyProof, WebauthnError> {
    let PasskeyAnswer {
        passkey,
        client_data,
        auth_data,
        signature,
    } = answer;
    Ok(PasskeyProof {
        passkey: PasskeyId::new(passkey).map_err(|_| WebauthnError::Key)?,
        client_data: PasskeyDocument::new(client_data).map_err(|_| WebauthnError::ClientData)?,
        authenticator_data: PasskeyDocument::new(auth_data).map_err(|_| WebauthnError::AuthData)?,
        signature: PasskeySignature::new(signature).map_err(|_| WebauthnError::Signature)?,
    })
}

/// The question about the bytes with this hash, for one of these passkeys.
#[must_use]
pub(crate) fn question_about<'a>(
    hash: &Hash48,
    may_answer: impl IntoIterator<Item = &'a PasskeyId>,
) -> PasskeyQuestion {
    let ids = may_answer.into_iter();
    PasskeyQuestion {
        party: PasskeyParty::of_our_apps().name,
        challenge: hash.as_bytes().to_vec(),
        may_answer: ids.map(|id| id.as_bytes().to_vec()).collect(),
    }
}

fn refused(why: WebauthnError) -> NoEntry {
    Refusal::Passkey(PasskeyRefusal::Answer(why)).into()
}

impl AdminOrder {
    /// Whom the system asks now, on this computer.
    ///
    /// # Errors
    ///
    /// The rules of the log do not take the order.
    pub fn to_ask(&self, inside: &Inside<'_>) -> Result<ToAsk, NotOrdered> {
        match self.needs(inside)? {
            Needs::Passkeys
            | Needs::Time {
                sooner: Sooner::WithPasskeys,
                ..
            } => {}
            // The passkey of somebody who signs first is asked when the others have signed. By then the order is back with him.
            Needs::People { .. }
            | Needs::OnlySending
            | Needs::InTheLog { .. }
            | Needs::Time {
                sooner: Sooner::No, ..
            } => return Ok(ToAsk::Nobody),
        }
        let sent = self.for_another()?;
        let first = self.asked_by(inside);
        Ok(her(inside, &self.hash(), first, sent.entries.as_slice())?)
    }

    /// The order with the answer that the system gave. It is checked here as the servers check it.
    ///
    /// # Errors
    ///
    /// [`AskAgain::why`] says whether the answer came too late. Otherwise the passkey stands in the list of nobody who has signed,
    /// or it has answered to something else ([`Refusal::Passkey`]).
    pub fn answered(
        &self,
        inside: &Inside<'_>,
        answer: PasskeyAnswer,
    ) -> Result<AdminOrder, NotOrdered> {
        self.confirmed_by(inside, proof_of(answer).map_err(refused)?)
    }

    /// The order for the servers with the key of the person beside it, sealed to every device of hers that counts with this order.
    /// It is for a device of her own that comes in ([`Vouched::order`]).
    ///
    /// The key is sealed here and not when the order is signed. A device that has to wait gets no key, and whether it waits is known
    /// only when she has said yes or no.
    ///
    /// # Errors
    ///
    /// [`NotOrdered::NotAnOrder`]: this order lets no device of hers in, or another device has signed it first. The servers take no
    /// key that another device has sealed. Otherwise as for [`AdminOrder::to_send`].
    pub fn to_send_with_her_key(
        &self,
        inside: &WithKey<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<ToSend, NotOrdered> {
        let me = inside.own()?.member;
        let for_her = matches!(self.order(), Op::DeviceAdd { member, .. } if *member == me);
        if !for_her || !self.begun_on(inside.me.id()) {
            return Err(NotOrdered::NotAnOrder);
        }
        let alone = match self.to_send(inside, ent)? {
            ToSend::Change(change) => change,
            stands @ ToSend::InTheLog { .. } => return Ok(stands),
        };
        let signed = inside.tried(alone.entries.as_slice().to_vec())?;
        let person = person_in(&signed.after, &me, inside.now)?;
        let older = older_of(&person);
        let envelopes = seal(inside, inside.stored, &person, inside.person, older, ent)?;
        let with_key = change_of(signed.entries, envelopes, &person, alone.note)?;
        Ok(ToSend::Change(with_key))
    }
}

impl Vouched {
    /// The order that lets a new device of the same person in, before anybody was asked. [`Vouched::let_in`] makes the same in one
    /// step, and the servers take that only from somebody who has no passkey in the list.
    ///
    /// # Errors
    ///
    /// As for [`Vouched::let_in`].
    pub fn order(
        &self,
        inside: &Inside<'_>,
        note: &DeviceNote,
        ent: &mut dyn Entropy,
    ) -> Result<AdminOrder, NotLetIn> {
        let member = inside.own()?.member;
        let (joins, note) = self.order_for(member, inside, note, ent)?;
        Ok(AdminOrder::make(inside, joins, ent)?.with_note(note))
    }
}

impl NewSet {
    /// Whom the system asks now, on this computer. The finger of the person whose ways these are changes nothing: whoever has found
    /// her phone may have found out its PIN too. The one who has signed beside her is asked.
    ///
    /// # Errors
    ///
    /// The rules of the log do not take the set.
    pub fn to_ask(&self, inside: &Inside<'_>) -> Result<ToAsk, NoNewSet> {
        match self.counts(inside)? {
            SetCounts::From {
                sooner: SetSooner::HisPasskey,
                ..
            } => {}
            SetCounts::AtOnce
            | SetCounts::From {
                sooner: SetSooner::SomebodyAbove,
                ..
            } => return Ok(ToAsk::Nobody),
        }
        let sent = self.for_another()?;
        Ok(her(inside, &self.hash(), None, sent.entries.as_slice())?)
    }

    /// The set with the answer that the system gave.
    ///
    /// # Errors
    ///
    /// As for [`AdminOrder::answered`].
    pub fn answered(&self, inside: &Inside<'_>, answer: PasskeyAnswer) -> Result<NewSet, NoNewSet> {
        self.confirmed_by(proof_of(answer).map_err(refused)?, inside)
    }
}

/// The question for the person of this device, when she is one of those who signed. `first` is the first signer, when his passkey
/// counts too.
fn her(
    inside: &Inside<'_>,
    hash: &Hash48,
    first: Option<MemberId>,
    entries: &[TeamEntry],
) -> Result<ToAsk, NoEntry> {
    let me = inside.own()?.member;
    let mut beside = entries
        .iter()
        .flat_map(|entry| entry.cosigners.as_slice())
        .filter_map(|cosigner| signs_as(&cosigner.by, &inside.log));
    if first != Some(me) && !beside.any(|member| member == me) {
        return Ok(ToAsk::Nobody);
    }
    let hers = &inside.log.member(&me).ok_or(NoEntry::NotIn)?.passkeys;
    let mut answers = entries.iter().flat_map(|entry| entry.passkeys.as_slice());
    if answers.any(|answer| hers.contains_key(&answer.passkey)) {
        return Ok(ToAsk::Nobody);
    }
    if hers.is_empty() {
        return Ok(ToAsk::SheHasNone);
    }
    Ok(ToAsk::Her(question_about(hash, hers.keys())))
}

/// The person whose device has signed beside. A way back in has no passkey.
fn signs_as(by: &CosignedBy, log: &TeamState) -> Option<MemberId> {
    match by {
        CosignedBy::Device { device } => log.device(device).map(|device| device.member),
        CosignedBy::Recovery { .. } => None,
    }
}

#[cfg(test)]
#[path = "with_passkey_test.rs"]
mod tests;
