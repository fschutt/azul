//! `watch` and `push_register`: a device hears what changes, and says how it is reached while it does not listen.
//!
//! ```text
//!  the device                                   this server
//!  Watch { places, first: 3000 }  ───────►
//!                                 ◄───────  WatchAnswer { alive: 20 s }
//!                                 ◄───────  Alive                        at its old place
//!  Spaces { 1,000 of them }       ───────►
//!                                 ◄───────  HeadChanged { S1, 57 }       at its old place
//!  Spaces { 1,000 }, twice        ───────►
//!                                 ◄───────  HeadChanged { S9, 12 }       at 104: everything up to there was told
//! ```
//!
//! What it hears is read from the database when it is told ([`crate::s3d::feed`]). A device that takes its news slowly
//! holds up only itself: its connection waits, and the feed keeps one mark for each of its spaces.
//!
//! A watch has two ends. In the ordinary one the server has said all that it had to say, and the device comes again with its
//! place: its credential ran out, or the server stops. A watch that is cut means that this server cannot go on, and the
//! device goes to another one, also with its place. Neither loses a change.

use std::sync::Arc;
use std::time::Duration;

use azlin_known::{Read, Why};
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{Exporter, LeaderTime, LogIndex, SealedBlob, SpaceId};
use azlin_registry::dispatch::watch::{NoReach, WatchCmd, WatchReply, Way};
use azlin_registry::dispatch::{Answer, Command};
use azlin_wire::bad::{Bad, NotWritten};
use azlin_wire::body::Body as _;
use azlin_wire::frame::{frame, room, FRAME_PREFIX_BYTES};
use azlin_wire::ids::ObjectName;
use azlin_wire::limits::PUSH_TOKEN_MOST;
use azlin_wire::question::Answered;
use azlin_wire::refuse::WhatRevoked;
use azlin_wire::values::{List, Seconds};
use azlin_wire::verbs::{
    Ended, News, Position, PushRegister, PushRegisterAnswer, Reach, SpaceRange, Watch, WatchAnswer,
    WatchNews, WatchWish, Wish,
};
use bytes::Bytes;
use futures::StreamExt;
use tokio::time::{interval, sleep_until, Instant, MissedTickBehavior};

use super::allowed::news::{is_for_others, Hears, InSpace};
use super::allowed::orders::Order;
use super::allowed::{may, About, Allowed, Asked, Right, Who};
use super::answer::Refused;
use super::between::{After, Body, Out, Start};
use super::limits::Watching;
use super::reply::{ours, tell, whole, Reply};
use super::session::Guest;
use super::store::Store;
use super::verbs::Inner;
use crate::s3d::feed::compare::{differ, Own};
use crate::s3d::feed::rows::{Item, Sees, Wanted, Whom};
use crate::s3d::feed::{Begins, Due, Ear, LetGo, NoEar, Parts, Scope, Taken, Woken};
use crate::s3d::meta::registry::order;

/// The server says something at least this often. A device that hears less knows that the line is dead, and a right that has
/// ended is noticed here when nothing else happens.
const ALIVE: Duration = Duration::from_secs(20);

/// How often a space that is not on the screen makes a piece of news at most.
const NOW_AND_THEN: Duration = Duration::from_secs(5);

/// How much of the body is taken at a time.
const PIECE: usize = 16 << 10;

/// How long a device waits before it may compare again: so many times as long as the comparison took. Whoever compares all
/// the time takes a part of one processor and not all of it.
const REST_AFTER_COMPARING: u32 = 4;

/// Until when a device waits that asked for too much.
const WAITS: u64 = 60;

// ---- watch ----

impl Asked for Watch {
    fn about(&self) -> About {
        About::Account
    }
}

/// How a watch ends. See the module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Nothing is left to say. The device comes again with its place.
    Whole,
    /// This server cannot go on, or the device left.
    Cut,
}

impl From<LetGo> for Ends {
    fn from(LetGo: LetGo) -> Ends {
        Ends::Cut
    }
}

/// Answers `watch`. It goes on until one of the two sides ends it.
pub(super) async fn answer<S: Store>(
    inner: &Arc<Inner<S>>,
    guest: &Guest,
    ask: Watch,
    body: &mut impl Body,
    out: &mut impl Out,
) -> After {
    match Talk::begin(inner, guest, &ask).await {
        Ok((talk, begins)) => talk.run(begins, body, out).await,
        Err(refused) => {
            // that the client left changes nothing for the others on this connection
            let _ = tell(&inner.free, Err::<Reply<S>, Refused>(refused), out).await;
        }
    }
    After::Same
}

/// One watch.
struct Talk<S: Store> {
    allowed: Allowed<S, may::Own>,
    who: Who,
    connection: Exporter,
    ear: Ear,
    /// Before this moment nothing is compared.
    compares_from: Instant,
    /// The place among the streams of news of this server, of which one account gets a part only. It is free again when
    /// the watch ends.
    _place: Watching,
}

impl<S: Store> Talk<S> {
    async fn begin(
        inner: &Arc<Inner<S>>,
        guest: &Guest,
        ask: &Watch,
    ) -> Result<(Talk<S>, Begins), Refused> {
        let allowed: Allowed<S, may::Own> = inner.enter(guest, ask).await?;
        let allowed = allowed.sits_apart();
        let who = allowed.who().ok_or(Refused::Stranger)?;
        let place = allowed.watching()?;
        let places = ask.cursor.as_slice();
        let ear = allowed.feed().listen(who, places, ask.first.get()).await;
        let (ear, begins) = ear.map_err(|why| match why {
            NoEar::NotHere => Refused::Busy,
            NoEar::TooMany => Refused::TooFast { seconds: WAITS },
        })?;
        let talk = Talk {
            allowed,
            who,
            connection: guest.exporter(),
            ear,
            compares_from: Instant::now(),
            _place: place,
        };
        Ok((talk, begins))
    }

    async fn run(mut self, begins: Begins, body: &mut impl Body, out: &mut impl Out) {
        let Some(alive) = Seconds::new(ALIVE.as_secs()) else {
            return;
        };
        let start = Start::of(&Answered::Done(WatchAnswer { alive }));
        let Ok(start) = start.map_err(|why| ours("the answer to watch", &why)) else {
            return;
        };
        if out.begin(start).await.is_err() {
            return;
        }
        match self.goes_on(begins, body, out).await {
            Ends::Whole => {
                let _ = out.end();
            }
            // without the end the device sees that this was not all
            Ends::Cut => {}
        }
    }

    async fn goes_on(&mut self, begins: Begins, body: &mut impl Body, out: &mut impl Out) -> Ends {
        match begins {
            Begins::Now | Begins::AtItsPlace => {}
            Begins::Anew => {
                if let Err(ends) = self.say_at_its_place(News::Resync, out).await {
                    return ends;
                }
            }
        }
        // the rest of a wish stays in here when something else comes first
        let wishes = futures::stream::unfold(Wishes::of(body), |mut wishes| async move {
            let wish = wishes.next().await?;
            Some((wish, wishes))
        });
        // without its type the compiler does not have to compare the borrows in the closure
        let mut wishes = wishes.boxed();
        let mut says_more = true;
        let mut now_and_then = interval(NOW_AND_THEN);
        now_and_then.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut alive = interval(ALIVE);
        alive.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let done = tokio::select! {
                biased;
                () = self.ear.closing() => return Ends::Whole,
                wish = wishes.next(), if says_more => match wish {
                    Some(Ok(wish)) => self.does(wish, out).await,
                    // it is not the protocol, or the device left
                    Some(Err(Broken)) => Err(Ends::Cut),
                    // it has said all that it wants
                    None => {
                        says_more = false;
                        Ok(())
                    }
                },
                _ = alive.tick() => self.say_at_its_place(News::Alive, out).await,
                _ = now_and_then.tick() => match self.ear.ripen() {
                    Ok(()) => self.tell_all(out).await,
                    Err(let_go) => Err(let_go.into()),
                },
                woken = self.ear.woken() => match woken {
                    Woken::News => self.tell_all(out).await,
                    Woken::Closing => return Ends::Whole,
                },
            };
            if let Err(ends) = done {
                return ends;
            }
        }
    }

    async fn does(&mut self, wish: WatchWish, out: &mut impl Out) -> Result<(), Ends> {
        match wish.wish {
            Wish::Spaces { wanted } => {
                let wanted = self.ear.want(wanted.as_slice());
                wanted.map_err(|(NoEar::NotHere | NoEar::TooMany)| Ends::Cut)
            }
            Wish::Compare { ranges } => self.compare(ranges.as_slice(), out).await,
        }
    }

    /// Tells everything that is due now.
    async fn tell_all(&mut self, out: &mut impl Out) -> Result<(), Ends> {
        loop {
            let taken = self.ear.take()?;
            if taken.is_empty() {
                return Ok(());
            }
            self.tell(taken, out).await?;
        }
    }

    /// Tells what is in hand. The place moves with the last piece of it, and not before.
    async fn tell(&mut self, taken: Taken, out: &mut impl Out) -> Result<(), Ends> {
        let items = match self.read(taken).await {
            Ok(items) => items,
            Err(why) => return Err(self.refused(why, out).await),
        };
        let now = self.allowed.free().now();
        let mut left = items.into_iter();
        let mut next = left.find(|item| !is_needless(item, &self.who, now));
        // whoever manages a space and has its key too is meant by two rows, and hears one
        let mut awaited = Vec::new();
        while let Some(item) = next {
            next = left.find(|item| !is_needless(item, &self.who, now));
            if let News::KeyAwaited { at } = &item.news {
                if awaited.contains(at) {
                    continue;
                }
            }
            // it is asked right before the piece goes out: a slow device can take a minute for the piece before it
            match self.allowed.hears(&item).await {
                Ok(Hears::Yes) => {}
                Ok(Hears::No) => continue,
                Err(why) => return Err(self.refused(why, out).await),
            }
            if let News::KeyAwaited { at } = &item.news {
                awaited.push(*at);
            }
            let at = match next {
                Some(_) => self.ear.place()?,
                None => self.ear.told()?,
            };
            self.say(at, item.news, out).await?;
        }
        // when nothing of it was for this device, the next piece of news has the new place
        self.ear.told()?;
        Ok(())
    }

    /// Reads what happened, the most urgent first. A space that he may not read is left out.
    async fn read(&self, taken: Taken) -> Result<Vec<Item>, Refused> {
        let mut wanted = Vec::with_capacity(taken.scopes.len());
        for (scope, due) in taken.scopes {
            let owner = match scope {
                Scope::Account(account) => account,
                Scope::Space(space) => match self.allowed.in_space(space, Right::Read).await? {
                    InSpace::Yes { owner } => owner,
                    InSpace::No => continue,
                },
            };
            wanted.push(Wanted {
                scope,
                owner,
                from: due.first,
                parts: due.parts,
            });
        }
        let pages = self.allowed.feed().pages(wanted.clone()).await;
        let pages = pages.map_err(|why| Refused::by_store(&why, "reading what is new"))?;
        let mut items = Vec::new();
        for (wanted, page) in wanted.iter().zip(pages) {
            items.extend(page.items);
            for (part, first) in page.rest {
                let parts = Parts::of(part);
                let more = self.ear.goes_on(wanted.scope, Due { first, parts });
                more.map_err(|LetGo| Refused::NotNow)?;
            }
        }
        items.extend(hints(taken.written));
        items.sort_by_key(|item| rank(&item.news));
        Ok(items)
    }

    /// Says something that is not about a change, at the place up to which everything was told.
    async fn say_at_its_place(&mut self, news: News, out: &mut impl Out) -> Result<(), Ends> {
        match self.allowed.still().await {
            Ok(()) => {
                let at = self.ear.place()?;
                self.say(at, news, out).await
            }
            Err(why) => Err(self.refused(why, out).await),
        }
    }

    async fn say(&self, at: Position, news: News, out: &mut impl Out) -> Result<(), Ends> {
        let news = WatchNews { at, news };
        let bytes = news.check().map_err(NotWritten::from);
        let bytes = bytes.and_then(|()| frame(&news)).map_err(|why| {
            let _ = ours("a piece of news", &why);
            Ends::Cut
        })?;
        tokio::select! {
            biased;
            said = out.piece(Bytes::from(bytes)) => said.map_err(|_| Ends::Cut),
            // a device that takes nothing does not keep the server from stopping
            () = self.ear.closing() => Err(Ends::Cut),
        }
    }

    /// What a device hears when its watch cannot go on.
    async fn refused(&self, why: Refused, out: &mut impl Out) -> Ends {
        let what = match (why, self.who.device) {
            // the last thing that it hears here: ask for the proof
            (Refused::Revoked(WhatRevoked::Member | WhatRevoked::Account, _), _)
            | (Refused::Ended(_) | Refused::Revoked(WhatRevoked::Device, _), None) => {
                let member = self.who.member;
                Ended::Member { member }
            }
            (Refused::Ended(_) | Refused::Revoked(WhatRevoked::Device, _), Some(device)) => {
                Ended::Device { device }
            }
            // it renews its credential and comes again
            (Refused::Expired | Refused::Revoked(WhatRevoked::Credential, _), _) => {
                return Ends::Whole;
            }
            (why, _) => {
                log::info!(target: "azlin::native", "azlin/1: a watch ends here, and the device goes to another server: {why:?}");
                return Ends::Cut;
            }
        };
        let said = match self.ear.place() {
            Ok(at) => self.say(at, News::Revoked { what }, out).await,
            Err(let_go) => Err(let_go.into()),
        };
        said.map_or_else(|ends| ends, |()| Ends::Whole)
    }

    async fn compare(&mut self, ranges: &[SpaceRange], out: &mut impl Out) -> Result<(), Ends> {
        tokio::select! {
            () = sleep_until(self.compares_from) => {}
            () = self.ear.closing() => return Err(Ends::Whole),
        }
        let began = Instant::now();
        let own = self.own_list().await?;
        let Some(spans) = List::new(differ(self.connection.as_bytes(), ranges, &own)) else {
            // there are never more parts in the answer than in the question
            return Err(Ends::Cut);
        };
        let took = began.elapsed();
        self.compares_from = Instant::now() + took.saturating_mul(REST_AFTER_COMPARING);
        self.say_at_its_place(News::Differ { spans }, out).await
    }

    /// The spaces that he may read, with their heads: those of his account, and those of others that he has named.
    async fn own_list(&self) -> Result<Own, LetGo> {
        let mut spaces = self.ear.spaces()?;
        let Ok(of_account) = self.allowed.spaces_of_account().await else {
            // the device takes all of its spaces for changed, and reads them
            return Ok(Own::NotRead);
        };
        spaces.extend(of_account);
        spaces.sort_unstable();
        spaces.dedup();
        let mut mine = Vec::with_capacity(spaces.len());
        for space in spaces {
            match self.allowed.in_space(space, Right::Read).await {
                Ok(InSpace::Yes { owner }) => mine.push((owner, space)),
                Ok(InSpace::No) => {}
                Err(_) => return Ok(Own::NotRead),
            }
        }
        match self.allowed.feed().heads(mine).await {
            Ok(heads) => Ok(Own::Read(heads)),
            Err(why) => {
                let _ = Refused::by_store(&why, "comparing a list of spaces");
                Ok(Own::NotRead)
            }
        }
    }
}

/// What goes out first when several things are to be told: that something was taken back or has another key, then what somebody
/// has to look at, then files, and what a device can do without comes last. Whoever waits for a key asks for it now and then,
/// so both words about keys are such that a device can do without them. The one for himself lets him read, so it goes before the files.
const fn rank(news: &News) -> u8 {
    match news {
        News::Resync
        | News::Revoked { .. }
        | News::KeyEpoch { .. }
        | News::PolicyChanged { .. } => 0,
        News::TeamLog { .. }
        | News::SpaceLog { .. }
        | News::InboxItem { .. }
        | News::KeyArrived { .. }
        | News::Differ { .. } => 1,
        News::HeadChanged { .. } => 2,
        News::ObjectsWritten { .. }
        | News::PeerOnline { .. }
        | News::LinkUsed { .. }
        | News::KeyAwaited { .. }
        | News::Alive => 3,
    }
}

/// Something for certain other people, an address that has run out, or the one of the device itself.
fn is_needless(item: &Item, who: &Who, now: LeaderTime) -> bool {
    if is_for_others(item.whom, who) {
        return true;
    }
    match &item.news {
        News::PeerOnline { address } => {
            address.until() <= now || who.device == Some(address.device())
        }
        News::HeadChanged { .. }
        | News::TeamLog { .. }
        | News::SpaceLog { .. }
        | News::Revoked { .. }
        | News::KeyEpoch { .. }
        | News::PolicyChanged { .. }
        | News::InboxItem { .. }
        | News::ObjectsWritten { .. }
        | News::LinkUsed { .. }
        | News::KeyArrived { .. }
        | News::KeyAwaited { .. }
        | News::Resync
        | News::Differ { .. }
        | News::Alive => false,
    }
}

/// The packs that others have sent, those of one space together.
fn hints(mut written: Vec<(SpaceId, ObjectName)>) -> Vec<Item> {
    written.sort_by_key(|(space, _)| *space);
    let spaces = written.chunk_by(|(one, _), (next, _)| one == next);
    let hints = spaces.filter_map(|of_one| {
        let (space, _) = of_one.first()?;
        let names = of_one.iter().map(|(_, name)| name.clone()).collect();
        Some(Item {
            index: LogIndex::ZERO,
            whom: Whom::Listeners,
            sees: Sees::Readers(*space),
            news: News::ObjectsWritten {
                space: *space,
                names: List::new(names)?,
            },
        })
    });
    hints.collect()
}

/// The device left, or what it sends is no wish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Broken;

/// The wishes in a body, one behind the other.
struct Wishes<'a, B> {
    body: &'a mut B,
    /// What has come and is not a whole wish yet. It never has more than one wish and one piece.
    have: Vec<u8>,
}

impl<'a, B: Body> Wishes<'a, B> {
    fn of(body: &'a mut B) -> Wishes<'a, B> {
        Wishes {
            body,
            have: Vec::new(),
        }
    }

    /// `None`: the device has said all that it wants.
    async fn next(&mut self) -> Option<Result<WatchWish, Broken>> {
        loop {
            match self.first_whole() {
                Ok(Some(wish)) => return Some(Ok(wish)),
                Ok(None) => {}
                Err(_) => return Some(Err(Broken)),
            }
            match self.body.next(PIECE).await {
                Ok(Some(piece)) => self.have.extend_from_slice(&piece),
                Ok(None) if self.have.is_empty() => return None,
                Ok(None) | Err(_) => return Some(Err(Broken)),
            }
        }
    }

    fn first_whole(&mut self) -> Result<Option<WatchWish>, Bad> {
        let Some((prefix, rest)) = self.have.split_first_chunk::<FRAME_PREFIX_BYTES>() else {
            return Ok(None);
        };
        // a length that no wish has is refused here, before anything of it is kept
        let length = room::<WatchWish>(*prefix)?;
        let Some(bytes) = rest.get(..length) else {
            return Ok(None);
        };
        let wish = WatchWish::read(bytes)?;
        self.have.drain(..FRAME_PREFIX_BYTES + length);
        Ok(Some(wish))
    }
}

// ---- push_register ----

impl Asked for PushRegister {
    fn about(&self) -> About {
        About::Account
    }
}

/// What a device says about the ways to it.
struct Says(WatchCmd);

impl Order<may::Own> for Says {
    type Done = ();

    const DOING: &'static str = "writing down how a device is reached";

    fn request(self) -> Result<RaftRequest, Refused> {
        Ok(order::request(&Command::Watch(self.0)))
    }

    fn done(said: RaftResponse) -> Result<(), Refused> {
        match order::answer(said)? {
            Answer::Watch(WatchReply::Kept) => Ok(()),
            Answer::Watch(WatchReply::Refused(why)) => Err(match why {
                // the leader knows it already, and this server hears of it, and of the reason, in a moment
                NoReach::Revoked => {
                    Refused::Revoked(WhatRevoked::Device, Read::NotKnown(Why::NoAnswer))
                }
                NoReach::NoDevice | NoReach::NotActive => Refused::OutOfScope,
                NoReach::OfAnother | NoReach::NotSigned | NoReach::Over | NoReach::TooLong => {
                    Refused::Bad(Bad::NotAllowed { field: "address" })
                }
            }),
            Answer::Stopped(why) => Err(why.into()),
            other => Err(order::another(&other)),
        }
    }
}

pub(super) async fn push_register<S: Store>(
    allowed: Allowed<S, may::Own>,
    ask: PushRegister,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let who = allowed.who().ok_or(Refused::Stranger)?;
    // an app has no device, and nobody wakes it
    let device = who.device.ok_or(Refused::OutOfScope)?;
    let way = match ask.reach {
        Reach::Push => {
            let token = whole(body, u64::from(PUSH_TOKEN_MOST)).await?;
            let token = SealedBlob::from_slice(&token);
            Way::Push(token.map_err(|_| Refused::Bad(Bad::NotAllowed { field: "token" }))?)
        }
        Reach::NoPush => Way::NoPush,
        Reach::Peer { address } => Way::Peer(address),
        Reach::NoPeer => Way::NoPeer,
    };
    let says = Says(WatchCmd::Reach {
        account: who.account,
        member: who.member,
        device,
        way,
    });
    allowed.order(says).await?;
    Reply::header(PushRegisterAnswer {})
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
