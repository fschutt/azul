use super::*;

#[test]
fn a_value_opens_with_its_key_and_context_only() {
    let key = new_root_key().expect("random numbers");
    let sealed = seal(&key, "a/b/1", b"the value").expect("sealed");
    assert_eq!(open(&key, "a/b/1", &sealed).expect("opened").as_slice(), b"the value");
    assert!(!sealed.windows(9).any(|w| w == b"the value"));
    assert!(open(&key, "a/b/2", &sealed).is_err());
    let other = new_root_key().expect("random numbers");
    assert!(open(&other, "a/b/1", &sealed).is_err());
    for at in [0, 5, 30, 60, sealed.len() - 1] {
        let mut changed = sealed.clone();
        changed[at] ^= 1;
        assert!(open(&key, "a/b/1", &changed).is_err(), "byte {at}");
    }
    assert!(open(&key, "a/b/1", &sealed[..40]).is_err());
    assert!(open(&key, "a/b/1", b"").is_err());
}

#[test]
fn the_value_is_suite_3_and_the_wrapped_key_suite_4() {
    let key = new_root_key().expect("random numbers");
    let sealed = seal(&key, "c", b"v").expect("sealed");
    let record = Header::from_bytes(&sealed).expect("a header");
    assert_eq!(record.suite, SUITE_STRONG_1024);
    let wrapper = Header::from_bytes(&sealed[HEADER_BYTES + 2..]).expect("a header");
    assert_eq!(wrapper.suite, SUITE_ROOT_1024);
}
