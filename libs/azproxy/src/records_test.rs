use azul_crypto::rng::OsRng;

use super::*;

const PROXY: &str = "00112233445566778899aabbccddeeff";

fn page(seq: u64, host: &str, state: PageState) -> Record {
    Record { proxy: PROXY.to_string(), seq, issued: 1_800_000_000, body: Body::Page { host: host.to_string(), state } }
}

fn limits(seq: u64) -> Record {
    Record { proxy: PROXY.to_string(), seq, issued: 1_800_000_000, body: Body::Proxy { limits: vec![("poll-seconds".to_string(), 30), ("sites".to_string(), 4)] } }
}

fn keys() -> (VerifyKeys, SigningKeys) {
    generate_control_key(&mut OsRng).unwrap()
}

#[test]
fn a_record_is_one_line_and_reads_back_as_it_was_made() {
    for record in [page(7, "pages.example.org", PageState::Removed), page(1, "a.b", PageState::Live), page(2, "a.b", PageState::Paused), limits(3)] {
        let line = record.to_line();
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(Record::from_line(&line).unwrap(), record);
    }
    assert_eq!(
        page(7, "pages.example.org", PageState::Removed).to_line(),
        format!("{{\"v\":1,\"kind\":\"page\",\"proxy\":\"{PROXY}\",\"seq\":7,\"issued\":1800000000,\"host\":\"pages.example.org\",\"state\":\"removed\"}}"),
        "the bytes of a record are fixed: they are what is signed"
    );
}

#[test]
fn a_record_that_is_not_exactly_a_record_is_refused_with_its_reason() {
    let good = page(7, "pages.example.org", PageState::Removed).to_line();
    let cases = [
        (good.replace("\"v\":1", "\"v\":2"), "record-unsupported"),
        (good.replace("\"kind\":\"page\"", "\"kind\":\"keys\""), "record-unsupported"),
        (good.replace(",\"state\":\"removed\"", ""), "record-malformed"),
        (good.replace("\"state\":\"removed\"", "\"state\":\"gone\""), "record-malformed"),
        (good.replace("pages.example.org", "Pages.Example.org"), "record-malformed"),
        (good.replace(PROXY, "00112233"), "record-malformed"),
        (good.replace(PROXY, "00112233445566778899AABBCCDDEEFF"), "record-malformed"),
        (good.replace("\"seq\":7", "\"seq\":\"7\""), "record-malformed"),
        (good.replace("\"seq\":7", "\"seq\":-7"), "record-malformed"),
        (good.replace("}", ",\"extra\":1}"), "record-malformed"),
        (good.replace("\"seq\":7,", "\"seq\":7,\"seq\":8,"), "record-malformed"),
        (format!("{good} "), "record-malformed"),
        (good.replace("\"kind\":\"page\",\"proxy\"", "\"proxy\""), "record-malformed"),
        (String::from("[1]"), "record-malformed"),
        (String::from("not json"), "record-malformed"),
        ("x".repeat(MAX_RECORD_BYTES + 1), "record-too-large"),
    ];
    for (line, code) in cases {
        let refusal = Record::from_line(&line).unwrap_err();
        assert_eq!(refusal.code, code, "{line}: {refusal}");
    }
    let settings = limits(1).to_line();
    for (line, code) in [
        (settings.replace("\"sites\":4", "\"sites\":\"4\""), "record-malformed"),
        (settings.replace("\"sites\":4", "\"poll-seconds\":4"), "record-malformed"),
        (settings.replace("\"limits\"", "\"settings\""), "record-malformed"),
        (settings.replace(",\"limits\":{\"poll-seconds\":30,\"sites\":4}", ",\"host\":\"a.b\""), "record-malformed"),
    ] {
        assert_eq!(Record::from_line(&line).unwrap_err().code, code, "{line}");
    }
    let many: Vec<(String, u64)> = (0..=MAX_SETTINGS).map(|number| (format!("s{number}"), 1)).collect();
    let line = Record { body: Body::Proxy { limits: many }, ..limits(1) }.to_line();
    assert_eq!(Record::from_line(&line).unwrap_err().code, "record-malformed");
}

#[test]
fn every_page_has_its_own_counter() {
    assert_eq!(page(1, "a.example.org", PageState::Removed).counter(), "page:a.example.org");
    assert_eq!(page(1, "b.example.org", PageState::Removed).counter(), "page:b.example.org");
    assert_eq!(limits(1).counter(), "proxy");
}

#[test]
fn a_record_signed_by_the_owner_opens_and_nothing_else_does() {
    let (owner, secret) = keys();
    let record = page(7, "pages.example.org", PageState::Removed);
    let entry = sign(&secret, &record, 1_800_000_000, &mut OsRng).unwrap();
    assert_eq!(open(&owner, 1_800_000_000, &entry).unwrap(), record);
    // One changed byte of the record.
    let changed = Entry { line: entry.line.replace("\"seq\":7", "\"seq\":8"), ..entry.clone() };
    assert_eq!(open(&owner, 1_800_000_000, &changed).unwrap_err().code, "record-signature");
    // Another owner's key.
    let (other, _) = keys();
    assert_eq!(open(&other, 1_800_000_000, &entry).unwrap_err().code, "record-signature");
    // A signature of another thing: the same key signs a record under another domain, which is no record.
    let line = record.to_line();
    let foreign = azul_crypto::sig::sign(&azul_crypto::Policy::strongest().at(1_800_000_000), &secret, "something-else", line.as_bytes(), &mut OsRng).unwrap();
    let wrong_domain = Entry { line, signature: hex(&foreign.to_bytes()) };
    assert_eq!(open(&owner, 1_800_000_000, &wrong_domain).unwrap_err().code, "record-signature");
    // A signature that is none.
    let zeros = "00".repeat(200);
    for signature in ["", "zz", "abc", &entry.signature[..40], zeros.as_str()] {
        let broken = Entry { signature: signature.to_string(), ..entry.clone() };
        assert_eq!(open(&owner, 1_800_000_000, &broken).unwrap_err().code, "record-signature", "{signature}");
    }
    // A good signature over a line that is no record is a refusal of the line, not a crash.
    let nonsense = sign_line_for_test(&secret, "not a record");
    assert_eq!(open(&owner, 1_800_000_000, &nonsense).unwrap_err().code, "record-malformed");
}

fn sign_line_for_test(secret: &SigningKeys, line: &str) -> Entry {
    let set = azul_crypto::sig::sign(&azul_crypto::Policy::strongest().at(1_800_000_000), secret, DOMAIN, line.as_bytes(), &mut OsRng).unwrap();
    Entry { line: line.to_string(), signature: hex(&set.to_bytes()) }
}

#[test]
fn a_bundle_is_the_records_each_with_its_signature_and_reads_back() {
    let (_, secret) = keys();
    let entries: Vec<Entry> = [page(1, "a.example.org", PageState::Removed), limits(1)].iter().map(|record| sign(&secret, record, 1_800_000_000, &mut OsRng).unwrap()).collect();
    let text = bundle_text(&entries);
    assert!(text.starts_with("azproxy-records 1\n{\"v\":1,"));
    assert_eq!(parse_bundle(&text).unwrap(), entries);
    assert_eq!(parse_bundle("azproxy-records 1\n").unwrap(), []);
}

#[test]
fn a_bundle_that_is_not_one_is_refused_before_any_signature_is_looked_at() {
    let line = page(1, "a.b", PageState::Removed).to_line();
    for (text, code) in [
        (String::new(), "record-malformed"),
        (String::from("azproxy-records 2\n"), "record-malformed"),
        (format!("{BUNDLE_HEADER}\n{line}\n"), "record-malformed"),
        (format!("{BUNDLE_HEADER}\nsig 00\n"), "record-malformed"),
        (format!("{BUNDLE_HEADER}\n\n"), "record-malformed"),
        (format!("{BUNDLE_HEADER}\n{line}\nsig {}\n", "0".repeat(MAX_SIGNATURE_HEX + 1)), "record-too-large"),
        (format!("{BUNDLE_HEADER}\n{}\nsig 00\n", "x".repeat(MAX_RECORD_BYTES + 1)), "record-too-large"),
        (format!("{BUNDLE_HEADER}\n{}", "{}\nsig 00\n".repeat(MAX_RECORDS + 1)), "record-too-large"),
        ("x".repeat(MAX_BUNDLE_BYTES + 1), "record-too-large"),
    ] {
        let refusal = parse_bundle(&text).unwrap_err();
        assert_eq!(refusal.code, code, "{text:.60}: {refusal}");
    }
}

#[test]
fn the_keys_are_text_that_reads_back_and_the_wrong_text_is_refused() {
    let (public, secret) = keys();
    assert_eq!(public.suite.0, 3, "suite 3: Ed25519 and ML-DSA-87");
    let text = public_text(&public);
    assert_eq!(public_from_text(&text).unwrap(), public);
    let kept = secret_text(&secret);
    assert_eq!(secret_from_text(&kept).unwrap().verify_keys(), public);
    for (bad, code) in [
        (text.replace("azproxy-control-public 1", "azproxy-control-public 2"), "record-malformed"),
        (text.replace("suite 3", "suite 1"), "record-unsupported"),
        (text.replace("suite 3", "suite x"), "record-malformed"),
        (text.replace("key ", "key zz"), "record-malformed"),
        (text.replacen("key ", "key 00", 1), "record-malformed"),
        (format!("{text}more\n"), "record-malformed"),
        (String::from(PUBLIC_HEADER), "record-malformed"),
    ] {
        assert_eq!(public_from_text(&bad).unwrap_err().code, code, "{bad:.60}");
    }
    assert_eq!(secret_from_text(&text).unwrap_err().code, "record-malformed", "the public text is no secret key");
    assert!(!format!("{:?}", secret).contains(&hex(&secret.to_bytes())), "a debug print never shows the seed");
}

#[test]
fn the_fingerprint_of_a_proxy_is_32_digits_and_differs_from_proxy_to_proxy() {
    let one = fingerprint(&[1; 32]);
    assert_eq!(one.len(), FINGERPRINT_DIGITS);
    assert!(one.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    assert_eq!(one, fingerprint(&[1; 32]));
    assert_ne!(one, fingerprint(&[2; 32]));
    assert!(Record::from_line(&Record { proxy: one, ..limits(1) }.to_line()).is_ok(), "a fingerprint is what a record names");
}
