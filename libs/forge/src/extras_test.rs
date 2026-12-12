//! The rules the other actions share: queries are refused, never cut; a release is checked before
//! it is sent; a number is read from the end of an API address.

use super::*;

#[test]
fn a_query_is_required_and_capped_never_cut() {
    assert!(check_query("retry budget").is_ok());
    assert!(check_query("   ").is_err());
    assert!(check_query(&"x".repeat(MAX_QUERY)).is_ok());
    assert!(matches!(check_query(&"x".repeat(MAX_QUERY + 1)), Err(ForgeError::Limit(_))));
    assert!(check_query("a\u{0}b").is_err());
}

#[test]
fn the_number_at_the_end_of_an_api_address() {
    assert_eq!(number_in_url("https://api.github.com/repos/acme/api/issues/412"), Some(412));
    assert_eq!(number_in_url("https://api.github.com/repos/acme/api/pulls/7?x=1"), Some(7));
    assert_eq!(number_in_url("https://api.github.com/repos/acme/api/commits/abc123"), None);
    assert_eq!(number_in_url(""), None);
}

#[test]
fn a_release_needs_a_clean_tag_and_keeps_its_texts_in_bounds() {
    let release = NewRelease { tag: String::from("v1.2.0"), ..NewRelease::default() };
    assert!(release.validate().is_ok());
    for bad in ["", "v 1", "a..b", "/v1"] {
        assert!(NewRelease { tag: bad.to_string(), ..NewRelease::default() }.validate().is_err(), "{bad:?}");
    }
    let long_name = NewRelease { name: "x".repeat(MAX_WRITE_TITLE + 1), ..release.clone() };
    assert!(long_name.validate().is_err());
    let long_body = NewRelease { body: "x".repeat(MAX_WRITE_BODY + 1), ..release.clone() };
    assert!(long_body.validate().is_err());
    let by_sha = NewRelease { target: Some(String::from("a1b2c3d")), ..release.clone() };
    assert!(by_sha.validate().is_ok());
    let by_branch = NewRelease { target: Some(String::from("release/1.2")), ..release.clone() };
    assert!(by_branch.validate().is_ok());
    let bad_target = NewRelease { target: Some(String::from("a b")), ..release };
    assert!(bad_target.validate().is_err());
}
