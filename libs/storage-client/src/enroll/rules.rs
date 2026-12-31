//! Orders of an owner or an admin that change a rule of the account, and what each of them needs before it counts.
//!
//! Some orders count as soon as one admin has signed them. Others need the signatures of several people, a finger on a
//! passkey, or a day in which somebody can still stop them. Which one is which is decided in `azlin_teamlog`. Here the
//! device asks these rules before it sends anything, so the program can say it to the person first.
//!
//! *Example.* A company has two admins, Anna and Bob, and its rule says that two people sign a change of the rules. Anna
//! wants visitors to be let in with a browser again.
//!
//! 1. Her laptop makes the order ([`set_rules`]), and [`AdminOrder::needs`] says "1 of 2 people have signed".
//! 2. She sends it to Bob over a chat, as a text ([`AdminOrder::squares`]). It is no secret: every server reads such an order.
//! 3. Bob pastes the text ([`AdminOrder::from_text`]). His program first shows him in plain words what it would change
//!    ([`AdminOrder::order`]), and who has asked for it ([`AdminOrder::asked_by`]). Then he signs beside her
//!    ([`AdminOrder::sign_beside`]) and sends the text back.
//! 4. Now it says "counts from tomorrow, 14:00, on; at once with your passkeys". When Anna and Bob have both put a finger
//!    on theirs ([`AdminOrder::confirmed_by`]), it says "counts at once".
//! 5. One of the two sends it to the servers ([`AdminOrder::to_send`]).
//!
//! When more people have to sign, Anna sends the same text to each of them, and puts what comes back together
//! ([`AdminOrder::together_with`]).
//!
//! The order names the entry before it, and until Bob has signed, others write into the log. Then the device of whoever sends it
//! puts it into an entry of its own behind the newest one, and nobody signs again. That holds for a day, and as long as no entry
//! since then was about Anna, about Bob, about whom the order is about, or about the rules. Otherwise it is made and signed
//! again: they may have signed something else than they thought. `azlin_teamlog::carry` says it exactly.

use std::collections::BTreeSet;

use azlin_enroll::squares::{cut, read_text, NoRow, What};
use azlin_policy::{min_client_fits, AdminQuorum, MinClientAbove, OutsideEnds, PolicyPatch};
use azlin_regbase::{
    ClientVersion, CosignedBy, Cosigner, PasskeyProof, Place, SealPublic, SignerPublic,
};
use azlin_seams::{DeviceId, Entropy, Hash48, MemberId, Stamp};
use azlin_teamlog::{
    authority::row, canonical_of, entry_hash, note_hash, DecodedEntry, EntryCodec, EntryDecoder,
    EscrowReason, Goes, IfSent, Op, OpName, Person, PersonRule, PolicyScope, Refusal, Signer,
    TeamState, TooLong, A_DAY,
};
use azlin_wire::{
    body::Body,
    values::{List, SealedNote, Setting},
    verbs::{TeamChange, TeamEntry},
};

use super::{
    entry::{signs, Inside, NoEntry, Order},
    person::only_entries,
};

/// What an order needs before it counts, by the log as this device has read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    /// More people have to sign it. All devices of one person are one person here.
    People {
        /// How many have signed whose signature counts.
        have: u8,
        /// How many it takes.
        need: u8,
    },
    /// A passkey of everybody who signs it. Whoever has none sets one up first: the servers refuse the order without it.
    Passkeys,
    /// It can be sent, and it counts from this time on. Until then every device of the account shows it, and it can be
    /// stopped.
    ///
    /// The wait begins when the servers take the order. So the true end lies as much later as the person takes to send it.
    Time {
        /// The end of the wait.
        until: Stamp,
        /// Whether somebody can make it shorter.
        sooner: Sooner,
    },
    /// It can be sent, and it counts at once.
    OnlySending,
    /// It stands in the log already. Another one of those who signed it was faster. That is no fault: the program says that it is
    /// done.
    InTheLog {
        /// The entry with it.
        entry: Place,
    },
}

/// What a device does with an order that everybody has signed who has to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToSend {
    /// This goes to the servers ([`Client::add_to_team`](crate::Client::add_to_team)).
    Change(TeamChange),
    /// It stands in the log already, in this entry. See [`Needs::InTheLog`].
    InTheLog {
        /// The entry with it.
        entry: Place,
    },
}

/// Whether an order that waits can count earlier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sooner {
    /// With a passkey of everybody who signs it counts at once. A program can sign with the key of a laptop while its owner
    /// makes coffee, and it has no finger.
    WithPasskeys,
    /// The wait is there for the person whom the order is about, and nobody makes it shorter.
    No,
}

/// Until when somebody or something has a right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    /// Until somebody takes it away.
    Revoked,
    /// From this time on it is over.
    Time(Stamp),
}

impl Until {
    pub(super) const fn end(self) -> Option<Stamp> {
        match self {
            Until::Revoked => None,
            Until::Time(end) => Some(end),
        }
    }
}

/// Why there is no such order, or why this device does not sign it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotOrdered {
    #[error(transparent)]
    Entry(#[from] NoEntry),
    /// The rule cannot have this value. Example: a credential that is good for a second would lock everybody out.
    #[error("this rule cannot have this value: {0}")]
    Outside(OutsideEnds),
    /// The account would ask for a newer program than the one that signs the order. Then nobody could take the rule back.
    #[error(transparent)]
    TooNew(#[from] MinClientAbove),
    /// The order would change no rule, or give no right.
    #[error("this order changes no rule")]
    Empty,
    /// What came from somebody else is no single order of an admin.
    #[error("this is no order that could be signed here")]
    NotAnOrder,
    /// The text is no order, or lines of it are missing.
    #[error(transparent)]
    Text(#[from] NoRow),
    /// Two copies are put together, and they are not copies of the same order.
    #[error("these are two different orders")]
    OtherOrder,
    /// The entry names a sealed note that is not beside it, or the note beside it is another one.
    #[error("the note beside the order is missing or is another one")]
    OtherNote,
    /// This person has signed it already, on this device or on another one.
    #[error("you have signed this order already")]
    SignedAlready,
    /// Enough people have signed it.
    #[error("no further signature is needed")]
    EnoughSigned,
    /// The signature of this person changes nothing about it, because he is no owner and no admin.
    #[error("your signature does not count for this order")]
    DoesNotCount,
}

impl From<TooLong> for NotOrdered {
    fn from(why: TooLong) -> NotOrdered {
        NotOrdered::Entry(why.into())
    }
}

impl From<Refusal> for NotOrdered {
    fn from(why: Refusal) -> NotOrdered {
        NotOrdered::Entry(why.into())
    }
}

/// An order on its way from the first admin to the servers, with the signatures and passkeys that it has so far.
///
/// All of them are for the same bytes. Whoever changes one letter of the order has an order that nobody has signed.
#[derive(Clone, Debug)]
pub struct AdminOrder {
    entry: TeamEntry,
    /// What `entry` says.
    text: DecodedEntry,
    /// The sealed note for a new device, when the order lets one in. The entry names its hash.
    note: Setting<SealedNote>,
}

impl AdminOrder {
    /// Signs an order on this device. The rules are asked once here: an order that no signature and no passkey can help, for
    /// example because this person is no admin, is not made at all.
    pub(super) fn make(
        inside: &Inside<'_>,
        order: impl Into<Order>,
        ent: &mut dyn Entropy,
    ) -> Result<AdminOrder, NoEntry> {
        inside.own()?;
        let entry = inside.sign_first(order, ent)?;
        let made = AdminOrder {
            text: text_of(&entry)?,
            entry,
            note: Setting::Unset,
        };
        made.needs(inside)?;
        Ok(made)
    }

    /// The same order with the note that goes along with it.
    pub(super) fn with_note(self, note: SealedNote) -> AdminOrder {
        AdminOrder {
            note: Setting::Is(note),
            ..self
        }
    }

    /// The order as it goes to the device of another person, who signs beside. It is the message that the servers get in
    /// the end, and as it is now they may still refuse it.
    ///
    /// # Errors
    ///
    /// The note that the order names is not there.
    pub fn for_another(&self) -> Result<TeamChange, NotOrdered> {
        self.with_its_note(vec![self.entry.clone()])
    }

    /// Reads an order that somebody has sent to this person. Its signature is checked first, and so is its place in the log.
    /// What comes out can be shown: this is what the first admin has signed.
    ///
    /// # Errors
    ///
    /// The account has changed since the order was made, and the order is about that ([`Refusal::ChangedSince`]), it is older than
    /// a day ([`Refusal::OrderTooOld`]), a signature does not hold, or it is something else.
    pub fn read(inside: &Inside<'_>, sent: &TeamChange) -> Result<AdminOrder, NotOrdered> {
        let ([entry], []) = (sent.entries.as_slice(), sent.keys.as_slice()) else {
            return Err(NotOrdered::NotAnOrder);
        };
        let read = AdminOrder {
            text: text_of(entry)?,
            entry: entry.clone(),
            note: sent.note.clone(),
        };
        match &read.text.op {
            // Whoever signs is shown the order, and not that somebody carries one.
            Op::OrderCarry { .. }
            // The device of the person sends her ways back, with her key sealed to them ([`NewSet`](super::NewSet)).
            | Op::RecoverySet { .. } => return Err(NotOrdered::NotAnOrder),
            _signed_by_several => {}
        }
        read.note_fits()?;
        read.needs(inside)?;
        Ok(read)
    }

    /// The order as rows of text, one for each square that a camera reads ([`squares`](azlin_enroll::squares)). Joined with line
    /// breaks they are the text that goes to the next admin.
    ///
    /// # Errors
    ///
    /// The order is too long for a row of squares. It has room for the signatures of two people.
    pub fn squares(&self) -> Result<Vec<String>, NotOrdered> {
        let sent = self.for_another()?.write().map_err(|_| TooLong)?;
        cut(What::Order, &sent).map_err(|_| TooLong.into())
    }

    /// Reads the text of [`AdminOrder::squares`], and checks it like [`AdminOrder::read`]. Whoever pastes it has not said yes to
    /// anything yet: the program shows him the order first.
    ///
    /// # Errors
    ///
    /// It is another text, or as for [`AdminOrder::read`].
    pub fn from_text(inside: &Inside<'_>, text: &str) -> Result<AdminOrder, NotOrdered> {
        let sent = read_text(What::Order, text)?;
        let sent = TeamChange::read(&sent).map_err(|_| NotOrdered::NotAnOrder)?;
        AdminOrder::read(inside, &sent)
    }

    /// What it orders. The program shows this before anybody signs, and has words for every kind of order.
    #[must_use]
    pub const fn order(&self) -> &Op {
        &self.text.op
    }

    /// Who has signed it first. `None`: his device is not in the log.
    #[must_use]
    pub fn asked_by(&self, inside: &Inside<'_>) -> Option<MemberId> {
        self.signed_first(&inside.log)
    }

    /// The people whose signatures it has, the first one too. A signature can be there and not count: `needs` says how many do.
    #[must_use]
    pub fn signed_by(&self, inside: &Inside<'_>) -> BTreeSet<MemberId> {
        self.signers(&inside.log)
    }

    /// Whether this device has signed it first.
    pub(super) fn begun_on(&self, device: DeviceId) -> bool {
        self.text.signer == Signer::Device(device)
    }

    fn signed_first(&self, log: &TeamState) -> Option<MemberId> {
        match self.text.signer {
            Signer::Device(device) => log.device(&device).map(|device| device.member),
            Signer::DelegateKey(_) | Signer::PaymentsKey => None,
            Signer::Recovery { member, .. } => Some(member),
        }
    }

    /// The hash of the order. It is what a passkey is asked about (the `challenge` of WebAuthn).
    ///
    /// [`shown`](super::shown) takes the hash of the entry that was sent. That is another one when the order was carried, so it is
    /// made from the answer of [`AdminOrder::to_send`].
    #[must_use]
    pub fn hash(&self) -> Hash48 {
        entry_hash(self.entry.entry.as_bytes())
    }

    /// What it needs now. The answer comes from the rules of the log themselves, so the servers will say the same.
    ///
    /// # Errors
    ///
    /// The rules do not take it, whoever else signs it ([`NoEntry::Refused`]).
    pub fn needs(&self, inside: &Inside<'_>) -> Result<Needs, NoEntry> {
        match self.if_sent(inside) {
            Ok(sent) => Ok(self.counts_in(&sent.after)),
            Err(NoEntry::Refused(Refusal::CountedAlready { entry })) => {
                Ok(Needs::InTheLog { entry })
            }
            Err(NoEntry::Refused(Refusal::QuorumShort { have, need })) => {
                Ok(Needs::People { have, need })
            }
            Err(NoEntry::Refused(Refusal::AssertionMissing)) => Ok(Needs::Passkeys),
            Err(why) => Err(why),
        }
    }

    /// This person signs beside the ones who have signed already.
    ///
    /// # Errors
    ///
    /// His signature would change nothing: he has signed already, enough people have, or he is no admin. Then none is made.
    pub fn sign_beside(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<AdminOrder, NotOrdered> {
        let me = inside.own()?.member;
        let Needs::People { have, .. } = self.needs(inside)? else {
            return Err(NotOrdered::EnoughSigned);
        };
        if self.signers(&inside.log).contains(&me) {
            return Err(NotOrdered::SignedAlready);
        }
        let key = inside.me.signing_key().map_err(NoEntry::from)?;
        let signatures = signs(&key, self.entry.entry.as_bytes(), ent)?;
        let mut cosigners = self.entry.cosigners.as_slice().to_vec();
        cosigners.push(Cosigner {
            by: CosignedBy::Device {
                device: inside.me.id(),
            },
            signatures,
        });
        let signed = AdminOrder {
            entry: TeamEntry {
                cosigners: List::new(cosigners).ok_or(TooLong)?,
                ..self.entry.clone()
            },
            ..self.clone()
        };
        match signed.needs(inside)? {
            Needs::People { have: now, .. } if now <= have => Err(NotOrdered::DoesNotCount),
            Needs::InTheLog { .. } => Err(NotOrdered::EnoughSigned),
            Needs::People { .. } | Needs::Passkeys | Needs::Time { .. } | Needs::OnlySending => {
                Ok(signed)
            }
        }
    }

    /// The order with the signatures and passkeys of another copy as well.
    ///
    /// *Example.* Three people have to sign. Anna has sent her text to Bob and to Carl, and each of them sends back a copy with
    /// his own signature. She puts both into hers.
    ///
    /// # Errors
    ///
    /// `other` is a copy of another order.
    pub fn together_with(
        &self,
        inside: &Inside<'_>,
        other: &AdminOrder,
    ) -> Result<AdminOrder, NotOrdered> {
        if self.entry.entry != other.entry.entry {
            return Err(NotOrdered::OtherOrder);
        }
        let both = AdminOrder {
            entry: with_all_signatures(&self.entry, &other.entry)?,
            ..self.clone()
        };
        both.needs(inside)?;
        Ok(both)
    }

    /// The order with the answer of a passkey. The browser or the phone asked it about [`AdminOrder::hash`], and the person
    /// put a finger on it. Each of those who sign does this on a device of his own.
    ///
    /// # Errors
    ///
    /// The passkey stands in the list of nobody who has signed, or it has answered to something else ([`Refusal::Passkey`]).
    pub fn confirmed_by(
        &self,
        inside: &Inside<'_>,
        answer: PasskeyProof,
    ) -> Result<AdminOrder, NotOrdered> {
        let mut passkeys = self.entry.passkeys.as_slice().to_vec();
        passkeys.push(answer);
        let confirmed = AdminOrder {
            entry: TeamEntry {
                passkeys: List::new(passkeys).ok_or(TooLong)?,
                ..self.entry.clone()
            },
            ..self.clone()
        };
        confirmed.needs(inside)?;
        Ok(confirmed)
    }

    /// The order as the next entry of the log, for whoever has made it at this moment and needs nobody beside him. An order that
    /// waits is sent as well: its wait begins when the servers have it. When others have signed too, it is
    /// [`AdminOrder::to_send`].
    ///
    /// # Errors
    ///
    /// Signatures or passkeys are missing ([`AdminOrder::needs`]), the log has gone on ([`Refusal::Chain`]), or the rules do not
    /// take it.
    pub fn change(&self, inside: &Inside<'_>) -> Result<TeamChange, NotOrdered> {
        self.with_its_note(inside.tried(vec![self.entry.clone()])?.entries)
    }

    /// What this device does with an order that several people have signed.
    ///
    /// When others have written into the log since it was made, this device puts it into an entry of its own. So whoever sends it
    /// is one of those who signed it. Somebody can write once more before the servers have it. Then they refuse the entry
    /// ([`Refusal::Chain`]), and the device reads on and calls this again.
    ///
    /// # Errors
    ///
    /// Signatures or passkeys are missing ([`AdminOrder::needs`]), this person has not signed it, or the rules do not take it.
    pub fn to_send(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<ToSend, NotOrdered> {
        let signed = match self.if_sent(inside) {
            Err(NoEntry::Refused(Refusal::CountedAlready { entry })) => {
                return Ok(ToSend::InTheLog { entry });
            }
            Err(why) => return Err(why.into()),
            Ok(IfSent { goes, .. }) => match goes {
                Goes::ByItself => return Ok(ToSend::Change(self.change(inside)?)),
                Goes::Carried => inside.carry(&self.entry, ent)?,
            },
        };
        Ok(ToSend::Change(self.with_its_note(signed.entries)?))
    }

    fn with_its_note(&self, entries: Vec<TeamEntry>) -> Result<TeamChange, NotOrdered> {
        self.note_fits()?;
        Ok(TeamChange {
            note: self.note.clone(),
            ..only_entries(entries)?
        })
    }

    /// The servers take a note only with an entry that names its hash, and such an entry only with its note.
    fn note_fits(&self) -> Result<(), NotOrdered> {
        let named = if let Op::DeviceAdd { note, .. } = &self.text.op {
            *note
        } else {
            None
        };
        let beside = match &self.note {
            Setting::Is(note) => Some(note_hash(note.as_bytes())),
            Setting::Unset => None,
        };
        if named == beside {
            Ok(())
        } else {
            Err(NotOrdered::OtherNote)
        }
    }

    fn if_sent(&self, inside: &Inside<'_>) -> Result<IfSent, NoEntry> {
        inside.if_sent(&self.entry)
    }

    /// The people whose signatures it has.
    fn signers(&self, log: &TeamState) -> BTreeSet<MemberId> {
        let first = self.signed_first(log).into_iter();
        first.chain(signed_beside_by(&self.entry, log)).collect()
    }

    /// When it counts, by the log as it stands with it.
    fn counts_in(&self, after: &TeamState) -> Needs {
        let hash = self.hash();
        let mut waiting = after.waiting();
        let Some(waiting) = waiting.find(|waiting| waiting.place.hash == hash) else {
            return Needs::OnlySending;
        };
        let until = waiting.counts_from;
        let is_a_day = until.elapsed_since(waiting.asked_at) == Some(A_DAY);
        let sooner = match row(self.order().name()).person {
            // Somebody lets a device in for another person. When everybody who signs was there with a passkey, it is in at
            // once. An own device waits only when the person has no passkey in the list, so there is none to shorten it.
            PersonRule::Always(Person::ByTheOrder) if self.lets_somebody_else_in(after) => {
                Sooner::WithPasskeys
            }
            PersonRule::Always(person) | PersonRule::WhenItGives(person) => sooner(person),
            // Against an owner it takes passkeys and two days, against everybody else a passkey or a day.
            PersonRule::ByTheRole if is_a_day => Sooner::WithPasskeys,
            PersonRule::ByTheRole => Sooner::No,
        };
        Needs::Time { until, sooner }
    }

    /// Whether the device that it lets in belongs to another person than the one who signed first.
    fn lets_somebody_else_in(&self, log: &TeamState) -> bool {
        if let Op::DeviceAdd { member, .. } = self.order() {
            self.signed_first(log).is_some_and(|by| by != *member)
        } else {
            false
        }
    }
}

const fn sooner(person: Person) -> Sooner {
    match person {
        Person::PersonOrDay => Sooner::WithPasskeys,
        Person::Never
        | Person::PersonIfAny
        | Person::PersonAndWait(_)
        | Person::PersonAndWaitOfThePolicy
        | Person::ByTheOrder => Sooner::No,
    }
}

/// The entry with the signatures and passkeys of another copy as well. Both copies have the same signed bytes.
pub(super) fn with_all_signatures(
    one: &TeamEntry,
    other: &TeamEntry,
) -> Result<TeamEntry, TooLong> {
    let mut cosigners = one.cosigners.as_slice().to_vec();
    for cosigner in other.cosigners.as_slice() {
        if cosigners.iter().all(|there| there.by != cosigner.by) {
            cosigners.push(cosigner.clone());
        }
    }
    let mut passkeys = one.passkeys.as_slice().to_vec();
    for answer in other.passkeys.as_slice() {
        if passkeys.iter().all(|there| there.passkey != answer.passkey) {
            passkeys.push(answer.clone());
        }
    }
    Ok(TeamEntry {
        cosigners: List::new(cosigners).ok_or(TooLong)?,
        passkeys: List::new(passkeys).ok_or(TooLong)?,
        ..one.clone()
    })
}

/// The people who have signed beside the first one.
pub(super) fn signed_beside_by<'a>(
    entry: &'a TeamEntry,
    log: &'a TeamState,
) -> impl Iterator<Item = MemberId> + 'a {
    let cosigners = entry.cosigners.as_slice().iter();
    cosigners.filter_map(move |cosigner| match cosigner.by {
        CosignedBy::Device { device } => log.device(&device).map(|device| device.member),
        CosignedBy::Recovery { member, .. } => Some(member),
    })
}

/// What the signed bytes of an entry say.
pub(super) fn text_of(entry: &TeamEntry) -> Result<DecodedEntry, Refusal> {
    canonical_of(entry.entry.as_bytes())
        .and_then(|text| EntryCodec.decode(text).ok())
        .ok_or(Refusal::BadSignature)
}

/// Changes some rules of the account or of a group (`policy_set`). `patch` names the new values, and every rule that it does
/// not name stays. `mine` is the version of this program.
///
/// What only makes a rule stricter counts at once. What makes one looser waits for a day, or counts at once with passkeys.
/// The rules of a group can only be stricter than those of the account.
///
/// *Example.* "Links end after 30 days at the latest" counts at once. "Links never end" is shown to all admins for a day
/// first: if a program on somebody's laptop gave that order, one of them stops it.
///
/// # Errors
///
/// A rule cannot have the value, or the rules of the log do not take the order.
pub fn set_rules(
    inside: &Inside<'_>,
    scope: PolicyScope,
    patch: PolicyPatch,
    mine: ClientVersion,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NotOrdered> {
    if patch == PolicyPatch::none() {
        return Err(NotOrdered::Empty);
    }
    if let Some(outside) = patch.outside().into_iter().next() {
        return Err(NotOrdered::Outside(outside));
    }
    if let Some(asked) = patch.min_client {
        min_client_fits(asked, mine)?;
    }
    let order = Op::PolicySet { scope, patch };
    Ok(AdminOrder::make(inside, order, ent)?)
}

/// Says how many people sign the orders that need more than one (`admin_quorum_set`). As many as today have to sign this
/// one, also when it makes the number smaller. In an account with fewer admins than that, all of them do.
///
/// # Errors
///
/// The rules of the log do not take the order.
pub fn set_admin_quorum(
    inside: &Inside<'_>,
    people: AdminQuorum,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    AdminOrder::make(inside, Op::AdminQuorumSet { quorum: people }, ent)
}

/// Names the recovery key of the company and the people who hold its parts (`escrow_set`). From then on the key of every
/// managed person is sealed to it too, when that person's device makes the next one.
///
/// `key` is the public half. Whoever calls this has given the parts of the secret half to `holders` before: if they lost
/// it, nobody could open the files of a colleague who is gone.
///
/// # Errors
///
/// A holder is not in the account, or the rules of the log do not take the order.
pub fn set_escrow(
    inside: &Inside<'_>,
    key: SealPublic,
    holders: BTreeSet<MemberId>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NotOrdered> {
    if holders.is_empty() {
        return Err(NotOrdered::Empty);
    }
    let order = Op::EscrowSet {
        escrow_pub: key,
        holders,
    };
    Ok(AdminOrder::make(inside, order, ent)?)
}

/// Asks for the files of a managed person (`escrow_open`), for example when he has left and his successor needs them. It
/// takes a passkey of everybody who signs, and then the wait that the rules of the account name. In that time he and every
/// admin can stop it. For somebody who was taken out of the account before there is no wait.
///
/// # Errors
///
/// The person is not managed, or the rules of the log do not take the order.
pub fn open_escrow(
    inside: &Inside<'_>,
    member: MemberId,
    reason: EscrowReason,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    AdminOrder::make(inside, Op::EscrowOpen { member, reason }, ent)
}

/// Names the key to which the log of events is sealed (`audit_key_set`). Whoever has the secret half reads it.
///
/// # Errors
///
/// The rules of the log do not take the order.
pub fn set_audit_key(
    inside: &Inside<'_>,
    key: SealPublic,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    AdminOrder::make(inside, Op::AuditKeySet { audit_pub: key }, ent)
}

/// Lets the key of a program sign some orders by itself (`delegate`). Only a few orders can be given away
/// ([`azlin_teamlog::delegable_ops`]).
///
/// *Example.* The personnel office of a company has a program that locks somebody out on his last day. It gets
/// `member_suspend` and cannot do anything else.
///
/// # Errors
///
/// `orders` is empty or names one that cannot be given away, or the rules of the log do not take the order.
pub fn delegate(
    inside: &Inside<'_>,
    key: SignerPublic,
    orders: BTreeSet<OpName>,
    until: Until,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NotOrdered> {
    // In the log the empty set ends a delegation. That is [`end_delegation`], and nobody should do it by mistake.
    if orders.is_empty() {
        return Err(NotOrdered::Empty);
    }
    let order = Op::Delegate {
        key,
        ops: orders,
        expires: until.end(),
    };
    Ok(AdminOrder::make(inside, order, ent)?)
}

/// Takes the right of a program away again. It counts at once.
///
/// # Errors
///
/// The key has no such right, or the rules of the log do not take the order.
pub fn end_delegation(
    inside: &Inside<'_>,
    key: SignerPublic,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let order = Op::Delegate {
        key,
        ops: BTreeSet::new(),
        expires: None,
    };
    AdminOrder::make(inside, order, ent)
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
