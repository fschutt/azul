//! Finds the signed entries with which a device can check that a right ended, or who made a file request. The other half,
//! the check, is in `right.rs` and `right_space.rs`.
//!
//! Whether somebody may see these entries is not asked here. That is the question of the node.
//!
//! Each answer goes through the same check that the device makes, as if the device had read nothing itself. So a node never
//! sends entries that prove nothing. When something is missing, or there are more entries than a message holds, the answer
//! is [`NotShown`] and never a shorter proof. The node says then that it cannot show the entry, and the device keeps
//! its files.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{Signed, SpaceHead, TeamHead};
use azlin_regbase::{CosignedBy, Place, RequestId};
use azlin_seams::{ChainSeq, DeviceId, GroupId, MemberId, SignatureVerifier, Stamp};
use azlin_spaces::{Authority, EntryRecord, Grantee, SpaceOp, SpaceRole, SpaceState};
use azlin_teamlog::devices::DeviceState;
use azlin_teamlog::roles::is_admin_class;
use azlin_teamlog::rows::RowId;
use azlin_teamlog::state::Life;
use azlin_teamlog::{MemberState, Op, RawEntry, TeamState, Wipe};
use azlin_wire::limits::{PROOF_ENTRIES_MOST, PROOF_MOST};
use azlin_wire::values::{CertificateBytes, List, Setting};
use azlin_wire::verbs::{Cosigner, RightProof, SpaceEntry as SentEntry, TeamEntry};

use crate::right::{own_place, what_ends, Ended, Ends, Me, Reader};
use crate::show::{length, who_signed, Answer, Has, Need, NotShown, LOOK_BACK_MOST};

/// Bytes that the two signed heads, the certificate of their key and what stands around the lists need (est.: a signature set
/// has less than 5 KiB, and the certificate at most 12 KiB).
const HEADS: usize = 32 * 1024;

/// Bytes that the answer of one passkey needs (est.).
const PASSKEY: usize = 2 * 1024;

/// What the row of a device says about its files.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `show_out`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSays {
    /// Nobody has ordered to delete them, or the order does not count: somebody stopped it, or the day in which that can
    /// happen is not over.
    Keep,
    /// An order to delete them counts.
    Erase,
}

/// The entries of a proof, checked. The signed heads are still missing.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RightEntries {
    /// Of the log of the team, in their order.
    pub team: Vec<TeamEntry>,
    /// Of the member list of the space. Empty when the proof is about the account.
    pub space: Vec<SentEntry>,
    /// The entry that the proof is about. It stands in the member list when the proof is about a space, and in the log of
    /// the team otherwise.
    pub entry: Place,
}

impl RightEntries {
    /// The proof with the signed heads and the certificate of the key that signed both. `None`: a message does not hold so
    /// many entries.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the node, once the metadata group has signed the heads.
    #[must_use]
    pub fn with_heads(
        self,
        team_head: Signed<TeamHead>,
        space_head: Option<Signed<SpaceHead>>,
        certificate: CertificateBytes,
    ) -> Option<RightProof> {
        Some(RightProof {
            team: List::new(self.team)?,
            space: List::new(self.space)?,
            team_head,
            space_head: match space_head {
                Some(head) => Setting::Is(head),
                None => Setting::Unset,
            },
            certificate,
        })
    }
}

/// Finds the entries that show that `me` is out of the account: the device was taken out, its member was taken out or
/// locked, or the account was deleted.
///
/// `team` is the state at the head of the log, settled to `now`. `read` gives the entry at a place.
///
/// # Errors
///
/// [`NotShown`]. The node says `revoked` without a proof, and the device closes and keeps everything.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the node, beside `revoked`.
pub fn show_out<E>(
    team: &TeamState,
    me: &Me,
    says: RowSays,
    (signatures, now): (&dyn SignatureVerifier, Stamp),
    read: &mut dyn FnMut(ChainSeq) -> Result<TeamEntry, E>,
) -> Result<RightEntries, NotShown<E>> {
    let what = RowId::Device(me.device);
    let ends = Ends {
        team: own_place(team).ok_or(NotShown::NoEntry { what })?,
        space: None,
        now,
    };
    let place = out_since(team, me).ok_or(NotShown::NoEntry { what })?;
    let mut answer = Answer {
        team,
        until: Some(place),
        read,
        has: Has::default(),
    };
    let found = answer.find(place, what, |entry| {
        what_ends(entry.op.order_in_it(), me).is_some()
    })?;
    let (sent, entry) = found.ok_or(NotShown::NoEntry { what })?;
    let (end, seq) = (what_ends(entry.op.order_in_it(), me), entry.seq);
    let stop = match (end, says) {
        (Some(Ended::Device(Wipe::Erase)), RowSays::Keep) => answer.stopped(&entry)?,
        (Some(Ended::Device(_) | Ended::Member | Ended::Suspended | Ended::Account) | None, _) => {
            None
        }
    };
    let until = stop.as_ref().map_or(seq, |(_, stop)| stop.seq);
    answer.until = Some(until);

    let mut open = vec![Need::Device(me.device)];
    open.extend(who_signed(&entry));
    let role = team.member(&me.member).map(|member| member.role);
    let mut cosigners = answer.of_a_carried(&sent, &entry, &mut open)?;
    if end == Some(Ended::Account) || role.is_some_and(is_admin_class) {
        for (device, cosigner) in beside(team, &sent) {
            open.push(Need::Device(device));
            if cosigners.iter().all(|other| other.by != cosigner.by) {
                cosigners.push(cosigner);
            }
        }
    }
    let sent = TeamEntry {
        cosigners: List::new(cosigners).ok_or(NotShown::TooLong)?,
        names: Setting::Unset,
        ..sent
    };
    answer.has.entries.insert(seq, (sent, entry));
    if let Some((sent, stop)) = stop {
        answer.take(sent, stop, &mut open)?;
    }
    answer.needs(open)?;

    let (sent, space) = fitting(answer.has, Vec::new())?;
    let out = nothing_read(team, signatures).out(me, &sent, &ends);
    Ok(RightEntries {
        entry: out.map_err(NotShown::ProvesNothing)?.entry,
        team: sent,
        space,
    })
}

/// Finds the entries that show that `me` has no right in a space any more: his own grant was taken back, and so was the
/// one of each group that he was in.
///
/// When he lost the right because he left a group, the answer is [`NotShown::NoEntry`]: the member list has no entry about
/// that.
///
/// `team` is the state of the account that has the space, and `space` the one of its member list, both settled to `now`.
///
/// # Errors
///
/// [`NotShown`]. The device closes the space and keeps its files.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the node, beside `forbidden` with an end.
pub fn show_out_of_a_space<E>(
    team: &TeamState,
    space: &SpaceState,
    me: &Grantee,
    (signatures, now): (&dyn SignatureVerifier, Stamp),
    read_team: &mut dyn FnMut(ChainSeq) -> Result<TeamEntry, E>,
    read_space: &mut dyn FnMut(ChainSeq) -> Result<SentEntry, E>,
) -> Result<RightEntries, NotShown<E>> {
    let is_his = |of: &Grantee| match (me, of) {
        (Grantee::Member(member), Grantee::Group(group)) => team.was_in_group(member, group),
        (
            Grantee::Member(_)
            | Grantee::External { .. }
            | Grantee::Group(_)
            | Grantee::Capability(_),
            _,
        ) => me == of,
    };
    let not_there = || NotShown::NoEntry { what: RowId::State };
    let mut ended = Vec::new();
    for grant in space.grants().filter(|grant| is_his(&grant.grantee)) {
        if grant.is_active() {
            return Err(not_there());
        }
        let newest = newest_about(space, &grant.grantee, None).ok_or_else(not_there)?;
        ended.push(newest.seq());
    }
    let last = ended.iter().max().copied().ok_or_else(not_there)?;
    let mut both = Both::new(team, space, last, read_team, read_space);
    both.gather(ended)?;
    let ((of_team, of_space), ends) = both.done(now)?;
    let list = nothing_read(team, signatures).space(space.id(), (&of_team, &of_space), &ends);
    let list = list.map_err(NotShown::ProvesNothing)?;
    let out = list.ended.iter().filter(|(way, _)| is_his(way));
    let entry = out.map(|(_, out)| out.entry).max_by_key(|entry| entry.seq);
    Ok(RightEntries {
        entry: entry.ok_or_else(not_there)?,
        team: of_team,
        space: of_space,
    })
}

/// Finds the entries that show who has made this file request, with its key.
///
/// `team` is the state of the account that has the space, and `space` the one of its member list, both settled to `now`.
///
/// # Errors
///
/// [`NotShown`]. When there is no such request, or it has ended, it is [`NotShown::NoEntry`]. Whether the one who asks may
/// know that is the question of the node.
///
/// Implements planning/architecture.md section 5.12 (Requests).
///
/// Caller: the node, for `space_key_get` with `KeysOf::Request`.
pub fn show_request<E>(
    team: &TeamState,
    space: &SpaceState,
    request: &RequestId,
    (signatures, now): (&dyn SignatureVerifier, Stamp),
    read_team: &mut dyn FnMut(ChainSeq) -> Result<TeamEntry, E>,
    read_space: &mut dyn FnMut(ChainSeq) -> Result<SentEntry, E>,
) -> Result<RightEntries, NotShown<E>> {
    let not_there = || NotShown::NoEntry { what: RowId::State };
    let row = space.request(request).ok_or_else(not_there)?;
    if row.ended_at.is_some() {
        return Err(not_there());
    }
    let sets_it = |record: &&EntryRecord| matches!(record.op(), SpaceOp::RequestSet(set) if set.request == *request);
    let made = space.chain().entries().iter().rev().find(sets_it);
    let made = made.ok_or_else(not_there)?.seq();
    let mut both = Both::new(team, space, made, read_team, read_space);
    both.gather(vec![made])?;
    let ((of_team, of_space), ends) = both.done(now)?;
    let list = nothing_read(team, signatures).space(space.id(), (&of_team, &of_space), &ends);
    let mut list = list.map_err(NotShown::ProvesNothing)?;
    let made = list.requests.remove(request).ok_or_else(not_there)?;
    Ok(RightEntries {
        entry: made.entry,
        team: of_team,
        space: of_space,
    })
}

/// A device that has read nothing of this account.
fn nothing_read<'a>(team: &TeamState, signatures: &'a dyn SignatureVerifier) -> Reader<'a> {
    Reader {
        account: team.account(),
        signatures,
        own: None,
        list: None,
        passkeys: None,
    }
}

/// Whether this device is out of the account: it was taken out, its member was taken out or locked, or the account was
/// deleted. A device that is not in the log at all is not out.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the node, which shows somebody either the end of his account or that of his right in a space.
#[must_use]
pub fn is_out(team: &TeamState, me: &Me) -> bool {
    out_since(team, me).is_some()
}

/// The place from which on this one is out. The entry that ordered it stands there or before it.
fn out_since(team: &TeamState, me: &Me) -> Option<ChainSeq> {
    let device = team.device(&me.device)?;
    if device.member != me.member {
        return None;
    }
    if device.state == DeviceState::Revoked {
        return Some(device.log_seq);
    }
    let places = team.places_of_member(&me.member).rev();
    let is_out = |state: MemberState| match state {
        MemberState::Suspended | MemberState::Removed => true,
        MemberState::Invited | MemberState::Pending | MemberState::Active => false,
    };
    let since = places.take_while(|(_, then)| is_out(then.state)).last();
    if let Some((place, _)) = since {
        return Some(place);
    }
    match team.life() {
        Life::Deleted { by, .. } => Some(by.seq),
        Life::Open => None,
    }
}

/// The devices of this team that signed beside the first one.
fn beside(team: &TeamState, sent: &TeamEntry) -> Vec<(DeviceId, Cosigner)> {
    let all = sent.cosigners.as_slice().iter();
    let devices = all.filter_map(|cosigner| match cosigner.by {
        CosignedBy::Device { device } => {
            team.device(&device)?;
            Some((device, cosigner.clone()))
        }
        CosignedBy::Recovery { .. } => None,
    });
    devices.collect()
}

/// The entries of the log of the team and of the list of a space.
type Lists = (Vec<TeamEntry>, Vec<SentEntry>);

/// The entries, when they fit into one message.
fn fitting<E>(team: Has, space: Vec<SentEntry>) -> Result<Lists, NotShown<E>> {
    let team: Vec<TeamEntry> = team.entries.into_values().map(|(sent, _)| sent).collect();
    let of_team = team
        .iter()
        .map(|sent| length(sent) + PASSKEY * sent.passkeys.as_slice().len());
    let of_space = space
        .iter()
        .map(|sent| sent.entry.as_bytes().len() + sent.signatures.as_bytes().len() + 64);
    let bytes = of_team.chain(of_space).sum::<usize>();
    let count = team.len() + space.len();
    if count > PROOF_ENTRIES_MOST as usize || bytes + HEADS > PROOF_MOST as usize {
        return Err(NotShown::TooLong);
    }
    Ok((team, space))
}

impl<E> Answer<'_, E> {
    /// The entry that stopped an order to delete the files of a device. `None`: the order still waits.
    fn stopped(&mut self, order: &RawEntry) -> Result<Option<(TeamEntry, RawEntry)>, NotShown<E>> {
        let mut waiting = self.team.waiting();
        if waiting.any(|waiting| waiting.place.seq == order.seq) {
            return Ok(None);
        }
        let head = self.team.head().map_or(order.seq, |head| head.seq);
        let mut next = order.seq.next();
        for _ in 0..LOOK_BACK_MOST {
            let Some(place) = next.filter(|place| *place <= head) else {
                break;
            };
            let (sent, entry) = self.entry(place)?;
            let stops_it = matches!(entry.op.order_in_it(), Op::Stop { entry: stopped }
                if stopped.seq == order.seq && stopped.hash == order.hash);
            if stops_it {
                return Ok(Some((sent, entry)));
            }
            next = place.next();
        }
        Err(NotShown::NoEntry { what: RowId::State })
    }
}

/// The newest entry of a member list about somebody's grant, before the place `before` when one is given. An entry that
/// somebody stopped before it counted is none.
fn newest_about<'a>(
    space: &'a SpaceState,
    grantee: &Grantee,
    before: Option<ChainSeq>,
) -> Option<&'a EntryRecord> {
    let entries = space.chain().entries();
    let stopped = entries.iter().filter_map(|record| match record.op() {
        SpaceOp::Stop { entry } => Some(entry.seq),
        SpaceOp::Create { .. }
        | SpaceOp::Grant { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. } => None,
    });
    let stopped: BTreeSet<ChainSeq> = stopped.collect();
    let is_about = |record: &&EntryRecord| match record.op() {
        SpaceOp::Create { first_manager, .. } => Grantee::Member(*first_manager) == *grantee,
        SpaceOp::Grant { to, .. } => to.grantee() == *grantee,
        SpaceOp::Revoke { grantee: of } => of == grantee,
        SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => false,
    };
    let mut earlier = entries.iter().rev().filter(|record| {
        before.is_none_or(|before| record.seq() < before) && !stopped.contains(&record.seq())
    });
    earlier.find(is_about)
}

/// Whether an entry lets the one whom it is about manage the space.
fn lets_manage(record: &EntryRecord) -> bool {
    match record.op() {
        SpaceOp::Create { .. } => true,
        SpaceOp::Grant { role, .. } => role.word() == SpaceRole::Manager,
        SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => false,
    }
}

/// The entries of both lists that are gathered for a proof about a space.
struct Both<'a, E> {
    answer: Answer<'a, E>,
    space: &'a SpaceState,
    read: &'a mut dyn FnMut(ChainSeq) -> Result<SentEntry, E>,
    entries: BTreeMap<ChainSeq, SentEntry>,
}

impl<'a, E> Both<'a, E> {
    /// `last` is the newest entry of the space that is shown.
    fn new(
        team: &'a TeamState,
        space: &'a SpaceState,
        last: ChainSeq,
        read_team: &'a mut dyn FnMut(ChainSeq) -> Result<TeamEntry, E>,
        read_space: &'a mut dyn FnMut(ChainSeq) -> Result<SentEntry, E>,
    ) -> Both<'a, E> {
        let records = space.chain().entries().iter();
        let shown = records.filter(|record| record.seq() <= last);
        let until = shown.map(|record| record.team().seq).max();
        Both {
            answer: Answer {
                team,
                until: Some(until.unwrap_or(ChainSeq::MIN)),
                read: read_team,
                has: Has::default(),
            },
            space,
            read: read_space,
            entries: BTreeMap::new(),
        }
    }

    /// Takes these entries of the space, and each one that gave the signer of another one his right.
    fn gather(&mut self, mut open: Vec<ChainSeq>) -> Result<(), NotShown<E>> {
        open.push(ChainSeq::MIN);
        while let Some(seq) = open.pop() {
            if self.entries.contains_key(&seq) {
                continue;
            }
            if self.entries.len() + self.answer.has.entries.len() >= PROOF_ENTRIES_MOST as usize {
                return Err(NotShown::TooLong);
            }
            let not_there = NotShown::NoEntry { what: RowId::State };
            let record = self.space.chain().get(seq).ok_or(not_there)?;
            let sent = (self.read)(seq).map_err(NotShown::Entry)?;
            let sent = SentEntry {
                cosigners: List::new(Vec::new()).ok_or(NotShown::TooLong)?,
                passkeys: List::new(Vec::new()).ok_or(NotShown::TooLong)?,
                ..sent
            };
            self.entries.insert(seq, sent);
            let mut needs = vec![Need::Device(record.signer())];
            match record.authority() {
                Authority::Manager => open.push(self.why_manager(record, &mut needs)?),
                Authority::Creator
                | Authority::SelfLeave
                | Authority::AdminRevoke
                | Authority::AdminOverride
                | Authority::OwnOrder => {}
            }
            self.answer.needs(needs)?;
        }
        Ok(())
    }

    /// The entry that let the signer of `record` manage the space, himself or through a group.
    fn why_manager(
        &mut self,
        record: &EntryRecord,
        needs: &mut Vec<Need>,
    ) -> Result<ChainSeq, NotShown<E>> {
        let not_there = || NotShown::NoEntry { what: RowId::State };
        let by = record.actor();
        if by.account != self.space.account() {
            // The log of his own account would have to be shown too.
            return Err(not_there());
        }
        if let Some(gave_it) = self.gave(&Grantee::Member(by.member), record.seq()) {
            return Ok(gave_it);
        }
        let named = record.team().seq;
        let after = named.next().ok_or_else(not_there)?;
        let then = self.answer.team.at_place(named);
        let then = then.map_err(|_not_read_so_far| not_there())?;
        let groups = then.groups_of(&by.member, then.stamp());
        self.through_a_group(by.member, record.seq(), (groups, after), needs)
    }

    fn through_a_group(
        &mut self,
        member: MemberId,
        seq: ChainSeq,
        (groups, after): (Vec<GroupId>, ChainSeq),
        needs: &mut Vec<Need>,
    ) -> Result<ChainSeq, NotShown<E>> {
        let mut last = NotShown::NoEntry { what: RowId::State };
        for group in groups {
            let Some(gave_it) = self.gave(&Grantee::Group(group), seq) else {
                continue;
            };
            let before = (self.answer.has.clone(), needs.len());
            match self.answer.why_in_group(member, group, after, needs) {
                Ok(()) => return Ok(gave_it),
                Err(NotShown::Entry(why)) => return Err(NotShown::Entry(why)),
                // Perhaps he is in another group that manages the space.
                Err(why) => last = why,
            }
            self.answer.has = before.0;
            needs.truncate(before.1);
        }
        Err(last)
    }

    /// The entry before `seq` by which this one manages the space, when he did there.
    fn gave(&self, to: &Grantee, seq: ChainSeq) -> Option<ChainSeq> {
        let newest = newest_about(self.space, to, Some(seq))?;
        lets_manage(newest).then_some(newest.seq())
    }

    fn done(self, now: Stamp) -> Result<(Lists, Ends), NotShown<E>> {
        let not_there = || NotShown::NoEntry { what: RowId::State };
        let newest = self.space.chain_head().ok_or_else(not_there)?;
        let ends = Ends {
            team: own_place(self.answer.team).ok_or_else(not_there)?,
            space: Some(Place {
                seq: newest.seq,
                hash: newest.hash,
                restores: self.space.chain().epoch(),
            }),
            now,
        };
        let entries = fitting(self.answer.has, self.entries.into_values().collect())?;
        Ok((entries, ends))
    }
}
