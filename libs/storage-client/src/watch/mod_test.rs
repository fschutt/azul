//! What follows a refusal, and how long the next try waits. The line itself is in `tests/watch.rs`.

use azlin_contract::native::Status;
use azlin_wire::refuse::{Forbidden, ProofSent, WhyForbidden};
use azul_crypto::RngError;

use super::*;
use crate::fault::Lost;

/// Gives the same byte for ever.
struct Always(u8);

impl Rng for Always {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        out.fill(self.0);
        Ok(())
    }
}

fn revoked(what: WhatRevoked) -> Claimed<Refusal> {
    let proof = ProofSent::NotHere;
    Claimed::of(Revoked { what, proof }.into())
}

/// On the connection and on the question itself the same refusal means the same.
fn both(refusal: &Claimed<Refusal>) -> [NotDone; 2] {
    [
        NotDone::Refused(refusal.clone()),
        NotDone::NoNode(NoLink::Refused(refusal.clone())),
    ]
}

#[test]
fn only_a_person_or_a_device_that_was_taken_out_is_out() {
    let who = [
        (WhatRevoked::Device, Out::Device),
        (WhatRevoked::Member, Out::Person),
        (WhatRevoked::Account, Out::Account),
    ];
    for (what, out) in who {
        for why in both(&revoked(what)) {
            assert_eq!(after(why), After::TakenOut(out));
        }
    }
    assert_eq!(
        after(NotDone::NoRightAnyMore),
        After::TakenOut(Out::NotSaid)
    );
}

#[test]
fn a_credential_that_does_not_count_any_more_takes_nobody_out() {
    let expired = Forbidden {
        why: WhyForbidden::Expired,
    };
    for refusal in [
        revoked(WhatRevoked::Credential),
        Claimed::of(expired.into()),
    ] {
        for why in both(&refusal) {
            assert_eq!(after(why.clone()), After::StandsStill(why));
        }
    }
}

/// Neither a night without a network nor a connection that was closed before the server had said why is the end of it.
#[test]
fn a_server_that_is_not_there_is_asked_again() {
    for why in [
        NotDone::NoNode(NoLink::Silent),
        NotDone::NoNode(NoLink::NoCredential),
        NotDone::NoNode(NoLink::TurnedAway(Status::Revoked)),
        NotDone::NoAnswer(Lost::Ended),
        NotDone::NoMapYet,
    ] {
        assert_eq!(after(why), After::Again);
    }
    assert_eq!(after(NotDone::Stopped), After::Stopped);
}

#[test]
fn each_wait_is_longer_up_to_a_minute() {
    let seconds = |byte: u8| -> Vec<u64> {
        let waits = (0..9).map(|tries| pause(tries, &mut Always(byte)).as_millis() as u64);
        waits.collect()
    };
    assert_eq!(
        seconds(u8::MAX),
        [1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000]
    );
    assert_eq!(
        seconds(0),
        [500, 1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000, 30_000]
    );
    assert_eq!(pause(u32::MAX, &mut Always(u8::MAX)), LONGEST);
}
