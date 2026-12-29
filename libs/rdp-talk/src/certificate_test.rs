use super::*;

#[test]
fn a_certificate_goes_over_a_line_and_keeps_its_fingerprint() {
    let certificate = Certificate::new(b"abc".to_vec(), 1, 2).unwrap();
    // SHA-256 of "abc" (FIPS 180-4)
    assert!(certificate.fingerprint().starts_with("BA78 16BF 8F01 CFEA "), "{}", certificate.fingerprint());
    assert_eq!(certificate.fingerprint().len(), 16 * 5 - 1);
    let line = serde_json::to_string(&certificate).unwrap();
    assert_eq!(line, r#"{"der":"YWJj","not_before":1,"not_after":2}"#);
    assert_eq!(serde_json::from_str::<Certificate>(&line).unwrap(), certificate);
}

#[test]
fn an_empty_or_a_huge_certificate_is_none() {
    assert_eq!(Certificate::new(Vec::new(), 0, 0), None);
    assert!(Certificate::new(vec![0; MOST_CERTIFICATE], 0, 0).is_some());
    assert_eq!(Certificate::new(vec![0; MOST_CERTIFICATE + 1], 0, 0), None);
    let huge = format!(r#"{{"der":"{}","not_before":0,"not_after":0}}"#, STANDARD.encode(vec![0; MOST_CERTIFICATE + 1]));
    for line in [r#"{"der":"","not_before":0,"not_after":0}"#, r#"{"der":"%%","not_before":0,"not_after":0}"#, r#"{"der":"YWJj","not_before":0,"not_after":0,"more":1}"#, &huge] {
        assert!(serde_json::from_str::<Certificate>(line).is_err(), "{}", &line[..40]);
    }
}
