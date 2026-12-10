//! The code index in the window: `azlin-codeindex` opened on a thread when a folder is opened (a warm start
//! reads its cache and scans only the files that changed), its progress shown in the status bar, and the
//! finished index kept for the queries of go to definition, symbols, the outline, hover, usages and completion.
//! The queries run on the UI thread (they take a millisecond or less); the open does not.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use azul::{
    callbacks::{CallbackInfo, RefAny, WriteBackCallbackType},
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_codeindex::index::{Index, Options, Progress};

/// How often the thread says where it is (a quarter of a second is a calm status bar).
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

/// Whether this build keeps a code index: not on a phone (its memory is for the editor).
pub const AVAILABLE: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// Where an open is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opening {
    /// Which open it is (an answer of an older one is let go).
    pub generation: u64,
    /// The files done and the files to do in the phase the index is in (0 when it does not know yet).
    pub done: u32,
    pub total: u32,
}

/// The quiet after the last edit (ms) before the index reads the buffer in place of the file on disk.
pub const OVERLAY_QUIET_MS: u64 = 400;

/// What the timer of the buffer's text for the index finds to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Due {
    /// Edits came lately: look again later.
    Wait,
    /// The file `path` was edited and has been quiet: its buffer goes to the index.
    Now(PathBuf),
    /// Nothing was edited since: the timer ends.
    Done,
}

/// The file being edited and when the index should read its buffer: a burst of keys is one read, after the last.
#[derive(Debug, Default)]
pub struct Overlay {
    due: Option<Instant>,
    path: Option<PathBuf>,
    /// Whether a timer is looking at it.
    pub timer: bool,
}

impl Overlay {
    /// The file `path` was edited at `now`. `true` when a timer has to be started for it.
    pub fn touched(&mut self, path: PathBuf, now: Instant) -> bool {
        self.due = Some(now + Duration::from_millis(OVERLAY_QUIET_MS));
        self.path = Some(path);
        !std::mem::replace(&mut self.timer, true)
    }

    /// What the timer does at `now`.
    pub fn due(&mut self, now: Instant) -> Due {
        match (self.due, self.path.as_ref()) {
            (Some(at), Some(_)) if now < at => Due::Wait,
            (Some(_), Some(_)) => {
                self.due = None;
                self.timer = false;
                self.path.take().map_or(Due::Done, Due::Now)
            }
            _ => {
                self.timer = false;
                Due::Done
            }
        }
    }
}

/// The index and the open of it that is under way.
#[derive(Default)]
pub struct CodeIndex {
    /// The index, once an open finished. Queries lock it for reading, an update of a file for writing.
    pub index: Option<Arc<RwLock<Index>>>,
    pub opening: Option<Opening>,
    /// The number of the last open started.
    pub generation: u64,
    /// The buffer being edited, on its way to the index.
    pub overlay: Overlay,
}

impl std::fmt::Debug for CodeIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeIndex").field("ready", &self.index.is_some()).field("opening", &self.opening).finish()
    }
}

impl CodeIndex {
    /// A new open begins: the index there was is dropped. Returns the number of the open.
    pub fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.index = None;
        self.opening = Some(Opening { generation: self.generation, done: 0, total: 0 });
        self.generation
    }

    /// The folder was closed: no index, nothing opening (an open that is still running is let go when it ends).
    pub fn clear(&mut self) {
        self.generation += 1;
        self.index = None;
        self.opening = None;
    }

    /// Progress of open `generation` taken in.
    pub fn take_progress(&mut self, generation: u64, p: Progress) {
        if let Some(o) = self.opening.as_mut().filter(|o| o.generation == generation) {
            o.done = p.done;
            o.total = p.total;
        }
    }

    /// Open `generation` finished with `index`; `false` when it is no longer the open that counts.
    pub fn take_index(&mut self, generation: u64, index: Index) -> bool {
        if self.generation != generation {
            return false;
        }
        self.index = Some(Arc::new(RwLock::new(index)));
        self.opening = None;
        true
    }

    /// The index to ask, when it is ready.
    #[must_use]
    pub fn ready(&self) -> Option<Arc<RwLock<Index>>> {
        self.index.clone()
    }

    /// Whether an open is under way.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.opening.is_some()
    }
}

/// What the thread tells the window.
pub enum Chunk {
    Progress(Progress),
    Ready(Box<Index>),
}

/// A chunk of open number `generation`.
pub struct Reply {
    pub generation: u64,
    chunk: Option<Chunk>,
}

/// Takes the reply out of a write-back's message.
#[must_use]
pub fn take_reply(msg: &mut RefAny) -> Option<(u64, Chunk)> {
    let mut guard = msg.downcast_mut::<Reply>()?;
    let generation = guard.generation;
    guard.chunk.take().map(|chunk| (generation, chunk))
}

struct Init {
    roots: Vec<PathBuf>,
    options: Options,
    generation: u64,
    on_chunk: WriteBackCallbackType,
}

/// Opens the index of `roots` on an azul Thread as open number `generation`: `on_chunk(reply_to, reply, info)`
/// gets the progress and, at the end, the index.
pub fn spawn_open(
    info: &mut CallbackInfo,
    roots: Vec<PathBuf>,
    options: Options,
    generation: u64,
    reply_to: RefAny,
    on_chunk: WriteBackCallbackType,
) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(Init { roots, options, generation, on_chunk }), reply_to, open_thread),
    );
}

extern "C" fn open_thread(mut init: RefAny, sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((roots, options, generation, on_chunk)) = init
        .downcast_mut::<Init>()
        .map(|i| (i.roots.clone(), i.options.clone(), i.generation, i.on_chunk))
    else {
        return;
    };
    let sender = RefCell::new(sender);
    let send = |chunk: Chunk| {
        let _sent = sender.borrow_mut().send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
            on_chunk,
            RefAny::new(Reply { generation, chunk: Some(chunk) }),
        )));
    };
    let last = Cell::new(Instant::now().checked_sub(PROGRESS_EVERY).unwrap_or_else(Instant::now));
    let progress = |p: Progress| {
        if last.get().elapsed() >= PROGRESS_EVERY {
            last.set(Instant::now());
            send(Chunk::Progress(p));
        }
    };
    let index = Index::open(&roots, &options, &progress);
    send(Chunk::Ready(Box::new(index)));
}

#[cfg(test)]
#[path = "codeidx_test.rs"]
mod tests;
