//! The signed entries that prove that a right ended, for whoever hears that it did.
//!
//! ```text
//!  Anna's laptop: "which files has this folder?"
//!  the server:    "you are out", with Carl's entry that took the laptop out, and the end of the team log, signed by the group
//! ```
//!
//! The laptop checks the entries itself, so a server that lies cannot make it throw its files away. Which entries it needs finds
//! [`of_an_end`]. That runs the check of the laptop over them, and this can take 32 signatures. So a proof that was made is given out again
//! for some minutes, as long as the lists have not moved: the laptop opens its lid ten times a day, and somebody who asks a thousand
//! times costs one check.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azlin_chain::{Signed, SpaceHead, TeamHead};
use azlin_creds::Certificate;
use azlin_guest_proof::NotShown;
use azlin_known::{Read, Why};
use azlin_regbase::{AccountId, DayStart, LeaderTime, MetaGroupId, Place, SignerId, SpaceId};
use azlin_registry::check::{About, Asker, Whether, Who};
use azlin_registry::dispatch::proof::{of_an_end, Shown, Unsigned};
use azlin_registry::dispatch::Checks;
use azlin_registry::keys::KeyRows;
use azlin_registry::rows::KeyKind;
use azlin_registry::{LogMark, LogOf, Owner, RegistryRead, StoreError};
use azlin_wire::head::Header as _;
use azlin_wire::limits::PROOF_MOST;
use azlin_wire::refuse::HowEnded;
use azlin_wire::verbs::RightProof;
use bytes::Bytes;

use super::answer::Ended;
use super::limit::End;
use super::store::Store;
use crate::s3d::meta::db::MetaError;
use crate::s3d::meta::registry::look;
use crate::s3d::meta::sm::StateMachine;

/// How long a proof is given out again. A device takes no signed head that is older than ten minutes.
const KEPT_FOR: Duration = Duration::from_secs(180);

/// The most proofs that are kept. One has at most 256 KiB, so all of them have at most 25 MiB.
const KEPT_MOST: usize = 100;

/// How many proofs are made at the same time. Two questions of one account never are.
const TURNS: usize = 4;

/// How long somebody waits for his proof. Without one his device closes and keeps everything, so this is no reason to let him wait.
const WAITS: Duration = Duration::from_secs(5);

/// Where the rows of the registry are read.
pub trait Looks: Sync {
    /// Reads with `rows` from one state.
    ///
    /// # Errors
    /// The rows cannot be read now.
    fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> impl Future<Output = Result<T, MetaError>> + Send;
}

impl Looks for StateMachine {
    async fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, MetaError> {
        look::look_with(self, rows).await
    }
}

/// Whose proof it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Whose {
    who: Who,
    /// The space in which his right ended. `None`: he is out of his account, and that holds for all he asks for.
    space: Option<SpaceId>,
}

/// The rows from which a proof was made. As long as they are the same, it is the same proof.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MadeFrom {
    /// The key of the group that signs now. When somebody takes it back, no server gives out what it signed.
    key: Option<SignerId>,
    /// How far the team log of his account goes.
    his: Option<LogMark>,
    /// Whether his files are to go. The entry that takes him out can ask for that, and somebody else can stop it.
    files_go: Option<DayStart>,
    /// The team log of the account that has the space, and the member list of the space.
    of_the_space: Option<(Option<LogMark>, Option<LogMark>)>,
}

impl MadeFrom {
    fn read(rows: &dyn RegistryRead, whose: &Whose) -> Result<MadeFrom, StoreError> {
        let device = match whose.who.device {
            Some(device) => rows.device(&device)?,
            None => None,
        };
        let owner = match whose.space {
            Some(space) => rows.space_owner(&space)?.and_then(Owner::account),
            None => None,
        };
        let of_the_space = match owner.zip(whose.space) {
            Some((owner, space)) => Some((
                rows.log_mark(&owner, &LogOf::Team)?,
                rows.log_mark(&owner, &LogOf::Space(space))?,
            )),
            None => None,
        };
        let keys = KeyRows::read(&rows, MetaGroupId::FIRST)?;
        let key = keys.active(KeyKind::Credential);
        Ok(MadeFrom {
            key: key.map(|row| row.public.id()),
            his: rows.log_mark(&whose.who.account, &LogOf::Team)?,
            files_go: device.and_then(|row| row.wipe_requested_at),
            of_the_space,
        })
    }
}

/// What came of looking for the entries.
#[derive(Debug, Clone)]
enum Found {
    Proof(Ended),
    /// It cannot be shown, and the log of this server says why. That is kept too: to find it out costs as much.
    CannotShow,
}

impl Found {
    fn read(self) -> Read<Ended> {
        match self {
            Found::Proof(ended) => Read::Known(ended),
            Found::CannotShow => Read::NotThere,
        }
    }
}

struct Kept {
    found: Found,
    from: MadeFrom,
    at: LeaderTime,
}

impl Kept {
    fn is_young(&self, now: LeaderTime) -> bool {
        // a time that is ahead of now is no young one: the clock of this server was set back
        now.as_secs()
            .checked_sub(self.at.as_secs())
            .is_some_and(|age| age < KEPT_FOR.as_secs())
    }
}

/// The entries, before the group has signed the ends of the lists.
struct Entries {
    whose: Whose,
    from: MadeFrom,
    shown: Shown,
}

/// The proofs of the last minutes.
pub struct Proofs {
    kept: Mutex<HashMap<Whose, Kept>>,
    turns: [tokio::sync::Mutex<()>; TURNS],
}

impl Default for Proofs {
    fn default() -> Proofs {
        Proofs::new()
    }
}

impl Proofs {
    #[must_use]
    pub fn new() -> Proofs {
        Proofs {
            kept: Mutex::new(HashMap::new()),
            turns: std::array::from_fn(|_| tokio::sync::Mutex::new(())),
        }
    }

    /// How the right in `whether` ended, with the entries that prove it.
    ///
    /// `NotThere`: nobody signed it, or no message holds the entries. `NotKnown`: this server cannot say it now. The device closes in both
    /// cases and keeps everything.
    pub async fn of_an_end(
        self: &Arc<Proofs>,
        store: &impl Store,
        looks: &impl Looks,
        whether: &Whether,
    ) -> Read<Ended> {
        let who = match &whether.asker {
            Asker::Known(known) => known.who,
            // neither had a right that could end
            Asker::Stranger | Asker::OtherNode => return Read::NotThere,
        };
        let work = async {
            if let Some(said) = self.again(store, looks, who, whether).await {
                return said;
            }
            // Two windows of one laptop ask at the same time: the second one finds the proof of the first.
            let _turn = self.turn(&who.account).lock().await;
            match self.again(store, looks, who, whether).await {
                Some(said) => said,
                None => self.anew(store, looks, who, whether).await,
            }
        };
        let late = Read::NotKnown(Why::NoAnswer);
        End::after(WAITS).or(late, work).await
    }

    fn turn(&self, account: &AccountId) -> &tokio::sync::Mutex<()> {
        let of = usize::from(account.as_bytes()[0]) % TURNS;
        &self.turns[of]
    }

    /// The answer of some minutes ago, or that the rows cannot be read. `None`: nobody has asked for it since then.
    async fn again(
        self: &Arc<Proofs>,
        store: &impl Store,
        looks: &impl Looks,
        who: Who,
        whether: &Whether,
    ) -> Option<Read<Ended>> {
        let (proofs, now, space) = (Arc::clone(self), store.now(), whether.about.space());
        let kept = looks.look(move |rows, _| proofs.find(rows, who, space, now));
        match kept.await {
            Ok(found) => found.map(Found::read),
            Err(why) => Some(unreadable(&why)),
        }
    }

    async fn anew(
        &self,
        store: &impl Store,
        looks: &impl Looks,
        who: Who,
        whether: &Whether,
    ) -> Read<Ended> {
        let now = store.now();
        // The heads say where the lists end now. A server that is behind would show an end that is none any more.
        if let Err(why) = store.catch_up().await {
            log::info!(target: "azlin::native", "azlin/1: the end of a right is not shown now: {why}");
            return Read::NotKnown(Why::NoAnswer);
        }
        let whether = whether.clone();
        let entries = looks.look(move |rows, checks| entries(rows, checks, &whether, who, now));
        let Entries { whose, from, shown } = match entries.await {
            Ok(entries) => entries,
            Err(why) => return unreadable(&why),
        };
        let found = match shown {
            Shown::Proof(proof) => match signed(store, looks, &proof, now).await {
                Read::Known(ended) => Found::Proof(ended),
                Read::NotThere => Found::CannotShow,
                Read::NotKnown(why) => return Read::NotKnown(why),
            },
            Shown::NotHere(why) => {
                log::info!(target: "azlin::native", "azlin/1: the end of a right cannot be shown: {why}");
                Found::CannotShow
            }
        };
        let kept = Kept {
            found: found.clone(),
            from,
            at: now,
        };
        self.keep(whose, kept);
        found.read()
    }

    /// The proof that was made for him from the rows of now.
    fn find(
        &self,
        rows: &dyn RegistryRead,
        who: Who,
        space: Option<SpaceId>,
        now: LeaderTime,
    ) -> Result<Option<Found>, StoreError> {
        // Whoever is out of his account gets that proof, whatever he asks for. Otherwise he could name another space each time, and each
        // of these questions would cost a new check.
        let account = Whose { who, space: None };
        let its_space = space.map(|_| Whose { who, space });
        for whose in [Some(account), its_space].into_iter().flatten() {
            let from = MadeFrom::read(rows, &whose)?;
            let kept = held(&self.kept);
            let kept = kept.get(&whose);
            if let Some(kept) = kept.filter(|kept| kept.is_young(now) && kept.from == from) {
                return Ok(Some(kept.found.clone()));
            }
        }
        Ok(None)
    }

    fn keep(&self, whose: Whose, new: Kept) {
        let mut kept = held(&self.kept);
        if kept.len() >= KEPT_MOST {
            kept.retain(|_, kept| kept.is_young(new.at));
        }
        if kept.len() >= KEPT_MOST {
            // it can be made again
            let oldest = kept.iter().min_by_key(|(_, kept)| kept.at.as_secs());
            if let Some(oldest) = oldest.map(|(whose, _)| *whose) {
                kept.remove(&oldest);
            }
        }
        kept.insert(whose, new);
    }
}

fn entries(
    rows: &dyn RegistryRead,
    checks: &Checks<'_>,
    whether: &Whether,
    who: Who,
    now: LeaderTime,
) -> Result<Entries, StoreError> {
    let account = Whether {
        about: About::Account,
        ..whether.clone()
    };
    let shown = of_an_end(rows, checks, &account, now)?;
    let (shown, space) = match (shown, whether.about.space()) {
        // he is in his account, so it is about the space
        (Shown::NotHere(NotShown::NoEntry { .. }), Some(space)) => {
            (of_an_end(rows, checks, whether, now)?, Some(space))
        }
        (shown, _) => (shown, None),
    };
    let whose = Whose { who, space };
    let from = MadeFrom::read(rows, &whose)?;
    Ok(Entries { whose, from, shown })
}

/// The proof as it goes to the device, with the ends of the lists as the metadata group signs them now, and with the certificate of the
/// key that signed them. A laptop that was off for two months does not know this key yet.
///
/// `NotThere`: it is longer than a message.
async fn signed(
    store: &impl Store,
    looks: &impl Looks,
    proof: &Unsigned,
    now: LeaderTime,
) -> Read<Ended> {
    // The key of the group changes every 30 days. When that happens between the two heads, both are signed once more.
    for _ in 0..2 {
        let (team, space) = match heads(store, proof, now).await {
            Read::Known(heads) => heads,
            Read::NotThere | Read::NotKnown(_) => return Read::NotKnown(Why::NoAnswer),
        };
        let key = team.signer();
        let certificate = looks.look(move |rows, _| certificate_of(rows, &key));
        let certificate = match certificate.await {
            Ok(certificate) => certificate,
            Err(why) => return unreadable(&why),
        };
        if let Some(whole) = proof.clone().signed(team, space, &certificate) {
            return written(proof.entry(), &whole);
        }
    }
    log::warn!(target: "azlin::native", "azlin/1: the entries that prove the end of a right do not fit to the signed heads");
    Read::NotKnown(Why::NoAnswer)
}

type Heads = (Signed<TeamHead>, Option<Signed<SpaceHead>>);

/// The ends of the lists of this proof, signed with the time of now.
async fn heads(store: &impl Store, proof: &Unsigned, now: LeaderTime) -> Read<Heads> {
    let team = TeamHead {
        signed: now,
        ..proof.team
    };
    let team = match store.team_head(team).await {
        Read::Known(team) => team,
        Read::NotThere => return Read::NotThere,
        Read::NotKnown(why) => return Read::NotKnown(why),
    };
    let Some(space) = proof.space else {
        return Read::Known((team, None));
    };
    let space = SpaceHead {
        signed: now,
        ..space
    };
    match store.space_head(space).await {
        Read::Known(space) => Read::Known((team, Some(space))),
        Read::NotThere => Read::NotThere,
        Read::NotKnown(why) => Read::NotKnown(why),
    }
}

/// The certificate with which the identity key of the group stands behind this key. It is in every credential of that time.
pub(super) fn certificate_of(
    rows: &dyn RegistryRead,
    key: &SignerId,
) -> Result<Certificate, StoreError> {
    let keys = KeyRows::read(&rows, MetaGroupId::FIRST)?;
    let row = keys.with_id(key).ok_or(StoreError::Corrupt(
        "a head whose key the group does not have",
    ))?;
    let bytes = row.cert.as_ref();
    let bytes = bytes.ok_or(StoreError::Corrupt("a credential key without certificate"))?;
    Certificate::decode(bytes.as_bytes())
        .map_err(|_| StoreError::Corrupt("the certificate of a credential key"))
}

fn written(place: Place, proof: &RightProof) -> Read<Ended> {
    match proof.encode() {
        Ok(bytes) if bytes.len() as u64 <= PROOF_MOST => Read::Known(Ended {
            how: HowEnded::ByEntry { place },
            proof: Bytes::from(bytes),
        }),
        Ok(_) | Err(_) => {
            log::warn!(target: "azlin::native", "azlin/1: the entries that prove the end of a right are longer than a message");
            Read::NotThere
        }
    }
}

fn unreadable(why: &MetaError) -> Read<Ended> {
    log::warn!(target: "azlin::native", "azlin/1: the registry cannot be read now: {why}");
    Read::NotKnown(Why::Unreadable)
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "proofs_test.rs"]
pub(crate) mod tests;
