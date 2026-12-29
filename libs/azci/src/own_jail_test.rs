use super::*;

#[test]
fn a_box_goes_without_nothing_but_what_the_owner_names() {
    assert_eq!(Without::of(""), Ok(Without::Nothing));
    assert_eq!(Without::of(" landlock"), Ok(Without::Landlock));
    for word in ["Landlock", "seccomp", "landlock,seccomp", "1", "yes"] {
        assert!(Without::of(word).is_err(), "{word}");
    }
}
