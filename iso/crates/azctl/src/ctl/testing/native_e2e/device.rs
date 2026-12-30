//! The client process: the client library as an app uses it, and nothing else.
//!
//! It reads its [`Job`] once at its start, does the steps in their order, and says on its standard output
//! what the storage told it. It knows nothing of the test: not that a node is killed, nor when.
//!
//! A step that got no answer is tried again, as an app does it. A refusal is an answer: the process ends with
//! it. All calls of the library stand in this file, in [`computer`](super::computer) and in
//! [`opening`](super::opening).

use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_client::{
    Base, Client, Found, HeadStep, History, Limits, Moved, NewHead, NoLink, NodeAt, NodeId,
    NotDone, Ours, Survivor, Unsure, Uploads,
};
use azlin_cloud_kit::devices::Fault;
use azlin_cloud_kit::space::ListsNow;
use azlin_content::PackId;
use azlin_keys::OsEntropy;
use azlin_known::{Read, Why};
use azlin_proto::units::{ByteSize, Millis};
use azlin_regbase::{AccountId, SpaceId};
use azlin_space_log::{EntryName, EntryRef, Members, Unknown};
use azlin_wire::ids::{ObjectName, RepositoryName};
use azul_storage::DriveError;

use super::computer::{may_go_better, waits, Computer, Settings};
use super::entries::{body, no_entry, Named, Newest, Noted, Stands, Work, ENTRY_MOST};
use super::opening;
use super::orders::{
    Failure, FailureKind, Job, KnownNode, Line, Names, Orders, Pause, Step, Told, GAVE_UP, GO,
};
use super::pack;

/// The pause between two tries of one step. The library waits by itself between its own repeats.
const BETWEEN_TRIES: Duration = Duration::from_millis(500);

/// The voice of the process: one line of JSON for each thing told, on standard output, at once.
#[derive(Clone, Copy)]
struct Voice {
    began: Instant,
}

impl Voice {
    fn say(self, told: Told) {
        let at_ms = Millis::from_duration(self.began.elapsed());
        match serde_json::to_string(&Line { at_ms, told }) {
            Ok(line) => crate::ctx::out_line(&line),
            Err(e) => crate::ctx::err_line(&format!("a line cannot be written: {e}")),
        }
    }
}

impl Voice {
    /// Passes on why a question that only reads has failed, and says it when the answer speaks of
    /// something that may have been done.
    fn of_a_read(self, why: NotDone) -> NotDone {
        if let NotDone::Unknown(_) = &why {
            self.say(Told::ReadUnclear {
                why: why.to_string(),
            });
        }
        why
    }
}

/// Does the job in the file at `path`; the answer is the exit code.
///
/// # Errors
/// The job cannot be read, or says something that no client can do.
pub async fn run(path: &Path) -> anyhow::Result<i32> {
    let voice = Voice {
        began: Instant::now(),
    };
    let job: Job = serde_json::from_slice(&std::fs::read(path)?)?;
    let orders = match job {
        Job::Works(orders) => orders,
        Job::Opens(orders) => {
            return Ok(match opening::open(orders).await {
                Ok(told) => {
                    voice.say(told);
                    0
                }
                Err(why) => {
                    let why = not_signed_in(&why);
                    voice.say(Told::GaveUp { why });
                    GAVE_UP
                }
            });
        }
    };
    let mut process = Process::start(orders, voice)?;
    let mut code = 0;
    for step in process.orders.steps.clone() {
        if let Err(why) = process.does(&step).await {
            voice.say(Told::GaveUp { why });
            code = GAVE_UP;
            break;
        }
    }
    process.ends(code).await?;
    Ok(code)
}

/// A device with its orders.
struct Process {
    orders: Orders,
    settings: Settings,
    space: SpaceId,
    newest: Newest,
    /// None: it is not signed in yet. The first step does that, so a storage that is away for a moment is away for
    /// a step, and the step is tried again.
    computer: Option<Computer>,
    /// The packs that this process has stored, for the head that needs them.
    stored: Vec<azlin_client::Named>,
    waited: Waited,
    voice: Voice,
}

/// How one try of a step ended.
enum Try<T> {
    Done(T),
    /// Another try may help.
    Again(Failure),
    /// No other try will help.
    Never(Failure),
}

impl Process {
    fn start(orders: Orders, voice: Voice) -> anyhow::Result<Process> {
        let space = SpaceId::from_str(&orders.space).map_err(|e| anyhow::anyhow!("{e}"))?;
        let nodes = orders.nodes.iter().map(node_at).collect::<Result<_, _>>()?;
        let waited = Waited::default();
        let settings = Settings {
            nodes: Some(nodes),
            limits: Limits {
                connect: orders.connect_ms.to_duration(),
                attempts: orders.attempts.unwrap_or(Limits::STANDARD.attempts),
                ..Limits::STANDARD
            },
            uploads: Some(Arc::new(Steps {
                voice,
                pauses: pauses(&orders, space)?,
                waited: waited.clone(),
            })),
        };
        Ok(Process {
            settings,
            space,
            newest: Newest::open(&orders.folder).map_err(anyhow::Error::msg)?,
            computer: None,
            stored: Vec::new(),
            waited,
            voice,
            orders,
        })
    }

    /// Says goodbye to the nodes. A process that did all its steps gives the credential back that it ended with.
    async fn ends(self, code: i32) -> anyhow::Result<()> {
        let Some(computer) = self.computer else {
            return Ok(());
        };
        computer.device().client().stop().await;
        if code == 0 {
            let given = computer.gives_back(&self.orders.folder, &self.orders.computer);
            given.map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }

    /// Signs in, when this process has not done it yet.
    async fn signs_in(&mut self) -> Try<()> {
        if self.computer.is_some() {
            return Try::Done(());
        }
        let Orders {
            folder,
            computer,
            comes,
            ..
        } = &self.orders;
        let (folder, first, comes) = (folder.clone(), computer.clone(), *comes);
        let (settings, space) = (self.settings.clone(), self.space);
        let open = move || Computer::open(&folder, &first, settings, space, comes);
        let computer = match waits(open).await {
            Ok(computer) => computer,
            Err(why) if may_go_better(&why) => return Try::Again(not_signed_in(&why)),
            Err(why) => return Try::Never(not_signed_in(&why)),
        };
        if self.newest.stands().is_none() {
            // A device joins a space once, and again when it has done nothing in it yet. The library goes on with
            // what it remembers of a space that it knows.
            let joined = computer.device().client().join(self.space, None).await;
            if let Err(why) = joined {
                computer.device().client().stop().await;
                return tried(&why);
            }
        }
        self.computer = Some(computer);
        Try::Done(())
    }

    /// Does one step, and tries it again while that may help and the patience lasts.
    async fn does(&mut self, step: &Step) -> Result<(), Failure> {
        let began = Instant::now();
        let deadline = began + self.orders.patience_secs.to_duration();
        loop {
            match self.one_try(step).await {
                Try::Done(()) => {
                    match step {
                        Step::ReadHead | Step::Read { .. } => self.voice.say(Told::Took {
                            after_ms: Millis::from_duration(began.elapsed()),
                        }),
                        Step::Store { .. } | Step::MoveHead { .. } => {}
                    }
                    return Ok(());
                }
                Try::Never(why) => return Err(why),
                Try::Again(why) if Instant::now() >= deadline => return self.gives_up(step, why),
                Try::Again(why) => self.voice.say(Told::TriesAgain { why }),
            }
            tokio::time::sleep(BETWEEN_TRIES).await;
        }
    }

    async fn one_try(&mut self, step: &Step) -> Try<()> {
        match self.signs_in().await {
            Try::Done(()) => {}
            not_yet => return not_yet,
        }
        let Some(computer) = &self.computer else {
            return Try::Never(ours("nobody is signed in".to_string()));
        };
        match step {
            Step::Store {
                pack,
                bytes,
                kept,
                pause,
            } => {
                let stored = self.store(computer, *pack, *bytes, kept, *pause).await;
                match stored {
                    Try::Done(object) => {
                        self.stored.push(object);
                        Try::Done(())
                    }
                    Try::Again(why) => Try::Again(why),
                    Try::Never(why) => Try::Never(why),
                }
            }
            Step::Read { id, into } => self.read(computer, id, into).await,
            Step::MoveHead { mark, names } => match computer.lists().await {
                Ok(lists) => {
                    let device = self.with(computer, lists);
                    device.move_head(*mark, *names).await
                }
                Err(why) => no_lists(&why),
            },
            Step::ReadHead => match computer.lists().await {
                Ok(lists) => self.with(computer, lists).read_head().await,
                Err(why) => no_lists(&why),
            },
        }
    }

    fn with<'a>(&'a self, computer: &'a Computer, lists: ListsNow) -> AtTheHead<'a> {
        AtTheHead {
            process: self,
            computer,
            client: computer.device().client(),
            lists,
        }
    }

    /// The patience with a step is over. For a step that only reads this is said, and the next one has its
    /// turn: while the newest pack cannot be read, an older one has to come. A write ends the process.
    fn gives_up(&self, step: &Step, why: Failure) -> Result<(), Failure> {
        let said = match (step, &why.kind) {
            (Step::ReadHead, FailureKind::HeadUnread { number }) => {
                Told::HeadUnread { number: *number }
            }
            (Step::ReadHead, _) => Told::HeadNotNow { why },
            (Step::Read { id, .. }, _) => Told::NotNow {
                id: id.clone(),
                why,
            },
            (Step::Store { .. } | Step::MoveHead { .. }, _) => return Err(why),
        };
        self.voice.say(said);
        Ok(())
    }

    /// The answer is the object that a head names.
    async fn store(
        &self,
        computer: &Computer,
        number: u32,
        bytes: ByteSize,
        kept: &Path,
        pause: Pause,
    ) -> Try<azlin_client::Named> {
        let sealed = match pack::seal(self.space, number, bytes) {
            Ok(sealed) => sealed,
            Err(why) => return Try::Never(ours(why)),
        };
        // the copy is there before the first byte is sent, so the test can always compare
        if let Err(e) = std::fs::write(kept, sealed.bytes()) {
            return Try::Never(ours(format!("{}: {e}", kept.display())));
        }
        self.voice.say(Told::Sealed {
            pack: number,
            id: sealed.id().to_string(),
            bytes: u64::from(sealed.len().get()),
        });
        if pause == Pause::BeforeTheFirstByte && self.waited.for_the_first_time() {
            // on another thread, since the connections go on meanwhile
            if let Err(e) = tokio::task::spawn_blocking(wait_for_the_word).await {
                return Try::Never(ours(format!("a thread broke off: {e}")));
            }
        }
        match computer.device().client().store(self.space, sealed).await {
            Ok(there) => {
                self.voice.say(Told::Committed { pack: number });
                if let Err(why) = &there.stored {
                    self.voice.say(Told::FewSigned {
                        pack: number,
                        why: why.to_string(),
                    });
                }
                Try::Done(there.object)
            }
            Err(why) => tried(&why),
        }
    }

    async fn read(&self, computer: &Computer, id: &str, into: &Path) -> Try<()> {
        let Ok(pack) = PackId::from_str(id) else {
            return Try::Never(ours(format!("{id} is no id of a pack")));
        };
        match computer.device().client().pack(self.space, pack).await {
            Ok(Found::Here(bytes)) => match std::fs::write(into, bytes) {
                Ok(()) => {
                    self.voice.say(Told::Read { id: id.to_string() });
                    Try::Done(())
                }
                Err(e) => Try::Never(ours(format!("{}: {e}", into.display()))),
            },
            Ok(Found::NotThere) => {
                self.voice.say(Told::NotThere { id: id.to_string() });
                Try::Done(())
            }
            Err(why) => tried(&self.voice.of_a_read(why)),
        }
    }
}

/// A device that has read the signed lists of the space for one look at its head.
struct AtTheHead<'a> {
    process: &'a Process,
    computer: &'a Computer,
    client: &'a Client,
    lists: ListsNow,
}

impl AtTheHead<'_> {
    async fn move_head(&self, mark: u32, names: Names) -> Try<()> {
        let Process {
            space,
            newest,
            voice,
            ..
        } = self.process;
        let step = match self.client.look(*space, None, &self.log()).await {
            Ok(step) => step,
            Err(why) => return tried(&voice.of_a_read(why)),
        };
        let unsent = match newest.stands() {
            Some(Stands::Unsent(work)) if work.mark == mark => Some(work),
            Some(Stands::Unsent(_) | Stands::At(_)) | None => None,
        };
        // what the next head is made against
        let base = match (step, &unsent) {
            // the answer to an earlier try was lost, and the head was moved
            (HeadStep::Same(base), Some(work)) => {
                return self.head_moved(work.made, &base);
            }
            (HeadStep::Forward { theirs }, Some(work)) => {
                return self.head_moved(work.made, theirs.base());
            }
            (HeadStep::NoneYet(base) | HeadStep::Same(base), _) => base,
            (
                HeadStep::Forward { theirs }
                | HeadStep::Ahead { theirs, .. }
                | HeadStep::Merge { theirs, .. },
                _,
            ) => theirs.base().clone(),
            (HeadStep::NotKnown(why), _) => return unsure(&why),
            // the storage of the test is never set back, and nobody loses a right
            (
                other @ (HeadStep::Restored { .. }
                | HeadStep::OnAnotherHistory { .. }
                | HeadStep::OursFell { .. }
                | HeadStep::NotShown { .. }
                | HeadStep::Refused(_)),
                _,
            ) => return Try::Never(ours(format!("the head: {other:?}"))),
        };
        let work = match unsent {
            // the entry of the first try, since another signature would make another entry
            Some(work) if work.comes_after(&base) => work,
            Some(_) | None => match self.make(mark, &base) {
                Ok(work) => work,
                Err(why) => return Try::Never(ours(why)),
            },
        };
        let object = match self.store_entry(work.made).await {
            Ok(object) => object,
            Err(not_stored) => return not_stored,
        };
        let mut needs = vec![object];
        needs.extend(self.process.stored.iter().cloned());
        match names {
            Names::WhatWasStored => {}
            Names::AndOneThatNobodyStored { pack } => match never_sent(*space, pack) {
                Ok(object) => needs.push(object),
                Err(why) => return Try::Never(ours(why)),
            },
        }
        let head = work.made.head();
        voice.say(Told::HeadAsked { head });
        let log = self.log();
        let new = NewHead {
            entry: work.made.0,
            needs,
            freed: Vec::new(),
        };
        let moved = self.client.move_head(&base, &new, None, &log);
        match moved.await {
            Ok(Moved::Yes(now)) => self.head_moved(work.made, &now),
            Ok(Moved::Under(theirs)) => self.head_moved(work.made, theirs.base()),
            Ok(Moved::No(HeadStep::NotKnown(why)) | Moved::NotKnown(HeadStep::NotKnown(why))) => {
                unsure(&why)
            }
            Ok(Moved::No(step)) => Try::Again(ours(format!("another head stands there: {step:?}"))),
            // the work stays written down as not sent, and the look of the next try says what became of it
            Ok(Moved::NotKnown(step)) => Try::Again(ours(format!(
                "nobody knows whether the head was moved: {step:?}"
            ))),
            // the first packs of a session stay where they are, so a missing one is lost or was never there
            Ok(Moved::Lacks(objects)) => Try::Never(Failure {
                kind: FailureKind::Lacks,
                text: format!("{:?}", objects.to_check()),
            }),
            // nobody removes a member here, and the entry was made for this base
            Ok(not @ (Moved::OldKey { .. } | Moved::NotSent(_))) => {
                Try::Never(ours(format!("the head was not moved: {not:?}")))
            }
            Err(why) => tried(&why),
        }
    }

    /// Makes the entry that comes after `base` and writes it down, before anybody else hears of it.
    fn make(&self, mark: u32, base: &Base) -> Result<Work, String> {
        let next = base.next().ok_or("the log is full")?;
        let ListsNow {
            author, position, ..
        } = self.lists;
        let body = body(self.process.space, next, mark, author, position)?;
        let written = body.sign(self.computer.key(), &mut OsEntropy);
        let written = written.map_err(|e| e.to_string())?;
        let name = EntryName::draw(&mut OsEntropy);
        let name = name.map_err(|e| format!("the name of an entry: {e:?}"))?;
        let work = Work {
            mark,
            after: base.entry().cloned().map(Noted),
            made: Named(written.at(name)),
        };
        let newest = &self.process.newest;
        newest.keep(work.made, written.bytes())?;
        newest.is_now(Stands::Unsent(work.clone()))?;
        Ok(work)
    }

    /// Stores an entry that this device has made, and gives back its object, which the head has to name. A
    /// second time it is there already, and nothing is sent.
    async fn store_entry(&self, entry: Named) -> Result<azlin_client::Named, Try<()>> {
        let own = |why: String| Try::Never(ours(why));
        let bytes = match self.process.newest.made(entry) {
            Read::Known(bytes) => bytes,
            other @ (Read::NotThere | Read::NotKnown(_)) => {
                return Err(own(format!("the entry of this device: {other:?}")));
            }
        };
        let space = self.process.space;
        let sealed = pack::seal_entry(space, &entry.0, &bytes).map_err(own)?;
        let name = object_of(&entry.0).map_err(own)?;
        let stored = self.client.store_object(space, name, sealed).await;
        stored.map(|there| there.object).map_err(|why| tried(&why))
    }

    /// The storage has confirmed that a head named this entry of ours. `now` is the head that stands there.
    fn head_moved(&self, entry: Named, now: &Base) -> Try<()> {
        let Some(now) = now.entry() else {
            return Try::Never(ours("the head was moved, and there is none".to_string()));
        };
        let Process { newest, voice, .. } = self.process;
        if let Err(why) = newest.is_now(Stands::At(Noted(now.clone()))) {
            return Try::Never(ours(why));
        }
        let head = entry.head();
        voice.say(Told::HeadMoved { head });
        Try::Done(())
    }

    async fn read_head(&self) -> Try<()> {
        let Process { space, voice, .. } = self.process;
        let step = match self.client.look(*space, None, &self.log()).await {
            Ok(step) => step,
            Err(why) => return tried(&voice.of_a_read(why)),
        };
        let entry = match step {
            HeadStep::NoneYet(_) => None,
            HeadStep::Same(base) => base.entry().map(|entry| *entry.entry()),
            HeadStep::Forward { theirs }
            | HeadStep::Ahead { theirs, .. }
            | HeadStep::Merge { theirs, .. }
            | HeadStep::Restored {
                theirs: Survivor::Head(theirs),
                ..
            } => Some(*theirs.entry().entry()),
            HeadStep::NotKnown(why) => return unsure(&why),
            other @ (HeadStep::Restored { .. }
            | HeadStep::OnAnotherHistory { .. }
            | HeadStep::OursFell { .. }
            | HeadStep::NotShown { .. }
            | HeadStep::Refused(_)) => {
                return Try::Never(ours(format!("the head: {other:?}")));
            }
        };
        voice.say(Told::HeadIs {
            head: entry.map(|entry| Named(entry).head()),
        });
        Try::Done(())
    }

    fn log(&self) -> Log<'_> {
        Log {
            client: self.client,
            account: self.lists.account,
            space: self.process.space,
            newest: &self.process.newest,
            lists: &self.lists,
            voice: self.process.voice,
        }
    }
}

/// The log of the space, as the client library asks for it.
struct Log<'a> {
    client: &'a Client,
    account: AccountId,
    space: SpaceId,
    newest: &'a Newest,
    lists: &'a ListsNow,
    voice: Voice,
}

impl History for Log<'_> {
    fn account(&self) -> AccountId {
        self.account
    }

    async fn ours(&self) -> Read<Ours> {
        self.newest.ours()
    }

    /// An entry of this device comes from its own folder, and every other one from the storage.
    async fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        let made = self.newest.made(Named(*entry));
        if made != Read::NotThere {
            return made;
        }
        let Ok(name) = object_of(entry) else {
            return Read::NotKnown(Why::Unreadable);
        };
        let object = ObjectName::Repository { name };
        let read = self.client.part(self.space, object, 0, ENTRY_MOST).await;
        let part = match read {
            Ok(Found::Here(part)) => part,
            Ok(Found::NotThere) => return Read::NotThere,
            Err(why) => return no_entry(&self.voice.of_a_read(why)),
        };
        if part.whole > ENTRY_MOST {
            return Read::NotKnown(Why::TooLong { most: ENTRY_MOST });
        }
        match pack::open_entry(self.space, entry, &part.bytes) {
            Ok(bytes) => Read::Known(bytes),
            Err(why) => {
                // the client library hears only that it is unreadable, and of an older entry it says nothing at all
                let number = entry.number().get();
                self.voice.say(Told::EntryDamaged { number, why });
                Read::NotKnown(Why::Unreadable)
            }
        }
    }

    fn members(&self) -> &dyn Members {
        self.lists.members.as_ref()
    }
}

/// Where the storage has an entry.
fn object_of(entry: &EntryRef) -> Result<RepositoryName, String> {
    let name = entry.object();
    RepositoryName::parse(&name).map_err(|e| format!("{name}: {e}"))
}

/// What it means for the next try that something about a head cannot be read.
fn unsure<T>(why: &Unsure) -> Try<T> {
    match why {
        // too few of its pieces are there now, or no node answered. It is the newest entry: a device that only
        // reads has taken no head before, and the one that writes has all of its own at hand. When a new
        // device cannot read an older entry, the library says nothing of it
        Unsure::Entry {
            number,
            why: Unknown::NotRead(Why::NoAnswer | Why::Refused),
        } => Try::Again(Failure {
            kind: FailureKind::HeadUnread {
                number: number.get(),
            },
            text: why.to_string(),
        }),
        // a server that has less than the others, or less than its own signature says; the next one may have it all
        Unsure::NothingYet(_)
        | Unsure::Entry {
            why: Unknown::Author { .. },
            ..
        } => Try::Again(Failure {
            kind: FailureKind::NoAnswer,
            text: why.to_string(),
        }),
        // the storage names an entry that it does not have, or gives other bytes for it; and nobody makes a new key
        // in the space of the test, so its lists name no entry behind which a node could be
        Unsure::Entry { .. }
        | Unsure::Behind { .. }
        | Unsure::Ours(_)
        | Unsure::Memory(_)
        | Unsure::NeverJoined => Try::Never(ours(format!("the head: {why}"))),
    }
}

/// A failure of this process, not of the storage.
fn ours(text: String) -> Failure {
    Failure {
        kind: FailureKind::Other,
        text,
    }
}

/// What the library's answer means for the next try.
fn tried<T>(why: &NotDone) -> Try<T> {
    let failure = |kind| Failure {
        kind,
        text: why.to_string(),
    };
    match why {
        NotDone::NoNode(NoLink::OtherNode | NoLink::NoProof(_)) => {
            Try::Never(failure(FailureKind::OtherNode))
        }
        // the node says no with an answer and then ends the connection with the same status
        NotDone::NoNode(NoLink::Refused(refusal)) if why.is_final() => {
            let status = refusal.to_ask_next().status().name().to_string();
            Try::Never(failure(FailureKind::TurnedAway(status)))
        }
        NotDone::NoNode(NoLink::TurnedAway(status)) if why.is_final() => {
            Try::Never(failure(FailureKind::TurnedAway(status.name().to_string())))
        }
        NotDone::Refused(refusal) => {
            let status = refusal.to_ask_next().status().name().to_string();
            Try::Never(failure(FailureKind::Refused(status)))
        }
        NotDone::NoRightAnyMore => Try::Never(failure(FailureKind::NoRightAnyMore)),
        NotDone::Later { .. } => Try::Again(failure(FailureKind::NotNow)),
        NotDone::NoNode(_)
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_) => Try::Again(failure(FailureKind::NoAnswer)),
        NotDone::Map(_) | NotDone::Stopped | NotDone::Disk(_) => {
            Try::Never(failure(FailureKind::Other))
        }
    }
}

/// Why this computer is not signed in, for the test.
fn not_signed_in(why: &Fault) -> Failure {
    match why {
        Fault::NoAnswer(why) => match tried::<()>(why) {
            Try::Again(failure) | Try::Never(failure) => failure,
            Try::Done(()) => ours(why.to_string()),
        },
        other => Failure {
            kind: if may_go_better(other) {
                FailureKind::NoAnswer
            } else {
                FailureKind::Other
            },
            text: format!("not signed in: {other}"),
        },
    }
}

/// What it means for the next try that the signed lists of the space could not be read.
fn no_lists<T>(why: &DriveError) -> Try<T> {
    let failure = |kind| Failure {
        kind,
        text: format!("the lists of the space: {why}"),
    };
    match why {
        // no answer, or a server that is behind
        DriveError::Transport(_) => Try::Again(failure(FailureKind::NoAnswer)),
        DriveError::InvalidKey { .. }
        | DriveError::NotFound { .. }
        | DriveError::InvalidRange { .. }
        | DriveError::Denied { .. }
        | DriveError::Locked { .. }
        | DriveError::KeyRefused { .. }
        | DriveError::Service(_)
        | DriveError::Io(_)
        | DriveError::Protocol(_)
        | DriveError::Unsupported(_)
        | DriveError::InvalidConfig(_)
        | DriveError::Conflict { .. }
        | DriveError::NotArrived { .. }
        | DriveError::Corrupt { .. }
        | DriveError::Cancelled => Try::Never(failure(FailureKind::Other)),
    }
}

/// A pack that is sealed here and sent to nobody, as a head names it.
fn never_sent(space: SpaceId, pack: u32) -> Result<azlin_client::Named, String> {
    let sealed = pack::seal(space, pack, ByteSize::kb(1))?;
    Ok(azlin_client::Named {
        name: ObjectName::Pack { id: sealed.id() },
        hash: sealed.name(),
    })
}

fn node_at(node: &KnownNode) -> anyhow::Result<NodeAt> {
    let id = NodeId::parse(&node.id);
    let id = id.ok_or_else(|| anyhow::anyhow!("{} is no id of a node", node.id))?;
    Ok(NodeAt {
        id,
        address: node.address,
    })
}

/// Says each step of an upload when the library has written it down, and waits where the orders say so.
struct Steps {
    voice: Voice,
    /// The number of each pack that these orders store, and where its upload waits.
    pauses: Vec<(PackId, u32, Pause)>,
    waited: Waited,
}

/// Whether the process has waited already. A step that is tried again may come to its pause twice; the test says its
/// word once.
#[derive(Clone, Default)]
struct Waited(Arc<AtomicBool>);

impl Waited {
    fn for_the_first_time(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }
}

/// The packs of the orders by their ids. The library names a pack by its id only.
fn pauses(orders: &Orders, space: SpaceId) -> anyhow::Result<Vec<(PackId, u32, Pause)>> {
    let mut known = Vec::new();
    for step in &orders.steps {
        if let Step::Store {
            pack, bytes, pause, ..
        } = step
        {
            let sealed = pack::seal(space, *pack, *bytes).map_err(anyhow::Error::msg)?;
            known.push((sealed.id(), *pack, *pause));
        }
    }
    Ok(known)
}

impl Uploads for Steps {
    fn step(&self, _space: SpaceId, id: PackId, step: azlin_client::Step) {
        let Some((_, pack, pause)) = self.pauses.iter().find(|(known, ..)| *known == id) else {
            return;
        };
        let pack = *pack;
        match step {
            azlin_client::Step::Begun => {}
            azlin_client::Step::Sent => {
                self.voice.say(Told::Stored { pack });
                if *pause == Pause::BeforeCommit && self.waited.for_the_first_time() {
                    wait_for_the_word();
                }
            }
            azlin_client::Step::Committed => self.voice.say(Told::Committed { pack }),
        }
    }
}

/// Blocks until the test says [`GO`], or is gone.
fn wait_for_the_word() {
    let mut line = String::new();
    while let Ok(1..) = crate::ctx::read_line(&mut line) {
        if line.trim() == GO {
            return;
        }
        line.clear();
    }
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
