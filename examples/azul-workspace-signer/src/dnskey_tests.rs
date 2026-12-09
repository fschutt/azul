//! The public key records: the exact lines of the design agent's test vector, the round trip, and
//! every way a record can be wrong.

use crate::{
    dnskey::{parse, records, DnsKeyError, CHUNK, MAX_PARTS},
    rs256::{base64_encode, Algorithm, KeyError, PrivateKey},
    throwaway::{key_one, key_two},
};

/// `test_dns-records.txt` of the design agent: the three lines for the key of the test vector.
const VECTOR_LINES: [&str; 3] = [
    "p=1,a=RS256,d=MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtV2GhjmCc8p6sSs13LROVq6cQMUjPObLg3QeFbLnimrFfcpC/1sSTC6NVGsD+ed0OX/3MvWQmJG5nH+Owj2lpV1zUVvG4urpNYoAhfgUf5",
    "p=2,a=RS256,d=+F/+VaRK9CjnpiGmMHoM9Hov0mZ9E64mgUxMnT3gLycQkdgwRMdttBK44+eZVrlP8gMX8C+5zJehCYwbz8cX1VzicPo+HIGfBpAfnVDxh23zNMJEsboBrH7KDRile+iqsPWtfdjiQg4WEYYJIWWZJO",
    "p=3,a=RS256,d=hfTOtVQ3JvZoddmoY46C06gp9ABlwI1jZNxMJ2XzJGEnoewqjZrX0XXty9WX2yWlxpnkwl/UL5JZkNk12DMZPQIDAQAB",
];

fn lines() -> Vec<String> {
    VECTOR_LINES.iter().map(|l| (*l).to_string()).collect()
}

#[test]
fn the_records_of_the_test_key_are_the_lines_of_the_design_agent() {
    assert_eq!(records(&key_one().public(), Algorithm::RsaSha256).unwrap(), lines());
    for line in lines() {
        assert!(line.len() <= 255, "one TXT string is at most 255 bytes");
    }
}

#[test]
fn every_piece_is_at_most_150_characters_and_the_numbers_run_from_one() {
    let records = records(&key_two().public(), Algorithm::RsaSha256).unwrap();
    assert_eq!(records.len(), 3);
    for (n, record) in records.iter().enumerate() {
        let (head, data) = record.split_once(",d=").unwrap();
        assert_eq!(head, format!("p={},a=RS256", n + 1));
        assert!(data.len() <= CHUNK, "{record}");
    }
}

#[test]
fn the_records_read_back_to_the_key_in_any_order_with_quotes_and_without_the_algorithm() {
    let (key, algorithm) = parse(&lines()).unwrap();
    assert_eq!(key, key_one().public());
    assert_eq!(algorithm, Algorithm::RsaSha256);
    let mut reversed = lines();
    reversed.reverse();
    assert_eq!(parse(&reversed).unwrap().0, key_one().public());
    let quoted: Vec<String> = lines().iter().map(|l| format!("\"{l}\"")).collect();
    assert_eq!(parse(&quoted).unwrap().0, key_one().public());
    let without: Vec<String> = lines().iter().map(|l| l.replace(",a=RS256", "")).collect();
    assert_eq!(parse(&without).unwrap().0, key_one().public(), "the specification's default is RS256");
    let with_type: Vec<String> = lines().iter().map(|l| format!("{l},t=x509")).collect();
    assert_eq!(parse(&with_type).unwrap().0, key_one().public());
}

#[test]
fn a_provider_would_verify_a_signature_with_the_key_it_reads_from_the_records() {
    let signature = key_one().sign(b"the query").unwrap();
    let (key, _) = parse(&lines()).unwrap();
    assert!(key.verify(b"the query", &signature));
    let (other, _) = parse(&records(&key_two().public(), Algorithm::RsaSha256).unwrap()).unwrap();
    assert!(!other.verify(b"the query", &signature));
}

#[test]
fn records_that_are_not_a_whole_key_are_refused_with_the_reason() {
    assert_eq!(parse(&[]).unwrap_err(), DnsKeyError::NoRecords);
    let many: Vec<String> = (1..=MAX_PARTS + 1).map(|n| format!("p={n},a=RS256,d=AAAA")).collect();
    assert_eq!(parse(&many).unwrap_err(), DnsKeyError::TooManyParts);

    let mut twice = lines();
    twice.push(VECTOR_LINES[1].to_string());
    assert_eq!(parse(&twice).unwrap_err(), DnsKeyError::DuplicatePart { part: 2 });

    let gap = vec![VECTOR_LINES[0].to_string(), VECTOR_LINES[2].to_string()];
    assert_eq!(parse(&gap).unwrap_err(), DnsKeyError::MissingPart { part: 2 });

    let from_zero = vec!["p=0,a=RS256,d=AAAA".to_string()];
    assert_eq!(parse(&from_zero).unwrap_err(), DnsKeyError::MissingPart { part: 1 });

    let algorithm = vec!["p=1,a=RS512,d=AAAA".to_string()];
    assert_eq!(parse(&algorithm).unwrap_err(), DnsKeyError::Algorithm { name: "RS512".to_string() });

    for bad in ["", "v=spf1 -all", "p=1,a=RS256", "d=AAAA,a=RS256", "p=x,a=RS256,d=AAAA", "p=1;a=RS256;d=AAAA"] {
        assert_eq!(parse(&[bad.to_string()]).unwrap_err(), DnsKeyError::Malformed { record: 1 }, "{bad:?}");
    }
    let first_good = vec![VECTOR_LINES[0].to_string(), "p=2,a=RS256".to_string()];
    assert_eq!(parse(&first_good).unwrap_err(), DnsKeyError::Malformed { record: 2 });

    let not_base64 = vec!["p=1,a=RS256,d=!!!!".to_string()];
    assert_eq!(parse(&not_base64).unwrap_err(), DnsKeyError::Key(KeyError::Unreadable));
    let not_a_key = vec!["p=1,a=RS256,d=AAAA".to_string()];
    assert_eq!(parse(&not_a_key).unwrap_err(), DnsKeyError::Key(KeyError::Unreadable));
}

#[test]
fn a_key_of_fewer_than_2048_bits_in_dns_is_refused() {
    let small = PrivateKey::generate_any(1024).unwrap();
    let records = records(&small.public(), Algorithm::RsaSha256).unwrap();
    assert_eq!(parse(&records).unwrap_err(), DnsKeyError::Key(KeyError::TooSmall { bits: 1024 }));
}

#[test]
fn a_part_that_hides_a_comma_or_a_long_name_in_the_algorithm_is_cut_in_the_message() {
    let long = format!("p=1,a={},d=AAAA", "X".repeat(500));
    match parse(&[long]).unwrap_err() {
        DnsKeyError::Algorithm { name } => assert_eq!(name.len(), 32),
        other => panic!("{other:?}"),
    }
    let text = base64_encode(&key_one().public().to_spki_der().unwrap());
    assert!(text.len() > CHUNK * 2, "the test key needs three records");
}
