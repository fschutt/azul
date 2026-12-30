//! The key inside a security chip that stands beside a device's own (`azlin_regbase::hardware`): when it
//! is named, its signature must be there and must be good, and it never replaces the device's own.

use azlin_regbase::{
    check_hardware, hello_message, proof_message, sign_hello_proof, sign_key_proof,
    verify_hello_proof, verify_key_proof, AccountId, BoundError, DeviceId, DocumentKey, Exporter,
    HardwareChip, HardwareKey, HardwareKind, HardwareRefusal, HardwareSignature, HelloFrom,
    HelloProof, KeyProof, ProofError, ProofKeys, ProofPurpose,
};
use azul_crypto::compat::Es256Key;
use azul_crypto::rng::testing::SeqRng;

use crate::common::{signing_key, Counting};

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const DEVICE: DeviceId = DeviceId::from_bytes([2; 16]);

/// A chip of a test: it signs like a real one, and its secret lives in this process.
struct Chip(Es256Key);

impl Chip {
    fn new(seed: u8) -> Chip {
        Chip(Es256Key::generate(&mut SeqRng::counting(seed, 256)).unwrap())
    }

    fn key(&self) -> HardwareKey {
        HardwareKey::new(
            HardwareKind::P256,
            HardwareChip::SecureEnclave,
            self.0.public_sec1(),
        )
        .unwrap()
    }

    fn sign(&self, message: &[u8]) -> HardwareSignature {
        HardwareSignature::from_bytes(self.0.sign(message).unwrap())
    }
}

fn refresh_message() -> Vec<u8> {
    proof_message(
        ProofPurpose::Refresh,
        &ACCOUNT,
        DEVICE.as_bytes(),
        &Exporter::from_bytes([3; Exporter::LEN]),
    )
}

fn refresh_proof(key: &DocumentKey) -> KeyProof {
    sign_key_proof(
        ProofPurpose::Refresh,
        &ACCOUNT,
        DEVICE.as_bytes(),
        &Exporter::from_bytes([3; Exporter::LEN]),
        key,
        &mut Counting(80),
    )
    .unwrap()
}

fn check_refresh(
    key: &DocumentKey,
    hardware: Option<&HardwareKey>,
    proof: &KeyProof,
) -> Result<(), ProofError> {
    let keys = ProofKeys {
        public: key.public(),
        hardware,
    };
    verify_key_proof(
        ProofPurpose::Refresh,
        &ACCOUNT,
        DEVICE.as_bytes(),
        &Exporter::from_bytes([3; Exporter::LEN]),
        &keys,
        proof,
    )
}

#[test]
fn a_named_hardware_key_must_sign_the_refresh() {
    let (key, chip) = (signing_key(1), Chip::new(10));
    let own = refresh_proof(&key);
    let named = chip.key();
    let good = own.clone().with_hardware(chip.sign(&refresh_message()));
    assert_eq!(check_refresh(&key, Some(&named), &good), Ok(()));

    // named and missing
    assert_eq!(
        check_refresh(&key, Some(&named), &own),
        Err(ProofError::Hardware(HardwareRefusal::Missing))
    );
    // named and wrong: another chip, and this chip over another message
    let wrong = [
        Chip::new(11).sign(&refresh_message()),
        chip.sign(b"something else"),
        HardwareSignature::from_bytes([0; HardwareSignature::LEN]),
    ];
    for signature in wrong {
        assert_eq!(
            check_refresh(&key, Some(&named), &own.clone().with_hardware(signature)),
            Err(ProofError::Hardware(HardwareRefusal::Wrong))
        );
    }
    // it signed and no row names it
    assert_eq!(
        check_refresh(&key, None, &good),
        Err(ProofError::Hardware(HardwareRefusal::NotNamed))
    );
}

/// The chip's signature stands beside the device's own and never in its place: with a good one from the
/// chip, a proof of another device key is as bad as without it.
#[test]
fn a_hardware_key_does_not_replace_the_devices_own() {
    let (key, chip) = (signing_key(1), Chip::new(10));
    let named = chip.key();
    let foreign = refresh_proof(&signing_key(2)).with_hardware(chip.sign(&refresh_message()));
    assert_eq!(
        check_refresh(&key, Some(&named), &foreign),
        Err(ProofError::Bad)
    );
}

/// The same for `hello`: what the chip signs has the exporter of the connection in it, so its signature
/// from another connection is refused.
#[test]
fn a_chips_signature_from_another_connection_is_refused() {
    let (key, chip) = (signing_key(1), Chip::new(10));
    let from = HelloFrom::Device(DEVICE);
    let (here, there) = (
        Exporter::from_bytes([5; Exporter::LEN]),
        Exporter::from_bytes([6; Exporter::LEN]),
    );
    let own: HelloProof =
        sign_hello_proof(&from, &ACCOUNT, &here, &key, &mut Counting(81)).unwrap();
    let check = |proof: &HelloProof| {
        verify_hello_proof(
            &from,
            &ACCOUNT,
            &here,
            &key.public().id(),
            Some(&chip.key()),
            proof,
        )
    };
    let good = own
        .clone()
        .with_hardware(chip.sign(&hello_message(&from, &ACCOUNT, &here)));
    assert_eq!(check(&good), Ok(()));
    let moved = own
        .clone()
        .with_hardware(chip.sign(&hello_message(&from, &ACCOUNT, &there)));
    assert_eq!(
        check(&moved),
        Err(ProofError::Hardware(HardwareRefusal::Wrong))
    );
    assert_eq!(
        check(&own),
        Err(ProofError::Hardware(HardwareRefusal::Missing))
    );
}

/// The table of the module: what is named against what came.
#[test]
fn what_is_named_and_what_came_must_fit() {
    let chip = Chip::new(10);
    let (key, good) = (chip.key(), chip.sign(b"m"));
    assert_eq!(check_hardware(None, None, b"m"), Ok(()));
    assert_eq!(check_hardware(Some(&key), Some(&good), b"m"), Ok(()));
    assert_eq!(
        check_hardware(Some(&key), Some(&good), b"n"),
        Err(HardwareRefusal::Wrong)
    );
    assert_eq!(
        check_hardware(Some(&key), None, b"m"),
        Err(HardwareRefusal::Missing)
    );
    assert_eq!(
        check_hardware(None, Some(&good), b"m"),
        Err(HardwareRefusal::NotNamed)
    );
}

/// Bytes that are no point of the curve are no key, and a point has one form: 65 bytes that begin with
/// 0x04.
#[test]
fn a_hardware_key_is_a_point_in_one_form() {
    let public = *Chip::new(10).0.public_sec1();
    let make = |bytes: &[u8]| HardwareKey::new(HardwareKind::P256, HardwareChip::Tpm, bytes);
    assert!(make(&public).is_ok());
    let mut off_the_curve = public;
    off_the_curve[64] ^= 1;
    assert_eq!(
        make(&off_the_curve),
        Err(BoundError::BadKey {
            what: "HardwareKey"
        })
    );
    assert!(make(&[0; HardwareKey::PUBLIC_LEN]).is_err());
    // the short form: 0x02 or 0x03 and one coordinate
    let mut short = vec![0x02 | (public[64] & 1)];
    short.extend_from_slice(&public[1..33]);
    assert!(matches!(
        make(&short),
        Err(BoundError::WrongLength { len: 33, .. })
    ));
}

/// The numbers on the wire: a number nobody gave is refused, so a new kind of key is never taken for
/// P-256.
#[test]
fn an_unknown_kind_or_chip_is_none() {
    for kind in HardwareKind::ALL {
        assert_eq!(
            HardwareKind::from_number(u64::from(kind.number())),
            Some(kind)
        );
    }
    for chip in HardwareChip::ALL {
        assert_eq!(
            HardwareChip::from_number(u64::from(chip.number())),
            Some(chip)
        );
    }
    for number in [0, 9, 256 + 1, u64::MAX] {
        assert_eq!(HardwareKind::from_number(number), None, "{number}");
        assert_eq!(HardwareChip::from_number(number), None, "{number}");
    }
}
