//! The order of versions.

use super::*;

#[test]
fn numbers_count_as_numbers_and_a_pre_release_comes_before_its_release() {
    let chain = [
        "",
        "0",
        "0.9",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
        "1.9.9",
        "1.10.0",
        "10.0.0",
    ];
    for (i, a) in chain.iter().enumerate() {
        for (j, b) in chain.iter().enumerate() {
            assert_eq!(compare(a, b), i.cmp(&j), "{a} and {b}");
        }
    }
    assert_eq!(compare("1.0.0+7", "1.0.0+8"), Ordering::Equal);
    assert!(newer("2.0.0", "1.99.99") && !newer("1.0.0", "1.0.0"));
}

#[test]
fn a_version_is_numbers_and_safe_in_a_name() {
    for right in [
        "0.3.0",
        "1.0",
        "2.0.0-rc.1",
        "1.0.0-beta",
        "1.2.3+77",
        "1.2.3+build7",
    ] {
        assert!(is_version(right), "{right}");
    }
    for wrong in [
        "",
        "3",
        "v1.0",
        "1.0/..",
        "1..0",
        "01.0",
        "1.x",
        "1.0 ",
        "latest",
        "..",
        "1.0.0-\u{e4}",
        // "p101" would come before "p99"
        "7.6.0-p101",
        "1.0.0-rc10",
        "1.0.0-beta.2a",
    ] {
        assert!(!is_version(wrong), "{wrong:?}");
    }
}
