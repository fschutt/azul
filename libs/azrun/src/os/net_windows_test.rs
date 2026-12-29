use std::io::{Read, Write};

use super::*;

#[test]
fn a_socket_with_a_path_carries_bytes_both_ways_and_says_who_calls() {
    let folder = std::env::temp_dir().join(format!("azos-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("one.sock");
    let listener = UnixListener::bind(&path).unwrap();
    assert!(std::fs::symlink_metadata(&path).is_ok());
    let caller = std::thread::spawn({
        let path = path.clone();
        move || {
            let mut stream = UnixStream::connect(path).unwrap();
            stream.write_all(b"question").unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        }
    });
    let (mut stream, _) = listener.accept().unwrap();
    assert_eq!(stream.peer_process().unwrap(), std::process::id());
    let mut question = String::new();
    stream.read_to_string(&mut question).unwrap();
    assert_eq!(question, "question");
    stream.write_all(b"answer").unwrap();
    drop(stream);
    assert_eq!(caller.join().unwrap(), "answer");
    drop(listener);
    assert_eq!(UnixStream::connect(&path).unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&folder).unwrap();
}

#[test]
fn a_read_ends_with_its_time() {
    let path = std::env::temp_dir().join(format!("azos-time-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    let one = UnixStream::connect(&path).unwrap();
    let _other = listener.accept().unwrap();
    one.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let kind = (&one).read(&mut [0u8; 1]).unwrap_err().kind();
    assert!(matches!(kind, io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock), "{kind:?}");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_path_that_is_too_long_is_refused() {
    assert_eq!(UnixListener::bind("x".repeat(200)).unwrap_err().kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_call_comes_from_the_chosen_port_and_two_apps_are_called_from_the_same_one() {
    let apps = [0, 0].map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
    let from = (30_208..32_000).find(|port| is_free(*port)).unwrap();
    let calls: Vec<_> = apps.iter().map(|app| (call_from(from, app.local_addr().unwrap().port(), Duration::from_secs(2)).unwrap(), app.accept().unwrap().1.port())).collect();
    assert!(calls.iter().all(|(_, seen)| *seen == from));
    assert!(!is_free(apps[0].local_addr().unwrap().port()));
    let closed = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    assert_eq!(call_from(from + 1, closed, Duration::from_secs(5)).unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
}
