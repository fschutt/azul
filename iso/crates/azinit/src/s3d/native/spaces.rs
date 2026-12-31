//! Spaces, who is in them, and their keys.
//!
//! ```text
//!  "let Bob in", signed, with the key sealed to Bob
//!    ──► is it about this space, and of this kind? ──► are the 1,000 signatures of the keys right? ──► the metadata group
//!                                                                                                       │
//!                 the entry, the rows and the sealed keys, all or none ◄── the rules (libs/spaces) ◄────┘
//! ```
//!
//! | message | here |
//! |---|---|
//! | `space_create`, `space_key_rotate`, `space_history_set`, `grant_set`, `grant_revoke`, `retention_set`, `request_create`, `request_revoke` | [`change`]: one signed entry with everything that belongs to it |
//! | `space_chain_get` | [`space_chain_get`]: the entries, and the head that the group signs |
//! | `space_key_get` | [`space_key_get`]: the sealed keys of somebody, and who has none yet |
//! | `keys_add` | [`keys_add`]: sealed keys that come later |
//!
//! What an entry may do says `libs/spaces`, the same rules that every device has. The group asks them in the step in which it writes the entry
//! ([`azlin_registry::dispatch::spaces`]), and this server decides nothing of it. It does what would hold up the group: one signature for each sealed
//! key, half a second for a thousand of them.

use azlin_known::Read;
use azlin_proto::contract4::native::Verb;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{AccountId, DeviceId, LeaderTime};
use azlin_registry::check::Who;
use azlin_registry::dispatch::proof::{of_request, Shown};
use azlin_registry::dispatch::spaces::fetch::{list_part, space_head_of, ListPart, Part};
use azlin_registry::dispatch::spaces::give::{given, Given, NotGiven};
use azlin_registry::dispatch::spaces::keys::KeyRefused;
use azlin_registry::dispatch::spaces::sealed::{Sealer, Unsound};
use azlin_registry::dispatch::spaces::sent::lets_a_guest_in;
use azlin_registry::dispatch::spaces::{
    Added, Message, NewKeys, Refused as NotTaken, Sent, SpacesCmd, SpacesReply,
};
use azlin_registry::dispatch::{Answer, Checks, Command};
use azlin_registry::{RegistryRead, StoreError};
use azlin_wire::frame::frame;
use azlin_wire::refuse::{Missing, WhyForbidden};
use azlin_wire::values::{List, Rows, SealedNote};
use azlin_wire::verbs::{
    EntryAdded, GrantRevoke, GrantSet, KeyOf, KeysAdd, KeysAddAnswer, KeysOf, MissingWrap,
    MissingWraps, NewWraps, RequestCreate, RequestRevoke, Rest, RetentionSet, SpaceChainGet,
    SpaceChainGetAnswer, SpaceCreate, SpaceHistorySet, SpaceKeyGet, SpaceKeyGetAnswer,
    SpaceKeyRotate, WhyUnsound, WrapAdded, WrappedKey, WrappedKeys, WrapsAdded,
};
use bytes::Bytes;

use super::allowed::orders::{Entry, Order};
use super::allowed::{may, About, Allowed, Asked, Kind};
use super::answer::Refused;
use super::between::Body;
use super::guests::can_be_shown;
use super::proofs::certificate_of;
use super::reply::{document, ours, Reply};
use super::store::Store;
use crate::s3d::meta::registry::order;

/// Messages about a space that is there.
macro_rules! about_a_space {
    ($($message:ident)+) => {
        $(impl Asked for $message {
            fn about(&self) -> About {
                About::Space(self.space)
            }
        })+
    };
}

about_a_space! {
    SpaceKeyRotate SpaceHistorySet GrantSet GrantRevoke RetentionSet RequestCreate RequestRevoke
}

impl Asked for SpaceCreate {
    fn about(&self) -> About {
        About::NewSpace(self.space)
    }
}

impl Asked for SpaceChainGet {
    /// An owner takes somebody out of a space in which he is not himself, so he reads who is in it.
    fn about(&self) -> About {
        About::Members(self.space)
    }
}

impl Asked for SpaceKeyGet {
    fn about(&self) -> About {
        match self.of {
            KeysOf::Space { space }
            | KeysOf::Request { space, .. }
            | KeysOf::Missing {
                of: KeyOf::Space { space },
            } => About::Space(space),
            KeysOf::Owner
            | KeysOf::Group { .. }
            | KeysOf::Note
            | KeysOf::Missing {
                of: KeyOf::Member { .. } | KeyOf::Group { .. } | KeyOf::Names,
            } => About::Account,
        }
    }
}

impl Asked for KeysAdd {
    /// The keys in the body can belong to several spaces, and the group looks at each of them.
    fn about(&self) -> About {
        About::Account
    }
}

// ---- a signed entry ----

/// Takes an entry of the member list of a space. `message` is the one with which it came.
pub(super) async fn change<S: Store>(
    allowed: Allowed<S, may::Signed>,
    message: Message,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let account = allowed.owner().ok_or(Refused::NotReadable)?;
    let space = allowed.about().space().ok_or(Refused::NotReadable)?;
    let sent = Sent {
        message,
        account,
        space,
        change: document(body).await?,
    };
    let entry = sent.entry().map_err(refused)?;
    let signer = entry.text.signer;
    if let Some(guest) = lets_a_guest_in(&entry) {
        can_be_shown(&allowed, guest.account, guest.member).await?;
    }
    let sent = if sent.change.keys.as_slice().is_empty() {
        sent
    } else {
        let sealer = sealer(&allowed, account, signer).await?;
        let looked = off_the_way(move || {
            let signed = sealer.signed_all(sent.change.keys.as_slice());
            signed.map(|()| sent)
        });
        looked.await?.map_err(unsound)?
    };
    Reply::header(allowed.take(sent).await?)
}

/// The device whose signatures have to stand on the keys. Bob's laptop can be so new that this server has not read of it yet, so it reads on once.
async fn sealer<S: Store, R: Kind>(
    allowed: &Allowed<S, R>,
    account: AccountId,
    device: DeviceId,
) -> Result<Sealer, Refused> {
    let look = || async {
        let now = allowed.free().now();
        allowed
            .look_with(move |rows, checks| Sealer::in_the_log(rows, checks, &account, device, now))
            .await
    };
    if let Some(sealer) = look().await? {
        return Ok(sealer);
    }
    allowed.catch_up().await?;
    look()
        .await?
        .ok_or(Refused::Forbidden(WhyForbidden::EntrySignature))
}

/// Looks at signatures on a thread of its own: a thousand of them take half a second, and the others on this thread would wait as long.
async fn off_the_way<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Refused> {
    tokio::task::spawn_blocking(work).await.map_err(|broken| {
        log::error!(target: "azlin::native", "azlin/1: looking at the signatures of sealed keys broke off: {broken}");
        Refused::NotReadable
    })
}

/// The message with which an entry of a member list comes.
const fn verb_of(message: Message) -> Verb {
    match message {
        Message::SpaceCreate => Verb::SpaceCreate,
        Message::SpaceKeyRotate => Verb::SpaceKeyRotate,
        Message::SpaceHistorySet => Verb::SpaceHistorySet,
        Message::GrantSet => Verb::GrantSet,
        Message::GrantRevoke => Verb::GrantRevoke,
        Message::RetentionSet => Verb::RetentionSet,
        Message::RequestCreate => Verb::RequestCreate,
        Message::RequestRevoke => Verb::RequestRevoke,
    }
}

impl Entry for Sent {
    type Taken = EntryAdded;

    const DOING: &'static str = "taking an entry of a member list";

    fn is_what_was_asked(&self, verb: Verb, about: &About) -> Result<(), Refused> {
        if verb != verb_of(self.message) {
            return Err(refused(NotTaken::OtherMessage));
        }
        if about.space() != Some(self.space) {
            return Err(refused(NotTaken::OtherSpace));
        }
        self.entry().map(|_| ()).map_err(refused)
    }

    fn request(self) -> Result<RaftRequest, Refused> {
        Ok(order::request(&Command::Spaces(SpacesCmd::Change(self))))
    }

    fn taken(said: RaftResponse) -> Result<EntryAdded, Refused> {
        match order::answer(said)? {
            Answer::Spaces(SpacesReply::Added(Added {
                seq,
                hash,
                time,
                again,
            })) => Ok(EntryAdded {
                seq,
                hash,
                time,
                again,
            }),
            Answer::Spaces(SpacesReply::Refused(why)) => Err(refused(why)),
            other => Err(order::another(&other)),
        }
    }
}

/// What the client hears when the list did not take something. The registry has the words for it.
fn refused(why: NotTaken) -> Refused {
    let (refusal, body) = why.told();
    Refused::ByTheRegistry(refusal, Bytes::from(body))
}

fn unsound(wrong: Unsound) -> Refused {
    refused(KeyRefused::from(wrong).into())
}

// ---- space_chain_get ----

/// Some entries of a member list, and the head that the metadata group has signed for it. The device works out from the entries who is in the space,
/// and the head says whether anything is missing at the end and how far the files are.
pub(super) async fn space_chain_get<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: SpaceChainGet,
) -> Result<Reply<S>, Refused> {
    allowed.lets_see_people()?;
    let (account, space) = (allowed.account(), allowed.space());
    // Before this server reads on: at that time the list was at least as new as what is read then.
    let now = allowed.free().now();
    allowed.catch_up().await?;
    let read = allowed.look_with(move |rows, checks| {
        // Both come out of one state, so no entry is newer than the head.
        let Some(head) = space_head_of(rows, checks, &account, &space, now)? else {
            return Ok(None);
        };
        let newest = head.place.seq;
        let part = list_part(rows, &account, &space, newest, ask.from, ask.most.get())?;
        Ok(Some((head, part)))
    });
    let (head, ListPart { rows, rest }) = read.await?.ok_or(Refused::Missing(Missing::Space))?;
    let Read::Known(head) = allowed.free().space_head(head).await else {
        // This server is no voter, for example, and another one has the key.
        return Err(Refused::NotReadable);
    };
    let count = Rows::new(rows.len() as u64).ok_or(Refused::NotReadable)?;
    let mut body = Vec::new();
    for row in &rows {
        let row = frame(row).map_err(|why| ours("an entry of a member list", &why))?;
        body.extend_from_slice(&row);
    }
    let answer = SpaceChainGetAnswer {
        head,
        rows: count,
        rest,
    };
    Reply::bytes(answer, Bytes::from(body))
}

// ---- space_key_get ----

/// What the question for keys finds. All of it comes out of one state.
enum Found {
    Keys(Part),
    Missing {
        wraps: Vec<MissingWrap>,
        rest: Rest,
    },
    Note(SealedNote),
    /// Who has made a file request, and with which key.
    Request(Shown),
    Not(NotGiven),
}

fn find(
    rows: &dyn RegistryRead,
    checks: &Checks<'_>,
    who: &Who,
    account: &AccountId,
    ask: &SpaceKeyGet,
    now: LeaderTime,
) -> Result<Found, StoreError> {
    Ok(match given(rows, checks, who, account, ask, now)? {
        Given::Keys(part) => Found::Keys(part),
        Given::Missing { wraps, rest } => Found::Missing { wraps, rest },
        Given::Note(note) => Found::Note(note),
        Given::RequestProof { space, request } => {
            let shown = of_request(rows, checks, account, &space, &request, now)?;
            Found::Request(shown)
        }
        Given::Not(why) => Found::Not(why),
    })
}

/// The sealed keys of somebody.
///
/// "There is no key for you" is said only when this server has read as far as the leader. Example: Anna lets Bob in, and his phone asks another
/// server a moment later. That one reads on first. While nobody leads the group it cannot, and then Bob gets the keys that lie here, and hears
/// "ask again" when there is none. Whoever only sends files hears "ask again" at once: his answer has the signed ends of the lists.
pub(super) async fn space_key_get<S: Store>(
    allowed: Allowed<S, may::Own>,
    ask: SpaceKeyGet,
) -> Result<Reply<S>, Refused> {
    let account = allowed.owner().ok_or(Refused::NotReadable)?;
    let who = allowed.who().ok_or(Refused::Stranger)?;
    let now = allowed.free().now();
    let has_read_on = allowed.catch_up().await;
    let looked =
        allowed.look_with(move |rows, checks| find(rows, checks, &who, &account, &ask, now));
    match looked.await? {
        Found::Keys(Part { keys, rest }) => {
            if keys.is_empty() {
                has_read_on?;
            }
            let keys = List::new(keys).ok_or(Refused::NotReadable)?;
            let answer = SpaceKeyGetAnswer { rest };
            Reply::checked(answer, "sealed keys", &WrappedKeys { keys })
        }
        Found::Missing { wraps, rest } => {
            has_read_on?;
            let wraps = List::new(wraps).ok_or(Refused::NotReadable)?;
            let answer = SpaceKeyGetAnswer { rest };
            Reply::checked(answer, "who has no key", &MissingWraps { wraps })
        }
        Found::Note(note) => {
            let answer = SpaceKeyGetAnswer { rest: Rest::End };
            Reply::bytes(answer, Bytes::from(note.as_bytes().to_vec()))
        }
        Found::Request(shown) => {
            // The group signs "here the list ends, as of now" for this answer. On a server that is behind, somebody may have ended the request a
            // minute ago, and the device would take his entry for one that was put in later.
            has_read_on?;
            proof_of_a_request(&allowed, shown).await
        }
        Found::Not(why) => {
            has_read_on?;
            Err(not_given(why))
        }
    }
}

/// The entry that made a file request, with everything that a device needs to check it. Whoever only sends files cannot read the list of the space, and
/// takes the key for his files from here. The certificate says whose key signed the ends of the lists: a scan station that was off for two months does not
/// know this key yet.
async fn proof_of_a_request<S: Store>(
    allowed: &Allowed<S, may::Own>,
    shown: Shown,
) -> Result<Reply<S>, Refused> {
    let unsigned = match shown {
        Shown::Proof(unsigned) => unsigned,
        Shown::NotHere(why) => {
            log::error!(target: "azlin::native", "azlin/1: the proof of a file request cannot be made: {why:?}");
            return Err(Refused::NotReadable);
        }
    };
    let Read::Known(team) = allowed.free().team_head(unsigned.team).await else {
        // This server is no voter, for example, and another one has the key.
        return Err(Refused::NotReadable);
    };
    let space = match unsigned.space {
        None => None,
        Some(head) => match allowed.free().space_head(head).await {
            Read::Known(head) => Some(head),
            Read::NotThere | Read::NotKnown(_) => return Err(Refused::NotReadable),
        },
    };
    let key = team.signer();
    let certificate = allowed.look(move |rows| certificate_of(rows, &key)).await?;
    // A list can have grown since the rows were read, and the key of the group can have changed. The next question gets a head and entries that fit.
    let proof = unsigned.signed(team, space, &certificate);
    let proof = proof.ok_or(Refused::NotReadable)?;
    let answer = SpaceKeyGetAnswer { rest: Rest::End };
    Reply::checked(answer, "the proof of a file request", &proof)
}

const fn not_given(why: NotGiven) -> Refused {
    match why {
        NotGiven::NoRight => Refused::OutOfScope,
        NotGiven::NoSuch(what) => Refused::Missing(what),
        NotGiven::OtherKey { newest } => Refused::OtherKey { epoch: newest },
    }
}

// ---- keys_add ----

/// Leaves sealed keys for people who should have them, and notes which ones do not open. Each one is looked at by itself, and the answer says at its
/// place what became of it.
pub(super) async fn keys_add<S: Store>(
    allowed: Allowed<S, may::Own>,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let who = allowed.who().ok_or(Refused::Stranger)?;
    // A key is signed by the device that sealed it, and an app has none.
    let device = who.device.ok_or(Refused::OutOfScope)?;
    let NewWraps { keys, damaged } = document(body).await?;
    let sealer = sealer(&allowed, who.account, device).await?;
    let looked = off_the_way(move || Looked::at(keys.into_vec(), |key| sealer.signed(key)));
    let Looked { signed, unsound } = looked.await?;
    let asked = damaged.as_slice().len();
    let said = if signed.is_empty() && asked == 0 {
        // Not one of the keys has the signature of this device, and there is nothing else to ask.
        WrapsAdded {
            outcomes: List::new(Vec::new()).ok_or(Refused::NotReadable)?,
            damaged: List::new(Vec::new()).ok_or(Refused::NotReadable)?,
        }
    } else {
        let keys = List::new(signed).ok_or(Refused::NotReadable)?;
        let new = NewKeys {
            account: who.account,
            member: who.member,
            device,
            keys: NewWraps { keys, damaged },
        };
        allowed.order(new).await?
    };
    // An answer about another number of places belongs to another question.
    if said.damaged.as_slice().len() != asked {
        return Err(Refused::NotReadable);
    }
    let outcomes = together(unsound, said.outcomes.into_vec()).ok_or(Refused::NotReadable)?;
    let added = WrapsAdded {
        outcomes: List::new(outcomes).ok_or(Refused::NotReadable)?,
        damaged: said.damaged,
    };
    Reply::document(KeysAddAnswer {}, "what became of sealed keys", &added)
}

/// Keys that came in one message, after a look at their signatures.
struct Looked {
    /// The ones for the group, in the order of the message.
    signed: Vec<WrappedKey>,
    /// One for each key of the message: what is wrong with it.
    unsound: Vec<Option<WhyUnsound>>,
}

impl Looked {
    fn at(
        keys: Vec<WrappedKey>,
        signed_by: impl Fn(&WrappedKey) -> Result<(), WhyUnsound>,
    ) -> Looked {
        let mut looked = Looked {
            signed: Vec::new(),
            unsound: Vec::new(),
        };
        for key in keys {
            match signed_by(&key) {
                Ok(()) => {
                    looked.signed.push(key);
                    looked.unsound.push(None);
                }
                Err(why) => looked.unsound.push(Some(why)),
            }
        }
        looked
    }
}

/// The answer for each key of the message: what is wrong with its signature, or what the group said about it. `None`: the group has answered about
/// another number of keys than it was asked for.
fn together(unsound: Vec<Option<WhyUnsound>>, added: Vec<WrapAdded>) -> Option<Vec<WrapAdded>> {
    let mut added = added.into_iter();
    let all = unsound.into_iter().map(|why| match why {
        Some(why) => Some(WrapAdded::Unsound { why }),
        None => added.next(),
    });
    let all = all.collect::<Option<Vec<WrapAdded>>>()?;
    added.next().is_none().then_some(all)
}

impl Order<may::Own> for NewKeys {
    type Done = WrapsAdded;

    const DOING: &'static str = "leaving sealed keys for others";

    fn request(self) -> Result<RaftRequest, Refused> {
        Ok(order::request(&Command::Spaces(SpacesCmd::KeysAdd(self))))
    }

    fn done(said: RaftResponse) -> Result<WrapsAdded, Refused> {
        match order::answer(said)? {
            Answer::Spaces(SpacesReply::Keys(added)) => Ok(added),
            Answer::Spaces(SpacesReply::Refused(why)) => Err(refused(why)),
            other => Err(order::another(&other)),
        }
    }
}

#[cfg(test)]
#[path = "spaces_request_test.rs"]
mod request_tests;
#[cfg(test)]
#[path = "spaces_test.rs"]
mod tests;
