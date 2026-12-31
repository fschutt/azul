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
//! One signature that does not hold refuses the whole entry, also when it is the one of somebody who signed along.
//! Who signed along decides how long an order waits, and the hash of the entry does not cover it. So an entry
//! that stands in the log has only signatures that hold, and a server cannot add one that a reader would leave
//! out and another one count.
//!
//! The state has to be settled to the time of the entry ([`crate::settle`]) before its signatures are checked:
//! Anna's new paper signs from the moment on in which its wait is over.

use std::collections::BTreeSet;

use azlin_chain::ChainRefusal;
use azlin_regbase::{CosignedBy, PasskeyProof, SignerPublic, Way};
use azlin_seams::{
    max_sig_len, mutant, ByteCount, DeviceId, Hash48, MemberId, SigAlg, SignatureVerifier,
};

use crate::admit::{Invalid, Refusal};
use crate::carry::first_signer;
use crate::decode::{canonical_of, EntryDecoder};
use crate::hash::entry_hash;
use crate::ops::{names_hash, Op, OpName, SEALED_MAX};
use crate::passkeys::PasskeyRefusal;
use crate::proposal::{
    Comes, Proposal, RawEntry, Signer, TrustedKeys, VerifiedSigner, ASSERTIONS_MAX, COSIGS_MAX,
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
/// `admit` reads (the account, the position, the claimed time, the restore epoch, the signer, the op, the hash
/// of the names) must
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
        && signed.op == e.op
        && signed.names == e.names;
    if bound && has_its_names(e) {
        Ok(())
    } else {
        Err(Refusal::BadSignature)
    }
}

/// Whether the sealed names beside the entry are the ones that it signs. Names that are missing are the fault of
/// whoever gave the entry and not of its author: the entry counts, and the reader asks somebody else for them. A
/// server that takes a new entry refuses it without them ([`crate::check_change`]), or they would be lost.
fn has_its_names(e: &RawEntry) -> bool {
    match (&e.names, &e.sealed) {
        (_, None) => true,
        (Some(signed), Some(sealed)) => names_hash(sealed) == *signed,
        (None, Some(_)) => false,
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

/// The key that a signature has to hold for.
enum KeyOf<'a> {
    /// This one.
    This(&'a SignerPublic),
    /// One of the keys of the payments service.
    Payments,
}

/// The order of an entry with everything that its signers gave. As a rule that is the entry itself. When the entry carries an
/// order, it is the one inside, and all signatures beside the entry are over that one.
struct Signed<'a> {
    op: &'a Op,
    signer: Signer,
    /// What each of them has signed.
    bytes: &'a [u8],
    /// What the passkeys have answered to.
    hash: Hash48,
    /// The signatures of the first signer.
    first: &'a [u8],
    /// The others.
    beside: Vec<&'a (CosignedBy, Vec<u8>)>,
}

/// Finds the order of an entry, and which signatures belong to whom.
fn order_of(e: &RawEntry) -> Result<Signed<'_>, Refusal> {
    let mut beside: Vec<&(CosignedBy, Vec<u8>)> = Vec::new();
    for one in &e.cosigs {
        if beside.iter().any(|(other, _)| *other == one.0) {
            return Err(Refusal::Invalid(Invalid::Args(
                "one of those who signed along stands in the entry twice",
            )));
        }
        beside.push(one);
    }
    let Op::OrderCarry { order } = &e.op else {
        return Ok(Signed {
            op: &e.op,
            signer: e.signer,
            bytes: &e.preimage,
            hash: e.hash,
            first: &e.sig,
            beside,
        });
    };
    let says = order.says();
    // The entry itself has the signature of the device that carries the order. So the first signer stands among the others.
    let first = first_signer(&says.signer).ok_or(Refusal::RoleMaySignNo {
        op: OpName::OrderCarry,
        role: None,
    })?;
    // Whoever gave the entry has left his signature out: nobody signs which ones stand beside an entry.
    let place = beside.iter().position(|(by, _)| *by == first);
    let (_, first) = beside.remove(place.ok_or(Refusal::BadSignature)?);
    Ok(Signed {
        op: &says.op,
        signer: says.signer,
        bytes: order.as_bytes(),
        hash: order.hash(),
        first,
        beside,
    })
}

/// The device that carries the order of this entry, and its key. `None`: the entry is the order.
fn carrier_of<'a>(
    state: &'a TeamState,
    e: &RawEntry,
) -> Result<Option<(DeviceId, &'a SignerPublic)>, Refusal> {
    if !matches!(e.op, Op::OrderCarry { .. }) {
        return Ok(None);
    }
    match e.signer {
        Signer::Device(device) => {
            let key = state.device_key(device).ok_or(Refusal::SignerUnknown)?;
            Ok(Some((device, key)))
        }
        Signer::DelegateKey(_) | Signer::PaymentsKey | Signer::Recovery { .. } => {
            Err(Refusal::RoleMaySignNo {
                op: OpName::OrderCarry,
                role: None,
            })
        }
    }
}

fn comes(carrier: Option<(DeviceId, &SignerPublic)>) -> Comes {
    match carrier {
        None => Comes::ByItself,
        Some((by, key)) => Comes::Carried { by, key: key.id() },
    }
}

/// Who signed an order first, by what it and the state say, and with which key.
struct Named<'a> {
    signer: VerifiedSigner,
    key: KeyOf<'a>,
    /// The member behind the key. A key that joins with this entry has none yet.
    member: Option<MemberId>,
}

fn signer_of<'a>(state: &'a TeamState, signer: Signer, op: &'a Op) -> Result<Named<'a>, Refusal> {
    match signer {
        Signer::Device(device) => {
            let key = device_key(state, op, device)?;
            Ok(Named {
                signer: VerifiedSigner::Device {
                    device,
                    key: key.id(),
                },
                key: KeyOf::This(key),
                member: state.device(&device).map(|found| found.member),
            })
        }
        Signer::DelegateKey(id) => {
            let delegation = state
                .delegation(&id)
                .ok_or(Refusal::DelegationDoesNotCover { op: op.name() })?;
            Ok(Named {
                signer: VerifiedSigner::Delegate(id),
                key: KeyOf::This(&delegation.key),
                member: None,
            })
        }
        Signer::PaymentsKey => Ok(Named {
            signer: VerifiedSigner::Payments,
            key: KeyOf::Payments,
            member: None,
        }),
        Signer::Recovery { member, way } => {
            let key = way_key(state, member, way).ok_or(Refusal::SignerUnknown)?;
            Ok(Named {
                signer: VerifiedSigner::Recovery {
                    member,
                    way,
                    key: key.id(),
                },
                key: KeyOf::This(key),
                member: Some(member),
            })
        }
    }
}

/// Everybody who signed along, each with his member and his key.
fn cosigners_of<'a>(
    state: &'a TeamState,
    beside: &[&(CosignedBy, Vec<u8>)],
) -> Result<Vec<(CosignedBy, MemberId, &'a SignerPublic)>, Refusal> {
    let mut cosigners = Vec::with_capacity(beside.len());
    for (by, _) in beside {
        let found = match by {
            CosignedBy::Device { device } => state
                .device(device)
                .map(|found| (found.member, found.keys.signer())),
            CosignedBy::Recovery { member, way } => {
                way_key(state, *member, *way).map(|key| (*member, key))
            }
        };
        let (member, key) = found.ok_or(Refusal::SignerUnknown)?;
        cosigners.push((*by, member, key));
    }
    Ok(cosigners)
}

/// The members for whom a passkey of the signed list said yes to the order with this hash. `signers` are those whose
/// signatures hold: the passkey of somebody who did not sign says that a person looked, and not at what.
fn persons_of(
    state: &TeamState,
    passkeys: &[PasskeyProof],
    hash: &Hash48,
    trusted: &TrustedKeys,
    signers: &BTreeSet<MemberId>,
) -> Result<BTreeSet<MemberId>, Refusal> {
    let mut persons = BTreeSet::new();
    for answer in passkeys {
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
            match key.said_yes(answer, hash.as_bytes(), party) {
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
/// bytes (`BadSignature`), then the signer's signature (`BadSignature`), then each cosignature
/// (`SignerUnknown`, `BadSignature`), then the passkeys (`Passkey`). One that does not hold refuses the entry.
///
/// When the entry carries an order, its own signature is the one of the device that carries it. All the others, the first
/// signer's too, and the passkeys are asked for the order.
///
/// Nobody signs which signatures and passkeys stand beside an entry. Example: a server leaves out Anna's passkey. Then her order
/// waits for a day on the device that reads it, and for everybody else it counted at once. The two states have different hashes,
/// so the device sees it as soon as it compares its own with the signed head, and asks for the entries again.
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
    let carrier = carrier_of(state, e)?;
    if let Some((_, key)) = carrier {
        if !signed(v, key, &e.preimage, &e.sig) {
            return Err(Refusal::BadSignature);
        }
    }
    let order = order_of(e)?;
    let named = signer_of(state, order.signer, order.op)?;
    let holds = match named.key {
        KeyOf::This(key) => signed(v, key, order.bytes, order.first),
        KeyOf::Payments => trusted
            .payments()
            .iter()
            .any(|key| signed(v, key, order.bytes, order.first)),
    };
    if !holds {
        return Err(Refusal::BadSignature);
    }
    let cosigners = cosigners_of(state, &order.beside)?;
    for ((_, _, key), (_, sig)) in cosigners.iter().zip(&order.beside) {
        let holds = mutant!("teamlog_cosig_hash_unchecked") || signed(v, key, order.bytes, sig);
        if !holds {
            return Err(Refusal::BadSignature);
        }
    }
    let mut members: BTreeSet<MemberId> = cosigners.iter().map(|(_, member, _)| *member).collect();
    members.extend(named.member);
    let persons = persons_of(state, &e.passkeys, &order.hash, trusted, &members)?;
    let cosigners = cosigners.into_iter().map(|(by, _, _)| by).collect();
    let comes = comes(carrier);
    Ok(Proposal::new(
        e.clone(),
        named.signer,
        cosigners,
        persons,
        comes,
    ))
}

/// The witness for an entry that this machine has checked before and keeps in its own store. No signature is
/// checked again: a metadata node that starts reads its log back, and the log of a big team has hundreds of
/// thousands of entries.
///
/// Implements planning/architecture.md section 5.9 ("the metadata group applies each entry once, as it
/// arrives").
///
/// Caller: `replay::apply_stored`. A device never comes here: what it reads was sent by a server.
pub(crate) fn as_stored(state: &TeamState, e: &RawEntry) -> Result<Proposal, Refusal> {
    if e.account != state.account() {
        return Err(Refusal::Chain(ChainRefusal::WrongChain));
    }
    let carrier = carrier_of(state, e)?;
    let order = order_of(e)?;
    let named = signer_of(state, order.signer, order.op)?;
    let cosigners = cosigners_of(state, &order.beside)?;
    let mut members: BTreeSet<MemberId> = cosigners.iter().map(|(_, member, _)| *member).collect();
    members.extend(named.member);
    let mut persons = BTreeSet::new();
    for answer in &e.passkeys {
        let whose = members.iter().find(|id| {
            state
                .member(id)
                .is_some_and(|member| member.passkeys.contains_key(&answer.passkey))
        });
        persons.insert(*whose.ok_or(Refusal::Passkey(PasskeyRefusal::NotListed))?);
    }
    let cosigners = cosigners.into_iter().map(|(by, _, _)| by).collect();
    let comes = comes(carrier);
    Ok(Proposal::new(
        e.clone(),
        named.signer,
        cosigners,
        persons,
        comes,
    ))
}
