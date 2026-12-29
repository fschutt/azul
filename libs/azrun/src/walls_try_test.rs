use super::*;

#[test]
fn walls_that_do_not_hold_are_named() {
    let judge = |said: &str| judge("the sandbox of this Mac", said, &[READS_ITS_OWN, WRITES_ITS_OWN]);
    assert_eq!(judge("reads its own\nwrites its own\n"), Ok(()));
    assert_eq!(judge("reads its own\r\nwrites its own\r\n"), Ok(()));
    assert_eq!(judge("reads its own\nwrites its own\nstarts another program\n").unwrap_err(), "the sandbox of this Mac does not hold: a program behind it starts another program");
    // One that ended before its last line, and one that never began.
    assert_eq!(judge("reads its own\n").unwrap_err(), "no program works behind the sandbox of this Mac: it never writes its own");
    assert!(judge("").is_err());
}
