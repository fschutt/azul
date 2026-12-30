use std::io::{BufReader, Read, Write};

use super::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azp-door-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn echo() -> Serve {
    Arc::new(|mut stream: UnixStream, guest: &Guest| {
        let mut word = [0u8; 4];
        if stream.read_exact(&mut word).is_ok() && guest.enter(&stream) == Entered::In {
            stream.write_all(&word).unwrap();
        }
    })
}

const MOST: Most = Most { connections: 1, full: b"full" };

#[test]
fn a_door_answers_and_closes() {
    let socket = folder("one").join("a.sock");
    let door = Door::open(&socket, None, "try", MOST, echo()).unwrap();
    assert_eq!(fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600, "nobody else without a group");
    let mut first = UnixStream::connect(&socket).unwrap();
    first.write_all(b"word").unwrap();
    let mut word = [0u8; 4];
    first.read_exact(&mut word).unwrap();
    assert_eq!(&word, b"word");
    assert!(door.in_place());
    drop(door);
    assert!(!socket.exists());
}

/// The thread of a door that is closed at once sees the end before it listens, and takes its listener with it.
#[test]
fn a_door_whose_thread_has_ended_takes_its_socket_away() {
    let socket = folder("ended").join("a.sock");
    let (listener, made) = listen(&socket, None).unwrap();
    drop(listener);
    drop(Door { socket: socket.clone(), stop: Arc::default(), made });
    assert!(!socket.exists());
}

#[test]
fn a_door_that_is_closed_right_after_it_was_opened_leaves_no_socket() {
    let socket = folder("at-once").join("a.sock");
    for round in 0..200 {
        drop(Door::open(&socket, None, "try", MOST, echo()).unwrap());
        assert!(!socket.exists(), "round {round}");
    }
}

/// Serves until the program leaves: `in` lets it in.
fn stay() -> Serve {
    Arc::new(|mut stream: UnixStream, guest: &Guest| {
        let mut word = [0u8; 2];
        while stream.read_exact(&mut word).is_ok() {
            if &word == b"in" && guest.enter(&stream) == Entered::Full {
                return;
            }
            if stream.write_all(&word).is_err() {
                return;
            }
        }
    })
}

fn say(stream: &mut UnixStream, word: &[u8; 2]) -> Vec<u8> {
    let mut answer = vec![0u8; 2];
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    // A door that closed the connection may be gone before the word arrives.
    if stream.write_all(word).is_err() || stream.read_exact(&mut answer).is_err() {
        return Vec::new();
    }
    answer
}

#[test]
fn who_is_let_in_keeps_its_place_and_of_the_others_the_oldest_goes() {
    let socket = folder("guests").join("a.sock");
    let _door = Door::open(&socket, None, "try", Most { connections: 2, full: b"no" }, stay()).unwrap();
    let call = || UnixStream::connect(&socket).unwrap();
    let mut known = call();
    assert_eq!(say(&mut known, b"in"), b"in");
    // Four strangers: two places for them, so the first two are gone.
    let mut strangers: Vec<UnixStream> = (0..4).map(|_| { let mut one = call(); assert_eq!(say(&mut one, b"hi"), b"hi"); one }).collect();
    assert!(say(&mut strangers[0], b"hi").is_empty() && say(&mut strangers[1], b"hi").is_empty());
    assert_eq!(say(&mut known, b"hi"), b"hi", "the one that is let in stays");
    assert_eq!(say(&mut strangers[2], b"in"), b"in");
    // Both places are taken now, and the next one is told.
    assert_eq!(say(&mut strangers[3], b"in"), b"no");
    drop(known);
    // Its place is free as soon as its thread has seen the end.
    let mut last = Vec::new();
    for _ in 0..500 {
        last = say(&mut call(), b"in");
        if last == b"in" {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(last, b"in");
}

#[test]
fn a_socket_that_was_left_behind_is_replaced_and_one_in_use_is_not() {
    let socket = folder("two").join("a.sock");
    drop(UnixListener::bind(&socket).unwrap());
    let door = Door::open(&socket, None, "try", MOST, echo()).unwrap();
    assert!(Door::open(&socket, None, "try", MOST, echo()).unwrap_err().contains("in use"));
    // Somebody takes the socket away and puts another one there: the door that closes leaves that one alone.
    fs::remove_file(&socket).unwrap();
    let _other = UnixListener::bind(&socket).unwrap();
    assert!(!door.in_place());
    drop(door);
    assert!(socket.exists());
}

#[test]
fn what_a_program_says_ends_at_its_end_at_the_limit_or_with_the_time() {
    let line: fn(&[u8]) -> bool = |said| said.last() == Some(&b'\n');
    let (mut far, near) = UnixStream::pair().unwrap();
    near.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let mut reader = BufReader::new(&near);
    let soon = || Instant::now() + Duration::from_secs(20);

    far.write_all(b"one\ntwo").unwrap();
    assert_eq!(hear(&mut reader, 8, soon(), line).unwrap(), Heard::Said(b"one\n".to_vec()));
    assert_eq!(reader.buffer(), b"two", "what follows stays");
    far.write_all(b" and more").unwrap();
    assert_eq!(hear(&mut reader, 8, soon(), line).unwrap(), Heard::TooLong);
    far.write_all(b"\n").unwrap();
    assert_eq!(hear(&mut reader, 8, soon(), line).unwrap(), Heard::Said(b"more\n".to_vec()));

    // The time is over although something comes.
    far.write_all(b"late\n").unwrap();
    assert_eq!(hear(&mut reader, 8, Instant::now() - Duration::from_secs(1), line).unwrap(), Heard::Gone);
    assert_eq!(hear(&mut reader, 8, soon(), line).unwrap(), Heard::Said(b"late\n".to_vec()));
    assert!(hear(&mut reader, 8, soon(), line).is_err(), "nothing comes");
    drop(far);
    assert_eq!(hear(&mut reader, 8, soon(), line).unwrap(), Heard::Gone);
}

#[test]
fn a_fault_over_one_program_costs_its_connection_and_the_door_stays_open() {
    let socket = folder("fault").join("a.sock");
    let serve: Serve = Arc::new(|mut stream: UnixStream, _: &Guest| {
        let mut word = [0u8; 2];
        stream.read_exact(&mut word).unwrap();
        assert_ne!(&word, b"no", "a fault for the test");
        stream.write_all(&word).unwrap();
    });
    let _door = Door::open(&socket, None, "try", Most { connections: 4, full: b"full" }, serve).unwrap();
    assert!(say(&mut UnixStream::connect(&socket).unwrap(), b"no").is_empty(), "it is closed");
    assert_eq!(say(&mut UnixStream::connect(&socket).unwrap(), b"ok"), b"ok");
}
