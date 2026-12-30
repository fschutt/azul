//! Who may use a credential (planning/architecture.md section 5.11). A credential is written into the
//! body of `hello` and can be copied from there, so it names the key of its device or app, and `hello`
//! carries that key's signature over the connection. These tests are the acts of somebody who has the
//! credential and not the key. A link and a request have no key; their credential says so.
//!
//! A device may have a second key inside a chip. Its credential then names both, and both must sign.

use azlin_cbor::{decode, encode, DecodeError, IntMap, IntMapBuilder, ShapeError, Value};
use azlin_creds::{
    verify_credential, verify_credential_bytes, verify_credential_with, AppPerms, AppScope,
    CredError, Credential, CredentialClaims, CredentialIssuer, Holder, IssueError, LinkRef,
    RequestRef, Scope, Scopes, Shown, WireError,
};
use azlin_regbase::{
    document_verifier, DeviceId, DocumentKey, Exporter, HardwareChip, HardwareKey, HardwareRefusal,
    HardwareSignature, HelloFrom, HelloProof, MemberId, ProofError,
};

use crate::support::*;

/// The answer to `credential`, signed by the fixture's keys and shown by `proof` on the fixture's
/// connection. The three entry points give one answer.
fn answer(credential: &Credential, proof: Option<&HelloProof>) -> Result<(), CredError> {
    let f = fixture();
    let shown = Shown {
        exporter: &EXPORTER,
        proof,
    };
    let groups = placement();
    let one = verify_credential(
        credential,
        &shown,
        &f.anchors,
        &groups,
        now(ISSUED),
        &f.rules,
    );
    let with = verify_credential_with(
        &document_verifier(),
        credential,
        &shown,
        &f.anchors,
        &groups,
        now(ISSUED),
        &f.rules,
    );
    let bytes = credential.encode().expect("encodes");
    let from_bytes =
        verify_credential_bytes(&bytes, &shown, &f.anchors, &groups, now(ISSUED), &f.rules);
    let one = one.map(drop);
    assert_eq!(with.map(drop), one);
    assert_eq!(from_bytes.map(drop), one);
    one
}

fn signed(claims: CredentialClaims) -> Credential {
    let f = fixture();
    signed_credential(&f.cred, &f.cert, claims)
}

fn of_the_device() -> Credential {
    signed(claims_of(grant()))
}

fn app_scopes() -> Scopes {
    Scopes::new(vec![Scope::App(AppScope {
        space: azlin_regbase::SpaceId::from_bytes([9; 16]),
        perms: AppPerms::READ,
    })])
    .expect("one scope")
}

fn link_scopes() -> Scopes {
    Scopes::new(vec![Scope::LinkRead {
        link: LinkRef::from_bytes([1; 16]),
    }])
    .expect("one scope")
}

fn from_device(key: &DocumentKey) -> HelloProof {
    hello(&HelloFrom::Device(DEVICE), &EXPORTER, key)
}

fn refused(e: ProofError) -> Result<(), CredError> {
    Err(CredError::Proof(e))
}

/// Another device of the same account shows this device's credential with its own key; and it shows the
/// credential with this device's public key, which is no secret, beside a signature of its own.
#[test]
fn a_device_with_another_key_than_its_credential_names_is_refused() {
    let credential = of_the_device();
    let own = from_device(device_key());
    assert_eq!(answer(&credential, Some(&own)), Ok(()), "the control");

    let other = from_device(&document_key(33));
    assert_eq!(
        answer(&credential, Some(&other)),
        refused(ProofError::OtherKey)
    );
    let borrowed = HelloProof {
        public: device_key().public().clone(),
        ..other
    };
    assert_eq!(
        answer(&credential, Some(&borrowed)),
        refused(ProofError::Bad)
    );
}

/// Whoever copied a credential, from a log or from the memory of a proxy, has nothing to show beside it.
#[test]
fn a_copied_credential_without_the_key_is_refused() {
    let app = signed(as_app(claims_of(grant()), app_scopes()));
    for (what, credential) in [("a device's", of_the_device()), ("an app's", app)] {
        assert_eq!(
            answer(&credential, None),
            refused(ProofError::Missing),
            "{what}"
        );
    }
}

/// A node that a device says `hello` to passes the credential and the proof on to another node, as its
/// own `hello`: it has another connection there, and the signature is over the first one. The proof of
/// another device id, of the same key as an app, and with a changed signature are refused too.
#[test]
fn a_proof_from_another_connection_is_refused() {
    let credential = of_the_device();
    let device = HelloFrom::Device(DEVICE);
    let elsewhere = Exporter::from_bytes([0x3C; 64]);
    let mut changed = from_device(device_key());
    changed.signature = spoiled(&changed.signature);
    for (what, proof) in [
        (
            "another connection",
            hello(&device, &elsewhere, device_key()),
        ),
        (
            "another device id",
            hello(
                &HelloFrom::Device(DeviceId::from_bytes([0x34; 16])),
                &EXPORTER,
                device_key(),
            ),
        ),
        (
            "the same 16 bytes as an app's id",
            hello(
                &HelloFrom::App(MemberId::from_bytes(*DEVICE.as_bytes())),
                &EXPORTER,
                device_key(),
            ),
        ),
        ("a changed signature", changed),
    ] {
        assert_eq!(
            answer(&credential, Some(&proof)),
            refused(ProofError::Bad),
            "{what}"
        );
    }
}

/// An app principal shows its credential with its own key. Its member id stands in the signed bytes, not
/// a device's.
#[test]
fn an_app_shows_its_credential_with_its_own_key() {
    let credential = signed(as_app(claims_of(grant()), app_scopes()));
    let app = HelloFrom::App(MEMBER);
    let own = hello(&app, &EXPORTER, app_key());
    assert_eq!(answer(&credential, Some(&own)), Ok(()));
    let of_a_device = hello(&app, &EXPORTER, device_key());
    assert_eq!(
        answer(&credential, Some(&of_a_device)),
        refused(ProofError::OtherKey)
    );
    let of_another_app = hello(
        &HelloFrom::App(MemberId::from_bytes([0x23; 16])),
        &EXPORTER,
        app_key(),
    );
    assert_eq!(
        answer(&credential, Some(&of_another_app)),
        refused(ProofError::Bad)
    );
}

/// "Whoever has it" is for a link and a request, which have no key. A device's or an app's credential
/// that says so is refused by the issuer, so none is made, and by the verifier, so none counts; and a
/// link's credential that names a key is refused the same way: nobody would ask for the proof.
#[test]
fn a_device_credential_that_anybody_may_use_is_refused() {
    let anybody = |mut c: CredentialClaims| {
        c.holder = Holder::WhoeverHasIt;
        c
    };
    let named = |mut c: CredentialClaims| {
        c.holder = Holder::Key(device_key().public().id());
        c
    };
    let f = fixture();
    let issuer = CredentialIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the probe verifies");
    let own = from_device(device_key());
    for (what, claims) in [
        ("a device's", anybody(claims_of(grant()))),
        (
            "an app's",
            anybody(as_app(claims_of(grant()), app_scopes())),
        ),
        (
            "a link's that names a key",
            named(as_link(claims_of(grant()), Some(link_scopes()))),
        ),
    ] {
        let mut wanted = grant();
        wanted.device = claims.device;
        wanted.family = claims.family;
        wanted.scopes = claims.scopes.clone();
        wanted.holder = claims.holder;
        assert_eq!(
            issuer.issue(wanted, &mut ent()).err(),
            Some(IssueError::Claims(CredError::Malformed)),
            "{what}: the issuer"
        );
        let credential = signed(claims);
        for proof in [None, Some(&own)] {
            assert_eq!(
                answer(&credential, proof),
                Err(CredError::Malformed),
                "{what}: the verifier"
            );
        }
    }
}

/// A link and a request are shown without a proof. A proof beside them is refused and not skipped:
/// whoever sent it believes it was checked.
#[test]
fn a_link_is_shown_without_a_proof() {
    let request = Scopes::new(vec![Scope::RequestUpload {
        request: RequestRef::from_bytes([2; 16]),
    }])
    .expect("one scope");
    let own = from_device(device_key());
    for scopes in [link_scopes(), request] {
        let credential = signed(as_link(claims_of(grant()), Some(scopes)));
        assert_eq!(answer(&credential, None), Ok(()));
        assert_eq!(
            answer(&credential, Some(&own)),
            refused(ProofError::NotNamed)
        );
    }
}

/// The payload `map` as a credential of the fixture: what the decoder says, and what the verifier says
/// to the device that shows it with its own proof.
fn crafted(map: IntMapBuilder) -> (Option<WireError>, Option<CredError>) {
    let f = fixture();
    let bytes = craft_credential(&f.cred, &f.cert, &map.build().expect("a payload"));
    let verdict = verify_credential_bytes(
        &bytes,
        &shown(),
        &f.anchors,
        &placement(),
        now(ISSUED),
        &f.rules,
    );
    (Credential::decode(&bytes).err(), verdict.err())
}

/// There is no way to leave the question open: a payload without the claim is refused by name, and so is
/// a holder that is neither of the two kinds or half of one.
#[test]
fn a_credential_that_does_not_say_who_may_use_it_is_refused() {
    let claims = claims_of(grant());
    let base = || payload_map_without_holder(&claims);
    let malformed = Some(CredError::Malformed);
    assert_eq!(
        crafted(base().put(13, holder_value(&claims.holder)).crit(&[13])),
        (None, None),
        "the control"
    );
    assert_eq!(
        crafted(base()),
        (Some(WireError::Shape(ShapeError::Missing(13))), malformed)
    );
    let id = Value::Bytes(device_key().public().id().as_bytes().to_vec());
    let holder = |entries: &[(u64, Value)]| {
        let map = entries
            .iter()
            .fold(IntMapBuilder::new(), |b, (k, v)| b.put(*k, v.clone()));
        base().put(13, map.build().expect("a holder"))
    };
    for (what, map, expected) in [
        (
            "a third kind",
            holder(&[(1, Value::Uint(3)), (2, id.clone())]),
            WireError::OutOfRange(1),
        ),
        (
            "a key without its id",
            holder(&[(1, Value::Uint(1))]),
            WireError::Shape(ShapeError::Missing(2)),
        ),
        (
            "whoever has it, and an id beside",
            holder(&[(1, Value::Uint(2)), (2, id.clone())]),
            WireError::UnknownField(2),
        ),
    ] {
        assert_eq!(crafted(map), (Some(expected), malformed), "{what}");
    }
    let short = holder(&[(1, Value::Uint(1)), (2, Value::Bytes(vec![1; 47]))]);
    assert!(matches!(
        crafted(short),
        (Some(WireError::Shape(_)), Some(CredError::Malformed))
    ));
}

/// The keys a reader must understand, as the payload lists them.
fn must_understand(credential: &Credential) -> Vec<u64> {
    let value = decode(credential.payload(), &BIG).expect("the payload");
    let map = IntMap::new(&value).expect("a map");
    map.crit_keys().expect("a list")
}

/// A reader of an older version would skip a claim it does not know, and take a credential that names a
/// key for one that anybody may use. So both claims are listed as such that must be understood.
#[test]
fn a_reader_that_does_not_know_the_holder_must_refuse() {
    assert_eq!(must_understand(&of_the_device()), [13]);
    let link = signed(as_link(claims_of(grant()), Some(link_scopes())));
    assert_eq!(must_understand(&link), [13]);
    assert_eq!(must_understand(&signed(with_a_chip())), [12, 13]);
}

/// The claims of a device whose chip holds a second key.
fn with_a_chip() -> CredentialClaims {
    let mut claims = claims_of(grant());
    claims.hardware = Some(chip_key(HardwareChip::ALL[0]));
    claims
}

/// The credential names a key in the device's chip: the device's own signature is not enough. Without
/// the chip's signature, with another one, and with one that no credential asked for, the answer is no.
#[test]
fn a_named_hardware_key_must_sign() {
    let credential = signed(with_a_chip());
    let own = from_device(device_key());
    assert_eq!(
        answer(&credential, Some(&own)),
        refused(ProofError::Hardware(HardwareRefusal::Missing))
    );
    for bytes in [[0u8; 64], [1; 64], [0xFF; 64]] {
        let wrong = own
            .clone()
            .with_hardware(HardwareSignature::from_bytes(bytes));
        assert_eq!(
            answer(&credential, Some(&wrong)),
            refused(ProofError::Hardware(HardwareRefusal::Wrong))
        );
        assert_eq!(
            answer(&of_the_device(), Some(&wrong)),
            refused(ProofError::Hardware(HardwareRefusal::NotNamed)),
            "no chip is named and one signed"
        );
    }
    // the chip does not replace the device's key: with a bad signature of the device it is not asked
    let mut bad = own.with_hardware(HardwareSignature::from_bytes([1; 64]));
    bad.signature = spoiled(&bad.signature);
    assert_eq!(answer(&credential, Some(&bad)), refused(ProofError::Bad));
}

/// The same claim twice, for example a chip of the owner and one of a thief: the bytes are refused, so
/// there is no question which of the two counts.
#[test]
fn a_hardware_key_named_twice_is_refused() {
    let f = fixture();
    let payload = signed(with_a_chip()).payload().to_vec();
    let entry = {
        let key = chip_key(HardwareChip::ALL[0]);
        let value = hardware_value(
            u64::from(key.kind().number()),
            u64::from(key.chip().number()),
            key.public(),
        );
        [vec![0x0c], encode(&value, &BIG).expect("encodes")].concat()
    };
    let at_entry = payload
        .windows(entry.len())
        .position(|window| window == entry)
        .expect("the claim is in the payload");
    let mut twice = payload.clone();
    twice.splice(at_entry..at_entry, entry.iter().copied());
    assert_eq!(twice[0], 0xad, "a map of thirteen entries");
    twice[0] = 0xae;
    for (payload, expected) in [
        (&payload, None),
        (&twice, Some(WireError::Cbor(DecodeError::DuplicateMapKey))),
    ] {
        let sig = f.cred.over(&azlin_creds::CREDENTIAL_V3, payload);
        let cert = f.cert.to_value().expect("the certificate");
        let bytes = wrapped(payload, cert, sig.as_bytes());
        assert_eq!(Credential::decode(&bytes).err(), expected);
    }
}

/// Only a device has a chip; and a kind, a chip or a key this build does not know is refused, not
/// skipped, because a skipped one would count as "no second key".
#[test]
fn a_hardware_key_is_a_devices_and_of_a_known_kind() {
    let mut app = as_app(claims_of(grant()), app_scopes());
    app.hardware = with_a_chip().hardware;
    let own = hello(&HelloFrom::App(MEMBER), &EXPORTER, app_key());
    assert_eq!(answer(&signed(app), Some(&own)), Err(CredError::Malformed));

    let point = *chip_key(HardwareChip::ALL[0]).public();
    let claims = claims_of(grant());
    let naming = |kind: u64, chip: u64, public: &[u8]| {
        crafted(payload_map(&claims).put(12, hardware_value(kind, chip, public)))
    };
    let known = HardwareChip::ALL.map(|chip| u64::from(chip.number()));
    for chip in known {
        assert_eq!(
            naming(1, chip, &point),
            (
                None,
                Some(CredError::Proof(ProofError::Hardware(
                    HardwareRefusal::Missing
                )))
            ),
            "chip {chip} is known, and its signature is not there"
        );
    }
    let malformed = Some(CredError::Malformed);
    assert_eq!(
        naming(99, known[0], &point),
        (Some(WireError::OutOfRange(1)), malformed)
    );
    assert_eq!(
        naming(1, 99, &point),
        (Some(WireError::OutOfRange(2)), malformed)
    );
    let mut off_the_curve = point;
    off_the_curve[HardwareKey::PUBLIC_LEN - 1] ^= 1;
    for bad in [&point[..33], &point[1..], &off_the_curve[..]] {
        assert_eq!(
            naming(1, known[0], bad),
            (Some(WireError::Malformed), malformed)
        );
    }
}
