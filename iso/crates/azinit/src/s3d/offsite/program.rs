//! The program that has the login of the off-site target.
//!
//! The store seals what it copies and hands it to this program. What this program has: the address and the
//! login of the target, and one way out. What it does not have: the key that opens the copy, a file, and
//! a port that a stranger can reach.
//!
//! What a store can do that somebody took over: read the sealed files of the copy, and add new ones. It
//! takes at most [`DELETES_AN_HOUR`] files out of the copy within an hour, whether it deletes them or
//! puts others in their place. It does not reach what else lies at the target, because the program takes
//! the names of [`layout`] only.

use std::collections::{HashMap, VecDeque};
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

use super::dav::{Dav, DavError, Moved, Over};
use super::layout::{self, File, Kind, State};
use super::orders::{Answer, Order, What, ORDER_MAX};
use super::{http_client, seal, BodyStream, SIDECAR_MAX};
use crate::contract::started::{LineName, Started};
use crate::s3d::node_rows::line::Wires;
use crate::s3d::node_rows::talk::{self, Stream};
use crate::s3d::NodeError;
use crate::util::dns::NodeResolver;

/// How many files leave the copy within an hour at most. A version is two files, so this is about 60,000
/// versions a day. More than that waits: what is deleted here leaves the copy later, and a version that
/// was not meant to go is still there when somebody looks.
pub const DELETES_AN_HOUR: u32 = 5_000;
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
            deletes_an_hour: DELETES_AN_HOUR,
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

/// How many files left the copy within the last hour.
struct Deletes {
    most: u32,
    /// When a minute began, and how many files left in it. The oldest is in front.
    minutes: VecDeque<(Instant, u32)>,
    /// The log says it once until files may leave again.
    said: bool,
}

impl Deletes {
    const MINUTE: Duration = Duration::from_secs(60);
    /// A minute counts until its last file is an hour old.
    const COUNTS_FOR: Duration = Duration::from_secs(61 * 60);

    fn new(most: u32) -> Deletes {
        Deletes {
            most,
            minutes: VecDeque::new(),
            said: false,
        }
    }

    /// One file leaves the copy at `now`.
    ///
    /// # Errors
    /// As many as may have left already.
    fn take(&mut self, now: Instant) -> Result<(), DavError> {
        while self
            .minutes
            .front()
            .is_some_and(|(began, _)| now.saturating_duration_since(*began) >= Self::COUNTS_FOR)
        {
            self.minutes.pop_front();
        }
        let left: u32 = self
            .minutes
            .iter()
            .fold(0, |all, (_, count)| all.saturating_add(*count));
        if left >= self.most {
            let why = format!(
                "{left} files left the copy within the last hour, and more may not: the next ones go later"
            );
            if !std::mem::replace(&mut self.said, true) {
                crate::event!(log::Level::Warn, "offsite_error", "{why}");
            }
            return Err(DavError::Later(why));
        }
        self.said = false;
        match self.minutes.back_mut() {
            Some((began, count)) if now.saturating_duration_since(*began) < Self::MINUTE => {
                *count = count.saturating_add(1);
            }
            Some(_) | None => self.minutes.push_back((now, 1)),
        }
        Ok(())
    }
}

/// The program, with the login of the target.
pub struct Program {
    /// Why there is no client, when node.toml does not give one: every order is answered with it.
    root: Result<Dav, String>,
    groups: Mutex<HashMap<String, Arc<Dav>>>,
    sealed: bool,
    deletes: Mutex<Deletes>,
}

/// What an order is answered with.
enum Reply {
    Only(Answer),
    File(Bytes),
    Stream(BodyStream),
}

type FromStore = ReadHalf<Box<dyn Stream>>;

impl Program {
    #[must_use]
    pub fn new(root: Result<Dav, String>, sealed: bool, deletes_an_hour: u32) -> Program {
        Program {
            root,
            groups: Mutex::new(HashMap::new()),
            sealed,
            deletes: Mutex::new(Deletes::new(deletes_an_hour)),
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

    fn may_leave(&self) -> Result<(), DavError> {
        self.deletes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take(Instant::now())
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
                self.place(&dav, &path, kind).await?;
                Reply::Only(Answer::Done)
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
                        kind: Kind::Object | Kind::Sidecar | Kind::Snapshot | Kind::SnapshotInfo,
                        state: State::Whole,
                    } => self.may_leave()?,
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
    /// that, so it counts as one that is deleted.
    async fn place(&self, dav: &Dav, path: &str, kind: Kind) -> Result<(), DavError> {
        let part = layout::part_of(path);
        let over = match kind {
            // the copier writes it anew in every round
            Kind::Cursor => Over::Replace,
            Kind::Object | Kind::Sidecar | Kind::Snapshot | Kind::SnapshotInfo | Kind::Journal => {
                Over::Keep
            }
        };
        match dav.rename(&part, path, over).await? {
            Moved::Done => Ok(()),
            // its name comes out of its bytes, so these lines are there already
            Moved::NameTaken if kind == Kind::Journal => dav.delete(&part).await,
            Moved::NameTaken => {
                self.may_leave()?;
                dav.rename(&part, path, Over::Replace).await.map(|_| ())
            }
        }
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
        let first = first.freeze();
        let left = bytes.checked_sub(first.len() as u64);
        let Some(left) = left else {
            return Err(another_length(path));
        };
        let rest = stream::try_unfold((from, left, ended), {
            let path = path.to_string();
            move |(mut from, left, ended)| {
                let path = path.clone();
                async move {
                    let broke = |why: String| NodeError::Body(format!("PUT {path}: {why}"));
                    let piece = if ended {
                        None
                    } else {
                        talk::take_piece(&mut from)
                            .await
                            .map_err(|why| broke(why.to_string()))?
                    };
                    match piece {
                        Some(piece) => match left.checked_sub(piece.len() as u64) {
                            Some(left) => Ok(Some((piece, (from, left, false)))),
                            None => Err(broke(another_length(&path).to_string())),
                        },
                        None if left == 0 => Ok(None),
                        None => Err(broke(another_length(&path).to_string())),
                    }
                }
            }
        });
        let first = stream::iter((!first.is_empty()).then_some(Ok(first)));
        Ok(Box::pin(first.chain(rest)))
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
        talk::each(AT_ONCE, next, |connection| {
            let program = self.clone();
            async move {
                if let Err(why) = program.serve(connection).await {
                    log::warn!(target: "azlin::offsite", "an order of the store was not done: {why}");
                }
            }
        })
        .await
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
