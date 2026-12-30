//! The signed entries that prove that a right ended, or who made a file request.
//!
//! A device that hears "you are out" gets these entries with it and checks them itself, so a server that lies cannot take anybody's files away. The
//! code that finds them here also runs the check of the device over them (`azlin_guest_proof`), as if the device had read nothing before.
//!
//! | who asks | he gets the proof |
//! |---|---|
//! | Anna's laptop, which Carl took out | [`of_an_end`], behind `revoked` |
//! | Anna, whose right in the folder "photos" ended | [`of_an_end`], behind `forbidden` |
//! | Bob, who sends files to the request "invoices" | [`of_request`], for `space_key_get` |
//!
//! When something is missing, or there are more entries than a message holds, the answer is [`Shown::NotHere`] and never a shorter proof. The device
//! closes then and keeps everything. A row that cannot be read is an error of its own: another server can perhaps read it.
//!
//! Whether somebody may see these entries is not asked here. Whoever calls this has asked it: [`may`](crate::check::may) said that his right ended, or
//! [`given`](super::spaces::give::given) said that he may see the request.

use std::sync::Arc;

use azlin_chain::{Signed, SpaceHead, TeamHead};
use azlin_creds::Certificate;
use azlin_guest_proof::{
    is_out, show_out, show_out_of_a_space, show_request, Me, NotShown, RightEntries, RowSays,
};
use azlin_regbase::{AccountId, LeaderTime, Place, RequestId, SpaceId};
use azlin_seams::ChainSeq;
use azlin_spaces::{Grantee, SpaceState};
use azlin_teamlog::rows::RowId;
use azlin_wire::head::Header;
use azlin_wire::values::CertificateBytes;
use azlin_wire::verbs::{RightProof, SpaceEntry, TeamEntry};

use super::guests::{team_to_sign, TeamToSign};
use super::spaces::fetch::space_head_of;
use super::spaces::list_now;
use super::team_log::NoTeam;
use super::Checks;
use crate::check::{Asker, Whether, Who};
use crate::entries::{EntryKey, LogOf};
use crate::erase_rows::Owner;
use crate::error::StoreError;
use crate::store::RegistryRead;

/// Whether this server can show the entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// It can, as soon as the metadata group has signed the heads.
    Proof(Box<Unsigned>),
    /// It cannot, and the reason is for the log of the server. Example: the operator closed the account, and nobody of the team has signed that.
    NotHere(NotShown<StoreError>),
}

/// The entries of a proof with the ends of the lists that they stand in. All of it was read out of one state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsigned {
    entries: RightEntries,
    /// The end of the team log. The metadata group signs it.
    pub team: TeamHead,
    /// The end of the member list, when the proof is about a space. The metadata group signs it too.
    pub space: Option<SpaceHead>,
}

impl Unsigned {
    /// The entry that ended the right, for `HowEnded::ByEntry`, or the one that made the request.
    #[must_use]
    pub const fn entry(&self) -> Place {
        self.entries.entry
    }

    /// The proof, as it goes to the device. `None`: a head is missing, or one of them names another end than the entries were read with. The same head
    /// may have been signed a minute ago: that is one with an earlier time.
    ///
    /// `certificate` is the one of the key that signed the heads, and both have to be signed with this one. Example: the key changes every 30 days, and
    /// one head was signed a moment before that. Then the answer is `None` too, and the next one is right. The device needs the certificate, because it
    /// can have been off for months, and whoever is out gets no new credential.
    ///
    /// Caller: the node, after the metadata group has signed [`Unsigned::team`] and [`Unsigned::space`].
    #[must_use]
    pub fn signed(
        self,
        team: Signed<TeamHead>,
        space: Option<Signed<SpaceHead>>,
        certificate: &Certificate,
    ) -> Option<RightProof> {
        let place = space.as_ref().map(|head| head.told().place);
        let is_right = team.told().place == self.team.place
            && place == self.space.as_ref().map(|head| head.place);
        let key = certificate.cred_pub.id();
        let of_this_key =
            team.signer() == key && space.as_ref().is_none_or(|head| head.signer() == key);
        if !is_right || !of_this_key {
            return None;
        }
        let certificate = CertificateBytes::new(certificate.encode().ok()?)?;
        self.entries.with_heads(team, space, certificate)
    }
}

/// Shows why the one who asked `whether` has no right any more: he, his device or his account was taken out of the account, or his right in the space
/// ended. `now` is the clock of this server before it has read as far as the leader, as for [`team_to_sign`].
///
/// Whoever is out of the account gets the proof of that, whatever he has asked for.
///
/// # Errors
///
/// A row cannot be read.
///
/// Caller: the node, when [`may`](crate::check::may) said `Ended` or `Revoked`.
pub fn of_an_end(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    whether: &Whether,
    now: LeaderTime,
) -> Result<Shown, StoreError> {
    let who = match &whether.asker {
        Asker::Known(known) => known.who,
        Asker::Stranger | Asker::OtherNode => return Ok(nobody_signed_one()),
    };
    let Some(team) = team_of(rows, checks, &who.account, now)? else {
        return Ok(nobody_signed_one());
    };
    let device = who.device.map(|device| Me {
        device,
        member: who.member,
    });
    match device {
        Some(me) if is_out(&team.team, &me) => return of_the_account(rows, checks, &team, &me),
        Some(_) => {}
        // An app has no device that could check a proof about it.
        None if !is_in(&team, &who)? => return Ok(nobody_signed_one()),
        None => {}
    }
    match whether.about.space() {
        Some(space) => of_a_space(rows, checks, &who, &space, now),
        None => Ok(nobody_signed_one()),
    }
}

/// Shows who has made this file request of a space, and with which key.
///
/// # Errors
///
/// A row cannot be read.
///
/// Caller: `space_key_get` for `KeysOf::Request`, after [`given`](super::spaces::give::given) has said that the one who asks may see it.
pub fn of_request(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    account: &AccountId,
    space: &SpaceId,
    request: &RequestId,
    now: LeaderTime,
) -> Result<Shown, StoreError> {
    let Some(both) = Both::read(rows, checks, account, space, now)? else {
        return Ok(nobody_signed_one());
    };
    let entries = show_request(
        &both.team.team,
        &both.list,
        request,
        (checks.signatures, both.team.at),
        &mut |place| team_entry(rows, account, place),
        &mut |place| space_entry(rows, account, space, place),
    );
    shown(entries, &both.team, Some(both.head))
}

/// There is no signed entry about it.
const fn nobody_signed_one() -> Shown {
    Shown::NotHere(NotShown::NoEntry { what: RowId::State })
}

fn shown(
    entries: Result<RightEntries, NotShown<StoreError>>,
    team: &TeamToSign,
    space: Option<SpaceHead>,
) -> Result<Shown, StoreError> {
    let entries = match entries {
        Ok(entries) => entries,
        Err(NotShown::Entry(why)) => return Err(why),
        Err(why) => return Ok(Shown::NotHere(why)),
    };
    let tree = team.team.rows();
    let tree = tree.map_err(|_| StoreError::Corrupt("a team that has no tree"))?;
    let head = team.head(tree.root());
    Ok(Shown::Proof(Box::new(Unsigned {
        entries,
        team: head.ok_or(StoreError::Corrupt("a team log without an entry"))?,
        space,
    })))
}

// ---- who is out ----

/// The team of an account. `None`: its log has no entry.
fn team_of(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    account: &AccountId,
    now: LeaderTime,
) -> Result<Option<TeamToSign>, StoreError> {
    match team_to_sign(rows, checks.teams, account, now) {
        Ok(team) => Ok(Some(team)),
        Err(NoTeam::NotBegun) => Ok(None),
        Err(NoTeam::Unreadable(why)) => Err(why),
    }
}

fn is_in(team: &TeamToSign, who: &Who) -> Result<bool, StoreError> {
    let Some(newest) = team.team.head() else {
        return Ok(false);
    };
    let then = team.team.at_place(newest.seq);
    let then = then.map_err(|_| StoreError::Corrupt("a team log that ends before its end"))?;
    Ok(then.is_active(&who.member, team.at))
}

fn of_the_account(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    team: &TeamToSign,
    me: &Me,
) -> Result<Shown, StoreError> {
    let account = team.team.account();
    // The order to delete the files can wait, and somebody can have stopped it. The row says what became of it.
    let row = rows.device(&me.device)?;
    let says = match row.and_then(|row| row.wipe_requested_at) {
        Some(_) => RowSays::Erase,
        None => RowSays::Keep,
    };
    let entries = show_out(
        &team.team,
        me,
        says,
        (checks.signatures, team.at),
        &mut |place| team_entry(rows, &account, place),
    );
    shown(entries, team, None)
}

fn of_a_space(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    who: &Who,
    space: &SpaceId,
    now: LeaderTime,
) -> Result<Shown, StoreError> {
    let Some(account) = rows.space_owner(space)?.and_then(Owner::account) else {
        return Ok(nobody_signed_one());
    };
    let Some(both) = Both::read(rows, checks, &account, space, now)? else {
        return Ok(nobody_signed_one());
    };
    let me = if who.account == account {
        Grantee::Member(who.member)
    } else {
        Grantee::External {
            account: who.account,
            member: who.member,
        }
    };
    let entries = show_out_of_a_space(
        &both.team.team,
        &both.list,
        &me,
        (checks.signatures, both.team.at),
        &mut |place| team_entry(rows, &account, place),
        &mut |place| space_entry(rows, &account, space, place),
    );
    shown(entries, &both.team, Some(both.head))
}

// ---- the lists ----

/// The two lists at one moment.
struct Both {
    team: TeamToSign,
    list: Arc<SpaceState>,
    head: SpaceHead,
}

impl Both {
    /// `None`: the account has no such space.
    fn read(
        rows: &(impl RegistryRead + ?Sized),
        checks: &Checks<'_>,
        account: &AccountId,
        space: &SpaceId,
        now: LeaderTime,
    ) -> Result<Option<Both>, StoreError> {
        let Some(team) = team_of(rows, checks, account, now)? else {
            return Ok(None);
        };
        let list = list_now(rows, checks.spaces, account, space)?;
        let head = space_head_of(rows, checks, account, space, now)?;
        Ok(list.zip(head).map(|(list, head)| Both { team, list, head }))
    }
}

/// The entry of a team log at this place, as it goes to every device.
fn team_entry(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    place: ChainSeq,
) -> Result<TeamEntry, StoreError> {
    let bytes = bytes_at(rows, account, LogOf::Team, place)?;
    TeamEntry::decode(&bytes).map_err(|_| StoreError::Corrupt("an entry of a team log"))
}

/// The same for the member list of a space.
fn space_entry(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    place: ChainSeq,
) -> Result<SpaceEntry, StoreError> {
    let bytes = bytes_at(rows, account, LogOf::Space(*space), place)?;
    SpaceEntry::decode(&bytes).map_err(|_| StoreError::Corrupt("an entry of a member list"))
}

fn bytes_at(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    log: LogOf,
    seq: ChainSeq,
) -> Result<Vec<u8>, StoreError> {
    let row = rows.log_entry(account, &EntryKey { log, seq })?;
    let row = row.ok_or(StoreError::Corrupt("a signed log with a gap"))?;
    Ok(row.entry)
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod tests;
