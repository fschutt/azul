use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use super::*;

/// Runs `body` in a process of its own that ends when it is done: a thread that sleeps in the panic
/// hook holds the hook's lock, and the test harness asks for that lock when all tests are through.
fn in_a_process(test: &str, body: impl FnOnce()) {
    const CHILD: &str = "AZLIN_CONTAIN_TEST";
    if std::env::var(CHILD).is_ok_and(|name| name == test) {
        let ok = panic::catch_unwind(AssertUnwindSafe(body)).is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }
    let child = std::process::Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", &format!("tests::{test}"), "--nocapture"])
        .env(CHILD, test)
        .output()
        .expect("a second process of the tests");
    assert!(
        child.status.success(),
        "{test}: {}\n{}",
        child.status,
        String::from_utf8_lossy(&child.stderr)
    );
}

/// How a shipped program takes a panic, tried in a test build (which unwinds).
fn asleep<P: Send + 'static, T: Send + 'static>(
    kept: &'static AtomicU64,
    work: impl FnOnce(&Parts<P>) -> T + Send + 'static,
    take: impl FnMut(P) -> bool,
) -> Result<T, Fault> {
    let memory = Memory {
        kept,
        most: 3 * SMALLEST,
    };
    run_as(After::Sleep, memory, STACK, work, take)
}

fn place(fault: Result<u32, Fault>) -> String {
    match fault {
        Err(Fault::Panicked(place)) => place,
        other => panic!("no panic: {other:?}"),
    }
}

#[test]
fn a_result_and_its_parts_arrive_in_their_order() {
    let mut parts = Vec::new();
    let sum = run(
        |out| (0..1000u32).filter(|n| out.hand(*n)).sum::<u32>(),
        |n| {
            parts.push(n);
            true
        },
    );
    assert_eq!(sum, Ok(499_500));
    assert_eq!(parts, (0..1000).collect::<Vec<_>>());
}

#[test]
fn a_panic_is_an_error_that_names_the_file_and_no_folder() {
    let empty: Vec<u32> = Vec::new();
    let place = place(run(move |_: &Parts<()>| empty[7], |()| true));
    assert!(place.starts_with("lib_test.rs:"), "{place}");
}

#[test]
fn a_work_that_recurses_deep_has_the_stack_it_asked_for() {
    /// A kilobyte and more for each step.
    fn deep(steps: u32) -> u32 {
        let here = std::hint::black_box([steps as u8; 1024]);
        if steps == 0 {
            0
        } else {
            deep(steps - 1) + 1 + u32::from(here[1023] != steps as u8)
        }
    }
    // 16 MiB at least: four times what the thread of `run` has
    let depth = run_with_stack(64 << 20, |_: &Parts<()>| deep(16 << 10), |()| true);
    assert_eq!(depth, Ok(16 << 10));
}

#[test]
fn in_a_build_that_aborts_the_thread_sleeps_and_the_caller_goes_on() {
    in_a_process(
        "in_a_build_that_aborts_the_thread_sleeps_and_the_caller_goes_on",
        || {
            static KEPT: AtomicU64 = AtomicU64::new(0);
            let empty: Vec<u32> = Vec::new();
            let place = place(asleep(&KEPT, move |_: &Parts<()>| empty[7], |()| true));
            assert!(place.starts_with("lib_test.rs:"), "{place}");
            assert_eq!(KEPT.load(Ordering::SeqCst), SMALLEST, "counted once");
        },
    );
}

/// Lepton decodes on threads of its own and waits for them: the one that waits would wait for ever.
#[test]
fn a_panic_on_a_thread_the_work_started_ends_the_work() {
    in_a_process("a_panic_on_a_thread_the_work_started_ends_the_work", || {
        static KEPT: AtomicU64 = AtomicU64::new(0);
        let fault = asleep(
            &KEPT,
            |_: &Parts<()>| {
                let (tell, hear) = mpsc::channel::<u32>();
                spawn(Box::new(move || {
                    spawn(Box::new(move || {
                        let none: Option<u32> = None;
                        let _ = tell.send(none.expect("a number"));
                    }));
                }));
                hear.recv().unwrap_or(0)
            },
            |()| true,
        );
        assert!(place(fault).starts_with("lib_test.rs:"));
    });
}

#[test]
fn a_panic_is_told_when_the_caller_is_slow_and_parts_wait() {
    in_a_process(
        "a_panic_is_told_when_the_caller_is_slow_and_parts_wait",
        || {
            static KEPT: AtomicU64 = AtomicU64::new(0);
            let mut seen = 0;
            let fault = asleep(
                &KEPT,
                |out| {
                    for n in 0..20u32 {
                        assert!(out.hand(n));
                    }
                    [0u32; 2][std::hint::black_box(9)]
                },
                |_| {
                    seen += 1;
                    thread::sleep(Duration::from_millis(2));
                    true
                },
            );
            place(fault);
            assert_eq!(seen, 20, "what was handed over before the panic arrives");
        },
    );
}

#[test]
fn when_the_memory_is_lost_no_work_is_taken_any_more() {
    in_a_process("when_the_memory_is_lost_no_work_is_taken_any_more", || {
        static KEPT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..3 {
            place(asleep(
                &KEPT,
                |_: &Parts<()>| panic!("a damaged file"),
                |()| true,
            ));
        }
        let refused = asleep(&KEPT, |_: &Parts<()>| 1u32, |()| true);
        assert_eq!(refused, Err(Fault::Full));
        // The count is the count of this process, not of a build that unwinds.
        assert_eq!(run(|_: &Parts<()>| 1u32, |()| true), Ok(1));
    });
}

#[test]
fn a_caller_that_takes_no_more_ends_the_work() {
    let (tell, hear) = mpsc::channel();
    let result = run(
        move |out| {
            let mut handed = 0u32;
            while out.hand(handed) {
                handed += 1;
            }
            let _ = tell.send(handed);
            handed
        },
        |n| n < 2,
    );
    assert_eq!(result, Err(Fault::Declined));
    let handed = hear
        .recv_timeout(Duration::from_secs(20))
        .expect("the work ended");
    assert!(handed >= 2, "{handed}");
}

/// What is not a stranger's file still ends in the hook that was there before.
#[test]
fn a_panic_of_another_thread_is_not_contained() {
    assert_eq!(run(|_: &Parts<()>| 1u32, |()| true), Ok(1));
    let other = thread::spawn(|| panic!("this message in the log of the tests is right"));
    assert!(other.join().is_err(), "it unwinds to its join as ever");
}

#[test]
fn work_without_a_thread_of_its_own_gives_the_same_parts() {
    let mut parts = Vec::new();
    let value = run_here(
        |out: &Parts<u32>| u32::from(out.hand(1)) + u32::from(out.hand(2)),
        |n| {
            parts.push(n);
            true
        },
    );
    assert_eq!(value, Ok(2));
    assert_eq!(parts, [1, 2]);
    assert_eq!(
        run_here(|out: &Parts<u32>| out.hand(1), |_| false),
        Err(Fault::Declined)
    );
}

/// The decoders of azlin-compress ask their caller for the next bytes and wait for them. Without a
/// thread the question lay in a list until the work was done, and the work waited for ever.
#[test]
fn work_without_a_thread_of_its_own_gets_the_answers_it_waits_for() {
    let (answer, answers) = mpsc::channel::<u32>();
    let value = run_here(
        move |out: &Parts<u32>| {
            let wait = Duration::from_secs(5);
            let ask = |n| out.hand(n).then(|| answers.recv_timeout(wait).ok()).flatten();
            Some(ask(1)? + ask(2)?)
        },
        |n| answer.send(n * 10).is_ok(),
    );
    assert_eq!(value, Ok(Some(30)));
}

/// A shipped program aborts at a panic. Without a thread to put to sleep the work is not begun there.
#[test]
fn a_program_that_aborts_begins_no_work_without_a_thread_for_it() {
    assert_eq!(without_a_thread(After::Sleep), Err(Fault::NoThread));
    assert_eq!(without_a_thread(After::Unwind), Ok(()));
}

#[test]
fn a_server_goes_on_after_a_panic_in_work_without_a_thread_of_its_own() {
    let ended = as_a_server("a_server_goes_on_after_a_panic_in_work_without_a_thread_of_its_own", || {
        let result = run_here(|_: &Parts<()>| -> u32 { panic!("as planned") }, |()| true);
        assert!(place(result).starts_with("lib_test.rs:"));
    });
    assert!(ended.success(), "{ended}");
}

/// The review of F-01: sixteen files of 16 KB kept 4.9 GB, because threads were counted and not what
/// they hold. A work that needs more than is left stops by itself, and a small one still runs.
#[test]
fn a_large_work_is_refused_while_a_small_one_goes_on() {
    in_a_process("a_large_work_is_refused_while_a_small_one_goes_on", || {
        static KEPT: AtomicU64 = AtomicU64::new(0);
        let large = 2 * SMALLEST;
        let first = asleep(
            &KEPT,
            move |_: &Parts<()>| {
                assert!(
                    will_hold(100 * SMALLEST),
                    "nothing is lost yet: any size may"
                );
                assert!(will_hold(large));
                [0u32; 2][std::hint::black_box(9)]
            },
            |()| true,
        );
        place(first);
        assert_eq!(KEPT.load(Ordering::SeqCst), large, "what it said last");
        let second = asleep(&KEPT, move |_: &Parts<()>| will_hold(large), |()| true);
        assert_eq!(second, Ok(false));
        let small = asleep(&KEPT, |_: &Parts<()>| will_hold(SMALLEST), |()| true);
        assert_eq!(small, Ok(true));
        assert!(will_hold(large), "this thread belongs to no work");
    });
}

/// Found by fuzzing: Lepton gives up on a picture, and a thread it started panics after that. The caller had
/// its answer already, so nobody remembered the content, and every read of it lost memory again.
#[test]
fn a_panic_after_the_work_has_its_result_is_told_too() {
    in_a_process("a_panic_after_the_work_has_its_result_is_told_too", || {
        static KEPT: AtomicU64 = AtomicU64::new(0);
        let fault = asleep(
            &KEPT,
            |_: &Parts<()>| {
                spawn(Box::new(|| {
                    thread::sleep(Duration::from_millis(100));
                    let none: Option<u32> = None;
                    none.expect("a number");
                }));
                7u32
            },
            |()| true,
        );
        assert!(place(fault).starts_with("lib_test.rs:"));
        assert_eq!(KEPT.load(Ordering::SeqCst), SMALLEST);
    });
}

#[test]
fn the_result_comes_when_the_last_thread_has_ended() {
    let (tell, hear) = mpsc::channel();
    let result = run(
        move |_: &Parts<()>| {
            spawn(Box::new(move || {
                spawn(Box::new(move || {
                    thread::sleep(Duration::from_millis(100));
                    let _ = tell.send(());
                }));
            }));
            7u32
        },
        |()| true,
    );
    assert_eq!(result, Ok(7));
    assert_eq!(hear.try_recv(), Ok(()), "it had ended before");
}

#[test]
fn a_panic_of_one_visitor_is_an_error_on_the_same_thread() {
    let here = thread::current().id();
    let place = place(on_this_thread(|| -> u32 {
        assert_eq!(thread::current().id(), here);
        panic!("as planned")
    }));
    assert!(place.starts_with("lib_test.rs:"), "{place}");
    assert_eq!(on_this_thread(|| 7), Ok(7), "the thread goes on");
}

#[test]
fn a_wall_inside_a_wall_leaves_the_outer_one_standing() {
    let result = on_this_thread(|| {
        assert!(on_this_thread(|| -> u32 { panic!("the inner one") }).is_err());
        WATCH.with(|watch| watch.borrow().is_some())
    });
    assert_eq!(result, Ok(true));
    assert!(WATCH.with(|watch| watch.borrow().is_none()));
}

/// Runs this test alone in a process that has [`others_end_the_program`], and gives how it ended.
fn as_a_server(test: &str, body: fn()) -> std::process::ExitStatus {
    const CHILD: &str = "AZLIN_CONTAIN_SERVER_TEST";
    if std::env::var(CHILD).is_ok_and(|name| name == test) {
        others_end_the_program();
        body();
        std::process::exit(0);
    }
    std::process::Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", &format!("tests::{test}"), "--nocapture"])
        .env(CHILD, test)
        .output()
        .expect("a second process of the tests")
        .status
}

#[test]
fn a_server_goes_on_after_the_panic_of_a_visitor() {
    let ended = as_a_server("a_server_goes_on_after_the_panic_of_a_visitor", || {
        let visitor = thread::spawn(|| on_this_thread(|| panic!("as planned")).is_err());
        assert!(visitor.join().expect("the thread of the visitor goes on"));
    });
    assert!(ended.success(), "{ended}");
}

#[test]
fn a_server_ends_when_another_of_its_threads_panics() {
    let ended = as_a_server("a_server_ends_when_another_of_its_threads_panics", || {
        // Nobody asks how this thread ended, as nobody asks the one that takes the connections.
        drop(thread::spawn(|| panic!("as planned")).join());
    });
    assert!(!ended.success() && ended.code() != Some(1), "{ended}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::process::ExitStatusExt::signal(&ended), Some(6), "{ended}");
}
