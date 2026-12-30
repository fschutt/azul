//! The client process: the client library as an app uses it, and nothing else.
//!
//! It reads its [`Orders`] once at its start, does the steps in their order, and says on its standard output
//! what the storage told it. It knows nothing of the test: not that a node is killed, nor when.
//!
//! A step that got no answer is tried again, as an app does it. A refusal is an answer: the process ends with
//! it. All calls of the library stand in this file.

use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_client::{
    Account, Base, Client, ClientSettings, Found, HeadStep, HelloNeeds, History, Holder,
    Introduction, Limits, Moved, NewHead, NoCredential, NoLink, NodeAt, NodeId, NotDone, Ours,
    Survivor, Unsure, Uploads,
};
use azlin_content::PackId;
use azlin_creds::refresh::RefreshRequest;
use azlin_keys::OsEntropy;
use azlin_known::{Read, Why};
use azlin_proto::placement::names::RootId;
use azlin_proto::placement::open::Anchors;
use azlin_proto::units::{ByteSize, Millis};
use azlin_proto::Secret;
use azlin_regbase::{
    sign_hello_proof, AccountId, Challenge, ClientVersion, DocumentKey, Exporter, HelloFrom,
    SpaceId,
};
use azlin_space_log::{Author, EntryName, EntryRef, Members, Unknown};
use azlin_wire::ids::{ObjectName, RepositoryName};
use azlin_wire::values::CredentialBytes;
use azlin_wire::verbs::Platform;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use rustls::crypto::CryptoProvider;

use super::entries::{
    author_of, body, no_entry, Named, Newest, Noted, Stands, Work, Writers, ENTRY_MOST,
};
use super::orders::{
    Device, Failure, FailureKind, KnownNode, Line, Orders, Pause, Signs, Step, Told, GAVE_UP, GO,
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

/// Runs the orders in the file at `path`; the answer is the exit code.
///
/// # Errors
/// The orders cannot be read, or say something that no client can do.
pub async fn run(path: &Path) -> anyhow::Result<i32> {
    let voice = Voice {
        began: Instant::now(),
    };
    let orders: Orders = serde_json::from_slice(&std::fs::read(path)?)?;
    let device = Process::start(orders, voice).await?;
    let mut code = 0;
    for step in &device.orders.steps {
        if let Err(why) = device.does(step).await {
            voice.say(Told::GaveUp { why });
            code = GAVE_UP;
            break;
        }
    }
    device.client.stop().await;
    Ok(code)
}

/// The cryptography of the connections: aws-lc-rs with the hybrid key exchanges and no other. The list that
/// the library gives by itself has X25519 alone in it too, and the client refuses such a list.
fn provider() -> CryptoProvider {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    CryptoProvider {
        kx_groups: vec![kx_group::X25519MLKEM768, kx_group::SECP256R1MLKEM768],
        ..default_provider()
    }
}

/// A client that has started.
struct Process {
    orders: Orders,
    client: Client,
    person: Arc<Person>,
    space: SpaceId,
    newest: Newest,
    writers: Writers,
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
    async fn start(orders: Orders, voice: Voice) -> anyhow::Result<Process> {
        let space = SpaceId::from_str(&orders.space).map_err(|e| anyhow::anyhow!("{e}"))?;
        let nodes = orders.nodes.iter().map(node_at).collect::<Result<_, _>>()?;
        let folder = orders.folder.join("client");
        let is_new = !crate::ctl::look::present(&folder)?;
        let settings = ClientSettings {
            folder,
            // as from an `azlin://` text: the first map says the name of the cluster
            anchors: Anchors {
                root: RootId::parse(&orders.root)?,
                cluster: None,
            },
            nodes,
            version: ClientVersion::new(0, 1, 0),
            platform: Platform::Server,
            limits: Limits {
                connect: orders.connect_ms.to_duration(),
                attempts: orders.attempts.unwrap_or(Limits::STANDARD.attempts),
                ..Limits::STANDARD
            },
            provider: Arc::new(provider()),
            uploads: Some(Arc::new(Steps {
                voice,
                pauses: pauses(&orders, space)?,
                waited: AtomicBool::new(false),
            })),
        };
        let newest = Newest::open(&orders.folder).map_err(anyhow::Error::msg)?;
        let writers = Writers::read(&orders.writers).map_err(anyhow::Error::msg)?;
        let person = Arc::new(Person::read(&orders.device)?);
        let client = Client::start(settings).await?;
        client.sign_in(Arc::<Person>::clone(&person));
        if is_new {
            // a device joins a space once. A folder that lost its note would be a fault, and stay one
            client.join(space, None).await?;
        }
        Ok(Process {
            orders,
            client,
            person,
            space,
            newest,
            writers,
            voice,
        })
    }

    /// Does one step, and tries it again while that may help and the patience lasts.
    async fn does(&self, step: &Step) -> Result<(), Failure> {
        let began = Instant::now();
        let deadline = began + self.orders.patience_secs.to_duration();
        loop {
            let tried = match step {
                Step::Store {
                    pack, bytes, kept, ..
                } => self.store(*pack, *bytes, kept).await,
                Step::MoveHead { mark } => self.move_head(*mark).await,
                Step::ReadHead => self.read_head().await,
                Step::Read { id, into } => self.read(id, into).await,
            };
            match tried {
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

    async fn store(&self, number: u32, bytes: ByteSize, kept: &Path) -> Try<()> {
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
        match self.client.store(self.space, sealed).await {
            Ok(_) => {
                self.voice.say(Told::Committed { pack: number });
                Try::Done(())
            }
            Err(why) => tried(&why),
        }
    }

    async fn move_head(&self, mark: u32) -> Try<()> {
        let step = match self.client.look(self.space, None, &self.log()).await {
            Ok(step) => step,
            Err(why) => return tried(&self.voice.of_a_read(why)),
        };
        let unsent = match self.newest.stands() {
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
        let head = work.made.head();
        self.voice.say(Told::HeadAsked { head });
        let log = self.log();
        // the entry holds a mark of the test and names no pack, so the head needs its object and no other
        let new = NewHead {
            entry: work.made.0,
            needs: vec![object],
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
        let body = body(self.space, next, mark, self.person.author)?;
        let written = body.sign(&self.person.key, &mut OsEntropy);
        let written = written.map_err(|e| e.to_string())?;
        let name = EntryName::draw(&mut OsEntropy);
        let name = name.map_err(|e| format!("the name of an entry: {e:?}"))?;
        let work = Work {
            mark,
            after: base.entry().cloned().map(Noted),
            made: Named(written.at(name)),
        };
        self.newest.keep(work.made, written.bytes())?;
        self.newest.is_now(Stands::Unsent(work.clone()))?;
        Ok(work)
    }

    /// Stores an entry that this device has made, and gives back its object, which the head has to name. A
    /// second time it is there already, and nothing is sent.
    async fn store_entry(&self, entry: Named) -> Result<azlin_client::Named, Try<()>> {
        let own = |why: String| Try::Never(ours(why));
        let bytes = match self.newest.made(entry) {
            Read::Known(bytes) => bytes,
            other @ (Read::NotThere | Read::NotKnown(_)) => {
                return Err(own(format!("the entry of this device: {other:?}")));
            }
        };
        let sealed = pack::seal_entry(self.space, &entry.0, &bytes).map_err(own)?;
        let name = object_of(&entry.0).map_err(own)?;
        let stored = self.client.store_object(self.space, name, sealed).await;
        stored.map(|there| there.object).map_err(|why| tried(&why))
    }

    /// The storage has confirmed that a head named this entry of ours. `now` is the head that stands there.
    fn head_moved(&self, entry: Named, now: &Base) -> Try<()> {
        let Some(now) = now.entry() else {
            return Try::Never(ours("the head was moved, and there is none".to_string()));
        };
        if let Err(why) = self.newest.is_now(Stands::At(Noted(now.clone()))) {
            return Try::Never(ours(why));
        }
        let head = entry.head();
        self.voice.say(Told::HeadMoved { head });
        Try::Done(())
    }

    async fn read_head(&self) -> Try<()> {
        let step = match self.client.look(self.space, None, &self.log()).await {
            Ok(step) => step,
            Err(why) => return tried(&self.voice.of_a_read(why)),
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
        self.voice.say(Told::HeadIs {
            head: entry.map(|entry| Named(entry).head()),
        });
        Try::Done(())
    }

    fn log(&self) -> Log<'_> {
        Log {
            client: &self.client,
            space: self.space,
            newest: &self.newest,
            writers: &self.writers,
            voice: self.voice,
        }
    }

    async fn read(&self, id: &str, into: &Path) -> Try<()> {
        let Ok(pack) = PackId::from_str(id) else {
            return Try::Never(ours(format!("{id} is no id of a pack")));
        };
        match self.client.pack(self.space, pack).await {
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

/// The log of the space, as the client library asks for it.
struct Log<'a> {
    client: &'a Client,
    space: SpaceId,
    newest: &'a Newest,
    writers: &'a Writers,
    voice: Voice,
}

impl History for Log<'_> {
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
        self.writers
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
        // the storage names an entry that it does not have, or gives other bytes for it; and the lists of the
        // test name no entry, so no node can be behind one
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
            let status = refusal.status().name().to_string();
            Try::Never(failure(FailureKind::TurnedAway(status)))
        }
        NotDone::NoNode(NoLink::TurnedAway(status)) if why.is_final() => {
            Try::Never(failure(FailureKind::TurnedAway(status.name().to_string())))
        }
        NotDone::Refused(refusal) => {
            let status = refusal.status().name().to_string();
            Try::Never(failure(FailureKind::Refused(status)))
        }
        NotDone::NoRightAnyMore => Try::Never(failure(FailureKind::NoRightAnyMore)),
        NotDone::Later { .. } => Try::Again(failure(FailureKind::NotNow)),
        NotDone::NoNode(_) | NotDone::NoAnswer(_) | NotDone::Unknown(_) | NotDone::NoMapYet => {
            Try::Again(failure(FailureKind::NoAnswer))
        }
        NotDone::Map(_) | NotDone::Stopped | NotDone::Disk(_) => {
            Try::Never(failure(FailureKind::Other))
        }
    }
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
    /// Whether it has waited already. A step that is tried again may be told twice; the test says its word
    /// once.
    waited: AtomicBool,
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
                if *pause == Pause::BeforeCommit && !self.waited.swap(true, Ordering::SeqCst) {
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

/// The credential and the key of the device, as they stand in the orders.
struct Person {
    credential: Secret<Vec<u8>>,
    account: AccountId,
    author: Author,
    key: DocumentKey,
    signs: Signs,
}

impl Person {
    fn read(device: &Device) -> anyhow::Result<Person> {
        let key = Secret::new(BASE64.decode(device.seed.expose())?);
        let id = |e| anyhow::anyhow!("an id of the orders: {e}");
        Ok(Person {
            credential: Secret::new(BASE64.decode(device.credential.expose())?),
            account: AccountId::from_str(&device.account).map_err(id)?,
            author: author_of(&device.who).map_err(anyhow::Error::msg)?.0,
            key: DocumentKey::from_secret(key.expose())
                .map_err(|e| anyhow::anyhow!("the key: {e:?}"))?,
            signs: device.signs,
        })
    }
}

impl Account for Person {
    fn hello_needs(&self) -> HelloNeeds {
        HelloNeeds::Nothing
    }

    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        let exporter = match self.signs {
            Signs::ThisConnection => *exporter,
            // no two connections have the same one, so this one belongs to none
            Signs::AnotherConnection => Exporter::from_bytes(exporter.as_bytes().map(|byte| !byte)),
        };
        let from = HelloFrom::Device(self.author.device);
        let proof = sign_hello_proof(&from, &self.account, &exporter, &self.key, &mut OsEntropy);
        Ok(Introduction {
            credential: CredentialBytes::new(self.credential.expose_owned()).ok_or(NoCredential)?,
            holder: Holder::Key(proof.map_err(|_| NoCredential)?),
        })
    }

    /// The credential of the orders lives longer than the run, and there is no token beside it.
    fn renewal(&self, _challenge: &Challenge) -> Result<RefreshRequest, NoCredential> {
        Err(NoCredential)
    }
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
