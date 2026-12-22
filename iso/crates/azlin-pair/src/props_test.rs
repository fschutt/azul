//! Properties over many generated cases: the check code and the proofs bind every part of the
//! transcript, a pairing code reads back exactly and only as written, a sealed frame opens only
//! unchanged, in order, on its own connection. The cases come from a SHA-256 counter, so every
//! run sees the same ones.

use crate::device::{DeviceInfo, Method, Platform, SoftwareKey, Tier};
use crate::qr::QrPayload;
use crate::transcript::{digits, pair_key, proof, Parts, Role, Transcript};
use crate::wire::{Direction, Sealer};
use crate::{PairError, Secret32};

/// Deterministic test bytes: SHA-256 of a label and a counter.
struct Gen {
    label: &'static str,
    n: u64,
}

impl Gen {
    fn new(label: &'static str) -> Gen {
        Gen { label, n: 0 }
    }

    fn bytes32(&mut self) -> [u8; 32] {
        self.n += 1;
        crate::bytes::sha256(format!("{}:{}", self.label, self.n).as_bytes())
    }

    fn below(&mut self, n: u64) -> u64 {
        let b = self.bytes32();
        u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) % n
    }
}

fn phone(g: &mut Gen) -> DeviceInfo {
    let key = loop {
        if let Ok(k) = SoftwareKey::from_seed(g.bytes32(), Method::Face, Tier::Strong) {
            break k;
        }
    };
    DeviceInfo::approver("Phone", Platform::Ios, &key)
}

/// One side's view of a pairing: everything a transcript holds.
#[derive(Clone)]
struct View {
    expires: i64,
    suite: u16,
    computer: [u8; 32],
    phone: [u8; 32],
    sealed: [u8; 32],
    phone_kem: [u8; 32],
    computer_info: DeviceInfo,
    phone_info: DeviceInfo,
}

impl View {
    fn random(g: &mut Gen) -> View {
        View {
            expires: 1_792_000_000 + g.below(1_000_000) as i64,
            suite: 3,
            computer: g.bytes32(),
            phone: g.bytes32(),
            sealed: g.bytes32(),
            phone_kem: g.bytes32(),
            computer_info: DeviceInfo::asker("Computer", Platform::Macos),
            phone_info: phone(g),
        }
    }

    fn transcript(&self) -> Transcript {
        Transcript::new(&Parts {
            expires: self.expires,
            computer: &self.computer,
            phone: &self.phone,
            suite: self.suite,
            phone_kem: &self.phone_kem,
            sealed: &self.sealed,
            computer_info: &self.computer_info,
            phone_info: &self.phone_info,
        })
    }
}

#[test]
fn the_check_codes_differ_when_a_third_device_dialed_first() {
    let mut g = Gen::new("third-device");
    let mut equal = 0;
    for _ in 0..200 {
        let secret = Secret32::from_bytes(g.bytes32());
        let owner = View::random(&mut g);
        // the third device saw the same code (same secret, same computer) but is another
        // endpoint with keys of its own
        let third = View {
            phone: g.bytes32(),
            phone_kem: g.bytes32(),
            phone_info: phone(&mut g),
            ..owner.clone()
        };
        let (a, b) = (owner.transcript(), third.transcript());
        assert_ne!(
            proof(&secret, Role::Phone, &a),
            proof(&secret, Role::Phone, &b)
        );
        assert_ne!(
            proof(&secret, Role::Computer, &a),
            proof(&secret, Role::Computer, &b)
        );
        if digits(&secret, &a) == digits(&secret, &b) {
            equal += 1;
        }
    }
    // six digits collide one time in a million: none in 200 cases
    assert_eq!(equal, 0);
}

#[test]
fn every_part_of_the_transcript_changes_the_proofs_the_code_and_the_pair_key() {
    let mut g = Gen::new("every-part");
    for _ in 0..50 {
        let secret = Secret32::from_bytes(g.bytes32());
        let shared = Secret32::from_bytes(g.bytes32());
        let base = View::random(&mut g);
        let t0 = base.transcript();
        let mut changed = Vec::new();
        let mut v = base.clone();
        v.expires += 1;
        changed.push(v);
        for i in 0..4 {
            let mut v = base.clone();
            let field = match i {
                0 => &mut v.computer,
                1 => &mut v.phone,
                2 => &mut v.sealed,
                _ => &mut v.phone_kem,
            };
            field[g.below(32) as usize] ^= 1 << g.below(8);
            changed.push(v);
        }
        let mut v = base.clone();
        v.phone_info.name.push('x');
        changed.push(v);
        let mut v = base.clone();
        v.computer_info.platform = Platform::Linux;
        changed.push(v);
        let mut v = base.clone();
        v.phone_info.tier = Tier::Convenience;
        changed.push(v);
        let mut v = base.clone();
        v.phone_info.attestation.push(vec![1]);
        changed.push(v);
        let mut v = base.clone();
        v.suite += 1;
        changed.push(v);
        for v in changed {
            let t = v.transcript();
            assert_ne!(t, t0);
            assert_ne!(
                proof(&secret, Role::Phone, &t),
                proof(&secret, Role::Phone, &t0)
            );
            assert_ne!(
                pair_key(&secret, &shared, &t),
                pair_key(&secret, &shared, &t0)
            );
        }
        // and the roles' proofs and another secret differ too
        assert_ne!(
            proof(&secret, Role::Phone, &t0),
            proof(&secret, Role::Computer, &t0)
        );
        let other = Secret32::from_bytes(g.bytes32());
        assert_ne!(
            proof(&secret, Role::Phone, &t0),
            proof(&other, Role::Phone, &t0)
        );
        assert_ne!(
            pair_key(&secret, &shared, &t0),
            pair_key(&other, &shared, &t0)
        );
        assert_ne!(
            pair_key(&secret, &shared, &t0),
            pair_key(&secret, &other, &t0)
        );
        let code = digits(&secret, &t0).unwrap();
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|b| b.is_ascii_digit()));
    }
}

#[test]
fn the_digits_are_the_mac_as_a_number_mod_a_million() {
    // the derivation, spelled out once more by hand
    let secret = Secret32::from_bytes([3; 32]);
    let mut g = Gen::new("code-by-hand");
    let t = View::random(&mut g).transcript();
    let mut message = b"azlin-pair/2 digits".to_vec();
    message.extend_from_slice(&t.hash());
    let number = azul_crypto::kdf::mac(secret.as_bytes(), &message).unwrap();
    // long division on the decimal digits of the number, base 1000000
    let mut decimal = vec![0u64];
    for byte in number {
        let mut carry = u64::from(byte);
        for place in &mut decimal {
            let value = *place * 256 + carry;
            *place = value % 1_000_000;
            carry = value / 1_000_000;
        }
        if carry > 0 {
            decimal.push(carry);
        }
    }
    assert_eq!(digits(&secret, &t).unwrap(), format!("{:06}", decimal[0]));
}

fn random_qr(g: &mut Gen) -> QrPayload {
    let mut addrs = Vec::new();
    for _ in 0..g.below(4) {
        let b = g.bytes32();
        let port = 1 + g.below(65_535) as u16;
        addrs.push(if b[0].is_multiple_of(2) {
            std::net::SocketAddr::from(([b[1], b[2], b[3], b[4]], port))
        } else {
            let mut o = [0u8; 16];
            o.copy_from_slice(&b[1..17]);
            std::net::SocketAddr::from((o, port))
        });
    }
    QrPayload {
        endpoint_id: g.bytes32(),
        secret: Secret32::from_bytes(g.bytes32()),
        expires: 1 + g.below(4_000_000_000) as i64,
        addrs,
        relay: (g.below(2) == 0).then(|| format!("https://relay{}.example/", g.below(100))),
    }
}

#[test]
fn a_pairing_code_reads_back_as_written() {
    let mut g = Gen::new("qr-roundtrip");
    for _ in 0..300 {
        let qr = random_qr(&mut g);
        assert_eq!(
            QrPayload::parse(&qr.text()),
            Ok(qr.clone()),
            "{}",
            qr.text()
        );
    }
}

#[test]
fn a_pairing_code_with_any_one_character_changed_reads_otherwise_or_not_at_all() {
    let mut g = Gen::new("qr-mutate");
    let alphabet: Vec<char> = "0123456789abcdefABCDEF:,|.[]-_xyz/".chars().collect();
    for _ in 0..300 {
        let qr = random_qr(&mut g);
        let text: Vec<char> = qr.text().chars().collect();
        let at = g.below(text.len() as u64) as usize;
        let with = alphabet[g.below(alphabet.len() as u64) as usize];
        if text[at] == with {
            continue;
        }
        let mut changed = text.clone();
        changed[at] = with;
        let changed: String = changed.into_iter().collect();
        match QrPayload::parse(&changed) {
            Err(PairError::BadQr(_)) => {}
            Ok(other) => assert_ne!(other, qr, "{changed} read as the original"),
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn a_sealed_frame_opens_only_unchanged_in_order_on_its_own_connection() {
    let mut g = Gen::new("seal");
    for _ in 0..100 {
        let key = Secret32::from_bytes(g.bytes32());
        let (pn, mn) = (g.bytes32(), g.bytes32());
        let mut tx = Sealer::new(&key, &pn, &mn, Direction::PhoneToComputer).unwrap();
        let msg = g.bytes32();
        let f1 = tx.seal(&msg).unwrap();
        let f2 = tx.seal(&msg).unwrap();
        assert_ne!(f1, f2, "the counter makes every frame different");
        // unchanged and in order: opens
        let mut rx = Sealer::new(&key, &pn, &mn, Direction::PhoneToComputer).unwrap();
        assert_eq!(rx.open(&f1).unwrap().as_slice(), msg);
        assert_eq!(rx.open(&f2).unwrap().as_slice(), msg);
        // one bit flipped: never
        let mut rx = Sealer::new(&key, &pn, &mn, Direction::PhoneToComputer).unwrap();
        let mut bad = f1.clone();
        let i = g.below(bad.len() as u64) as usize;
        bad[i] ^= 1 << g.below(8);
        assert!(rx.open(&bad).is_err());
        // out of order (a repeat or a skip): never
        let mut rx = Sealer::new(&key, &pn, &mn, Direction::PhoneToComputer).unwrap();
        assert!(rx.open(&f2).is_err());
        // a repeat: the frame that opened does not open again, and
        // the refused repeat costs the stream nothing - the next frame still opens
        let mut rx = Sealer::new(&key, &pn, &mn, Direction::PhoneToComputer).unwrap();
        assert_eq!(rx.open(&f1).unwrap().as_slice(), msg);
        assert!(rx.open(&f1).is_err(), "a frame replayed opened twice");
        assert_eq!(rx.open(&f2).unwrap().as_slice(), msg);
        assert!(rx.open(&f2).is_err());
        assert!(rx.open(&f1).is_err(), "an older frame after a newer one");
        // another connection's nonces, the other direction, another pair: never
        let other_conn = g.bytes32();
        assert!(
            Sealer::new(&key, &pn, &other_conn, Direction::PhoneToComputer)
                .unwrap()
                .open(&f1)
                .is_err()
        );
        assert!(Sealer::new(&key, &pn, &mn, Direction::ComputerToPhone)
            .unwrap()
            .open(&f1)
            .is_err());
        let other_key = Secret32::from_bytes(g.bytes32());
        assert!(
            Sealer::new(&other_key, &pn, &mn, Direction::PhoneToComputer)
                .unwrap()
                .open(&f1)
                .is_err()
        );
    }
}
