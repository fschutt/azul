//! A device with the program that runs on top of the client: it has a list of files, and it brings
//! that list and the one of the storage together. This is the caller that the head calls are made
//! for, in its shortest form.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
};

use azlin_chain::{self as chain, VerifiedRestore};
use azlin_client::{
    Base, Client, ClientSettings, Found, HeadStep, History, Moved, Named, NewHead, NotDone, Ours,
    Survivor, Uploads,
};
use azlin_content::pack::pack_name;
use azlin_known::{Read, Why};
use azlin_seams::{AccountId, Epoch, SpaceId, UnixTime};
use azlin_space_log::{
    testkit::{at, People, Person},
    Body, EntryName, EntryRef, FilesRoot, KeyChange, Kind, Losses, Members, Position, ReadSoFar,
    Sealed, Written,
};
use azlin_sync_node::{
    BeforeRecord, DeviceAuthor, Order, RecordAuthor, RecordText, SignedRecord, What, WhichLog,
    LOG_RECORD_V2,
};
use azlin_wire::{
    ids::{ObjectName, RepositoryName},
    verbs::Platform,
};
use azul_crypto::hash::sha384_parts;
use azul_testroom::Room;

use super::{
    group::first_entry,
    person::{Random, ACCOUNT},
    seal::Seals,
    storage::Storage,
    LIMITS, SPACE,
};

/// The account from which the guests come.
pub const GUESTS: u8 = 60;

/// The names of the files in a space.
pub type Files = BTreeSet<String>;

/// Who may write in the space, as every device here knows it.
#[derive(Clone, Default)]
pub struct Team(Arc<Mutex<Arc<People>>>);

impl Team {
    /// The person may write from the beginning of the member list on.
    pub fn add(&self, who: &Person) {
        self.change(|people| people.let_in(who, 0));
    }

    /// Something in the member list changes. No device may be in the middle of a look.
    pub fn change(&self, change: impl FnOnce(&mut People)) {
        change(Arc::get_mut(&mut self.0.lock().unwrap()).expect("nobody reads the list now"));
    }

    fn now(&self) -> Arc<People> {
        Arc::clone(&self.0.lock().unwrap())
    }
}

/// What the devices of a space have in common besides the storage: its key, and who is in it.
#[derive(Clone, Default)]
pub struct Shared {
    pub seals: Seals,
    pub team: Team,
}

/// What the program of a device has on its disk, besides the folder of the client.
struct Kept {
    ours: Option<Ours>,
    files: Files,
    /// The files as they were when this device and the storage last had the same.
    taken: Files,
    /// The entries and the lists that it has read or made already.
    objects: BTreeMap<String, Vec<u8>>,
    /// What this device has stored or found there: the name of each object and the hash of its bytes.
    named: BTreeMap<String, Named>,
    /// An entry that cannot be read here now.
    unreadable: Option<EntryRef>,
    /// An entry for which no answer comes.
    hangs: Option<EntryRef>,
    /// The key of the space that this device has.
    key: Epoch,
    /// How far it has read the list of the members.
    position: Position,
}

pub struct Device {
    pub who: Arc<Person>,
    pub space: SpaceId,
    pub client: Client,
    pub folder: Arc<Room>,
    shared: Shared,
    kept: Arc<Mutex<Kept>>,
}

/// The answers to the questions of the client, and nothing that would keep the client alive.
pub struct Log<'a> {
    client: &'a Client,
    space: SpaceId,
    seals: Seals,
    people: Arc<People>,
    kept: Arc<Mutex<Kept>>,
}

pub fn settings(storage: &Storage, folder: &Room) -> ClientSettings {
    ClientSettings {
        folder: folder.path().to_path_buf(),
        anchors: Storage::anchors(),
        nodes: storage.nodes(),
        version: azlin_regbase::ClientVersion::new(1, 0, 0),
        platform: Platform::Linux,
        uploads: None,
        limits: LIMITS,
        provider: Arc::new(azlin_tls::quic::quic_provider()),
    }
}

/// The id of a list of files.
pub fn root_of(files: &Files) -> FilesRoot {
    let sum = sha384_parts(&[b"files of a test", text_of(files).as_bytes()]);
    FilesRoot::from_bytes(*sum.first_chunk().unwrap())
}

fn text_of(files: &Files) -> String {
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    names.join("\n")
}

fn name_of_list(root: &FilesRoot) -> String {
    format!("list/{root}")
}

impl Device {
    /// A device of a member, new in [`SPACE`]. `number` says who it is.
    pub async fn new(storage: &Storage, shared: &Shared, number: u8) -> Device {
        let device = Device::of_a_stranger(storage, shared, number).await;
        shared.team.add(&device.who);
        device
    }

    /// The same, and nobody has let its person into the space.
    pub async fn of_a_stranger(storage: &Storage, shared: &Shared, number: u8) -> Device {
        Device::of(storage, shared, Person::new(number).unwrap()).await
    }

    /// The device of a guest from another account, whose team log it has read up to `log`.
    pub async fn of_a_guest(storage: &Storage, shared: &Shared, number: u8, log: u64) -> Device {
        let who = Person::guest(number, GUESTS, log).unwrap();
        let device = Device::of(storage, shared, who).await;
        shared.team.add(&device.who);
        device
    }

    async fn of(storage: &Storage, shared: &Shared, who: Person) -> Device {
        let who = Arc::new(who);
        let kept = Kept {
            ours: None,
            files: Files::new(),
            taken: Files::new(),
            objects: BTreeMap::new(),
            named: BTreeMap::new(),
            unreadable: None,
            hangs: None,
            key: Epoch::FIRST,
            position: at(0, 0),
        };
        let folder = Arc::new(Room::new("client"));
        let kept = Arc::new(Mutex::new(kept));
        let device = Device::with(storage, shared.clone(), who, folder, kept).await;
        device.client.join(device.space, None).await.unwrap();
        device
    }

    async fn with(
        storage: &Storage,
        shared: Shared,
        who: Arc<Person>,
        folder: Arc<Room>,
        kept: Arc<Mutex<Kept>>,
    ) -> Device {
        let client = Client::start(settings(storage, &folder)).await.unwrap();
        client.sign_in(Arc::new(storage.person().clone()));
        Device {
            who,
            space: SPACE,
            client,
            folder,
            shared,
            kept,
        }
    }

    /// The program ends and starts again on the same device.
    pub async fn restarted(self, storage: &Storage) -> Device {
        self.client.stop().await;
        Device::with(storage, self.shared, self.who, self.folder, self.kept).await
    }

    /// The same, and the folder of the client is lost on the way. The files of the program stay.
    pub async fn restarted_without_folder(self, storage: &Storage) -> Device {
        self.client.stop().await;
        let folder = Arc::new(Room::new("client"));
        Device::with(storage, self.shared, self.who, folder, self.kept).await
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap()
    }

    pub fn log(&self) -> Log<'_> {
        Log {
            client: &self.client,
            space: self.space,
            seals: self.shared.seals.clone(),
            people: self.shared.team.now(),
            kept: Arc::clone(&self.kept),
        }
    }

    pub fn files(&self) -> Vec<String> {
        self.kept().files.iter().cloned().collect()
    }

    pub fn ours(&self) -> Option<Ours> {
        self.kept().ours.clone()
    }

    pub fn set_ours(&self, ours: Option<Ours>) {
        self.kept().ours = ours;
    }

    pub fn cannot_read(&self, entry: Option<EntryRef>) {
        let mut kept = self.kept();
        kept.unreadable = entry;
        kept.objects.clear();
    }

    /// Whoever asks for this entry waits for ever.
    pub fn hangs_at(&self, entry: EntryRef) {
        self.kept().hangs = Some(entry);
    }

    /// A person takes the space off this device and adds it again. The files are gone here.
    pub async fn begins_anew(&self) {
        {
            let mut kept = self.kept();
            kept.files.clear();
            kept.taken.clear();
            kept.ours = None;
        }
        self.client.join(self.space, None).await.unwrap();
    }

    /// A person puts a file into the folder. The storage hears of it with the next [`Device::sync`].
    pub fn add(&self, file: &str) {
        self.change(|files| {
            files.insert(file.to_string());
        });
    }

    /// A person takes a file away. The storage hears of that too.
    pub fn remove(&self, file: &str) {
        self.change(|files| {
            files.remove(file);
        });
    }

    fn change(&self, change: impl FnOnce(&mut Files)) {
        let mut kept = self.kept();
        change(&mut kept.files);
        let after = kept.ours.take().and_then(|ours| match ours {
            Ours::At(entry) => Some(entry),
            Ours::Unsent { after, .. } => after,
        });
        let root = root_of(&kept.files);
        kept.ours = Some(Ours::Unsent { after, root });
    }

    pub async fn look(&self, restore: Option<&VerifiedRestore>) -> HeadStep {
        self.client
            .look(self.space, restore, &self.log())
            .await
            .unwrap()
    }

    /// The head on which this device stands. It has nothing that was not sent.
    pub async fn stands(&self) -> Base {
        match self.look(None).await {
            HeadStep::Same(base) => base,
            other => panic!("{other:?}"),
        }
    }

    /// The list of files with this id.
    async fn list(&self, root: &FilesRoot) -> Files {
        let bytes = match self.log().read(&name_of_list(root)).await {
            Read::Known(bytes) => bytes,
            other => panic!("the list is not there: {other:?}"),
        };
        let text = String::from_utf8(bytes).unwrap();
        text.lines().map(str::to_string).collect()
    }

    /// The entry that this device would make now after `base`. A test may change something in it.
    pub fn body(&self, base: &Base) -> Body {
        let next = base.next().unwrap();
        let kept = self.kept();
        Body {
            space: self.space,
            number: next.number,
            before: next.before,
            root: root_of(&kept.files),
            added: Vec::new(),
            replaced: Vec::new(),
            author: self.who.author(),
            position: kept.position,
            key_epoch: kept.key,
            restore_epoch: next.restore_epoch,
            made_at: UnixTime::from_secs(1_800_000_000),
            kind: Kind::Change {
                // The client does not open the list of the files that an entry touched.
                rows: Sealed::of(b"the rows of this entry"),
                losses: Losses::none(kept.taken.len() as u64),
            },
        }
    }

    /// Stores the list of this device, signs the entry and stores it, and writes both down.
    pub async fn make_entry(&self, base: &Base) -> Result<EntryRef, NotDone> {
        let body = self.body(base);
        self.store_list().await?;
        let entry = self.store_entry(&body).await?;
        self.kept().ours = Some(Ours::Unsent {
            after: base.entry().cloned(),
            root: body.root,
        });
        Ok(entry)
    }

    /// Stores the list of the files that this device has now. An entry names it by its root.
    pub async fn store_list(&self) -> Result<(), NotDone> {
        let files = self.kept().files.clone();
        let name = name_of_list(&root_of(&files));
        self.write(&name, text_of(&files).as_bytes()).await
    }

    /// Signs an entry as this device, whatever stands in it, and stores it.
    pub async fn store_entry(&self, body: &Body) -> Result<EntryRef, NotDone> {
        let written: Written = body.sign(self.who.key(), &mut Random).unwrap();
        let entry = written.at(EntryName::draw(&mut Random).unwrap());
        self.write(&entry.object(), written.bytes()).await?;
        Ok(entry)
    }

    async fn write(&self, name: &str, plain: &[u8]) -> Result<(), NotDone> {
        let object = RepositoryName::parse(name).unwrap();
        let has = ObjectName::Repository {
            name: object.clone(),
        };
        let there = self.client.part(self.space, has.clone(), 0, 1 << 20);
        let named = match there.await? {
            Found::Here(part) => Named {
                name: has,
                hash: pack_name(&part.bytes),
            },
            Found::NotThere => {
                let pack = self.shared.seals.seal(self.space, plain);
                let stored = self.client.store_object(self.space, object, pack).await?;
                stored.object
            }
        };
        self.kept().named.insert(name.to_string(), named);
        Ok(())
    }

    /// A signed order of this device for the objects of its space.
    pub fn orders(&self, order: Order) -> SignedRecord {
        let author = self.who.author();
        let text = RecordText {
            space: self.space,
            log: WhichLog::Orders,
            author: RecordAuthor::Device(DeviceAuthor {
                home: chain::Home::Here,
                member: author.member,
                device: author.device,
                signer: author.signer,
                position: chain::Position {
                    space_chain: first_entry(),
                    team_log: first_entry(),
                },
                key_epoch: self.kept().key,
            }),
            before: BeforeRecord::First,
            what: What::Order(order),
        };
        let bytes = text.to_bytes().unwrap();
        let signatures = self.who.key().sign(&LOG_RECORD_V2, &bytes, &mut Random);
        SignedRecord::new(text, signatures.unwrap().as_bytes().to_vec(), Vec::new()).unwrap()
    }

    /// The head that names this entry. Its files are in no pack here, so it needs only the entry.
    pub fn head_of(&self, entry: &EntryRef) -> NewHead {
        let object = self.kept().named.get(&entry.object()).cloned();
        NewHead {
            entry: *entry,
            needs: vec![object.expect("the entry was stored before")],
            freed: Vec::new(),
        }
    }

    /// The space has got a new key, and this device reads that in the list of the members.
    pub fn reads(&self, change: &KeyChange) {
        let mut kept = self.kept();
        kept.key = change.epoch;
        kept.position = change.at;
    }

    async fn send(&self, base: &Base, restore: Option<&VerifiedRestore>) -> Result<Moved, NotDone> {
        let entry = self.make_entry(base).await?;
        self.client
            .move_head(base, &self.head_of(&entry), restore, &self.log())
            .await
    }

    /// Brings the list of this device and the one of the storage together, and gives the last step.
    /// Whatever only this device has stays in its list.
    pub async fn sync(&self, restore: Option<&VerifiedRestore>) -> Result<HeadStep, NotDone> {
        let mut step = self.client.look(self.space, restore, &self.log()).await?;
        for _ in 0..8 {
            let base = match &step {
                HeadStep::Same(base) => {
                    self.stands_on(base);
                    return Ok(step);
                }
                HeadStep::Forward { theirs } => {
                    let files = self.list(theirs.entry().root()).await;
                    self.kept().files = files;
                    self.stands_on(theirs.base());
                    return Ok(step);
                }
                HeadStep::NoneYet(_) if self.files().is_empty() => return Ok(step),
                HeadStep::NoneYet(base) => base.clone(),
                HeadStep::Ahead { theirs, .. } => theirs.base().clone(),
                HeadStep::Merge { theirs, .. }
                | HeadStep::NotShown { theirs, .. }
                | HeadStep::OnAnotherHistory { theirs, .. } => {
                    self.take_over(theirs.entry().root()).await;
                    theirs.base().clone()
                }
                HeadStep::OursFell { theirs, .. } => {
                    self.take_instead(theirs.entry().root()).await;
                    theirs.base().clone()
                }
                HeadStep::Restored { theirs, .. } => match theirs {
                    Survivor::Head(theirs) => {
                        self.take_over(theirs.entry().root()).await;
                        theirs.base().clone()
                    }
                    Survivor::Nothing(base) => base.clone(),
                },
                HeadStep::Refused(_) | HeadStep::NotKnown(_) => return Ok(step),
            };
            let healed = match &step {
                HeadStep::Restored { epoch, .. } => Some(*epoch),
                _ => None,
            };
            step = match self.send(&base, restore).await? {
                Moved::Yes(base) => {
                    self.stands_on(&base);
                    if let Some(epoch) = healed {
                        self.client.healed(self.space, epoch).await?;
                    }
                    HeadStep::Same(base)
                }
                Moved::Under(theirs) => HeadStep::Forward { theirs },
                Moved::No(step) | Moved::NotKnown(step) => step,
                Moved::OldKey { now } => panic!("key {now} counts, and this device has another"),
                Moved::Lacks(names) => panic!("{names:?} are not there"),
                Moved::NotSent(why) => panic!("{why:?}"),
            };
        }
        panic!("eight times, and it is still not done: {step:?}");
    }

    /// Puts the files of the storage into the list of this device, beside its own.
    async fn take_over(&self, root: &FilesRoot) {
        let theirs = self.list(root).await;
        self.kept().files.extend(theirs);
    }

    /// Puts the files of the storage in the place of those that came with a false entry. What the person
    /// has added and taken away here since then stays so.
    async fn take_instead(&self, root: &FilesRoot) {
        let mut files = self.list(root).await;
        let mut kept = self.kept();
        files.extend(kept.files.difference(&kept.taken).cloned());
        files.retain(|file| kept.files.contains(file) || !kept.taken.contains(file));
        kept.files = files;
    }

    /// The files of this device are those of this head now.
    fn stands_on(&self, base: &Base) {
        let mut kept = self.kept();
        kept.ours = base.entry().cloned().map(Ours::At);
        kept.taken = kept.files.clone();
    }
}

impl Log<'_> {
    async fn read(&self, name: &str) -> Read<Vec<u8>> {
        if let Some(bytes) = self.kept.lock().unwrap().objects.get(name) {
            return Read::Known(bytes.clone());
        }
        let object = ObjectName::Repository {
            name: RepositoryName::parse(name).unwrap(),
        };
        // Longer than any entry or list of a test is, once it is sealed.
        let sealed = match self.client.part(self.space, object, 0, 1 << 20).await {
            Ok(Found::Here(part)) => part.bytes,
            Ok(Found::NotThere) => return Read::NotThere,
            Err(_) => return Read::NotKnown(Why::NoAnswer),
        };
        let Some(plain) = self.seals.open(&sealed) else {
            return Read::NotKnown(Why::Unreadable);
        };
        let mut kept = self.kept.lock().unwrap();
        kept.objects.insert(name.to_string(), plain.clone());
        Read::Known(plain)
    }
}

impl History for Log<'_> {
    fn account(&self) -> AccountId {
        ACCOUNT
    }

    async fn ours(&self) -> Read<Ours> {
        match &self.kept.lock().unwrap().ours {
            Some(ours) => Read::Known(ours.clone()),
            None => Read::NotThere,
        }
    }

    async fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        let hangs = self.kept.lock().unwrap().hangs == Some(*entry);
        if hangs {
            return std::future::pending().await;
        }
        if self.kept.lock().unwrap().unreadable == Some(*entry) {
            return Read::NotKnown(Why::Unreadable);
        }
        self.read(&entry.object()).await
    }

    fn members(&self) -> &dyn Members {
        &*self.people
    }

    fn lists(&self) -> &dyn ReadSoFar {
        &*self.people
    }
}
