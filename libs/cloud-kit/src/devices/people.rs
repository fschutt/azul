//! Other people in the account, for the one who invites them, shares a space with them, and takes it away again.
//!
//! Example: Anna wants to write a plan together with Bob.
//!
//! | who | what |
//! |---|---|
//! | Anna | [`ThisDevice::invite`] gives a line, and she sends it to Bob |
//! | Bob | his computer shows his answer and six words ([`PersonComing`](super::PersonComing)), and he sends the answer back |
//! | Anna | pastes it ([`ThisDevice::seen`]). Bob reads his six words to her on the telephone, and they are the ones on her screen. [`ThisDevice::let_person_in`] gives a text for Bob |
//! | Bob | pastes that text, and he is in the account |
//! | Anna | [`ThisDevice::share`]: Bob is an editor of "Plans", and his computer opens its files |
//!
//! Later Bob leaves, and [`ThisDevice::remove_person`] takes him out of the account. The groups and spaces that he was in need new keys then.
//! The next round of [`ThisDevice::keep_keys`] and [`ThisDevice::keep_keys_of`] makes them, on this computer or on another one.
//!
//! She can lose each of these texts and make it again. Only the first line is shown once: its secret stands nowhere, the signed log has a hash of
//! it. When it is lost, she takes the invitation back ([`ThisDevice::take_back`]) and writes another one.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azlin_client::{
    enroll::{
        remove_member, resume_member, set_role, suspend_member, withdraw, AdminOrder, Compared,
        GivenRole, Inside, InvitationStands, InvitedAs, Needs, NewInvitation, NoEntry, NotOrdered,
        SeenAnswer,
    },
    first::PersonAddress,
    new_keys::{names::Name, JustRead, NoNewKey},
    signed_in::{orders::NoOrder, shared, RightChange, RightStands, SharedAs, SharedWith},
};
use azlin_seams::{GroupId, Hash48, MemberId, MemberKind, OsEntropy, SpaceId, Stamp};
use azlin_teamlog::{Member, MemberState, Op, Role, Waiting};
use azlin_wire::verbs::{GrantRevoke, GrantSet};
use serde::{Deserialize, Serialize};

use super::{
    change::Sends,
    fault::{Fault, NotByInvitation},
    space_change::{Behind, NotChanged, SpaceOrder},
    this_device::{who, HowNew, ThisDevice},
};
use crate::state::{read_json, write_json};

/// One person of the account, as the signed log has her.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Colleague {
    pub member: MemberId,
    /// Whether it is the person of this computer.
    pub is_me: bool,
    pub role: Role,
    pub stands: ColleagueStands,
    /// `None`: nobody has written it down, or this person does not have the key of the names yet. The program shows the first digits of the
    /// number.
    pub name: Option<Name>,
    /// The address to which her invitation went.
    pub mail: Option<Name>,
    /// The orders about her that are in the log and do not count yet, the earliest first. A program that has given one waits for it, and does not
    /// give it again with each look.
    pub later: Vec<Later>,
}

/// An order about somebody that counts from a later time on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Later {
    pub is: LaterIs,
    /// Until then somebody else who stands above her can stop it.
    pub from: Stamp,
}

/// What somebody is then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaterIs {
    Role(Role),
    Suspended,
    /// The suspension is over.
    In,
    Out,
}

/// How far somebody is in the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColleagueStands {
    /// She was invited and has not come yet. Only a computer of `by` lets her in. `None`: a service of the company has invited her, and an owner
    /// or an administrator lets her in.
    Invited {
        by: Option<MemberId>,
    },
    In,
    /// Whatever her computers sign counts for nothing. She keeps her groups and her spaces.
    Suspended,
}

/// Somebody whom this person invites. The names are for the signed log. They are sealed there, so only people of the account read them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitee {
    pub name: Name,
    pub mail: Option<Name>,
    pub role: InvitedAs,
    /// The groups in which she begins.
    pub groups: BTreeSet<GroupId>,
}

/// An invitation that stands in the signed log.
#[derive(Clone, Debug)]
pub struct Invited {
    pub member: MemberId,
    /// The line for her. It has a secret in it, so it goes to her alone.
    pub line: PersonAddress,
    pub name_is: NameIs,
}

/// Whether the others see the name of somebody who was invited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameIs {
    InTheLog,
    /// Nobody has given this person the key of the names yet, so the log has a number and no name. The program says it.
    Missing,
}

/// What this computer knows of an answer that somebody has sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerSeen {
    /// It comes for the first time. The program shows its six words, and the person compares them with those that the other one reads to her.
    New(SeenAnswer),
    /// It is the one whose words the person has compared before. It gets another signature without new words.
    ComparedBefore(Compared),
    /// The words of another answer to the same invitation were compared before. Somebody else may have read the line, or the other person has begun
    /// anew. The program says that, and the person compares the words of this one.
    Another(SeenAnswer),
}

/// How an order about somebody else stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decided {
    /// It is in the signed log and counts.
    Counts,
    /// It is in the signed log and counts from this time on. Until then somebody can stop it, so a program does not show it as done.
    Waits { until: Stamp },
    /// It was not sent. Other people have to sign it as well, or it takes a passkey.
    NotSent(Needs),
}

impl ThisDevice {
    /// The people of the account. Who was taken out is not among them, and neither is a program. When the names cannot be read now, the
    /// people are there without names.
    ///
    /// # Errors
    ///
    /// The log could not be read.
    pub fn people(&self) -> Result<Vec<Colleague>, Fault> {
        let names = self.names_if_known()?;
        let log = self.team()?.at(self.now()?);
        let me = self.member(&log)?;
        let people = log.members().filter(|row| row.kind == MemberKind::Person);
        let people = people.filter_map(|row| {
            Some(Colleague {
                member: row.id,
                is_me: row.id == me,
                role: row.role,
                stands: stands(row)?,
                name: names.person(&row.id).cloned(),
                mail: names.mail(&row.id).cloned(),
                later: later(log.waiting(), &row.id),
            })
        });
        Ok(people.collect())
    }

    /// Writes an invitation into the signed log, and gives the line for whoever is invited.
    ///
    /// # Errors
    ///
    /// This person may invite nobody, or the storage did not take the entry.
    pub fn invite(&self, whom: &Invitee) -> Result<Invited, Fault> {
        let names = self.names_if_known()?;
        let new = NewInvitation::draw(whom.role, whom.groups.clone(), &mut OsEntropy)?
            .named(whom.name.clone(), whom.mail.clone());
        let sent = self.changes(Sends::New, |inside, _team| {
            Ok(new.change(inside, &mut OsEntropy)?)
        });
        // What the log says counts. After a lost answer the entry can be there all the same.
        let log = self.team()?.at(self.now()?);
        let has_key = names
            .key()
            .is_some_and(|key| Some(key.id()) == log.names_key());
        let name_is = if has_key {
            NameIs::InTheLog
        } else {
            NameIs::Missing
        };
        match (new.invitation(&log), sent) {
            (Ok(invitation), _) => Ok(Invited {
                member: new.member(),
                line: invitation
                    .line(self.address().storage)
                    .map_err(NotByInvitation::Line)?,
                name_is,
            }),
            (Err(_not_open), Err(why)) => Err(why),
            (Err(_not_open), Ok(())) => Err(Fault::NotConfirmed),
        }
    }

    /// Takes an invitation back that nobody has used. From then on its line opens nothing.
    ///
    /// # Errors
    ///
    /// Whoever was invited is in by now, or the storage did not take the entry.
    pub fn take_back(&self, member: MemberId) -> Result<(), Fault> {
        let sent = self.changes(Sends::New, |inside, _team| {
            Ok(withdraw(inside, &member, &mut OsEntropy)?)
        });
        let log = self.team()?.at(self.now()?);
        match (InvitationStands::of(&log, &member), sent) {
            (InvitationStands::Out, _) => Ok(()),
            (
                InvitationStands::NotThere | InvitationStands::Open | InvitationStands::Joined,
                Err(why),
            ) => Err(why),
            (
                InvitationStands::NotThere | InvitationStands::Open | InvitationStands::Joined,
                Ok(()),
            ) => Err(Fault::NotConfirmed),
        }
    }

    /// Reads the answer of somebody who was invited.
    ///
    /// # Errors
    ///
    /// The text is no answer, or it is not whole ([`NotByInvitation::Text`]).
    pub fn seen(&self, text: &str) -> Result<AnswerSeen, Fault> {
        let seen = SeenAnswer::from_text(text).map_err(NotByInvitation::Text)?;
        let written = CompareNotes::read(self.folder())?;
        Ok(written.knows(seen))
    }

    /// Signs beside the entry with which the other person comes in. The answer is the text for her: it is no secret, and it is good until somebody
    /// changes the account. Then the same answer gets another one ([`AnswerSeen::ComparedBefore`]).
    ///
    /// Nothing is sent here. She is in when her computer has sent the entry.
    ///
    /// # Errors
    ///
    /// [`NotByInvitation::NotWelcome`]: this computer does not sign for this answer.
    pub fn let_person_in(&self, answer: &Compared) -> Result<String, Fault> {
        let team = self.team()?;
        let inside = Inside::of(&team, self.own(), self.now()?)?;
        let welcome = answer
            .welcome(&inside, &mut OsEntropy)
            .map_err(NotByInvitation::NotWelcome)?;
        let text = welcome.squares().map_err(too_long)?.join("\n");
        // Written down before anybody sees the text. Without the note the person would have to compare the words again.
        let _alone = self.folder().alone()?;
        let mut notes = CompareNotes::read(self.folder())?;
        let log = team.at(self.now()?);
        notes.compared(answer, |member| {
            InvitationStands::of(&log, member) == InvitationStands::Open
        });
        write_json(&self.folder().people(), &notes, true)?;
        Ok(text)
    }

    /// Takes a person out of the account, with her devices, groups and rights. What she has shared stays where it is, because it belongs to the
    /// spaces and not to her.
    ///
    /// # Errors
    ///
    /// The rules of the account refuse it, for example because this person is no administrator, or the storage did not take the entry.
    pub fn remove_person(&self, member: MemberId) -> Result<Decided, Fault> {
        self.decides(|inside| remove_member(&member, inside, &mut OsEntropy))
    }

    /// Stops everything that the devices of a person sign, and leaves her in the list. [`ThisDevice::resume_person`] ends it.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::remove_person`].
    pub fn suspend_person(&self, member: MemberId) -> Result<Decided, Fault> {
        self.decides(|inside| suspend_member(&member, inside, &mut OsEntropy))
    }

    /// Lets a person go on who was suspended, with the devices, groups and rights that she had. Only an owner or an administrator of the whole account
    /// does this.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::remove_person`].
    pub fn resume_person(&self, member: MemberId) -> Result<Decided, Fault> {
        self.decides(|inside| resume_member(&member, inside, &mut OsEntropy))
    }

    /// Gives a person another role.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::remove_person`].
    pub fn set_person_role(&self, member: MemberId, role: GivenRole) -> Result<Decided, Fault> {
        self.decides(|inside| set_role(&member, role, inside, &mut OsEntropy))
    }

    /// Sends an order when nothing is missing, and reads in the log what became of it.
    fn decides(
        &self,
        make: impl Fn(&Inside<'_>) -> Result<AdminOrder, NoEntry>,
    ) -> Result<Decided, Fault> {
        let team = self.team()?;
        let inside = Inside::of(&team, self.own(), self.now()?)?;
        let order = make(&inside)?;
        match order.needs(&inside)? {
            missing @ (Needs::People { .. } | Needs::Passkeys) => {
                return Ok(Decided::NotSent(missing))
            }
            Needs::Time { .. } | Needs::OnlySending => {}
        }
        self.changes(Sends::New, |inside, _team| {
            make(inside)?.change(inside).map_err(not_ordered)
        })?;
        let log = self.team()?.at(self.now()?);
        let waiting = log
            .waiting()
            .find(|waiting| waiting.order == *order.order());
        Ok(waiting.map_or(Decided::Counts, |waiting| Decided::Waits {
            until: waiting.counts_from,
        }))
    }

    /// With which people and groups of the account a space is shared, and who gets a right in it later.
    ///
    /// # Errors
    ///
    /// The lists could not be read.
    pub fn shared_with(&self, space: SpaceId) -> Result<BTreeMap<SharedWith, RightStands>, Fault> {
        let seen = self.space(space, HowNew::Now)?;
        let who = seen.who(self.now()?)?;
        Ok(shared(who.list().state()))
    }

    /// Lets a person or a group of the account into a space, or changes what they may do there. The answer is what the signed list says
    /// afterwards. A new manager waits for a day, and another manager can stop it until then: [`RightStands::Waits`].
    ///
    /// # Errors
    ///
    /// The right was not given, or it cannot be found in the list ([`Fault::NotConfirmed`]).
    pub fn share(
        &self,
        space: SpaceId,
        with: SharedWith,
        role: SharedAs,
    ) -> Result<RightStands, NotChanged> {
        self.changes_space(space, GrantSet { space }, |behind| {
            if has(right_of(behind, with)?, role) {
                return Ok(None);
            }
            let keys = &self.space(space, HowNew::Now)?.keys;
            let lists = just_read(behind)?;
            let change = RightChange::gives(&lists, keys, with, role, &mut OsEntropy);
            change
                .map(|change| Some(order(change)))
                .map_err(|why| not_changed(space, why))
        })?;
        self.right_in(space, with)
    }

    /// Takes a space away from a person or a group. The servers give them nothing more of it from this moment on.
    ///
    /// They still have the key with which the files of today are sealed. So the space gets a new one next, with
    /// [`keep_keys_of`](ThisDevice::keep_keys_of).
    ///
    /// # Errors
    ///
    /// The right was not taken away. Example: he is the last manager of the space.
    pub fn end_share(&self, space: SpaceId, with: SharedWith) -> Result<(), NotChanged> {
        // Two orders can wait for one person, and one entry ends one of them.
        for _ in 0..azlin_spaces::MOST_WAITING {
            self.changes_space(space, GrantRevoke { space }, |behind| {
                match right_of(behind, with)? {
                    RightStands::NotThere => return Ok(None),
                    RightStands::Counts(_) | RightStands::Waits { .. } => {}
                }
                RightChange::ends(&just_read(behind)?, with, &mut OsEntropy)
                    .map(|change| Some(order(change)))
                    .map_err(|why| not_changed(space, why))
            })?;
            match self.right_in(space, with)? {
                RightStands::NotThere => return Ok(()),
                RightStands::Counts(_) | RightStands::Waits { .. } => {}
            }
        }
        Err(Fault::TooManyTries.into())
    }

    /// What the signed list says now.
    fn right_in(&self, space: SpaceId, whom: SharedWith) -> Result<RightStands, NotChanged> {
        let (team, list) = self.lists_now(space)?;
        let who = who(&team, &list, self.now()?)?;
        Ok(RightStands::of(who.list().state(), whom))
    }
}

/// The orders that wait and are about this person.
fn later<'a>(waiting: impl Iterator<Item = &'a Waiting>, whom: &MemberId) -> Vec<Later> {
    let of_her = waiting.filter_map(|waiting| {
        let (member, is) = match waiting.order {
            Op::MemberRole { member, role, .. } => (member, LaterIs::Role(role)),
            Op::MemberSuspend { member } => (member, LaterIs::Suspended),
            Op::MemberResume { member } => (member, LaterIs::In),
            Op::MemberRemove { member } => (member, LaterIs::Out),
            // Orders about devices, groups, rules and the account.
            _ => return None,
        };
        let from = waiting.counts_from;
        (member == *whom).then_some(Later { is, from })
    });
    let mut all: Vec<Later> = of_her.collect();
    all.sort_by_key(|later| later.from);
    all
}

/// `None`: she was taken out.
fn stands(row: &Member) -> Option<ColleagueStands> {
    match row.state {
        MemberState::Invited | MemberState::Pending => Some(ColleagueStands::Invited {
            by: row.invite.as_ref().and_then(|invite| invite.inviter),
        }),
        MemberState::Active => Some(ColleagueStands::In),
        MemberState::Suspended => Some(ColleagueStands::Suspended),
        MemberState::Removed => None,
    }
}

/// The right of somebody at the moment in which an entry is made.
fn right_of(behind: &Behind<'_>, whom: SharedWith) -> Result<RightStands, NotChanged> {
    let who = who(behind.team, behind.list, behind.now)?;
    Ok(RightStands::of(who.list().state(), whom))
}

/// Whether nothing is left to do for this role.
fn has(stands: RightStands, role: SharedAs) -> bool {
    match stands {
        RightStands::Counts(now) => now == role,
        RightStands::Waits { role: later, .. } => later == role,
        RightStands::NotThere => false,
    }
}

fn just_read<'a>(behind: &Behind<'a>) -> Result<JustRead<'a>, NotChanged> {
    let restores = Arc::clone(behind.list.restores());
    JustRead::of(behind.team, behind.list, restores, behind.me, behind.now)
        .map_err(|why| not_changed(behind.list.space(), why.into()))
}

fn order(change: RightChange) -> SpaceOrder {
    SpaceOrder {
        op: change.op,
        keys: change.keys,
    }
}

fn not_changed(space: SpaceId, why: NoOrder) -> NotChanged {
    match why {
        NoOrder::Refused(why) => NotChanged::Refused(why),
        NoOrder::Lists(NoNewKey::NotMine(why)) => NotChanged::NoKey(why),
        NoOrder::Lists(NoNewKey::Refused(why)) => NotChanged::by_list(space, why),
        NoOrder::Lists(why) => NotChanged::Fault(Fault::NoNewKey(why)),
        // No order here has a passkey.
        why @ (NoOrder::AnotherPasskey | NoOrder::ListMoved) => {
            NotChanged::Fault(Fault::Computer(why.to_string()))
        }
    }
}

fn not_ordered(why: NotOrdered) -> Fault {
    match why {
        NotOrdered::Entry(why) => why.into(),
        // The others are about rules, sealed notes and the signatures of other people, and no order here has one.
        why @ (NotOrdered::Outside(_)
        | NotOrdered::TooNew(_)
        | NotOrdered::Empty
        | NotOrdered::NotAnOrder
        | NotOrdered::Text(_)
        | NotOrdered::OtherOrder
        | NotOrdered::OtherNote
        | NotOrdered::SignedAlready
        | NotOrdered::EnoughSigned
        | NotOrdered::DoesNotCount) => Fault::Computer(why.to_string()),
    }
}

fn too_long(why: azlin_teamlog::TooLong) -> Fault {
    Fault::Computer(why.to_string())
}

/// The form of `people.json`.
const FORM: u32 = 1;

/// The answers whose six words were compared on this computer, by the number of the person. Nobody else has to know it, and it is no secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareNotes {
    form: u32,
    /// The hash of the answer ([`Compared::mark`]).
    compared: BTreeMap<String, String>,
}

impl CompareNotes {
    const fn none() -> CompareNotes {
        CompareNotes {
            form: FORM,
            compared: BTreeMap::new(),
        }
    }

    fn read(folder: &super::AccountFolder) -> Result<CompareNotes, Fault> {
        let path = folder.people();
        match read_json::<CompareNotes>(&path)? {
            None => Ok(CompareNotes::none()),
            Some(notes) if notes.form == FORM => Ok(notes),
            Some(_) => Err(Fault::Computer(format!(
                "{} was written by another version of this program",
                path.display()
            ))),
        }
    }

    /// A note that cannot be read is the same as another answer: the person compares the words.
    fn knows(&self, seen: SeenAnswer) -> AnswerSeen {
        let member = seen.answer().invitation().member;
        let Some(mark) = self.compared.get(&member.to_string()) else {
            return AnswerSeen::New(seen);
        };
        let before = mark.parse::<Hash48>().ok();
        match before.map(|mark| seen.clone().compared_before(&mark)) {
            Some(Ok(compared)) => AnswerSeen::ComparedBefore(compared),
            Some(Err(_)) | None => AnswerSeen::Another(seen),
        }
    }

    /// Writes down that the words of this answer were compared, and forgets everybody whose invitation is not open any more.
    fn compared(&mut self, answer: &Compared, is_open: impl Fn(&MemberId) -> bool) {
        let member = answer.answer().invitation().member;
        self.compared
            .retain(|member, _| member.parse().is_ok_and(|member| is_open(&member)));
        self.compared
            .insert(member.to_string(), answer.mark().to_string());
    }
}

#[cfg(test)]
#[path = "people_test.rs"]
mod people_test;
