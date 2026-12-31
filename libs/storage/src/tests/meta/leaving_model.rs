//! A drive of several devices, played in thousands of random orders, while its rounds delete what is past its
//! ninety days ([`crate::meta::leaving`]).
//!
//! Each device is a thread that runs the shipped code: the encrypted drive with its packs, the index over the
//! metadata repository, the provider with its rounds, links, versions put back. Its bucket is a sea all of them
//! share, and every request to it waits until the test lets it through: one at a time, in an order made from a
//! seed. Between two requests anything may happen: another device changes the drive, hours or months pass, the
//! computer slept or did not, its clock is set wrong, the answer of a request is lost, the request lands later,
//! the program ends, the storage puts the whole drive back from an old copy.
//!
//! Beside them stands a witness that uses none of the code it judges: it reads the drive after every change of
//! the manifest and writes down which objects each state names, by the sea's own clock. Every delete of a data
//! object is held against that ([`Witness::may_go`]):
//!
//! - no state of the last ninety days and no link names the object;
//! - it stood on the list a week before;
//! - nobody had asked to keep everything;
//! - no older program changed the drive in the last ninety days.
//!
//! And after every change of the drive each object it names is there. At the end time passes in peace, and
//! what nothing needs has to be gone: a model in which nothing is ever deleted proves nothing.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::JoinHandle,
};

use crate::{
    crypto::{DriveKey, KeyId, ObjectId},
    encrypted::{EncryptedDrive, IndexProvider, NameIndex},
    meta::{
        gone_objects, keys,
        leaving::{Found, Leaving, LIST, UNNAMED},
        merge::keep_both,
        pointer, tree, Change, DriveBucket, IndexProfile, Maintenance, MemoryBucket, MetaError,
        MetaIndex, MetaIndexProvider, MetaRepo, Mode, ReclaimMode, ReclaimOptions, ReclaimReport,
        RepoOptions, RestoreSource, RETENTION,
    },
    packing::PackOptions,
    restore::RestoreNotice,
    sharing,
    testing::TempDir,
    ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo, Precondition,
};

const DAY: u64 = 86_400;
const T0: u64 = 1_800_000_000;
const DRIVE: &str = "d_model";
const PATHS: [&str; 7] = [
    "a.txt",
    "b.txt",
    "docs/c.txt",
    "docs/d.txt",
    "e.bin",
    "f.bin",
    "docs/deep/g.txt",
];

/// Numbers from a seed (splitmix64).
#[derive(Clone)]
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[usize::try_from(self.below(from.len() as u64)).unwrap()]
    }
}

// ==== The sea ====

/// What becomes of the next request of a device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fate {
    #[default]
    Fine,
    /// It never arrives.
    Lost,
    /// It is done, and the answer is lost.
    Unanswered,
    /// The answer says "no connection", and the request arrives later.
    Late,
    /// The program ends before it.
    EndBefore,
    /// It is done, and the program ends.
    EndAfter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    /// Waits for work.
    Idle,
    /// Its thread ended by a panic that is none of the play's.
    Broken,
    /// Waits to be let through to the sea.
    AtTheSea,
    Running,
}

type Work = Box<dyn FnOnce(&mut Device) + Send>;

struct Hand {
    is: Is,
    go: bool,
    fate: Fate,
    work: Option<Work>,
    /// How far its clock is off (seconds).
    clock: i64,
    /// The sea's time when it last ran.
    ran_at: u64,
    /// Its computer slept since: the clock that counts on did not.
    slept: bool,
    /// The request it stands at the sea with is broken: it went out before the drive was put back, and azlin-cloud-kit
    /// does not send a delete again after a sleep.
    broken: bool,
    /// Its next delete arrives a second time, or arrives only then.
    haunted: bool,
    /// It runs a round: what it deletes, it deletes for everybody.
    in_a_round: bool,
    /// How many of its threads are at the sea, and what the last one asked for.
    threads: usize,
    asked: String,
}

enum Late {
    Put(String, Vec<u8>, Option<Precondition>),
    Delete(String),
}

/// When a delete was sent, and whether by a round.
#[derive(Clone, Copy, Debug)]
struct Sent {
    at: u64,
    by_a_round: bool,
}

#[derive(Debug)]
enum Event {
    Manifest(u64),
    List(u64),
    /// The key, when it was deleted, and how the delete was sent.
    Deleted(String, u64, Sent),
}

struct State {
    bucket: MemoryBucket,
    /// When each object was written, by the sea's clock.
    written: BTreeMap<String, u64>,
    now: u64,
    hands: Vec<Hand>,
    events: Vec<Event>,
    /// Requests on their way, and when they were signed.
    late: Vec<(Sent, Late)>,
    /// Deletes that arrive once more at any later time, however long after they were sent.
    ghosts: Vec<(String, Sent)>,
    /// The storage is putting the drive back: it answers nothing else.
    frozen: bool,
    quit: bool,
}

impl State {
    fn put(
        &mut self,
        key: &str,
        bytes: &[u8],
        condition: Option<&Precondition>,
    ) -> Result<Option<String>, DriveError> {
        let etag = match condition {
            Some(condition) => self.bucket.put_if(key, bytes, condition)?,
            None => {
                Drive::put(&self.bucket, key, bytes)?;
                Drive::head(&self.bucket, key)?.etag
            }
        };
        self.written.insert(key.to_string(), self.now);
        if key == keys::MANIFEST {
            self.events.push(Event::Manifest(self.now));
        }
        if key == keys::LEAVING {
            self.events.push(Event::List(self.now));
        }
        Ok(etag)
    }

    fn sent_by(&self, hand: usize) -> Sent {
        Sent {
            at: self.now,
            by_a_round: self.hands[hand].in_a_round,
        }
    }

    fn delete(&mut self, key: &str, sent: Sent) -> Result<(), DriveError> {
        let there = self.written.remove(key).is_some();
        Drive::delete(&self.bucket, key)?;
        if there && ObjectId::from_bucket_key(key).is_some() {
            self.events
                .push(Event::Deleted(key.to_string(), self.now, sent));
        }
        Ok(())
    }

    /// What arrives late arrives now. A storage refuses a request that was signed more than a quarter of an
    /// hour ago.
    fn land(&mut self) {
        for (signed, late) in std::mem::take(&mut self.late) {
            if signed.at + 900 < self.now {
                continue;
            }
            let _ = match late {
                Late::Put(key, bytes, condition) => {
                    self.put(&key, &bytes, condition.as_ref()).map(|_| ())
                }
                Late::Delete(key) => self.delete(&key, signed),
            };
        }
    }
}

struct Sea {
    state: Mutex<State>,
    changed: Condvar,
}

/// A program that ended in the middle of a request.
struct Ended;

fn lost() -> DriveError {
    DriveError::Transport(String::from("no connection"))
}

impl Sea {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, guard: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(guard)
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the hand `h`, and says so when it never comes back.
    fn wait_for<'a>(&self, h: usize, guard: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        assert_ne!(
            guard.hands[h].is,
            Is::Broken,
            "device {h} broke, its message is above"
        );
        let (guard, late) = self
            .changed
            .wait_timeout(guard, std::time::Duration::from_secs(300))
            .unwrap_or_else(PoisonError::into_inner);
        assert!(
            !late.timed_out(),
            "device {h} stands still: {:?}, {} threads at the sea, last asked for {:?}",
            guard.hands[h].is,
            guard.hands[h].threads,
            guard.hands[h].asked
        );
        guard
    }

    /// Lets the hand `h` run until it stands at the sea again or has nothing to do.
    fn run(&self, h: usize, fate: Fate) {
        let mut state = self.lock();
        assert_eq!(state.hands[h].is, Is::AtTheSea);
        state.hands[h].fate = fate;
        state.hands[h].go = true;
        self.changed.notify_all();
        while state.hands[h].go || state.hands[h].is == Is::Running {
            state = self.wait_for(h, state);
        }
    }

    fn start(&self, h: usize, work: Work) {
        let mut state = self.lock();
        assert_eq!(state.hands[h].is, Is::Idle);
        state.hands[h].work = Some(work);
        self.changed.notify_all();
        while state.hands[h].work.is_some() || state.hands[h].is == Is::Running {
            state = self.wait_for(h, state);
        }
    }

    /// The clocks of the thread of hand `h` as they are now.
    fn set_clocks(state: &mut State, h: usize) {
        let now = state.now;
        let hand = &mut state.hands[h];
        let system = i64::try_from(crate::time::system_unix()).unwrap();
        crate::time::step_clock(i64::try_from(now).unwrap() + hand.clock - system);
        if !hand.slept {
            crate::time::advance_monotonic(now - hand.ran_at);
        }
        hand.slept = false;
        hand.ran_at = now;
    }
}

/// A device's way to the sea.
struct Port {
    sea: Arc<Sea>,
    hand: usize,
}

impl Port {
    fn step<T>(
        &self,
        what: &str,
        late: Option<Late>,
        request: impl FnOnce(&mut State) -> Result<T, DriveError>,
    ) -> Result<T, DriveError> {
        if std::thread::panicking() {
            return Err(lost());
        }
        let mut state = self.sea.lock();
        state.hands[self.hand].is = Is::AtTheSea;
        state.hands[self.hand].threads += 1;
        state.hands[self.hand].asked = what.to_string();
        self.sea.changed.notify_all();
        while !state.hands[self.hand].go {
            state = self.sea.wait(state);
        }
        state.hands[self.hand].go = false;
        state.hands[self.hand].is = Is::Running;
        state.hands[self.hand].threads -= 1;
        Sea::set_clocks(&mut state, self.hand);
        let fate = std::mem::take(&mut state.hands[self.hand].fate);
        if state.frozen || std::mem::take(&mut state.hands[self.hand].broken) {
            return Err(lost());
        }
        let answer = match fate {
            Fate::Fine => return request(&mut state),
            Fate::Lost => Err(lost()),
            Fate::Unanswered => request(&mut state).and(Err(lost())),
            Fate::Late => {
                match late {
                    Some(late) => {
                        let sent = state.sent_by(self.hand);
                        state.late.push((sent, late));
                    }
                    None => return request(&mut state),
                }
                Err(lost())
            }
            Fate::EndBefore => {
                drop(state);
                resume_unwind(Box::new(Ended))
            }
            Fate::EndAfter => {
                let _ = request(&mut state);
                drop(state);
                resume_unwind(Box::new(Ended))
            }
        };
        answer
    }
}

impl Drive for Port {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.step(&format!("list {}", &request.prefix), None, |state| {
            let mut page = Drive::list(&state.bucket, request)?;
            for object in &mut page.objects {
                object.modified = state.written.get(&object.key).copied();
            }
            Ok(page)
        })
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.step(&format!("get {}", key), None, |state| {
            Drive::get(&state.bucket, key)
        })
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.step(&format!("get_range {}", key), None, |state| {
            Drive::get_range(&state.bucket, key, range)
        })
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        let late = Late::Put(key.to_string(), bytes.to_vec(), None);
        self.step(&format!("put {}", key), Some(late), |state| {
            state.put(key, bytes, None).map(|_| ())
        })
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        let hand = self.hand;
        self.step(
            &format!("delete {}", key),
            Some(Late::Delete(key.to_string())),
            move |state| {
                let sent = state.sent_by(hand);
                if std::mem::take(&mut state.hands[hand].haunted) {
                    state.ghosts.push((key.to_string(), sent));
                    // Half of them arrive now as well; the others are held, and nobody answers.
                    if sent.at % 2 == 0 {
                        return Err(lost());
                    }
                }
                state.delete(key, sent)
            },
        )
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.step(&format!("head {}", key), None, |state| {
            let mut info = Drive::head(&state.bucket, key)?;
            info.modified = state.written.get(key).copied();
            Ok(info)
        })
    }
    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        condition: &Precondition,
    ) -> Result<Option<String>, DriveError> {
        let late = Late::Put(key.to_string(), bytes.to_vec(), Some(condition.clone()));
        self.step(&format!("put_if {}", key), Some(late), |state| {
            state.put(key, bytes, Some(condition))
        })
    }
    fn conditional_writes(&self) -> bool {
        true
    }
}

// ==== A device ====

type Index = MetaIndex<DriveBucket<Arc<dyn Drive>>, DriveKey>;

struct Open {
    index: Arc<Index>,
    drive: EncryptedDrive<Arc<dyn Drive>>,
}

/// What devices tell the witness.
#[derive(Default)]
struct Told {
    links: Vec<Link>,
    /// Requests to keep everything (true) and to go on (false), at the sea's time.
    keeps: Vec<(u64, bool)>,
    reports: Vec<ReclaimReport>,
    /// What the last rounds that did not come about said.
    failures: Vec<String>,
}

struct Link {
    id: KeyId,
    key: crate::crypto::ShareKey,
    objects: Vec<ObjectId>,
    revoked: bool,
}

struct Device {
    name: String,
    hand: usize,
    port: Arc<dyn Drive>,
    key: DriveKey,
    dir: TempDir,
    notice: Arc<Mutex<Option<RestoreNotice>>>,
    /// A program from before the list.
    old: bool,
    provider: MetaIndexProvider,
    open: Option<Open>,
    told: Arc<Mutex<Told>>,
    sea: Arc<Sea>,
}

impl Device {
    fn provider(
        name: &str,
        dir: &TempDir,
        notice: &Arc<Mutex<Option<RestoreNotice>>>,
        old: bool,
    ) -> MetaIndexProvider {
        let notice = Arc::clone(notice);
        MetaIndexProvider::new(IndexProfile {
            device_name: name.to_string(),
            cache_root: Some(dir.path().join("index")),
            lazy: false,
            packing: true,
            new_files: crate::content::NewFiles::Objects,
            restore: RestoreSource::new(move || {
                notice
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            }),
            reclaim: if old {
                ReclaimOptions::shadow()
            } else {
                ReclaimOptions::delete()
            },
        })
    }

    /// The program started again: what it had in memory is gone, its files are there.
    fn start_again(&mut self) {
        self.in_a_round(false);
        self.open = None;
        self.provider = Device::provider(&self.name, &self.dir, &self.notice, self.old);
    }

    fn open(&mut self) -> Result<&Open, DriveError> {
        if self.open.is_none() {
            let notice = Arc::clone(&self.notice);
            let cache = self.provider.drive_cache_dir(DRIVE).unwrap();
            let mut repo = MetaRepo::open_with(
                DriveBucket::new(Arc::clone(&self.port)),
                self.key.clone(),
                &self.name,
                &self.name,
                &RepoOptions {
                    cache_dir: Some(cache.clone()),
                    lazy: false,
                    restore: RestoreSource::new(move || {
                        notice
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .clone()
                    }),
                },
            )
            .map_err(|e| DriveError::Protocol(e.to_string()))?;
            repo.older_program = self.old;
            let index = Arc::new(MetaIndex::new(repo).with_history_budget(None));
            let names: Arc<dyn NameIndex> = Arc::clone(&index) as Arc<dyn NameIndex>;
            let drive = EncryptedDrive::new(Arc::clone(&self.port), self.key.clone(), names)
                .with_packing(
                    PackOptions {
                        // The files of the model are all small; these are the "large" ones.
                        threshold: 60,
                        linger: std::time::Duration::ZERO,
                        ..PackOptions::default()
                    }
                    .with_journal(cache.join("packs")),
                )
                .with_reclaim(if self.old {
                    ReclaimMode::Shadow
                } else {
                    ReclaimMode::Delete
                });
            self.open = Some(Open { index, drive });
        }
        Ok(self.open.as_ref().unwrap())
    }

    /// Puts a version of `path` back, as azlin-cloud-kit's `restore_file_version` does. `reach`: how many days
    /// back the version may have been replaced (a dialog that was left open offers more than ninety).
    fn put_back(&mut self, path: &str, choice: u64, reach: u64) -> Result<bool, MetaError> {
        let open = self.open().map_err(MetaError::Drive)?;
        open.index.with_repo(|repo| {
            repo.pull()?;
            repo.fetch_all()?;
            let now = repo.store().now();
            let mut versions = Vec::new();
            let mut last = None;
            let mut replaced = now;
            for (id, commit) in repo.history()? {
                let blob = repo.file_at(&id, path)?;
                if blob != last {
                    if let Some(blob) = blob {
                        versions.push((blob, replaced));
                    }
                    last = blob;
                }
                replaced = u64::try_from(commit.committer.time).unwrap_or(0);
            }
            versions.retain(|(_, replaced)| replaced + reach * DAY >= now);
            if versions.is_empty() {
                return Ok(false);
            }
            let at = usize::try_from(choice % versions.len() as u64).unwrap();
            let blob = versions[at].0;
            if !gone_objects(repo, &[blob])?.is_empty() {
                return Ok(false);
            }
            let change = Change::Put {
                path: path.to_string(),
                id: blob,
            };
            repo.commit(&[change], "Restore", &mut keep_both)?;
            Ok(true)
        })
    }

    fn share(&mut self, path: &str) {
        let old = self.old;
        let port = Arc::clone(&self.port);
        let told = Arc::clone(&self.told);
        let Ok(open) = self.open() else { return };
        let Ok(made) = sharing::share(&open.drive, &[path], None, None, None) else {
            return;
        };
        if old
            && port
                .delete(&crate::crypto::share::note_key(&made.id))
                .is_err()
        {
            // The model's older program writes no note; this one's stays, and is as good.
        }
        told.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .links
            .push(Link {
                id: made.id,
                key: made.key,
                objects: made.manifest.entries.iter().map(|e| e.object).collect(),
                revoked: false,
            });
    }

    fn revoke(&mut self, choice: u64) {
        let told = Arc::clone(&self.told);
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        let live: Vec<usize> = (0..told.links.len())
            .filter(|i| !told.links[*i].revoked)
            .collect();
        if live.is_empty() {
            return;
        }
        // Taken back from the moment somebody says so: the delete itself may come later.
        let link = &mut told.links[live[usize::try_from(choice).unwrap() % live.len()]];
        link.revoked = true;
        let id = link.id;
        drop(told);
        let _ = sharing::revoke_share(self.port.as_ref(), &id);
    }

    fn in_a_round(&self, yes: bool) {
        self.sea.lock().hands[self.hand].in_a_round = yes;
    }

    fn round(&mut self) {
        let port = Arc::clone(&self.port);
        let rules = Maintenance {
            compact_at_packs: 6,
            checkpoint_at_entries: 9,
            ..Maintenance::default()
        };
        self.in_a_round(true);
        let done = self.provider.upkeep(DRIVE, port, &self.key, &rules);
        self.in_a_round(false);
        let failed = match done {
            Ok(Some(done)) => match done.reclaim {
                Some(Ok(report)) => {
                    self.told
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .reports
                        .push(report);
                    None
                }
                Some(Err(why)) => Some(why),
                None => None,
            },
            Ok(None) => Some(String::from("another device holds the lease")),
            Err(e) => Some(e.to_string()),
        };
        let now = crate::time::now_unix();
        let packs = self
            .open()
            .and_then(|open| open.drive.maintain_packs(now))
            .err()
            .map(|e| format!("the packs: {e}"));
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.failures.extend(failed.into_iter().chain(packs));
    }

    fn keep(&mut self, keep: bool) {
        let asked = self
            .provider
            .keep_leaving(DRIVE, Arc::clone(&self.port), &self.key, keep);
        let now = self.sea.lock().now;
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        // An answer that got lost counts for "go on", and not for "keep".
        if asked.is_ok() || !keep {
            told.keeps.push((now, keep));
        }
    }
}

// ==== The witness ====

struct Witness {
    key: DriveKey,
    bucket: MemoryBucket,
    repo: Option<MetaRepo<MemoryBucket, DriveKey>>,
    head: Option<crate::meta::ObjectId>,
    /// The objects of each state of the drive, and when the next one took its place.
    states: Vec<(BTreeSet<ObjectId>, Option<u64>)>,
    /// When a commit without the mark became the drive's.
    older_commits: Vec<u64>,
    /// When each object came on the list, and what is on it now.
    listed: HashMap<ObjectId, u64>,
    going: HashSet<ObjectId>,
    /// What was going when somebody asked to keep everything.
    going_at_keep: HashSet<ObjectId>,
    /// Every object a state ever named.
    named: BTreeSet<ObjectId>,
    deleted: usize,
}

impl Witness {
    fn new(key: DriveKey, bucket: MemoryBucket) -> Witness {
        Witness {
            key,
            bucket,
            repo: None,
            head: None,
            states: Vec::new(),
            older_commits: Vec::new(),
            listed: HashMap::new(),
            going: HashSet::new(),
            going_at_keep: HashSet::new(),
            named: BTreeSet::new(),
            deleted: 0,
        }
    }

    /// The drive changed at `at`: what does it name now, and is all of it there?
    fn drive_changed(&mut self, at: u64) {
        let repo = self.repo.get_or_insert_with(|| {
            MetaRepo::open(self.bucket.clone(), self.key.clone(), "witness", "Witness")
                .expect("the witness reads the drive")
        });
        repo.pull().expect("the witness reads every manifest");
        if repo.head() == self.head {
            return;
        }
        // The commits that are new, newest first.
        let mut next = repo.head();
        while let Some(id) = next.filter(|id| Some(*id) != self.head) {
            let commit = repo.objects().commit(&id).unwrap();
            if !commit.message.ends_with(crate::meta::repo::MARKED)
                && commit.committer.email != "maker"
            {
                self.older_commits.push(at);
            }
            next = commit.parents.first().copied();
        }
        self.head = repo.head();
        let root = repo.root().unwrap().unwrap();
        let mut objects = BTreeSet::new();
        for (path, (mode, id)) in tree::walk(repo.objects(), &root).unwrap() {
            if mode != Mode::File {
                continue;
            }
            let entry = pointer::decode(repo.objects().blob(&id).unwrap()).unwrap();
            let object = entry.bucket_object().unwrap();
            assert!(
                Drive::head(&self.bucket, &object.bucket_key()).is_ok(),
                "the drive names {path}, and its object {} is gone",
                object.to_hex()
            );
            objects.insert(object);
        }
        self.named.extend(objects.iter().copied());
        if let Some(last) = self.states.last_mut() {
            last.1.get_or_insert(at);
        }
        self.states.push((objects, None));
    }

    fn list_changed(&mut self, at: u64) {
        let Ok(Found::Here(list, _)) = Leaving::find(&self.bucket, &self.key) else {
            panic!("the list does not read");
        };
        let ids = |items: &[crate::meta::leaving::Item]| -> HashSet<ObjectId> {
            items
                .iter()
                .map(|item| ObjectId::from_hex(&item.object).unwrap())
                .collect()
        };
        self.going = ids(&list.going);
        let mut all = ids(&list.listed);
        all.extend(ids(&list.unnamed));
        all.extend(self.going.iter().copied());
        self.listed.retain(|id, _| all.contains(id));
        for id in all {
            self.listed.entry(id).or_insert(at);
        }
    }

    /// Whether a state since `now` minus ninety days names `id`.
    fn needed(&self, id: &ObjectId, now: u64) -> bool {
        let from = now.saturating_sub(RETENTION.versions.as_secs());
        self.states
            .iter()
            .any(|(objects, until)| until.is_none_or(|until| until >= from) && objects.contains(id))
    }

    /// When the drive named `id`, for a failure's message.
    fn story(&self, id: &ObjectId) -> String {
        let day = |at: u64| format!("{:.2}", (at - T0) as f64 / DAY as f64);
        let mut spans: Vec<String> = Vec::new();
        let mut since = T0;
        for (objects, until) in &self.states {
            if objects.contains(id) {
                spans.push(format!(
                    "from day {} to {}",
                    day(since),
                    until.map_or_else(|| String::from("now"), day)
                ));
            }
            since = until.unwrap_or(since);
        }
        let mut in_commits = Vec::new();
        if let Some(repo) = &self.repo {
            let mut stack: Vec<_> = repo.head().into_iter().collect();
            let mut met = HashSet::new();
            while let Some(commit_id) = stack.pop() {
                if !met.insert(commit_id) {
                    continue;
                }
                let commit = repo.objects().commit(&commit_id).unwrap();
                let names = tree::walk(repo.objects(), &commit.tree)
                    .unwrap()
                    .values()
                    .any(|(mode, blob)| {
                        *mode == Mode::File
                            && pointer::decode(repo.objects().blob(blob).unwrap())
                                .unwrap()
                                .bucket_object()
                                == Some(*id)
                    });
                if names {
                    in_commits.push(format!(
                        "{} of {} parents",
                        &commit_id.to_hex()[..8],
                        commit.parents.len()
                    ));
                }
                stack.extend(commit.parents);
            }
        }
        format!(
            "{}: {spans:?}, in {in_commits:?}, listed since {:?}",
            id.to_hex(),
            self.listed.get(id).copied().map(day)
        )
    }

    /// Whether the object at `key` was allowed to be deleted at `at`.
    fn may_go(&mut self, key: &str, at: u64, sent: Sent, told: &Told) {
        let id = ObjectId::from_bucket_key(key).unwrap();
        let hex = id.to_hex();
        if !sent.by_a_round {
            // An upload whose change was refused is taken back by the device that made it, and nothing else is ever
            // deleted outside a round.
            assert!(!self.named.contains(&id), "{hex} went outside a round");
            return;
        }
        let sent = sent.at;
        self.deleted += 1;
        assert!(!self.needed(&id, at), "{hex} is of the last ninety days");
        for link in told.links.iter().filter(|link| !link.revoked) {
            assert!(!link.objects.contains(&id), "a link opens {hex}");
        }
        let since = self.listed.get(&id).copied();
        let wait = if self.named.contains(&id) {
            LIST
        } else {
            UNNAMED
        };
        assert!(
            since.is_some_and(|since| since + wait <= at + 1_200),
            "{hex} was on the list since {since:?}, and it is {at}"
        );
        if let Some((asked, true)) = told.keeps.last() {
            assert!(
                self.going_at_keep.contains(&id) || asked + 90 * DAY <= at + 1_200,
                "{hex} went, and somebody had asked to keep it"
            );
        }
        // A commit of an older program that came while the run was at it: the run looks again after every
        // minute and every batch.
        let last_older = self.older_commits.last().copied();
        assert!(
            last_older.is_none_or(|older| older + 90 * DAY <= sent + 1_200 || older + 120 >= sent),
            "{hex} went, and an older program changed the drive at {last_older:?}, now {at}"
        );
    }
}

// ==== One play ====

struct Play {
    dice: Dice,
    sea: Arc<Sea>,
    threads: Vec<JoinHandle<()>>,
    told: Arc<Mutex<Told>>,
    notices: Vec<Arc<Mutex<Option<RestoreNotice>>>>,
    old: Vec<bool>,
    witness: Witness,
    epoch: u64,
    copy: Option<Copy>,
    serial: u64,
    keeps_seen: usize,
    log: Vec<String>,
}

/// A copy of the whole bucket, as a storage keeps one elsewhere.
struct Copy {
    objects: Vec<(String, Vec<u8>)>,
    written: BTreeMap<String, u64>,
    states: usize,
    older_commits: usize,
}

impl Play {
    fn new(seed: u64, devices: usize, olds: usize) -> Play {
        let bucket = MemoryBucket::new();
        let key = DriveKey::generate().unwrap();
        let sea = Arc::new(Sea {
            state: Mutex::new(State {
                bucket: bucket.clone(),
                written: BTreeMap::new(),
                now: T0,
                hands: (0..devices)
                    .map(|_| Hand {
                        is: Is::Running,
                        go: false,
                        fate: Fate::Fine,
                        work: None,
                        clock: 0,
                        ran_at: T0,
                        slept: false,
                        broken: false,
                        haunted: false,
                        in_a_round: false,
                        threads: 0,
                        asked: String::new(),
                    })
                    .collect(),
                events: Vec::new(),
                late: Vec::new(),
                ghosts: Vec::new(),
                frozen: false,
                quit: false,
            }),
            changed: Condvar::new(),
        });
        // The drive is there: made by nobody in particular.
        drop(
            MetaRepo::create(bucket.clone(), key.clone(), "maker", "Maker")
                .unwrap()
                .with_clock(|| T0),
        );
        {
            let mut state = sea.lock();
            let keys: Vec<String> = bucket.objects().into_iter().map(|(key, _)| key).collect();
            for key in keys {
                state.written.insert(key, T0);
            }
        }
        let told = Arc::new(Mutex::new(Told::default()));
        let mut threads = Vec::new();
        let mut notices = Vec::new();
        let mut old = Vec::new();
        for h in 0..devices {
            let is_old = h >= devices - olds;
            let notice = Arc::new(Mutex::new(None));
            let dir = TempDir::new("leaving-model");
            let name = format!("device-{h}");
            let mut device = Device {
                provider: Device::provider(&name, &dir, &notice, is_old),
                name,
                hand: h,
                port: Arc::new(Port {
                    sea: Arc::clone(&sea),
                    hand: h,
                }),
                key: key.clone(),
                dir,
                notice: Arc::clone(&notice),
                old: is_old,
                open: None,
                told: Arc::clone(&told),
                sea: Arc::clone(&sea),
            };
            let sea_of = Arc::clone(&sea);
            threads.push(std::thread::spawn(move || loop {
                let work = {
                    let mut state = sea_of.lock();
                    state.hands[h].is = Is::Idle;
                    sea_of.changed.notify_all();
                    loop {
                        if state.quit {
                            return;
                        }
                        if let Some(work) = state.hands[h].work.take() {
                            state.hands[h].is = Is::Running;
                            Sea::set_clocks(&mut state, h);
                            break work;
                        }
                        state = sea_of.wait(state);
                    }
                };
                if let Err(ended) = catch_unwind(AssertUnwindSafe(|| work(&mut device))) {
                    if !ended.is::<Ended>() {
                        let mut state = sea_of.lock();
                        state.hands[h].is = Is::Broken;
                        sea_of.changed.notify_all();
                        drop(state);
                        resume_unwind(ended);
                    }
                    device.start_again();
                }
            }));
            notices.push(notice);
            old.push(is_old);
        }
        let mut state = sea.lock();
        while state.hands.iter().any(|hand| hand.is == Is::Running) {
            state = sea.wait(state);
        }
        drop(state);
        Play {
            dice: Dice(seed),
            sea,
            threads,
            told,
            notices,
            old,
            witness: Witness::new(key, bucket),
            epoch: 0,
            copy: None,
            serial: 0,
            keeps_seen: 0,
            log: Vec::new(),
        }
    }

    fn is(&self, h: usize) -> Is {
        let is = self.sea.lock().hands[h].is;
        assert_ne!(is, Is::Broken, "device {h} broke, its message is above");
        is
    }

    /// Holds what happened against the witness.
    fn judge(&mut self) {
        let events = std::mem::take(&mut self.sea.lock().events);
        let told = Arc::clone(&self.told);
        let told = told.lock().unwrap_or_else(PoisonError::into_inner);
        for event in events {
            match event {
                Event::Manifest(at) => self.witness.drive_changed(at),
                Event::List(at) => self.witness.list_changed(at),
                Event::Deleted(key, at, sent) => self.witness.may_go(&key, at, sent, &told),
            }
        }
        if told.keeps.len() > self.keeps_seen {
            self.keeps_seen = told.keeps.len();
            self.witness.going_at_keep = self.witness.going.clone();
        }
    }

    fn step(&mut self, h: usize, fate: Fate) {
        self.sea.run(h, fate);
        self.judge();
    }

    fn start(&mut self, h: usize, what: String, work: Work) {
        if self.log.len() < 4_000 {
            let now = self.sea.lock().now;
            self.log.push(format!(
                "day {:.2} device {h}: {what}",
                (now - T0) as f64 / 86_400.0
            ));
        }
        self.sea.start(h, work);
        self.judge();
    }

    /// Runs hand `h` until it has nothing to do.
    fn finish(&mut self, h: usize) {
        while self.is(h) == Is::AtTheSea {
            self.step(h, Fate::Fine);
        }
    }

    fn pass(&mut self, secs: u64) {
        let slept: Vec<bool> = (0..self.old.len()).map(|_| self.dice.one_in(2)).collect();
        let mut state = self.sea.lock();
        state.now += secs;
        for (hand, slept) in state.hands.iter_mut().zip(slept) {
            // One nap of an interval is a nap of the whole of it: the clock that counts on is behind.
            hand.slept |= slept;
        }
    }

    /// Something for device `h` to do.
    fn work(&mut self, h: usize) {
        let old = self.old[h];
        let path = (*self.dice.pick(&PATHS)).to_string();
        let other = (*self.dice.pick(&PATHS)).to_string();
        let choice = self.dice.next();
        self.serial += 1;
        let serial = self.serial;
        let large = self.dice.one_in(2);
        let what = self.dice.below(100);
        let (said, work): (String, Work) = match what {
            0..=24 => {
                let bytes = if large {
                    format!("file {serial} ").repeat(12).into_bytes()
                } else {
                    format!("file {serial}").into_bytes()
                };
                (
                    format!("writes {path}"),
                    Box::new(move |d| {
                        if let Ok(open) = d.open() {
                            let _ = open.drive.put(&path, &bytes);
                        }
                    }),
                )
            }
            25..=36 => (
                format!("deletes {path}"),
                Box::new(move |d| {
                    if let Ok(open) = d.open() {
                        let _ = open.drive.delete(&path);
                    }
                }),
            ),
            37..=42 => (
                format!("renames {path} to {other}"),
                Box::new(move |d| {
                    if let Ok(open) = d.open() {
                        let _ = open.drive.rename(&path, &other);
                    }
                }),
            ),
            43..=44 => {
                let (from, to) = if choice % 2 == 0 {
                    ("docs/", "papers/")
                } else {
                    ("papers/", "docs/")
                };
                (
                    format!("renames the folder {from} to {to}"),
                    Box::new(move |d| {
                        if let Ok(open) = d.open() {
                            let _ = open.drive.rename(from, to);
                        }
                    }),
                )
            }
            45..=48 => (
                format!("copies {path} to {other}"),
                Box::new(move |d| {
                    if let Ok(open) = d.open() {
                        let _ = open.drive.copy(&path, &other);
                    }
                }),
            ),
            49..=56 => {
                // An older program offers what is inside the ninety days; a dialog of this one may have
                // been open for long.
                let reach = if old { 60 } else { 200 };
                (
                    format!("puts a version of {path} back"),
                    Box::new(move |d| {
                        let _ = d.put_back(&path, choice, reach);
                    }),
                )
            }
            57..=60 => (format!("shares {path}"), Box::new(move |d| d.share(&path))),
            61..=63 => (
                String::from("takes a link back"),
                Box::new(move |d| d.revoke(choice)),
            ),
            64..=65 => {
                let keep = choice % 3 == 0;
                (
                    format!("asks to keep everything: {keep}"),
                    Box::new(move |d| d.keep(keep)),
                )
            }
            _ => (String::from("runs a round"), Box::new(Device::round)),
        };
        self.start(h, said, work);
    }

    /// The storage puts the drive back as its copy has it, and says so. It takes an hour, and nothing else goes
    /// through meanwhile. A device that is `away` sleeps through it, in the middle of whatever it does.
    fn put_the_drive_back(&mut self, away: &[u64]) {
        let Some(copy) = self.copy.take() else {
            return;
        };
        self.sea.lock().frozen = true;
        for (h, away) in away.iter().enumerate() {
            if *away == 0 || self.old[h] {
                self.finish(h);
            }
        }
        self.pass(3_600);
        self.sea.lock().frozen = false;
        {
            let mut state = self.sea.lock();
            for hand in &mut state.hands {
                hand.broken = hand.is == Is::AtTheSea;
            }
            state.late.clear();
            // What was signed before the drive was put back is refused by the storage. This is the one thing the
            // model takes for granted here.
            state.ghosts.clear();
            let there: Vec<String> = state
                .bucket
                .objects()
                .into_iter()
                .map(|(key, _)| key)
                .collect();
            for key in there {
                Drive::delete(&state.bucket, &key).unwrap();
            }
            for (key, bytes) in &copy.objects {
                Drive::put(&state.bucket, key, bytes).unwrap();
            }
            state.written = copy.written;
            state.events.clear();
        }
        self.epoch += 1;
        self.log
            .push(format!("the drive is put back (restore {})", self.epoch));
        // The links of the time after the copy are not in it.
        let bucket = self.witness.bucket.clone();
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .links
            .retain(|link| {
                Drive::head(&bucket, &crate::crypto::share::manifest_key(&link.id)).is_ok()
            });
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keeps
            .clear();
        self.keeps_seen = 0;
        let w = &mut self.witness;
        w.repo = None;
        w.states.truncate(copy.states);
        if let Some(last) = w.states.pop() {
            // It is the drive again, from now on until the next change.
            w.states.push((last.0, None));
        }
        w.head = None;
        // What only the time after the copy named is an upload nobody knows of now.
        w.named = w
            .states
            .iter()
            .flat_map(|(objects, _)| objects.clone())
            .collect();
        w.listed.clear();
        w.going.clear();
        let now = self.sea.lock().now;
        w.states.pop();
        w.drive_changed(now);
        // The changes of the time after the copy are not in the drive any more.
        w.older_commits.truncate(copy.older_commits);
        if Drive::head(&w.bucket, keys::LEAVING).is_ok() {
            w.list_changed(now);
        }
    }

    /// The drive moves to another server, which dates every object anew.
    fn move_the_drive(&mut self) {
        let mut state = self.sea.lock();
        let now = state.now;
        for at in state.written.values_mut() {
            *at = now;
        }
        drop(state);
        self.log
            .push(String::from("the drive moves to another server"));
    }

    /// Some of the deletes that were held arrive, in any order; some of them will arrive again.
    fn ghosts_arrive(&mut self, one_in: u64) {
        let ghosts = std::mem::take(&mut self.sea.lock().ghosts);
        let mut stay = Vec::new();
        for (key, sent) in ghosts {
            if self.dice.one_in(one_in) {
                let _ = self.sea.lock().delete(&key, sent);
                self.judge();
                if self.dice.one_in(2) {
                    continue;
                }
            }
            stay.push((key, sent));
        }
        let mut state = self.sea.lock();
        stay.extend(std::mem::take(&mut state.ghosts));
        state.ghosts = stay;
    }

    fn copy_the_drive(&mut self) {
        let state = self.sea.lock();
        self.copy = Some(Copy {
            objects: state.bucket.objects(),
            written: state.written.clone(),
            states: self.witness.states.len(),
            older_commits: self.witness.older_commits.len(),
        });
    }

    /// `beats` times: time passes, somebody begins something, some requests go through.
    fn storm(&mut self, beats: usize) {
        let n = self.old.len();
        let mut away = vec![0u64; n];
        // A device that comes back is on the network a moment later than its programs are.
        let mut comes_back = vec![false; n];
        for _ in 0..beats {
            for h in 0..n {
                comes_back[h] |= away[h] == 1;
                away[h] = away[h].saturating_sub(1);
            }
            if self.dice.one_in(120) {
                self.move_the_drive();
            }
            self.ghosts_arrive(20);
            let old_at_work = (0..n).any(|h| self.old[h] && self.is(h) == Is::AtTheSea);
            let secs = match self.dice.below(20) {
                0..=6 => self.dice.below(30),
                7..=10 => self.dice.below(3_600),
                11..=16 => 20 * 3_600 + self.dice.below(3 * DAY),
                17..=18 => DAY + self.dice.below(12 * DAY),
                _ => DAY + self.dice.below(120 * DAY),
            };
            // An older program that slept in the middle of putting a version back is the one case nobody can
            // help (see the module `leaving`): it is let finish first.
            if old_at_work && secs > 3_600 {
                for h in 0..n {
                    if self.old[h] {
                        self.finish(h);
                    }
                }
            }
            self.pass(secs);
            if self.dice.one_in(12) {
                let h = usize::try_from(self.dice.below(n as u64)).unwrap();
                let clock = *self.dice.pick(&[
                    0,
                    0,
                    0,
                    0,
                    300,
                    -500,
                    -400 * DAY as i64,
                    -30 * DAY as i64,
                    45 * DAY as i64,
                    900 * DAY as i64,
                ]);
                self.sea.lock().hands[h].clock = clock;
                self.log
                    .push(format!("the clock of device {h} is {clock} s off"));
            }
            if self.dice.one_in(25) {
                let h = usize::try_from(self.dice.below(n as u64)).unwrap();
                away[h] = 5 + self.dice.below(60);
                self.log.push(format!("device {h} is away for a while"));
            }
            if self.copy.is_none() && self.dice.one_in(30) {
                self.copy_the_drive();
            } else if self.dice.one_in(150) {
                self.put_the_drive_back(&away);
            }
            for h in 0..n {
                // A device hears of a restore when it signs in.
                if self.dice.one_in(3) && self.epoch > 0 {
                    *self.notices[h].lock().unwrap() = Some(RestoreNotice {
                        epoch: self.epoch,
                        ..RestoreNotice::default()
                    });
                }
            }
            for h in 0..n {
                if away[h] == 0 && self.is(h) == Is::Idle && self.dice.one_in(2) {
                    self.work(h);
                }
            }
            for _ in 0..self.dice.below(60) {
                let at_the_sea: Vec<usize> = (0..n)
                    .filter(|h| away[*h] == 0 && self.is(*h) == Is::AtTheSea)
                    .collect();
                if at_the_sea.is_empty() {
                    break;
                }
                let h = *self.dice.pick(&at_the_sea);
                let back = std::mem::take(&mut comes_back[h]);
                let fate = match self.dice.below(300) {
                    0 => Fate::Lost,
                    _ if back && self.dice.one_in(2) => Fate::Lost,
                    1 => Fate::Unanswered,
                    2 => Fate::Late,
                    3 => Fate::EndBefore,
                    4 => Fate::EndAfter,
                    _ => Fate::Fine,
                };
                if self.dice.one_in(40) {
                    self.sea.lock().hands[h].haunted = true;
                }
                self.step(h, fate);
                if self.dice.one_in(200) {
                    self.ghosts_arrive(5);
                }
                if self.dice.one_in(6) {
                    self.sea.lock().land();
                    self.judge();
                }
                // Somebody's request is still on its way while hours pass.
                if self.dice.one_in(60) && !old_at_work {
                    let secs = self.dice.below(2 * DAY);
                    self.pass(secs);
                }
            }
        }
    }

    /// Everybody finishes, the clocks are right, the links are taken back: then what nothing needs has to go.
    fn peace(&mut self) {
        let n = self.old.len();
        self.sea.lock().land();
        self.judge();
        for h in 0..n {
            self.finish(h);
            self.sea.lock().hands[h].clock = 0;
            *self.notices[h].lock().unwrap() = Some(RestoreNotice {
                epoch: self.epoch,
                ..RestoreNotice::default()
            });
        }
        self.links_open();
        self.start(0, String::from("goes on"), Box::new(|d| d.keep(false)));
        self.finish(0);
        for link in &mut self.told.lock().unwrap().links {
            link.revoked = true;
        }
        self.start(
            0,
            String::from("takes every link back"),
            // One of its deletes may still be a held one: then it asks again.
            Box::new(|d| while sharing::revoke_all_shares(d.port.as_ref()).is_err() {}),
        );
        self.finish(0);
        let new: Vec<usize> = (0..n).filter(|h| !self.old[*h]).collect();
        for turn in 0..130 {
            self.pass(2 * DAY + 700);
            let h = new[turn % new.len()];
            self.start(h, String::from("runs a round"), Box::new(Device::round));
            self.finish(h);
            self.ghosts_arrive(20);
        }
        // Every delete that was ever held arrives, and once more.
        self.ghosts_arrive(1);
        self.ghosts_arrive(1);
        let now = self.sea.lock().now;
        let left: Vec<ObjectId> = self
            .witness
            .bucket
            .objects()
            .iter()
            .filter_map(|(key, _)| ObjectId::from_bucket_key(key))
            .filter(|id| self.witness.named.contains(id) && !self.witness.needed(id, now))
            .collect();
        let last = self
            .told
            .lock()
            .unwrap()
            .reports
            .last()
            .map(ReclaimReport::line);
        let failures = self.told.lock().unwrap().failures.clone();
        let failures = &failures[failures.len().saturating_sub(4)..];
        let why: Vec<String> = left.iter().map(|id| self.witness.story(id)).collect();
        assert!(
            left.is_empty(),
            "still there, and nothing needs them: {why:#?}; the last round: {last:?}; what failed: {failures:#?}"
        );
        // And what the drive has reads.
        self.start(
            0,
            String::from("reads everything"),
            Box::new(|d| {
                let open = d.open().unwrap();
                for (path, entry) in open.drive.all_entries("").unwrap() {
                    if entry.is_file() {
                        open.drive.get(&path).unwrap();
                    }
                }
            }),
        );
        self.finish(0);
    }

    /// Every link that was not taken back opens.
    fn links_open(&self) {
        let told = self.told.lock().unwrap();
        for link in told.links.iter().filter(|link| !link.revoked) {
            let manifest = sharing::open_share(&self.witness.bucket, &link.key)
                .expect("the link's list is there");
            for entry in &manifest.entries {
                sharing::read_shared_entry(&self.witness.bucket, entry, &link.key)
                    .expect("what a link opens is there");
            }
        }
    }

    fn end(mut self) -> usize {
        self.sea.lock().quit = true;
        self.sea.changed.notify_all();
        for thread in std::mem::take(&mut self.threads) {
            thread.join().expect("a device failed");
        }
        self.witness.deleted
    }
}

/// Plays the schedule of `seed`; how many objects were deleted.
fn play(seed: u64) -> usize {
    let mut dice = Dice(seed ^ 0x1ea5e);
    let devices = 2 + usize::try_from(dice.below(3)).unwrap();
    // A drive with an older program among its devices in one play of four.
    let olds = usize::from(dice.one_in(4));
    let mut play = Play::new(seed, devices, olds);
    let done = catch_unwind(AssertUnwindSafe(|| {
        play.storm(170);
        play.peace();
    }));
    if let Err(why) = done {
        eprintln!("seed {seed}, {devices} devices, {olds} older:");
        for line in &play.log {
            eprintln!("  {line}");
        }
        resume_unwind(why);
    }
    play.end()
}

/// The random orders. `AZ_LEAVING_PLAYS` sets how many (4 without it), `AZ_LEAVING_FROM` the first seed.
#[test]
fn nothing_that_is_needed_is_deleted_in_any_order_of_things() {
    let number = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(or)
    };
    let plays = number("AZ_LEAVING_PLAYS", 4);
    let from = number("AZ_LEAVING_FROM", 1);
    let mut deleted = 0;
    let mut with_deletes = 0;
    for seed in from..from + plays {
        let went = play(seed);
        deleted += went;
        with_deletes += usize::from(went > 0);
        if (seed + 1 - from) % 100 == 0 {
            println!("{} done", seed + 1 - from);
        }
    }
    println!("{plays} plays, {deleted} objects deleted in {with_deletes} of them");
    assert!(
        with_deletes as u64 * 2 > plays,
        "a play in which nothing is deleted proves nothing: {with_deletes} of {plays}"
    );
}
