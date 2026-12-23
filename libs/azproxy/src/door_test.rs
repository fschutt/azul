use std::io::{Read, Write};

use super::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azp-door-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn echo() -> Serve {
    Arc::new(|mut stream: UnixStream| {
        let mut word = [0u8; 4];
        if stream.read_exact(&mut word).is_ok() {
            stream.write_all(&word).unwrap();
        }
    })
}

const MOST: Most = Most { connections: 1, full: b"full" };

#[test]
fn a_door_answers_says_when_it_is_full_and_closes() {
    let socket = folder("one").join("a.sock");
    let door = Door::open(&socket, None, "try", MOST, echo()).unwrap();
    assert_eq!(fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600, "nobody else without a group");
    let mut first = UnixStream::connect(&socket).unwrap();
    // The first one holds the only place until it has written its word.
    let mut word = [0u8; 4];
    for _ in 0..200 {
        let mut second = UnixStream::connect(&socket).unwrap();
        second.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        if second.read_exact(&mut word).is_ok() {
            break;
        }
    }
    assert_eq!(&word, b"full");
    first.write_all(b"word").unwrap();
    first.read_exact(&mut word).unwrap();
    assert_eq!(&word, b"word");
    assert!(door.in_place());
    drop(door);
    assert!(!socket.exists());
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
