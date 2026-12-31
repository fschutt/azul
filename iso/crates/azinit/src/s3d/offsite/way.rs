//! The store's way to the target of the off-site copy: it asks the program that has the login.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::units::{deadline_for, ByteSize, Secs};
use bytes::Bytes;
use futures::StreamExt;

use super::dav::{
    idle_bounded, Capabilities, DavError, Limits, Placed, SLOWEST_RATE, SMALL, TRANSFER_SLACK,
};
use super::layout::{self, State};
use super::orders::{hear, Answer, Order, What};
use super::BodyStream;
use crate::s3d::node_rows::talk::{self, Opens, Stream};
use crate::s3d::NodeError;

/// How much longer the store waits than the program does for the target. So this ends only for a
/// program that hangs, and the store hears the reason in every other case.
const LONGER: Secs = Secs::mins(1);
/// How long the store waits for the look at the target: it makes the directories above it, one by one.
const PROBE_WITHIN: Secs = Secs::mins(10);

/// The way to the target, for the files of one group.
#[derive(Clone)]
pub struct Way {
    opens: Arc<dyn Opens>,
    /// The directory of the group, empty for the root.
    group: String,
    limits: Limits,
}

/// What became of the bytes of an upload.
enum Sent {
    All,
    /// The program takes no more of them. It says why.
    Stopped,
    /// They could not be read here.
    Broke(NodeError),
}

/// The program is gone, or it said something that does not read.
fn gone(error: io::Error) -> DavError {
    DavError::Http(format!(
        "the program that copies to the target did not answer, so it is not known what it did: {error}"
    ))
}

/// The program answered another order.
fn another(answer: &Answer) -> DavError {
    let what = match answer {
        Answer::Done => "that it is done",
        Answer::ThereAlready => "that a version is there already",
        Answer::Target(_) => "what the target is",
        Answer::Names(_) => "names",
        Answer::File => "with a file",
        Answer::NoFile => "that there is no file",
        Answer::Failed(_) => "an error",
    };
    DavError::Http(format!(
        "the program that copies to the target answered {what} to another order"
    ))
}

impl Way {
    pub fn new(opens: Arc<dyn Opens>, limits: Limits) -> Way {
        Way {
            opens,
            group: String::new(),
            limits,
        }
    }

    /// The way for the files below `dir`.
    pub fn at(&self, dir: &str) -> Way {
        Way {
            opens: self.opens.clone(),
            group: format!("{}{dir}", self.group),
            limits: self.limits,
        }
    }

    #[cfg(test)]
    pub fn with_limits(mut self, limits: Limits) -> Way {
        self.limits = limits;
        self
    }

    fn within(&self, limit: Secs) -> Duration {
        self.limits.of(limit) + self.limits.of(LONGER)
    }

    /// Says `what` on a connection of its own.
    async fn say(&self, what: What) -> io::Result<Box<dyn Stream>> {
        let mut stream = self.opens.open()?;
        let group = self.group.clone();
        talk::put(&mut stream, &Order { group, what }).await?;
        Ok(stream)
    }

    /// Says `what` and gives the answer with its connection, on which a file can follow. A failure of
    /// the target is the error.
    async fn ask(&self, what: What, limit: Secs) -> Result<(Answer, Box<dyn Stream>), DavError> {
        let asked = async {
            let mut stream = self.say(what).await?;
            let answer = hear(&mut stream).await?;
            Ok((answer, stream))
        };
        match tokio::time::timeout(self.within(limit), asked).await {
            Ok(Ok((Answer::Failed(why), _))) => Err(why),
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(error)) => Err(gone(error)),
            Err(_) => Err(gone(io::ErrorKind::TimedOut.into())),
        }
    }

    async fn done(&self, what: What) -> Result<(), DavError> {
        match self.ask(what, SMALL).await? {
            (Answer::Done, _) => Ok(()),
            (answer, _) => Err(another(&answer)),
        }
    }

    pub async fn probe(&self) -> Result<Capabilities, DavError> {
        match self.ask(What::Probe, PROBE_WITHIN).await? {
            (Answer::Target(found), _) => Ok(found),
            (answer, _) => Err(another(&answer)),
        }
    }

    /// Stores the `size` bytes of `body` at `path`, the name of a part.
    pub async fn put(&self, path: &str, body: BodyStream, size: ByteSize) -> Result<(), DavError> {
        let limit = self.within(deadline_for(size, SLOWEST_RATE, TRANSFER_SLACK));
        tokio::time::timeout(limit, self.upload(path, body, size))
            .await
            .unwrap_or_else(|_| Err(gone(io::ErrorKind::TimedOut.into())))
    }

    async fn upload(
        &self,
        path: &str,
        mut body: BodyStream,
        size: ByteSize,
    ) -> Result<(), DavError> {
        let what = What::Put {
            path: path.to_string(),
            bytes: size.get(),
        };
        let (mut from, mut to) = tokio::io::split(self.say(what).await.map_err(gone)?);
        let answer = {
            let send = async {
                while let Some(piece) = body.next().await {
                    let piece = match piece {
                        Ok(piece) => piece,
                        Err(why) => return Sent::Broke(why),
                    };
                    if talk::put_bytes(&mut to, &piece).await.is_err() {
                        return Sent::Stopped;
                    }
                }
                match talk::put_end(&mut to).await {
                    Ok(()) => Sent::All,
                    Err(_) => Sent::Stopped,
                }
            };
            let hears = hear(&mut from);
            tokio::pin!(send, hears);
            let broke = |why: NodeError| DavError::Http(format!("PUT {path}: {why}"));
            tokio::select! {
                answer = &mut hears => match answer {
                    // Every byte can be there and the file still be wrong: the hash is compared behind the last one, and the error comes then.
                    Ok(Answer::Done) => match send.await {
                        Sent::All => Ok(Answer::Done),
                        Sent::Stopped => {
                            return Err(DavError::Http(format!(
                                "PUT {path}: the program that copies said it is done before it heard the end"
                            )))
                        }
                        Sent::Broke(why) => return Err(broke(why)),
                    },
                    // the target can refuse a file before it has all of it
                    answer => answer,
                },
                sent = &mut send => match sent {
                    Sent::All | Sent::Stopped => hears.await,
                    Sent::Broke(why) => return Err(broke(why)),
                },
            }
        };
        match answer.map_err(gone)? {
            Answer::Done => Ok(()),
            Answer::Failed(why) => Err(why),
            answer @ (Answer::ThereAlready
            | Answer::Target(_)
            | Answer::Names(_)
            | Answer::File
            | Answer::NoFile) => Err(another(&answer)),
        }
    }

    /// The part of `to` takes its place. `from` is the name of that part.
    pub async fn rename(&self, from: &str, to: &str) -> Result<Placed, DavError> {
        let part = layout::file(from).is_some_and(|file| file.state == State::Part);
        if !part || layout::part_of(to) != from {
            return Err(DavError::Unusable(format!(
                "takes the part of a file for the file, and {from} is not the part of {to}"
            )));
        }
        let path = to.to_string();
        match self.ask(What::Whole { path }, SMALL).await? {
            (Answer::Done, _) => Ok(Placed::Now),
            (Answer::ThereAlready, _) => Ok(Placed::ThereAlready),
            (answer, _) => Err(another(&answer)),
        }
    }

    pub async fn get(
        &self,
        path: &str,
        range: Option<(u64, u64)>,
        max: ByteSize,
    ) -> Result<Option<Bytes>, DavError> {
        let what = What::Get {
            path: path.to_string(),
            range,
            most: max.get(),
        };
        let limit = deadline_for(max, SLOWEST_RATE, SMALL);
        match self.ask(what, limit).await? {
            (Answer::File, mut stream) => {
                let most = usize::try_from(max.get()).unwrap_or(usize::MAX);
                let bytes = talk::take_bytes(&mut stream, most);
                tokio::time::timeout(self.within(SMALL), bytes)
                    .await
                    .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
                    .map(|bytes| Some(Bytes::from(bytes)))
                    .map_err(gone)
            }
            (Answer::NoFile, _) => Ok(None),
            (answer, _) => Err(another(&answer)),
        }
    }

    pub async fn get_stream(
        &self,
        path: &str,
        size: ByteSize,
    ) -> Result<Option<BodyStream>, DavError> {
        let what = What::Read {
            path: path.to_string(),
            bytes: size.get(),
        };
        let limit = deadline_for(size, SLOWEST_RATE, TRANSFER_SLACK);
        match self.ask(what, limit).await? {
            (Answer::File, stream) => {
                let name = path.to_string();
                let pieces: BodyStream =
                    Box::pin(futures::stream::try_unfold(stream, move |mut stream| {
                        let name = name.clone();
                        async move {
                            match talk::take_piece(&mut stream).await {
                                Ok(piece) => Ok(piece.map(|piece| (piece, stream))),
                                Err(why) => Err(NodeError::Body(format!(
                                    "GET {name}: the copy broke off: {why}"
                                ))),
                            }
                        }
                    }));
                Ok(Some(idle_bounded(
                    pieces,
                    self.limits.idle() + self.limits.of(LONGER),
                    format!("GET {path}"),
                )))
            }
            (Answer::NoFile, _) => Ok(None),
            (answer, _) => Err(another(&answer)),
        }
    }

    pub async fn delete(&self, path: &str) -> Result<(), DavError> {
        let path = path.to_string();
        self.done(What::Delete { path }).await
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<String>, DavError> {
        let dir = dir.to_string();
        match self.ask(What::List { dir }, SMALL).await? {
            (Answer::Names(names), _) => Ok(names),
            (answer, _) => Err(another(&answer)),
        }
    }
}
