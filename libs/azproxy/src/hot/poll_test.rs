use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::Instant,
};

use super::*;

fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let one = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    (one, listener.accept().unwrap().0)
}

#[test]
fn a_connection_is_named_when_something_comes_and_when_there_is_room() {
    let poll = Poll::new().unwrap();
    let (mut far, mut near) = pair();
    let mut ready = Vec::new();
    poll.add(&near, 7, For::Reading).unwrap();
    assert!(!poll.wait(Duration::from_millis(20), &mut ready).unwrap() && ready.is_empty());
    far.write_all(b"x").unwrap();
    poll.wait(Duration::from_secs(5), &mut ready).unwrap();
    assert_eq!(ready, [7]);
    // It is named again until it is read.
    poll.wait(Duration::from_secs(5), &mut ready).unwrap();
    assert_eq!(ready, [7]);
    near.read_exact(&mut [0u8; 1]).unwrap();
    poll.change(&near, 7, For::Writing).unwrap();
    poll.wait(Duration::from_secs(5), &mut ready).unwrap();
    assert_eq!(ready, [7]);
    poll.change(&near, 7, For::Reading).unwrap();
    drop(far);
    poll.wait(Duration::from_secs(5), &mut ready).unwrap();
    assert_eq!(ready, [7], "the end of the other side");
    poll.remove(&near);
    poll.wait(Duration::from_millis(20), &mut ready).unwrap();
    assert!(ready.is_empty());
}

#[test]
fn a_bell_from_another_thread_ends_the_wait_once() {
    let poll = Poll::new().unwrap();
    let bell = poll.bell().unwrap();
    let other = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        ring(&bell);
        ring(&bell);
    });
    let (began, mut ready) = (Instant::now(), Vec::new());
    assert!(poll.wait(Duration::from_secs(20), &mut ready).unwrap() && ready.is_empty());
    assert!(began.elapsed() < Duration::from_secs(10));
    other.join().unwrap();
    // Two rings are one or two ends of a wait, and then it is still.
    let _ = poll.wait(Duration::from_millis(20), &mut ready).unwrap();
    assert!(!poll.wait(Duration::from_millis(20), &mut ready).unwrap());
}
