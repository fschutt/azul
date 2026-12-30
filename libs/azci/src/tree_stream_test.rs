use std::fs;

use super::*;
use crate::{scratch::Scratch, step_read};

fn row(path: &str, what: What) -> Row {
    Row { path: path.to_string(), what }
}

fn stream(rows: &[Row], from: &Path) -> Result<Vec<u8>, NotSent> {
    let mut out = Vec::new();
    send(rows, &mut |number| step_read::file(from, &rows[number].path), &mut out).map(|()| out)
}

#[test]
fn a_tree_comes_out_as_it_went_in() {
    let bed = Scratch::for_test("tree-stream");
    let (from, to) = (bed.join("from"), bed.join("to"));
    fs::create_dir_all(from.join("bin")).unwrap();
    fs::create_dir(&to).unwrap();
    for (name, text) in [("empty", ""), ("bin/run", "#!/bin/sh\n"), ("read.me", "text")] {
        fs::write(from.join(name), text).unwrap();
    }
    let rows = [row("empty", What::File { bytes: 0 }), row("bin/run", What::Program { bytes: 10 }), row("read.me", What::File { bytes: 4 })];
    let sent = stream(&rows, &from).unwrap();
    receive(sent.as_slice(), &to, &mut |_| {}).unwrap();
    assert_eq!(fs::read(to.join("empty")).unwrap(), b"");
    assert_eq!(fs::read(to.join("bin/run")).unwrap(), b"#!/bin/sh\n");
    assert_eq!(fs::read(to.join("read.me")).unwrap(), b"text");
    #[cfg(unix)]
    for (name, mode) in [("bin/run", 0o755), ("read.me", 0o644)] {
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(to.join(name)).unwrap().permissions()) & 0o777, mode, "{name}");
    }
}

#[test]
fn a_stream_that_breaks_off_is_an_error() {
    let bed = Scratch::for_test("tree-stream-cut");
    let to = bed.join("to");
    fs::create_dir(&to).unwrap();
    fs::write(bed.join("file"), "0123456789").unwrap();
    let sent = stream(&[row("file", What::File { bytes: 10 })], &bed).unwrap();
    for cut in [0, 7, 20, sent.len() - 1] {
        assert!(receive(&sent[..cut], &to, &mut |_| {}).is_err(), "{cut}");
    }
    // the length of a list that nobody could hold
    assert!(receive(u64::MAX.to_be_bytes().as_slice(), &to, &mut |_| {}).unwrap_err().contains("more than azci reads"));
}

#[test]
fn a_file_of_another_length_than_the_list_says_is_not_sent() {
    let bed = Scratch::for_test("tree-stream-length");
    fs::write(bed.join("file"), "0123456789").unwrap();
    let why = stream(&[row("file", What::File { bytes: 9 })], &bed).unwrap_err();
    assert_eq!(why, NotSent::Source("file: the file has 10 bytes, and the list says 9".to_string()));
}

#[test]
fn a_name_that_leads_out_of_the_folder_gets_no_file() {
    let bed = Scratch::for_test("tree-stream-out");
    let to = bed.join("to");
    fs::create_dir(&to).unwrap();
    for name in ["../out", "a/../../out", ""] {
        let list = serde_json::to_vec(&[row(name, What::File { bytes: 1 })]).unwrap();
        let sent = [(list.len() as u64).to_be_bytes().as_slice(), &list, b"x"].concat();
        assert!(receive(sent.as_slice(), &to, &mut |_| {}).is_err(), "{name:?}");
    }
    assert!(!bed.join("out").exists());
}
