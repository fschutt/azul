//! The member list of a space, for a guest: he may not read the team log of the company that the space belongs to
//! (planning/architecture.md section 5.12 "Guests").
//!
//! Carol is a guest in a folder of Alice's company. Before her computer takes a file of Bob's, it has to know that Bob
//! may write there, and that says the member list. Whoever has the team log of the company checks each entry of that
//! list with [`admit`]. Carol does the same with the same rules. Only the answers about the team are other ones: they
//! come from proofs ([`OtherTeam`]) and not from the log.
//!
//! ## What a proof answers
//!
//! - Whose device signed the entry, and with which key.
//! - Whether both were still there. The device is looked up at the place of the team log that the entry names, or at a
//!   higher one that an earlier entry names, and by the time of the entry as well. So somebody who was taken out signs
//!   with no old place.
//! - What he was in the company, and that he was in a group.
//! - At the end of a wait: whether he was still there, and whoever gets a right by the order too.
//!
//! ## What Carol takes on trust
//!
//! The servers have taken the entry, and every member checks it again with the team log. For what only they can know,
//! the answers here are the ones that stop no list:
//!
//! - The rules of the company: whether it lets guests in, how many administrators an order needs and how many there are,
//!   which kind of space somebody makes.
//! - A passkey that lies beside an order is one of the person's list, and when two people had to sign, both have used
//!   theirs. So an order counts at once when there is one, and after its wait when there is none.
//! - Since when somebody is in a group, and that nobody left it while an order waited that gives the group a right.
//!   Rows have no time for it.
//! - That a group exists that gets a right. When an order of an administrator would not count only because a group
//!   manages the space already, that is "not known" and no alarm, for the group can be gone.
//! - What the grant of another guest says about that guest's own account.
//!
//! ## What nobody has shown
//!
//! That is no "no". The answer is then a list of questions ([`NotTaken::Ask`]), and the entry is read again afterwards.
//! When the questions were asked and the proofs still do not say it, the entry stays "not known"
//! ([`NotTaken::NotShown`]). It is no alarm, for a server can have left something out by a fault.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use azlin_chain::{ChainRefusal, Restores};
use azlin_keys::{DirectoryError, StrongKey};
use azlin_known::{Read, Why};
use azlin_policy::{ExternalSharing, Policy};
use azlin_regbase::{Fits, PasskeyProof, Place, SignerPublic};
use azlin_seams::{
    AccountId, AccountKind, AccountRole, ChainSeq, DeviceDirectory, DeviceId, GroupId, Hash48,
    MemberId, MemberKind, SignatureVerifier, Stamp, UnixTime, VerifyAt, VerifyKey,
};
use azlin_teamlog::TeamState;

use crate::admit::{
    admit, caps_of, AccountView, GuestSays, PersonSays, SignerFacts, SignerThen, SpaceRefusal,
    StampsBy, Standing, TakenOut,
};
use crate::apply::apply;
use crate::grant::Grantee;
use crate::guests::{Belongs, InGroup, Moment, OtherTeam, Stood, ToAsk, Whose};
use crate::keep::HistoryDays;
use crate::kind::SpaceKind;
use crate::ops::{GrantTo, SpaceOp};
use crate::proposal::{verify_entry, SpaceEntry, SpaceProposal};
use crate::state::{Actor, SpaceState};
use crate::waits::{came_before, settle};
use crate::writers::highest_places;

/// What a guest has to check a member list with.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `take_by_proofs`, `settle_by_proofs`.
#[derive(Clone, Copy, Debug)]
pub struct ByProofs<'a> {
    /// The team logs that he may read: that of his own account.
    pub logs: &'a [&'a TeamState],
    /// What proofs have shown of the other accounts. The one of the space is among them.
    pub others: &'a [&'a dyn OtherTeam],
    /// The signed restores that he has read.
    pub restores: &'a Restores,
    /// The time that the metadata group has signed for him, for the hold of a new device.
    pub now: UnixTime,
}

/// Why an entry of a member list was not taken. The list is as it was before.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `take_by_proofs`, `settle_by_proofs`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotTaken {
    /// It does not count. The servers take no such entry, so this is an alarm.
    #[error(transparent)]
    Refused(#[from] SpaceRefusal),
    /// These questions come first. Then the entry is read again.
    #[error("{} questions have to be asked first", .0.len())]
    Ask(BTreeSet<ToAsk>),
    /// Everything was asked, and the proofs do not say whether he had the right.
    #[error("nobody has shown that whoever signed the entry had the right to")]
    NotShown,
}

fn ask(question: ToAsk) -> NotTaken {
    NotTaken::Ask(BTreeSet::from([question]))
}

/// Somebody of another account, as the order names him that lets him into a space.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `guest_let_in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LetIn {
    /// His account, and he in it.
    pub who: Actor,
    /// The hash of the first entry of the team log of his account. A manager has signed it, so what a server shows of that
    /// account has to lead back to it.
    pub first_entry: Hash48,
    /// How far the manager had read that log.
    pub log: Place,
}

/// The guest whom this order lets in, or whose right it changes. `None`: it is about nobody of another account, or it takes
/// a right away.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: a device that reads a member list, so that it knows with which entry the log of his account begins.
#[must_use]
pub fn guest_let_in(op: &SpaceOp) -> Option<LetIn> {
    match op {
        SpaceOp::Grant {
            to:
                GrantTo::Guest {
                    account,
                    member,
                    first_entry,
                    log,
                },
            ..
        } => Some(LetIn {
            who: Actor {
                account: *account,
                member: *member,
            },
            first_entry: *first_entry,
            log: *log,
        }),
        SpaceOp::Grant { .. }
        | SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => None,
    }
}

/// The times of the two signed heads that a guest goes by.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `settle_by_proofs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadsOf {
    /// When the head of the member list was signed.
    pub list: Stamp,
    /// When the newest head of the team log was signed that came with a proof about the account of the space.
    pub team: Stamp,
}

/// Whoever signed an entry.
struct Signer {
    actor: Actor,
    kind: MemberKind,
    key: SignerPublic,
}

/// The one key with which an entry is checked. Whoever signed along is not looked at: how many it takes only the
/// company knows.
struct OneKey<'a> {
    device: DeviceId,
    key: &'a SignerPublic,
}

impl DeviceDirectory for OneKey<'_> {
    /// The first half of the bundle alone. No entry counts by it.
    fn verify_key(&self, device: &DeviceId, _: VerifyAt) -> Result<VerifyKey, DirectoryError> {
        if *device != self.device {
            return Err(DirectoryError::Unknown);
        }
        let classic = self.key.keys().first_chunk::<32>();
        let classic = classic.ok_or(DirectoryError::Unavailable)?;
        Ok(VerifyKey::from_bytes(*classic))
    }

    fn strong_key(&self, device: &DeviceId, _: VerifyAt) -> Result<StrongKey, DirectoryError> {
        if *device == self.device {
            Ok(StrongKey::Bundle(self.key.keys().to_vec()))
        } else {
            Err(DirectoryError::Unknown)
        }
    }
}

impl<'a> ByProofs<'a> {
    fn log(&self, account: AccountId) -> Option<&'a TeamState> {
        let mut logs = self.logs.iter().copied();
        logs.find(|team| team.account() == account)
    }

    fn other(&self, account: AccountId) -> Option<&'a dyn OtherTeam> {
        let mut others = self.others.iter().copied();
        others.find(|other| other.account() == account)
    }

    /// Whose device it is in this account, for something that it signed at `at`. [`Read::NotThere`]: the account has no
    /// such device.
    fn in_account(&self, account: AccountId, device: &DeviceId, at: Stamp) -> Read<Signer> {
        let signer = |member, kind, key| Signer {
            actor: Actor { account, member },
            kind,
            key,
        };
        if let Some(team) = self.log(account) {
            let row = team.device(device);
            let found = row.and_then(|row| Some((row, team.member(&row.member)?)));
            return match found {
                Some((row, member)) => {
                    let key = row.keys.signer().clone();
                    Read::Known(signer(row.member, member.kind, key))
                }
                None => Read::NotThere,
            };
        }
        let Some(other) = self.other(account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        match other.whose(device, at) {
            Read::Known(Whose { member, kind, key }) => Read::Known(signer(member, kind, key)),
            Read::NotThere => Read::NotThere,
            Read::NotKnown(why) => Read::NotKnown(why),
        }
    }

    /// Who signed the next entry of this list, with the entry after the check of the signature.
    ///
    /// A device draws its number itself, so two accounts can have the same one. The account of the space comes first, and
    /// the key decides. Example: Carol's phone has the number of Anna's laptop. When Carol leaves the folder, Anna's key
    /// does not fit the entry, and Carol's does.
    fn signer_of(
        &self,
        entry: &SpaceEntry,
        list: &SpaceState,
        at: Stamp,
        signatures: &dyn SignatureVerifier,
    ) -> Result<(Signer, SpaceProposal), NotTaken> {
        let mut accounts = vec![list.account()];
        accounts.extend(self.guests_of(list));
        self.whose_key_fits(&accounts, entry, list.account(), at, signatures)
    }

    /// The accounts beside the one of the space of which somebody can have signed an entry of the list: a guest signs when
    /// he leaves, and when he manages the space.
    fn guests_of(&self, list: &SpaceState) -> BTreeSet<AccountId> {
        let guests = list.grants().filter_map(|grant| match grant.grantee {
            Grantee::External { account, .. } => Some(account),
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => None,
        });
        let logs = self.logs.iter().map(|team| team.account());
        let others = self.others.iter().map(|other| other.account());
        let all = logs.chain(others).chain(guests);
        all.filter(|account| *account != list.account()).collect()
    }

    /// Looks the device up in these accounts, until the key of one fits the entry. `here` is the account of the space.
    fn whose_key_fits(
        &self,
        accounts: &[AccountId],
        entry: &SpaceEntry,
        here: AccountId,
        at: Stamp,
        signatures: &dyn SignatureVerifier,
    ) -> Result<(Signer, SpaceProposal), NotTaken> {
        let device = entry.text.signer;
        let mut refused = None;
        let mut open = Vec::new();
        for account in accounts.iter().copied() {
            let signer = match self.in_account(account, &device, at) {
                Read::Known(signer) => signer,
                Read::NotThere => continue,
                Read::NotKnown(_) => {
                    open.push(account);
                    continue;
                }
            };
            let its_key = OneKey {
                device,
                key: &signer.key,
            };
            match verify_entry(entry, &its_key, signatures, at) {
                Ok(proposal) => return Ok((signer, proposal)),
                Err(why) => {
                    refused.get_or_insert(why);
                }
            }
        }
        // A key that does not fit in one account says only that the entry is not from there. So the accounts that are not
        // known yet are asked before the entry is refused: the company of the space first, it is the likely one, and then
        // all others at once, for one of them may never answer.
        // Example: Dave is a guest too and gives his phone the number of Anna's laptop on purpose. When he leaves, Carol
        // asks his company, and reads on.
        let is_first = open.first() == Some(&here);
        let questions = open
            .into_iter()
            .filter(|account| !is_first || *account == here)
            .map(|account| ToAsk::Device { account, device })
            .collect::<BTreeSet<_>>();
        if !questions.is_empty() {
            return Err(NotTaken::Ask(questions));
        }
        Err(refused.unwrap_or(SpaceRefusal::SignerUnknown).into())
    }

    /// Whoever signed an entry, as somebody of another account than the space's: what he may do there is said by his grant
    /// alone, and not by what he is at home.
    fn facts_of_a_guest(
        &self,
        signer: &Signer,
        device: DeviceId,
        at: Stamp,
    ) -> Result<SignerFacts, NotTaken> {
        Ok(SignerFacts {
            device,
            member: signer.actor.member,
            account: signer.actor.account,
            member_kind: signer.kind,
            device_active: self.was_there(&signer.actor, &device, at)?,
            member_active: true,
            account_role: AccountRole::Guest,
        })
    }

    /// Whether this device was there at `at`: it had come, and neither it nor its person was out.
    fn was_there(&self, actor: &Actor, device: &DeviceId, at: Stamp) -> Result<bool, NotTaken> {
        if let Some(team) = self.log(actor.account) {
            let place = team.last_place_before(at);
            let Some(Ok(then)) = place.map(|place| team.at_place(place)) else {
                return Ok(false);
            };
            let row = then.device(device);
            let is_active = row.is_some_and(|row| row.state.is_active_at(at));
            return Ok(is_active && then.is_active(&actor.member, at));
        }
        let account = actor.account;
        let not_known = ask(ToAsk::Device {
            account,
            device: *device,
        });
        let Some(other) = self.other(account) else {
            return Err(not_known);
        };
        match other.at_time(device, &actor.member, at) {
            Read::Known(Stood::Is(_)) => Ok(true),
            Read::Known(Stood::NotYet { .. } | Stood::Out { .. } | Stood::IsNot)
            | Read::NotThere => Ok(false),
            Read::NotKnown(_) => Err(not_known),
        }
    }

    /// The highest place of the team log that the entries up to `last` name, and `own` when that is higher.
    ///
    /// It is asked for every entry of the list, and [`Writers`](crate::writers::Writers) would collect all roles and the places of
    /// all accounts for each of them. Here only the places of one log are needed.
    fn highest(&self, state: &SpaceState, own: ChainSeq, last: ChainSeq) -> Read<ChainSeq> {
        let here = state.account();
        let read = self.logs.iter().find(|log| log.account() == here);
        let restored = match read {
            Some(log) => Read::Known(log.tip().epoch()),
            None => match self.other(here) {
                Some(shown) => shown.restores(),
                None => Read::NotKnown(Why::NoAnswer),
            },
        };
        restored.and_then(|known| {
            let Some(highest) = highest_places(state, here, known, self.restores) else {
                return Read::NotKnown(Why::NoAnswer);
            };
            let mut before = highest.iter().rev();
            let named = before.find(|(entry, _)| *entry <= last);
            Read::Known(named.map_or(own, |(_, named)| own.max(*named)))
        })
    }

    /// The place of the team log at which the author of the next entry is looked up: the one that he names, or a higher
    /// one that somebody before him has named.
    fn place_for(
        &self,
        state: &SpaceState,
        entry: &SpaceEntry,
        signer: &Signer,
    ) -> Result<ChainSeq, NotTaken> {
        let here = state.account();
        // An answer about the author brings the newest head of his log. A guest is in another one.
        let how_far = || {
            ask(if signer.actor.account == here {
                ToAsk::Device {
                    account: here,
                    device: entry.text.signer,
                }
            } else {
                ToAsk::HowFar { account: here }
            })
        };
        let named = entry.text.team.seq;
        let place = match state.chain_head() {
            None => named,
            Some(last) => match self.highest(state, named, last.seq) {
                Read::Known(place) => place,
                Read::NotThere | Read::NotKnown(_) => return Err(how_far()),
            },
        };
        match self.other(here).map(OtherTeam::newest) {
            Some(Read::Known(newest)) if place <= newest => Ok(place),
            Some(Read::Known(_) | Read::NotThere | Read::NotKnown(_)) | None => Err(how_far()),
        }
    }
}

/// Whether something was asked, and the proofs did not say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Doubt {
    None,
    /// He may have been in a group that manages the space.
    InAGroup,
}

/// The company of a space, as a guest can answer for it.
struct Host<'a> {
    known: ByProofs<'a>,
    state: &'a SpaceState,
    /// Where the people are looked up.
    place: ChainSeq,
    /// The time of the entry, or that of the question.
    time: Stamp,
    /// The order that is checked. `None`: it is about the end of a wait.
    op: Option<&'a SpaceOp>,
    policy: Policy,
    /// Without an answer to these nothing can be said.
    first: RefCell<BTreeSet<ToAsk>>,
    /// These are asked when somebody seems to have no right.
    behind: RefCell<BTreeSet<ToAsk>>,
    doubt: Cell<Doubt>,
}

impl<'a> Host<'a> {
    fn new(
        known: ByProofs<'a>,
        state: &'a SpaceState,
        place: ChainSeq,
        time: Stamp,
        op: Option<&'a SpaceOp>,
    ) -> Host<'a> {
        Host {
            known,
            state,
            place,
            time,
            op,
            // The rules of a team that nobody has changed: guests are let in, one administrator is enough, and a file
            // request has no bounds.
            policy: Policy::defaults(AccountKind::Team),
            first: RefCell::default(),
            behind: RefCell::default(),
            doubt: Cell::new(Doubt::None),
        }
    }

    fn here(&self) -> AccountId {
        self.state.account()
    }

    fn team(&self) -> Option<&'a dyn OtherTeam> {
        self.known.other(self.here())
    }

    fn moment(&self, place: ChainSeq, time: Stamp) -> Moment {
        Moment {
            place,
            time,
            now: self.known.now,
        }
    }

    /// The guest whom the order lets in, with the hash of the first entry of his account.
    fn guest_of_the_order(&self) -> Option<(Actor, Hash48)> {
        let guest = guest_let_in(self.op?)?;
        Some((guest.who, guest.first_entry))
    }

    fn needs<T>(&self, question: ToAsk) -> Read<T> {
        self.first.borrow_mut().insert(question);
        Read::NotKnown(Why::NoAnswer)
    }

    /// The same for questions that somebody else has found.
    fn needs_all(&self, why: NotTaken) {
        match why {
            NotTaken::Ask(questions) => self.first.borrow_mut().extend(questions),
            NotTaken::Refused(_) | NotTaken::NotShown => {}
        }
    }

    /// The groups with a role here that he was shown to be in. Those of which nobody has said it go into `open`.
    fn groups_at(
        &self,
        member: &MemberId,
        at: &Moment,
        open: &RefCell<BTreeSet<ToAsk>>,
    ) -> Vec<GroupId> {
        let Some(team) = self.team() else {
            return Vec::new();
        };
        let mut is_in = Vec::new();
        for grant in self.state.active_grants() {
            let Grantee::Group(group) = grant.grantee else {
                continue;
            };
            // Nobody signs an entry of the list with a lesser role, so it does not matter who is in such a group.
            let manages = grant.caps().can_manage();
            match team.in_group(member, &group, at) {
                Read::Known(InGroup::Yes) => is_in.push(group),
                Read::Known(InGroup::NotShown) if manages => self.doubt.set(Doubt::InAGroup),
                Read::NotKnown(_) if manages => {
                    open.borrow_mut().insert(ToAsk::InGroup {
                        account: self.here(),
                        member: *member,
                        group,
                    });
                }
                Read::Known(InGroup::NotShown) | Read::NotThere | Read::NotKnown(_) => {}
            }
        }
        is_in
    }

    /// Whoever signed the entry, at the place and at the time that count for it.
    fn facts(&self, signer: &Signer, device: DeviceId) -> Result<SignerFacts, NotTaken> {
        let Actor { account, member } = signer.actor;
        let mut facts = self.known.facts_of_a_guest(signer, device, self.time)?;
        // Whoever was out at the time of the entry has no right, whatever place he names. So an entry that a suspended
        // person signed is refused at once, and nobody has to ask first where he was at that place.
        if account != self.here() || !facts.device_active {
            return Ok(facts);
        }
        let not_known = || ask(ToAsk::Device { account, device });
        let team = self.team().ok_or_else(not_known)?;
        let moment = self.moment(self.place, self.time);
        facts.device_active &= match team.device(&device, &member, &moment) {
            Read::Known(Stood::Is(_)) => true,
            Read::Known(Stood::NotYet { until }) => until <= self.time,
            Read::Known(Stood::Out { .. } | Stood::IsNot) | Read::NotThere => false,
            Read::NotKnown(_) => return Err(not_known()),
        };
        match team.rank(&member, &moment) {
            Read::Known(role) => facts.account_role = role,
            Read::NotThere => facts.member_active = false,
            Read::NotKnown(_) => return Err(not_known()),
        }
        Ok(facts)
    }

    /// What the rules said, with what they could not know.
    fn verdict<T>(&self, says: Result<T, SpaceRefusal>) -> Result<T, NotTaken> {
        let why = match says {
            Ok(done) => return Ok(done),
            Err(why) => why,
        };
        let first = self.first.take();
        if !first.is_empty() {
            return Err(NotTaken::Ask(first));
        }
        match why {
            SpaceRefusal::NotAManager { .. }
            | SpaceRefusal::MayNotStop
            | SpaceRefusal::LastManager
            | SpaceRefusal::ManagesTooShortly => {
                let behind = self.behind.take();
                if !behind.is_empty() {
                    return Err(NotTaken::Ask(behind));
                }
                match self.doubt.get() {
                    Doubt::InAGroup => Err(NotTaken::NotShown),
                    Doubt::None => Err(why.into()),
                }
            }
            SpaceRefusal::TeamLogNotRead { .. }
            | SpaceRefusal::TeamLogUnreadable
            | SpaceRefusal::GuestLogNotRead { .. }
            | SpaceRefusal::PasskeysNotKnown
            | SpaceRefusal::KeyUnavailable => Err(NotTaken::NotShown),
            why => Err(why.into()),
        }
    }
}

impl AccountView for Host<'_> {
    fn policy(&self) -> &Policy {
        &self.policy
    }

    fn members_may_create(&self, _: SpaceKind) -> bool {
        true
    }

    /// Yes, as long as nobody has shown that he was out. It matters when an administrator takes over a space: that is
    /// right only when every manager is gone. A guest who is let in is none, for the servers let in nobody as a guest
    /// who has the number of a member.
    fn is_member(&self, member: MemberId) -> bool {
        if self
            .guest_of_the_order()
            .is_some_and(|(of, _)| of.member == member)
        {
            return false;
        }
        match self.team().map(|team| team.member(&member)) {
            Some(Read::Known(Belongs::NoMore { since, .. })) => since >= self.time,
            Some(Read::Known(Belongs::Yes)) => true,
            Some(Read::NotThere) => false,
            Some(Read::NotKnown(_)) | None => {
                let account = self.here();
                let question = ToAsk::Member { account, member };
                self.behind.borrow_mut().insert(question);
                true
            }
        }
    }

    /// Yes. A group that manages the space can be gone, and then an administrator may do more than he may here. That is no
    /// false alarm: nobody shows that he is in such a group, so the answer stays "not known" ([`Doubt::InAGroup`]).
    fn has_group(&self, _: GroupId) -> bool {
        true
    }

    fn groups_of(&self, member: MemberId) -> Vec<GroupId> {
        let moment = self.moment(self.place, self.time);
        self.groups_at(&member, &moment, &self.behind)
    }

    fn same_account(&self, account: AccountId) -> bool {
        account == self.here()
    }

    fn has_root_space(&self) -> bool {
        false
    }

    /// Proofs do not show how many owners and administrators there are. The servers of the company have counted, and
    /// signed the head with this entry. With the lowest number a guest refuses no order that he cannot judge.
    fn admins(&self) -> Read<usize> {
        Read::Known(1)
    }

    /// Asked for those who signed along. One administrator is enough here, so nobody else is looked up.
    fn signer_facts(&self, _: DeviceId) -> Option<SignerFacts> {
        None
    }

    fn stamps_by(&self) -> StampsBy {
        StampsBy::Leader
    }

    fn fits(&self, of: AccountId, place: &Place) -> Fits {
        if of != self.here() {
            return Fits::Same;
        }
        let fits = self
            .team()
            .map_or(Fits::NotReadYet, |team| team.fits(place));
        match fits {
            Fits::NotReadYet | Fits::NotKnown => {
                let _not_known: Read<()> = self.needs(ToAsk::HowFar { account: of });
            }
            Fits::Same | Fits::OtherHash | Fits::LostWithRestore => {}
        }
        fits
    }

    /// Nobody is looked for who left after that place, so the first one does.
    fn last_common(&self, _: AccountId, _: &Place) -> Read<ChainSeq> {
        Read::NotThere
    }

    /// Whoever gets a right by an order whose wait ends at `time`, when he left the company before.
    fn taken_out_until(&self, _: ChainSeq, time: Stamp) -> Read<Vec<TakenOut>> {
        let mut out = Vec::new();
        for waiting in self.state.waiting.values() {
            if waiting.counts_from != time {
                continue;
            }
            let record = self.state.chain().get(waiting.place.seq);
            let Some(member) = record.and_then(|record| member_of(&record.op)) else {
                continue;
            };
            match self.team().map(|team| team.member(&member)) {
                Some(Read::Known(Belongs::NoMore { from, since })) if since < time => {
                    out.push(TakenOut {
                        at: from,
                        had: vec![Grantee::Member(member)],
                    });
                }
                Some(Read::Known(Belongs::NoMore { .. } | Belongs::Yes) | Read::NotThere) => {}
                Some(Read::NotKnown(_)) | None => {
                    let account = self.here();
                    return self.needs(ToAsk::Member { account, member });
                }
            }
        }
        Read::Known(out)
    }

    fn signer_at(&self, device: DeviceId, time: Stamp) -> Read<SignerThen> {
        let here = self.here();
        let question = ToAsk::Device {
            account: here,
            device,
        };
        // A guest with the same number for his device has another account, so he is not looked for.
        let signer = match self.known.in_account(here, &device, time) {
            Read::Known(signer) => signer,
            Read::NotThere => return Read::NotThere,
            Read::NotKnown(_) => return self.needs(question),
        };
        match self.known.was_there(&signer.actor, &device, time) {
            Ok(true) => {}
            Ok(false) => return Read::NotThere,
            Err(why) => {
                self.needs_all(why);
                return Read::NotKnown(Why::NoAnswer);
            }
        }
        let member = signer.actor.member;
        let entries = self.state.chain().entries();
        let last = entries.iter().rev().find(|entry| entry.at < time);
        let place = last.map(|last| self.known.highest(self.state, ChainSeq::MIN, last.seq));
        let (Some(team), Some(Read::Known(place))) = (self.team(), place) else {
            return self.needs(question);
        };
        // A guest does not know which entry of the team log was the last one at that time. The highest place that the
        // list had named by then comes from before it. When somebody leaves a group that manages the space, the next
        // key names the place after that.
        let moment = self.moment(place, time);
        let account_role = match team.rank(&member, &moment) {
            Read::Known(role) => role,
            Read::NotThere => AccountRole::Member,
            Read::NotKnown(_) => return self.needs(question),
        };
        // With a right of his own it does not matter in which groups he was. A group in which nobody shows him gives him
        // none, so his order never counts.
        let groups = if caps_of(self.state, &signer.actor, &[]).can_manage() {
            Vec::new()
        } else {
            let open = RefCell::default();
            let groups = self.groups_at(&member, &moment, &open);
            let open = open.into_inner();
            if groups.is_empty() && !open.is_empty() {
                self.needs_all(NotTaken::Ask(open));
                return Read::NotKnown(Why::NoAnswer);
            }
            groups
        };
        Read::Known(SignerThen {
            facts: SignerFacts {
                device,
                member,
                account: here,
                member_kind: signer.kind,
                device_active: true,
                member_active: true,
                account_role,
            },
            groups,
            external_sharing: ExternalSharing::Allowed,
        })
    }

    fn taken_out_after(&self, _: AccountId, _: ChainSeq) -> Read<Vec<TakenOut>> {
        Read::Known(Vec::new())
    }

    /// It is asked when a grant says that he is an app.
    fn member_kind(&self, _: MemberId) -> Read<MemberKind> {
        Read::Known(MemberKind::App)
    }

    fn in_group_since(&self, _: MemberId, _: GroupId) -> Read<Stamp> {
        Read::Known(UnixTime::from_secs(0))
    }

    /// The servers say the same: no account has a rule about old versions.
    fn history_days(&self) -> Read<HistoryDays> {
        Read::NotThere
    }

    fn guest(&self, account: AccountId, member: MemberId) -> Read<GuestSays> {
        match self.guest_of_the_order() {
            Some((guest, first_entry)) if guest == (Actor { account, member }) => {
                Read::Known(GuestSays {
                    first_entry,
                    standing: Standing::Active,
                })
            }
            Some(_) | None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn person_says(&self, _: &Actor, _: &Hash48, passkeys: &[PasskeyProof]) -> PersonSays {
        if passkeys.is_empty() {
            PersonSays::HasNone
        } else {
            PersonSays::Yes
        }
    }
}

/// Who of the guests signed an entry of this list, for a device that has the team log of the space's account and has found
/// none of its devices that counts at that time and whose key fits. `list` is the list before the entry, `at` the time that the servers gave to it. The
/// result is for [`admit`], with a view of the account of the space.
///
/// Example: Carol leaves the folder, and her phone signs that. Anna's laptop has the log of Anna's company, and Carol's
/// phone does not stand in it. So it asks about the phone in Carol's company, and takes the entry with the key that the
/// proof shows.
///
/// # Errors
///
/// [`NotTaken::Ask`]: about these somebody has to ask first. [`NotTaken::Refused`]: the key of no guest fits either, or it is
/// that of a device of the company itself. Example: Bob's laptop was taken out and signs once more. That is an alarm, and
/// nobody is asked whether the laptop belongs to a guest.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: a member's device, for an entry of `space_chain_get`.
pub fn signed_by_a_guest(
    list: &SpaceState,
    entry: &SpaceEntry,
    at: Stamp,
    known: &ByProofs<'_>,
    signatures: &dyn SignatureVerifier,
) -> Result<(SignerFacts, SpaceProposal), NotTaken> {
    let here = list.account();
    let own = known.whose_key_fits(&[here], entry, here, at, signatures);
    if own.is_ok() {
        return Err(SpaceRefusal::SignerNotActive.into());
    }
    let guests: Vec<AccountId> = known.guests_of(list).into_iter().collect();
    let (signer, proposal) = known.whose_key_fits(&guests, entry, here, at, signatures)?;
    let facts = known.facts_of_a_guest(&signer, entry.text.signer, at)?;
    Ok((facts, proposal))
}

/// The member of the company who gets a right by this order.
fn member_of(op: &SpaceOp) -> Option<MemberId> {
    match op {
        SpaceOp::Grant {
            to: GrantTo::Member(member) | GrantTo::ClearingApp(member),
            ..
        } => Some(*member),
        SpaceOp::Grant {
            to: GrantTo::Group(_) | GrantTo::Guest { .. } | GrantTo::Capability(_),
            ..
        }
        | SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => None,
    }
}

/// The list after every wait that is over at `until`. `None`: none is.
///
/// They end one after the other, because each of them can change who manages the space. Example: at noon the group
/// "leads" becomes a manager, and at one o'clock an order of Bob's is over, who is in it.
fn after_the_waits(
    state: &SpaceState,
    until: Stamp,
    known: &ByProofs<'_>,
) -> Result<Option<SpaceState>, NotTaken> {
    let mut done: Option<SpaceState> = None;
    loop {
        let before = done.as_ref().unwrap_or(state);
        let ends = before.waiting.values().map(|waiting| waiting.counts_from);
        let Some(next) = ends.min().filter(|next| *next <= until) else {
            return Ok(done);
        };
        let account = before.account();
        let newest = known.other(account).map(OtherTeam::newest);
        let Some(Read::Known(place)) = newest else {
            return Err(ask(ToAsk::HowFar { account }));
        };
        let mut after = before.clone();
        {
            let host = Host::new(*known, before, place, next, None);
            let _what_counts_now = host.verdict(settle(&mut after, &host, next))?;
        }
        // The time stands still in an archived space.
        if after.waiting.len() == before.waiting.len() {
            return Ok(done);
        }
        done = Some(after);
    }
}

/// Checks that the list ends before its signed head, and ends every wait that is over, as [`crate::settle_to_head`] does
/// for a member. It goes up to the older one of the two heads: after that somebody can have stopped an order, or can have
/// been taken out, of which the guest has not heard.
///
/// Example: a program on Anna's laptop makes Mallory a manager on Monday at noon. In the evening the company takes the
/// laptop out. Carol asks about the laptop, hears that it went on Monday evening, and on Tuesday at noon Mallory is no
/// manager for her.
///
/// # Errors
///
/// [`SpaceRefusal::AfterHead`]: the time of the last entry is later than the head that covers it. [`NotTaken::Ask`]: how
/// somebody stood at the end of a wait has to be known first. The list is as it was before.
///
/// Implements planning/architecture.md section 5.12 and section 7.5 (a hold ends by itself).
///
/// Caller: a guest's device, before it asks [`Writers`](crate::writers::Writers).
pub fn settle_by_proofs(
    state: &mut SpaceState,
    heads: HeadsOf,
    known: &ByProofs<'_>,
) -> Result<(), NotTaken> {
    if let Some(entry) = state.chain().last_at() {
        came_before(entry, heads.list)?;
    }
    if let Some(after) = after_the_waits(state, heads.list.min(heads.team), known)? {
        *state = after;
    }
    Ok(())
}

/// Checks the next entry of a member list with proofs, and adds it. `at` is the time that the servers gave to it. That
/// it is not later than the signed head with which it came is checked by [`settle_by_proofs`] at the end of the list.
///
/// Example: a file in the folder is signed by Bob. The list says that Anna let him in. Carol's device has asked who
/// Anna is, knows that she was a manager then, and takes the entry. From now on it knows that Bob may write.
///
/// # Errors
///
/// [`NotTaken`]. The list is as it was before.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: a guest's device, for every entry that comes with `space_chain_get`.
pub fn take_by_proofs(
    state: &mut SpaceState,
    entry: &SpaceEntry,
    at: Stamp,
    known: &ByProofs<'_>,
    signatures: &dyn SignatureVerifier,
) -> Result<(), NotTaken> {
    // A right that waited until now counts for this entry already.
    let settled = after_the_waits(state, at, known)?;
    let before = settled.as_ref().unwrap_or(&*state);
    let (signer, proposal) = known.signer_of(entry, before, at, signatures)?;
    let place = known.place_for(before, entry, &signer)?;
    let admitted = {
        let host = Host::new(*known, before, place, at, Some(&entry.text.op));
        let facts = host.facts(&signer, entry.text.signer)?;
        host.verdict(admit(before, &proposal, &facts, &host, at))?
    };
    let applied = match settled {
        Some(mut after) => {
            let applied = apply(&mut after, admitted).applied;
            if applied {
                *state = after;
            }
            applied
        }
        None => apply(state, admitted).applied,
    };
    if applied {
        Ok(())
    } else {
        // The rules took it, and the list does not: its number does not follow.
        Err(SpaceRefusal::Chain(ChainRefusal::Corrupt).into())
    }
}
