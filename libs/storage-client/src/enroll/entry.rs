//! The next entries of a team log, and what the log says about them afterwards.

use std::{collections::BTreeSet, ops::Deref};

use azlin_chain::ChainRefusal;
use azlin_keys::strong::{names::NamesKey, person::WrapName, KeyBundle};
use azlin_regbase::{
    document_verifier, CosignedBy, Cosigner, DocumentKey, Fits, Place, ReadList, SignatureSet,
};
use azlin_seams::{AccountId, ChainSeq, DeviceId, Entropy, Hash48, RestoreEpoch, Span, Stamp};
use azlin_teamlog::{
    admit, apply, canonical_of, check_change, entry_bytes, entry_hash, how_it_goes, if_sent,
    read_entry, verify_signatures, BadChange, CarriedOrder, DecodedEntry, Device, EntryCodec,
    Gives, IfSent, Invalid, Op, PasskeyParty, Proposal, RawEntry, Refusal, SentEntry, Signer,
    TeamState, TooLong, TrustedKeys, TEAM_LOG_DOMAIN,
};
use azlin_wire::{
    values::{List, SealedNames, Setting, Signatures, TeamEntryBytes},
    verbs::TeamEntry,
};

use super::own_keys::{NoKeys, OwnDevice};
use crate::{
    new_keys::{
        names::{EntryNames, Names, NoNames},
        was_just_now,
    },
    signed_in::TeamLog,
};

/// Why there is no next entry.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoEntry {
    /// The end of the log was not signed in the last ten minutes, and the order gives somebody something. The device reads the
    /// log and tries again. What only takes away does not wait for that ([`Inside::of`]).
    #[error("the log of the account was not read just now")]
    LogOld,
    /// The log has no first entry. Only the device that opens the account writes that one.
    #[error("the account has no log yet")]
    Empty,
    /// Every number is used.
    #[error("the log of the account is full")]
    Full,
    /// This device is not in the log, or it was taken out.
    #[error("this device is not in the account any more")]
    NotIn,
    /// The log names no way back for this person. Each person has one from the first day.
    #[error("the log names no way back for this person")]
    NoWayBack,
    /// The rules of the log do not take it. The servers would say the same, so it is not sent.
    #[error("the account does not allow this: {0}")]
    Refused(#[from] Refusal),
    /// Each entry is right by itself, and together they are not. Example: a phone goes, and the next key is missing.
    #[error(transparent)]
    NoChange(#[from] BadChange),
    #[error(transparent)]
    TooLong(#[from] TooLong),
    #[error(transparent)]
    Keys(#[from] NoKeys),
    /// The names beside the entry were not sealed. Example: the name of a group was given for a person.
    #[error(transparent)]
    Names(#[from] NoNames),
}

/// What one entry says: the order, and the sealed names of whom it names.
///
/// Example: Anna makes the group "Sales". The order has a number for it, and everybody reads that. The name is sealed for
/// the people of the account and goes beside the entry. The entry signs the hash of it, so nobody can put another name there.
pub(crate) struct Order {
    op: Op,
    names: Option<(SealedNames, Hash48)>,
}

impl Order {
    /// An order with the names of whom it names.
    pub(crate) fn named(
        op: Op,
        names: &EntryNames,
        key: &NamesKey,
        ent: &mut dyn Entropy,
    ) -> Result<Order, NoNames> {
        let names = Some(names.seal(key, &op, ent)?);
        Ok(Order { op, names })
    }

    /// An order whose names were sealed before. Sealed once more, the same names would have other bytes, and then the entry
    /// would be another one.
    pub(super) const fn sealed(op: Op, names: (SealedNames, Hash48)) -> Order {
        Order {
            op,
            names: Some(names),
        }
    }
}

/// An order without names. Most orders name nobody anew.
impl From<Op> for Order {
    fn from(op: Op) -> Order {
        Order { op, names: None }
    }
}

/// A device of the account, with a log that it has read a moment ago.
///
/// Everything that signs an entry takes this, and [`Inside::of`] is the only way to it. What also seals the key of the
/// person takes a [`WithKey`].
///
/// Example: somebody has found Anna's paper and brings his tablet in with it. The tablet waits for two days. On the second
/// day Anna stops it on her laptop. Her phone was asleep since the day before. When it wakes up, the two days are over, and
/// it has not read the stop. If it went by its clock, it would give the tablet her key.
pub struct Inside<'a> {
    /// The team at [`Inside::now`]: what waited until this morning counts.
    pub(super) log: TeamState,
    pub(super) me: &'a OwnDevice,
    /// The time up to which the log is known. No wait ends later than that. It can be some minutes before `signs_at`.
    pub(super) now: Stamp,
    /// The time of this moment. It stands in the entries, and [`arrived`] compares it with the time of the servers.
    signs_at: Stamp,
    /// Whether the end of the log is from this moment.
    end: LogEnd,
    /// The key of the names in this log, when this device has it.
    pub(super) names: Option<&'a NamesKey>,
}

/// How long ago the servers signed the end of the log behind which a device signs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogEnd {
    /// At most ten minutes ago.
    JustNow,
    /// Longer ago. Somebody can be out since, so nobody gets anything behind such an end.
    Older,
}

impl LogEnd {
    /// `None`: the servers are said to have signed it in the future. Such an end counts for nothing.
    fn of(signed: Stamp, now: Stamp) -> Option<LogEnd> {
        if was_just_now(signed, now) {
            Some(LogEnd::JustNow)
        } else if signed < now {
            Some(LogEnd::Older)
        } else {
            None
        }
    }

    /// Behind an older end a device signs only what takes away and counts at once.
    const fn lets(self, order: Gives) -> Result<(), NoEntry> {
        match (self, order) {
            (LogEnd::Older, Gives::Gives) => Err(NoEntry::LogOld),
            (LogEnd::JustNow, Gives::Gives | Gives::Takes) | (LogEnd::Older, Gives::Takes) => {
                Ok(())
            }
        }
    }
}

impl<'a> Inside<'a> {
    /// `now` is the time of this moment, as the servers have signed it ([`Client::time`](crate::Client::time)), and not the
    /// clock of the computer.
    ///
    /// When the servers have signed the end of the log more than ten minutes ago, the device signs only what takes something
    /// away and counts at once, for example a stop. Everything else gives [`NoEntry::LogOld`] when it is signed.
    ///
    /// Example: the servers cannot reach a time server since eleven, so each end says 11:59, for hours. A tablet that somebody
    /// has brought in with Anna's paper waits, and at three Anna says stop. The entry names the one before it, so if the log has
    /// gone on meanwhile, the servers refuse the stop, and the device reads on and signs again.
    ///
    /// # Errors
    ///
    /// Nothing was read of the log, or its end is said to be more than ten minutes ahead ([`NoEntry::LogOld`]).
    pub fn of(read: &TeamLog, me: &'a OwnDevice, now: Stamp) -> Result<Inside<'a>, NoEntry> {
        let signed = read.signed().ok_or(NoEntry::LogOld)?;
        Ok(Inside {
            end: LogEnd::of(signed, now).ok_or(NoEntry::LogOld)?,
            log: read.at(now),
            me,
            now: signed.min(now),
            signs_at: now,
            names: None,
        })
    }

    /// With the names that this device has read, so that new ones can be sealed for the entries.
    ///
    /// A device without the key can do everything else. Example: Anna's laptop has been in the account for a minute, and nobody
    /// has given it the key yet. It lets her tablet in without a name.
    #[must_use]
    pub fn with_names(self, names: &'a Names) -> Inside<'a> {
        // The key of another account would seal a name that nobody here can open.
        let of_this_log = self.log.names_key();
        let names = names.key().filter(|key| Some(key.id()) == of_this_log);
        Inside { names, ..self }
    }

    /// The row of this device in the log.
    pub(super) fn own(&self) -> Result<&Device, NoEntry> {
        self.log
            .device(&self.me.id())
            .filter(|device| device.state.is_active_at(self.now))
            .ok_or(NoEntry::NotIn)
    }

    /// The last entry that this device has read.
    pub(super) fn end(&self) -> Result<Place, NoEntry> {
        let last = self.log.head().ok_or(NoEntry::Empty)?;
        Ok(Place {
            seq: last.seq,
            hash: last.hash,
            restores: self.log.tip().epoch(),
        })
    }

    /// Signs the orders, one entry after the other, behind everything that was read.
    pub(super) fn sign(
        &self,
        orders: Vec<impl Into<Order>>,
        ent: &mut dyn Entropy,
    ) -> Result<Signed, NoEntry> {
        let entries = self.sign_untried(orders, ent)?;
        self.tried(entries)
    }

    /// Asks the rules about entries that stand behind everything that was read.
    pub(super) fn tried(&self, entries: Vec<TeamEntry>) -> Result<Signed, NoEntry> {
        Signed::tried(&self.log, self.end, entries, self.now)
    }

    /// Asks the rules about an order that several people sign: what would happen if it went to the servers now. The log may have
    /// gone on since it was made, and the answer says how it has to go then.
    pub(super) fn if_sent(&self, order: &TeamEntry) -> Result<IfSent, NoEntry> {
        let raw = as_read(order)?;
        // First whether it still counts, and then the signatures and the passkeys. Example: Anna has taken the passkey out of her list
        // that she has used for the order. It helps her more to hear that the account has changed than that this passkey is not in it.
        how_it_goes(&self.log, &raw, self.now)?;
        check_change(&self.log, std::slice::from_ref(&raw), self.now)?;
        let sent = if_sent(&self.log, &proposal(&self.log, &raw)?, self.now)?;
        self.end.lets(sent.gives)?;
        Ok(sent)
    }

    /// Puts an order that several people have signed into an entry of this device, behind everything that was read. Its bytes, the
    /// signatures of all of them and the passkeys stay as they are.
    ///
    /// Example: Anna and Bob have signed that Carol becomes an admin, and meanwhile a trainee was invited. Bob's laptop signs an
    /// entry behind the invitation, with their order in it.
    pub(super) fn carry(
        &self,
        order: &TeamEntry,
        ent: &mut dyn Entropy,
    ) -> Result<Signed, NoEntry> {
        let carried =
            CarriedOrder::read(order.entry.as_bytes()).map_err(|_| Refusal::BadSignature)?;
        let first = carried.signed_first().ok_or(Refusal::BadSignature)?;
        let signatures = SignatureSet::from_bytes(order.signatures.as_bytes())
            .map_err(|_| Refusal::BadSignature)?;
        let mut signers = vec![Cosigner {
            by: first,
            signatures,
        }];
        signers.extend_from_slice(order.cosigners.as_slice());
        let names = carried.says().names;
        let entry = Spot::after(&self.log)?.entry(
            Signer::Device(self.me.id()),
            self.signs_at,
            Op::OrderCarry { order: carried },
            names,
        )?;
        let signatures = signs(&self.me.signing_key()?, &entry, ent)?;
        self.tried(vec![TeamEntry {
            entry: TeamEntryBytes::new(entry).ok_or(TooLong)?,
            signatures: Signatures::new(signatures.as_bytes().to_vec()).ok_or(TooLong)?,
            cosigners: List::new(signers).ok_or(TooLong)?,
            passkeys: order.passkeys.clone(),
            names: order.names.clone(),
        }])
    }

    /// For what gives somebody something without asking the rules: a key, or a signature beside his.
    fn is_read_just_now(&self) -> Result<(), NoEntry> {
        self.end.lets(Gives::Gives)
    }

    /// Signs one order and does not ask the rules yet. It is for an order that other people sign beside this device: with the
    /// first signature alone the rules refuse it, so they are asked each time when somebody has signed it ([`Inside::tried`]).
    pub(super) fn sign_first(
        &self,
        order: impl Into<Order>,
        ent: &mut dyn Entropy,
    ) -> Result<TeamEntry, NoEntry> {
        let mut entries = self.sign_untried(vec![order], ent)?;
        entries.pop().ok_or(NoEntry::from(TooLong))
    }

    fn sign_untried(
        &self,
        orders: Vec<impl Into<Order>>,
        ent: &mut dyn Entropy,
    ) -> Result<Vec<TeamEntry>, NoEntry> {
        let key = self.me.signing_key()?;
        let by = (Signer::Device(self.me.id()), &key);
        sign_all(Spot::after(&self.log)?, by, self.signs_at, orders, ent)
    }

    /// Signs beside somebody who is in no account yet: the entry with which `first` comes in, at the next place of the log and at
    /// this moment. The answer names the place behind which it stands, the time in it, and the signatures.
    ///
    /// The new device makes the same entry from them and signs it itself. An entry with one other byte in it, or at another place,
    /// has no signature of this device.
    pub(super) fn beside(
        &self,
        first: DeviceId,
        joins: Op,
        ent: &mut dyn Entropy,
    ) -> Result<(Place, Stamp, SignatureSet), NoEntry> {
        self.is_read_just_now()?;
        let behind = self.end()?;
        let spot = Spot::behind(self.log.account(), &behind)?;
        // The new device has no key of the names yet, so it comes in without a name, and both sign the same bytes.
        let entry = spot.entry(Signer::Device(first), self.signs_at, joins, None)?;
        let signatures = signs(&self.me.signing_key()?, &entry, ent)?;
        Ok((behind, self.signs_at, signatures))
    }
}

/// The signatures of a key under an entry.
pub(super) fn signs(
    key: &DocumentKey,
    entry: &[u8],
    ent: &mut dyn Entropy,
) -> Result<SignatureSet, NoEntry> {
    let text = canonical_of(entry).ok_or(TooLong)?;
    Ok(key
        .sign(&TEAM_LOG_DOMAIN, text, ent)
        .map_err(NoKeys::from)?)
}

/// A device that is [`Inside`] and has the key of its person. It can do everything that an [`Inside`] can.
///
/// Not every device has that key. Example: Anna's only laptop burned and she lost her paper. Bob, the second owner, lets her
/// new laptop in. Nobody has her key any more, so the new laptop makes the next one, and for that it has to be [`Inside`]
/// without a key.
pub struct WithKey<'a> {
    inside: Inside<'a>,
    /// The newest keys of the person.
    pub(super) person: &'a KeyBundle,
    /// The envelopes that the servers have for her. Empty when this device does not know: then all are made again.
    pub(super) stored: &'a BTreeSet<WrapName>,
}

impl<'a> WithKey<'a> {
    /// See [`Inside::of`]. Here the end of the log is never older than ten minutes: by an older one the key could be sealed to a
    /// device that is out since.
    ///
    /// # Errors
    ///
    /// The servers signed the end of the log more than ten minutes ago ([`NoEntry::LogOld`]).
    pub fn of(
        read: &TeamLog,
        me: &'a OwnDevice,
        person: &'a KeyBundle,
        stored: &'a BTreeSet<WrapName>,
        now: Stamp,
    ) -> Result<WithKey<'a>, NoEntry> {
        let inside = Inside::of(read, me, now)?;
        inside.is_read_just_now()?;
        Ok(WithKey {
            inside,
            person,
            stored,
        })
    }

    /// See [`Inside::with_names`].
    #[must_use]
    pub fn with_names(self, names: &'a Names) -> WithKey<'a> {
        WithKey {
            inside: self.inside.with_names(names),
            ..self
        }
    }
}

impl<'a> Deref for WithKey<'a> {
    type Target = Inside<'a>;

    fn deref(&self) -> &Inside<'a> {
        &self.inside
    }
}

/// Entries that are ready to be sent, and the log as it stands after them.
///
/// The device reads its own entries and applies them to a copy of the log, with the rules that every server and every
/// other device goes by. So it hears of a refusal before it sends anything, and it sees who is in the account
/// afterwards: whoever is, gets the key of the person. Without the copy it would have to know the rules a second time.
/// Example: a new paper that one device made alone waits for 30 days, and until then both papers have to open the
/// account.
pub(crate) struct Signed {
    pub(crate) entries: Vec<TeamEntry>,
    pub(crate) after: TeamState,
}

impl Signed {
    /// Signs orders behind `log`. Whoever calls it has read the log just now.
    pub(crate) fn behind(
        log: &TeamState,
        by: (Signer, &DocumentKey),
        now: Stamp,
        orders: Vec<impl Into<Order>>,
        ent: &mut dyn Entropy,
    ) -> Result<Signed, NoEntry> {
        let entries = sign_all(Spot::after(log)?, by, now, orders, ent)?;
        Signed::tried(log, LogEnd::JustNow, entries, now)
    }

    /// The same for one order that needs a second signature. The device `beside` signs the same bytes as `by`.
    ///
    /// Example: a mail server comes into the account. Its first entry is signed with a new key that nobody knows, and the
    /// laptop that has invited it signs beside it. Without the laptop the rules refuse the entry here, before it is sent.
    pub(super) fn with_another(
        log: &TeamState,
        by: (Signer, &DocumentKey),
        beside: (DeviceId, &DocumentKey),
        now: Stamp,
        order: impl Into<Order>,
        ent: &mut dyn Entropy,
    ) -> Result<Signed, NoEntry> {
        let mut entries = sign_all(Spot::after(log)?, by, now, vec![order], ent)?;
        for entry in &mut entries {
            *entry = signed_beside(entry, beside, ent)?;
        }
        Signed::tried(log, LogEnd::JustNow, entries, now)
    }

    /// The entries, when the rules take them behind `log`. There is no other way to a [`Signed`]: nothing is sent that
    /// was not read here as everybody else reads it.
    ///
    /// Behind an older end each of them has to be one that only takes away and counts at once. Which ones these are is said in one
    /// place for the servers and for the devices ([`Admitted::gives`](azlin_teamlog::Admitted::gives)).
    pub(super) fn tried(
        log: &TeamState,
        end: LogEnd,
        entries: Vec<TeamEntry>,
        now: Stamp,
    ) -> Result<Signed, NoEntry> {
        let raw = entries
            .iter()
            .map(as_read)
            .collect::<Result<Vec<RawEntry>, Refusal>>()?;
        stands_next(log, &raw)?;
        check_change(log, &raw, now)?;
        let mut after = log.clone();
        for entry in &raw {
            let admitted = admit(&after, &proposal(&after, entry)?, now)?;
            end.lets(admitted.gives())?;
            if !apply(&mut after, admitted).applied {
                // `admit` and `apply` disagree. The key must not be sealed for a log that nobody will have.
                let why = "an entry that was let in changes nothing";
                return Err(Refusal::Invalid(Invalid::StateDamaged(why)).into());
            }
        }
        Ok(Signed { entries, after })
    }
}

/// The entry with its signatures and passkeys checked, as every server and every other device checks them.
fn proposal(log: &TeamState, entry: &RawEntry) -> Result<Proposal, Refusal> {
    let checks = document_verifier();
    let trusted = TrustedKeys::none().with_passkeys_of(PasskeyParty::of_our_apps());
    verify_signatures(log, entry, &checks, &trusted, &EntryCodec)
}

/// Whether the first of these entries stands directly behind the end of the log.
///
/// The rules ask that too, but they look at the signatures and the passkeys first. Example: Anna has signed an order on her laptop, and before she confirms
/// it, she takes that passkey out of the list on her phone. The rules would say "this passkey is not in the list". It helps her more to hear that the
/// account has changed: the order is made again, and another passkey of hers confirms it.
fn stands_next(log: &TeamState, entries: &[RawEntry]) -> Result<(), Refusal> {
    // The first entry of an account and an entry of another account are for the rules, and so is a log with no place left.
    let (Some(first), Some(last)) = (entries.first(), log.head()) else {
        return Ok(());
    };
    let Some(expected) = log.tip().next_seq() else {
        return Ok(());
    };
    if first.account != log.account() {
        return Ok(());
    }
    if first.seq != expected {
        let got = first.seq;
        return Err(Refusal::Chain(ChainRefusal::Gap { expected, got }));
    }
    if first.prev != last.hash {
        return Err(Refusal::Chain(ChainRefusal::WrongPrev {
            expected: last.hash,
            got: first.prev,
        }));
    }
    Ok(())
}

/// The entry with one more signature: this device signs the same bytes as everybody who has signed before.
pub(super) fn signed_beside(
    entry: &TeamEntry,
    beside: (DeviceId, &DocumentKey),
    ent: &mut dyn Entropy,
) -> Result<TeamEntry, NoEntry> {
    let (device, key) = beside;
    let mut cosigners = entry.cosigners.as_slice().to_vec();
    cosigners.push(Cosigner {
        by: CosignedBy::Device { device },
        signatures: signs(key, entry.entry.as_bytes(), ent)?,
    });
    Ok(TeamEntry {
        cosigners: List::new(cosigners).ok_or(TooLong)?,
        ..entry.clone()
    })
}

/// An entry that was just signed, as whoever gets it reads it.
fn as_read(entry: &TeamEntry) -> Result<RawEntry, Refusal> {
    let cosigners = entry.cosigners.as_slice().iter();
    read_entry(SentEntry {
        entry: entry.entry.as_bytes().to_vec(),
        signatures: entry.signatures.as_bytes().to_vec(),
        cosigners: cosigners
            .map(|cosigner| (cosigner.by, cosigner.signatures.as_bytes().to_vec()))
            .collect(),
        passkeys: entry.passkeys.as_slice().to_vec(),
        names: match &entry.names {
            Setting::Is(sealed) => Some(sealed.as_bytes().to_vec()),
            Setting::Unset => None,
        },
    })
    .map_err(|_| Refusal::BadSignature)
}

/// The place of the next entry.
pub(super) struct Spot {
    account: AccountId,
    seq: ChainSeq,
    prev: Hash48,
    epoch: RestoreEpoch,
}

impl Spot {
    /// The first place of a new log. `after` is the newest restore of the storage: every entry names the one after which it was
    /// written, and the first entry of a new account does too.
    pub(super) const fn first(account: AccountId, after: RestoreEpoch) -> Spot {
        Spot {
            account,
            seq: ChainSeq::MIN,
            prev: Hash48::ZERO,
            epoch: after,
        }
    }

    /// The place behind `last`, for a device that cannot read the log yet.
    pub(super) fn behind(account: AccountId, last: &Place) -> Result<Spot, NoEntry> {
        Ok(Spot {
            account,
            seq: last.seq.next().ok_or(NoEntry::Full)?,
            prev: last.hash,
            epoch: last.restores,
        })
    }

    fn after(log: &TeamState) -> Result<Spot, NoEntry> {
        Ok(Spot {
            account: log.account(),
            seq: log.tip().next_seq().ok_or(NoEntry::Full)?,
            prev: log.head().ok_or(NoEntry::Empty)?.hash,
            epoch: log.tip().epoch(),
        })
    }

    /// The bytes that are signed for an order at this place. `names` is the hash of the sealed names beside it.
    pub(super) fn entry(
        &self,
        signer: Signer,
        at: Stamp,
        op: Op,
        names: Option<Hash48>,
    ) -> Result<Vec<u8>, TooLong> {
        entry_bytes(&DecodedEntry {
            account: self.account,
            seq: self.seq,
            prev: self.prev,
            at,
            epoch: self.epoch,
            signer,
            op,
            names,
        })
    }
}

/// Signs the orders. Each entry names the hash of the one before it.
pub(super) fn sign_all(
    mut spot: Spot,
    by: (Signer, &DocumentKey),
    at: Stamp,
    orders: Vec<impl Into<Order>>,
    ent: &mut dyn Entropy,
) -> Result<Vec<TeamEntry>, NoEntry> {
    let (signer, key) = by;
    let mut signed = Vec::with_capacity(orders.len());
    for order in orders {
        let Order { op, names } = order.into();
        let (sealed, hash) = names.unzip();
        let entry = spot.entry(signer, at, op, hash)?;
        let signatures = signs(key, &entry, ent)?;
        spot.seq = spot.seq.next().ok_or(NoEntry::Full)?;
        spot.prev = entry_hash(&entry);
        signed.push(TeamEntry {
            entry: TeamEntryBytes::new(entry).ok_or(TooLong)?,
            signatures: Signatures::new(signatures.as_bytes().to_vec()).ok_or(TooLong)?,
            cosigners: List::new(Vec::new()).ok_or(TooLong)?,
            passkeys: List::new(Vec::new()).ok_or(TooLong)?,
            names: sealed.map_or(Setting::Unset, Setting::Is),
        });
    }
    Ok(signed)
}

/// Whether an entry that this device sent is in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// It was read back, under a head that the servers signed. Now the screen says "locked".
    InTheLog,
    /// Not read so far. The screen says "the server has not confirmed it".
    NotYet,
    /// Another entry stands at its place, or the server named one that this device did not send. The server is
    /// wrong or was broken into, and the phone is not locked.
    NotThere,
}

/// What the log says about the entry `mine` that a server says it took at `said`.
///
/// `mine` is the hash of the entry that this device has sent. When that one carries an order, the order has another hash.
///
/// `read` is what this device has read of the log. It holds only entries that stand under a signed head: an entry that
/// a server merely answers with is not in it.
#[must_use]
pub fn shown(mine: &Hash48, said: &Place, read: &impl ReadList) -> Shown {
    if said.hash != *mine {
        return Shown::NotThere;
    }
    match said.fits(read) {
        Fits::Same => Shown::InTheLog,
        Fits::NotReadYet | Fits::NotKnown => Shown::NotYet,
        Fits::OtherHash | Fits::LostWithRestore => Shown::NotThere,
    }
}

/// How long an entry may take from the device into the log before the person is told.
pub const IN_TIME: Span = Span::minutes(10);

/// When an entry came into the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrived {
    InTime,
    /// So much later. What the phone signed in between counts, and the screen says so.
    Late(Span),
}

/// Compares the time at which a device sent a removal with the time that the servers wrote beside it.
///
/// Example: Anna locks her phone at 14:02, and the log says 16:30. For two and a half hours somebody kept her order
/// back, and whoever has the phone could work. Both times are the servers' signed time, so a wrong clock on the wall
/// changes nothing.
#[must_use]
pub fn arrived(sent: Stamp, stamped: Stamp) -> Arrived {
    match stamped.elapsed_since(sent) {
        Some(late) if late > IN_TIME => Arrived::Late(late),
        Some(_) | None => Arrived::InTime,
    }
}

#[cfg(test)]
#[path = "entry_test.rs"]
mod tests;
