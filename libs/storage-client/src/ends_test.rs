use azlin_chain::Signed;
use azlin_regbase::LeaderTime;
use azlin_seams::SpaceId;
use azlin_wire::{
    claimed::Claimed,
    head::Header,
    refuse::{Forbidden, HowEnded, ProofSent, Refusal, Revoked, WhatRevoked, WhyForbidden},
    values::{List, Setting, Signatures, TeamEntryBytes},
    verbs::{RightProof, TeamEntry},
};

use super::{EndOf, ShownEnds};
use crate::{
    group::tests::{space_head, team_head, Group, GROUP, NOW},
    turns::held,
};

fn device_is_out(proof: ProofSent) -> Refusal {
    let what = WhatRevoked::Device;
    Revoked { what, proof }.into()
}

/// An entry that nobody has signed, with the heads of the group beside it. It is read here and not checked.
fn proof(space: Option<SpaceId>) -> RightProof {
    let group = Group::new(GROUP, 3);
    let entry = TeamEntry {
        entry: TeamEntryBytes::new(vec![1, 2]).unwrap(),
        signatures: Signatures::new(vec![3]).unwrap(),
        cosigners: List::new(Vec::new()).unwrap(),
        passkeys: List::new(Vec::new()).unwrap(),
        names: Setting::Unset,
    };
    let of_space = |space| -> Signed<_> {
        group.sign(azlin_chain::SpaceHead {
            space,
            ..space_head(NOW)
        })
    };
    RightProof {
        team: List::new(vec![entry]).unwrap(),
        space: List::new(Vec::new()).unwrap(),
        team_head: group.sign(team_head(NOW)),
        space_head: space.map_or(Setting::Unset, |space| Setting::Is(of_space(space))),
        certificate: group.certificate(),
    }
}

fn kept(ends: &ShownEnds, of: EndOf) -> Option<RightProof> {
    let ends = held(&ends.0);
    ends.get(&of).map(Claimed::to_show).cloned()
}

/// Anna lost her right in one space, and then her laptop was taken out of the team. Both proofs are here, each under its own name.
#[test]
fn the_proof_of_each_end_is_kept_until_somebody_checks_it() {
    let ends = ShownEnds::default();
    let space = SpaceId::from_bytes([7; 16]);
    let (of_space, of_account) = (proof(Some(space)), proof(None));
    let how = HowEnded::OnDay {
        time: LeaderTime::from_secs(NOW.as_secs()),
    };
    let ended = Refusal::from(Forbidden {
        why: WhyForbidden::Ended { how },
    });
    ends.hears(&ended, &of_space.encode().unwrap());
    let out = device_is_out(ProofSent::Follows);
    ends.hears(&out, &of_account.encode().unwrap());
    assert_eq!(kept(&ends, EndOf::Space(space)), Some(of_space));
    assert_eq!(kept(&ends, EndOf::Account), Some(of_account));
    let other = SpaceId::from_bytes([8; 16]);
    assert_eq!(kept(&ends, EndOf::Space(other)), None);
    // Somebody else signs in on this computer.
    ends.forget();
    assert_eq!(kept(&ends, EndOf::Account), None);
}

/// Without a proof there is none, and the device closes and keeps everything.
#[test]
fn a_word_without_a_proof_leaves_nothing_here() {
    let ends = ShownEnds::default();
    let bytes = proof(None).encode().unwrap();
    ends.hears(&device_is_out(ProofSent::NotHere), &[]);
    // Bytes that are cut off, and none at all.
    let out = device_is_out(ProofSent::Follows);
    ends.hears(&out, &bytes[..bytes.len() - 1]);
    ends.hears(&out, &[]);
    // Such a proof behind another refusal has no meaning.
    let role = Refusal::from(Forbidden {
        why: WhyForbidden::Role,
    });
    ends.hears(&role, &bytes);
    assert_eq!(kept(&ends, EndOf::Account), None);
}
