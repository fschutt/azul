use super::*;
use crate::pki;

fn leaf(hosts: &[&str]) -> Vec<u8> {
    pki::make(hosts, pki::LONG, 1).leaf_der
}

#[test]
fn days_from_civil_known_dates() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(1969, 12, 31), -1);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    assert_eq!(days_from_civil(2020, 1, 1), 18_262);
    assert_eq!(days_from_civil(2024, 2, 29), 19_782);
    assert_eq!(days_from_civil(2049, 12, 31), 29_219);
}

#[test]
fn time_utc_century_rule() {
    assert_eq!(time(0x17, b"490101000000Z"), Some(days_from_civil(2049, 1, 1) as u64 * 86_400));
    assert_eq!(time(0x17, b"500101000000Z"), None, "1950 is before 1970, so it is not a time this reader returns");
    assert_eq!(time(0x17, b"700101000000Z"), Some(0));
}

#[test]
fn time_generalized_reads_four_digit_years() {
    assert_eq!(time(0x18, b"20200101000000Z"), Some(1_577_836_800));
    assert_eq!(time(0x18, b"21000101000000Z"), Some(days_from_civil(2100, 1, 1) as u64 * 86_400));
    assert_eq!(time(0x18, b"20200101123456Z"), Some(1_577_836_800 + 12 * 3600 + 34 * 60 + 56));
}

#[test]
fn time_refuses_what_is_not_a_date() {
    assert_eq!(time(0x17, b"20010101000000Z"), None, "a UTCTime has 13 characters");
    assert_eq!(time(0x18, b"200101010000Z"), None, "a GeneralizedTime has 15 characters");
    assert_eq!(time(0x17, b"200101000000+"), None, "no Z");
    assert_eq!(time(0x17, b"20010100000aZ"), None, "no digit");
    assert_eq!(time(0x17, b"201301000000Z"), None, "month 13");
    assert_eq!(time(0x17, b"200001000000Z"), None, "month 0");
    assert_eq!(time(0x17, b"200132000000Z"), None, "day 32");
    assert_eq!(time(0x17, b"200101240000Z"), None, "hour 24");
    assert_eq!(time(0x17, b"200101006000Z"), None, "minute 60");
    assert_eq!(time(0x17, b"200101000061Z"), None, "second 61");
    assert_eq!(time(0x04, b"200101000000Z"), None, "not a time tag");
    assert_eq!(time(0x17, b""), None);
}

#[test]
fn time_leap_second_counts_as_the_last_second() {
    assert_eq!(time(0x17, b"200101000060Z"), time(0x17, b"200101000059Z"));
}

#[test]
fn the_test_writer_and_the_reader_agree_on_dates() {
    for seconds in [0u64, 1, 86_399, 86_400, 951_782_400, 1_577_836_800, 1_709_164_800, 2_000_000_000, 2_524_521_599] {
        let encoded = pki::utc_time(seconds);
        assert_eq!(encoded[0], 0x17);
        let (_, content, _) = element(&encoded).unwrap();
        assert_eq!(time(0x17, content), Some(seconds), "{seconds}");
    }
}

#[test]
fn element_reads_short_and_long_lengths() {
    assert_eq!(element(&[0x04, 0x02, 1, 2, 9]), Some((0x04, &[1u8, 2][..], &[9u8][..])));
    let mut long = vec![0x04, 0x81, 200];
    long.extend(vec![7u8; 200]);
    assert_eq!(element(&long).map(|(tag, content, rest)| (tag, content.len(), rest.len())), Some((0x04, 200, 0)));
    let mut longer = vec![0x04, 0x82, 0x01, 0x00];
    longer.extend(vec![7u8; 256]);
    assert_eq!(element(&longer).map(|(_, content, _)| content.len()), Some(256));
}

#[test]
fn element_refuses_what_it_does_not_read() {
    assert_eq!(element(&[]), None);
    assert_eq!(element(&[0x04]), None, "no length");
    assert_eq!(element(&[0x04, 0x05, 1, 2]), None, "length past the end");
    assert_eq!(element(&[0x04, 0x80]), None, "indefinite length");
    assert_eq!(element(&[0x04, 0x85, 0, 0, 0, 0, 1, 1]), None, "five length bytes");
    assert_eq!(element(&[0x04, 0x82, 0x01]), None, "length bytes cut off");
    assert_eq!(element(&[0x1f, 0x01, 0x00]), None, "a tag of more than one byte");
    assert_eq!(element(&[0x04, 0x84, 0xff, 0xff, 0xff, 0xff, 1]), None, "a length of 4 GiB does not overflow");
}

#[test]
fn facts_of_a_certificate() {
    let facts = facts(&leaf(&["Example.test", "www.example.test"])).unwrap();
    assert_eq!(facts.not_before, 1_577_836_800);
    assert_eq!(facts.not_after, 2_524_521_600);
    assert_eq!(facts.names, vec!["example.test".to_string(), "www.example.test".to_string()]);
    assert_eq!(facts.public_key, azul_crypto::compat::ed25519_from_seed(&[2u8; 32]).public().to_vec(), "the server key of make(.., 1) is the key of seed 2");
}

#[test]
fn facts_of_an_authority_has_no_names() {
    let facts = facts(&pki::make(&["a.test"], pki::LONG, 1).ca_der).unwrap();
    assert!(facts.names.is_empty());
    assert_eq!(facts.not_after, 2_524_521_600);
}

#[test]
fn facts_of_a_certificate_of_other_keys() {
    let pki = pki::make(&["a.test"], pki::LONG, 3);
    assert_eq!(facts(&pki.leaf_der).unwrap().names, vec!["a.test".to_string()]);
}

#[test]
fn facts_caps_the_names() {
    let hosts: Vec<String> = (0..MAX_NAMES + 50).map(|n| format!("h{n}.test")).collect();
    let refs: Vec<&str> = hosts.iter().map(String::as_str).collect();
    let facts = facts(&leaf(&refs)).unwrap();
    assert_eq!(facts.names.len(), MAX_NAMES);
    assert_eq!(facts.names[0], "h0.test");
}

#[test]
fn facts_never_panics_on_a_cut_certificate() {
    let der = leaf(&["a.test"]);
    for cut in 0..der.len() {
        assert_eq!(facts(&der[..cut]), None, "cut at {cut}");
    }
}

#[test]
fn facts_never_panics_on_a_changed_certificate() {
    let der = leaf(&["a.test"]);
    for at in 0..der.len() {
        for value in [0u8, 0x30, 0x80, 0xff] {
            let mut changed = der.clone();
            changed[at] = value;
            let _ = facts(&changed);
        }
    }
}

#[test]
fn facts_refuses_garbage() {
    assert_eq!(facts(b""), None);
    assert_eq!(facts(b"not a certificate"), None);
    assert_eq!(facts(&[0x30, 0x00]), None);
    assert_eq!(facts(&[0x30, 0x03, 0x30, 0x01, 0x00]), None);
    assert_eq!(facts(&vec![0u8; 4096]), None);
}

#[test]
fn dns_names_skips_other_kinds_and_bad_characters() {
    let value = pki::sequence(&[pki::element(0x82, b"A.test"), pki::element(0x81, b"mail@a.test"), pki::element(0x82, b"b c.test"), pki::element(0x82, b""), pki::element(0x87, &[1, 2, 3, 4])]);
    assert_eq!(dns_names(&value), vec!["a.test".to_string()]);
    assert!(dns_names(b"").is_empty());
}

#[test]
fn the_serial_and_the_authority_key_of_a_certificate_are_read_for_the_renewal_identifier() {
    let found = facts(&pki::make(&["a.test"], pki::LONG, 7).leaf_der).unwrap();
    assert_eq!(found.serial, vec![2], "the serial of the test leaf: the content octets of the INTEGER, as they are");
    assert_eq!(found.authority_key, Some(pki::authority_key_of(7)));
    assert!(!found.self_issued);
    let ca = facts(&pki::make(&["a.test"], pki::LONG, 7).ca_der).unwrap();
    assert_eq!(ca.authority_key, None, "the test authority has no authorityKeyIdentifier");
    assert!(ca.self_issued, "the authority names itself as its issuer");
}

#[test]
fn a_time_is_written_for_the_person_and_read_from_rfc_3339() {
    assert_eq!(utc_text(0), "1970-01-01 00:00 UTC");
    assert_eq!(utc_text(1_767_225_600), "2026-01-01 00:00 UTC");
    assert_eq!(utc_text(1_770_031_200), "2026-02-02 11:20 UTC");
    assert_eq!(utc_time(1_770_031_205).as_deref(), Some("260202112005Z"));
    assert_eq!((utc_time(2_524_607_999).as_deref(), utc_time(2_524_608_000)), (Some("491231235959Z"), None), "a UTCTime ends with the year 2049");
    assert_eq!(rfc3339("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(rfc3339("2026-01-01T00:00:00Z"), Some(1_767_225_600));
    assert_eq!(rfc3339("2026-01-01T00:00:00.123456Z"), Some(1_767_225_600));
    assert_eq!(rfc3339("2026-01-01T01:00:00+01:00"), Some(1_767_225_600));
    assert_eq!(rfc3339("2025-12-31T23:30:00-00:30"), Some(1_767_225_600));
    for bad in ["", "2026-01-01", "2026-13-01T00:00:00Z", "2026-01-32T00:00:00Z", "2026-01-01T24:00:00Z", "2026-01-01T00:00:00", "2026-01-01T00:00:00+0100", "2026-01-01T00:00:00.Z", "20x6-01-01T00:00:00Z", "2026-01-01T00:00:00Zjunk"] {
        assert_eq!(rfc3339(bad), None, "{bad:?}");
    }
}
