use azul_storage::testing::TempDir;

use super::*;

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
    holder.tell(Some(3), None);
    assert_eq!(read(&store), Some(3));
    assert_eq!(wait_for(&store, 3, quick), Taken::Answers);
    assert_eq!(wait_for(&store, 2, quick), Taken::Answers, "a newer version answers for an older one");
    holder.tell(Some(12), None);
    assert_eq!(read(&store), Some(12), "the shorter text before is gone");
    // A version whose pages are made first is not waited for.
    holder.tell(Some(12), Some(13));
    assert_eq!((read(&store), wait_for(&store, 13, Duration::from_secs(5)), wait_for(&store, 14, quick)), (Some(12), Taken::Prepares, Taken::NotYet));
    holder.tell(Some(12), None);
    // The server takes the version a moment later, while accept waits.
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        holder.tell(Some(13), None);
        holder
    });
    assert_eq!(wait_for(&store, 13, Duration::from_secs(5)), Taken::Answers);
    drop(later.join().unwrap());
    assert_eq!(wait_for(&store, 14, quick), Taken::NoServer, "the server ended: its lock is gone");
}
