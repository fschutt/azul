use super::*;

#[test]
fn a_mac_says_who_is_at_the_other_end_and_who_started_it() {
    let (one, _other) = UnixStream::pair().unwrap();
    let own = std::process::id();
    assert_eq!(peer(&one), Some(Peer { user: rustix::process::getuid().as_raw(), number: own }));
    assert_eq!(parent(own), Some(std::os::unix::process::parent_id()));
    let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
    assert_eq!(parent(child.id()), Some(own));
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(parent(child.id()), None);
}

#[test]
fn a_mac_gives_the_words_of_a_program_to_its_own_user_only() {
    let own = words_of(std::process::id()).unwrap();
    let first = std::env::args().next().unwrap();
    assert!(own.windows(first.len()).any(|part| part == first.as_bytes()));
    // The first process of the machine belongs to root.
    assert!(rustix::process::getuid().is_root() || words_of(1).is_none());
}

/// The tests are signed by the linker, without the flag.
#[test]
fn a_program_that_is_signed_without_the_flag_says_so() {
    assert_eq!(restricted(), Some(false));
}
