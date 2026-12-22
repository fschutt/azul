//! The two texts, letter for letter: what is written here is what servers read and what phones have
//! signed. A change of a line is a new format with a new name, never an edit of this file.

use super::*;

/// The public key of RFC 6979, appendix A.2.5: a published test key.
const KEY: &str = "0460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299";
/// Its signature of the message "sample" with SHA-256, in DER.
const SAMPLE: &str = "3046022100efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716022100f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8";

fn key() -> Vec<u8> {
    crate::bytes::hex_decode(KEY).unwrap()
}

fn fields() -> Vec<(&'static str, String)> {
    [
        ("image_slug", "example-v1"),
        ("version", "v1.2.0"),
        ("arch", "x86"),
        ("channel", "release"),
        ("floor", ""),
        ("manifest_sha256", "aa"),
        ("image_sig_key_id", "0a1b2c3d"),
        ("not_after", "1800000000"),
        ("nonce", "0b"),
        ("created", "1000"),
        ("expires", "1120"),
        ("requester", "computer"),
        ("approver", "phone"),
        ("approver_set", "4"),
        ("method", "face"),
        ("tier", "strong"),
        ("approved_at", "1050"),
    ]
    .map(|(k, v)| (k, v.to_string()))
    .to_vec()
}

const REQUEST: &str = "azlin-activate-v1\nimage_slug=example-v1\nversion=v1.2.0\narch=x86\nchannel=release\nfloor=\nmanifest_sha256=aa\nimage_sig_key_id=0a1b2c3d\nnot_after=1800000000\nnonce=0b\ncreated=1000\nexpires=1120\nrequester=computer\napprover=phone\napprover_set=4\n";

#[test]
fn an_activation_is_this_text_and_no_other() {
    assert_eq!(request_text(&fields()), REQUEST);
    let signed = complete(REQUEST, "face", "strong", 1050);
    assert_eq!(
        signed,
        format!("{REQUEST}method=face\ntier=strong\napproved_at=1050\n")
    );
    assert_eq!(statement(&fields()), signed);
    let file = activation_file(&signed, &[1, 2, 3]);
    assert_eq!(file, format!("{signed}sig=AQID\n"));
    let a = Activation::parse(&file).unwrap();
    assert_eq!(
        (a.signed.as_slice(), a.sig.as_slice()),
        (signed.as_bytes(), &[1u8, 2, 3][..])
    );
    for (key, value) in fields() {
        assert_eq!(a.get(key), value, "{key}");
    }
    assert_eq!(
        (a.number("approver_set"), a.get("something else")),
        (Ok(4), "")
    );
    assert!(a.number("arch").is_err());
    assert_eq!(request_keys().len() + PHONE_KEYS.len(), KEYS.len());
    assert!(KEYS.ends_with(&PHONE_KEYS));
}

#[test]
fn an_activation_with_anything_moved_missing_or_added_does_not_read() {
    let good = activation_file(&statement(&fields()), &[1, 2, 3]);
    assert!(Activation::parse(&good).is_ok());
    for bad in [
        String::new(),
        "sig=AQID\n".into(),
        good.replace("azlin-activate-v1", "azlin-activate-v2"),
        good.replace("version=v1.2.0\narch=x86\n", "arch=x86\nversion=v1.2.0\n"),
        good.replace("nonce=0b\n", ""),
        good.replace("nonce=0b\n", "nonce=0b\nnonce=0b\n"),
        good.replace("approved_at=1050\n", "approved_at=1050\nmore=1\n"),
        good.replace("sig=AQID\n", "sig=AQID"),
        good.replace("sig=AQID\n", "sig=AQID\n\n"),
        good.replace("sig=AQID\n", "sig=?\n"),
        good.replace("approved_at=1050\nsig=", "approved_at=1050 sig="),
        format!("{good}{}", "x".repeat(MAX_ACTIVATION_BYTES)),
    ] {
        assert!(Activation::parse(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_file_of_several_approvals_is_taken_apart() {
    let one = activation_file(&statement(&fields()), &[1]);
    let two = activation_file(&statement(&fields()), &[2]);
    assert_eq!(split_approvals(&format!("{one}{two}")), [one.clone(), two]);
    assert_eq!(split_approvals(&one), [one]);
    assert!(split_approvals("").is_empty() && split_approvals("\n\n").is_empty());
}

fn approver(id: &str, name: &str) -> Approver {
    Approver {
        device_id: id.into(),
        public_key: key(),
        added: 1_792_000_000,
        name: name.into(),
    }
}

#[test]
fn a_list_is_this_text_and_no_other() {
    let doc = approvers_document(1, None, &[approver("a1", "My phone"), approver("b2", "")]);
    let k = b64(&key());
    assert_eq!(
        doc,
        format!("azlin-approvers-v1\nseq=1\nprev_sha256=none\napprover=a1 p256-ecdsa {k} 1792000000 My phone\napprover=b2 p256-ecdsa {k} 1792000000 \n")
    );
    let list = ApproverSet::parse(&doc).unwrap();
    assert_eq!(
        (list.seq, list.approvers.len(), list.doc.as_str()),
        (1, 2, doc.as_str())
    );
    assert_eq!(
        list.approver("a1").map(|a| a.name.as_str()),
        Some("My phone")
    );
    assert_eq!(list.sha256(), hex(&sha256(doc.as_bytes())));
    let next = ApproverSet::parse(&approvers_document(
        2,
        Some(&list.sha256()),
        &list.approvers,
    ))
    .unwrap();
    assert!(next.follows(&list) && !list.follows(&next) && !next.follows(&next));
    let skipped = ApproverSet::parse(&approvers_document(3, Some(&list.sha256()), &[])).unwrap();
    assert!(!skipped.follows(&list), "a number was left out");
    assert_eq!(
        approvers_message(&doc),
        format!("azlin-approvers-sig-v1\n{doc}").into_bytes()
    );
    assert_eq!(approver_sig_line("a1", &[1, 2, 3]), "approver a1 AQID\n");
}

#[test]
fn a_list_with_anything_wrong_does_not_read() {
    let k = b64(&key());
    let head = "azlin-approvers-v1\nseq=1\nprev_sha256=none\n";
    let line = format!("approver=a1 p256-ecdsa {k} 1 My phone\n");
    assert!(ApproverSet::parse(&format!("{head}{line}")).is_ok());
    let hash = "0".repeat(64);
    let many: String = (0..=MAX_APPROVERS)
        .map(|n| line.replace("a1", &format!("d{n}")))
        .collect();
    let mut off_the_curve = key();
    off_the_curve[64] ^= 1;
    for bad in [
        String::new(),
        head.trim_end().to_string(),
        head.replace("-v1", "-v2"),
        head.replace("seq=1", "seq=0"),
        head.replace("seq=1", "seq=2"),
        head.replace("none", &hash),
        format!("{head}{line}{line}"),
        format!("{head}something=1\n"),
        format!("{head}{}", line.replace("a1", "")),
        format!("{head}{}", line.replace("p256-ecdsa", "ed25519")),
        format!("{head}{}", line.replace(&k, &b64(&key()[..64]))),
        format!("{head}{}", line.replace(&k, &b64(&off_the_curve))),
        format!("{head}{}", line.replace(" 1 ", " x ")),
        format!("{head}{many}"),
        format!("{head}{}", "x".repeat(MAX_LIST_BYTES)),
    ] {
        assert!(
            ApproverSet::parse(&bad).is_err(),
            "{:?}",
            &bad[..bad.len().min(120)]
        );
    }
}

#[test]
fn a_signature_is_the_known_answer_and_nothing_near_it() {
    let sig = crate::bytes::hex_decode(SAMPLE).unwrap();
    assert!(verify(&key(), b"sample", &sig));
    assert!(!verify(&key(), b"sampla", &sig));
    assert!(!verify(&key()[..64], b"sample", &sig));
    for at in [4, 40, 60] {
        let mut changed = sig.clone();
        changed[at] ^= 1;
        assert!(!verify(&key(), b"sample", &changed), "byte {at}");
    }
    assert!(!verify(&key(), b"sample", &[]) && !verify(&[], b"sample", &sig));
    assert!(is_public_key(&key()) && !is_public_key(&key()[1..]));
}

#[test]
fn the_id_of_a_test_key_says_so() {
    assert!(is_test_key_id("test-00ff"));
    assert!(!is_test_key_id("00ff") && !is_test_key_id("a-test-00ff") && !is_test_key_id(""));
}
