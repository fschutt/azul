//! An order that a person confirms with a passkey.
//!
//! Whoever has broken into a laptop can sign with its key, and he has no finger. So an order that gives something away waits for a day, and
//! with a passkey beside it, it counts at once. A few orders, for example the end of the account, are not taken without one.
//!
//! Example: Anna makes Bob an admin. The window does the talking, and this file does the work between its steps.
//!
//! 1. [`ThisDevice::orders`] signs the order. When nobody has to be asked, it is sent, and the answer is [`Step::Done`].
//! 2. Otherwise the answer is [`Step::Asks`]. The window says what she confirms ([`Confirming::about`]), because the dialog of the system
//!    shows nothing but the domain. Then it hands [`Confirming::question`] to the system.
//! 3. She says yes. [`ThisDevice::confirmed`] sends the order with her answer beside it.
//! 4. She says no, or this computer has no sensor. The window says which of the two it was
//!    ([`NotConfirmed`](azlin_client::enroll::NotConfirmed)). An order that can wait ([`Confirming::waits_until`]) goes out without a passkey
//!    when she wants that: [`ThisDevice::without_passkey`].
//!
//! While she looks for her key somebody else can write into the log. As a rule her answer stays good: the order goes in inside another entry, and she
//! hears nothing of it. It is good for nothing when he has changed what the order is about, for example when Bob is out by now, and an order for a
//! space is never carried. The window says that ([`Answered::AskAgain`]), and she is asked again only when she presses the button again
//! ([`ThisDevice::again`]). Nothing here asks twice by itself: a person who sees the same dialog three times confirms the fourth one too.
//!
//! `azdrive` and our apps on Linux cannot ask for a passkey. They have the first and the last of these steps, and they say what happens then:
//! the order counts later, or it has to be given on another device.

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{
        ask_again_after, delete_account, remove_member, resume_member, set_role, suspend_member,
        AdminOrder, AskAgain, GivenRole, Inside, Needs, NewPasskey, NoEntry, Passkey,
        PasskeyAnswer, PasskeyQuestion, Passkeys, ToAsk, ToSend, Vouched, WithKey,
    },
    signed_in::{
        orders::NoOrder, RightChange, RightStands, RightToConfirm, SharedAs, SharedWith, TeamLog,
    },
    NotDone,
};
use azlin_regbase::PasskeyId;
use azlin_seams::{DeviceId, GroupId, Hash48, MemberId, OsEntropy, SpaceId, Stamp};
use azlin_spaces::{GrantRole, SpaceOp};
use azlin_teamlog::{Op, PasskeyRefusal, Refusal, Role, TeamState, Waiting};
use azlin_wire::verbs::{GrantSet, TeamChange};
use azul_storage::runtime::block_on;

use super::{
    change::{may_be_there, Sends, TRIES},
    fault::Fault,
    people::{just_read, not_changed, not_ordered, right_of, Decided},
    space_change::{Behind, NotChanged},
    this_device::{HowNew, ThisDevice},
};

/// An order about the account that can ask for a passkey.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountOrder {
    RemovePerson(MemberId),
    SuspendPerson(MemberId),
    /// Somebody who was suspended goes on with everything that he had.
    ResumePerson(MemberId),
    Role {
        member: MemberId,
        role: GivenRole,
    },
    /// Another computer of this person comes in. She has compared the six words.
    LetIn(Vouched),
    AddPasskey(Passkey),
    TakePasskeyOut(PasskeyId),
    /// The account goes with everything in it, two weeks later.
    DeleteAccount,
}

/// What came of the first step.
#[derive(Clone, Debug)]
pub enum Step {
    /// Nobody was asked, because a passkey changes nothing or the person has none.
    Done(Decided),
    /// The system asks her now.
    Asks(Box<Confirming>),
}

/// A signed order on its way through the dialog of the system.
#[derive(Clone, Debug)]
pub struct Confirming {
    signed: Signed,
    about: About,
    question: PasskeyQuestion,
    waits_until: Option<Stamp>,
}

#[derive(Clone, Debug)]
enum Signed {
    Account {
        wants: AccountOrder,
        order: AdminOrder,
    },
    Share {
        space: SpaceId,
        role: SharedAs,
        right: RightToConfirm,
    },
}

/// What the signed entry says, for the line beside the question.
///
/// It is read out of the entry and not out of what the button wanted. So the person confirms what the servers will do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    RemovesPerson(MemberId),
    SuspendsPerson(MemberId),
    ResumesPerson(MemberId),
    Role {
        member: MemberId,
        role: Role,
        /// The group for whose people an admin of a group or a helpdesk is there.
        of: Option<GroupId>,
    },
    LetsIn {
        device: DeviceId,
        of: MemberId,
    },
    /// The passkeys of a person. `after` is how many she has then.
    Passkeys {
        of: MemberId,
        after: usize,
    },
    DeletesAccount,
    Shares {
        space: SpaceId,
        with: SharedWith,
        role: SharedAs,
    },
}

/// What came of the answer of the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answered {
    /// The order is in the signed list. It can still wait: the end of an account does, also with a passkey.
    Done(Decided),
    /// Her answer is good for nothing any more, and nothing was changed. The window says why.
    AskAgain(AskAgain),
    /// The system answered with a passkey that does not stand in her signed list. Example: she has one of another account on the same phone.
    /// The order still stands, and she can take another one.
    AnotherPasskey,
}

impl Confirming {
    #[must_use]
    pub const fn question(&self) -> &PasskeyQuestion {
        &self.question
    }

    #[must_use]
    pub const fn about(&self) -> About {
        self.about
    }

    /// From when on the order counts without a passkey, when it is sent now. `None`: the servers do not take it without one.
    #[must_use]
    pub const fn waits_until(&self) -> Option<Stamp> {
        self.waits_until
    }
}

impl AccountOrder {
    fn signs(
        &self,
        device: &ThisDevice,
        inside: &WithKey<'_>,
        team: &TeamLog,
    ) -> Result<AdminOrder, Fault> {
        let ent = &mut OsEntropy;
        Ok(match self {
            AccountOrder::RemovePerson(member) => remove_member(member, inside, ent)?,
            AccountOrder::SuspendPerson(member) => suspend_member(member, inside, ent)?,
            AccountOrder::ResumePerson(member) => resume_member(member, inside, ent)?,
            AccountOrder::Role { member, role } => set_role(member, *role, inside, ent)?,
            AccountOrder::LetIn(code) => code.order(inside, &device.note(team)?, ent)?,
            AccountOrder::AddPasskey(new) => new.add(inside, ent)?,
            AccountOrder::TakePasskeyOut(id) => Passkey::take_out(id, inside, ent)?,
            AccountOrder::DeleteAccount => delete_account(inside, ent)?,
        })
    }

    /// The change for the servers. A new computer that counts at once gets the key of the person with it. `None`: the order is in the log already.
    fn change(
        &self,
        order: &AdminOrder,
        inside: &WithKey<'_>,
    ) -> Result<Option<TeamChange>, Fault> {
        let to_send = match self {
            AccountOrder::LetIn(_) => order.to_send_with_her_key(inside, &mut OsEntropy),
            AccountOrder::RemovePerson(_)
            | AccountOrder::SuspendPerson(_)
            | AccountOrder::ResumePerson(_)
            | AccountOrder::Role { .. }
            | AccountOrder::AddPasskey(_)
            | AccountOrder::TakePasskeyOut(_)
            | AccountOrder::DeleteAccount => order.to_send(inside, &mut OsEntropy),
        };
        Ok(match to_send.map_err(not_ordered)? {
            ToSend::Change(change) => Some(change),
            ToSend::InTheLog { .. } => None,
        })
    }
}

impl About {
    /// `None`: no order here makes such an entry.
    fn of(op: &Op) -> Option<About> {
        if let Op::MemberRemove { member } = op {
            return Some(About::RemovesPerson(*member));
        }
        if let Op::MemberSuspend { member } = op {
            return Some(About::SuspendsPerson(*member));
        }
        if let Op::MemberResume { member } = op {
            return Some(About::ResumesPerson(*member));
        }
        if let Op::MemberRole {
            member,
            role,
            admin_scope,
        } = op
        {
            let (member, role, of) = (*member, *role, *admin_scope);
            return Some(About::Role { member, role, of });
        }
        if let Op::DeviceAdd { member, device, .. } = op {
            let (device, of) = (*device, *member);
            return Some(About::LetsIn { device, of });
        }
        if let Op::PasskeysSet { member, passkeys } = op {
            let (of, after) = (*member, passkeys.len());
            return Some(About::Passkeys { of, after });
        }
        matches!(op, Op::AccountDelete).then_some(About::DeletesAccount)
    }

    fn of_space(space: SpaceId, op: &SpaceOp) -> Option<About> {
        let SpaceOp::Grant { to, role, .. } = op else {
            return None;
        };
        let role = match role {
            GrantRole::Manager => SharedAs::Manager,
            GrantRole::Editor => SharedAs::Editor,
            GrantRole::Viewer => SharedAs::Viewer,
            GrantRole::Uploader { .. } => return None,
        };
        let with = SharedWith::of(to.grantee())?;
        Some(About::Shares { space, with, role })
    }
}

impl ThisDevice {
    /// Gives an order about the account. When a passkey makes it count earlier, or the servers want one, the person is asked first and nothing
    /// is sent yet.
    ///
    /// # Errors
    ///
    /// The rules of the account refuse it, or the storage did not take it.
    pub fn orders(&self, wants: AccountOrder) -> Result<Step, Fault> {
        let team = self.team()?;
        let asks = self.behind(&team, |inside| {
            asks(&wants, wants.signs(self, inside, &team)?, inside)
        })?;
        match asks {
            Some(asks) => Ok(Step::Asks(Box::new(asks))),
            None => Ok(Step::Done(self.unconfirmed(&wants)?)),
        }
    }

    /// Lets a person or a group into a space, or changes what they may do there. It is [`ThisDevice::share`] for a program that can ask for a
    /// passkey: a new manager counts at once with it.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::share`].
    pub fn shares(
        &self,
        space: SpaceId,
        with: SharedWith,
        role: SharedAs,
    ) -> Result<Step, NotChanged> {
        let (team, list) = self.lists_now(space)?;
        let behind = Behind {
            team: &team,
            list: &list,
            me: self.own(),
            now: self.now()?,
        };
        // One that waits is given once more: with her passkey it counts today.
        if right_of(&behind, with)? == RightStands::Counts(role) {
            return Ok(Step::Done(Decided::Counts));
        }
        let seen = self.space(space, HowNew::Now)?;
        let lists = just_read(&behind)?;
        let fault = |why| not_changed(space, why);
        let gives =
            RightChange::gives(&lists, &seen.keys, with, role, &mut OsEntropy).map_err(fault)?;
        if let Some(right) = gives.to_confirm(&lists, &mut OsEntropy).map_err(fault)? {
            match right.to_ask(&lists).map_err(fault)? {
                ToAsk::Her(question) => {
                    let about = About::of_space(space, right.order()).ok_or_else(other_entry)?;
                    return Ok(Step::Asks(Box::new(Confirming {
                        about,
                        question,
                        waits_until: Some(right.until()),
                        signed: Signed::Share { space, role, right },
                    })));
                }
                ToAsk::SheHasNone | ToAsk::Nobody => {}
            }
        }
        Ok(Step::Done(self.shared_later(space, with, role)?))
    }

    /// The person has said yes, and the system gave this answer. The order goes to the servers with it.
    ///
    /// When the answer of the servers gets lost, or when somebody else was faster, the same order is sent once more, and first the list is read: it
    /// can be in it. The person hears nothing of that and puts her finger on the sensor once.
    ///
    /// # Errors
    ///
    /// The storage did not take the order, or it cannot be found in the list ([`Fault::NotConfirmed`]).
    pub fn confirmed(
        &self,
        confirming: &Confirming,
        answer: &PasskeyAnswer,
    ) -> Result<Answered, NotChanged> {
        match &confirming.signed {
            Signed::Account { wants, order } => {
                let sent = self.changes_by(Sends::New, |team| {
                    self.behind(team, |inside| {
                        let order = order.answered(inside, answer.clone());
                        wants.change(&order.map_err(not_ordered)?, inside)
                    })
                });
                match sent {
                    Ok(()) => {
                        let team = self.team()?;
                        let stands = became_of(&team, &order.hash(), self.now()?);
                        Ok(Answered::Done(stands.ok_or(Fault::NotConfirmed)?))
                    }
                    Err(why) => Ok(answered_wrong(why)?),
                }
            }
            Signed::Share { space, right, .. } => self.confirmed_share(*space, right, answer),
        }
    }

    /// Sends the order without a passkey. It counts from [`Confirming::waits_until`] on, and until then it can be stopped. The person has to want
    /// that: a program does not do it by itself when she has said no.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::orders`]. An order that the servers do not take without a passkey is not sent: [`Decided::NotSent`].
    pub fn without_passkey(&self, confirming: &Confirming) -> Result<Decided, NotChanged> {
        match &confirming.signed {
            Signed::Account { wants, .. } => Ok(self.unconfirmed(wants)?),
            Signed::Share { space, role, right } => self.shared_later(*space, right.whom(), *role),
        }
    }

    /// The same order, signed anew behind what the others have done. The window calls it when the person presses the button again.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::orders`].
    pub fn again(&self, confirming: &Confirming) -> Result<Step, NotChanged> {
        match &confirming.signed {
            Signed::Account { wants, .. } => Ok(self.orders(wants.clone())?),
            Signed::Share { space, role, right } => self.shares(*space, right.whom(), *role),
        }
    }

    /// The passkeys of the person of this computer.
    ///
    /// # Errors
    ///
    /// The log could not be read.
    pub fn passkeys(&self) -> Result<Passkeys, Fault> {
        let team = self.team()?;
        let inside = Inside::of(&team, self.own(), self.now()?)?;
        Ok(Passkeys::of(&inside)?)
    }

    /// Begins to set up a passkey. The system makes it ([`NewPasskey::question`]), and then the person confirms with an older one that it
    /// comes into her list ([`AccountOrder::AddPasskey`]). Her first one counts after a day, because a program could have made it.
    ///
    /// `called` is what the system writes beside it. It goes to nobody.
    ///
    /// # Errors
    ///
    /// [`Fault::Passkey`]: she has as many as one person can have, or another list of hers waits.
    pub fn new_passkey(&self, called: &str) -> Result<NewPasskey, Fault> {
        let team = self.team()?;
        let inside = Inside::of(&team, self.own(), self.now()?)?;
        Ok(NewPasskey::draw(&inside, called, &mut OsEntropy)?)
    }

    /// Sends an order without a passkey when nothing is missing, and reads in the log what became of it.
    pub(super) fn unconfirmed(&self, wants: &AccountOrder) -> Result<Decided, Fault> {
        let team = self.team()?;
        let (needs, order) = self.behind(&team, |inside| {
            let order = wants.signs(self, inside, &team)?;
            Ok((order.needs(inside)?, order))
        })?;
        match needs {
            Needs::People { .. } | Needs::Passkeys => return Ok(Decided::NotSent(needs)),
            Needs::Time { .. } | Needs::OnlySending | Needs::InTheLog { .. } => {}
        }
        self.changes_by(Sends::New, |team| {
            self.behind(team, |inside| {
                wants.change(&wants.signs(self, inside, team)?, inside)
            })
        })?;
        let log = self.team()?.at(self.now()?);
        Ok(became(&log, |waiting| waiting.order == *order.order()))
    }

    /// This computer behind the end of the log, with the key of its person and with the names.
    fn behind<T>(
        &self,
        team: &TeamLog,
        does: impl FnOnce(&WithKey<'_>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let now = self.now()?;
        let (person, stored) = (self.person(team, now)?, BTreeSet::new());
        let names = self.names_if_known()?;
        let inside = self.inside(team, &person, &stored, now)?;
        does(&inside.with_names(&names))
    }

    fn shared_later(
        &self,
        space: SpaceId,
        with: SharedWith,
        role: SharedAs,
    ) -> Result<Decided, NotChanged> {
        match self.share(space, with, role)? {
            RightStands::Counts(_) => Ok(Decided::Counts),
            RightStands::Waits { until, .. } => Ok(Decided::Waits { until }),
            RightStands::NotThere => Err(Fault::NotConfirmed.into()),
        }
    }

    fn confirmed_share(
        &self,
        space: SpaceId,
        right: &RightToConfirm,
        answer: &PasskeyAnswer,
    ) -> Result<Answered, NotChanged> {
        let mut last = Fault::TooManyTries;
        for _ in 0..TRIES {
            let (team, list) = self.lists_now(space)?;
            // The answer to the last sending was lost, and the entry is in the list.
            if right.is_in(&list) {
                return Ok(Answered::Done(Decided::Counts));
            }
            let behind = Behind {
                team: &team,
                list: &list,
                me: self.own(),
                now: self.now()?,
            };
            let seen = self.space(space, HowNew::Now)?;
            let lists = just_read(&behind)?;
            let ready = right.answered(&lists, &seen.keys, answer.clone(), &mut OsEntropy);
            let ready = match ready {
                Ok(ready) => ready,
                Err(NoOrder::ListMoved) => return Ok(Answered::AskAgain(AskAgain::SomebodyElse)),
                Err(NoOrder::AnotherPasskey) => return Ok(Answered::AnotherPasskey),
                Err(why) => return Err(not_changed(space, why)),
            };
            let said = self.asked(|| {
                let ask = GrantSet { space };
                Ok(block_on(self.client().change_space(ask, &ready.change))??)
            });
            match said {
                Ok(added) => {
                    self.stands_in(space, &ready.place.hash, &added.to_check())?;
                    return Ok(Answered::Done(Decided::Counts));
                }
                // Nobody knows whether it is in, so nobody says that nothing was changed.
                Err(Fault::NoAnswer(why @ NotDone::Unknown(_))) => last = Fault::NoAnswer(why),
                Err(Fault::NoAnswer(why)) if may_be_there(&why) => {}
                Err(why) => return Err(why.into()),
            }
        }
        match right.is_in(&self.lists_now(space)?.1) {
            true => Ok(Answered::Done(Decided::Counts)),
            false => Err(last.into()),
        }
    }
}

/// What became of the order with this hash. `None`: it is not in the log.
///
/// An older order for the same thing can still wait, without a passkey. So the very entry is looked for in which this one stands.
fn became_of(team: &TeamLog, order: &Hash48, now: Stamp) -> Option<Decided> {
    let entry = team.entry_with(order)?;
    let its_own = |waiting: &Waiting| waiting.place.hash == entry;
    Some(became(&team.at(now), its_own))
}

/// What the log says about an order that is in it. `is` finds it among those that wait.
fn became(log: &TeamState, is: impl Fn(&Waiting) -> bool) -> Decided {
    let waiting = log.waiting().find(|waiting| is(waiting));
    waiting.map_or(Decided::Counts, |waiting| Decided::Waits {
        until: waiting.counts_from,
    })
}

/// The question about this order. `None`: it goes out without one.
fn asks(
    wants: &AccountOrder,
    order: AdminOrder,
    inside: &Inside<'_>,
) -> Result<Option<Confirming>, Fault> {
    let question = match order.to_ask(inside).map_err(not_ordered)? {
        ToAsk::Her(question) => question,
        ToAsk::SheHasNone | ToAsk::Nobody => return Ok(None),
    };
    let waits_until = match order.needs(inside)? {
        Needs::Time { until, .. } => Some(until),
        Needs::People { .. } | Needs::Passkeys | Needs::OnlySending | Needs::InTheLog { .. } => {
            None
        }
    };
    Ok(Some(Confirming {
        about: About::of(order.order()).ok_or_else(other_entry)?,
        question,
        waits_until,
        signed: Signed::Account {
            wants: wants.clone(),
            order,
        },
    }))
}

/// What an answer that was not taken means for the person. Everything that she can do nothing about stays a fault.
fn answered_wrong(why: Fault) -> Result<Answered, Fault> {
    let Fault::NotOpened(entry) = &why else {
        return Err(why);
    };
    if let NoEntry::Refused(Refusal::Passkey(PasskeyRefusal::NotListed)) = entry {
        return Ok(Answered::AnotherPasskey);
    }
    ask_again_after(entry).map(Answered::AskAgain).ok_or(why)
}

/// It does not happen with the orders above.
fn other_entry() -> Fault {
    Fault::Computer(String::from(
        "this program cannot say what the signed entry does",
    ))
}

#[cfg(test)]
#[path = "with_passkey_test.rs"]
mod with_passkey_test;
