//! Pairing in person: the code, the proofs, the check code, the acceptance.

use std::time::Duration;

use crate::device::{device_id, DeviceInfo, DeviceKey, Method, Platform, SoftwareKey, Tier};
use crate::fixtures::{face_key, id, mac_info, pair, phone_info, MAC};
use crate::pair::{phone_pair, MacPairing};
use crate::qr::{QrPayload, PREFIX};
use crate::transport::memory::{MemChannel, Net};
use crate::transport::{id_hex, Channel, Dialer, EndpointId, PeerAddr};
use crate::{PairError, Secret32, ALPN_APPROVE, ALPN_PAIR, MAX_FAILED_PROOFS};

#[tokio::test]
async fn a_phone_that_scanned_the_code_pairs_and_both_sides_keep_the_same_key() {
    let net = Net::new();
    let key = face_key(7);
    let (phone, computer) = pair(&net, id(2), "Anna's iPhone", &key).await;
    assert_eq!(phone.record.device_id, device_id(&key.public_key()));
    assert_eq!(phone.record.endpoint_id, id_hex(&id(2)));
    assert_eq!(phone.record.info.name, "Anna's iPhone");
    assert_eq!(phone.record.info.approval_public, key.public_key());
    assert_eq!(computer.endpoint_id, id_hex(&MAC));
    assert_eq!(computer.my_device_id, phone.record.device_id);
    assert_eq!(computer.info.name, "MacBook Pro (office)");
    assert_eq!(
        phone.pair_key, computer.pair_key,
        "both sides derive one key"
    );
    assert_ne!(phone.pair_key.as_bytes(), &[0u8; 32]);
}

#[tokio::test]
async fn the_check_code_is_six_digits_and_the_same_on_both_screens() {
    let net = Net::new();
    let now = crate::now();
    let key = face_key(7);
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let (m, p) = tokio::join!(
        pairing.wait(&mac_ep, now),
        phone_pair(&phone_ep, &qr, phone_info("Phone", &key), now)
    );
    let (m, p) = (m.unwrap(), p.unwrap());
    assert_eq!(m.code.len(), 6);
    assert!(m.code.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(m.code, p.code);
    assert_eq!(m.device_id(), device_id(&key.public_key()));
}

#[tokio::test]
async fn pairing_without_the_qr_secret_fails() {
    let net = Net::new();
    let now = crate::now();
    let key = face_key(7);
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let guesser = net.endpoint(id(3), &[]);
    let owner = net.endpoint(id(2), &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let real = pairing.qr().clone();
    let mut guessed = real.clone();
    guessed.secret = Secret32::random();
    let mac = pairing.wait(&mac_ep, now);
    let phones = async {
        let wrong = phone_pair(&guesser, &guessed, phone_info("Guesser", &face_key(8)), now).await;
        assert_eq!(wrong.err(), Some(PairError::WrongSecret));
        // one wrong proof does not end the pairing: the owner's phone still pairs
        phone_pair(&owner, &real, phone_info("Phone", &key), now).await
    };
    let (m, p) = tokio::join!(mac, phones);
    let (m, p) = (m.unwrap(), p.unwrap());
    assert_eq!(m.phone_endpoint, id(2), "the guesser was never taken");
    assert_eq!(m.code, p.code);
}

#[tokio::test]
async fn three_wrong_secrets_end_the_pairing() {
    let net = Net::new();
    let now = crate::now();
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let mut guessed = pairing.qr().clone();
    guessed.secret = Secret32::random();
    let mac = pairing.wait(&mac_ep, now);
    let guessers = async {
        for n in 0..MAX_FAILED_PROOFS {
            let ep = net.endpoint(id(10 + n as u8), &[]);
            let r = phone_pair(&ep, &guessed, phone_info("Guesser", &face_key(8)), now).await;
            assert!(r.is_err());
        }
    };
    let (m, ()) = tokio::join!(mac, guessers);
    assert_eq!(m.err(), Some(PairError::TooManyAttempts));
}

#[tokio::test]
async fn a_device_that_photographed_the_code_and_dialed_first_is_refused_when_the_owner_says_no() {
    let net = Net::new();
    let now = crate::now();
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let thief = net.endpoint(id(3), &[]);
    let owner = net.endpoint(id(2), &[]);
    let thief_key = face_key(8);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let photo = pairing.qr().clone();
    let (m, t) = tokio::join!(
        pairing.wait(&mac_ep, now),
        phone_pair(&thief, &photo, phone_info("Thief", &thief_key), now)
    );
    let (m, t) = (m.unwrap(), t.unwrap());
    assert_eq!(m.phone_endpoint, id(3));
    // the owner's phone gets no code at all: the computer is busy with the thief
    let owner_try = tokio::time::timeout(
        Duration::from_millis(300),
        phone_pair(&owner, &photo, phone_info("Phone", &face_key(7)), now),
    )
    .await;
    assert!(
        !matches!(owner_try, Ok(Ok(_))),
        "the owner's phone shows no code"
    );
    // so the owner says no on the computer, and the thief's acceptance pairs nothing
    let (m, t) = tokio::join!(m.confirm(false, now), t.confirm(&thief_key, true, now));
    assert_eq!(m.err(), Some(PairError::RefusedHere));
    assert_eq!(t.err(), Some(PairError::RefusedOnComputer));
}

#[tokio::test]
async fn the_phone_saying_the_digits_differ_pairs_nothing() {
    let net = Net::new();
    let now = crate::now();
    let key = face_key(7);
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let (m, p) = tokio::join!(
        pairing.wait(&mac_ep, now),
        phone_pair(&phone_ep, &qr, phone_info("Phone", &key), now)
    );
    let (m, p) = tokio::join!(
        m.unwrap().confirm(true, now),
        p.unwrap().confirm(&key, false, now)
    );
    assert_eq!(m.err(), Some(PairError::RefusedOnPhone));
    assert_eq!(p.err(), Some(PairError::RefusedHere));
}

/// A phone that names one approval key and signs with another.
struct LyingKey {
    named: SoftwareKey,
    signs: SoftwareKey,
}

#[async_trait::async_trait]
impl DeviceKey for LyingKey {
    fn public_key(&self) -> Vec<u8> {
        self.named.public_key()
    }
    fn gate(&self) -> (Method, Tier) {
        (Method::Face, Tier::Strong)
    }
    async fn sign(&self, message: &[u8], reason: &str) -> Result<Vec<u8>, PairError> {
        self.signs.sign(message, reason).await
    }
}

#[tokio::test]
async fn an_acceptance_signed_by_another_key_is_refused() {
    let net = Net::new();
    let now = crate::now();
    let liar = LyingKey {
        named: face_key(7),
        signs: face_key(8),
    };
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let (m, p) = tokio::join!(
        pairing.wait(&mac_ep, now),
        phone_pair(&phone_ep, &qr, phone_info("Phone", &liar), now)
    );
    let (m, p) = tokio::join!(
        m.unwrap().confirm(true, now),
        p.unwrap().confirm(&liar, true, now)
    );
    assert_eq!(m.err(), Some(PairError::BadSignature));
    assert_eq!(p.err(), Some(PairError::RefusedOnComputer));
}

#[tokio::test]
async fn an_expired_code_is_refused_on_both_sides() {
    let net = Net::new();
    let now = crate::now();
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let later = qr.expires + 1;
    let p = phone_pair(&phone_ep, &qr, phone_info("Phone", &face_key(7)), later).await;
    assert_eq!(p.err(), Some(PairError::Expired));
    assert_eq!(
        qr.check_fresh(azlin_proto::units::UnixSecs::new(later)),
        Err(PairError::Expired)
    );
    assert_eq!(
        qr.check_fresh(azlin_proto::units::UnixSecs::new(qr.expires - 1)),
        Ok(())
    );
    assert_eq!(
        pairing.wait(&mac_ep, later).await.err(),
        Some(PairError::Expired)
    );
}

#[test]
fn a_code_reads_back_as_written() {
    let qr = QrPayload {
        endpoint_id: [0xab; 32],
        secret: Secret32::from_bytes([5; 32]),
        expires: 1_792_000_300,
        addrs: vec![
            "192.168.1.20:51820".parse().unwrap(),
            "[fe80::1]:51820".parse().unwrap(),
        ],
        relay: Some("https://relay.example/".into()),
    };
    let text = qr.text();
    assert!(text.starts_with(PREFIX));
    assert_eq!(QrPayload::parse(&text), Ok(qr.clone()));
    let bare = QrPayload {
        addrs: vec![],
        relay: None,
        ..qr
    };
    assert_eq!(QrPayload::parse(&bare.text()), Ok(bare));
}

#[test]
fn a_tampered_code_does_not_read() {
    let qr = QrPayload {
        endpoint_id: [0xab; 32],
        secret: Secret32::from_bytes([5; 32]),
        expires: 1_792_000_300,
        addrs: vec!["192.168.1.20:51820".parse().unwrap()],
        relay: None,
    };
    let text = qr.text();
    let bad = [
        text.replace("azkv-pair:1:", "azkv-pair:2:"),
        text.replace("azkv-pair:1:", "otpauth:1:"),
        text.replace(&id_hex(&[0xab; 32]), &id_hex(&[0xab; 32])[..62]),
        text.replace(&id_hex(&[0xab; 32]), &id_hex(&[0xab; 32]).to_uppercase()),
        text.replace(&Secret32::from_bytes([5; 32]).to_b64url(), "short"),
        text.replace("1792000300", "17920003OO"),
        text.replace("1792000300", "01792000300"),
        text.replace("192.168.1.20:51820", "192.168.1.20"),
        format!("{text}|"),
        format!("{text}|ftp://relay.example/"),
        format!("{text}{}", "x".repeat(crate::qr::MAX_LEN)),
        String::new(),
    ];
    for b in bad {
        assert!(
            matches!(QrPayload::parse(&b), Err(PairError::BadQr(_))),
            "{b:?} must not read"
        );
    }
}

#[tokio::test]
async fn a_code_whose_endpoint_was_changed_reaches_nobody() {
    let net = Net::new();
    let now = crate::now();
    let _mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let mut qr = pairing.qr().clone();
    qr.endpoint_id = id(9);
    let p = phone_pair(&phone_ep, &qr, phone_info("Phone", &face_key(7)), now).await;
    assert!(matches!(p.err(), Some(PairError::Unreachable(_))));
}

/// A dialer that reaches someone else than it was asked for (what a broken transport would do):
/// the phone must notice from the id the connection proved.
struct MisroutingDialer {
    net: Net,
    me: EndpointId,
    lands_on: EndpointId,
}

#[async_trait::async_trait]
impl Dialer for MisroutingDialer {
    fn id(&self) -> EndpointId {
        self.me
    }
    async fn dial(&self, _to: &PeerAddr, alpn: &[u8]) -> Result<Box<dyn Channel>, PairError> {
        let (mine, _theirs) = MemChannel::pair(self.me, self.lands_on, alpn, &self.net);
        Ok(Box::new(mine))
    }
}

#[tokio::test]
async fn a_connection_that_proves_another_endpoint_is_refused() {
    let net = Net::new();
    let now = crate::now();
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let dialer = MisroutingDialer {
        net: net.clone(),
        me: id(2),
        lands_on: id(6),
    };
    let p = phone_pair(
        &dialer,
        pairing.qr(),
        phone_info("Phone", &face_key(7)),
        now,
    )
    .await;
    assert!(matches!(p.err(), Some(PairError::WrongPeer { .. })));
}

#[tokio::test]
async fn a_peer_that_speaks_another_protocol_is_refused() {
    let net = Net::new();
    let now = crate::now();
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    // dialing the pairing endpoint for approvals fails at the handshake
    let r = phone_ep.dial(&PeerAddr::of(MAC), ALPN_APPROVE).await;
    assert!(matches!(r.err(), Some(PairError::WrongAlpn(_))));
    // a channel of another protocol handed to the pairing counts as a failed attempt
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let listener = OneChannel(tokio::sync::Mutex::new(vec![{
        let (_mine, theirs) = MemChannel::pair(id(4), MAC, ALPN_APPROVE, &net);
        Box::new(theirs) as Box<dyn Channel>
    }]));
    let m = pairing.wait(&listener, now).await;
    assert_eq!(
        m.err(),
        Some(PairError::Closed),
        "refused, then nothing else came"
    );
    drop((mac_ep, phone_ep, qr));
}

/// A listener that hands out the channels it was given, then reports itself closed.
struct OneChannel(tokio::sync::Mutex<Vec<Box<dyn Channel>>>);

#[async_trait::async_trait]
impl crate::transport::Listener for OneChannel {
    fn id(&self) -> EndpointId {
        MAC
    }
    async fn accept(&self) -> Option<Box<dyn Channel>> {
        self.0.lock().await.pop()
    }
}

#[test]
fn a_device_name_on_two_lines_or_without_a_key_is_refused() {
    let key = face_key(7);
    assert!(phone_info("Anna's iPhone", &key).check(true).is_ok());
    let long = "x".repeat(65);
    for name in ["", "two\nlines", " padded", long.as_str()] {
        assert!(phone_info(name, &key).check(true).is_err(), "{name:?}");
    }
    assert!(mac_info().check(false).is_ok());
    assert!(
        mac_info().check(true).is_err(),
        "an approver has an approval key"
    );
    let mut other = phone_info("Phone", &key);
    other.scheme = "rsa-pss".into();
    assert!(other.check(true).is_err());
    let mut broken = phone_info("Phone", &key);
    broken.approval_public = vec![4; 65];
    assert!(broken.check(true).is_err());
    let info = DeviceInfo::asker("AzCtl", Platform::Macos);
    assert!(info.approval_public.is_empty());
}

#[cfg(feature = "qr")]
#[test]
fn the_code_has_modules_for_a_screen_and_half_blocks_for_a_terminal() {
    let qr = QrPayload {
        endpoint_id: [0xab; 32],
        secret: Secret32::from_bytes([5; 32]),
        expires: 1_792_000_300,
        addrs: vec!["192.168.1.20:51820".parse().unwrap()],
        relay: None,
    };
    let m = crate::qr::QrModules::of(&qr.text()).unwrap();
    assert!(m.width >= 21);
    assert_eq!(m.dark.len(), m.width * m.width);
    // the finder pattern's corner is dark in every QR code
    assert!(m.is_dark(0, 0));
    let lines = m.half_blocks();
    assert_eq!(lines.len(), m.width.div_ceil(2));
    assert!(lines.iter().all(|l| l.chars().count() == m.width));
}

#[test]
fn a_software_key_reports_the_gate_it_was_made_with() {
    let k = SoftwareKey::from_seed([9; 32], Method::Passcode, Tier::Knowledge).unwrap();
    assert_eq!(k.gate(), (Method::Passcode, Tier::Knowledge));
    assert_eq!(k.public_key().len(), 65);
    assert!(SoftwareKey::from_seed([0; 32], Method::Face, Tier::Strong).is_err());
}
