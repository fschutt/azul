use super::*;

#[test]
fn a_site_has_one_container_and_no_other_site_has_it() {
    let of = |path: &str| container(Path::new(path));
    assert_eq!(of("C:\\azrun\\run\\one\\v1"), of("C:\\azrun\\run\\one\\v2"));
    assert_ne!(of("C:\\azrun\\run\\one\\v1"), of("C:\\azrun\\run\\two\\v1"));
    assert!(of("C:\\azrun\\run\\one\\v1").len() <= 64);
}

#[test]
fn the_walls_stand_on_this_machine() {
    let scratch = crate::testkit::Scratch::new("walls");
    // the test program takes `help` for the name of a test, has none with it, and ends well
    assert_eq!(prove(scratch.path()), Ok(()));
}
