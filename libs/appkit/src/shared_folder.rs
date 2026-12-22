//! An app's files in a folder other devices write into, on azul `Thread`s: the scans and the merging
//! saves of azlin-pim's `shared_files`, one at a time ([`Lookout`] says when).
//!
//! An app keeps a [`SharedFolder`] beside its [`WriteQueue`]. It calls [`SharedFolder::pump`] and
//! [`SharedFolder::tick`] from a timer, and [`SharedFolder::take`] in the callback that gets the
//! threads' answers, which hands it what changed outside.

use std::path::{Path, PathBuf};

use azul::{
    callbacks::WriteBackCallbackType,
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_pim::{
    lookout::{self, Lookout},
    shared_files::{self, Change, Checked, Kind, Known, MergeFn, Saved, Scan, Stamp},
    write_queue::{Write, WriteQueue},
};
use azul_storage::{watcher::Watcher, LocalDrive};

/// Which files of the folder are the app's, and how two versions of one become one.
#[derive(Clone, Copy)]
pub struct Rules {
    /// The prefixes a scan lists (`events/`).
    pub prefixes: &'static [&'static str],
    /// Which of them the app reads.
    pub reads: fn(&str) -> bool,
    /// Which files a save merges (the others are written as they are).
    pub merged: fn(&str) -> bool,
    pub merge: MergeFn,
    /// What a file is: the app's, a sync tool's copy of one, or none it can read.
    pub kind: fn(&str, &[u8]) -> Kind,
}

/// What a thread did, for the app's callback ([`take_answer`]).
pub struct Answer {
    /// The app's number of the folder.
    pub tag: u64,
    what: What,
}

enum What {
    Saved(Saved),
    Scanned(Result<Scan, String>, Option<Watcher>),
}

/// What an answer means for the app.
#[derive(Default)]
pub struct Taken {
    /// The files that are not as the app last saw or sent them.
    pub changes: Vec<Change>,
    /// It is the answer of a batch of writes (else of a look).
    pub of_batch: bool,
    /// The keys that were written or deleted.
    pub landed: Vec<String>,
    /// The writes that did not land, with why; they wait in the queue for a retry.
    pub failed: Vec<(Write, String)>,
    /// A version of a file was put beside it: both sides changed one field.
    pub copies: bool,
    /// The files a scan could not read, with why.
    pub errors: Vec<(String, String)>,
}

enum Job {
    Save(Vec<Checked>),
    Scan {
        seen: std::collections::HashMap<String, Stamp>,
        watch: Option<PathBuf>,
    },
}

struct Init {
    tag: u64,
    root: PathBuf,
    rules: Rules,
    job: Option<Job>,
    on_done: WriteBackCallbackType,
}

struct Reply(Option<Answer>);

/// The answer a thread sent, once.
#[must_use]
pub fn take_answer(msg: &mut RefAny) -> Option<Answer> {
    msg.downcast_mut::<Reply>()?.0.take()
}

/// A folder of the app's files (see the module).
pub struct SharedFolder {
    tag: u64,
    root: PathBuf,
    /// The folder below the root that is watched.
    watch: PathBuf,
    rules: Rules,
    pub known: Known,
    pub lookout: Lookout,
}

impl SharedFolder {
    /// The files below `root` by `rules`; `watch` is the folder that holds them (`root` or one below it),
    /// `tag` the app's number for the answers.
    #[must_use]
    pub fn new(tag: u64, root: &Path, watch: &str, rules: Rules) -> SharedFolder {
        SharedFolder {
            tag,
            root: root.to_path_buf(),
            watch: if watch.is_empty() { root.to_path_buf() } else { root.join(watch) },
            rules,
            known: Known::new(),
            lookout: Lookout::new(),
        }
    }

    /// Reads the files now, before the window opens. Blocks.
    ///
    /// # Errors
    ///
    /// The folder cannot be listed.
    pub fn read_now(&mut self) -> Result<Vec<Change>, String> {
        let drive = LocalDrive::new(&self.root);
        let scan = shared_files::scan(&drive, self.rules.prefixes, self.rules.reads, &self.known.stamps())?;
        Ok(self.known.take(scan, self.rules.kind))
    }

    /// The file `key` was read as `bytes` some other way (the settings, before the window opens).
    pub fn saw(&mut self, key: &str, bytes: Vec<u8>) {
        self.known.saw(key, bytes);
    }

    /// An import or its undo changed files past the queue; `removed` are the ones it deleted. They are gone at once ([`Known::removed`]), the
    /// others are looked for with the next [`SharedFolder::tick`].
    pub fn changed_here(&mut self, removed: &[String]) -> Vec<Change> {
        self.lookout.want();
        self.known.removed(removed)
    }

    fn spawn(&self, info: &mut CallbackInfo, app: &RefAny, job: Job, on_done: WriteBackCallbackType) {
        info.add_thread(
            ThreadId::unique(),
            Thread::create(
                RefAny::new(Init {
                    tag: self.tag,
                    root: self.root.clone(),
                    rules: self.rules,
                    job: Some(job),
                    on_done,
                }),
                app.clone(),
                folder_thread,
            ),
        );
    }

    /// Starts the queue's next batch when nothing is on its way; returns it.
    pub fn pump(
        &mut self,
        queue: &mut WriteQueue,
        info: &mut CallbackInfo,
        app: &RefAny,
        on_done: WriteBackCallbackType,
    ) -> Option<Vec<Write>> {
        if self.lookout.is_looking() {
            return None;
        }
        let batch = queue.take()?;
        let checked = self.known.checked(batch.clone(), queue, self.rules.merged);
        self.spawn(info, app, Job::Save(checked), on_done);
        Some(batch)
    }

    /// Scans the folder now, or once the batch on its way is done.
    pub fn look(&mut self, queue: &WriteQueue, info: &mut CallbackInfo, app: &RefAny, on_done: WriteBackCallbackType) {
        if !self.lookout.begin(queue.in_flight() > 0) {
            return;
        }
        let job = Job::Scan {
            seen: self.known.stamps(),
            watch: self.lookout.needs_watcher().then(|| self.watch.clone()),
        };
        self.spawn(info, app, job, on_done);
    }

    /// The timer's part: a scan when one is due, the failed writes again.
    pub fn tick(&mut self, queue: &mut WriteQueue, info: &mut CallbackInfo, app: &RefAny, on_done: WriteBackCallbackType) {
        if self.lookout.due(self.known.look_again()) {
            self.look(queue, info, app, on_done);
        }
        if self.lookout.retry_due(!queue.failures().is_empty()) {
            queue.retry();
        }
    }

    /// Takes in a thread's answer. A file the app cannot read is left alone: a save still sees it.
    pub fn take(&mut self, queue: &mut WriteQueue, answer: Answer) -> Taken {
        let mut out = Taken::default();
        match answer.what {
            What::Saved(saved) => {
                queue.finish(saved.failed.clone());
                out.of_batch = true;
                out.changes = self.known.landed(&saved, self.rules.kind);
                out.copies = !saved.copies.is_empty();
                if out.copies {
                    // The version beside the file is read next.
                    self.lookout.want();
                }
                // A file that was kept from its delete is neither written nor gone.
                let kept = |l: &shared_files::Landed| l.sent.is_none() && l.now.is_some();
                out.landed = saved.landed.into_iter().filter(|l| !kept(l)).map(|l| l.key).collect();
                out.failed = saved.failed;
            }
            What::Scanned(scan, watcher) => {
                self.lookout.done(watcher);
                match scan {
                    Ok(scan) => {
                        out.errors.clone_from(&scan.errors);
                        out.changes = self.known.take(scan, self.rules.kind);
                    }
                    // The folder is away (a disk, a share): the app keeps what it has.
                    Err(why) => out.errors.push((String::new(), why)),
                }
            }
        }
        out
    }
}

/// Runs a save or a scan; the answer goes to the app's callback.
extern "C" fn folder_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((tag, root, rules, job, on_done)) = init.downcast_mut::<Init>().and_then(|mut i| {
        let job = i.job.take()?;
        Some((i.tag, i.root.clone(), i.rules, job, i.on_done))
    }) else {
        return;
    };
    let drive = LocalDrive::new(root);
    let what = match job {
        Job::Save(batch) => What::Saved(shared_files::save(&drive, batch, rules.merge)),
        Job::Scan { seen, watch } => {
            // The watcher first: what changes while the files are read is heard.
            let watcher = watch.and_then(|folder| lookout::watch(&folder));
            What::Scanned(shared_files::scan(&drive, rules.prefixes, rules.reads, &seen), watcher)
        }
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(Reply(Some(Answer { tag, what }))),
    )));
}
