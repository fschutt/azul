use std::io::{Read, Write};

use super::*;
use crate::testkit::Scratch;

#[test]
fn a_port_is_a_socket_in_the_folder_of_its_version() {
    let scratch = Scratch::new("inward");
    let (one, other) = (scratch.path().join("run/site/v1"), scratch.path().join("run/site/v2"));
    let inward = Inward::open(&one).unwrap();
    let door = Listener::bind(20_005, &one).unwrap();
    let mut out = call(20_005, &folder(&one)).unwrap();
    out.write_all(b"hello").unwrap();
    let mut heard = [0; 5];
    door.accept().unwrap().read_exact(&mut heard).unwrap();
    assert_eq!(&heard, b"hello");
    assert_eq!(call(20_006, &folder(&one)).unwrap_err().kind(), std::io::ErrorKind::ConnectionRefused);
    assert_eq!(call(20_005, &folder(&other)).unwrap_err().kind(), std::io::ErrorKind::ConnectionRefused);
    // a socket whose program is gone
    drop(door);
    assert_eq!(call(20_005, &folder(&one)).unwrap_err().kind(), std::io::ErrorKind::ConnectionRefused);
    assert!(std::fs::remove_dir_all(folder(&one)).is_err(), "the folder stays while the version runs");
    drop(inward);
    assert!(!folder(&one).exists());
}
