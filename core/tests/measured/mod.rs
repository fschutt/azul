//! Runs one act under a time limit and a memory limit.
//!
//! For the inputs of a stranger that are small and ask for much: without the fix the act takes
//! minutes or gigabytes, so the test ends it at a limit far above what the fixed code needs.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{channel, RecvTimeoutError},
        Mutex, PoisonError,
    },
    thread::Builder,
    time::{Duration, Instant},
};

/// The system's allocator, that counts the bytes in use and keeps the most there were.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

fn grew(bytes: usize) {
    let now = IN_USE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    let _ = MOST.fetch_max(now, Ordering::Relaxed);
}

fn shrank(bytes: usize) {
    let _ = IN_USE.fetch_sub(bytes, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        shrank(layout.size());
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        grew(new_size);
        shrank(layout.size());
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// One act at a time: the memory is counted for the whole process.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A megabyte.
pub const MB: usize = 1024 * 1024;

/// What `act` answers. The test fails as soon as it has taken longer than `time`, or uses more
/// than `memory` bytes on top of what was in use before it.
pub fn within<T: Send + 'static>(
    time: Duration,
    memory: usize,
    act: impl FnOnce() -> T + Send + 'static,
) -> T {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let before = IN_USE.load(Ordering::Relaxed);
    MOST.store(before, Ordering::Relaxed);
    let used = || MOST.load(Ordering::Relaxed).saturating_sub(before);

    let (done, answer) = channel();
    let start = Instant::now();
    // The stack of the main thread of a program, not the small one of a test's thread.
    let _running = Builder::new()
        .stack_size(8 * MB)
        .spawn(move || {
            let _ = done.send(act());
        })
        .expect("a thread for the act");
    loop {
        let answered = answer.recv_timeout(Duration::from_millis(20));
        assert!(
            used() <= memory,
            "the act used {} MB, {} MB are allowed",
            used() / MB,
            memory / MB
        );
        match answered {
            Ok(answered) => return answered,
            Err(RecvTimeoutError::Disconnected) => panic!("the act panicked"),
            Err(RecvTimeoutError::Timeout) => {
                assert!(start.elapsed() <= time, "the act still ran after {time:?}");
            }
        }
    }
}
