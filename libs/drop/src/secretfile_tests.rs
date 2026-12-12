//! The file of a secret key: written, read, and every way it is refused.

use crate::{
    entropy::Seeded,
    keys::DropSecret,
    secretfile::{from_json, to_json, MAX_FILE_BYTES},
};

fn pair() -> (DropSecret, String) {
    let (secret, public) = DropSecret::generate(&mut Seeded::new(b"secretfile")).unwrap();
    (secret, public.key_id_hex())
}

#[test]
fn a_secret_key_file_reads_back_as_the_same_key() {
    let (secret, id) = pair();
    let text = to_json(&secret).unwrap();
    assert!(text.contains(&id));
    assert!(text.contains("\"version\": 1"));
    let back = from_json(text.as_bytes()).unwrap();
    assert_eq!(back.expose(), secret.expose());
    assert_eq!(back.suite(), secret.suite());
    assert_eq!(back.public().unwrap().key_id_hex(), id);
}

#[test]
fn a_file_that_is_not_a_secret_key_file_is_refused_with_a_code() {
    let (secret, _) = pair();
    let good = to_json(&secret).unwrap().to_string();
    let code = |text: &str| from_json(text.as_bytes()).unwrap_err();

    assert_eq!(code("not json"), "secret-file-bad:json");
    assert_eq!(code("{}"), "secret-file-bad:json");
    assert_eq!(code(&good.replace("\"version\": 1", "\"version\": 2")), "secret-file-bad:version");
    assert_eq!(code(&good.replace("\"version\": 1", "\"version\": 0")), "secret-file-bad:version");
    assert_eq!(code(&good.replace("\"suite\": 5", "\"suite\": 9")), "secret-suite-unknown:9");

    let text: serde_json::Value = serde_json::from_str(&good).unwrap();
    let mut short = text.clone();
    short["secret"] = "AAAA".into();
    assert_eq!(code(&short.to_string()), "secret-file-bad:key");
    let mut not_base64 = text.clone();
    not_base64["secret"] = "!!!".into();
    assert_eq!(code(&not_base64.to_string()), "secret-file-bad:secret");
    let mut other = text;
    other["key_id"] = "00000000000000000000000000000000".into();
    assert_eq!(code(&other.to_string()), "secret-file-bad:key_id");

    let big = vec![b' '; MAX_FILE_BYTES + 1];
    assert_eq!(from_json(&big).unwrap_err(), "secret-file-bad:size");
}

#[test]
fn the_text_of_the_secret_is_not_in_the_error() {
    let (secret, _) = pair();
    let good = to_json(&secret).unwrap().to_string();
    let broken = good.replace("\"suite\": 5", "\"suite\": 9");
    let error = from_json(broken.as_bytes()).unwrap_err();
    let text: serde_json::Value = serde_json::from_str(&good).unwrap();
    assert!(!error.contains(text["secret"].as_str().unwrap()));
}
