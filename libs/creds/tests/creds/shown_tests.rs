//! An assertion is a paper, and whoever has a copy could show it. So its holder signs to whom he shows it.
//! These tests are the acts of somebody who has the paper and not the key: he passes it on over another
//! connection, takes it into another room, shows it to another service.

use azlin_cbor::{encode, IntMapBuilder, Value};
use azlin_creds::{
    verify_assertion, AssertError, Assertion, AssertionClaims, Canonical, End, ShownTo,
    MEMBER_ASSERT_V2, SHOWN_V1,
};
use azlin_regbase::{
    AccountRole, Challenge, DeviceId, DocumentKey, Exporter, ProofError, SmallText,
};
use azlin_seams::{hash48, Hash48};

use crate::support::*;

fn claims() -> AssertionClaims {
    AssertionClaims {
        account: ACCOUNT,
        member: MEMBER,
        device: DEVICE,
        role: AccountRole::Member,
        groups: Vec::new(),
        issued: at(ISSUED),
        expires: at(ISSUED + 300),
        holder: device_key().public().id(),
        place: place(),
    }
}

fn paper_of(claims: AssertionClaims) -> Assertion {
    let f = fixture();
    let payload = claims.canonical_bytes().expect("canonical claims");
    let sig = f.cred.over(&MEMBER_ASSERT_V2, &payload);
    Assertion::from_parts(claims, f.cert, sig).expect("an assertion")
}

/// What the receiver answers, who sees `held.to` himself.
fn answer(paper: &Assertion, held: &Held) -> Result<(), AssertError> {
    let f = fixture();
    verify_assertion(
        paper,
        &held.paper(),
        &f.anchors,
        &placement(),
        now(ISSUED),
        &f.rules,
        &ACCOUNT,
    )
    .map(drop)
}

/// The holder showed `paper` to `before`. Somebody else takes it, with everything that came beside it, to
/// a receiver who sees `sees`.
fn passed_on(paper: &Assertion, before: ShownTo, sees: ShownTo) -> Result<(), AssertError> {
    let taken = held_by(paper, before, device_key());
    answer(
        paper,
        &Held {
            to: sees,
            proof: taken.proof,
        },
    )
}

const BAD: Result<(), AssertError> = Err(AssertError::Proof(ProofError::Bad));

fn small(text: &str) -> SmallText {
    SmallText::new(text).expect("a short text")
}

/// The holder is `by` on the connection whose exporter consists of this byte.
fn connection_as(byte: u8, by: End) -> ShownTo {
    ShownTo::Connection {
        exporter: Exporter::from_bytes([byte; 64]),
        by,
    }
}

/// The holder opened this connection.
fn connection(byte: u8) -> ShownTo {
    connection_as(byte, End::Caller)
}

fn room(name: &str, key: &[u8]) -> ShownTo {
    ShownTo::Room {
        room: small(name),
        key: hash48("the key in the room", &[key]),
    }
}

fn service(name: &str, challenge: u8) -> ShownTo {
    ShownTo::Service {
        name: small(name),
        challenge: Challenge::from_bytes([challenge; 16]),
    }
}

/// Anna's computer shows its paper to Bob's. Bob's computer passes the paper and the signature on to a
/// third one, over its own connection, and would be Anna there.
#[test]
fn a_paper_shown_on_another_connection_is_refused() {
    let paper = paper_of(claims());
    assert_eq!(
        passed_on(&paper, connection(1), connection(1)),
        Ok(()),
        "the control"
    );
    assert_eq!(passed_on(&paper, connection(1), connection(2)), BAD);
}

/// Anna's computer calls Bob's and shows its paper. Bob's sends the paper and the signature back to hers, on
/// the same connection, and would be a computer of Anna there. Hers asks for the paper of the end that
/// answered, and this one is of the end that called. The same the other way round, when Bob's computer called.
#[test]
fn a_paper_sent_back_to_the_one_who_showed_it_is_refused() {
    let paper = paper_of(claims());
    for own in [End::Caller, End::Answerer] {
        let shown = connection_as(1, own);
        assert_eq!(
            passed_on(&paper, shown.clone(), shown.clone()),
            Ok(()),
            "the other end reads the paper of the {own:?}"
        );
        assert_eq!(
            passed_on(&paper, shown, connection_as(1, own.other())),
            BAD,
            "the {own:?} gets its own paper back"
        );
        assert_ne!(own, own.other());
        assert_eq!(own, own.other().other());
    }
}

/// Carl is in a room with Anna and has seen her paper. He takes it into the next room; and he shows it in
/// the same room, to Dave, who sees that Carl's key is not the one that Anna signed for.
#[test]
fn a_paper_shown_in_another_room_or_beside_another_key_is_refused() {
    let paper = paper_of(claims());
    let monday = || room("monday", b"anna");
    assert_eq!(passed_on(&paper, monday(), monday()), Ok(()), "the control");
    assert_eq!(passed_on(&paper, monday(), room("tuesday", b"anna")), BAD);
    assert_eq!(passed_on(&paper, monday(), room("monday", b"carl")), BAD);
}

/// A service that got a paper shows it to the next service; and somebody who recorded a sign-in sends it
/// once more, when the service has drawn another challenge.
#[test]
fn a_paper_shown_to_another_service_or_a_second_time_is_refused() {
    let paper = paper_of(claims());
    let mail = || service("mail.azlin.io", 1);
    assert_eq!(passed_on(&paper, mail(), mail()), Ok(()), "the control");
    assert_eq!(passed_on(&paper, mail(), service("meet.azlin.io", 1)), BAD);
    assert_eq!(passed_on(&paper, mail(), service("mail.azlin.io", 2)), BAD);
}

/// What was signed for a connection is worth nothing in a room or at a service, and the other way round,
/// also when the values are as equal as they can be.
#[test]
fn each_kind_of_receiver_is_a_kind_of_its_own() {
    let paper = paper_of(claims());
    let kinds = [connection(7), room("azlin", b"7"), service("azlin", 7)];
    for (i, before) in kinds.iter().enumerate() {
        for (j, sees) in kinds.iter().enumerate() {
            let expected = if i == j { Ok(()) } else { BAD };
            assert_eq!(
                passed_on(&paper, before.clone(), sees.clone()),
                expected,
                "shown to {before:?}, seen by {sees:?}"
            );
        }
    }
}

/// Bob shows Anna's paper with his own key, and then with her public key, which is no secret, beside his
/// own signature.
#[test]
fn a_paper_shown_by_another_key_is_refused() {
    let paper = paper_of(claims());
    let bob: DocumentKey = document_key(33);
    let mut held = held_by(&paper, to_us(), &bob);
    assert_eq!(
        answer(&paper, &held),
        Err(AssertError::Proof(ProofError::OtherKey))
    );
    held.proof.public = device_key().public().clone();
    assert_eq!(answer(&paper, &held), BAD);
}

/// The signature is about one paper. Anna's new paper says that she is an admin no longer; her old one,
/// which is still valid for some minutes, does not go with the new signature, and the new one not with the
/// old signature.
#[test]
fn a_signature_goes_with_one_paper() {
    let admin = paper_of(AssertionClaims {
        role: AccountRole::Admin,
        ..claims()
    });
    let member = paper_of(claims());
    let of_the_member = held(&member);
    assert_eq!(answer(&member, &of_the_member), Ok(()), "the control");
    assert_eq!(answer(&admin, &of_the_member), BAD);
    assert_eq!(answer(&member, &held(&admin)), BAD);
}

/// The order of the answers: a paper of another account, an old one and one with a wrong signature say so,
/// whatever stands beside them. Who shows it is asked last.
#[test]
fn who_shows_the_paper_is_asked_last() {
    let stranger = document_key(33);
    let old = paper_of(AssertionClaims {
        issued: at(ISSUED - 600),
        expires: at(ISSUED),
        ..claims()
    });
    assert_eq!(
        answer(&old, &held_by(&old, to_us(), &stranger)),
        Err(AssertError::Expired)
    );
    let whole = paper_of(claims());
    let forged = Assertion::from_parts(
        AssertionClaims {
            device: DeviceId::from_bytes([0xEE; 16]),
            ..claims()
        },
        fixture().cert,
        whole.signature().clone(),
    )
    .expect("an assertion");
    assert_eq!(
        answer(&forged, &held_by(&forged, to_us(), &stranger)),
        Err(AssertError::BadSignature)
    );
}

/// The bytes that the holder signs, written down here by hand: `{1: the hash of the paper, 2: to whom}`,
/// where to whom is a list that begins with the number of its kind.
#[test]
fn the_text_of_the_holder_is_written_here_by_hand() {
    let paper = paper_of(claims());
    let hash = hash48("azlin-paper-v1", &[paper.payload()]);
    let key = Hash48::from_bytes([0xC3; 48]);
    let begin = format!("a2015830{}02", to_hex(hash.as_bytes()));
    for (to, end) in [
        (connection(0xE7), format!("83015840{}01", "e7".repeat(64))),
        (
            connection_as(0xE7, End::Answerer),
            format!("83015840{}02", "e7".repeat(64)),
        ),
        (
            ShownTo::Room {
                room: small("monday"),
                key,
            },
            format!("8302666d6f6e6461795830{}", "c3".repeat(48)),
        ),
        (
            service("mail", 0x0C),
            format!("8303646d61696c50{}", "0c".repeat(16)),
        ),
    ] {
        let proof = held_by(&paper, to.clone(), device_key()).proof;
        let text = from_hex(&format!("{begin}{end}"));
        assert!(
            holds(&SHOWN_V1, &text, &proof.public, &proof.signatures),
            "{to:?}"
        );
        for other in azlin_creds::ALL_DOMAINS
            .iter()
            .filter(|domain| **domain != SHOWN_V1)
        {
            assert!(!holds(other, &text, &proof.public, &proof.signatures));
        }
    }
}

/// An assertion as it was before had no holder and no place. A receiver says that he cannot read it, and
/// not that its signature is wrong: the one who holds it then asks for a new one and is not told that
/// somebody forged his paper.
#[test]
fn an_assertion_of_the_old_form_is_not_read() {
    let f = fixture();
    let old_domain = azlin_regbase::Domain::new("azlin-member-assert-v1");
    let whole = |without: &[u64]| {
        let fields = [
            (1, Value::Bytes(vec![0x11; 16])),
            (2, Value::Bytes(vec![0x22; 16])),
            (3, Value::Bytes(vec![0x33; 16])),
            (4, Value::Text("member".to_string())),
            (5, Value::Array(Vec::new())),
            (6, Value::Uint(ISSUED)),
            (7, Value::Uint(ISSUED + 300)),
            (8, Value::Bytes(claims().holder.as_bytes().to_vec())),
            (9, place_value(&place())),
        ];
        let map = fields
            .into_iter()
            .filter(|(key, _)| !without.contains(key))
            .fold(IntMapBuilder::new(), |map, (key, value)| {
                map.put(key, value)
            });
        encode(&map.build().expect("a payload"), &BIG).expect("the payload")
    };
    for (what, without, domain, expected) in [
        ("the control", vec![], MEMBER_ASSERT_V2, None),
        (
            "the old form",
            vec![8, 9],
            old_domain,
            Some(AssertError::Malformed),
        ),
        (
            "no holder",
            vec![8],
            MEMBER_ASSERT_V2,
            Some(AssertError::Malformed),
        ),
        (
            "no place",
            vec![9],
            MEMBER_ASSERT_V2,
            Some(AssertError::Malformed),
        ),
    ] {
        let payload = whole(&without);
        let sig = f.cred.over(&domain, &payload);
        let cert = f.cert.to_value().expect("the certificate");
        let bytes = wrapped(&payload, cert, sig.as_bytes());
        let answer = azlin_creds::verify_assertion_bytes(
            &bytes,
            &held_bytes(&bytes).paper(),
            &f.anchors,
            &placement(),
            now(ISSUED),
            &f.rules,
            &ACCOUNT,
        );
        assert_eq!(answer.err(), expected, "{what}");
    }
}

/// A copy of the paper that somebody prints or logs says nothing about the exporter.
#[test]
fn the_exporter_does_not_print() {
    let text = format!("{:?}", connection(0xE7));
    assert!(text.contains("Exporter(..)"), "{text}");
    assert!(!text.contains("231") && !text.contains("e7"), "{text}");
}
