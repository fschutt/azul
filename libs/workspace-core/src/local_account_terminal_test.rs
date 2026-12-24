use std::{io::Read, os::fd::FromRawFd};

use super::*;

/// Asks at a terminal where somebody types `keys` once the question is there.
fn answers(keys: &'static [u8], patience: Duration) -> Typed {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: both numbers are written by the call, and each becomes one file
    let (mut person, terminal) = unsafe {
        assert_eq!(libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), 0);
        (File::from_raw_fd(master), File::from_raw_fd(slave))
    };
    let types = std::thread::spawn(move || {
        let mut seen = Vec::new();
        while !seen.ends_with(b"Password: ") {
            let mut byte = [0u8; 1];
            person.read_exact(&mut byte).expect("the question");
            seen.push(byte[0]);
        }
        person.write_all(keys).expect("the keys");
        person
    });
    let typed = Terminal(terminal).ask_hidden("Password: ", patience);
    drop(types.join().expect("the person"));
    typed
}

#[test]
fn a_password_comes_as_it_was_typed() {
    let long = Duration::from_secs(20);
    for (keys, password) in [(&b"right\n"[..], "right"), (b"rigth\x7f\x7fht\r", "right"), ("w\u{f6}\u{e4}\x7frt\n".as_bytes(), "w\u{f6}rt")] {
        assert!(matches!(answers(keys, long), Typed::Password(typed) if typed.as_str() == password), "{password}");
    }
}

#[test]
fn nothing_else_is_a_password() {
    let long = Duration::from_secs(20);
    for keys in [&b"\n"[..], b"abc\x03", b"\x04", b"\xff\n"] {
        assert!(matches!(answers(keys, long), Typed::Closed), "{keys:?}");
    }
    assert!(matches!(answers(b"half", Duration::from_millis(300)), Typed::NoAnswer), "nobody goes on");
}
