use super::*;

#[test]
fn the_ovh_signature_is_dollar_one_dollar_and_the_sha1_hex_of_the_joined_parts() {
    // the digests were made with Python's hashlib over the same text
    let body = "{\"fieldType\":\"TXT\"}";
    assert_eq!(
        ovh_request_signature("appsecret", "consumerkey", "POST", "https://eu.api.ovh.com/1.0/domain/zone/example.org/record", body, 1_700_000_000),
        "$1$51272d87e1fa170d4723a0217bbc89ddac78b92d"
    );
    assert_eq!(ovh_request_signature("s", "c", "GET", "https://eu.api.ovh.com/1.0/domain/zone/example.org", "", 1_700_000_001), "$1$c122590eb27cf103ec29f381361e500dbbe201cf");
}
