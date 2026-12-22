//! Approvals on the paired phone: the computer holds the request, the phone fetches it, shows
//! it, signs it; the computer takes only a valid answer to the request it holds, once.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use crate::approval::{self, approvers_document, ApproverSet};
use crate::approve::{
    fetch, render, Ask, Asked, Desk, Fetched, NonceBook, Request, Subject, Verdict, KIND_ACTIVATE,
    KIND_APPROVERS,
};
use crate::device::{device_id, DeviceKey, Method, Prompt, SoftwareKey, Tier};
use crate::pair::{PairedComputer, PairedPhone};
use crate::testkit::{
    desk, face_key, first_list, id, image_fields, manifest_sha256, pair, COMPUTER, KEY_ID,
};
use crate::transport::memory::{MemEndpoint, Net};
use crate::{PairError, ALPN_APPROVE, SKEW_SECS};

/// The computer's approval endpoint, serving `d` to the paired phones only.
fn serve(net: &Net, d: &Desk) -> Arc<MemEndpoint> {
    let ep = Arc::new(net.endpoint(COMPUTER, &[ALPN_APPROVE]));
    ep.set_allowed(Some(d.allowed()));
    let (d2, ep2) = (d.clone(), ep.clone());
    tokio::spawn(async move { d2.serve(ep2.as_ref()).await });
    ep
}

fn activation(not_after: i64) -> Ask {
    Ask::Activate {
        image: image_fields(KEY_ID, not_after),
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
    let (p, c, key) = phone(&net, 7, "My phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let view = d
        .post(
            activation(crate::now() + 86_400),
            vec![p.record.device_id.clone()],
            120,
        )
        .unwrap();
    assert_eq!(view.eligible, vec!["My phone".to_string()]);
    assert!(
        d.status().connected.is_empty(),
        "the phone has not opened its app yet"
    );
    let a = asked(&net, 7, &c).await;
    assert_eq!(a.request.kind, KIND_ACTIVATE);
    assert_eq!(a.request.id, view.id);
    assert!(a.request.text.contains("image_slug=example-v1\n"));
    assert!(a
        .request
        .text
        .contains(&format!("approver={}\n", p.record.device_id)));
    assert!(
        !a.request.text.contains("method="),
        "the phone adds method, tier and time"
    );
    assert_eq!(d.status().connected, vec!["My phone".to_string()]);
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

/// What a server gets: a statement that reads, with every line that was asked for, signed by the key of
/// the phone that the list names.
#[tokio::test]
async fn an_approval_is_a_statement_that_a_server_can_check() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "My phone").await;
    let list = first_list(&[&p]);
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
    let a = approval::Activation::parse(&text).unwrap();
    for (key, value) in image_fields(KEY_ID, not_after) {
        assert_eq!(a.get(&key), value, "{key}");
    }
    assert_eq!((a.get("method"), a.get("tier")), ("face", "strong"));
    let approver = list
        .approver(a.get("approver"))
        .expect("the phone is on the list");
    assert!(approval::verify(&approver.public_key, &a.signed, &a.sig));
    // the signature is over all of it: no line can be changed afterwards
    let changed = String::from_utf8(a.signed.clone())
        .unwrap()
        .replace("v1.2.0", "v1.2.1");
    assert!(!approval::verify(
        &approver.public_key,
        changed.as_bytes(),
        &a.sig
    ));
    assert!(!approval::verify(
        &face_key(8).public_key(),
        &a.signed,
        &a.sig
    ));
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
    let late = view.expires + SKEW_SECS + 1;
    assert_eq!(a.approve(&key, late).await.err(), Some(PairError::Expired));
}

#[tokio::test]
async fn the_computer_reports_a_timeout_and_changes_nothing_when_no_answer_comes() {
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
        Fetched::Nothing(Some(note)) => assert!(note.summary.contains("example-v1")),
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
        let der = key.sign_now(signed.as_bytes()).unwrap();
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
    let der = key.sign_now(signed.as_bytes()).unwrap();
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
    let der = key.sign_now(signed.as_bytes()).unwrap();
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
    let der = key.sign_now(signed.as_bytes()).unwrap();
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
            &b"example-v1"[..],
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
    let prev = first_list(&[&p]);
    let new_key = face_key(9);
    let mut new_phone = p.record.approver(1_792_000_100);
    new_phone.public_key = new_key.public_key();
    new_phone.device_id = device_id(&new_key.public_key());
    new_phone.name = "the new phone".into();
    let mut known = prev.approvers.clone();
    known.push(new_phone.clone());
    let next = approvers_document(2, Some(&prev.sha256()), &known);
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    d.post(
        Ask::Approvers {
            doc: next.clone(),
            previous: prev.doc.clone(),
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
    assert_eq!(
        a.shown.subject,
        Subject::Approvers {
            seq: 2,
            added: vec![("the new phone".into(), new_phone.device_id.clone())],
            removed: vec![],
            after: vec!["Phone".into(), "the new phone".into()],
        }
    );
    assert!(a.approve(&key, crate::now()).await.unwrap().accepted);
    let Verdict::Approved { text, .. } = d.wait().await.unwrap() else {
        panic!("approved")
    };
    let sig = text
        .strip_prefix(&format!("approver {} ", p.record.device_id))
        .and_then(|rest| crate::bytes::b64_decode(rest.trim_end()))
        .expect("a signature line");
    assert!(approval::verify(
        &key.public_key(),
        &approval::approvers_message(&next),
        &sig
    ));
}

/// A computer that was taken over puts its own key under the id of a phone that is on the list: no name
/// comes and none goes, so a person sees nothing. The phone sees it and signs nothing.
#[tokio::test]
async fn a_key_under_the_id_of_another_is_never_signed() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let (other, _, _) = phone(&net, 9, "Tablet").await;
    let prev = first_list(&[&p, &other]);
    let mut swapped = prev.approvers.clone();
    swapped[1].public_key = face_key(66).public_key();
    let next = approvers_document(2, Some(&prev.sha256()), &swapped);
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let ask = Ask::Approvers {
        doc: next,
        previous: prev.doc.clone(),
    };
    d.post(ask, vec![p.record.device_id.clone()], 120).unwrap();
    let a = asked(&net, 7, &c).await;
    assert!(!a.shown.approvable, "{:?}", a.shown);
    assert!(matches!(
        a.approve(&key, crate::now()).await,
        Err(PairError::Mismatch(_))
    ));
    assert!(d.status().pending.is_some(), "nothing was answered");
}

#[test]
fn a_phone_that_changes_its_name_on_the_list_is_shown() {
    let key = face_key(7);
    let entry = |name: &str| approval::Approver {
        device_id: device_id(&key.public_key()),
        public_key: key.public_key(),
        added: 1,
        name: name.into(),
    };
    let prev = ApproverSet::parse(&approvers_document(1, None, &[entry("Phone")])).unwrap();
    let text = approvers_document(2, Some(&prev.sha256()), &[entry("Nobody")]);
    let req = Request {
        id: "ab".repeat(32),
        kind: KIND_APPROVERS.into(),
        text,
        previous: Some(prev.doc),
        created: 1000,
        expires: 1120,
        requester: "computer".into(),
        requester_name: "Office computer".into(),
    };
    let shown = render(&req, 1000);
    assert!(
        shown
            .lines
            .iter()
            .any(|l| l.contains("Phone") && l.contains("is called Nobody now")),
        "{:?}",
        shown.lines
    );
    assert!(shown.approvable);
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
            info: crate::testkit::phone_info("Phone", &face_key(7)),
            endpoint_id: crate::transport::id_hex(&id(7)),
            paired_at: 0,
        },
        pair_key: crate::Secret32::random().unwrap(),
    };
    let d = desk(vec![p]);
    let mut image = image_fields(KEY_ID, 1);
    image.swap(0, 1);
    let ask = Ask::Activate {
        image,
        approver_set: 1,
    };
    assert!(matches!(
        d.post(ask, vec!["d1".into()], 120),
        Err(PairError::Invalid(_))
    ));
    let mut image = image_fields(KEY_ID, 1);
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
        text: "some-approval-v1\naction=rotate\nparam=main\n".into(),
        previous: None,
        created: 1000,
        expires: 1120,
        requester: "computer".into(),
        requester_name: "Office computer".into(),
    };
    let s = render(&req, 1000);
    assert!(!s.approvable);
    assert_eq!(s.lines, s.all);
    assert_eq!(s.all.len(), 3);
    assert!(s.title.contains("Office computer"));
}

/// What a person reads was written by somebody else: marks that hide text or turn its direction are shown as
/// marks, in the words, in the facts and in the name of the computer.
#[test]
fn hidden_characters_in_a_request_are_shown_as_marks() {
    let req = Request {
        id: "ab".repeat(32),
        kind: KIND_ACTIVATE.into(),
        text: "azlin-activate-v1\nimage_slug=example-v1\nversion=\u{202e}1.2v\n".into(),
        previous: None,
        created: 1000,
        expires: 1120,
        requester: "computer".into(),
        requester_name: "Office\u{200b} computer".into(),
    };
    let s = render(&req, 1000);
    let everything = format!("{s:?}");
    assert!(
        !everything.contains("202e") && !everything.contains("200b"),
        "{everything}"
    );
    assert!(s.lines[0].contains("version \u{fffd}1.2v"), "{:?}", s.lines);
    assert_eq!(s.computer, "Office\u{fffd} computer");
    let Subject::Image { version, .. } = s.subject else {
        panic!("an image")
    };
    assert_eq!(version, "\u{fffd}1.2v");
}

#[test]
fn an_activation_is_shown_in_plain_words() {
    let hash = manifest_sha256();
    let mut fields: Vec<(&str, String)> = image_fields(KEY_ID, 1_800_000_000)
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
        requester: "computer".into(),
        requester_name: "Office computer".into(),
    };
    let s = render(&req, 1019);
    assert_eq!(
        s.title,
        "AzCtl on \"Office computer\" asks you to put an image live"
    );
    assert_eq!(
        s.lines[0],
        "Image example-v1, version v1.2.0, for x86 servers"
    );
    assert_eq!(s.lines[1], "Lowest version allowed afterwards: v1.1.0");
    assert!(s.lines[2].starts_with(&format!("Manifest {} ", &hash[..4])));
    assert!(s
        .lines
        .iter()
        .any(|l| l == "Signed with release key 0a1b2c3d"));
    assert!(s.lines.last().unwrap().ends_with("expires in 1:41"));
    assert_eq!(s.expires_in, 101);
    assert!(s.approvable);
    let Subject::Image {
        slug,
        version,
        arch,
        floor,
        manifest_sha256,
        key_id,
        not_after,
    } = &s.subject
    else {
        panic!("{:?}", s.subject)
    };
    assert_eq!(
        [slug, version, arch, floor, manifest_sha256, key_id],
        [
            "example-v1",
            "v1.2.0",
            "x86",
            "v1.1.0",
            hash.as_str(),
            KEY_ID
        ]
    );
    assert_eq!(*not_after, Some(1_800_000_000));
    // the system shows beside its question what a person read, not only the title
    assert_eq!(
        s.prompt(),
        Prompt {
            title: s.title.clone(),
            text: s.lines.join("\n")
        }
    );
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
    assert!(!b.take("n1", 1120, 1120 + SKEW_SECS));
    assert!(b.take("n1", 1120, 1120 + SKEW_SECS + 1));
}

/// A change of the release key is confirmed with every line the computer asked for, by a biometric
/// at the strong tier, by this device: anything else changes nothing.
#[tokio::test]
async fn a_phone_confirms_a_change_of_the_release_key() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "My phone").await;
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
    let der = key.sign_now(other.as_bytes()).unwrap();
    let o = a
        .answer(
            "approve",
            format!("{other}sig={}\n", crate::bytes::b64(&der)),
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
    let image = |key_id: &str| Ask::Activate {
        image: image_fields(key_id, crate::now() + 3600),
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
        image(KEY_ID),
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
    d.post(image(KEY_ID), me.clone(), 120).unwrap();
    let mut a = asked(&net, 9, &c).await;
    let signed = approval::complete(&a.request.text, "fingerprint", "test", crate::now());
    let der = strong.sign_now(signed.as_bytes()).unwrap();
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
        .sign_now(&approval::approvers_message(&next))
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

/// A request that is changed on its way does not open: every frame is sealed, and one flipped bit ends the
/// connection on the side that notices, with nothing signed and nothing taken.
#[tokio::test]
async fn a_request_changed_on_the_way_reaches_nobody() {
    use crate::transport::{Channel, Dialer, EndpointId, PeerAddr};

    /// A connection on which the `at`-th frame that arrives has one bit flipped.
    struct Flipping {
        inner: Box<dyn Channel>,
        at: usize,
    }
    #[async_trait::async_trait]
    impl Channel for Flipping {
        fn peer(&self) -> EndpointId {
            self.inner.peer()
        }
        fn alpn(&self) -> &[u8] {
            self.inner.alpn()
        }
        async fn send(&mut self, frame: &[u8]) -> Result<(), PairError> {
            self.inner.send(frame).await
        }
        async fn recv(&mut self) -> Result<Vec<u8>, PairError> {
            let mut frame = self.inner.recv().await?;
            if self.at == 0 {
                let middle = frame.len() / 2;
                frame[middle] ^= 1;
            }
            self.at = self.at.wrapping_sub(1);
            Ok(frame)
        }
        async fn close(&mut self) {
            self.inner.close().await;
        }
    }
    struct Between(MemEndpoint);
    #[async_trait::async_trait]
    impl Dialer for Between {
        fn id(&self) -> EndpointId {
            Dialer::id(&self.0)
        }
        async fn dial(&self, to: &PeerAddr, alpn: &[u8]) -> Result<Box<dyn Channel>, PairError> {
            // the greeting of the computer arrives first, the request second
            Ok(Box::new(Flipping {
                inner: self.0.dial(to, alpn).await?,
                at: 1,
            }))
        }
    }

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
    let between = Between(net.endpoint(id(7), &[]));
    let got = fetch(&between, &c, crate::now()).await;
    assert!(matches!(got.err(), Some(PairError::Protocol(_))));
    assert!(
        d.status().pending.is_some(),
        "the request waits for a phone that gets it whole"
    );
}

/// Ten minutes between the two clocks is more than the five that are allowed: the phone signs nothing, on
/// either side of the hour, and the computer takes no time outside the life of its request.
#[tokio::test]
async fn a_clock_ten_minutes_off_approves_nothing() {
    let net = Net::new();
    let (p, c, key) = phone(&net, 7, "Phone").await;
    let d = desk(vec![p.clone()]);
    let _ep = serve(&net, &d);
    let me = vec![p.record.device_id.clone()];
    d.post(activation(crate::now() + 86_400), me.clone(), 120)
        .unwrap();
    let ahead = asked(&net, 7, &c)
        .await
        .approve(&key, crate::now() + 600)
        .await;
    assert_eq!(ahead.err(), Some(PairError::Expired));
    let behind = asked(&net, 7, &c)
        .await
        .approve(&key, crate::now() - 600)
        .await;
    assert!(matches!(behind.err(), Some(PairError::Invalid(_))));
    // a changed app that signs with that clock anyway
    let mut a = asked(&net, 7, &c).await;
    let signed = approval::complete(&a.request.text, "face", "strong", crate::now() - 600);
    let der = key.sign_now(signed.as_bytes()).unwrap();
    let o = a
        .answer("approve", approval::activation_file(&signed, &der))
        .await
        .unwrap();
    assert!(!o.accepted, "{}", o.reason);
    assert!(d.wait().await.is_err());
}
