//! Approvals on the paired phone: the computer holds the request, the phone fetches it, shows
//! it, signs it; the computer takes only a valid answer to the request it holds, once.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use azlin_proto::approval::{self, ApproverSet};
use azlin_proto::image::ImageManifest;

use crate::approve::{
    fetch, render, Ask, Asked, Desk, Fetched, NonceBook, Request, Verdict, KIND_ACTIVATE,
};
use crate::device::{DeviceKey, Method, SoftwareKey, Tier};
use crate::fixtures::{desk, face_key, genesis, id, image_fields, manifest, pair, MAC};
use crate::pair::{PairedComputer, PairedPhone};
use crate::transport::memory::{MemEndpoint, Net};
use crate::{PairError, ALPN_APPROVE, SKEW_SECS};

/// The release key id the tests' manifests are signed with.
const KID: &str = "5c1e0000";

/// The computer's approval endpoint, serving `d` to the paired phones only.
fn serve(net: &Net, d: &Desk) -> Arc<MemEndpoint> {
    let ep = Arc::new(net.endpoint(MAC, &[ALPN_APPROVE]));
    ep.set_allowed(Some(d.allowed()));
    let (d2, ep2) = (d.clone(), ep.clone());
    tokio::spawn(async move { d2.serve(ep2.as_ref()).await });
    ep
}

fn activation(not_after: i64) -> Ask {
    Ask::Activate {
        image: image_fields(&manifest(), KID, not_after),
        approver_set: 1,
    }
}

/// A paired phone (`n` names its endpoint and key) on `net`.
async fn phone(net: &Net, n: u8, name: &str) -> (PairedPhone, PairedComputer, SoftwareKey) {
    let key = face_key(n);
    let (p, c) = pair(net, id(n), name, &key).await;
    (p, c, key)
}

async fn asked(net: &Net, n: u8, computer: &PairedComputer) -> Asked {
    let ep = net.endpoint(id(n), &[]);
    match fetch(&ep, computer, crate::now()).await.unwrap() {
        Fetched::Asked(a) => *a,
        Fetched::Nothing(_) => panic!("a request was pending"),
    }
}

#[tokio::test]
async fn the_phone_fetches_the_pending_request_when_its_app_opens() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Anna's iPhone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let view = d
        .post(
            activation(crate::now() + 86_400),
            vec![p.record.device_id.clone()],
            120,
        )
        .unwrap();
    assert_eq!(view.eligible, vec!["Anna's iPhone".to_string()]);
    assert!(
        d.status().connected.is_empty(),
        "the phone has not opened its app yet"
    );
    let a = asked(&net, 7, &c).await;
    assert_eq!(a.request.kind, KIND_ACTIVATE);
    assert_eq!(a.request.id, view.id);
    assert!(a.request.text.contains("image_slug=generic-x86-v1\n"));
    assert!(a
        .request
        .text
        .contains(&format!("approver={}\n", p.record.device_id)));
    assert!(
        !a.request.text.contains("method="),
        "the phone adds method, tier and time"
    );
    assert_eq!(d.status().connected, vec!["Anna's iPhone".to_string()]);
    let o = a.approve(&key, crate::now()).await.unwrap();
    assert!(o.accepted, "{}", o.reason);
    match d.wait().await.unwrap() {
        Verdict::Approved {
            device_id,
            method,
            text,
            ..
        } => {
            assert_eq!(device_id, p.record.device_id);
            assert_eq!(method, Method::Face);
            assert!(text.ends_with('\n') && text.contains("\nsig="));
        }
        v => panic!("{v:?}"),
    }
    assert!(d.status().pending.is_none());
}

#[tokio::test]
async fn an_approval_from_the_phone_passes_the_nodes_check_7() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Anna's iPhone").await;
    let (row, release_keys) = genesis(&[(&p.record.device_id, &key)]);
    let set = approval::walk_chain(None, &[], &[row], &release_keys, 1).unwrap();
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let not_after = crate::now() + 30 * 86_400;
    d.post(activation(not_after), vec![p.record.device_id.clone()], 120)
        .unwrap();
    let o = asked(&net, 7, &c)
        .await
        .approve(&key, crate::now())
        .await
        .unwrap();
    assert!(o.accepted, "{}", o.reason);
    let Verdict::Approved { text, .. } = d.wait().await.unwrap() else {
        panic!("approved")
    };
    let m = manifest();
    let bytes = m.to_bytes();
    assert_eq!(
        ImageManifest::sha256_of(&bytes),
        ImageManifest::sha256_of(&manifest().to_bytes())
    );
    assert_eq!(
        approval::check_activation(&[text], &bytes, &m, KID, &set, crate::now()),
        Ok(p.record.device_id.clone())
    );
}

#[tokio::test]
async fn the_phone_refuses_to_sign_an_expired_request() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let view = d
        .post(
            activation(crate::now() + 86_400),
            vec![p.record.device_id.clone()],
            120,
        )
        .unwrap();
    let a = asked(&net, 7, &c).await;
    let late = view.expires + SKEW_SECS.to_i64() + 1;
    assert_eq!(a.approve(&key, late).await.err(), Some(PairError::Expired));
}

#[tokio::test]
async fn the_mac_reports_a_timeout_and_changes_nothing_when_no_answer_comes() {
    let net = Net::new();
    let (p, c, _key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        1,
    )
    .unwrap();
    assert_eq!(d.wait().await.err(), Some(PairError::Timeout));
    assert!(d.status().pending.is_none());
    // a phone opened too late hears what expired
    let ep = net.endpoint(id(7), &[]);
    match fetch(&ep, &c, crate::now()).await.unwrap() {
        Fetched::Nothing(Some(note)) => assert!(note.summary.contains("generic-x86-v1")),
        Fetched::Nothing(None) => panic!("the expired request is named"),
        Fetched::Asked(_) => panic!("nothing is pending"),
    }
}

#[tokio::test]
async fn an_answer_after_the_request_expired_is_refused() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let clock = Arc::new(AtomicI64::new(crate::now()));
    let c2 = clock.clone();
    let d = desk(vec![p.clone()]).with_clock(Arc::new(move || c2.load(Ordering::SeqCst)));
    let _ep = serve(&net, &d);
    let view = d
        .post(
            activation(crate::now() + 86_400),
            vec![p.record.device_id.clone()],
            120,
        )
        .unwrap();
    let a = asked(&net, 7, &c).await;
    clock.store(view.expires + 1, Ordering::SeqCst);
    let o = a.approve(&key, crate::now()).await.unwrap();
    assert!(!o.accepted);
    assert!(d.status().pending.is_none(), "the expired request is gone");
}

#[tokio::test]
async fn an_approval_for_another_request_is_refused() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let eligible = vec![p.record.device_id.clone()];
    d.post(activation(crate::now() + 86_400), eligible.clone(), 120)
        .unwrap();
    let first = asked(&net, 7, &c).await;
    let old_text = {
        let signed = approval::complete(&first.request.text, "face", "strong", crate::now());
        let der = key.sign(signed.as_bytes(), "").await.unwrap();
        approval::activation_file(&signed, &der)
    };
    assert!(first.approve(&key, crate::now()).await.unwrap().accepted);
    d.wait().await.unwrap();
    // a new request: the old approval (another nonce) answers it under its new id
    d.post(activation(crate::now() + 86_400), eligible, 120)
        .unwrap();
    let mut second = asked(&net, 7, &c).await;
    let o = second.answer("approve", old_text).await.unwrap();
    assert!(!o.accepted);
    assert!(matches!(d.wait().await.err(), Some(PairError::Mismatch(_))));
    assert!(!d.status().problems.is_empty(), "the computer logs it");
    assert!(
        d.status().pending.is_none(),
        "the request is dropped: asking again makes a new one"
    );
}

#[tokio::test]
async fn an_answer_is_taken_once() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let mut a = asked(&net, 7, &c).await;
    let request_id = a.request.id.clone();
    let signed = approval::complete(&a.request.text, "face", "strong", crate::now());
    let der = key.sign(signed.as_bytes(), "").await.unwrap();
    let text = approval::activation_file(&signed, &der);
    assert!(a.answer("approve", text.clone()).await.unwrap().accepted);
    d.wait().await.unwrap();
    // the same answer again, on a connection of its own
    let ep = net.endpoint(id(7), &[]);
    let Fetched::Nothing(_) = fetch(&ep, &c, crate::now()).await.unwrap() else {
        panic!("the request was answered")
    };
    let mut again = replay_session(&net, &c, &request_id).await;
    let o = again.answer("approve", text).await.unwrap();
    assert!(!o.accepted);
    assert!(o.reason.contains("answered already"), "{}", o.reason);
}

/// A phone's connection that answers `request_id` without fetching it first (what a phone
/// replaying an old answer does).
async fn replay_session(net: &Net, c: &PairedComputer, request_id: &str) -> Asked {
    let ep = net.endpoint(id(7), &[]);
    let mut a = Asked::connect_for_test(&ep, c).await.unwrap();
    a.request.id = request_id.to_string();
    a
}

#[tokio::test]
async fn a_forged_signature_is_refused_and_drops_the_request() {
    let net = Net::new();
    let (p, c, _key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let o = asked(&net, 7, &c)
        .await
        .approve(&face_key(8), crate::now())
        .await
        .unwrap();
    assert!(!o.accepted);
    assert_eq!(d.wait().await.err(), Some(PairError::BadSignature));
    assert!(d.status().pending.is_none());
}

#[tokio::test]
async fn a_passcode_never_approves_an_activation() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    // the phone itself refuses to sign with a passcode gate
    let passcode = SoftwareKey::from_seed([7; 32], Method::Passcode, Tier::Knowledge).unwrap();
    let a = asked(&net, 7, &c).await;
    assert!(matches!(
        a.approve(&passcode, crate::now()).await,
        Err(PairError::Key(_))
    ));
    // and a phone that signs `method=passcode` anyway is refused by the computer
    let mut a = asked(&net, 7, &c).await;
    let signed = approval::complete(&a.request.text, "passcode", "knowledge", crate::now());
    let der = key.sign(signed.as_bytes(), "").await.unwrap();
    let o = a
        .answer("approve", approval::activation_file(&signed, &der))
        .await
        .unwrap();
    assert!(!o.accepted);
    assert!(d.wait().await.is_err());
}

#[tokio::test]
async fn a_changed_line_in_the_statement_is_refused() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let mut a = asked(&net, 7, &c).await;
    let changed = a.request.text.replace("version=v1.2.0", "version=v1.2.1");
    let signed = approval::complete(&changed, "face", "strong", crate::now());
    let der = key.sign(signed.as_bytes(), "").await.unwrap();
    let o = a
        .answer("approve", approval::activation_file(&signed, &der))
        .await
        .unwrap();
    assert!(!o.accepted);
    assert!(matches!(d.wait().await.err(), Some(PairError::Mismatch(_))));
}

#[tokio::test]
async fn a_phone_the_request_does_not_name_gets_nothing() {
    let net = Net::new();
    let (p1, _c1, _k1) = phone(&net, 7, "Phone").await;
    let (p2, c2, _k2) = phone(&net, 9, "Tablet").await;
    let d = desk(vec![p1.clone(), p2.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p1.record.device_id.clone()],
        120,
    )
    .unwrap();
    let ep = net.endpoint(id(9), &[]);
    assert!(matches!(
        fetch(&ep, &c2, crate::now()).await.unwrap(),
        Fetched::Nothing(None)
    ));
    assert!(
        d.status().pending.is_some(),
        "the request still waits for the phone it names"
    );
}

#[tokio::test]
async fn a_stranger_is_cut_off_before_any_frame() {
    let net = Net::new();
    let (p, c, _key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    // the phone's record, on another device
    let stranger = net.endpoint(id(5), &[]);
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        fetch(&stranger, &c, crate::now()),
    )
    .await;
    assert!(matches!(r, Ok(Err(_))), "the stranger gets nothing");
    assert!(d.status().connected.is_empty());
}

#[tokio::test]
async fn a_paired_device_id_from_another_endpoint_is_refused() {
    let net = Net::new();
    let (p, c, _key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let ep = serve(&net, &d);
    ep.set_allowed(None);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let stranger = net.endpoint(id(5), &[]);
    assert!(fetch(&stranger, &c, crate::now()).await.is_err());
    assert!(d.status().connected.is_empty());
    let who = crate::transport::id_hex(&id(5));
    eventually(|| d.status().problems.iter().any(|p| p.contains(&who))).await;
}

/// Waits (at most a second) until `cond` holds: the desk notes a problem in the task that
/// served the connection, which can end just after the phone saw the connection close.
async fn eventually(cond: impl Fn() -> bool) {
    for _ in 0..100 {
        if cond() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the condition never held");
}

#[tokio::test]
async fn only_sealed_bytes_cross_the_connection() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let before = net.frames().len();
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    assert!(
        asked(&net, 7, &c)
            .await
            .approve(&key, crate::now())
            .await
            .unwrap()
            .accepted
    );
    d.wait().await.unwrap();
    let frames = &net.frames()[before..];
    assert!(
        frames.len() >= 6,
        "greetings, fetch, request, answer, outcome"
    );
    for f in frames {
        for marker in [
            &b"generic-x86"[..],
            b"image_slug",
            b"azlin-activate",
            b"sig=",
        ] {
            assert!(
                !f.windows(marker.len()).any(|w| w == marker),
                "{} crossed in the clear",
                String::from_utf8_lossy(marker)
            );
        }
    }
}

#[tokio::test]
async fn an_approver_list_change_is_signed_by_a_current_approver() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let (row, _keys) = genesis(&[(&p.record.device_id, &key)]);
    let prev = ApproverSet::parse(&row.doc).unwrap();
    let new_key = face_key(9);
    let next = format!(
        "{}\nseq=2\nprev_sha256={}\napprover={} p256-ecdsa {} 1792000000 a phone\napprover=abcd p256-ecdsa {} 1792000100 the new phone\n",
        approval::APPROVERS_FORMAT,
        prev.sha256(),
        p.record.device_id,
        azlin_proto::b64(&key.public_key()),
        azlin_proto::b64(&new_key.public_key()),
    );
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        Ask::Approvers {
            doc: next.clone(),
            previous: row.doc.clone(),
        },
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let a = asked(&net, 7, &c).await;
    assert!(
        a.shown
            .lines
            .iter()
            .any(|l| l.contains("Adds the new phone")),
        "{:?}",
        a.shown.lines
    );
    assert!(a.approve(&key, crate::now()).await.unwrap().accepted);
    let Verdict::Approved { text, .. } = d.wait().await.unwrap() else {
        panic!("approved")
    };
    assert_eq!(approval::groups(&next, &text, &[], Some(&prev)), 1);
}

#[tokio::test]
async fn a_refusal_is_signed_and_reported() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let o = asked(&net, 7, &c)
        .await
        .refuse(&key, crate::now())
        .await
        .unwrap();
    assert!(o.accepted, "{}", o.reason);
    match d.wait().await.unwrap() {
        Verdict::Refused {
            device_id, text, ..
        } => {
            assert_eq!(device_id, p.record.device_id);
            assert!(text.starts_with("azlin-refuse-v1\n"));
        }
        v => panic!("{v:?}"),
    }
}

#[tokio::test]
async fn a_refusal_signed_by_another_key_is_not_taken() {
    let net = Net::new();
    let (p, c, _key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        activation(crate::now() + 86_400),
        vec![p.record.device_id.clone()],
        120,
    )
    .unwrap();
    let o = asked(&net, 7, &c)
        .await
        .refuse(&face_key(8), crate::now())
        .await
        .unwrap();
    assert!(!o.accepted);
    assert_eq!(d.wait().await.err(), Some(PairError::BadSignature));
}

#[tokio::test]
async fn one_request_waits_at_a_time() {
    let net = Net::new();
    let (p, _c, _key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let eligible = vec![p.record.device_id.clone()];
    d.post(activation(crate::now() + 86_400), eligible.clone(), 120)
        .unwrap();
    assert!(d
        .post(activation(crate::now() + 86_400), eligible, 120)
        .is_err());
    assert_eq!(
        d.post(
            activation(crate::now() + 86_400),
            vec!["unpaired".into()],
            120
        )
        .err(),
        Some(PairError::Invalid("a request is waiting already".into()))
    );
    d.cancel();
    assert!(d
        .post(
            activation(crate::now() + 86_400),
            vec!["unpaired".into()],
            120
        )
        .is_err());
}

#[test]
fn a_request_with_image_fields_out_of_order_is_not_posted() {
    let p = PairedPhone {
        record: crate::device::DeviceRecord {
            device_id: "d1".into(),
            info: crate::fixtures::phone_info("Phone", &face_key(7)),
            endpoint_id: crate::transport::id_hex(&id(7)),
            paired_at: azlin_proto::units::UnixSecs::new(0),
        },
        pair_key: crate::Secret32::random(),
    };
    let d = desk(vec![p]);
    let mut image = image_fields(&manifest(), KID, 1);
    image.swap(0, 1);
    let ask = Ask::Activate {
        image,
        approver_set: 1,
    };
    assert!(matches!(
        d.post(ask, vec!["d1".into()], 120),
        Err(PairError::Invalid(_))
    ));
    let mut image = image_fields(&manifest(), KID, 1);
    image[1].1 = "v1\nmethod=face".into();
    let ask = Ask::Activate {
        image,
        approver_set: 1,
    };
    assert!(matches!(
        d.post(ask, vec!["d1".into()], 120),
        Err(PairError::Invalid(_))
    ));
}

#[test]
fn an_unknown_action_is_shown_with_every_statement_line() {
    let req = Request {
        id: "ab".repeat(32),
        kind: "rotate-everything".into(),
        text: "azul-approval-v1\naction=vault.rotate\nparam.vault=main\n".into(),
        previous: None,
        created: 1000,
        expires: 1120,
        requester: "mac".into(),
        requester_name: "MacBook".into(),
    };
    let s = render(&req, 1000);
    assert!(!s.approvable);
    assert_eq!(s.lines, s.all);
    assert_eq!(s.all.len(), 3);
    assert!(s.title.contains("MacBook"));
}

#[test]
fn an_activation_is_shown_in_plain_words() {
    let m = manifest();
    let hash = ImageManifest::sha256_of(&m.to_bytes());
    let mut fields: Vec<(&str, String)> = image_fields(&m, KID, 1_800_000_000)
        .into_iter()
        .map(|(k, v)| (approval::KEYS.iter().copied().find(|x| *x == k).unwrap(), v))
        .collect();
    fields.extend([
        ("nonce", "ab".repeat(32)),
        ("created", "1000".into()),
        ("expires", "1120".into()),
    ]);
    let req = Request {
        id: "ab".repeat(32),
        kind: KIND_ACTIVATE.into(),
        text: approval::request_text(&fields),
        previous: None,
        created: 1000,
        expires: 1120,
        requester: "mac".into(),
        requester_name: "MacBook Pro (office)".into(),
    };
    let s = render(&req, 1019);
    assert_eq!(
        s.title,
        "AzCtl on \"MacBook Pro (office)\" asks you to put an image live"
    );
    assert_eq!(
        s.lines[0],
        "Image generic-x86-v1, version v1.2.0, for x86 servers"
    );
    assert_eq!(s.lines[1], "Lowest version allowed afterwards: v1.1.0");
    assert!(s.lines[2].starts_with(&format!("Manifest {} ", &hash[..4])));
    assert!(s
        .lines
        .iter()
        .any(|l| l == "Signed with release key 5c1e0000"));
    assert!(s.lines.last().unwrap().ends_with("expires in 1:41"));
    assert_eq!(s.expires_in, 101);
    assert!(s.approvable);
    assert!(
        s.all
            .iter()
            .any(|l| l == &format!("manifest_sha256={hash}")),
        "every line is there to see"
    );
}

#[test]
fn a_nonce_is_taken_once_and_forgotten_after_its_expiry() {
    let mut b = NonceBook::default();
    assert!(b.take("n1", 1120, 1000));
    assert!(!b.take("n1", 1120, 1001));
    assert!(b.seen("n1"));
    // remembered until the expiry plus the tolerated clock difference
    assert!(!b.take("n1", 1120, 1120 + SKEW_SECS.to_i64()));
    assert!(b.take("n1", 1120, 1120 + SKEW_SECS.to_i64() + 1));
}

/// A change of the release key is confirmed with every line the computer asked for, by a biometric
/// at the strong tier, by this device: anything else changes nothing.
#[tokio::test]
async fn a_phone_confirms_a_change_of_the_release_key() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Anna's iPhone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let ask = |id: &str| Ask::Key { key_id: id.into() };
    let me = vec![p.record.device_id.clone()];
    for bad in [
        "",
        "abc",
        &"g".repeat(32),
        &format!("{}\nkey=x", "a".repeat(26)),
    ] {
        assert!(d.post(ask(bad), me.clone(), 120).is_err(), "{bad:?}");
    }
    let new = "ab".repeat(16);
    d.post(ask(&new), me.clone(), 120).unwrap();
    let a = asked(&net, 7, &c).await;
    assert!(
        a.shown.approvable && a.shown.lines[0].contains(&new),
        "{:?}",
        a.shown
    );
    assert!(a.approve(&key, crate::now()).await.unwrap().accepted);
    assert!(matches!(d.wait().await, Ok(Verdict::Approved { .. })));

    // the answer to a change to another key does not count for this one
    d.post(ask(&new), me.clone(), 120).unwrap();
    let mut a = asked(&net, 7, &c).await;
    let other = a.request.text.replace(&new, &"cd".repeat(16));
    let der = key.sign(other.as_bytes(), "x").await.unwrap();
    let o = a
        .answer(
            "approve",
            format!("{other}sig={}\n", azlin_proto::b64(&der)),
        )
        .await
        .unwrap();
    assert!(!o.accepted);
    assert!(d.wait().await.is_err());

    // a refusal is one
    d.post(ask(&new), me, 120).unwrap();
    let a = asked(&net, 7, &c).await;
    assert!(a.refuse(&key, crate::now()).await.unwrap().accepted);
    assert!(matches!(d.wait().await, Ok(Verdict::Refused { .. })));
}

/// The stand-in of `examples/phone_standin.rs` approves an image of a test key and nothing else:
/// not a release image and not a change of the release key, on its own side and on the computer's.
#[tokio::test]
async fn a_stand_in_counts_for_images_of_a_test_key_only() {
    let net = Net::new();
    let key = SoftwareKey::from_seed([9; 32], Method::Fingerprint, Tier::Test).unwrap();
    let (p, c) = pair(&net, id(9), "Stand-in", &key).await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let me = vec![p.record.device_id.clone()];
    let image = |kid: &str| Ask::Activate {
        image: image_fields(&manifest(), kid, crate::now() + 3600),
        approver_set: 1,
    };
    d.post(image("test-00"), me.clone(), 120).unwrap();
    let a = asked(&net, 9, &c).await;
    assert!(a.approve(&key, crate::now()).await.unwrap().accepted);
    let Ok(Verdict::Approved { text, .. }) = d.wait().await else {
        panic!("approved")
    };
    assert!(text.contains("\ntier=test\n"), "{text}");

    let strong = SoftwareKey::from_seed([9; 32], Method::Fingerprint, Tier::Strong).unwrap();
    for ask in [
        image(KID),
        Ask::Key {
            key_id: "ab".repeat(16),
        },
    ] {
        d.post(ask, me.clone(), 120).unwrap();
        let a = asked(&net, 9, &c).await;
        assert!(
            a.approve(&key, crate::now()).await.is_err(),
            "the phone's side refuses"
        );
        d.cancel();
        let _ = d.wait().await;
    }
    // a changed program that signs the statement anyway: the computer refuses the tier
    d.post(image(KID), me.clone(), 120).unwrap();
    let mut a = asked(&net, 9, &c).await;
    let signed = approval::complete(&a.request.text, "fingerprint", "test", crate::now());
    let der = strong.sign(signed.as_bytes(), "x").await.unwrap();
    assert!(
        !a.answer("approve", approval::activation_file(&signed, &der))
            .await
            .unwrap()
            .accepted
    );
    let _ = d.wait().await;
    // a change of the approver list, by a changed program too: a stand-in puts nobody on the list
    let doc = |seq: u64, prev: &str| {
        let line = p.record.approver_line(1);
        format!("azlin-approvers-v1\nseq={seq}\nprev_sha256={prev}\n{line}")
    };
    let previous = doc(1, "none");
    let next = doc(2, &ApproverSet::parse(&previous).unwrap().sha256());
    d.post(
        Ask::Approvers {
            doc: next.clone(),
            previous,
        },
        me.clone(),
        120,
    )
    .unwrap();
    let mut a = asked(&net, 9, &c).await;
    let der = strong
        .sign(&approval::approvers_message(&next), "x")
        .await
        .unwrap();
    let line = approval::approver_sig_line(&p.record.device_id, &der);
    assert!(!a.answer("approve", line).await.unwrap().accepted);
    let _ = d.wait().await;
    // and for a key change the tier it was paired with counts, whatever it says now
    d.post(
        Ask::Key {
            key_id: "ab".repeat(16),
        },
        me,
        120,
    )
    .unwrap();
    let a = asked(&net, 9, &c).await;
    assert!(!a.approve(&strong, crate::now()).await.unwrap().accepted);
}
