//! The program that has the login of the off-site target.
//!
//! The store seals what it copies and hands it to this program. What this program has: the address and the
//! login of the target, and one way out. What it does not have: the key that opens the copy, a file, and
//! a port that a stranger can reach.
//!
//! What a store can do that somebody took over: read the sealed files of the copy, and add new ones. It
//! takes at most [`DELETES_AN_HOUR`] files out of the copy within an hour, whether it deletes them or
//! puts others in their place, and a line in the log says for each hour how many left. A snapshot is never
//! replaced, and at most [`SNAPSHOT_FILES_A_DAY`] files of snapshots go within a day: without a snapshot,
//! the files of the copy have no names. The program counts in its memory, so a new start of the server begins
//! both counts anew. The store has no order that starts this program again. It does not reach what else lies at the target, because the
//! program takes the names of [`layout`] only.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::node_toml::{NodeToml, OffsiteToml};
use azlin_proto::units::ByteSize;
use bytes::{Bytes, BytesMut};
use futures::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::io::ReadHalf;

use super::dav::{Dav, DavError, Moved, Over, Placed};
use super::layout::{self, File, Kind, State};
use super::orders::{Answer, Order, What, ORDER_MAX};
use super::{http_client, seal, BodyStream, SIDECAR_MAX};
use crate::contract::started::{LineName, Started};
use crate::s3d::node_rows::line::Wires;
use crate::s3d::node_rows::talk::{self, Stream};
use crate::s3d::NodeError;
use crate::util::dns::NodeResolver;

/// How many files leave the copy within an hour at most, unless node.toml says `deletes_an_hour`. A version
/// is two files, so this is 12,000 versions a day. More than that waits: what is deleted here leaves the
/// copy later, and a version that was not meant to go is still there when somebody looks.
pub const DELETES_AN_HOUR: u32 = 1_000;
/// The same for the snapshots and the files beside them, within a day. One snapshot comes each hour and one
/// goes, so 48 files go on a day.
pub const SNAPSHOT_FILES_A_DAY: u32 = 60;
/// How long an order may take until it is there, without its file.
const ORDER_WITHIN: Duration = Duration::from_secs(10);
/// The most orders that are obeyed at the same time.
const AT_ONCE: usize = 32;
/// The most groups whose directories are remembered. After that they are made again, which changes
/// nothing at the target.
const GROUPS_KNOWN: usize = 64;

/// What the program is started with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopySettings {
    /// node.toml's `[offsite]` without the key.
    pub target: OffsiteToml,
    /// node.toml has a key, so the metadata of the copy leaves sealed.
    pub sealed: bool,
    pub deletes_an_hour: u32,
    pub dns: Vec<String>,
    pub dns_fallback: Vec<String>,
}

impl CopySettings {
    /// The part of `node` for this program. None: node.toml names no target, and there is no program.
    #[must_use]
    pub fn of(node: &NodeToml) -> Option<CopySettings> {
        node.offsite.url.as_ref()?;
        // a key that does not read is one: the store says what is wrong with it, and nothing leaves plain
        let sealed = !matches!(seal::key_of(&node.offsite), Ok(None));
        let target = OffsiteToml {
            key: None,
            restore_from: None,
            read_plain: false,
            ..node.offsite.clone()
        };
        Some(CopySettings {
            target,
            sealed,
            deletes_an_hour: node.offsite.deletes_an_hour.unwrap_or(DELETES_AN_HOUR),
            dns: node.dns.clone(),
            dns_fallback: node.dns_fallback.clone(),
        })
    }

    /// The program, which finds the target through `dns`.
    #[must_use]
    pub fn program(&self, dns: &NodeResolver) -> Program {
        let root =
            http_client(&self.target, Some(dns)).and_then(|http| Dav::new(&self.target, http));
        if let Err(why) = &root {
            crate::event!(log::Level::Error, "offsite_error", "{why}");
        }
        Program::new(root, self.sealed, self.deletes_an_hour)
    }
}

/// How many files left the copy lately.
struct Leaves {
    /// "files" or "files of snapshots", for the log.
    what: &'static str,
    most: u32,
    within: Within,
    /// When a slot began, and how many files left in it. The oldest is in front.
    slots: VecDeque<(Instant, u32)>,
    /// The log says it once until files may leave again.
    said: bool,
}

/// The time for which a file counts that left.
#[derive(Clone, Copy)]
enum Within {
    Hour,
    Day,
}

impl Within {
    const fn slot(self) -> Duration {
        match self {
            Within::Hour => Duration::from_secs(60),
            Within::Day => Duration::from_secs(60 * 60),
        }
    }

    /// A slot counts until its last file is an hour or a day old.
    const fn counts_for(self) -> Duration {
        match self {
            Within::Hour => Duration::from_secs(61 * 60),
            Within::Day => Duration::from_secs(25 * 60 * 60),
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Within::Hour => "hour",
            Within::Day => "day",
        }
    }
}

impl Leaves {
    fn new(what: &'static str, most: u32, within: Within) -> Leaves {
        Leaves {
            what,
            most,
            within,
            slots: VecDeque::new(),
            said: false,
        }
    }

    /// One file leaves the copy at `now`.
    ///
    /// # Errors
    /// As many as may have left already.
    fn take(&mut self, now: Instant) -> Result<(), DavError> {
        let counts_for = self.within.counts_for();
        while self
            .slots
            .front()
            .is_some_and(|(began, _)| now.saturating_duration_since(*began) >= counts_for)
        {
            self.slots.pop_front();
        }
        let left: u32 = self
            .slots
            .iter()
            .fold(0u32, |all, (_, count)| all.saturating_add(*count));
        if left >= self.most {
            let why = format!(
                "{left} {} left the copy within the last {}, and more may not: the next ones go later",
                self.what,
                self.within.word()
            );
            if !std::mem::replace(&mut self.said, true) {
                crate::event!(log::Level::Warn, "offsite_error", "{why}");
            }
            return Err(DavError::Later(why));
        }
        self.said = false;
        match self.slots.back_mut() {
            Some((began, count)) if now.saturating_duration_since(*began) < self.within.slot() => {
                *count = count.saturating_add(1);
            }
            Some(_) | None => self.slots.push_back((now, 1)),
        }
        Ok(())
    }
}

/// How many files left since the log last said it.
#[derive(Default)]
struct Hour {
    began: Option<Instant>,
    left: u32,
}

impl Hour {
    const LONG: Duration = Duration::from_secs(60 * 60);

    fn one_left(&mut self, now: Instant) {
        self.began.get_or_insert(now);
        self.left = self.left.saturating_add(1);
    }

    /// How many files left in the hour that is over at `now`. `None`: it is not over, or no file left.
    fn is_over(&mut self, now: Instant) -> Option<u32> {
        let began = self.began?;
        if now.saturating_duration_since(began) < Self::LONG {
            return None;
        }
        self.began = None;
        Some(std::mem::take(&mut self.left))
    }
}

/// What the program remembers about the files that left.
struct Left {
    /// Versions and what belongs to them.
    files: Leaves,
    snapshots: Leaves,
    hour: Hour,
}

impl Left {
    fn new(deletes_an_hour: u32) -> Left {
        Left {
            files: Leaves::new("files", deletes_an_hour, Within::Hour),
            snapshots: Leaves::new("files of snapshots", SNAPSHOT_FILES_A_DAY, Within::Day),
            hour: Hour::default(),
        }
    }
}

/// The program, with the login of the target.
pub struct Program {
    /// Why there is no client, when node.toml does not give one: every order is answered with it.
    root: Result<Dav, String>,
    groups: Mutex<HashMap<String, Arc<Dav>>>,
    sealed: bool,
    left: Mutex<Left>,
}

/// What an order is answered with.
enum Reply {
    Only(Answer),
    File(Bytes),
    Stream(BodyStream),
}

type FromStore = ReadHalf<Box<dyn Stream>>;

/// A file on its way from the store to the target.
///
/// The last piece waits here until the store has said that this was all. The store compares the hash behind the last byte. When it is another one,
/// it says no end, and the target never gets the whole file.
struct Comes {
    path: String,
    from: FromStore,
    /// A piece that has come and has not gone on yet. Empty: there is none.
    hand: Bytes,
    /// How many bytes come after it.
    left: u64,
    ended: bool,
}

impl Comes {
    /// The next piece for the target. `None`: that was all.
    async fn next(&mut self) -> Result<Option<Bytes>, NodeError> {
        let path = self.path.clone();
        let broke = |why: String| NodeError::Body(format!("PUT {path}: {why}"));
        loop {
            let is_the_last = self.left == 0;
            if !self.hand.is_empty() && (self.ended || !is_the_last) {
                return Ok(Some(std::mem::take(&mut self.hand)));
            }
            if self.ended {
                return if is_the_last {
                    Ok(None)
                } else {
                    Err(broke(another_length(&path).to_string()))
                };
            }
            let piece = talk::take_piece(&mut self.from).await;
            match piece.map_err(|why| broke(why.to_string()))? {
                Some(piece) => {
                    let left = self.left.checked_sub(piece.len() as u64);
                    self.left = left.ok_or_else(|| broke(another_length(&path).to_string()))?;
                    self.hand = piece;
                }
                None => self.ended = true,
            }
        }
    }
}

impl Program {
    #[must_use]
    pub fn new(root: Result<Dav, String>, sealed: bool, deletes_an_hour: u32) -> Program {
        Program {
            root,
            groups: Mutex::new(HashMap::new()),
            sealed,
            left: Mutex::new(Left::new(deletes_an_hour)),
        }
    }

    /// The client for the files below `group`.
    fn group(&self, group: &str) -> Result<Arc<Dav>, DavError> {
        if !layout::is_group(group) {
            return Err(no_name(group));
        }
        let root = self.root.as_ref().map_err(|why| {
            DavError::Unusable(format!("cannot be used with this node.toml: {why}"))
        })?;
        let mut groups = self.groups.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(dav) = groups.get(group) {
            return Ok(dav.clone());
        }
        if groups.len() >= GROUPS_KNOWN {
            groups.clear();
        }
        let dav = Arc::new(root.at(group));
        groups.insert(group.to_string(), dav.clone());
        Ok(dav)
    }

    /// One file of this kind leaves the copy now.
    ///
    /// # Errors
    /// [`DavError::Later`].
    fn may_leave(&self, kind: Kind) -> Result<(), DavError> {
        let now = Instant::now();
        let mut left = self.left.lock().unwrap_or_else(|p| p.into_inner());
        match kind {
            Kind::Snapshot | Kind::SnapshotInfo => left.snapshots.take(now)?,
            Kind::Object | Kind::Sidecar | Kind::Cursor | Kind::Journal => left.files.take(now)?,
        }
        left.hour.one_left(now);
        Ok(())
    }

    /// Says for each hour how many files left the copy in it. An hour without one has no line.
    async fn says_what_left(&self) -> Infallible {
        loop {
            tokio::time::sleep(Within::Hour.slot()).await;
            let over = {
                let mut left = self.left.lock().unwrap_or_else(|p| p.into_inner());
                left.hour.is_over(Instant::now())
            };
            if let Some(count) = over {
                crate::event!(
                    log::Level::Info,
                    "offsite",
                    "{count} files left the copy within an hour"
                );
            }
        }
    }

    /// Does what `order` says. The file of an upload comes from `from`.
    async fn obey(&self, order: Order, from: FromStore) -> Result<Reply, DavError> {
        let dav = self.group(&order.group)?;
        Ok(match order.what {
            What::Probe => Reply::Only(Answer::Target(dav.probe().await?)),
            What::Put { path, bytes } => {
                let file = named(&path)?;
                if file.state != State::Part {
                    return Err(DavError::Unusable(format!(
                        "takes a file under the name of a part first, and {path} is none"
                    )));
                }
                let body = self.body(&path, file.kind, from, bytes).await?;
                dav.put_stream(&path, body, ByteSize::new(bytes)).await?;
                Reply::Only(Answer::Done)
            }
            What::Whole { path } => {
                let kind = whole(&path)?;
                Reply::Only(match self.place(&dav, &path, kind).await? {
                    Placed::Now => Answer::Done,
                    Placed::ThereAlready => Answer::ThereAlready,
                })
            }
            What::Get { path, range, most } => {
                named(&path)?;
                let most = most.min(seal::sealed_len(SIDECAR_MAX.get()));
                match dav.get(&path, range, ByteSize::new(most)).await? {
                    Some(bytes) => Reply::File(bytes),
                    None => Reply::Only(Answer::NoFile),
                }
            }
            What::Read { path, bytes } => {
                named(&path)?;
                match dav.get_stream(&path, ByteSize::new(bytes)).await? {
                    Some(body) => Reply::Stream(body),
                    None => Reply::Only(Answer::NoFile),
                }
            }
            What::Delete { path } => {
                match named(&path)? {
                    File {
                        state: State::Part, ..
                    } => {}
                    // without it the copier copies everything anew
                    File {
                        kind: Kind::Cursor,
                        state: State::Whole,
                    }
                    // and without a line of the list a stolen device comes back with the next restore
                    | File {
                        kind: Kind::Journal,
                        state: State::Whole,
                    } => return Err(no_name(&path)),
                    File {
                        kind:
                            kind @ (Kind::Object
                            | Kind::Sidecar
                            | Kind::Snapshot
                            | Kind::SnapshotInfo),
                        state: State::Whole,
                    } => self.may_leave(kind)?,
                }
                dav.delete(&path).await?;
                Reply::Only(Answer::Done)
            }
            What::List { dir } => {
                if !layout::is_dir(&dir) {
                    return Err(no_name(&dir));
                }
                Reply::Only(Answer::Names(dav.list(&dir).await?))
            }
        })
    }

    /// The part of `path` takes its place. A file that has this place already leaves the copy with
    /// that, so it counts as one that is deleted. Two kinds of files are never replaced:
    ///
    /// - A version. The copier goes over the whole copy once more when its cursor is lost, and finds each version there already. A damaged one it
    ///   deletes first.
    /// - A snapshot. The copier looks first whether it is there.
    async fn place(&self, dav: &Dav, path: &str, kind: Kind) -> Result<Placed, DavError> {
        let part = layout::part_of(path);
        let over = match kind {
            // the copier writes it anew in every round
            Kind::Cursor => Over::Replace,
            Kind::Object | Kind::Sidecar | Kind::Snapshot | Kind::SnapshotInfo | Kind::Journal => {
                Over::Keep
            }
        };
        match dav.rename(&part, path, over).await? {
            Moved::Done => return Ok(Placed::Now),
            Moved::NameTaken => {}
        }
        let is_there = match kind {
            // its name comes out of its bytes, so these lines are there already
            Kind::Journal => true,
            Kind::Object => {
                let length = dav.length(&part).await?;
                length.is_some() && length == dav.length(path).await?
            }
            Kind::Snapshot | Kind::SnapshotInfo => {
                return Err(DavError::Unusable(format!(
                    "has {path} already, and a snapshot is never replaced"
                )))
            }
            Kind::Sidecar | Kind::Cursor => false,
        };
        if is_there {
            dav.delete(&part).await?;
            return Ok(Placed::ThereAlready);
        }
        self.may_leave(kind)?;
        dav.rename(&part, path, Over::Replace).await?;
        Ok(Placed::Now)
    }

    /// The `bytes` bytes of the file `path` that the store sends. Metadata that is not sealed is refused
    /// before a byte of it leaves, when it has to be.
    async fn body(
        &self,
        path: &str,
        kind: Kind,
        mut from: FromStore,
        bytes: u64,
    ) -> Result<BodyStream, DavError> {
        let mut first = BytesMut::new();
        let sealed = match kind {
            // the bytes of a version are what the server holds, and nobody but its owner reads them
            Kind::Object => false,
            Kind::Sidecar | Kind::Snapshot | Kind::SnapshotInfo | Kind::Cursor | Kind::Journal => {
                self.sealed
            }
        };
        let mut ended = false;
        if sealed {
            while first.len() < seal::MAGIC.len() && !ended {
                match talk::take_piece(&mut from).await {
                    Ok(Some(piece)) => first.extend_from_slice(&piece),
                    Ok(None) => ended = true,
                    Err(why) => return Err(DavError::Http(format!("PUT {path}: {why}"))),
                }
            }
            if !first.starts_with(seal::MAGIC) {
                return Err(DavError::Sealed(format!(
                    "{path} did not come sealed, and node.toml's [offsite] has a key: it does not leave this server"
                )));
            }
        }
        let hand = first.freeze();
        let left = bytes.checked_sub(hand.len() as u64);
        let Some(left) = left else {
            return Err(another_length(path));
        };
        let comes = Comes {
            path: path.to_string(),
            from,
            hand,
            left,
            ended,
        };
        Ok(Box::pin(stream::try_unfold(
            comes,
            |mut comes| async move { Ok(comes.next().await?.map(|piece| (piece, comes))) },
        )))
    }

    /// Obeys the one order of a connection. An order that is cut off or does not read is not answered:
    /// the connection ends.
    ///
    /// # Errors
    /// The store is gone, its order does not read, or the file broke off on its way from the target.
    pub async fn serve(&self, connection: Box<dyn Stream>) -> io::Result<()> {
        let (mut from, mut to) = tokio::io::split(connection);
        let order: Order = tokio::time::timeout(ORDER_WITHIN, talk::take(&mut from, ORDER_MAX))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the order did not end"))??;
        match self.obey(order, from).await {
            Ok(Reply::Only(answer)) => talk::put(&mut to, &answer).await,
            Ok(Reply::File(bytes)) => {
                talk::put(&mut to, &Answer::File).await?;
                talk::put_bytes(&mut to, &bytes).await?;
                talk::put_end(&mut to).await
            }
            Ok(Reply::Stream(mut body)) => {
                talk::put(&mut to, &Answer::File).await?;
                while let Some(piece) = body.next().await {
                    let piece = piece.map_err(|why| io::Error::other(why.to_string()))?;
                    talk::put_bytes(&mut to, &piece).await?;
                }
                talk::put_end(&mut to).await
            }
            Err(why) => talk::put(&mut to, &Answer::Failed(why)).await,
        }
    }

    /// Obeys every order whose connection `next` brings, until there is none any more.
    ///
    /// # Errors
    /// What `next` says.
    pub async fn run<N>(self: Arc<Self>, next: impl FnMut() -> N) -> io::Result<()>
    where
        N: Future<Output = io::Result<Option<Box<dyn Stream>>>>,
    {
        let serves = talk::each(AT_ONCE, next, |connection| {
            let program = self.clone();
            async move {
                if let Err(why) = program.serve(connection).await {
                    log::warn!(target: "azlin::offsite", "an order of the store was not done: {why}");
                }
            }
        });
        tokio::select! {
            ended = serves => ended,
            never = self.says_what_left() => match never {},
        }
    }
}

/// `azinit copy`, from `init::locks::begin` on: does the orders of the store until init ends it.
///
/// # Errors
/// The line to the store is broken.
pub async fn main(started: Started<CopySettings>) -> anyhow::Result<i32> {
    // `init` is the line to it, open for as long as this runs
    let Started {
        settings,
        locks,
        mut handed,
        init: _init,
    } = started;
    crate::util::logging::init("[copy] ", log::LevelFilter::Info, true);
    log::info!(target: "azlin::locks", "{locks}");
    let dns = NodeResolver::for_node(&settings.dns, &settings.dns_fallback, None, None);
    let program = Arc::new(settings.program(&dns));
    let wires = Wires::of(&mut handed.lines, LineName::Copies)?;
    program.run(|| wires.next()).await?;
    Ok(0)
}

fn no_name(path: &str) -> DavError {
    DavError::Unusable(format!("has no file of this server with the name {path:?}"))
}

fn another_length(path: &str) -> DavError {
    DavError::Http(format!(
        "PUT {path}: the store said another length than the file has"
    ))
}

/// The file of the copy that `path` names.
fn named(path: &str) -> Result<File, DavError> {
    layout::file(path).ok_or_else(|| no_name(path))
}

/// As [`named`], for a file at its place.
fn whole(path: &str) -> Result<Kind, DavError> {
    match named(path)? {
        File {
            kind,
            state: State::Whole,
        } => Ok(kind),
        File {
            state: State::Part, ..
        } => Err(no_name(path)),
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod tests;
