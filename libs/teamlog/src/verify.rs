//! `verify_signatures`: checks every signature of an entry, binds the typed fields to the signed bytes and
//! makes the `Proposal` that `admit` takes (planning/architecture.md section 5.9 "every entry is signed by
//! a device whose role allows it, with a quorum where policy asks"; "an entry that fails its hash or
//! signature check is fetched again from another voter"; build unit S17, lanes W1-S17c2 and W1-S17c3).
//!
//! What this function decides and what it does not. It decides WHETHER THE BYTES HOLD: the entry
//! belongs to this account, its copy is intact (its hash is the hash of its preimage), the size of
//! every part is within its limit, THE TYPED FIELDS ARE THE FIELDS THE SIGNATURES COVER (the preimage is
//! decoded by the `EntryDecoder` seam and every field `admit` reads is compared with it: X-DELTA-W1S47A-1),
//! the signer's signature verifies under the signer's key over the preimage, and which cosignatures
//! verify. It does NOT decide whether anybody may do what the entry says: that is `admit`'s, against the
//! state. The one key that does not come from the state is the payments key (`TrustedKeys`); the keys of a
//! `genesis` and of a `member_join` are the new device's own (the entry is signed with the key it
//! registers).
//!
//! A cosignature that does not verify, or that is made by a device the state does not know, is not an
//! error: it is left out, and so it counts for nothing toward a quorum (`cosig_over_another_hash_not_
//! counted`). The signer's own signature failing is `BadSignature`, and so is an entry that is not what
//! was signed.

use std::collections::BTreeSet;

use azlin_chain::ChainRefusal;
use azlin_regbase::{CosignedBy, SignerPublic, Way};
use azlin_seams::{max_sig_len, mutant, ByteCount, DeviceId, MemberId, SigAlg, SignatureVerifier};

use crate::admit::{Invalid, Refusal};
use crate::decode::{canonical_of, EntryDecoder};
use crate::hash::entry_hash;
use crate::ops::{Op, SEALED_MAX};
use crate::passkeys::PasskeyRefusal;
use crate::proposal::{
    Proposal, RawEntry, Signer, TrustedKeys, VerifiedSigner, ASSERTIONS_MAX, COSIGS_MAX,
    PREIMAGE_MAX,
};
use crate::state::TeamState;

/// The refusal of a part that is too big.
fn too_big(what: &'static str) -> Refusal {
    Refusal::Invalid(Invalid::Limit(what))
}

/// The size of every part of the entry against its limit.
fn check_shape(e: &RawEntry) -> Result<(), Refusal> {
    if ByteCount::of_len(e.preimage.len()) > PREIMAGE_MAX {
        return Err(too_big("the preimage of an entry"));
    }
    // The cap of a signature is the length of the longest signature set of a suite, from the
    // registry: a signature of the strongest suite (4,765 bytes) must fit.
    let sig_cap = max_sig_len();
    if e.sig.len() > sig_cap {
        return Err(too_big("the signature of an entry"));
    }
    if e.cosigs.len() > COSIGS_MAX || e.cosigs.iter().any(|(_, sig)| sig.len() > sig_cap) {
        return Err(too_big("the cosignatures of an entry"));
    }
    if e.passkeys.len() > ASSERTIONS_MAX {
        return Err(too_big("the passkeys of an entry"));
    }
    if let Some(sealed) = &e.sealed {
        if ByteCount::of_len(sealed.len()) > SEALED_MAX {
            return Err(too_big("the sealed field of an entry"));
        }
    }
    Ok(())
}

/// The typed fields of the entry are the fields of the bytes its signatures cover: the preimage must begin
/// with the team-log signature domain, the decoder must decode what follows it, and every field that
/// `admit` reads (the account, the position, the claimed time, the restore epoch, the signer, the op) must
/// equal what the bytes say. An entry that fails any of it is not what was signed: `BadSignature`, the
/// class of a copy whose signatures do not hold for it (fetch it again from another voter).
///
/// Implements planning/architecture.md section 5.9 ("every entry is signed by a device whose role
/// allows it"; "an entry that fails its hash or signature check is fetched again"), section 2.5 (the
/// domain of the signed structure) and section 12 E1 (X-DELTA-W1S47A-1: an old signed entry must not
/// make a new one by changing its typed position fields).
fn bind(e: &RawEntry, decoder: &dyn EntryDecoder) -> Result<(), Refusal> {
    let canonical = canonical_of(&e.preimage).ok_or(Refusal::BadSignature)?;
    let Ok(signed) = decoder.decode(canonical) else {
        return Err(Refusal::BadSignature);
    };
    let bound = signed.account == e.account
        && signed.seq == e.seq
        && signed.prev == e.prev
        && signed.at == e.at
        && signed.epoch == e.epoch
        && signed.signer == e.signer
        && signed.op == e.op;
    if bound {
        Ok(())
    } else {
        Err(Refusal::BadSignature)
    }
}

/// The key that must verify the signature of a device that signs an entry: the key the entry
/// registers for a `genesis` and a `member_join` (the new device signs its own entry), and the key of
/// the device row for every other op.
fn device_key<'a>(
    state: &'a TeamState,
    op: &'a Op,
    device: DeviceId,
) -> Result<&'a SignerPublic, Refusal> {
    match op {
        Op::Genesis {
            device: new,
            device_keys,
            ..
        }
        | Op::MemberJoin {
            device: new,
            device_keys,
            ..
        } => {
            if *new == device {
                Ok(device_keys.signer())
            } else {
                Err(Refusal::SignerUnknown)
            }
        }
        _ => state.device_key(device).ok_or(Refusal::SignerUnknown),
    }
}

/// The key of a way back in, from the newest set of ways of the member.
fn way_key(state: &TeamState, member: MemberId, way: Way) -> Option<&SignerPublic> {
    let set = state.member(&member)?.recovery.as_ref()?;
    set.ways.get(&way).map(|keys| &keys.sign)
}

/// Whether `sig` is a signature set of this key over `preimage`. The suite comes from the key, so a set of
/// a weaker suite, or the classic signature alone, does not hold.
fn signed(v: &dyn SignatureVerifier, key: &SignerPublic, preimage: &[u8], sig: &[u8]) -> bool {
    v.verify(SigAlg::Set(key.suite()), key.keys(), preimage, sig)
        .is_ok()
}

/// The members for whom a passkey of the signed list said yes to this entry. `signers` are those whose
/// signatures hold: the passkey of somebody who did not sign says that a person looked, and not at what.
fn persons_of(
    state: &TeamState,
    e: &RawEntry,
    trusted: &TrustedKeys,
    signers: &BTreeSet<MemberId>,
) -> Result<BTreeSet<MemberId>, Refusal> {
    let mut persons = BTreeSet::new();
    for answer in &e.passkeys {
        let party = trusted
            .party()
            .ok_or(Refusal::Passkey(PasskeyRefusal::NoParty))?;
        let mut why = PasskeyRefusal::NotListed;
        let mut found = None;
        for id in signers {
            let listed = state
                .member(id)
                .and_then(|member| member.passkeys.get(&answer.passkey));
            let Some(key) = listed else {
                continue;
            };
            match key.said_yes(answer, e.hash.as_bytes(), party) {
                Ok(()) => found = Some(*id),
                Err(refusal) => why = PasskeyRefusal::Answer(refusal),
            }
        }
        persons.insert(found.ok_or(Refusal::Passkey(why))?);
    }
    Ok(persons)
}

/// Checks the signatures of an entry against the state it will be admitted to and makes the
/// `Proposal` that `admit` takes. `v` is the signature seam (`azlin_seams::SetVerifier` in production, a
/// scheme of their own in tests); `trusted` holds the payments keys and the party of the passkeys; `decoder` decodes the signed
/// bytes (the glue's strict decoder in production, `FakeDecoder` in tests).
///
/// The order of the checks: the account, the size of every part, the integrity of the copy (a copy that
/// is not intact is `Chain(Corrupt)`: fetch it again), the binding of the typed fields to the signed
/// bytes (`BadSignature`), then the signer's signature (`BadSignature`), then each cosignature (the ones
/// that hold are kept, the others dropped), then the passkeys (`Passkey`: one that does not hold refuses
/// the entry).
///
/// Implements planning/architecture.md section 5.9 (the signature fields `sig` and `cosigs`; "the
/// metadata group rejects an entry with a reason for ... a bad signature") and section 12 E1 (every
/// signature is checked over the entry, and the entry is what was signed).
///
/// Caller: the registry glue (inside `MetaDb::apply`, with the strict decoder of S5's contract types),
/// `replay::replay`, the tests; lane S47a calls it as the first step of the production check.
pub fn verify_signatures(
    state: &TeamState,
    e: &RawEntry,
    v: &dyn SignatureVerifier,
    trusted: &TrustedKeys,
    decoder: &dyn EntryDecoder,
) -> Result<Proposal, Refusal> {
    if e.account != state.account() {
        return Err(Refusal::Chain(ChainRefusal::WrongChain));
    }
    check_shape(e)?;
    if entry_hash(&e.preimage) != e.hash {
        return Err(Refusal::Chain(ChainRefusal::Corrupt));
    }
    bind(e, decoder)?;
    let mut members: BTreeSet<MemberId> = BTreeSet::new();
    let signer = match e.signer {
        Signer::Device(device) => {
            let key = device_key(state, &e.op, device)?;
            if !signed(v, key, &e.preimage, &e.sig) {
                return Err(Refusal::BadSignature);
            }
            members.extend(state.device(&device).map(|found| found.member));
            VerifiedSigner::Device {
                device,
                key: key.id(),
            }
        }
        Signer::DelegateKey(id) => {
            let delegation = state
                .delegation(&id)
                .ok_or(Refusal::DelegationDoesNotCover { op: e.op_name() })?;
            if !signed(v, &delegation.key, &e.preimage, &e.sig) {
                return Err(Refusal::BadSignature);
            }
            VerifiedSigner::Delegate(id)
        }
        Signer::PaymentsKey => {
            let holds = trusted
                .payments()
                .iter()
                .any(|key| signed(v, key, &e.preimage, &e.sig));
            if !holds {
                return Err(Refusal::BadSignature);
            }
            VerifiedSigner::Payments
        }
        Signer::Recovery { member, way } => {
            let key = way_key(state, member, way).ok_or(Refusal::SignerUnknown)?;
            if !signed(v, key, &e.preimage, &e.sig) {
                return Err(Refusal::BadSignature);
            }
            members.insert(member);
            VerifiedSigner::Recovery {
                member,
                way,
                key: key.id(),
            }
        }
    };
    let mut cosigners: Vec<CosignedBy> = Vec::new();
    for (by, sig) in &e.cosigs {
        if cosigners.contains(by) {
            continue;
        }
        let (member, key) = match by {
            CosignedBy::Device { device } => match state.device(device) {
                Some(found) => (found.member, found.keys.signer()),
                None => continue,
            },
            CosignedBy::Recovery { member, way } => match way_key(state, *member, *way) {
                Some(key) => (*member, key),
                None => continue,
            },
        };
        let holds = mutant!("teamlog_cosig_hash_unchecked") || signed(v, key, &e.preimage, sig);
        if holds {
            members.insert(member);
            cosigners.push(*by);
        }
    }
    let persons = persons_of(state, e, trusted, &members)?;
    Ok(Proposal::new(e.clone(), signer, cosigners, persons))
}
