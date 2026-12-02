use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};

use super::*;

/// What an engine needs from the dynamic loader is loaded by the thread that opens it and used on the
/// codec thread. A caller inside a library constructor (every Android app starts in one) holds the
/// loader's lock while `spawn` waits for the codec thread's answer: a codec thread that asked the
/// loader itself never got the lock, and an app that probed its video codec at start showed no frame.
#[test]
fn what_an_engine_needs_from_the_loader_is_prepared_by_the_opener_and_used_on_the_codec_thread() {
    let opener = std::thread::current().id();
    let prepared_on: Arc<Mutex<Option<std::thread::ThreadId>>> = Arc::default();
    let prepared = Arc::clone(&prepared_on);
    let opened_with: Arc<Mutex<Option<(u32, std::thread::ThreadId)>>> = Arc::default();
    let opening = Arc::clone(&opened_with);
    let thread = CodecThread::spawn(
        "azul-test-codec",
        None,
        move || {
            *prepared.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(std::thread::current().id());
            Ok(7_u32)
        },
        move |library: u32| {
            *opening.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((library, std::thread::current().id()));
            Ok(())
        },
        |_: &mut (), _: u32| {},
    )
    .expect("the codec thread starts");
    let engine = thread.thread_id().expect("an engine thread");
    assert_ne!(engine, opener);
    assert_eq!(
        *prepared_on.lock().unwrap_or_else(PoisonError::into_inner),
        Some(opener),
        "the library is loaded on the opener's thread"
    );
    assert_eq!(
        *opened_with.lock().unwrap_or_else(PoisonError::into_inner),
        Some((7, engine)),
        "the engine opens on its own thread, with what was prepared"
    );
}

/// A library that does not load is an error before any thread starts: the codec thread never opens
/// anything and there is nothing to join.
#[test]
fn a_library_that_does_not_load_is_an_error_and_no_thread_starts() {
    let opened = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&opened);
    let result = CodecThread::<u32>::spawn(
        "azul-test-codec",
        None,
        || Err::<(), String>(String::from("libmediandk.so did not load")),
        move |()| {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        },
        |_: &mut (), _: u32| {},
    );
    assert_eq!(result.err().as_deref(), Some("libmediandk.so did not load"));
    assert!(!opened.load(Ordering::SeqCst), "the open step never ran");
}

/// Where the platform needs nothing from the loader, loading it is nothing and cannot fail.
#[cfg(not(target_os = "android"))]
#[test]
fn a_platform_without_a_loader_step_loads_nothing_and_does_not_fail() {
    assert!(NativeLibrary::load().is_ok());
}
