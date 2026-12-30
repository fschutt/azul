//! Who may do something in a space, shown by the signed entries of its member list and of the team log.
//!
//! Two people need that without being able to read the list:
//!
//! - **Bob may send files to the request "invoices" and sees nothing else of the space.** The files are sealed to a key that
//!   the server hands him. He takes it only from an entry that a manager of the space has signed
//!   ([`Reader::who_made`]).
//! - **Anna was taken out of the space.** Her laptop gets no list any more. It believes the entry of a manager
//!   ([`Reader::out_of_a_space`]).
//!
//! Who manages the space is said by the list, and with which key he signs by the team log:
//!
//! ```text
//!  team log   the first entry ──► Carl is invited ──► Carl joins with his phone
//!                                                              │ his key
//!  the space  Dora makes the space ──► Dora lets Carl manage ──► Carl makes the request "invoices"
//! ```
//!
//! ## What these entries cannot show
//!
//! - **That the list is the one of this space.** The number of a space is chosen by whoever makes it, and nothing in its
//!   first entry proves it. So a server that somebody has taken over, *together with a member who may make spaces*, can
//!   show Bob another list with another key. [`MadeBy`] names who made the request and the first entry of the list, and
//!   a second answer with another first entry is an alarm. Anna's laptop has read its list before, and compares.
//! - **That a right was not given back.** A server can hide that Anna was let in again a week later.

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{Place, RequestId};
use azlin_seams::{signing_input, ChainSeq, GroupId, Hash48, MemberId, MemberKind, SpaceId};
use azlin_spaces::{
    FileRequest, Grantee, SpaceEntry, SpaceKind, SpaceOp, SpaceRole, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::roles::is_admin_class;
use azlin_teamlog::Role;
use azlin_wire::verbs::{RightProof, SpaceEntry as SentEntry, TeamEntry};

use crate::refuse::NoProof;
use crate::right::{Ends, Heads, ReadTeam, Reader, Walk};

/// Somebody who manages the space has signed this file request.
///
/// Implements planning/architecture.md section 5.12 (Requests).
///
/// Caller: the client, before it seals a file to the key of the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeBy {
    /// The request with its key. It can have ended since: a server can hide the entry that says so. The files that come
    /// then are still sealed to the devices of the space.
    pub request: FileRequest,
    /// The entry of the member list.
    pub entry: Place,
    /// The member of the account of the space who signed it.
    pub by: MemberId,
    /// The hash of the first entry of the member list. It is the same for each request of this space, for ever.
    pub first_entry: Hash48,
}

/// Somebody has no right in a space any more, and that is shown.
///
/// It does not say that nobody has let him in again since. So the device closes the space, and before it deletes the last
/// copy of something it asks the person.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the client, after `forbidden` with an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfSpace {
    /// The entry of the member list that ended it.
    pub entry: Place,
    /// The member of the account of the space who signed it. It can be he himself: he left.
    pub by: MemberId,
}

/// What the entries of a proof say about a space.
#[derive(Debug)]
pub(crate) struct List {
    first_entry: Option<Hash48>,
    /// Everybody whose grant lets him manage the space.
    managers: BTreeSet<Grantee>,
    /// Whose grant was taken back, and by whom.
    pub(crate) ended: BTreeMap<Grantee, OutOfSpace>,
    pub(crate) requests: BTreeMap<RequestId, MadeBy>,
    /// The highest place of the team log that an entry has named. Whoever signs a later one has read at least that far.
    named: ChainSeq,
}

impl List {
    fn new() -> List {
        List {
            first_entry: None,
            managers: BTreeSet::new(),
            ended: BTreeMap::new(),
            requests: BTreeMap::new(),
            named: ChainSeq::MIN,
        }
    }
}

/// Who signed an entry of the space, as the team log shows him.
#[derive(Clone, Copy, Debug)]
struct Signer {
    member: MemberId,
    kind: MemberKind,
    role: Role,
}

/// The entry of a message. The signatures beside the first one are left out: none of the entries here needs them.
pub(crate) fn read_entry(sent: &SentEntry) -> Option<SpaceEntry> {
    let domain = signing_input(&SPACE_CHAIN_DOMAIN, &[]);
    let text = sent.entry.as_bytes().strip_prefix(domain.as_slice())?;
    let signatures = sent.signatures.as_bytes().to_vec();
    SpaceEntry::read(text, signatures, Vec::new(), Vec::new()).ok()
}

impl Reader<'_> {
    /// Checks that somebody who manages the space has signed this file request, with this key.
    ///
    /// Example: Bob wants to send an invoice. A server that somebody has taken over gives him a key of its own. It has no
    /// entry of a manager with that key, so Bob hears an error here and sends nothing.
    ///
    /// # Errors
    ///
    /// [`NoProof`]. Nothing is sent. [`NoProof::who_is_wrong`] says whether to ask another server.
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: the client, before the first file for a request.
    pub fn who_made(
        &self,
        space: SpaceId,
        request: &RequestId,
        proof: &RightProof,
        heads: &Heads<'_>,
    ) -> Result<MadeBy, NoProof> {
        let ends = self.ends(proof, heads, space)?;
        let both = (proof.team.as_slice(), proof.space.as_slice());
        let mut list = self.space(space, both, &ends)?;
        list.requests.remove(request).ok_or(NoProof::NotAsked)
    }

    /// Checks that every right that `me` has in the space, as far as this device has read the list, was taken back by
    /// somebody who may do that.
    ///
    /// Example: Anna is in the space herself and as a member of "sales". A server shows the entry that ended the one, and
    /// says nothing of the other. She is not out.
    ///
    /// # Errors
    ///
    /// [`NoProof`]. The device closes the space and keeps everything. A device that has never read the list has no files of
    /// the space, and hears [`NoProof::OwnLogNotRead`].
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the client, after `forbidden` with an end.
    pub fn out_of_a_space(
        &self,
        space: SpaceId,
        me: &Grantee,
        proof: &RightProof,
        heads: &Heads<'_>,
    ) -> Result<OutOfSpace, NoProof> {
        let ends = self.ends(proof, heads, space)?;
        let own = self.list.ok_or(NoProof::OwnLogNotRead)?;
        let newest = own.space.chain_head().ok_or(NoProof::OwnLogNotRead)?.seq;
        let is_the_same_history = Some(own.log.restores()) == ends.space.map(|end| end.restores);
        if own.space.id() != space || !is_the_same_history {
            return Err(NoProof::OwnLogNotRead);
        }
        let list = self.space(
            space,
            (proof.team.as_slice(), proof.space.as_slice()),
            &ends,
        )?;
        let mut ways = own.space.active_grants().map(|grant| grant.grantee);
        let is_still_there = ways.any(|way| {
            let ended = list.ended.get(&way);
            self.is_his(me, &way, &ends) && ended.is_none_or(|out| out.entry.seq <= newest)
        });
        if is_still_there {
            return Err(NoProof::NotAsked);
        }
        let ended = list.ended.iter();
        let of_his = ended.filter(|(way, _)| self.is_his(me, way, &ends));
        let last = of_his.map(|(_, out)| *out).max_by_key(|out| out.entry.seq);
        last.ok_or(NoProof::NotAsked)
    }

    /// Whether a grant is one of this person: his own, or one of a group that he is in as far as this device knows.
    fn is_his(&self, me: &Grantee, of: &Grantee, ends: &Ends) -> bool {
        match (me, of) {
            (Grantee::Member(member), Grantee::Group(group)) => {
                let team = self.own.map(|own| own.team);
                let newest = team.and_then(|team| team.at_place(team.head()?.seq).ok());
                newest.is_some_and(|then| then.groups_of(member, ends.now).contains(group))
            }
            (Grantee::Member(_), Grantee::Member(_))
            | (Grantee::Member(_), Grantee::External { .. } | Grantee::Capability(_))
            | (Grantee::External { .. } | Grantee::Group(_) | Grantee::Capability(_), _) => {
                me == of
            }
        }
    }

    /// Checks the entries of both lists. Each entry of the space is signed by a member who had the right to it by the ones
    /// before it.
    pub(crate) fn space(
        &self,
        id: SpaceId,
        (team, sent): (&[TeamEntry], &[SentEntry]),
        ends: &Ends,
    ) -> Result<List, NoProof> {
        let end = ends.space.ok_or(NoProof::NotAsked)?;
        let team = self.team(team, ends, None)?;
        let own = self
            .list
            .filter(|own| own.space.id() == id && own.log.restores() == end.restores);
        // Up to there the list of this device says who manages the space, and after it these entries do.
        let mut known = own.and_then(|own| Some((own.space, own.space.chain_head()?.seq)));
        let mut walk = Walk {
            end,
            own: self
                .list
                .filter(|own| own.space.id() == id)
                .map(|own| own.log),
            before: None,
        };
        let mut list = List::new();
        for (number, sent) in sent.iter().enumerate() {
            let entry = read_entry(sent).ok_or(NoProof::NotAnEntry { number })?;
            let text = &entry.text;
            if text.space != id {
                return Err(NoProof::NotAsked);
            }
            let place = Place {
                seq: text.seq,
                hash: entry.hash,
                restores: text.epoch,
            };
            walk.next(place, text.prev)?;
            if let Some((space, _)) = known.filter(|(_, newest)| *newest < text.seq) {
                let grants = space.active_grants();
                let managing = grants.filter(|grant| grant.role.word() == SpaceRole::Manager);
                list.managers = managing.map(|grant| grant.grantee).collect();
                known = None;
            }
            let by = self.signer_in_space(&team, &entry, place, &mut list, ends)?;
            self.apply(&team, &entry, (place, by), &mut list, ends)?;
        }
        Ok(list)
    }

    /// Who signed an entry of the space, with a key that the team log shows.
    fn signer_in_space(
        &self,
        team: &ReadTeam<'_>,
        entry: &SpaceEntry,
        place: Place,
        list: &mut List,
        ends: &Ends,
    ) -> Result<Signer, NoProof> {
        let place = place.seq;
        let text = &entry.text;
        if text.team.seq > ends.team.seq || text.team.restores > ends.team.restores {
            return Err(NoProof::TooEarly {
                named: text.team,
                shown: ends.team,
            });
        }
        list.named = list.named.max(text.team.seq);
        let after = list.named.next().ok_or(NoProof::OutOfOrder { place })?;
        let not_shown = NoProof::SignerNotShown { place };
        let ReadTeam { account, check, .. } = team;
        let machine = account.devices.get(&text.signer);
        let machine = machine.filter(|machine| machine.came < after);
        let Some(machine) = machine else {
            return Err(not_shown);
        };
        let signed = text.preimage();
        let signed = signed.map_err(|_too_long| NoProof::DoesNotFit { place })?;
        if !check.signed(&machine.key, &signed, &entry.sig) {
            return Err(NoProof::BadSignature { place });
        }
        self.was_there(account, (text.signer, after), None, ends)?;
        let member = machine.member;
        let Some(person) = account.members.get(&member) else {
            return Err(not_shown);
        };
        let role = check
            .role_at(person, &member, (after, ends.now))
            .ok_or(not_shown)?;
        Ok(Signer {
            member,
            kind: person.kind,
            role,
        })
    }

    /// Checks that the signer may do what the entry says, and notes it.
    fn apply(
        &self,
        team: &ReadTeam<'_>,
        entry: &SpaceEntry,
        (place, by): (Place, Signer),
        list: &mut List,
        ends: &Ends,
    ) -> Result<(), NoProof> {
        let seq = place.seq;
        let Signer { member, kind, role } = by;
        let is_first = seq == ChainSeq::MIN;
        // The list begins with the entry that made the space.
        if is_first != list.first_entry.is_none() {
            return Err(NoProof::NotAsked);
        }
        let itself = Grantee::Member(member);
        let is_person = kind == MemberKind::Person;
        let manages = is_person && self.manages(team, &by, list, ends);
        let is_admin = is_person && is_admin_class(role);
        let may = match &entry.text.op {
            SpaceOp::Create {
                kind,
                first_manager,
                ..
            } => {
                if !is_first || !entry.text.prev.is_zero() {
                    return Err(NoProof::DoesNotFit { place: seq });
                }
                list.first_entry = Some(entry.hash);
                list.managers.insert(Grantee::Member(*first_manager));
                // Whether the rules of the account let every member make such a space is not shown here.
                is_person
                    && match kind {
                        SpaceKind::Root => role == Role::Owner,
                        SpaceKind::SystemAudit => is_admin,
                        SpaceKind::PrivateMember => role != Role::Guest && *first_manager == member,
                        SpaceKind::Shared
                        | SpaceKind::Team
                        | SpaceKind::Inbox
                        | SpaceKind::Conversation => role != Role::Guest,
                    }
            }
            SpaceOp::Grant {
                to, role: given, ..
            } => {
                let grantee = to.grantee();
                let will_manage = given.word() == SpaceRole::Manager;
                list.ended.remove(&grantee);
                if will_manage {
                    list.managers.insert(grantee);
                } else {
                    list.managers.remove(&grantee);
                }
                // An administrator of the account gives a manager to a space that has none left. That it had none, and that
                // as many administrators signed as the rules ask for, is checked by every member and not shown here.
                manages || (is_admin && will_manage)
            }
            SpaceOp::Revoke { grantee } => {
                let out = OutOfSpace {
                    entry: place,
                    by: member,
                };
                list.managers.remove(grantee);
                list.ended.insert(*grantee, out);
                manages || is_admin || *grantee == itself
            }
            SpaceOp::RequestSet(request) => {
                let first_entry = list.first_entry.ok_or(NoProof::NotAsked)?;
                let made = MadeBy {
                    request: request.clone(),
                    entry: place,
                    by: member,
                    first_entry,
                };
                list.requests.insert(request.request, made);
                manages
            }
            SpaceOp::RequestEnd { request } => {
                list.requests.remove(request);
                manages
            }
            // These give nobody a right, and they take none away.
            SpaceOp::Rekey { .. }
            | SpaceOp::History { .. }
            | SpaceOp::Keep(_)
            | SpaceOp::LogEndAdd { .. } => true,
            // It can stop one of the others here, and nobody shows an order that was stopped.
            SpaceOp::Stop { .. } => return Err(NoProof::NotAsked),
        };
        if may {
            Ok(())
        } else {
            Err(NoProof::NoRight { place: seq })
        }
    }

    /// Whether the signer manages the space, himself or through a group.
    fn manages(&self, team: &ReadTeam<'_>, by: &Signer, list: &List, ends: &Ends) -> bool {
        list.managers.iter().any(|manager| match manager {
            Grantee::Member(member) => *member == by.member,
            Grantee::Group(group) => self.is_in(team, by, *group, (list.named, ends)),
            // Nobody has shown the log of his account here.
            Grantee::External { .. } | Grantee::Capability(_) => false,
        })
    }

    /// Whether the signer was in a group when the team log stood at `named`.
    fn is_in(
        &self,
        team: &ReadTeam<'_>,
        by: &Signer,
        group: GroupId,
        (named, ends): (ChainSeq, &Ends),
    ) -> bool {
        let shown = |until: ChainSeq| {
            until.next().is_some_and(|after| {
                let who = (&by.member, by.role);
                team.account.is_in_before(who, group, (after, ends.now))
            })
        };
        let Some(own) = self.own_until(ends) else {
            return shown(named);
        };
        let Some(newest) = own.team.head().map(|head| head.seq) else {
            return shown(named);
        };
        let Ok(then) = own.team.at_place(named.min(newest)) else {
            return false;
        };
        let was_in = then.groups_of(&by.member, then.stamp()).contains(&group);
        if named <= newest {
            was_in
        } else if was_in {
            shown(named)
        } else {
            // An entry that this device has not read yet has to have brought him in.
            shown(named) && !shown(newest)
        }
    }
}
