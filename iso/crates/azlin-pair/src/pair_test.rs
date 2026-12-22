//! Pairing in person: the code, the proofs, the check code, the acceptance.

use std::time::Duration;

use crate::device::{
    device_id, DeviceInfo, DeviceKey, Method, Platform, Prompt, SoftwareKey, Tier,
    ATTESTATION_BYTES_MAX, ATTESTATION_CERTS_MAX,
};
use crate::pair::{phone_pair, ComputerPairing};
use crate::qr::{QrPayload, MAX_LEN, PREFIX};
use crate::testkit::{computer_info, face_key, id, pair, phone_info, COMPUTER};
use crate::transport::memory::{MemChannel, Net};
use crate::transport::{id_hex, Channel, Dialer, EndpointId, PeerAddr};
use crate::{PairError, Secret32, ALPN_APPROVE, ALPN_PAIR, MAX_FAILED_PROOFS};

#[tokio::test]
async fn a_phone_that_scanned_the_code_pairs_and_both_sides_keep_the_same_key() {
    let net = Net::new();
    let key = face_key(7);
    let (phone, computer) = pair(&net, id(2), "My phone", &key).await;
    assert_eq!(phone.record.device_id, device_id(&key.public_key()));
    assert_eq!(phone.record.endpoint_id, id_hex(&id(2)));
    assert_eq!(phone.record.info.name, "My phone");
    assert_eq!(phone.record.info.approval_public, key.public_key());
    assert_eq!(computer.endpoint_id, id_hex(&COMPUTER));
    assert_eq!(computer.my_device_id, phone.record.device_id);
    assert_eq!(computer.info.name, "Office computer");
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
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let (m, p) = tokio::join!(
        pairing.wait(&computer_ep, now),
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
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let guesser = net.endpoint(id(3), &[]);
    let owner = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let real = pairing.qr().clone();
    let mut guessed = real.clone();
    guessed.secret = Secret32::random().unwrap();
    let computer = pairing.wait(&computer_ep, now);
    let phones = async {
        let wrong = phone_pair(&guesser, &guessed, phone_info("Guesser", &face_key(8)), now).await;
        assert_eq!(wrong.err(), Some(PairError::WrongSecret));
        // one wrong proof does not end the pairing: the owner's phone still pairs
        phone_pair(&owner, &real, phone_info("Phone", &key), now).await
    };
    let (m, p) = tokio::join!(computer, phones);
    let (m, p) = (m.unwrap(), p.unwrap());
    assert_eq!(m.phone_endpoint, id(2), "the guesser was never taken");
    assert_eq!(m.code, p.code);
}

#[tokio::test]
async fn three_wrong_secrets_end_the_pairing() {
    let net = Net::new();
    let now = crate::now();
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let mut guessed = pairing.qr().clone();
    guessed.secret = Secret32::random().unwrap();
    let computer = pairing.wait(&computer_ep, now);
    let guessers = async {
        for n in 0..MAX_FAILED_PROOFS {
            let ep = net.endpoint(id(10 + n as u8), &[]);
            let r = phone_pair(&ep, &guessed, phone_info("Guesser", &face_key(8)), now).await;
            assert!(r.is_err());
        }
    };
    let (m, ()) = tokio::join!(computer, guessers);
    assert_eq!(m.err(), Some(PairError::TooManyAttempts));
}

#[tokio::test]
async fn a_device_that_photographed_the_code_and_dialed_first_is_refused_when_the_owner_says_no() {
    let net = Net::new();
    let now = crate::now();
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let thief = net.endpoint(id(3), &[]);
    let owner = net.endpoint(id(2), &[]);
    let thief_key = face_key(8);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let photo = pairing.qr().clone();
    let (m, t) = tokio::join!(
        pairing.wait(&computer_ep, now),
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
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let (m, p) = tokio::join!(
        pairing.wait(&computer_ep, now),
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
    async fn sign(&self, message: &[u8], prompt: &Prompt) -> Result<Vec<u8>, PairError> {
        self.signs.sign(message, prompt).await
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
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let (m, p) = tokio::join!(
        pairing.wait(&computer_ep, now),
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
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let later = qr.expires + 1;
    let p = phone_pair(&phone_ep, &qr, phone_info("Phone", &face_key(7)), later).await;
    assert_eq!(p.err(), Some(PairError::Expired));
    assert_eq!(qr.check_fresh(later), Err(PairError::Expired));
    assert_eq!(qr.check_fresh(qr.expires - 1), Ok(()));
    assert_eq!(
        pairing.wait(&computer_ep, later).await.err(),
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
            "192.0.2.20:51820".parse().unwrap(),
            "[2001:db8::1]:51820".parse().unwrap(),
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
        addrs: vec!["192.0.2.20:51820".parse().unwrap()],
        relay: None,
    };
    let text = qr.text();
    let bad = [
        text.replace("azlin-pair:2:", "other-pair:2:"),
        text.replace("azlin-pair:2:", "otpauth:1:"),
        text.replace("azlin-pair:2:", "azlin-pair:3:"),
        text.replace(&id_hex(&[0xab; 32]), &id_hex(&[0xab; 32])[..62]),
        text.replace(&id_hex(&[0xab; 32]), &id_hex(&[0xab; 32]).to_uppercase()),
        text.replace(&Secret32::from_bytes([5; 32]).to_b64url(), "short"),
        text.replace("1792000300", "17920003OO"),
        text.replace("1792000300", "01792000300"),
        text.replace("192.0.2.20:51820", "192.0.2.20"),
        format!("{text}|"),
        format!("{text}|ftp://relay.example/"),
        format!("{text}{}", "x".repeat(MAX_LEN)),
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
    let _computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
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
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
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
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(id(2), &[]);
    // dialing the pairing endpoint for approvals fails at the handshake
    let r = phone_ep.dial(&PeerAddr::of(COMPUTER), ALPN_APPROVE).await;
    assert!(matches!(r.err(), Some(PairError::WrongAlpn(_))));
    // a channel of another protocol handed to the pairing counts as a failed attempt
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let qr = pairing.qr().clone();
    let listener = OneChannel(tokio::sync::Mutex::new(vec![{
        let (_mine, theirs) = MemChannel::pair(id(4), COMPUTER, ALPN_APPROVE, &net);
        Box::new(theirs) as Box<dyn Channel>
    }]));
    let m = pairing.wait(&listener, now).await;
    assert_eq!(
        m.err(),
        Some(PairError::Closed),
        "refused, then nothing else came"
    );
    drop((computer_ep, phone_ep, qr));
}

/// A listener that hands out the channels it was given, then reports itself closed.
struct OneChannel(tokio::sync::Mutex<Vec<Box<dyn Channel>>>);

#[async_trait::async_trait]
impl crate::transport::Listener for OneChannel {
    fn id(&self) -> EndpointId {
        COMPUTER
    }
    async fn accept(&self) -> Option<Box<dyn Channel>> {
        self.0.lock().await.pop()
    }
}

#[test]
fn a_device_name_on_two_lines_or_without_a_key_is_refused() {
    let key = face_key(7);
    assert!(phone_info("My phone", &key).check(true).is_ok());
    let long = "x".repeat(65);
    // the last one reads "Phone (gnp.exe)" on a screen that turns the direction
    for name in [
        "",
        "two\nlines",
        " padded",
        long.as_str(),
        "Phone (\u{202e}exe.png)",
    ] {
        assert!(phone_info(name, &key).check(true).is_err(), "{name:?}");
    }
    assert!(computer_info().check(false).is_ok());
    assert!(
        computer_info().check(true).is_err(),
        "an approver has an approval key"
    );
    let mut other = phone_info("Phone", &key);
    other.scheme = "rsa-pss".into();
    assert!(other.check(true).is_err());
    let mut broken = phone_info("Phone", &key);
    broken.approval_public = vec![4; 65];
    assert!(broken.check(true).is_err());
    let mut vouched = phone_info("Phone", &key);
    vouched.attestation = vec![vec![0; 1000]; ATTESTATION_CERTS_MAX];
    assert!(vouched.check(true).is_ok());
    vouched.attestation.push(vec![0]);
    assert!(vouched.check(true).is_err(), "too many certificates");
    vouched.attestation = vec![vec![0; ATTESTATION_BYTES_MAX + 1]];
    assert!(vouched.check(true).is_err(), "too long a proof");
    let info = DeviceInfo::asker("A computer", Platform::Macos);
    assert!(info.approval_public.is_empty());
}

/// An encoder holds only so much: the last addresses go, the relay and the first address stay, and a code
/// that would reach nobody is no code.
#[test]
fn a_code_gets_shorter_by_its_last_addresses() {
    let full = QrPayload {
        endpoint_id: [0xab; 32],
        secret: Secret32::from_bytes([5; 32]),
        expires: 1_792_000_300,
        addrs: (1..=9)
            .map(|n| format!("192.0.2.{n}:51820").parse().unwrap())
            .collect(),
        relay: None,
    };
    assert_eq!(full.text_within(MAX_LEN), Some(full.text()));
    let text = full.text_within(213).unwrap();
    assert!(text.len() <= 213);
    let short = QrPayload::parse(&text).unwrap();
    assert_eq!(short.addrs, full.addrs[..short.addrs.len()]);
    assert!(!short.addrs.is_empty() && short.addrs.len() < 9);
    assert_eq!(
        (short.endpoint_id, &short.secret),
        (full.endpoint_id, &full.secret)
    );
    assert_eq!(full.text_within(140), None, "no address fits");
    let relayed = QrPayload {
        relay: Some("https://relay.example/".into()),
        ..full
    };
    let text = relayed.text_within(160).unwrap();
    let short = QrPayload::parse(&text).unwrap();
    assert!(short.addrs.is_empty());
    assert_eq!(short.relay, relayed.relay);
}

#[test]
fn a_software_key_reports_the_gate_it_was_made_with() {
    let k = SoftwareKey::from_seed([9; 32], Method::Passcode, Tier::Knowledge).unwrap();
    assert_eq!(k.gate(), (Method::Passcode, Tier::Knowledge));
    assert_eq!(k.public_key().len(), 65);
    assert!(SoftwareKey::from_seed([0; 32], Method::Face, Tier::Strong).is_err());
}

/// A pairing never uses less than its suite: a phone that names a weaker one, an unknown one, or a key
/// that does not fit is told no, and the computer keeps nothing.
#[tokio::test]
async fn a_phone_cannot_ask_for_a_weaker_suite() {
    use crate::wire::{decode, encode, PairFrame, VERSION};
    use azul_crypto::{kem::kem_keygen, registry, rng::OsRng, SuiteId};
    let net = Net::new();
    let now = crate::now();
    let strong = kem_keygen(registry::SUITE_STRONG_1024, &mut OsRng)
        .unwrap()
        .0
        .bytes;
    let hybrid = kem_keygen(registry::SUITE_HYBRID_768, &mut OsRng)
        .unwrap()
        .0
        .bytes;
    let ok = registry::SUITE_STRONG_1024.0;
    for (n, (v, suite, kem)) in [
        (VERSION, registry::SUITE_CLASSIC.0, vec![9; 32]),
        (VERSION, SuiteId(999).0, strong.clone()),
        (VERSION, ok, hybrid),
        (VERSION, ok, strong[..strong.len() - 1].to_vec()),
        (VERSION, ok, Vec::new()),
        (1, ok, strong.clone()),
    ]
    .into_iter()
    .enumerate()
    {
        let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
        let phone_ep = net.endpoint(id(2), &[]);
        let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
        let phone = async {
            let mut ch = phone_ep
                .dial(&PeerAddr::of(COMPUTER), ALPN_PAIR)
                .await
                .unwrap();
            let device = phone_info("Phone", &face_key(7));
            ch.send(
                &encode(&PairFrame::Hello {
                    v,
                    suite,
                    kem,
                    device,
                })
                .unwrap(),
            )
            .await
            .unwrap();
            decode::<PairFrame>(&ch.recv().await.unwrap()).unwrap()
        };
        let waiting =
            tokio::time::timeout(Duration::from_millis(500), pairing.wait(&computer_ep, now));
        let (computer, told) = tokio::join!(waiting, phone);
        assert!(
            matches!(told, PairFrame::Abort { .. }),
            "case {n}: {told:?}"
        );
        assert!(
            !matches!(computer, Ok(Ok(_))),
            "case {n}: nothing is paired"
        );
    }
}

/// What crosses the network holds the secret nowhere, and a record of all of it with the photographed code
/// does not give the pair key: the sealed bytes open with the key of the phone only.
#[tokio::test]
async fn the_frames_of_a_pairing_carry_no_secret() {
    let net = Net::new();
    let (phone, _) = pair(&net, id(2), "Phone", &face_key(7)).await;
    let key = phone.pair_key.as_bytes();
    for frame in net.frames() {
        assert!(
            !frame.windows(32).any(|w| w == key),
            "the pair key crossed the network"
        );
        let text = String::from_utf8_lossy(&frame);
        assert!(!text.contains(&phone.pair_key.to_b64url()));
        assert!(!text.contains(&crate::bytes::b64(key)));
    }
}

/// A code is good for five minutes, on the clock of the phone too.
#[tokio::test]
async fn a_phone_whose_clock_is_ten_minutes_ahead_does_not_pair() {
    let net = Net::new();
    let now = crate::now();
    let phone_ep = net.endpoint(id(2), &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let late = phone_pair(
        &phone_ep,
        pairing.qr(),
        phone_info("Phone", &face_key(7)),
        now + 600,
    )
    .await;
    assert_eq!(late.err(), Some(PairError::Expired));
}

/// A computer that was paired before the certificates of a phone were a list still reads its record: it
/// would neither pair nor forget a phone otherwise.
#[test]
fn a_record_from_before_the_list_of_certificates_reads() {
    let info = computer_info();
    let now = serde_json::to_string(&info).unwrap();
    let old = now.replace("\"attestation\":[]", "\"attestation\":\"\"");
    assert_ne!(now, old);
    let read: crate::DeviceInfo = serde_json::from_str(&old).unwrap();
    assert_eq!(read, info);
    let one = now.replace("\"attestation\":[]", "\"attestation\":\"AQI=\"");
    let read: crate::DeviceInfo = serde_json::from_str(&one).unwrap();
    assert_eq!(read.attestation, vec![vec![1, 2]]);
}
