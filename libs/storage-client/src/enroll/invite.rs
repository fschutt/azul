//! Letting another person into the account, as far as the one who invites does it.
//!
//! Three texts go back and forth, over any way that the two have: a mail, a chat, a stick.
//!
//! | who | what |
//! |---|---|
//! | Anna | writes into the team log that she invites somebody ([`NewInvitation`]), and sends Bob a line ([`Invitation`]) |
//! | Bob | is asked by his program whether he wants to come into this account. It draws his keys and shows an [`Answer`] and six words ([`NewPerson`](super::NewPerson)) |
//! | Anna | pastes the answer. Bob reads his six words to her, and they are the ones on her screen. Her computer signs beside his first entry ([`Compared::welcome`]) |
//! | Bob | pastes what comes back. His program signs the entry too and sends it |
//!
//! Why not with one line? Whoever reads the mail with the line could be faster than Bob and come in as Bob. So nobody comes in
//! before Anna has compared the words, and they are made of everything in the answer. Bob's own device signs the entry with which
//! he comes in, and that entry names its place in the log. Bob cannot read the log yet, so Anna's computer tells him the place.
//!
//! When somebody else changes the team meanwhile, the place is taken, and Anna's computer signs once more for the same answer.
//! It takes the keys of the answer that she compared, and nobody has to read six words again ([`SeenAnswer::compared_before`]).

use std::collections::BTreeSet;

use azlin_cluster_map::address::{
    AccountAddress, AccountNumber, PersonAddress, PersonInvitation, StorageAddress,
};
use azlin_regbase::SealPublic;
use azlin_seams::{hash48, AccountId, Entropy, GroupId, Hash48, KeyId, MemberId, MemberKind};
use azlin_teamlog::{invite_hash, InviteSecret, MemberState, Op, Role, TeamState};
use azlin_wire::verbs::TeamChange;

use super::{
    answer::{Answer, NoAnswer, Welcome},
    entry::{Inside, NoEntry, Order},
    own_keys::NoKeys,
    person::only_entries,
};
use crate::new_keys::names::{EntryNames, Name};

/// As what somebody is invited. Who comes in as more is raised by an owner afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvitedAs {
    Member,
    Guest,
}

impl InvitedAs {
    /// The role that the log has for it.
    #[must_use]
    pub const fn role(self) -> Role {
        match self {
            InvitedAs::Member => Role::Member,
            InvitedAs::Guest => Role::Guest,
        }
    }

    const fn number(self) -> u8 {
        match self {
            InvitedAs::Member => 1,
            InvitedAs::Guest => 2,
        }
    }

    const fn from_number(number: u8) -> Option<InvitedAs> {
        match number {
            1 => Some(InvitedAs::Member),
            2 => Some(InvitedAs::Guest),
            _ => None,
        }
    }
}

/// The form of the bytes of an invitation.
const FORM: u8 = 1;

/// The bytes of the secret.
const SECRET: usize = 32;

/// What the line says that Bob gets. It gives no right yet: with it he can ask to be let in.
///
/// His program shows him all of it before he says yes: the storage and the account, the role, and whether a company can open his
/// files. It has no name in it. Whoever writes the line could put any name there, so the names are read from the signed log when
/// Bob is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub account: AccountId,
    /// The number under which the log has Bob from the invitation on.
    pub member: MemberId,
    pub role: InvitedAs,
    /// The recovery key of the company. When it is there, the holders of that key can open the files of this person if the rules of
    /// the company are kept to. Bob hears of it now, and not after he has put his files there.
    pub company: Option<KeyId>,
    /// The log has the hash of it.
    pub secret: InviteSecret,
}

/// The bytes are no invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoInvitation {
    #[error("this invitation was made by a newer version")]
    Newer,
    #[error("this invitation is damaged")]
    Damaged,
}

impl Invitation {
    /// What a line says that was read with [`AzlinText::read`](azlin_cluster_map::address::AzlinText::read).
    ///
    /// # Errors
    ///
    /// See [`NoInvitation`].
    pub fn read(line: &PersonAddress) -> Result<Invitation, NoInvitation> {
        let account = AccountId::from_bytes(*line.account.account.bytes());
        Invitation::from_bytes(account, line.invitation.bytes())
    }

    /// The line for Bob, with a server of the storage in it.
    ///
    /// # Errors
    ///
    /// Never for an invitation of this program. Its length is one of two, and the reader of the lines takes both.
    pub fn line(&self, storage: StorageAddress) -> Result<PersonAddress, NoInvitation> {
        Ok(PersonAddress {
            account: AccountAddress {
                storage,
                account: AccountNumber::from_bytes(*self.account.as_bytes()),
            },
            invitation: PersonInvitation::new(self.to_bytes()).ok_or(NoInvitation::Damaged)?,
        })
    }

    /// Everything but the account, which stands beside it: the form, the person, the role, the key of the company or a 0, the secret.
    pub(super) fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![FORM];
        out.extend_from_slice(self.member.as_bytes());
        out.push(self.role.number());
        match &self.company {
            None => out.push(0),
            Some(company) => {
                out.push(1);
                out.extend_from_slice(company.as_bytes());
            }
        }
        out.extend_from_slice(&self.secret.0);
        out
    }

    pub(super) fn from_bytes(account: AccountId, bytes: &[u8]) -> Result<Invitation, NoInvitation> {
        let mut rest = bytes;
        let [form] = take(&mut rest)?;
        if form != FORM {
            return Err(NoInvitation::Newer);
        }
        let member = MemberId::from_bytes(take(&mut rest)?);
        let [role] = take(&mut rest)?;
        let role = InvitedAs::from_number(role).ok_or(NoInvitation::Damaged)?;
        let [has_company] = take(&mut rest)?;
        let company = match has_company {
            0 => None,
            1 => Some(KeyId::from_bytes(take(&mut rest)?)),
            _ => return Err(NoInvitation::Damaged),
        };
        let secret: [u8; SECRET] = take(&mut rest)?;
        if !rest.is_empty() {
            return Err(NoInvitation::Damaged);
        }
        Ok(Invitation {
            account,
            member,
            role,
            company,
            secret: InviteSecret(secret),
        })
    }
}

fn take<const N: usize>(from: &mut &[u8]) -> Result<[u8; N], NoInvitation> {
    let (bytes, rest) = from.split_first_chunk().ok_or(NoInvitation::Damaged)?;
    *from = rest;
    Ok(*bytes)
}

/// How an invitation stands in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvitationStands {
    /// The log has nobody with this number.
    NotThere,
    /// Nobody has come in with it so far.
    Open,
    /// The person is in.
    Joined,
    /// It was taken back, or the person was taken out.
    Out,
}

impl InvitationStands {
    /// What the log says about `member`.
    #[must_use]
    pub fn of(log: &TeamState, member: &MemberId) -> InvitationStands {
        match log.member(member).map(|row| row.state) {
            None => InvitationStands::NotThere,
            Some(MemberState::Invited | MemberState::Pending) => InvitationStands::Open,
            Some(MemberState::Active | MemberState::Suspended) => InvitationStands::Joined,
            Some(MemberState::Removed) => InvitationStands::Out,
        }
    }
}

/// An invitation that is not in the log yet. The number of the person and the secret are drawn once, so when the first try gets no
/// answer, the next one writes the same invitation and not a second one.
#[derive(Debug)]
pub struct NewInvitation {
    member: MemberId,
    role: InvitedAs,
    groups: BTreeSet<GroupId>,
    secret: InviteSecret,
    names: Option<EntryNames>,
}

impl NewInvitation {
    /// `groups`: those in which the person begins.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(
        role: InvitedAs,
        groups: BTreeSet<GroupId>,
        ent: &mut dyn Entropy,
    ) -> Result<NewInvitation, NoKeys> {
        let member = MemberId::generate(ent)?;
        let mut secret = [0; SECRET];
        ent.fill(&mut secret)?;
        Ok(NewInvitation {
            member,
            role,
            groups,
            secret: InviteSecret(secret),
            names: None,
        })
    }

    /// With the name of the person, and the address to which the line goes. They stand sealed beside the entry, so the people of the
    /// account see who is meant before he is in, and a server sees that there is something.
    #[must_use]
    pub fn named(self, name: Name, mail: Option<Name>) -> NewInvitation {
        let names = Some(EntryNames::Person {
            name,
            mail,
            device: None,
        });
        NewInvitation { names, ..self }
    }

    #[must_use]
    pub const fn member(&self) -> MemberId {
        self.member
    }

    /// The entry for the log. The device that makes it belongs to an owner or an admin, or to somebody who administers all of the groups.
    ///
    /// The name goes along when `inside` has the key of the names ([`Inside::with_names`]). Without the key the invitation is as good, and
    /// the list shows a number.
    ///
    /// # Errors
    ///
    /// The person of this device may invite nobody ([`NoEntry::Refused`]), or this device is not in the account.
    pub fn change(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoEntry> {
        let order = Op::MemberInvite {
            member: self.member,
            kind: MemberKind::Person,
            role: self.role.role(),
            invite_hash: invite_hash(&self.secret),
            groups: self.groups.clone(),
            app: None,
        };
        let order = match (&self.names, inside.names) {
            (Some(names), Some(key)) => {
                Order::named(order, names, key, ent).map_err(NoEntry::from)?
            }
            (Some(_), None) | (None, _) => order.into(),
        };
        Ok(only_entries(inside.sign(vec![order], ent)?.entries)?)
    }

    /// The invitation as Bob gets it, once `log` has the entry. Whether a company can open his files is decided by the rules of the
    /// account at the moment of the entry, so it is read from there.
    ///
    /// # Errors
    ///
    /// How the invitation stands, when it is not open.
    pub fn invitation(&self, log: &TeamState) -> Result<Invitation, InvitationStands> {
        match InvitationStands::of(log, &self.member) {
            InvitationStands::Open => Ok(Invitation {
                account: log.account(),
                member: self.member,
                role: self.role,
                company: company_of(log, &self.member).map(id_of),
                secret: self.secret.clone(),
            }),
            other @ (InvitationStands::NotThere
            | InvitationStands::Joined
            | InvitationStands::Out) => Err(other),
        }
    }
}

/// The recovery key of the company, when it can open the files of this person.
fn company_of<'a>(log: &'a TeamState, member: &MemberId) -> Option<&'a SealPublic> {
    let row = log.member(member)?;
    log.escrow_pub().filter(|_| row.managed)
}

/// The name of a key to which something is sealed.
pub(super) fn id_of(key: &SealPublic) -> KeyId {
    KeyId::of_sealing(key.suite(), key.keys())
}

/// Why an invitation is not taken back.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotWithdrawn {
    /// Nobody can take it back any more. Whoever is in is taken out like everybody else, and then the groups and spaces need new keys.
    #[error("this invitation is not open any more")]
    NotOpen(InvitationStands),
    #[error(transparent)]
    Entry(#[from] NoEntry),
}

/// The change that takes an open invitation back. From then on the line opens nothing.
///
/// # Errors
///
/// See [`NotWithdrawn`].
pub fn withdraw(
    inside: &Inside<'_>,
    member: &MemberId,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NotWithdrawn> {
    match InvitationStands::of(&inside.log, member) {
        InvitationStands::Open => {}
        other @ (InvitationStands::NotThere | InvitationStands::Joined | InvitationStands::Out) => {
            return Err(NotWithdrawn::NotOpen(other))
        }
    }
    let order = Op::MemberRemove { member: *member };
    let signed = inside.sign(vec![order], ent)?;
    Ok(only_entries(signed.entries).map_err(NoEntry::from)?)
}

/// An answer that was read. It says nothing yet about who has written it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenAnswer(Answer);

/// Another answer than the one whose words were compared. The person compares the words of this one, or she finds out who has sent it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this is another answer than the one whose words you have compared")]
pub struct OtherAnswer;

/// The domain of the hash of an answer.
const COMPARED_DOMAIN: &str = "azlin-answer-compared-v1";

impl SeenAnswer {
    /// Reads the text that Bob has sent.
    ///
    /// # Errors
    ///
    /// The text is no answer to an invitation, or it is not whole.
    pub fn from_text(text: &str) -> Result<SeenAnswer, NoAnswer> {
        Answer::from_text(text).map(SeenAnswer)
    }

    #[must_use]
    pub const fn answer(&self) -> &Answer {
        &self.0
    }

    /// Bob has read his six words aloud, and Anna says that they are the ones on her screen. Nothing but her answer calls this.
    #[must_use]
    pub fn same_words(self) -> Compared {
        Compared(self.0)
    }

    /// The same answer once more. `mark` is what this device has written down when the words were compared ([`Compared::mark`]).
    ///
    /// # Errors
    ///
    /// It is another answer, for example one with other keys in it.
    pub fn compared_before(self, mark: &Hash48) -> Result<Compared, OtherAnswer> {
        let compared = Compared(self.0);
        if compared.mark() == *mark {
            Ok(compared)
        } else {
            Err(OtherAnswer)
        }
    }
}

/// An answer of which a person has said that it is Bob's. Only such a one gets a signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compared(Answer);

/// Why a person is not let in. Nothing was signed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotWelcome {
    #[error("this answer is for another account")]
    OtherAccount,
    #[error("the invitation of this answer is not open any more")]
    NotOpen(InvitationStands),
    /// The log has the hash of another secret beside this number.
    #[error("this answer does not belong to an invitation of this account")]
    OtherInvitation,
    /// Only a device of the one who has invited somebody lets him in.
    #[error("somebody else has invited this person and has to let him in")]
    InvitedBy(MemberId),
    /// A service of the company has invited him. Then an owner or an admin lets him in.
    #[error("an owner or an administrator has to let this person in")]
    NeedsAnAdmin,
    /// The line has said something else about the role or about the recovery key of the company than the log says now. Bob has said
    /// yes to the line, so he gets a new one.
    #[error("the rules for this person have changed since the invitation; invite him again")]
    Changed,
    /// The log has a device with this number already.
    #[error("the device of this answer is in the account already")]
    DeviceTaken,
    #[error(transparent)]
    Entry(#[from] NoEntry),
}

impl Compared {
    #[must_use]
    pub const fn answer(&self) -> &Answer {
        &self.0
    }

    /// What this device writes down, so that it can sign for the same answer again. It is no secret.
    #[must_use]
    pub fn mark(&self) -> Hash48 {
        hash48(COMPARED_DOMAIN, &[self.0.as_bytes()])
    }

    /// Signs beside the entry with which Bob comes in, at the next place of the log.
    ///
    /// Everything that is signed is made of the answer that was compared. The log says only whether the invitation is still open and
    /// who has written it. So a server that shows another log cannot put other keys into the entry.
    ///
    /// # Errors
    ///
    /// See [`NotWelcome`].
    pub fn welcome(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<Welcome, NotWelcome> {
        let (answer, log) = (&self.0, &inside.log);
        let asked = answer.invitation();
        if asked.account != log.account() {
            return Err(NotWelcome::OtherAccount);
        }
        let stands = InvitationStands::of(log, &asked.member);
        let row = match (log.member(&asked.member), stands) {
            (Some(row), InvitationStands::Open) => row,
            (_, stands) => return Err(NotWelcome::NotOpen(stands)),
        };
        let open = row
            .invite
            .as_ref()
            .filter(|open| {
                open.hash == invite_hash(&asked.secret) && row.kind == MemberKind::Person
            })
            .ok_or(NotWelcome::OtherInvitation)?;
        let me = inside.own()?.member;
        match open.inviter {
            Some(inviter) if inviter == me => {}
            Some(inviter) => return Err(NotWelcome::InvitedBy(inviter)),
            None => match log.member(&me).map(|me| me.role) {
                Some(Role::Owner | Role::Admin) => {}
                Some(Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest) | None => {
                    return Err(NotWelcome::NeedsAnAdmin)
                }
            },
        }
        let company = company_of(log, &asked.member);
        if row.role != asked.role.role() || company.map(id_of) != asked.company {
            return Err(NotWelcome::Changed);
        }
        if log.device(&answer.device()).is_some() {
            return Err(NotWelcome::DeviceTaken);
        }
        let (behind, at, signatures) = inside.beside(answer.device(), answer.joins(), ent)?;
        Ok(Welcome {
            member: asked.member,
            device: answer.device(),
            behind,
            at,
            by: inside.me.id(),
            signatures,
            company: company.cloned(),
        })
    }
}
