//! The team log of an account: `team_log_append`, `device_remove` and `team_log_get`.
//!
//! ```text
//!  a change ──► may he send it? ──► a new account, the keys of the device that sealed ──► its signatures
//!                                                                                           │
//!      the entries, the rows and the wrapped keys, all or none ◄── the rules ◄── the group ◄┘
//! ```
//!
//! What an entry may do says `libs/teamlog`, the same rules that every device has, and the group asks them in the step in which it writes the
//! entry ([`azlin_registry::dispatch::team_log`]). This server decides nothing of it. It looks at what would hold up the group: a new key for a
//! group of a thousand people has a thousand signatures. And it looks at what must not lie in the log of the group: the secret of an invitation
//! that opens nothing.
//!
//! Whoever takes a device or a person out waits a moment longer: "it is out" comes when that also stands beside the off-site copies. All servers can
//! burn, and the storage comes back from a copy of yesterday, but the stolen phone does not come back with it.
//!
//! A refusal is a word of the protocol and no sentence. The device has the same rules and the same log, so it finds out by itself which rule it
//! is, and can say "Bob is an admin since Monday, so he can do this from next Monday on".

use azlin_known::Read;
use azlin_proto::contract4::native::Verb;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{AccountId, ClientVersion, LeaderTime};
use azlin_registry::dispatch::guests::{team_to_sign, TeamToSign};
use azlin_registry::dispatch::spaces::sealed::Unsound;
use azlin_registry::dispatch::team_log::door::{look_at, Signatures, Stays};
use azlin_registry::dispatch::team_log::keys::KeyRefused;
use azlin_registry::dispatch::team_log::refused::{InvitationSays, RuleSays};
use azlin_registry::dispatch::team_log::{
    lies_under, AddsAs, Append, NoTeam, NotAdded, TeamLogCmd, TeamLogReply, TeamStates,
};
use azlin_registry::dispatch::{Answer, Command, Stopped};
use azlin_registry::entries::{EntriesLimit, EntryKey, EntryRow, LogOf};
use azlin_registry::{RegistryRead, StoreError};
use azlin_teamlog::TeamState;
use azlin_wire::bad::Bad;
use azlin_wire::body::Body as _;
use azlin_wire::frame::frame;
use azlin_wire::head::Header;
use azlin_wire::ids::Voucher;
use azlin_wire::question::Ask;
use azlin_wire::refuse::{BadRequest, Lost, Missing, WhyBad, WhyForbidden, WhyNoAccount};
use azlin_wire::values::{Rows, Setting};
use azlin_wire::verbs::{
    Adding, DeviceRemove, EntryAdded, KeyOf, Rest, TeamChange, TeamEntry, TeamLogAppend,
    TeamLogGet, TeamLogGetAnswer, TeamRow, WrapKind,
};
use bytes::Bytes;

use super::allowed::orders::{Entry, TakesEntries};
use super::allowed::{may, About, Allowed, Asked, Kind, OfPeople};
use super::answer::Refused;
use super::between::Body;
use super::reply::{ours, whole, Reply};
use super::store::Store;
use crate::s3d::meta::registry::order;

impl Asked for TeamLogAppend {
    fn about(&self) -> About {
        match self.adding {
            Adding::Member | Adding::Recovering => About::Account,
            Adding::Invited { account, member } => About::Invitation { account, member },
            Adding::First { account, voucher } => About::NewAccount {
                account,
                voucher: set(voucher).as_ref().and_then(lies_under),
            },
        }
    }
}

fn set(voucher: Setting<Voucher>) -> Option<Voucher> {
    match voucher {
        Setting::Is(secret) => Some(secret),
        Setting::Unset => None,
    }
}

impl Asked for DeviceRemove {
    fn about(&self) -> About {
        About::Account
    }
}

impl Asked for TeamLogGet {
    fn about(&self) -> About {
        About::Account
    }
}

// ---- team_log_append and device_remove ----

/// Adds entries to the log. The right depends on the header: a member, somebody who is new, or somebody who comes back.
pub(super) async fn team_log_append<S: Store, R>(
    allowed: Allowed<S, R>,
    ask: TeamLogAppend,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused>
where
    R: TakesEntries + Kind<Held = OfPeople>,
{
    let by = match ask.adding {
        Adding::Member => AddsAs::Member,
        Adding::Invited { member, .. } => AddsAs::Invited { member },
        Adding::First { voucher, .. } => AddsAs::First {
            invitation: set(voucher),
        },
        Adding::Recovering => AddsAs::Recovering,
    };
    let change = change(&allowed, by, ask.body().most(), body).await?;
    taken(&allowed, TeamLogCmd::Append(change)).await
}

/// Takes devices out, and nothing else.
pub(super) async fn device_remove<S: Store>(
    allowed: Allowed<S, may::Signed>,
    ask: DeviceRemove,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let change = change(&allowed, AddsAs::Member, ask.body().most(), body).await?;
    taken(&allowed, TeamLogCmd::DeviceRemove(change)).await
}

async fn change<S: Store, R: Kind<Held = OfPeople>>(
    allowed: &Allowed<S, R>,
    by: AddsAs,
    most: u64,
    body: &mut impl Body,
) -> Result<Append, Refused> {
    let account = allowed.owner().ok_or(Refused::NotReadable)?;
    let change = TeamChange::read(&whole(body, most).await?)?;
    Ok(Append {
        account,
        by,
        change,
    })
}

/// Looks at a change, and hands it to the group.
async fn taken<S: Store, R>(allowed: &Allowed<S, R>, cmd: TeamLogCmd) -> Result<Reply<S>, Refused>
where
    R: TakesEntries + Kind<Held = OfPeople>,
{
    let (mut looked, mut cmd) = look(allowed, cmd).await?;
    if looked.as_ref().is_err_and(may_be_behind) {
        allowed.catch_up().await?;
        (looked, cmd) = look(allowed, cmd).await?;
    }
    let somebody_out = cmd.takes_somebody_out();
    let signatures = match looked {
        Ok(signatures) => signatures,
        Err(why) => {
            let added = stays(why)?;
            // the first time, the line beside the copies did not get there, or only the answer was lost
            if somebody_out {
                allowed.tell_who_is_out().await?;
            }
            return Reply::header(added);
        }
    };
    let checked = tokio::task::spawn_blocking(move || {
        let held = signatures.hold(cmd.change());
        held.map(|()| cmd)
    });
    let cmd = match checked.await {
        Ok(held) => held.map_err(unsound)?,
        Err(broken) => {
            log::error!(target: "azlin::native", "azlin/1: looking at the signatures of wrapped keys broke off: {broken}");
            return Err(Refused::NotReadable);
        }
    };
    let added = allowed.take(cmd).await?;
    if somebody_out {
        allowed.tell_who_is_out().await?;
    }
    Reply::header(added)
}

type Looked = Result<Signatures, Stays>;

/// The version that every program has at least.
const ANY_CLIENT: ClientVersion = ClientVersion::new(0, 0, 0);

/// What the rows say about a change. It comes back with the answer: a change with a thousand keys has some megabytes, and nobody copies it.
async fn look<S: Store, R: Kind>(
    allowed: &Allowed<S, R>,
    cmd: TeamLogCmd,
) -> Result<(Looked, TeamLogCmd), Refused> {
    let now = allowed.free().now();
    // Whoever has not said which program he has can ask for none.
    let client = allowed.client().unwrap_or(ANY_CLIENT);
    allowed
        .look_with(move |rows, checks| {
            let looked = look_at(rows, checks, cmd.change(), client, now)?;
            Ok((looked, cmd))
        })
        .await
}

/// Whether a server that has read more may say something else. Example: Bob has joined at another server a second ago, and this one does not know
/// his laptop yet.
fn may_be_behind(why: &Stays) -> bool {
    match why {
        Stays::Behind => true,
        Stays::Refused(why) => matches!(
            why,
            NotAdded::NoAccount
                | NotAdded::Invitation(InvitationSays::Unknown)
                | NotAdded::NotBegun
                | NotAdded::NotNewest { .. }
        ),
        Stays::StandsThere(_) | Stays::Unsound(_) | Stays::OlderThanItsRule { .. } => false,
    }
}

impl Entry for TeamLogCmd {
    type Taken = EntryAdded;

    const DOING: &'static str = "taking entries of a team log";

    fn is_what_was_asked(&self, verb: Verb, about: &About) -> Result<(), Refused> {
        let of_this_verb = match self {
            TeamLogCmd::Append(_) => verb == Verb::TeamLogAppend,
            TeamLogCmd::DeviceRemove(_) => verb == Verb::DeviceRemove,
        };
        let change = self.change();
        let of_this_one = match (&change.by, about) {
            (AddsAs::Member | AddsAs::Recovering, About::Account) => true,
            (AddsAs::Invited { member: comes }, About::Invitation { account, member }) => {
                comes == member && *account == change.account
            }
            (AddsAs::First { invitation }, About::NewAccount { account, voucher }) => {
                *account == change.account && *voucher == invitation.as_ref().and_then(lies_under)
            }
            _ => false,
        };
        if !(of_this_verb && of_this_one) {
            return Err(refused(NotAdded::NotWhatItSays));
        }
        self.says_what_it_is().map_err(refused)
    }

    fn request(self) -> Result<RaftRequest, Refused> {
        Ok(order::request(&Command::TeamLog(self)))
    }

    fn taken(said: RaftResponse) -> Result<EntryAdded, Refused> {
        match order::answer(said)? {
            Answer::TeamLog(TeamLogReply::Added(added)) => Ok(added),
            Answer::TeamLog(TeamLogReply::Refused(why)) => Err(refused(why)),
            other => Err(order::another(&other)),
        }
    }
}

// ---- what the client hears ----

/// What the device hears about a change that does not go to the group.
fn stays(why: Stays) -> Result<EntryAdded, Refused> {
    match why {
        // its answer got lost, and the device has sent it once more
        Stays::StandsThere(added) => Ok(added),
        Stays::Refused(why) => Err(refused(why)),
        Stays::Unsound(wrong) => Err(unsound(wrong)),
        Stays::OlderThanItsRule { most } => {
            Err(Refused::Forbidden(WhyForbidden::NewerThanThis { most }))
        }
        // this server has read as far as the leader, and there is no such device
        Stays::Behind => Err(Refused::Forbidden(WhyForbidden::EntrySignature)),
    }
}

fn unsound(Unsound { epoch, why }: Unsound) -> Refused {
    let why = WhyBad::Wrap { epoch, why };
    Refused::ByTheRegistry(BadRequest { why }.into(), Bytes::new())
}

/// The one place where a refusal of the team log becomes one of the protocol. There is no `_` here: a new rule does not compile before somebody
/// has said what the device hears.
fn refused(why: NotAdded) -> Refused {
    let not_allowed = |field| Refused::Bad(Bad::NotAllowed { field });
    match why {
        NotAdded::NoAccount => nobody_opens(WhyNoAccount::NobodyPaid),
        NotAdded::Invitation(says) => nobody_opens(match says {
            InvitationSays::Unknown => WhyNoAccount::InvitationUnknown,
            InvitationSays::Used => WhyNoAccount::InvitationUsed,
            InvitationSays::DoesNotCount(_) => WhyNoAccount::InvitationOver,
        }),
        NotAdded::Account(says) => Stopped::Account(says).into(),
        NotAdded::Deletion(_) => Refused::ReadOnly,
        NotAdded::NotNewest { seq, hash } => Refused::Lost(Lost::Entry { seq, hash }),
        NotAdded::LeftOut { member, place } => {
            let of = match place.kind {
                WrapKind::Names => KeyOf::Names,
                WrapKind::MemberKey
                | WrapKind::GroupKey
                | WrapKind::SpaceKey
                | WrapKind::Escrow
                | WrapKind::Older
                | WrapKind::Recovery => KeyOf::Member { member },
            };
            Refused::Lost(Lost::NoWrap { of, place })
        }
        NotAdded::Key(why) => {
            // The change fits to the newest entry, so the device had the same log before its eyes.
            log::info!(target: "azlin::native", "azlin/1: a wrapped key in a change of a team log: {}", why.as_str());
            not_allowed(match why {
                KeyRefused::NoteWithoutHash
                | KeyRefused::HashWithoutNote
                | KeyRefused::OtherNote => "note",
                KeyRefused::NotOfTheTeam
                | KeyRefused::NoEntry
                | KeyRefused::NotNewest
                | KeyRefused::Due
                | KeyRefused::NoClaim
                | KeyRefused::SaysAnother
                | KeyRefused::Unusable => "keys",
            })
        }
        NotAdded::NotWhatItSays => not_allowed("adding"),
        NotAdded::DeviceTaken(_) => not_allowed("device"),
        NotAdded::NoEntry | NotAdded::OtherAccount | NotAdded::NotBegun | NotAdded::Together(_) => {
            not_allowed("entries")
        }
        NotAdded::Rules(rule) => by_a_rule(rule),
        NotAdded::TimeNotAgreed => Refused::TimeNotKnown,
        NotAdded::SofterRules { kind } => nobody_opens(WhyNoAccount::SofterRules { kind }),
    }
}

fn nobody_opens(why: WhyNoAccount) -> Refused {
    Refused::Forbidden(WhyForbidden::NewAccount { why })
}

fn by_a_rule(rule: RuleSays) -> Refused {
    let forbidden = Refused::Forbidden;
    match rule {
        RuleSays::BadSignature
        | RuleSays::SignerUnknown
        | RuleSays::SignerNotActive
        | RuleSays::SignerRevoked
        | RuleSays::KeyWasRefused => forbidden(WhyForbidden::EntrySignature),
        RuleSays::Role
        | RuleSays::RoleTooNew
        | RuleSays::OutOfScope
        | RuleSays::Delegation
        | RuleSays::WayIsBarred => forbidden(WhyForbidden::Role),
        RuleSays::QuorumShort | RuleSays::ConsentMissing => forbidden(WhyForbidden::Quorum),
        RuleSays::Passkey | RuleSays::PersonMissing => Refused::NoPerson,
        RuleSays::Policy => forbidden(WhyForbidden::Policy),
        RuleSays::Invitation => Refused::Missing(Missing::Person),
        RuleSays::AccountDeleted => Refused::Shut,
        // The device has the same rules and the same log, and asks them before it signs. So these are faults of its program, or its clock is
        // wrong, and the log of this server says which one it was.
        RuleSays::NotInPlace
        | RuleSays::SignedAhead
        | RuleSays::NotItsNumber
        | RuleSays::LastDevice
        | RuleSays::AnotherOneWaits
        | RuleSays::LastOwner
        | RuleSays::GroupCycle
        | RuleSays::NobodyThere
        | RuleSays::ChangedSince
        | RuleSays::OrderTooOld
        | RuleSays::CountedAlready
        | RuleSays::OrderOfAnotherLog
        | RuleSays::Invalid => {
            log::info!(target: "azlin::native", "azlin/1: an entry of a team log is against a rule: {}", rule.as_str());
            Refused::Bad(Bad::NotAllowed { field: "entries" })
        }
    }
}

// ---- team_log_get ----

/// The bytes of the rows in one answer. A client that wants more asks again from the last one on.
const PART_MOST: usize = 4 << 20;

/// Some entries of the log, and the head that the metadata group has signed for the whole log. The device works out the team from the entries,
/// and the head says whether it is the same one and whether anything is missing at the end.
pub(super) async fn team_log_get<S: Store, R: Kind<Held = OfPeople>>(
    allowed: Allowed<S, R>,
    ask: TeamLogGet,
) -> Result<Reply<S>, Refused> {
    let account = allowed.owner().ok_or(Refused::NotReadable)?;
    // Before this server reads on: at that time the team was at least as new as what is read then.
    let now = allowed.free().now();
    allowed.catch_up().await?;
    let part =
        allowed.look_with(move |rows, checks| part_of(rows, checks.teams, &account, now, &ask));
    let Part { team, rows, rest } = part.await?.ok_or(Refused::Missing(Missing::Person))?;

    // the tree over a team of ten thousand people takes some milliseconds
    let head = tokio::task::spawn_blocking(move || {
        let tree = team.team.rows();
        tree.map(|tree| team.head(tree.root()))
    });
    let head = match head.await {
        Ok(Ok(head)) => head.ok_or(Refused::NotReadable)?,
        Ok(Err(why)) => return Err(no_tree(&why)),
        Err(why) => return Err(no_tree(&why)),
    };
    let Read::Known(head) = allowed.free().team_head(head).await else {
        // this server is no voter, for example, and another one has the key
        return Err(Refused::NotReadable);
    };

    let count = Rows::new(rows.len() as u64).ok_or(Refused::NotReadable)?;
    let mut body = Vec::new();
    for row in &rows {
        let row = frame(row).map_err(|why| ours("an entry of a team log", &why))?;
        body.extend_from_slice(&row);
    }
    let answer = TeamLogGetAnswer {
        head,
        rows: count,
        rest,
    };
    Reply::bytes(answer, Bytes::from(body))
}

fn no_tree(why: &dyn std::fmt::Display) -> Refused {
    log::error!(target: "azlin::native", "azlin/1: the tree over a team cannot be made: {why}");
    Refused::NotReadable
}

/// Entries of a log, and the team at its end.
struct Part {
    team: TeamToSign,
    rows: Vec<TeamRow>,
    rest: Rest,
}

/// Entries and team come out of one state, so no entry is newer than the head. `None`: the log has no entry.
fn part_of(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    account: &AccountId,
    now: LeaderTime,
    ask: &TeamLogGet,
) -> Result<Option<Part>, StoreError> {
    let team = match team_to_sign(rows, teams, account, now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return Ok(None),
        Err(NoTeam::Unreadable(why)) => return Err(why),
    };
    let from = EntryKey {
        log: LogOf::Team,
        seq: ask.from,
    };
    let most = usize::try_from(ask.most.get()).unwrap_or(usize::MAX);
    let page = rows.entries_page(account, &from, EntriesLimit::new(most)?)?;
    let mut part = Vec::new();
    let mut bytes = 0_usize;
    // behind the team log come the lists of the spaces
    for row in page.into_iter().filter(|row| row.key.log == LogOf::Team) {
        bytes = bytes.saturating_add(row.entry.len());
        if bytes > PART_MOST && !part.is_empty() {
            break;
        }
        part.push(as_sent(&row)?);
    }
    let rest = rest_behind(part.last(), &team.team);
    Ok(Some(Part {
        team,
        rows: part,
        rest,
    }))
}

fn as_sent(row: &EntryRow) -> Result<TeamRow, StoreError> {
    let entry = TeamEntry::decode(&row.entry);
    Ok(TeamRow {
        seq: row.key.seq,
        time: row.time,
        entry: entry.map_err(|_| StoreError::Corrupt("an entry of a team log"))?,
    })
}

fn rest_behind(last: Option<&TeamRow>, team: &TeamState) -> Rest {
    match (last, team.head()) {
        (Some(last), Some(newest)) if last.seq < newest.seq => Rest::More,
        (Some(_) | None, _) => Rest::End,
    }
}

#[cfg(test)]
#[path = "team_log_test.rs"]
mod tests;
