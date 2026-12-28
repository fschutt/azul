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
