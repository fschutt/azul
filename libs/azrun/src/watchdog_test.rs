use std::net::TcpListener;
use std::sync::atomic::AtomicU32;

use super::*;
use crate::testkit::Scratch;

fn environment(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
    move |name| pairs.iter().find(|(have, _)| *have == name).map(|(_, value)| (*value).to_string())
}

#[test]
fn only_a_service_with_a_watchdog_is_watched() {
    let read = environment(&[("NOTIFY_SOCKET", "/run/systemd/notify"), ("WATCHDOG_USEC", "90000000"), ("WATCHDOG_PID", "7")]);
    assert_eq!(Watched::of(&read, 7).unwrap(), Watched { socket: "/run/systemd/notify".to_string(), every: Duration::from_secs(15) });
    assert_eq!(Watched::of(&read, 8), None, "the watchdog waits for another process");
    assert_eq!(Watched::of(&environment(&[("NOTIFY_SOCKET", "/run/systemd/notify")]), 7), None);
    assert_eq!(Watched::of(&environment(&[("WATCHDOG_USEC", "90000000")]), 7), None);
    assert_eq!(Watched::of(&environment(&[("NOTIFY_SOCKET", "/x"), ("WATCHDOG_USEC", "0")]), 7), None);
}

#[test]
fn the_word_goes_out_while_the_program_answers_and_stops_when_it_does_not() {
    let scratch = Scratch::new("watchdog");
    let path = scratch.path().join("n");
    let systemd = UnixDatagram::bind(&path).unwrap();
    systemd.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let watched = Watched { socket: path.display().to_string(), every: Duration::from_millis(20) };
    let (stop, asked) = (AtomicBool::new(false), AtomicU32::new(0));
    thread::scope(|scope| {
        scope.spawn(|| watched.run(&stop, &mut || asked.fetch_add(1, Ordering::SeqCst) < 2));
        let mut word = [0u8; 32];
        for _ in 0..2 {
            let length = systemd.recv(&mut word).unwrap();
            assert_eq!(&word[..length], b"WATCHDOG=1");
        }
        while asked.load(Ordering::SeqCst) < 6 {
            thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::SeqCst);
    });
    systemd.set_nonblocking(true).unwrap();
    assert!(systemd.recv(&mut [0u8; 32]).is_err(), "no word for the questions that got no answer");
}

#[test]
fn a_listener_that_takes_a_connection_and_does_nothing_with_it_hangs() {
    let wait = Duration::from_millis(300);
    let deaf = TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(!answers(deaf.local_addr().unwrap(), wait), "the kernel takes the connection and nobody answers");
    let closes = TcpListener::bind("0.0.0.0:0").unwrap();
    let address = closes.local_addr().unwrap();
    let thread = thread::spawn(move || drop(closes.accept().unwrap()));
    assert!(answers(address, Duration::from_secs(10)), "the end of the connection is an answer");
    thread.join().unwrap();
    // A process that another test starts at this moment has a copy of the listener until its program begins.
    assert!((0..20).any(|_| !answers(address, wait)), "nobody listens any more");
}
