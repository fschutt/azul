//! The head of a space: which files it has. `head_get`, `head_set` and `head_list`.
//!
//! The head is a row of the registry and no object. Each new one names the one it was built on, by its number and its
//! hash, and it counts only when that one is still the newest. So when two devices change the same space at the same
//! time, one of them hears `conflict` with the head of the other and puts its change on top of that.
//!
//! In the same step the registry looks whether the files are there that the new head needs, and notes what still needs
//! them. So nobody can delete a file between the look and the head.

use azlin_known::Read;
use azlin_registry::dispatch::spaces::fetch::space_head_of;
use azlin_registry::dispatch::sync::{read, HeadBy, HeadDone, HeadSet as Set, SyncCmd, SyncReply};
use azlin_wire::ids::{Named, ObjectName};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{
    HeadGet, HeadGetAnswer, HeadList, HeadListAnswer, HeadNow, HeadSet, HeadSetAnswer, KeptHeads,
    MayLose, NewHead, Newest, Pieces, Seen,
};
use bytes::Bytes;

use super::account::Writes;
use super::allowed::orders::other_reply;
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::limit::End;
use super::mark::{Holds, Mark};
use super::reply::{document, Reply};
use super::store::Store;

impl Asked for HeadGet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for HeadSet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for HeadList {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

/// How far this server had read when it looked at a head.
async fn seen<S: Store>(allowed: &Allowed<S, may::Read>) -> Seen {
    match allowed.catch_up().await {
        // everything that the leader had when it was asked, and so the newest head
        Ok(()) => Seen::Leader,
        Err(why) => {
            allowed.told().old_heads.say(|| {
                log::info!(target: "azlin::native", "azlin/1: a head is read that may be an old one: {why:?}");
            });
            Seen::MaybeOld
        }
    }
}

/// Whether this server signs that a space has no files.
///
/// An old state is not signed. Example: this server has not read yet that Alice has put 300 files there. With a signed
/// "there are none" her new laptop would begin with an empty folder. A head that is there says everything itself.
const fn signs_never(head: HeadNow, seen: Seen) -> bool {
    match (head, seen) {
        (HeadNow::Never { .. }, Seen::Leader) => true,
        (HeadNow::Never { .. }, Seen::MaybeOld)
        | (HeadNow::At { .. }, Seen::Leader | Seen::MaybeOld) => false,
    }
}

/// Says which head a space has now. When nobody leads the metadata group, it is the one that this server knows, and the
/// answer says so: whoever only reads goes on with it, and nobody builds a change on it.
pub(super) async fn head_get<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: HeadGet,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    // from before this server reads on: what it reads then is at least as new
    let now = allowed.free().now();
    let seen = seen(&allowed).await;
    let (account, space) = (allowed.account(), allowed.space());
    let there = allowed.look_with(move |rows, checks| {
        let (head, value) = read::head_now(rows, &account, &space)?;
        let signs = if signs_never(head, seen) {
            space_head_of(rows, checks, &account, &space, now)?
        } else {
            None
        };
        Ok((head, value, signs))
    });
    let (head, value, signs) = there.await?;
    let number = match head {
        HeadNow::Never { .. } => None,
        HeadNow::At { number, .. } => Some(number),
    };
    let older = match ask.newest {
        Newest::Never => false,
        Newest::Head { number: seen } => number.is_none_or(|number| number < seen),
    };
    match (older, seen) {
        (false, _) => {}
        // No other server has a newer one, so `lagging` would be wrong. The device judges what it means that a head went
        // back.
        (true, Seen::Leader) => {
            allowed.told().newer_head.say(|| {
                log::error!(target: "azlin::native", "azlin/1: a device says that it has seen a newer head than the one that is here");
            });
        }
        (true, Seen::MaybeOld) => {
            let leader = allowed.leader().await;
            return Err(Refused::Behind { leader });
        }
    }
    let signed = match signs {
        Some(says) => match allowed.free().space_head(says).await {
            Read::Known(signed) => Setting::Is(signed),
            // nobody signs now, and the device asks again
            Read::NotThere | Read::NotKnown(_) => Setting::Unset,
        },
        None => Setting::Unset,
    };
    let answer = HeadGetAnswer { head, seen, signed };
    match head {
        HeadNow::Never { .. } => Reply::header(answer),
        HeadNow::At { .. } => Reply::bytes(answer, Bytes::from(value)),
    }
}

/// Puts a new head in the place of the expected one. A client that hears "it may have been done" sends the same once more,
/// and the registry finds that it stands there already.
pub(super) async fn head_set<S: Store>(
    allowed: Allowed<S, may::Change>,
    ask: HeadSet,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    // an account that is full takes a head all the same, because with it somebody can make room again
    allowed.room(Writes::Index)?;
    let who = allowed.who().ok_or(Refused::Stranger)?;
    // an app has no device, and the history says for each head which device wrote it
    let device = who.device.ok_or(Refused::OutOfScope)?;
    let new: NewHead = document(body).await?;
    let entries = entries(&new);
    let end = End::after(allowed.rules().answer);
    let set = SyncCmd::HeadSet(Set {
        account: allowed.account(),
        by: HeadBy {
            account: who.account,
            member: who.member,
            device,
        },
        ask,
        new,
    });
    let HeadDone { again, at } = match allowed.order(set).await? {
        SyncReply::Head(done) => done,
        other => return Err(other_reply(&other)),
    };
    // the head stands, so the answer goes out in time, also when a server does not say what it has
    let pieces = end.or(UNKNOWN, pieces_of(&allowed, &entries)).await;
    Reply::header(HeadSetAnswer {
        again,
        number: at.number,
        hash: at.hash,
        time: at.time,
        pieces,
    })
}

/// Nobody has said that he has a piece.
const UNKNOWN: Pieces = Pieces::NotHome {
    may_lose: MayLose::NoServer,
};

/// The files of the repository that a new head brings: its own entry is among them.
fn entries(new: &NewHead) -> Vec<Named> {
    let needs = new.needs.as_slice().iter();
    let of_it = needs.filter(|named| match named.name {
        ObjectName::Repository { .. } => true,
        ObjectName::Pack { .. } | ObjectName::Drop { .. } => false,
    });
    of_it.cloned().collect()
}

/// How safe the entries are. A server that cannot tell is no error: the app hears "not at home" and asks later.
async fn pieces_of<S: Store>(allowed: &Allowed<S, may::Change>, entries: &[Named]) -> Pieces {
    let mut pieces = None;
    for entry in entries {
        let mark = Mark {
            holds: Holds::Files,
            hash: entry.hash,
        };
        let one = match allowed.stored(&entry.name, &mark).await {
            Ok(stored) => stored.pieces,
            Err(_) => UNKNOWN,
        };
        pieces = Some(pieces.map_or(one, |all| worse(all, one)));
    }
    // the registry takes no head that does not name its own entry, so there is always one
    pieces.unwrap_or(UNKNOWN)
}

/// The one of the two that says less.
fn worse(one: Pieces, other: Pieces) -> Pieces {
    match (one, other) {
        (Pieces::Home { may_lose }, Pieces::Home { may_lose: too }) => Pieces::Home {
            may_lose: may_lose.min(too),
        },
        (
            Pieces::Home { may_lose } | Pieces::NotHome { may_lose },
            Pieces::Home { may_lose: too } | Pieces::NotHome { may_lose: too },
        ) => Pieces::NotHome {
            may_lose: may_lose.min(too),
        },
    }
}

/// The older heads of a space: with them somebody finds the files of yesterday.
pub(super) async fn head_list<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: HeadList,
) -> Result<Reply<S>, Refused> {
    allowed.lets_read()?;
    // whoever lost the answer to his `head_set` looks here whether it happened, so an old list would be wrong
    allowed.catch_up().await?;
    let (account, space) = (allowed.account(), allowed.space());
    let most = u32::try_from(ask.most.get()).unwrap_or(u32::MAX);
    let page = allowed.look(move |rows| read::heads_page(rows, &account, &space, ask.from, most));
    let page = page.await?;
    let answer = HeadListAnswer {
        kept: page.kept,
        rest: page.rest,
    };
    match page.kept {
        KeptHeads::Never => Reply::header(answer),
        KeptHeads::From { .. } => Reply::checked(answer, "a list of heads", &page.heads),
    }
}

#[cfg(test)]
#[path = "heads_test.rs"]
mod tests;
