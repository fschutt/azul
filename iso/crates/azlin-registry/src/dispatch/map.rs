//! The signed map of the cluster comes into the registry: the keys of the payments service and of the
//! groups, and the servers that vote.
//!
//! ```text
//!  the operator -- signs --> map 8 --> a server takes it --> the leader sends Command::Map
//!                                                                 | is the root key the one of the registry?
//!                                                                 | does it follow on the map that is there?
//!                                                                 v
//!                                         in one step: the keys, the voters, and that it was map 8
//! ```
//!
//! The registry checks entitlements, credentials and the keys of the group with these keys. So it does
//! not take the leader's word: every server checks both signatures again while it applies the order,
//! against the root key that stands in the registry since its first map ([`MapCmd::First`]).
//!
//! `libs/cluster-map` decides which map follows on which, here by the same function as on the disk of
//! a server ([`accept`]). Example: the operator's computer signed two different maps with the number 7,
//! and the registry has one of them. It refuses the other one, and then every later map, until one
//! comes with the word of the root key that says which of the two counts.

use core::slice;

use azlin_cluster_map::keys::{key_trust, Issuer, KeyRow, PublicKeys};
use azlin_cluster_map::map::ClusterMap;
use azlin_cluster_map::sign::{accept, MapMemory, MapRow, Outcome, Refusal as Why};
use azlin_regbase::{
    AnchorSet, AnchorsFrom, KeyWindow, LeaderTime, MapMark, MetaGroupId, SignerPublic, SuiteId,
    VoterId,
};

use crate::account::carry_revocations;
use crate::apply::{Applied, ApplyCtx, Code, Refusal};
use crate::cluster_rows::{RevokedKeys, TakenMap};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::rows::VoterSet;
use crate::store::{Change, RegistryRead};

/// Every key in a map is of this suite: Ed25519 and ML-DSA-87.
const KEYS_OF_A_MAP: SuiteId = SuiteId(3);

/// A signed map, and the key that signed it with the root key's word for that key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentMap {
    /// The map with its signatures. A map that ends a dispute has the word of the root key in it.
    pub row: MapRow,
    /// The map key.
    pub key: KeyRow,
}

/// The order to take a map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapCmd {
    /// The first map of a new group. The registry keeps the root key and the name of the cluster from
    /// it for good.
    First {
        /// Whose maps the group takes from now on.
        issuer: Issuer,
        /// The map.
        map: SentMap,
    },
    /// The next one.
    Next(SentMap),
}

/// The answer to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapReply {
    /// The map counts from now on.
    Taken,
    /// It counts from now on, and it has the word of the root key about two maps with one number.
    Settled,
    /// It is the one that counts already.
    Same,
    /// The map before it goes on counting.
    Refused(MapRefused),
}

/// Why a map was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapRefused {
    /// The registry knows no root key yet, so there is no telling whose map it is.
    NoRootKey,
    /// The registry has a root key, and it never takes a second one.
    HasARootKey,
    /// The root key does not vouch for the key that signed it, or a signature does not hold.
    NotSigned,
    /// It is a map of another cluster of the operator.
    OtherCluster,
    /// A later map key has replaced the one that signed it.
    ReplacedKey,
    /// The registry has a newer one.
    Older,
    /// There are two maps with one number, and the root key has not said which one counts. The other
    /// one is this map, or the one that it was built on.
    AnotherWithThisNumber,
    /// It says that it ends a dispute, and the root key did not say so.
    NoWordOfTheRoot,
    /// It takes something back that is for good. Example: a server that was removed is there again.
    TakesBack,
    /// It is no map, or one with a time that is none.
    Unreadable,
    /// It names no key of the payments service. No account could get what it has paid for.
    NoPaymentsKey,
    /// It names no server that votes.
    NoVoters,
    /// It names more keys than the registry keeps, or more keys were revoked.
    TooManyKeys,
}

impl MapRefused {
    /// Each of them once.
    pub const VARIANTS: [MapRefused; 13] = [
        MapRefused::NoRootKey,
        MapRefused::HasARootKey,
        MapRefused::NotSigned,
        MapRefused::OtherCluster,
        MapRefused::ReplacedKey,
        MapRefused::Older,
        MapRefused::AnotherWithThisNumber,
        MapRefused::NoWordOfTheRoot,
        MapRefused::TakesBack,
        MapRefused::Unreadable,
        MapRefused::NoPaymentsKey,
        MapRefused::NoVoters,
        MapRefused::TooManyKeys,
    ];
}

impl Refusal for MapRefused {
    fn code(&self) -> Code {
        match self {
            MapRefused::NoRootKey => Code::NotReady,
            MapRefused::NotSigned
            | MapRefused::OtherCluster
            | MapRefused::ReplacedKey
            | MapRefused::NoWordOfTheRoot => Code::Forbidden,
            MapRefused::HasARootKey
            | MapRefused::Older
            | MapRefused::AnotherWithThisNumber
            | MapRefused::TakesBack => Code::Conflict,
            MapRefused::Unreadable
            | MapRefused::NoPaymentsKey
            | MapRefused::NoVoters
            | MapRefused::TooManyKeys => Code::BadRequest,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            MapRefused::NoRootKey => "no_root_key",
            MapRefused::HasARootKey => "has_a_root_key",
            MapRefused::NotSigned => "map_not_signed",
            MapRefused::OtherCluster => "map_of_another_cluster",
            MapRefused::ReplacedKey => "map_key_replaced",
            MapRefused::Older => "older_map",
            MapRefused::AnotherWithThisNumber => "another_map_with_this_number",
            MapRefused::NoWordOfTheRoot => "no_word_of_the_root_key",
            MapRefused::TakesBack => "map_takes_back",
            MapRefused::Unreadable => "map_unreadable",
            MapRefused::NoPaymentsKey => "no_payments_key",
            MapRefused::NoVoters => "no_voters",
            MapRefused::TooManyKeys => "too_many_keys",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

fn refused(why: MapRefused) -> Applied<MapReply> {
    Applied::nothing(MapReply::Refused(why))
}

/// Takes a map, or says why not. The keys, the voters and the mark of the map are written in one step.
///
/// A refusal changes one thing at most: when the map shows that two maps have one number, the registry
/// writes that down, and takes no later map until the root key has said which one counts.
///
/// # Errors
/// The store did not answer. Or the map has a form that only a later release of this program reads:
/// then this server stops before the entry until it is updated. The others take the map, so a refusal
/// here would leave this server with other rows than theirs.
pub fn apply_map(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &MapCmd,
) -> Result<Applied<MapReply>, ApplyError> {
    let mut changes = Vec::new();
    let (issuer, map) = match (cmd, view.issuer()?) {
        (MapCmd::First { issuer, map }, None) => {
            changes.push(Change::PutIssuer(*issuer));
            (*issuer, map)
        }
        (MapCmd::Next(map), Some(issuer)) => (issuer, map),
        (MapCmd::First { .. }, Some(_)) => return Ok(refused(MapRefused::HasARootKey)),
        (MapCmd::Next(_), None) => return Ok(refused(MapRefused::NoRootKey)),
    };
    let cluster = issuer.cluster.as_str();
    if map.row.cluster != cluster {
        return Ok(refused(MapRefused::OtherCluster));
    }
    let before = view.taken_map()?;
    let held = before.as_ref().map(|taken| &taken.memory);
    let trust = key_trust(Some(&issuer), &[], slice::from_ref(&map.key));
    let now = i64::try_from(ctx.now.as_secs()).map_err(|_| Invariant::new("time_of_an_entry"))?;
    let seen = accept(&trust, held, cluster, slice::from_ref(&map.row), now);
    let Some((row, of_the_map)) = &seen.take else {
        let reply = why_not(&seen, held, &map.row)?;
        return Ok(not_taken(before, seen, reply));
    };

    let stored = view.anchors()?;
    let mut revoked = before.map_or_else(RevokedKeys::default, |taken| taken.revoked);
    revoked.learn(&stored);
    let (anchors, voters) = match keys_and_voters(row, of_the_map, &stored, &revoked) {
        Ok(both) => both,
        Err(why) => return Ok(refused(why)),
    };
    let memory = MapMemory::of(row, of_the_map);
    let reply = if memory.settles {
        MapReply::Settled
    } else {
        MapReply::Taken
    };
    changes.extend([
        Change::PutAnchors(anchors),
        Change::PutVoters(voters),
        Change::PutTakenMap(TakenMap { memory, revoked }),
    ]);
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply,
    })
}

/// The answer to a map that was not taken: only the open dispute is written, when it is new.
fn not_taken(before: Option<TakenMap>, seen: Outcome, reply: MapReply) -> Applied<MapReply> {
    let mut applied = Applied::nothing(reply);
    if let Some(mut taken) = before {
        if taken.memory.dispute != seen.dispute {
            taken.memory.dispute = seen.dispute;
            applied.changes.push(Change::PutTakenMap(taken));
        }
    }
    applied
}

/// Why `row` was not taken, in the words of the registry.
fn why_not(seen: &Outcome, held: Option<&MapMemory>, row: &MapRow) -> Result<MapReply, StoreError> {
    let is_held =
        held.is_some_and(|held| held.epoch == row.epoch && held.hash == row.hash_of_body());
    // the first one is about the map itself. That a dispute is open comes last
    let Some(first) = seen.refused.first() else {
        return Ok(MapReply::Same);
    };
    let why = match &first.refusal {
        Why::Disputed { .. } if is_held => return Ok(MapReply::Same),
        Why::NewerRelease { .. } => return Err(StoreError::NeedsUpdate),
        Why::NoTrustedKey
        | Why::Unsigned
        | Why::UntrustedKey { .. }
        | Why::BadSignature { .. }
        | Why::NotItsUse { .. }
        | Why::OtherRoot => MapRefused::NotSigned,
        Why::OtherCluster => MapRefused::OtherCluster,
        Why::RetiredKey { .. } => MapRefused::ReplacedKey,
        Why::BadBody { .. } | Why::HashMismatch | Why::WrongRow { .. } => MapRefused::Unreadable,
        Why::Older { .. } | Why::AllGone { .. } => MapRefused::Older,
        Why::Fork { .. } | Why::Disputed { .. } | Why::BrokenChain { .. } => {
            MapRefused::AnotherWithThisNumber
        }
        Why::BadSettlement { .. } => MapRefused::NoWordOfTheRoot,
        Why::BadTransition { .. }
        | Why::DroppedDisk { .. }
        | Why::ServerBack { .. }
        | Why::DroppedServer { .. }
        | Why::OtherKeys { .. }
        | Why::OlderFormats { .. }
        | Why::LowerKeyNumbers { .. }
        | Why::DroppedKeyNumbers { .. } => MapRefused::TakesBack,
    };
    Ok(MapReply::Refused(why))
}

/// What the registry takes out of `map`. `stored` are the keys until now.
fn keys_and_voters(
    row: &MapRow,
    map: &ClusterMap,
    stored: &AnchorSet,
    revoked: &RevokedKeys,
) -> Result<(AnchorSet, VoterSet), MapRefused> {
    let mark = row.mark().map_err(|_| MapRefused::Unreadable)?;
    let named = keys_of(map, mark, stored)?;
    let mut anchors = carry_revocations(stored, named);
    // a key that a map in between has left out is not in `stored`
    revoked.mark(&mut anchors);
    if anchors.check().is_err() || revoked.count() > RevokedKeys::MOST {
        return Err(MapRefused::TooManyKeys);
    }
    let voting = map.voting().into_iter();
    let voting = voting
        .map(|server| VoterId::new(u64::from(server)))
        .collect();
    let voters = VoterSet::new(voting).map_err(|_| MapRefused::Unreadable)?;
    if voters.is_empty() {
        return Err(MapRefused::NoVoters);
    }
    Ok((anchors, voters))
}

/// The keys that `map` names, each with its time.
fn keys_of(map: &ClusterMap, mark: MapMark, stored: &AnchorSet) -> Result<AnchorSet, MapRefused> {
    if map.payments.is_empty() {
        return Err(MapRefused::NoPaymentsKey);
    }
    let mut payments = Vec::with_capacity(map.payments.len());
    for one in &map.payments {
        payments.push(window(&one.key, one.from, one.until)?);
    }
    // There may be none: the servers that vote make the key of their group, and for that they need the
    // first map.
    let mut identity = Vec::with_capacity(map.groups.len());
    for one in &map.groups {
        let key = window(&one.key, one.from, one.until)?;
        identity.push((MetaGroupId::new(one.group), key));
    }
    Ok(AnchorSet {
        payments,
        // the map does not say which key signs the orders of the operator, so it changes none
        operator: stored.operator.clone(),
        identity,
        from: AnchorsFrom::Map(mark),
    })
}

/// A key as the registry keeps it. Its name is the same as in the map.
fn window(key: &PublicKeys, from: i64, until: Option<i64>) -> Result<KeyWindow, MapRefused> {
    let public = SignerPublic::new(KEYS_OF_A_MAP, &key.to_bytes());
    Ok(KeyWindow {
        public: public.map_err(|_| MapRefused::Unreadable)?,
        not_before: time(from)?,
        not_after: until.map(time).transpose()?,
        revoked_from: None,
    })
}

/// A time of the map. One before 1970 is a mistake.
fn time(stamp: i64) -> Result<LeaderTime, MapRefused> {
    let stamp = u64::try_from(stamp).map_err(|_| MapRefused::Unreadable)?;
    Ok(LeaderTime::from_secs(stamp))
}
