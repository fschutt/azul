//! Runs a decoder over a stranger's bytes so that a panic in it is an error of that one piece of
//! work and not the end of the program.
//!
//! Shipped programs are built with `panic = "abort"`: there `catch_unwind` does nothing, and one
//! damaged file in a shared drive ended the program of everybody who read it. A process of its own
//! for the decoders would hold on a computer, but not on a phone (iOS starts none), and a phone
//! reads what the computers wrote. So the wall is inside the process:
//!
//! - [`run`] does the work on a thread of its own, and [`spawn`] starts the threads the work needs.
//!   Both are marked as contained.
//! - A panic calls the panic hook BEFORE the program is aborted. The hook of this crate looks
//!   whether the thread is contained. If it is, it tells the caller of [`run`] and never returns:
//!   the thread sleeps for the rest of the process, and the abort that would follow never comes.
//!   Any other thread goes on to the hook that was there before, and the program ends as ever.
//! - In a build that unwinds, `catch_unwind` does the work and no thread stays behind.
//!
//! A server that is built to unwind has a second form of the wall for each of its visitors, [`on_this_thread`], and ends itself when a panic
//! comes from anywhere else ([`others_end_the_program`]).
//!
//! **What it costs.** A thread that sleeps keeps its stack and whatever the work had reserved, the
//! plain text included, until the program ends. So the memory that is lost this way is counted: a work
//! says how much it is about to reserve ([`will_hold`]), and past [`MOST_KEPT`] a work that needs more
//! than is left is refused ([`Fault::Full`]), while small ones go on. The caller must not try the same
//! content again (azlin-compress remembers it).
//!
//! **What it does not hold.** A stack overflow, a failed allocation and a loop without end are no
//! panics. The decoders have their own limits for memory and for work.
//!
//! **The hook must be the last one.** `std` holds the lock of the hook while a hook runs, so after a
//! contained panic nobody may call `set_hook` any more: it would wait for ever. No program does so
//! late, and the source gate `contain_gate` keeps the list of those that call it at all. The engine
//! sets its hooks where an app is made or the Sync SDK opens its first drive. On a computer an app and
//! libazul each have their own `std` and their own hook, so that is no matter. Where both share one - on a
//! phone, and for the storage engine inside libazul (feature `waits-for-engine`) - the hook of this crate
//! waits for [`engine_hooks_are_set`], and until then a panic ends the program as before.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::{
    cell::{Cell, RefCell},
    fmt,
    panic::{self, AssertUnwindSafe, PanicHookInfo},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex, Once, PoisonError,
    },
    thread,
};

/// The memory that stopped works may keep in one process.
pub const MOST_KEPT: u64 = if cfg!(any(target_os = "android", target_os = "ios")) {
    256 << 20
} else {
    1 << 30
};

/// What every stopped work counts at least: its stacks and small tables. So there are at most a
/// thousand of them, and 256 on a phone.
const SMALLEST: u64 = 1 << 20;

/// The name of every contained thread, for a person who looks at a thread list.
pub const THREAD_NAME: &str = "azlin-contained";

/// The stack of the thread of [`run`]. The decoders recurse only over a Huffman tree, at most as deep as
/// its alphabet; their tables are on the heap in a release and partly on the stack in a debug build.
const STACK: usize = 4 << 20;

/// How many parts may wait for the caller before the work waits for it.
const PARTS_AHEAD: usize = 4;

/// Why a piece of work has no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// It panicked; where, as `file.rs:line`. The content did that, so it is not to be tried again.
    Panicked(String),
    /// The caller took no more parts.
    Declined,
    /// Works that stopped keep so much memory already that this one is not begun or not gone on
    /// with. It says nothing about the content.
    Full,
    /// The system started no thread for it, so there was no wall to put around it, and it was not begun. It says nothing about the content.
    NoThread,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Panicked(place) => write!(f, "the decoder stopped at {place}"),
            Fault::Declined => f.write_str("the result was not taken"),
            Fault::Full => f.write_str(
                "damaged files have stopped the decoder and keep the memory this file needs; start the program again",
            ),
            Fault::NoThread => f.write_str("the system starts no more threads, and this file is only read on one of its own; try again later"),
        }
    }
}

impl std::error::Error for Fault {}

/// What a panic does to a contained thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// The build unwinds: the panic goes on to the `catch_unwind` of [`run`].
    Unwind,
    /// The build aborts: the thread tells the caller and sleeps.
    Sleep,
}

const AFTER: After = if cfg!(panic = "unwind") {
    After::Unwind
} else {
    After::Sleep
};

/// What the hook does for the threads of one piece of work.
struct Watch {
    after: After,
    memory: Memory,
    /// What the work holds now, as it said last.
    holds: AtomicU64,
    /// Where it panicked first.
    place: Mutex<Option<String>>,
    /// Whether one of its threads sleeps: the memory of the work is lost, and counted once.
    asleep: AtomicBool,
    /// Tells the caller of [`run`] that the work panicked.
    tell: Box<dyn Fn(String) + Send + Sync>,
}

thread_local! {
    /// Set on the threads of a piece of work, for as long as they live.
    static WATCH: RefCell<Option<Arc<Watch>>> = const { RefCell::new(None) };
}

/// What the works that stopped keep of this process's memory.
static KEPT: AtomicU64 = AtomicU64::new(0);

/// Where the lost memory of a work is counted, and how much may be lost.
#[derive(Clone, Copy)]
struct Memory {
    kept: &'static AtomicU64,
    most: u64,
}

impl Memory {
    /// Whether a work that needs `bytes` may go on. While nothing is lost every work may: a phone
    /// reads a picture that takes more than [`MOST_KEPT`]. So the first panic can cost more than that,
    /// up to what the decoder may reserve by its own limits, and from then on this sum counts.
    fn has_room(self, bytes: u64) -> bool {
        let kept = self.kept.load(Ordering::SeqCst);
        kept == 0 || kept.saturating_add(bytes) <= self.most
    }
}

/// Whether a panic outside of every wall ends the program ([`others_end_the_program`]).
static OTHERS_END: AtomicBool = AtomicBool::new(false);

/// From now on a panic on a thread that is not contained ends the whole program, also in a build that unwinds.
///
/// For a server that is built to unwind so that one visitor costs one answer ([`on_this_thread`]). Without this a panic in the thread that
/// takes the connections would end that thread alone, and a program that does half of its work goes on. As it is, who watches the program
/// starts it again. Called first thing in `main`.
pub fn others_end_the_program() {
    OTHERS_END.store(true, Ordering::SeqCst);
    install();
}

/// Whether the engine has set its own hooks ([`engine_hooks_are_set`]); asked only where [`WAITS`].
static ENGINE_HOOKS: AtomicBool = AtomicBool::new(false);

/// The engine has set its panic hooks and sets no other: from now on this crate may set its own above
/// them. Needed on a phone and inside libazul, everywhere else it changes nothing.
pub fn engine_hooks_are_set() {
    ENGINE_HOOKS.store(true, Ordering::SeqCst);
}

/// Whether the engine's hook lives in the same `std` as this crate and is still to come.
const WAITS: bool = cfg!(any(
    target_os = "android",
    target_os = "ios",
    feature = "waits-for-engine"
));

/// Whether the hook may be set now (see the crate's doc, "the hook must be the last one").
fn may_set_hook() -> bool {
    !WAITS || ENGINE_HOOKS.load(Ordering::SeqCst)
}

fn install() {
    static INSTALLED: Once = Once::new();
    // `take_hook` panics on a thread that is panicking (a destructor that decodes something).
    if thread::panicking() || !may_set_hook() {
        return;
    }
    INSTALLED.call_once(|| {
        let before = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            // `try_with`: a panic while the thread's own variables are being dropped is nobody's.
            let watch = WATCH
                .try_with(|watch| watch.try_borrow().ok().and_then(|watch| watch.clone()))
                .ok()
                .flatten();
            match watch {
                Some(watch) => contained(&watch, info),
                None => {
                    before(info);
                    if OTHERS_END.load(Ordering::SeqCst) {
                        std::process::abort();
                    }
                }
            }
        }));
    });
}

/// The panic of a contained thread. Returns only in a build that unwinds.
fn contained(watch: &Watch, info: &PanicHookInfo<'_>) {
    let place = info.location().map_or_else(
        || String::from("an unknown place"),
        |at| format!("{}:{}", short(at.file()), at.line()),
    );
    watch
        .place
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(|| place.clone());
    if watch.after == After::Sleep {
        if !watch.asleep.swap(true, Ordering::SeqCst) {
            let lost = watch.holds.load(Ordering::SeqCst).max(SMALLEST);
            watch.memory.kept.fetch_add(lost, Ordering::SeqCst);
        }
        (watch.tell)(place);
        loop {
            thread::park();
        }
    }
}

/// The last part of a source path: the folders of the computer it was built on are nobody's business.
fn short(file: &str) -> &str {
    file.rsplit(['/', '\\']).next().unwrap_or(file)
}

/// Hands parts of the result to the caller of [`run`] while the work goes on.
pub struct Parts<'a, P> {
    hand: Box<dyn Fn(P) -> bool + 'a>,
}

impl<P> Parts<'_, P> {
    /// Hands `part` over; waits while the caller has [`PARTS_AHEAD`] of them to take. `false`: the
    /// caller wants no more, and the work may stop. The work may wait for what the caller does with a
    /// part (an answer to a question): the caller takes each one while the work goes on.
    #[must_use]
    pub fn hand(&self, part: P) -> bool {
        (self.hand)(part)
    }
}

impl<P> fmt::Debug for Parts<'_, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Parts")
    }
}

/// What a piece of work says to its caller.
enum Said<P, T> {
    Part(P),
    Done(T),
    Panicked(String),
}

/// Does `work` on a contained thread and returns its result, or why it has none, when that thread and
/// all it started ([`spawn`]) have ended. `take` gets the
/// parts the work hands over ([`Parts::hand`]), on the calling thread and in their order; `false` from
/// it means no more of them.
///
/// The work owns what it reads (`'static`): after a panic its thread keeps it. A browser has no threads: there the work runs on the
/// calling one, and a build that unwinds does the same where the system starts no thread, because it holds the panic there too
/// ([`on_this_thread`]).
///
/// # Errors
/// [`Fault`]: the work panicked, `take` declined, too many pieces of work stand still, or there was no thread for it.
pub fn run<P, T>(
    work: impl FnOnce(&Parts<'_, P>) -> T + Send + 'static,
    take: impl FnMut(P) -> bool,
) -> Result<T, Fault>
where
    P: Send + 'static,
    T: Send + 'static,
{
    let memory = Memory {
        kept: &KEPT,
        most: MOST_KEPT,
    };
    run_as(AFTER, memory, STACK, work, take)
}

/// [`run`] for a work that recurses deeper than the decoders do: its thread has `stack` bytes. A stack that is too small is no panic and
/// ends the program.
///
/// # Errors
/// As [`run`].
pub fn run_with_stack<P, T>(
    stack: usize,
    work: impl FnOnce(&Parts<'_, P>) -> T + Send + 'static,
    take: impl FnMut(P) -> bool,
) -> Result<T, Fault>
where
    P: Send + 'static,
    T: Send + 'static,
{
    let memory = Memory {
        kept: &KEPT,
        most: MOST_KEPT,
    };
    run_as(AFTER, memory, stack, work, take)
}

/// A wall for works on the calling thread, one after the other. For the many small works of a server, one for each visitor: it costs no thread,
/// and a thread that has thousands of works a second makes the wall once. A thread that a work starts is outside of the wall unless it is
/// started with [`spawn`].
///
/// Only a build that unwinds has this wall. In one that aborts a panic ends the program as before: the thread would have to sleep for ever
/// ([`run`]), and it is the caller's.
#[derive(Clone)]
pub struct Wall(Arc<Watch>);

impl Wall {
    #[must_use]
    pub fn new() -> Wall {
        Wall(Arc::new(Watch {
            after: AFTER,
            memory: Memory {
                kept: &KEPT,
                most: MOST_KEPT,
            },
            holds: AtomicU64::new(0),
            place: Mutex::new(None),
            asleep: AtomicBool::new(false),
            tell: Box::new(drop),
        }))
    }

    /// Does `work` and returns its result, or where it panicked. What the work was changing then is as the panic left it: the caller drops it
    /// or makes it anew.
    ///
    /// # Errors
    /// [`Fault::Panicked`].
    pub fn hold<T>(&self, work: impl FnOnce() -> T) -> Result<T, Fault> {
        match AFTER {
            After::Sleep => Ok(work()),
            After::Unwind => {
                install();
                let outer = WATCH.replace(Some(Arc::clone(&self.0)));
                let done = panic::catch_unwind(AssertUnwindSafe(work));
                WATCH.set(outer);
                done.map_err(|_| {
                    let place = place_of(&self.0);
                    *self.0.place.lock().unwrap_or_else(PoisonError::into_inner) = None;
                    Fault::Panicked(place)
                })
            }
        }
    }
}

impl Default for Wall {
    fn default() -> Wall {
        Wall::new()
    }
}

impl fmt::Debug for Wall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Wall")
    }
}

/// [`Wall::hold`] for one work.
///
/// # Errors
/// [`Fault::Panicked`].
pub fn on_this_thread<T>(work: impl FnOnce() -> T) -> Result<T, Fault> {
    Wall::new().hold(work)
}

/// The work on this thread is about to hold `bytes` in all, in place of what it said before. `false`:
/// works that stopped keep too much already, so it is not to reserve them. Always `true` outside of
/// [`run`].
#[must_use]
pub fn will_hold(bytes: u64) -> bool {
    WATCH.with(|watch| {
        watch.borrow().as_ref().is_none_or(|watch| {
            watch.holds.store(bytes, Ordering::SeqCst);
            watch.memory.has_room(bytes)
        })
    })
}

fn run_as<P, T>(
    after: After,
    memory: Memory,
    stack: usize,
    work: impl FnOnce(&Parts<'_, P>) -> T + Send + 'static,
    mut take: impl FnMut(P) -> bool,
) -> Result<T, Fault>
where
    P: Send + 'static,
    T: Send + 'static,
{
    if !memory.has_room(SMALLEST) {
        return Err(Fault::Full);
    }
    install();
    let (said, hear) = mpsc::sync_channel::<Said<P, T>>(PARTS_AHEAD);
    let watch = Arc::new(Watch {
        after,
        memory,
        holds: AtomicU64::new(0),
        place: Mutex::new(None),
        asleep: AtomicBool::new(false),
        tell: {
            let said = said.clone();
            // The caller may be gone already (it declined): nobody to tell then.
            Box::new(move |place| drop(said.send(Said::Panicked(place))))
        },
    });
    // A closure a thread could not be started for comes back out of here.
    let work = Arc::new(Mutex::new(Some(work)));
    let started = {
        let (work, watch) = (Arc::clone(&work), Arc::clone(&watch));
        thread::Builder::new()
            .name(String::from(THREAD_NAME))
            .stack_size(stack)
            .spawn(move || {
                WATCH.set(Some(Arc::clone(&watch)));
                let work = work.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(work) = work {
                    let last = finish(work, &watch, &said);
                    drop(said.send(last));
                }
                // The last word of this thread: the caller waits for it.
                WATCH.set(None);
            })
    };
    if started.is_err() {
        without_a_thread(after)?;
        let work = work.lock().unwrap_or_else(PoisonError::into_inner).take();
        return match work {
            Some(work) => run_here(work, take),
            None => Err(Fault::Panicked(String::from("the start of a thread"))),
        };
    }
    // It holds a sender too: with it gone, the channel closes when the last thread of the work ends.
    drop(watch);
    let mut done = None;
    loop {
        match hear.recv() {
            Ok(Said::Part(part)) => {
                if !take(part) {
                    return Err(Fault::Declined);
                }
            }
            // Not the end yet: Lepton gives up on a picture while threads it started still work on it,
            // and one that panics after that would be nobody's.
            Ok(Said::Done(value)) => done = Some(value),
            Ok(Said::Panicked(place)) => return Err(Fault::Panicked(place)),
            Err(_) => return done.ok_or_else(|| Fault::Panicked(String::from("an unknown place"))),
        }
    }
}

/// Whether a work may run on the thread of its caller when it got none of its own. In a program that aborts a panic would end the program there, and
/// whoever sends a damaged file could first use up the threads. A page in a browser has no other thread, and a panic ends that page alone.
fn without_a_thread(after: After) -> Result<(), Fault> {
    match after {
        After::Sleep if !cfg!(target_family = "wasm") => Err(Fault::NoThread),
        After::Sleep | After::Unwind => Ok(()),
    }
}

/// The work itself, and what it comes to.
fn finish<P, T>(
    work: impl FnOnce(&Parts<'_, P>) -> T,
    watch: &Watch,
    said: &SyncSender<Said<P, T>>,
) -> Said<P, T>
where
    P: Send + 'static,
    T: Send + 'static,
{
    let hand = said.clone();
    let parts = Parts {
        hand: Box::new(move |part| hand.send(Said::Part(part)).is_ok()),
    };
    match panic::catch_unwind(AssertUnwindSafe(|| work(&parts))) {
        Ok(value) => Said::Done(value),
        Err(_) => Said::Panicked(place_of(watch)),
    }
}

fn place_of(watch: &Watch) -> String {
    watch
        .place
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| String::from("an unknown place"))
}

/// The work on the calling thread: no thread could be started ([`without_a_thread`]).
/// `take` gets each part at once and not at the end: the work may wait for its answer.
fn run_here<P, T>(
    work: impl FnOnce(&Parts<'_, P>) -> T,
    take: impl FnMut(P) -> bool,
) -> Result<T, Fault>
where
    P: Send + 'static,
{
    let take = RefCell::new(take);
    let declined = Cell::new(false);
    let parts = Parts {
        hand: Box::new(|part| {
            let taken = !declined.get() && (take.borrow_mut())(part);
            declined.set(!taken);
            taken
        }),
    };
    // the wall also keeps the panic from ending a server ([`others_end_the_program`])
    let value = on_this_thread(|| work(&parts))?;
    if declined.get() {
        return Err(Fault::Declined);
    }
    Ok(value)
}

/// Starts a thread of the piece of work this thread belongs to (a plain thread when it belongs to
/// none). When no thread can be started `work` is dropped, and who waits for its answer finds the
/// other end closed.
pub fn spawn(work: Box<dyn FnOnce() + Send + 'static>) {
    let watch = WATCH.with(|watch| watch.borrow().clone());
    let mut thread = thread::Builder::new();
    if watch.is_some() {
        thread = thread.name(String::from(THREAD_NAME));
    }
    drop(thread.spawn(move || {
        WATCH.set(watch);
        work();
        // The caller of `run` waits until no thread of the work is left.
        WATCH.set(None);
    }));
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
