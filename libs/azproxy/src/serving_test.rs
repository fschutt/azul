use azul_storage::testing::TempDir;

use super::*;

/// What a server says that has `version` live.
fn live(version: u64) -> Gives {
    Gives { live: Some((version, [u8::try_from(version).unwrap(); 32])), ..Gives::default() }
}

#[test]
fn accept_waits_for_a_running_server_and_not_for_one_that_does_not_run() {
    let dir = TempDir::new("azproxy-serving");
    let store = Store::new(dir.path());
    let quick = Duration::from_millis(200);
    assert_eq!(wait_for(&store, 3, quick), Taken::NoServer, "no file: no server ever ran");
    let mut holder = Holder::take(&store).unwrap();
    assert!(Holder::take(&store).is_none(), "one server holds the file");
    let started = Instant::now();
    assert_eq!(wait_for(&store, 3, quick), Taken::NotYet);
    assert!(started.elapsed() >= quick);
    holder.tell(live(3));
    assert_eq!(read(&store), Some(3));
    assert_eq!(wait_for(&store, 3, quick), Taken::Answers);
    assert_eq!(wait_for(&store, 2, quick), Taken::Answers, "a newer version answers for an older one");
    holder.tell(live(12));
    assert_eq!(read(&store), Some(12), "the shorter text before is gone");
    // A version whose pages are made first is not waited for.
    holder.tell(Gives { next: live(13).live, ..live(12) });
    assert_eq!((read(&store), wait_for(&store, 13, Duration::from_secs(5)), wait_for(&store, 14, quick)), (Some(12), Taken::Prepares, Taken::NotYet));
    assert_eq!(wait_ready(&store, 13, quick, quick), Taken::Prepares, "its time is over");
    // A deploy with a key waits for it: the server goes live with it when the pages are made.
    let made = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        holder.tell(live(13));
        holder
    });
    assert_eq!(wait_ready(&store, 13, quick, Duration::from_secs(20)), Taken::Answers);
    let mut holder = made.join().unwrap();
    holder.tell(live(12));
    // The server takes the version a moment later, while accept waits.
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        holder.tell(live(13));
        holder
    });
    assert_eq!(wait_for(&store, 13, Duration::from_secs(5)), Taken::Answers);
    drop(later.join().unwrap());
    assert_eq!(wait_for(&store, 14, quick), Taken::NoServer, "the server ended: its lock is gone");
}

/// The first deploy of a second site said "azproxy does not run there" in 5 of 12 tries: the server had not seen the new folder yet.
#[test]
fn a_new_site_of_a_server_that_runs_is_waited_for() {
    let dir = TempDir::new("azproxy-serving");
    let proxy = Store::new(dir.path());
    let store = proxy.ensure_site("new.test").unwrap();
    let quick = Duration::from_millis(200);
    assert_eq!((runs(&store), given(&store), wait_for(&store, 1, quick)), (false, None, Taken::NoServer));
    let running = Running::take(&proxy).unwrap();
    assert!(Running::take(&proxy).is_none(), "one server holds the folder");
    assert_eq!((runs(&store), given(&store), wait_for(&store, 1, quick)), (true, Some(Gives::default()), Taken::NotYet), "it runs, and gives nothing of the site yet");
    let opens = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        let mut holder = Holder::take(&store).unwrap();
        holder.tell(live(1));
        (holder, store)
    });
    assert_eq!(wait_for(&proxy.site("new.test").unwrap(), 1, Duration::from_secs(5)), Taken::Answers);
    let (holder, store) = opens.join().unwrap();
    drop((holder, running));
    assert_eq!((given(&store), wait_for(&store, 1, quick)), (None, Taken::NoServer));
}

/// Who asks holds the lock for a moment. A server that came in that moment went without it, and the site stood as one without a server until the
/// next restart.
#[test]
fn a_server_gets_its_lock_while_others_ask_for_it() {
    let dir = TempDir::new("azproxy-serving");
    let store = Store::new(dir.path());
    drop(Holder::take(&store).unwrap());
    let ended = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !ended.load(std::sync::atomic::Ordering::SeqCst) {
                    let _ = held(&store);
                    std::thread::yield_now();
                }
            });
        }
        let taken = (0..100).filter(|_| Holder::take(&store).is_some()).count();
        ended.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(taken, 100);
    });
}

#[test]
fn what_a_server_gives_is_read_back_and_ends_with_it() {
    let dir = TempDir::new("azproxy-given");
    let store = Store::new(dir.path());
    assert_eq!(given(&store), None);
    let mut holder = Holder::take(&store).unwrap();
    let all = Gives { live: Some((4, [4; 32])), next: Some((6, [6; 32])), share: Some((25, [5; 32], [4; 32])) };
    for gives in [all, live(4), Gives { live: None, ..all }, Gives::default()] {
        holder.tell(gives);
        assert_eq!(given(&store), Some(gives));
    }
    holder.tell(live(4));
    drop(holder);
    assert_eq!(given(&store), None, "the words of a server that ended count for nothing");
    let mut again = Holder::take(&store).unwrap();
    again.tell(Gives::default());
    assert_eq!(given(&store), Some(Gives::default()), "nor do they stand for the next one, that has nothing live yet");
}
