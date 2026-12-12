//! Requests: the ticket, the task checks and the id that binds every part.

use super::*;
use crate::custody::Custody;
use crate::shares::OfficerSecrets;
use crate::testkit::{Rig, TestRng};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_HYBRID_768, SUITE_STRONG_1024};
use azul_crypto::CryptoError;

fn rig() -> Rig {
    Rig::new(Custody::member(2, 3).unwrap(), 21, 300)
}

fn recover(rig: &Rig) -> Task {
    Task::Recover { member_id: rig.member_id.clone(), wrap: rig.wrap.clone(), new_key: rig.new_public.clone() }
}

#[test]
fn a_ticket_is_printable_ascii_of_1_to_200_bytes() {
    let longest = "y".repeat(MAX_TICKET);
    for good in ["T-1", "a ticket with spaces", "x", longest.as_str()] {
        assert_eq!(check_ticket(good), Ok(()), "{good}");
    }
    for bad in ["", "line\nbreak", "tab\there", "umlaut \u{e4}", "bell\u{7}", "nul\0byte", "carriage\rreturn"] {
        assert_eq!(check_ticket(bad), Err(EscrowError::Malformed("escrow-ticket")), "{bad:?}");
    }
    assert_eq!(
        check_ticket(&"z".repeat(MAX_TICKET + 1)),
        Err(EscrowError::TooLarge { what: "escrow-ticket", len: MAX_TICKET + 1, max: MAX_TICKET })
    );
}

#[test]
fn a_request_holds_what_it_was_made_with() {
    let rig = rig();
    let request = rig.request("T-1 lost phone");
    assert_eq!(request.escrow_key_id(), &rig.escrow.id());
    assert_eq!(request.generation(), rig.generation);
    assert_eq!(request.ticket(), "T-1 lost phone");
    assert_eq!(request.task(), &recover(&rig));
    assert_eq!(request.task().name(), "recover");
}

#[test]
fn the_id_is_a_sha_384_that_binds_every_part() {
    let rig = rig();
    let make = |ticket: &str, generation: u32, escrow: KeyId, task: Task| RecoveryRequest::new(escrow, generation, ticket, task).unwrap().id();
    let base = make("T-1", 1, rig.escrow.id(), recover(&rig));
    assert_eq!(base.len(), 48);
    assert_eq!(base, make("T-1", 1, rig.escrow.id(), recover(&rig)), "the id is a function of the request");
    assert_ne!(base, make("T-2", 1, rig.escrow.id(), recover(&rig)), "ticket");
    assert_ne!(base, make("T-1", 2, rig.escrow.id(), recover(&rig)), "generation");
    assert_ne!(base, make("T-1", 1, KeyId([9; 16]), recover(&rig)), "escrow key");

    let (member_id, wrap, new_key) = (rig.member_id.clone(), rig.wrap.clone(), rig.new_public.clone());
    let mut other_member = member_id.clone();
    other_member.push(b'x');
    let task = Task::Recover { member_id: other_member, wrap: wrap.clone(), new_key: new_key.clone() };
    assert_ne!(base, make("T-1", 1, rig.escrow.id(), task), "member");

    let mut other_wrap = wrap.clone();
    let last = other_wrap.len() - 1;
    other_wrap[last] ^= 1;
    let task = Task::Recover { member_id: member_id.clone(), wrap: other_wrap, new_key: new_key.clone() };
    assert_ne!(base, make("T-1", 1, rig.escrow.id(), task), "wrap");

    let (other_key, _) = kem_keygen(SUITE_STRONG_1024, &mut TestRng::new(301)).unwrap();
    let task = Task::Recover { member_id, wrap, new_key: other_key };
    assert_ne!(base, make("T-1", 1, rig.escrow.id(), task), "new key");
}

#[test]
fn the_parts_of_an_id_cannot_slide_into_each_other() {
    let rig = rig();
    let one = RecoveryRequest::new(rig.escrow.id(), 1, "ab", recover(&rig)).unwrap().id();
    let two = RecoveryRequest::new(rig.escrow.id(), 1, "a", recover(&rig)).unwrap().id();
    assert_ne!(one, two);
}

#[test]
fn a_request_with_a_bad_ticket_or_task_is_refused() {
    let rig = rig();
    assert_eq!(RecoveryRequest::new(rig.escrow.id(), 1, "", recover(&rig)), Err(EscrowError::Malformed("escrow-ticket")));

    let no_member = Task::Recover { member_id: Vec::new(), wrap: rig.wrap.clone(), new_key: rig.new_public.clone() };
    assert_eq!(RecoveryRequest::new(rig.escrow.id(), 1, "T", no_member), Err(EscrowError::Malformed("escrow-member-id")));

    let long_member = Task::Recover { member_id: vec![b'm'; 129], wrap: rig.wrap.clone(), new_key: rig.new_public.clone() };
    assert_eq!(
        RecoveryRequest::new(rig.escrow.id(), 1, "T", long_member),
        Err(EscrowError::TooLarge { what: "escrow-member-id", len: 129, max: 128 })
    );

    let huge_wrap = Task::Recover { member_id: rig.member_id.clone(), wrap: vec![0; MAX_WRAP + 1], new_key: rig.new_public.clone() };
    let error = RecoveryRequest::new(rig.escrow.id(), 1, "T", huge_wrap).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::TooLarge { what: "escrow-wrap", len: MAX_WRAP + 1, max: MAX_WRAP }));

    let no_envelope = Task::Recover { member_id: rig.member_id.clone(), wrap: vec![0; 10], new_key: rig.new_public.clone() };
    assert!(RecoveryRequest::new(rig.escrow.id(), 1, "T", no_envelope).unwrap_err().crypto().is_some());
}

#[test]
fn a_new_key_below_suite_3_is_refused() {
    let rig = rig();
    let (weak, _) = kem_keygen(SUITE_HYBRID_768, &mut TestRng::new(302)).unwrap();
    let task = Task::Recover { member_id: rig.member_id.clone(), wrap: rig.wrap.clone(), new_key: weak };
    assert_eq!(RecoveryRequest::new(rig.escrow.id(), 1, "T", task), Err(EscrowError::SuiteTooWeak { suite: 2, needed: 3 }));
    let mut damaged = rig.new_public.clone();
    damaged.bytes.pop();
    let task = Task::Recover { member_id: rig.member_id.clone(), wrap: rig.wrap.clone(), new_key: damaged };
    assert!(RecoveryRequest::new(rig.escrow.id(), 1, "T", task).is_err());
}

fn handover(first_stream: u64) -> Handover {
    let bundles = (0..3)
        .map(|i| OfficerSecrets::generate(&[SUITE_STRONG_1024], SUITE_STRONG_1024, &mut TestRng::new(first_stream + i)).unwrap().0)
        .collect();
    Handover::new(Custody::member(2, 3).unwrap(), bundles).unwrap()
}

fn member_wraps(rig: &Rig) -> Vec<MemberWrap> {
    vec![MemberWrap { member_id: rig.member_id.clone(), wrap: rig.wrap.clone() }]
}

#[test]
fn a_reshare_request_binds_the_handover_and_is_not_a_rotation() {
    let rig = rig();
    let make = |handover: Handover| RecoveryRequest::new(rig.escrow.id(), 1, "T", Task::Reshare { handover }).unwrap();
    let one = make(handover(900));
    assert_eq!(one.task().name(), "reshare");
    assert_eq!(one.id(), make(handover(900)).id(), "the same officers give the same id");
    assert_ne!(one.id(), make(handover(910)).id(), "other officers");
    let rotation = RecoveryRequest::new(rig.escrow.id(), 1, "T", Task::Rotate { handover: handover(900), wraps: Vec::new() }).unwrap();
    assert_eq!(rotation.task().name(), "rotate");
    assert_ne!(one.id(), rotation.id());
}

#[test]
fn a_rotate_request_binds_every_wrap_and_their_order() {
    let rig = rig();
    let bob = MemberWrap { member_id: b"member-bob".to_vec(), wrap: rig.wrap.clone() };
    let make = |wraps: Vec<MemberWrap>| RecoveryRequest::new(rig.escrow.id(), 1, "T", Task::Rotate { handover: handover(900), wraps }).unwrap().id();
    let one = make(member_wraps(&rig));
    assert_eq!(one, make(member_wraps(&rig)));
    let mut two = member_wraps(&rig);
    two.push(bob.clone());
    assert_ne!(one, make(two.clone()), "one more wrap");
    two.reverse();
    assert_ne!(make(two.clone()), make(vec![two[1].clone(), two[0].clone()]), "the order");
    let mut damaged = member_wraps(&rig);
    let last = damaged[0].wrap.len() - 1;
    damaged[0].wrap[last] ^= 1;
    assert_ne!(one, make(damaged), "the bytes of a wrap");
    let mut renamed = member_wraps(&rig);
    renamed[0].member_id = b"member-eve".to_vec();
    assert_ne!(one, make(renamed), "the member of a wrap");
}

#[test]
fn a_rotate_request_checks_each_wrap_and_the_count() {
    let rig = rig();
    let make = |wraps: Vec<MemberWrap>| RecoveryRequest::new(rig.escrow.id(), 1, "T", Task::Rotate { handover: handover(900), wraps });
    let no_member = vec![MemberWrap { member_id: Vec::new(), wrap: rig.wrap.clone() }];
    assert_eq!(make(no_member), Err(EscrowError::Malformed("escrow-member-id")));
    let no_envelope = vec![MemberWrap { member_id: rig.member_id.clone(), wrap: vec![0; 10] }];
    assert!(make(no_envelope).unwrap_err().crypto().is_some());
    let huge = vec![MemberWrap { member_id: rig.member_id.clone(), wrap: vec![0; MAX_WRAP + 1] }];
    let error = make(huge).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::TooLarge { what: "escrow-wrap", len: MAX_WRAP + 1, max: MAX_WRAP }));
    let many: Vec<MemberWrap> = (0..=MAX_ROTATION_WRAPS).map(|_| MemberWrap { member_id: Vec::new(), wrap: Vec::new() }).collect();
    let error = make(many).unwrap_err();
    assert_eq!(error.crypto(), Some(&CryptoError::TooLarge { what: "escrow-rotation-wraps", len: MAX_ROTATION_WRAPS + 1, max: MAX_ROTATION_WRAPS }));
}
