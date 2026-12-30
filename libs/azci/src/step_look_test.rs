use std::fs;

use super::*;
use crate::{file_worker::Worker, scratch::Scratch};

/// The folder of a job with an output, and a home beside it.
fn bed(name: &str) -> Scratch {
    let bed = Scratch::for_test(&format!("look-{name}"));
    for folder in ["work/out/deep", "home"] {
        fs::create_dir_all(bed.join(folder)).unwrap();
    }
    for (file, text) in [("work/a.txt", "a"), ("work/out/b.txt", "bb"), ("work/out/deep/c.txt", "ccc"), ("home/key", "of the person")] {
        fs::write(bed.join(file), text).unwrap();
    }
    bed
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

#[test]
fn each_name_gets_an_answer_in_its_place() {
    let bed = bed("each");
    let names = words(&["out/b.txt", "out", "gone", "a.txt"]);
    let found = Worker::locked().look(&bed.join("work"), &names, Digest::Sha384, 3).unwrap();
    let digest = crate::replicate::sha384_of(&bed.join("work/a.txt")).unwrap();
    assert!(matches!(found[..], [What::File { bytes: 2, .. }, What::Folder, What::Nothing, What::File { bytes: 1, digest: ref of_a, .. }] if *of_a == digest), "{found:?}");
    assert_eq!(Worker::locked().look(&bed.join("work"), &[], Digest::Sha384, 0), Ok(Vec::new()));
}

/// Example: a job makes `out/home -> ../../home`. Neither the key of a cache nor the list for another machine says what is in the home.
#[cfg(unix)]
#[test]
fn a_link_is_told_and_never_followed() {
    let bed = bed("link");
    let work = bed.join("work");
    std::os::unix::fs::symlink("../../home", work.join("out/home")).unwrap();
    let why = Worker::locked().look(&work, &words(&["out/home/key"]), Digest::OfSource, 100).unwrap_err();
    assert!(why.contains("is a link"), "{why}");
    let mut found = Worker::locked().walk(&work, &words(&["out"]), Digest::OfContent, 10, 100).unwrap();
    found.sort_by(|one, other| one.path.cmp(&other.path));
    let paths: Vec<&str> = found.iter().map(|one| one.path.as_str()).collect();
    assert_eq!(paths, ["out/b.txt", "out/deep/c.txt", "out/home"]);
    assert!(matches!(&found[2].what, What::Link { target, .. } if target == "../../home"), "{found:?}");
    assert!(Worker::locked().texts(&work, &words(&["out/home/key"]), 100).unwrap_err().contains("is a link"));
}

#[test]
fn a_walk_has_an_end() {
    let bed = bed("end");
    let walk = |most: usize, bytes: u64| Worker::locked().walk(&bed.join("work"), &words(&["a.txt", "out"]), Digest::OfContent, most, bytes);
    assert_eq!(walk(3, 6).unwrap().len(), 3);
    assert!(walk(2, 6).unwrap_err().contains("more than 2 files"));
    assert!(walk(3, 5).unwrap_err().contains("more than 5 B"));
}

/// Example: a job leaves a file of 1 TB that takes no room on the disk. The answer comes before one byte of it is read, or this test would run for an hour.
#[test]
fn a_file_over_the_limit_is_not_read() {
    let bed = bed("sparse");
    let work = bed.join("work");
    fs::File::create(work.join("out/huge")).unwrap().set_len(1 << 40).unwrap();
    let why = Worker::locked().look(&work, &words(&["a.txt", "out/huge"]), Digest::Sha384, 1 << 30).unwrap_err();
    assert!(why.contains("out/huge") && why.contains("more than 1.0 GiB"), "{why}");
    assert!(Worker::locked().walk(&work, &words(&["out"]), Digest::OfContent, 10, 1 << 30).unwrap_err().contains("out/huge"));
    // the limit is for all files together
    assert!(Worker::locked().look(&work, &words(&["a.txt", "out/b.txt"]), Digest::Sha384, 2).unwrap_err().contains("out/b.txt"));
}

#[test]
fn the_first_file_with_a_secret_is_named() {
    let bed = bed("secret");
    let work = bed.join("work");
    // across the edge of two reads
    let mut long = vec![b'a'; PIECE - 5];
    long.extend_from_slice(b"s3cr3t-value");
    fs::write(work.join("out/deep/long"), &long).unwrap();
    let files = words(&["a.txt", "out/b.txt", "out/deep/long"]);
    let first = |values: &[&str]| Worker::locked().first_with(&work, &files, &words(values)).unwrap();
    assert_eq!(first(&["not there", "s3cr3t-value"]), Some(2));
    assert_eq!(first(&["bb", "s3cr3t-value"]), Some(1));
    assert_eq!(first(&["not there"]), None);
    assert_eq!(first(&[""]), None, "an empty secret is in no file");
}

#[test]
fn texts_come_whole_and_not_over_the_limit() {
    let bed = bed("texts");
    let work = bed.join("work");
    let names = words(&["out/deep/c.txt", "a.txt"]);
    assert_eq!(Worker::locked().texts(&work, &names, 3), Ok(words(&["ccc", "a"])));
    assert!(Worker::locked().texts(&work, &names, 2).unwrap_err().contains("out/deep/c.txt: 3 bytes"));
    assert!(Worker::locked().texts(&work, &words(&["gone"]), 3).unwrap_err().contains("gone is not there"));
}

/// The digest becomes a part of a key and of a name, so a process that somebody has taken over cannot put a text of its own there.
#[test]
fn a_digest_is_only_letters_and_digits() {
    let of = |digest: &str| What::File { bytes: 1, mode: 0o644, digest: digest.to_string() }.is_plain();
    assert!(of("sha384:00ff") && of("3-00ff"));
    for bad in ["", "../../home", "a b", "a\nb", &"a".repeat(MOST_DIGEST + 1)] {
        assert!(!of(bad), "{bad:?}");
    }
}
