//! How Chrome is started, and how its answers are read from the pipe.

use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use azlin_run_program::Stream;

use super::{own_folder, refusal, words, Answers, ONTO_3_AND_4};

const LONG: Duration = Duration::from_secs(60);

#[test]
fn chrome_keeps_its_sandbox_and_opens_no_port() {
    let all = words(Path::new("/tmp/profile"), &["--dump-dom"]);
    assert!(all.contains(&"--headless".to_string()), "{all:?}");
    assert!(all.contains(&"--user-data-dir=/tmp/profile".to_string()));
    assert_eq!(all.last().map(String::as_str), Some("--dump-dom"));
    for file in [
        include_str!("chrome.rs"),
        include_str!("mod.rs"),
        include_str!("autodebug.rs"),
    ] {
        assert!(
            !file.contains("\"--no-sandbox"),
            "a start without the sandbox"
        );
        assert!(
            !file.contains("--remote-debugging-port"),
            "a start with a port"
        );
    }
}

#[test]
fn the_pipes_are_moved_before_the_usual_places_are_closed() {
    let place = |text: &str| ONTO_3_AND_4.find(text).unwrap();
    assert!(place("3<&0") < place("</dev/null"));
    assert!(place("4>&1") < place(">/dev/null"));
}

#[test]
fn the_folder_is_new_each_time_and_goes_away() {
    let temp = tempfile::tempdir().unwrap();
    let one = own_folder(temp.path()).unwrap();
    let two = own_folder(temp.path()).unwrap();
    assert_ne!(one.path(), two.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(one.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "others can open it: {mode:o}");
    }
    let path = one.path().to_path_buf();
    drop(one);
    assert!(!path.exists());
}

#[test]
fn answers_come_in_pieces_and_several_at_once() {
    let (tell, pieces) = mpsc::channel();
    for piece in ["{\"id\"", ":1}\0{\"id\":2}\0{\"i", "d\":3}\0"] {
        tell.send((Stream::Out, piece.as_bytes().to_vec())).unwrap();
    }
    let mut answers = Answers::new(pieces);
    for id in 1..=3 {
        assert_eq!(answers.next(LONG).unwrap().unwrap()["id"], id);
    }
}

#[test]
fn a_message_between_two_pieces_is_no_part_of_the_answer() {
    let (tell, pieces) = mpsc::channel();
    tell.send((Stream::Out, b"{\"id\":".to_vec())).unwrap();
    tell.send((Stream::Err, b"[1229/ERROR] no bus\n".to_vec()))
        .unwrap();
    tell.send((Stream::Out, b"7}\0".to_vec())).unwrap();
    assert_eq!(Answers::new(pieces).next(LONG).unwrap().unwrap()["id"], 7);
}

#[test]
fn a_chrome_that_says_nothing_is_no_error() {
    let (_tell, pieces) = mpsc::channel();
    let began = Instant::now();
    assert_eq!(
        Answers::new(pieces).next(Duration::from_millis(50)),
        Ok(None)
    );
    assert!(began.elapsed() < LONG);
}

#[test]
fn a_chrome_that_ends_is_told_with_its_last_words() {
    let (tell, pieces) = mpsc::channel();
    tell.send((
        Stream::Err,
        b"libnss3.so: cannot open shared object file\n".to_vec(),
    ))
    .unwrap();
    drop(tell);
    let said = Answers::new(pieces).next(LONG).unwrap_err();
    assert!(said.contains("libnss3.so"), "{said}");
    assert!(!said.contains("sandbox"), "{said}");
}

#[test]
fn an_answer_that_is_no_json_is_an_error() {
    let (tell, pieces) = mpsc::channel();
    tell.send((Stream::Out, b"hello\0".to_vec())).unwrap();
    assert!(Answers::new(pieces).next(LONG).is_err());
}

#[test]
fn a_machine_without_a_sandbox_is_told_the_way_out() {
    for said in [
        "[0101/FATAL:zygote_host_impl_linux.cc(128)] No usable sandbox! If you are running on Ubuntu 23.10+",
        "Running as root without --no-sandbox is not supported.",
    ] {
        let told = refusal("ended with the code 1", said);
        assert!(told.contains("Do not start it as root"), "{told}");
    }
}
