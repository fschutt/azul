use super::*;
use crate::testkit::Scratch;

#[test]
fn a_full_log_takes_the_place_of_the_one_before() {
    let scratch = Scratch::new("log");
    let path = scratch.path().join("azrun.log");
    let mut log = Log::open(path.clone()).unwrap();
    log.write(b"one\n").unwrap();
    log.length = MOST_LOG;
    log.write(b"two\n").unwrap();
    log.length = MOST_LOG;
    log.write(b"three\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "three\n");
    assert_eq!(fs::read_to_string(scratch.path().join("azrun.log.1")).unwrap(), "two\n");
}
