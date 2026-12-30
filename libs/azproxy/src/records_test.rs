use azul_crypto::rng::OsRng;

use super::*;
use crate::plan::{HASH_BYTES, MAX_GRANTS, MAX_GRANT_SECONDS};

const PROXY: &str = "00112233445566778899aabbccddeeff";

fn page(seq: u64, host: &str, state: PageState) -> Record {
    Record { proxy: ForServer::alone(PROXY), seq, issued: 1_800_000_000, until: None, body: Body::Page { host: host.to_string(), state } }
}

fn limits(seq: u64) -> Record {
    Record { proxy: ForServer::alone(PROXY), seq, issued: 1_800_000_000, until: None, body: Body::Proxy { limits: vec![("poll-seconds".to_string(), 30), ("sites".to_string(), 4)] } }
}

fn keys() -> (VerifyKeys, SigningKeys) {
    generate_control_key(&mut OsRng).unwrap()
}

#[test]
fn a_record_is_one_line_and_reads_back_as_it_was_made() {
    for record in [page(7, "pages.example.org", PageState::Removed), page(1, "a.b", PageState::Live), page(2, "a.b", PageState::Staged), limits(3)] {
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

#[test]
fn hexadecimal_text_is_lower_case_digits_and_nothing_else_in_a_signature_and_in_a_key() {
    let (owner, secret) = keys();
    let entry = sign(&secret, &page(7, "pages.example.org", PageState::Removed), 1_800_000_000, &mut OsRng).unwrap();
    assert!(entry.signature.bytes().any(|b| b.is_ascii_lowercase()), "a signature of this size has letters in it");
    let plus = format!("+f{}", &entry.signature[2..]);
    for signature in [entry.signature.to_uppercase(), plus] {
        let broken = Entry { signature: signature.clone(), ..entry.clone() };
        let error = open(&owner, 1_800_000_000, &broken).unwrap_err();
        assert_eq!((error.code, error.text.contains("not hexadecimal text")), ("record-signature", true), "{signature:.20}");
    }
    let text = public_text(&owner);
    let key = text.lines().find_map(|line| line.strip_prefix("key ")).unwrap();
    for bad in [key.to_uppercase(), format!("+f{}", &key[2..])] {
        let error = public_from_text(&text.replace(key, &bad)).unwrap_err();
        assert_eq!((error.code, error.text.contains("not hexadecimal text")), ("record-malformed", true), "{bad:.20}");
    }
    assert_eq!(public_from_text(&text).unwrap(), owner);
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
    assert!(Record::from_line(&Record { proxy: ForServer::alone(one), ..limits(1) }.to_line()).is_ok(), "a fingerprint is what a record names");
}

#[test]
fn a_server_is_named_with_its_network_the_one_way() {
    let digits = "0a".repeat(16);
    for server in [ForServer::alone(PROXY), ForServer::in_network(PROXY, [0x0a; 16])] {
        assert_eq!(ForServer::of_word(&server.to_string()), Some(server));
    }
    for bad in ["", "@", &format!("{PROXY}@"), &format!("@{digits}"), &format!("{PROXY}@{}", digits.to_uppercase()), &format!("{PROXY}@{digits}@"), &format!("{PROXY}@{}", &digits[1..]), &PROXY[1..]] {
        assert_eq!(ForServer::of_word(bad), None, "{bad:?}");
    }
    let here = ForServer::in_network(PROXY, [1; 16]);
    let other = ForServer::in_network(digits, [1; 16]);
    assert_eq!(not_for(&[other.clone(), here.clone()], &here), None);
    assert_eq!(not_for(&[other.clone(), ForServer::alone(PROXY)], &here), Some(NotFor::OtherNetwork));
    assert_eq!(not_for(&[other], &here), Some(NotFor::OtherServers));
}

fn rollout(seq: u64, new: [u8; 32], old: Option<[u8; 32]>, percent: u8) -> Record {
    Record { proxy: ForServer::alone(PROXY), seq, issued: 1_800_000_000, until: None, body: Body::Rollout { host: "a.example.org".to_string(), new, old, percent } }
}

fn preview(seq: u64, until: &[u64]) -> Record {
    let grants = until.iter().map(|until| PreviewGrant { root: [1; 32], token: [7; HASH_BYTES], until: *until }).collect();
    Record { proxy: ForServer::alone(PROXY), seq, issued: 1_800_000_000, until: None, body: Body::Preview { host: "a.example.org".to_string(), grants } }
}

#[test]
fn a_staged_page_a_rollout_and_a_preview_read_back_as_they_were_made_and_their_bytes_are_fixed() {
    let staged = page(4, "a.example.org", PageState::Staged);
    assert_eq!(Record::from_line(&staged.to_line()).unwrap(), staged);
    assert_eq!(staged.to_line(), format!("{{\"v\":1,\"kind\":\"page\",\"proxy\":\"{PROXY}\",\"seq\":4,\"issued\":1800000000,\"host\":\"a.example.org\",\"state\":\"staged\"}}"));
    let split = rollout(3, [0xaa; 32], Some([0xbb; 32]), 5);
    assert_eq!(Record::from_line(&split.to_line()).unwrap(), split);
    assert_eq!(
        split.to_line(),
        format!("{{\"v\":1,\"kind\":\"rollout\",\"proxy\":\"{PROXY}\",\"seq\":3,\"issued\":1800000000,\"host\":\"a.example.org\",\"new\":\"{}\",\"old\":\"{}\",\"percent\":5}}", "aa".repeat(32), "bb".repeat(32)),
        "the bytes of a record are fixed: they are what is signed"
    );
    // The first release of a site has no old version, and says it with an empty one.
    let first = rollout(1, [0xaa; 32], None, 100);
    assert_eq!(Record::from_line(&first.to_line()).unwrap(), first);
    assert!(first.to_line().contains("\"old\":\"\",\"percent\":100"), "{}", first.to_line());
    let grants = preview(2, &[1_800_003_600, 1_800_007_200]);
    assert_eq!(Record::from_line(&grants.to_line()).unwrap(), grants);
    assert_eq!(
        preview(2, &[1_800_003_600]).to_line(),
        format!(
            "{{\"v\":1,\"kind\":\"preview\",\"proxy\":\"{PROXY}\",\"seq\":2,\"issued\":1800000000,\"host\":\"a.example.org\",\"grants\":[{{\"root\":\"{}\",\"token\":\"{}\",\"until\":1800003600}}]}}",
            "01".repeat(32),
            "07".repeat(48)
        )
    );
    let none = preview(3, &[]);
    assert_eq!(Record::from_line(&none.to_line()).unwrap(), none);
    assert!(none.to_line().ends_with("\"grants\":[]}"), "{}", none.to_line());
}

#[test]
fn a_rollout_that_is_not_a_rollout_is_refused_with_its_reason() {
    let good = rollout(3, [0xaa; 32], Some([0xbb; 32]), 5).to_line();
    let (aa, bb) = ("aa".repeat(32), "bb".repeat(32));
    for (line, code) in [
        (good.replace(&format!("\"old\":\"{bb}\""), &format!("\"old\":\"{aa}\"")), "record-malformed"),
        (good.replace("\"percent\":5", "\"percent\":101"), "record-malformed"),
        (good.replace("\"percent\":5", "\"percent\":\"5\""), "record-malformed"),
        (good.replace(&format!("\"old\":\"{bb}\""), "\"old\":\"\""), "record-malformed"),
        (good.replace(&aa, &"AA".repeat(32)), "record-malformed"),
        (good.replace(&aa, &"aa".repeat(31)), "record-malformed"),
        (good.replace(&format!(",\"old\":\"{bb}\""), ""), "record-malformed"),
        (good.replace("}", ",\"extra\":1}"), "record-malformed"),
        (good.replace("a.example.org", "A.Example.org"), "record-malformed"),
    ] {
        assert_eq!(Record::from_line(&line).unwrap_err().code, code, "{line}");
    }
    // 100 percent with an old version is a release that names what it replaces, and 0 percent is the way back.
    for percent in [0, 100] {
        let line = rollout(3, [0xaa; 32], Some([0xbb; 32]), percent).to_line();
        assert!(Record::from_line(&line).is_ok(), "{line}");
    }
}

#[test]
fn a_preview_that_is_not_a_preview_is_refused_with_its_reason() {
    let good = preview(2, &[1_800_003_600]).to_line();
    let (root, token) = ("01".repeat(32), "07".repeat(48));
    let too_many = preview(2, &[1_800_003_600; MAX_GRANTS + 1]).to_line();
    let too_short = preview(2, &[1_800_000_059]).to_line();
    let too_long = preview(2, &[1_800_000_000 + MAX_GRANT_SECONDS + 1]).to_line();
    for (line, code) in [
        (too_many, "record-malformed"),
        (too_short, "record-malformed"),
        (too_long, "record-malformed"),
        (good.replace(&token, &"07".repeat(47)), "record-malformed"),
        (good.replace(&root, &"zz".repeat(32)), "record-malformed"),
        (good.replace(",\"until\":1800003600", ""), "record-malformed"),
        (good.replace("\"until\":1800003600", "\"until\":1800003600,\"extra\":1"), "record-malformed"),
        (good.replace("\"grants\":[", "\"grants\":[1,"), "record-malformed"),
        (good.replace("\"grants\"", "\"grant\""), "record-malformed"),
    ] {
        assert_eq!(Record::from_line(&line).unwrap_err().code, code, "{line}");
    }
    // The shortest and the longest grant are allowed, and the most grants.
    assert!(Record::from_line(&preview(2, &[1_800_000_060]).to_line()).is_ok());
    assert!(Record::from_line(&preview(2, &[1_800_000_000 + MAX_GRANT_SECONDS]).to_line()).is_ok());
    assert!(Record::from_line(&preview(2, &[1_800_003_600; MAX_GRANTS]).to_line()).is_ok());
}

#[test]
fn a_rollout_and_a_preview_have_counters_of_their_own() {
    assert_eq!(rollout(1, [1; 32], None, 100).counter(), "rollout:a.example.org");
    assert_eq!(preview(1, &[]).counter(), "preview:a.example.org");
    assert_eq!(page(1, "a.example.org", PageState::Staged).counter(), "page:a.example.org");
    assert_eq!((rollout(1, [1; 32], None, 100).kind(), preview(1, &[]).kind()), ("rollout", "preview"));
}

#[test]
fn a_signed_rollout_opens_with_the_owner_key_and_nothing_else() {
    let (owner, secret) = keys();
    let record = rollout(9, [0xaa; 32], Some([0xbb; 32]), 50);
    let entry = sign(&secret, &record, 1_800_000_000, &mut OsRng).unwrap();
    assert_eq!(open(&owner, 1_800_000_000, &entry).unwrap(), record);
    let changed = Entry { line: entry.line.replace("\"percent\":50", "\"percent\":51"), ..entry };
    assert_eq!(open(&owner, 1_800_000_000, &changed).unwrap_err().code, "record-signature");
}

#[test]
fn a_record_with_an_end_of_its_own_has_it_after_the_day_it_was_issued_and_reads_back() {
    let issued = 1_800_000_000;
    for days in [1u64, 30, 90, 366] {
        let record = Record { until: Some(issued + days * 86_400), ..page(7, "pages.example.org", PageState::Removed) };
        let line = record.to_line();
        assert!(line.contains(&format!("\"issued\":{issued},\"until\":{},\"host\"", issued + days * 86_400)), "{line}");
        assert_eq!(Record::from_line(&line).unwrap(), record, "{days} days");
    }
    let plain = page(7, "pages.example.org", PageState::Removed).to_line();
    assert!(!plain.contains("until"), "a record with no end of its own keeps the bytes it always had: {plain}");
    for record in [limits(1), rollout(1, [2; 32], Some([1; 32]), 10), preview(1, &[issued + 600])] {
        let with_end = Record { until: Some(issued + 86_400), ..record };
        assert_eq!(Record::from_line(&with_end.to_line()).unwrap(), with_end, "{}", with_end.kind());
    }
}

#[test]
fn the_end_of_a_record_is_from_one_hour_to_366_days_after_it_was_issued_and_is_a_whole_number_in_its_place() {
    let issued = 1_800_000_000;
    let at = |until: u64| Record { until: Some(until), ..page(7, "pages.example.org", PageState::Removed) }.to_line();
    assert!(Record::from_line(&at(issued + MIN_VALID_SECONDS)).is_ok());
    assert!(Record::from_line(&at(issued + MAX_VALID_SECONDS)).is_ok());
    for (until, why) in [(issued + MIN_VALID_SECONDS - 1, "a second short of an hour"), (issued, "at once"), (0, "long ago"), (issued + MAX_VALID_SECONDS + 1, "a second over 366 days")] {
        let refusal = Record::from_line(&at(until)).unwrap_err();
        assert_eq!(refusal.code, "record-malformed", "{why}: {refusal}");
        assert!(refusal.text.contains("1 hour") && refusal.text.contains("366 days"), "{}", refusal.text);
    }
    let good = at(issued + 86_400);
    for (line, why) in [
        (good.replace("\"until\":1800086400", "\"until\":\"1800086400\""), "text"),
        (good.replace("\"until\":1800086400", "\"until\":-1"), "negative"),
        (good.replace("\"until\":1800086400,", "").replace("}", ",\"until\":1800086400}"), "not after issued"),
        (good.replace("\"until\":1800086400,", "\"until\":1800086400,\"until\":1800086400,"), "twice"),
    ] {
        assert_eq!(Record::from_line(&line).unwrap_err().code, "record-malformed", "{why}: {line}");
    }
}

#[test]
fn a_pin_record_round_trips_with_a_bool_and_has_its_own_counter() {
    let pin_on = Record { proxy: ForServer::alone(PROXY), seq: 4, issued: 1_800_000_000, until: None, body: Body::Pin { host: "pages.example.org".to_string(), pinned: true } };
    let pin_off = Record { proxy: ForServer::alone(PROXY), seq: 5, issued: 1_800_000_000, until: None, body: Body::Pin { host: "pages.example.org".to_string(), pinned: false } };
    assert_eq!(pin_on.to_line(), format!("{{\"v\":1,\"kind\":\"pin\",\"proxy\":\"{PROXY}\",\"seq\":4,\"issued\":1800000000,\"host\":\"pages.example.org\",\"pinned\":true}}"));
    assert_eq!(pin_off.to_line(), format!("{{\"v\":1,\"kind\":\"pin\",\"proxy\":\"{PROXY}\",\"seq\":5,\"issued\":1800000000,\"host\":\"pages.example.org\",\"pinned\":false}}"));
    assert_eq!(Record::from_line(&pin_on.to_line()).unwrap(), pin_on);
    assert_eq!(Record::from_line(&pin_off.to_line()).unwrap(), pin_off);
    assert_eq!(pin_on.counter(), "pin:pages.example.org");
    assert_eq!(pin_on.kind(), "pin");
    let good = pin_on.to_line();
    for bad in [
        good.replace("\"pinned\":true", "\"pinned\":1"),
        good.replace("\"pinned\":true", "\"pinned\":\"true\""),
        good.replace(",\"pinned\":true", ""),
        good.replace("pages.example.org", "BAD"),
        good.replace("}", ",\"extra\":1}"),
    ] {
        assert_eq!(Record::from_line(&bad).unwrap_err().code, "record-malformed", "{bad}");
    }
}

#[test]
fn a_client_record_round_trips_and_has_its_own_counter() {
    for order in crate::webclient::switch::Order::ALL {
        let record = Record { proxy: ForServer::alone(PROXY), seq: 4, issued: 1_800_000_000, until: None, body: Body::Client { host: "pages.example.org".to_string(), order } };
        assert_eq!(record.to_line(), format!("{{\"v\":1,\"kind\":\"client\",\"proxy\":\"{PROXY}\",\"seq\":4,\"issued\":1800000000,\"host\":\"pages.example.org\",\"switch\":\"{}\"}}", order.word()));
        assert_eq!(Record::from_line(&record.to_line()).unwrap(), record);
        assert_eq!((record.kind(), record.counter().as_str()), ("client", "client:pages.example.org"));
        for bad in [record.to_line().replace(&format!("\"{}\"", order.word()), "\"maybe\""), record.to_line().replace("}", ",\"extra\":1}"), record.to_line().replace("pages.example.org", "BAD")] {
            assert_eq!(Record::from_line(&bad).unwrap_err().code, "record-malformed", "{bad}");
        }
    }
}
