use super::*;
use crate::{sigv4::sha256_hex, time};

const DAY: u64 = 86_400;
const HALF_A_YEAR: u64 = 183 * DAY;

/// The bytes of the one certificate in `pem`.
fn der(pem: &str) -> Vec<u8> {
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let digit = |c: u8| match c {
        b'A'..=b'Z' => u32::from(c - b'A'),
        b'a'..=b'z' => u32::from(c - b'a') + 26,
        b'0'..=b'9' => u32::from(c - b'0') + 52,
        b'+' => 62,
        b'/' => 63,
        other => panic!("{other} in a certificate"),
    };
    let mut out = Vec::new();
    for four in body.trim_end_matches('=').as_bytes().chunks(4) {
        let bits = four.iter().fold(0, |bits, c| bits << 6 | digit(*c)) << (6 * (4 - four.len()));
        out.extend_from_slice(&bits.to_be_bytes()[1..four.len()]);
    }
    out
}

/// One DER element at the start of `at`: its tag, its content, what follows it.
fn element(at: &[u8]) -> (u8, &[u8], &[u8]) {
    let (head, len) = match at[1] {
        short @ 0..=0x7f => (2, usize::from(short)),
        long => {
            let n = usize::from(long & 0x7f);
            (
                2 + n,
                at[2..2 + n]
                    .iter()
                    .fold(0, |len, b| len << 8 | usize::from(*b)),
            )
        }
    };
    (at[0], &at[head..head + len], &at[head + len..])
}

/// The last moment of a certificate (`notAfter`), seconds since 1970. The fields before it: an optional version, the
/// serial, the algorithm, the issuer, the validity.
fn ends(der: &[u8]) -> u64 {
    let (_, certificate, _) = element(der);
    let (_, mut fields, _) = element(certificate);
    if fields[0] == 0xa0 {
        fields = element(fields).2;
    }
    for _ in 0..3 {
        fields = element(fields).2;
    }
    let (_, validity, _) = element(fields);
    let (tag, text, _) = element(element(validity).2);
    let text = std::str::from_utf8(text).unwrap();
    // 0x17 is a year of two digits (1950 to 2049), 0x18 one of four.
    let text = if tag == 0x17 {
        format!("20{text}")
    } else {
        text.to_string()
    };
    let iso = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &text[..4],
        &text[4..6],
        &text[6..8],
        &text[8..10],
        &text[10..12],
        &text[12..14]
    );
    time::parse_iso8601(&iso).unwrap()
}

/// Whether a root that ends at `end` is too near its end at `now`.
fn ends_too_soon(end: u64, now: u64) -> bool {
    end < now + HALF_A_YEAR
}

/// Each PEM is one certificate, the one its entry names, and holds for another half a year. RED is the time to act, not a
/// broken test: see "How the list changes" in the module.
#[test]
fn every_root_is_what_its_entry_says_and_lasts() {
    let now = time::now_unix();
    for root in &AZLIN_ROOTS {
        assert_eq!(
            root.pem.matches("-----BEGIN CERTIFICATE-----").count(),
            1,
            "{}",
            root.name
        );
        let der = der(root.pem);
        assert_eq!(sha256_hex(&der), root.sha256, "{}", root.name);
        let end = ends(&der);
        let last_day = time::parse_iso8601(&format!("{}T00:00:00Z", root.ends)).unwrap();
        assert!(
            (last_day..last_day + DAY).contains(&end),
            "{}: it ends on another day than {}",
            root.name,
            root.ends
        );
        assert!(
            !ends_too_soon(end, now),
            "{} ends on {}: add its successor now",
            root.name,
            root.ends
        );
        assert!(
            root.source.contains("://") && root.seen >= "2026-12-22",
            "{}",
            root.name
        );
    }
    let end = 1_000 * DAY;
    assert!(ends_too_soon(end, end - HALF_A_YEAR + 1) && !ends_too_soon(end, end - HALF_A_YEAR));
}

#[test]
fn the_two_authorities_of_our_hosts_are_there_and_no_root_twice() {
    let mut authorities: Vec<&str> = AZLIN_ROOTS.iter().map(|root| root.authority).collect();
    authorities.dedup();
    assert_eq!(
        authorities,
        ["Let's Encrypt", "Google Trust Services"]
    );
    let mut pins: Vec<&str> = AZLIN_ROOTS.iter().map(|root| root.sha256).collect();
    pins.sort_unstable();
    pins.dedup();
    assert_eq!(pins.len(), AZLIN_ROOTS.len());
    assert_eq!(AZLIN_ROOT_PEMS.len(), AZLIN_ROOTS.len());
    assert!(AZLIN_ROOT_PEMS
        .iter()
        .zip(&AZLIN_ROOTS)
        .all(|(pem, root)| *pem == root.pem));
}
