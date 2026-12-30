//! One account whose log is read twice.
//!
//! The first reading is the one of the servers: `verify_signatures`, `admit`, `apply`. The second is the one of
//! a device that believes no server and replays the entries itself. After each entry both have to say the same:
//! the same state, or the same refusal at the same place. A story that finds a difference stops there.
//!
//! Time passes only with [`Account::passes`]. What waits and is due counts from then on, without a new entry.

use azlin_keys::strong::names::NamesKey;
use azlin_policy::Policy as Rules;
use azlin_regbase::{CosignedBy, Place};
use azlin_seams::{AccountId, DeviceId, Epoch, Hash48, MemberId, Secret, SetVerifier, Span, Stamp};
use azlin_teamlog::{
    account_number, admit, apply, apply_stored, entry_bytes, entry_hash, replay, settle,
    verify_signatures, AccountRandom, AppName, Audience, DecodedEntry, DeviceState, Effects,
    EntryCodec, Op, OpName, RawEntry, Refusal, Signer, Subject, TeamState, TrustedKeys, Which,
    Wipe,
};
use azul_crypto::Policy;

use crate::people::{party, Device, Dice, HasKey, Keys, Passkey, Signs};
use crate::Fault;

/// The day on which every story begins, in seconds since 1970.
const FIRST_DAY: Stamp = Stamp::from_secs(1_800_000_000);

/// An order that somebody is about to sign.
pub struct Draft<'a> {
    signer: Signer,
    key: &'a dyn HasKey,
    order: Op,
    helpers: Vec<&'a dyn Signs>,
    fingers: Vec<&'a Passkey>,
    signed_at: SignedAt,
}

/// What the clock of the signer says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignedAt {
    /// The same as the clock of the servers.
    Now,
    /// Something else.
    Its(Stamp),
}

impl<'a> Draft<'a> {
    /// An order and who signs it.
    #[must_use]
    pub fn new(signer: &'a dyn Signs, order: Op) -> Draft<'a> {
        Draft::in_the_name_of(signer_of(signer.by()), signer, order)
    }

    /// An order with this name under it, signed with this key. Whether the two belong together is what the
    /// log has to find out.
    #[must_use]
    pub fn in_the_name_of(signer: Signer, key: &'a dyn HasKey, order: Op) -> Draft<'a> {
        Draft {
            signer,
            key,
            order,
            helpers: Vec::new(),
            fingers: Vec::new(),
            signed_at: SignedAt::Now,
        }
    }

    /// Somebody signs along.
    #[must_use]
    pub fn with(mut self, helper: &'a dyn Signs) -> Draft<'a> {
        self.helpers.push(helper);
        self
    }

    /// A person says yes with this passkey.
    #[must_use]
    pub fn seen_by(mut self, passkey: &'a Passkey) -> Draft<'a> {
        self.fingers.push(passkey);
        self
    }

    /// The clock of the signer says another time than the servers.
    #[must_use]
    pub fn signed_at(mut self, at: Stamp) -> Draft<'a> {
        self.signed_at = SignedAt::Its(at);
        self
    }
}

/// An entry that is in the log now.
pub struct Sent {
    /// Its place. A `stop` names it.
    pub place: Place,
    /// What it changed, and who hears of it.
    pub effects: Effects,
}

impl Sent {
    /// The order that ends this one while it waits.
    #[must_use]
    pub const fn stop(&self) -> Op {
        Op::Stop { entry: self.place }
    }
}

/// The account.
pub struct Account {
    /// The state as the servers have it.
    state: TeamState,
    /// The state of a device that reads each entry and checks it itself.
    reader: TeamState,
    log: Vec<(RawEntry, Stamp)>,
    now: Stamp,
    trusted: TrustedKeys,
    dice: Dice,
}

impl Account {
    /// Opens an account: its first entry, signed by the first device. The rules of the account stand in it.
    pub fn open(
        policy: Rules,
        owner: MemberId,
        person: &Keys,
        mut dice: Dice,
        trusted: TrustedKeys,
    ) -> Result<(Account, Device), Fault> {
        let device = Device::draw(owner, &mut dice)?;
        let random = AccountRandom::draw(dice.entropy()).map_err(Fault::at("drawing a number"))?;
        let number = account_number(device.keys.public.signer(), &random);
        let names_key = Secret::generate(dice.entropy()).map_err(Fault::at("drawing a key"))?;
        let names_key = NamesKey::of(&number, names_key).id();
        let mut account = Account {
            state: TeamState::empty(number),
            reader: TeamState::empty(number),
            log: Vec::new(),
            now: FIRST_DAY,
            trusted: trusted.with_passkeys_of(party()),
            dice,
        };
        let first = Op::Genesis {
            owner,
            device: device.id,
            member_keys: person.public.clone(),
            device_keys: device.keys.public.clone(),
            random,
            policy,
            names_key,
        };
        account.takes("the first entry", Draft::new(&device, first))?;
        Ok((account, device))
    }

    /// The number of the account.
    #[must_use]
    pub fn number(&self) -> AccountId {
        self.state.account()
    }

    /// The state as the servers have it.
    #[must_use]
    pub const fn state(&self) -> &TeamState {
        &self.state
    }

    /// The entries and the time that the servers wrote beside each.
    #[must_use]
    pub fn log(&self) -> &[(RawEntry, Stamp)] {
        &self.log
    }

    /// The clock of the servers.
    #[must_use]
    pub const fn now(&self) -> Stamp {
        self.now
    }

    /// The random bytes of this story.
    pub fn dice(&mut self) -> &mut Dice {
        &mut self.dice
    }

    /// Time passes, and nobody writes an entry.
    pub fn passes(&mut self, time: Span) -> Result<Effects, Fault> {
        self.now = self
            .now
            .checked_add(time)
            .ok_or_else(|| Fault::new("the end of time"))?;
        let effects = settle(&mut self.state, self.now);
        if effects != settle(&mut self.reader, self.now) {
            return Err(Fault::new(
                "time passed, and two readers saw two things happen",
            ));
        }
        self.both_read_the_same("time passed")?;
        Ok(effects)
    }

    /// Writes and signs an entry for the next free place of the log.
    pub fn signed(&mut self, draft: &Draft<'_>) -> Result<RawEntry, Fault> {
        let tip = self.state.tip();
        let entry = DecodedEntry {
            account: self.state.account(),
            seq: tip
                .next_seq()
                .ok_or_else(|| Fault::new("the log is full"))?,
            prev: self.state.head().map_or(Hash48::ZERO, |head| head.hash),
            at: match draft.signed_at {
                SignedAt::Now => self.now,
                SignedAt::Its(at) => at,
            },
            epoch: tip.epoch(),
            signer: draft.signer,
            op: draft.order.clone(),
            names: None,
        };
        self.sign_as(&entry, draft)
    }

    /// Signs exactly this entry, wherever it says that it stands.
    pub fn sign_as(&mut self, entry: &DecodedEntry, draft: &Draft<'_>) -> Result<RawEntry, Fault> {
        let preimage = entry_bytes(entry).map_err(Fault::at("the bytes of an entry"))?;
        let hash = entry_hash(&preimage);
        let sig = draft.key.sign(&preimage, &mut self.dice)?;
        let mut cosigs = Vec::new();
        for helper in &draft.helpers {
            cosigs.push((helper.by(), helper.sign(&preimage, &mut self.dice)?));
        }
        let passkeys = draft
            .fingers
            .iter()
            .map(|passkey| passkey.yes(&hash))
            .collect::<Result<_, Fault>>()?;
        Ok(RawEntry {
            account: entry.account,
            seq: entry.seq,
            prev: entry.prev,
            hash,
            at: entry.at,
            epoch: entry.epoch,
            signer: entry.signer,
            op: entry.op.clone(),
            sig,
            cosigs,
            passkeys,
            preimage,
            names: entry.names,
            sealed: None,
        })
    }

    /// Hands an entry to the servers and to the device that reads along.
    ///
    /// # Errors
    ///
    /// The two do not say the same. What the log says about the entry is in the answer.
    pub fn offer(&mut self, what: &str, entry: RawEntry) -> Result<Result<Sent, Refusal>, Fault> {
        let read = replay(
            self.reader.clone(),
            std::slice::from_ref(&entry),
            &verifier(),
            &self.trusted,
            &EntryCodec,
            &[self.now],
            self.now,
        );
        let taken = verify_signatures(&self.state, &entry, &verifier(), &self.trusted, &EntryCodec)
            .and_then(|proposal| admit(&self.state, &proposal, self.now));
        match (taken, read) {
            (Ok(admitted), Ok(reader)) => {
                let effects = apply(&mut self.state, admitted);
                if !effects.applied {
                    return Err(Fault(format!("{what}: admitted, and then not applied")));
                }
                self.reader = reader;
                let place = Place {
                    seq: entry.seq,
                    hash: entry.hash,
                    restores: entry.epoch,
                };
                self.log.push((entry, self.now));
                self.both_read_the_same(what)?;
                Ok(Ok(Sent { place, effects }))
            }
            (Err(why), Err((_, said))) if why == said => Ok(Err(why)),
            (servers, device) => Err(Fault(format!(
                "{what}: the servers say {:?} and a device that reads the log says {:?}",
                servers.map(|_| "yes"),
                device.map(|_| "yes")
            ))),
        }
    }

    /// Somebody sends an order, and the log says yes or no.
    pub fn send(&mut self, what: &str, draft: Draft<'_>) -> Result<Result<Sent, Refusal>, Fault> {
        let entry = self.signed(&draft)?;
        self.offer(what, entry)
    }

    /// Somebody sends an order, and the log takes it.
    ///
    /// # Errors
    ///
    /// It does not.
    pub fn takes(&mut self, what: &str, draft: Draft<'_>) -> Result<Sent, Fault> {
        self.send(what, draft)?
            .map_err(|why| Fault(format!("{what}: refused ({why}), and it should count")))
    }

    /// Somebody sends an order, and the log refuses it. The state stays as it was.
    ///
    /// # Errors
    ///
    /// The order was taken.
    pub fn refuses(&mut self, what: &str, draft: Draft<'_>) -> Result<Refusal, Fault> {
        let before = self.state.clone();
        match self.send(what, draft)? {
            Ok(sent) => Err(Fault(format!(
                "{what}: taken at place {}, and it should be refused",
                sent.place.seq
            ))),
            Err(_) if self.state != before => {
                Err(Fault(format!("{what}: refused, and it changed the state")))
            }
            Err(why) => Ok(why),
        }
    }

    /// Whether an order would be taken now. The log stays as it is.
    pub fn would_take(&mut self, draft: &Draft<'_>) -> Result<Result<(), Refusal>, Fault> {
        let entry = self.signed(draft)?;
        Ok(
            verify_signatures(&self.state, &entry, &verifier(), &self.trusted, &EntryCodec)
                .and_then(|proposal| admit(&self.state, &proposal, self.now))
                .map(|_| ()),
        )
    }

    /// Whether what this device signs counts now. It tries a harmless order, a note of an app.
    pub fn works(&mut self, device: &Device) -> Result<bool, Fault> {
        let name = AppName::new("tasks").map_err(Fault::at("the name of an app"))?;
        let note = Op::App {
            name,
            body: b"milk".to_vec(),
        };
        let says = self.state.device_is_active_at(&device.id, self.now);
        let signs = self.would_take(&Draft::new(device, note))?.is_ok();
        // A guest signs no order of an app, and somebody who was taken out has devices that are out too. So a
        // device that signs is one that the state calls active, and never the other way round.
        if signs && !says {
            return Err(Fault::new("a device signs that the state calls not active"));
        }
        Ok(signs)
    }

    /// Whether the way back that these keys belong to counts now: whether it could throw out a device.
    pub fn way_counts(&mut self, way: &dyn Signs, device: &Device) -> Result<bool, Fault> {
        let out = remove_one(device.id);
        Ok(self.would_take(&Draft::new(way, out))?.is_ok())
    }

    /// Whether this way back signs no order but a stop now, and the refusal says that it ends this long after now.
    pub fn is_barred(
        &mut self,
        way: &dyn Signs,
        device: &Device,
        left: Span,
    ) -> Result<bool, Fault> {
        let ends = self
            .now
            .checked_add(left)
            .ok_or_else(|| Fault::new("the end of time"))?;
        let says = self.would_take(&Draft::new(way, remove_one(device.id)))?;
        Ok(says == Err(Refusal::WayIsBarred { until: ends }))
    }

    /// Whether an entry waits and does not count yet.
    #[must_use]
    pub fn waits(&self, sent: &Sent) -> bool {
        self.state.waiting().any(|row| row.place == sent.place)
    }

    /// Whether an entry with this order waits, and counts this long after now.
    ///
    /// # Errors
    ///
    /// It does not wait, or it counts at another time.
    pub fn waits_until(&self, sent: &Sent, order: OpName, wait: Span) -> Result<(), Fault> {
        let ends = self
            .now
            .checked_add(wait)
            .ok_or_else(|| Fault::new("the end of time"))?;
        let row = self
            .state
            .waiting()
            .find(|row| row.place == sent.place)
            .ok_or_else(|| Fault(format!("the {order} should wait, and it does not")))?;
        if row.order.name() == order && row.counts_from == ends {
            Ok(())
        } else {
            Err(Fault(format!(
                "the {} counts from {} on, and it should be the {order} from {}",
                row.order.name(),
                row.counts_from.as_secs(),
                ends.as_secs()
            )))
        }
    }

    /// Whether the log has no place for this device: it never came in, or it was taken out.
    #[must_use]
    pub fn is_out(&self, device: &Device) -> bool {
        self.state
            .device(&device.id)
            .is_none_or(|row| match row.state {
                DeviceState::Revoked => true,
                DeviceState::Active | DeviceState::Pending { .. } => false,
            })
    }

    /// The number of the set of ways that counts now.
    #[must_use]
    pub fn set_that_counts(&self, member: &MemberId) -> Option<Epoch> {
        let set = self.state.member(member)?.recovery.as_ref()?;
        Some(set.number)
    }

    /// A device that was asleep since the first day wakes up and reads the whole log at once. It has to know
    /// the same as everybody else.
    pub fn a_sleeper_reads_the_same(&self) -> Result<(), Fault> {
        let entries: Vec<RawEntry> = self.log.iter().map(|(entry, _)| entry.clone()).collect();
        let stamps: Vec<Stamp> = self.log.iter().map(|(_, at)| *at).collect();
        let mut read = replay(
            TeamState::empty(self.state.account()),
            &entries,
            &verifier(),
            &self.trusted,
            &EntryCodec,
            &stamps,
            self.now,
        )
        .map_err(Fault::at("reading the log from the first entry"))?;
        settle(&mut read, self.now);
        if read == self.state {
            Ok(())
        } else {
            Err(Fault::new(
                "a device that slept reads another state out of the same log",
            ))
        }
    }

    /// The storage was set back to a copy, and the account goes on from there: only the first `kept` entries of
    /// the log are left, and the clock goes on from now. `follows` hands the signed record of the restore to a
    /// state, so that new entries stand in the history after it.
    ///
    /// It returns the entries that the storage has lost. A device that wrote one of them still has it.
    pub fn is_set_back(
        &mut self,
        kept: usize,
        follows: impl Fn(&mut TeamState) -> Result<(), Fault>,
    ) -> Result<Vec<(RawEntry, Stamp)>, Fault> {
        if kept == 0 || kept > self.log.len() {
            return Err(Fault(format!("a copy with {kept} entries of this log")));
        }
        let lost = self.log.split_off(kept);
        let mut state = TeamState::empty(self.state.account());
        for (entry, stamp) in &self.log {
            apply_stored(&mut state, entry, *stamp)
                .map_err(Fault::at("reading an entry of the copy"))?;
        }
        follows(&mut state)?;
        settle(&mut state, self.now);
        self.reader = state.clone();
        self.state = state;
        Ok(lost)
    }

    fn both_read_the_same(&self, what: &str) -> Result<(), Fault> {
        if self.state == self.reader && self.state.state_hash() == self.reader.state_hash() {
            Ok(())
        } else {
            Err(Fault(format!(
                "{what}: the servers and a device that reads the log have two states"
            )))
        }
    }
}

/// The check of signatures that every program has.
#[must_use]
pub fn verifier() -> SetVerifier {
    SetVerifier::new(Policy::strongest())
}

/// The name of a signer, from the name under which he signs along.
#[must_use]
pub const fn signer_of(by: CosignedBy) -> Signer {
    match by {
        CosignedBy::Device { device } => Signer::Device(device),
        CosignedBy::Recovery { member, way } => Signer::Recovery { member, way },
    }
}

/// The order that takes out one device and leaves its files.
#[must_use]
pub const fn remove_one(device: DeviceId) -> Op {
    Op::DeviceRemove {
        which: Which::One { device },
        wipe: Wipe::Keep,
    }
}

/// The order that takes out every device of a person.
#[must_use]
pub const fn remove_all(member: MemberId) -> Op {
    Op::DeviceRemove {
        which: Which::All { member },
        wipe: Wipe::Keep,
    }
}

/// The order that lets a device in.
#[must_use]
pub fn add(device: &Device) -> Op {
    Op::DeviceAdd {
        member: device.of,
        device: device.id,
        keys: device.keys.public.clone(),
        note: None,
    }
}

/// Whether everybody who has to hear of an entry does: all admins and every device of the person that it is
/// about.
pub fn is_told(sent: &Sent, order: OpName, about: &Subject) -> Result<(), Fault> {
    let told = sent.effects.notices.iter().any(|notice| {
        notice.op == order && notice.subject == *about && notice.audience == Audience::Both
    });
    if told {
        Ok(())
    } else {
        Err(Fault(format!(
            "nobody hears of the {order} at place {}: {:?}",
            sent.place.seq, sent.effects.notices
        )))
    }
}
