//! Whole rounds of questions over UDP, with time servers of the test on this machine. They sign as RFC 10049 says it, written from the RFC
//! and not from the code that it tests.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use azlin_proto::time_doc::{ClockState, ServerAnswer, TimeServer};
use azlin_regbase::LeaderTime;
use azlin_timeguard::roughtime::message::{Message, Tag};
use azlin_timeguard::roughtime::packet::unframe;
use azlin_timeguard::MassKind;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha512};

use super::super::testing::{wait_until_certain, DAY};
use super::super::{NoServers, ServerClocks, TimeKeeper};
use super::*;
use crate::util::dns::Options;

/// What a time server of the test does with a question.
#[derive(Clone, Copy, Debug)]
enum Does {
    /// It signs the time of this machine, and so many seconds more.
    Signs(i64),
    /// The same, and somebody else is faster with a packet that nobody signed.
    SignsAfterNoise,
    /// It sends what nobody signed.
    Noise,
}

/// A time server on this machine.
struct Server {
    key: SigningKey,
    port: u16,
    questions: Arc<AtomicUsize>,
}

fn sha512_half(bytes: &[u8]) -> [u8; 32] {
    Sha512::digest(bytes)[..32].try_into().unwrap()
}

/// Section 4.2: the number of values, where each but the first begins, their tags, the values.
fn pack(values: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let number = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
    let mut packed = number(values.len()).to_vec();
    let mut at = 0;
    for (_, value) in &values[..values.len() - 1] {
        at += value.len();
        packed.extend(number(at));
    }
    for (name, _) in values {
        packed.extend(*name);
    }
    for (_, value) in values {
        packed.extend_from_slice(value);
    }
    packed
}

/// The signed answer to `question` that names `time`.
fn signed(key: &SigningKey, question: &[u8], time: u64) -> Vec<u8> {
    let nonce = Message::parse(unframe(question).unwrap())
        .unwrap()
        .get(Tag::NONC)
        .unwrap()
        .to_vec();
    // the key of these days, which signs the time; the long-term key signs that key
    let of_these_days = SigningKey::from_bytes(&[0x55; 32]);
    let delegation = pack(&[
        (b"PUBK", of_these_days.verifying_key().as_bytes()),
        (b"MINT", &(time - 86_400).to_le_bytes()),
        (b"MAXT", &(time + 86_400).to_le_bytes()),
    ]);
    let sign = |key: &SigningKey, purpose: &[u8], what: &[u8]| {
        key.sign(&[purpose, what].concat()).to_bytes()
    };
    let of_key = sign(key, b"Roughtime v1 delegation signature\0", &delegation);
    let certificate = pack(&[(b"SIG\0", &of_key), (b"DELE", &delegation)]);
    // one question alone: the root of the tree is its leaf
    let root = sha512_half(&[&[0u8][..], question].concat());
    let one = 1u32.to_le_bytes();
    let answer = pack(&[
        (b"VER\0", &one),
        (b"RADI", &3u32.to_le_bytes()),
        (b"MIDP", &time.to_le_bytes()),
        (b"VERS", &one),
        (b"ROOT", &root),
    ]);
    let of_time = sign(
        &of_these_days,
        b"Roughtime v1 response signature\0",
        &answer,
    );
    let message = pack(&[
        (b"SIG\0", &of_time),
        (b"NONC", &nonce),
        (b"TYPE", &one),
        (b"PATH", &[]),
        (b"SREP", &answer),
        (b"CERT", &certificate),
        (b"INDX", &0u32.to_le_bytes()),
    ]);
    let len = u32::try_from(message.len()).unwrap().to_le_bytes();
    [b"ROUGHTIM".as_slice(), &len, &message].concat()
}

/// Starts a time server. `seed` makes its long-term key.
async fn serves(seed: u8, does: Does) -> Server {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let key = SigningKey::from_bytes(&[seed; 32]);
    let questions = Arc::new(AtomicUsize::new(0));
    let server = Server {
        key: key.clone(),
        port: socket.local_addr().unwrap().port(),
        questions: questions.clone(),
    };
    tokio::spawn(async move {
        let mut packet = [0u8; PACKET_MAX];
        while let Ok((len, from)) = socket.recv_from(&mut packet).await {
            questions.fetch_add(1, Ordering::SeqCst);
            let question = &packet[..len];
            let now = ServerClocks.moment().wall.whole_secs().as_secs();
            let answers = match does {
                Does::Signs(ahead) => vec![signed(
                    &key,
                    question,
                    now.checked_add_signed(ahead).unwrap(),
                )],
                Does::SignsAfterNoise => {
                    // the right form, and the key of somebody else
                    let other = SigningKey::from_bytes(&[0x66; 32]);
                    let forged = signed(&other, question, now + 86_400);
                    vec![b"noise".to_vec(), forged, signed(&key, question, now)]
                }
                Does::Noise => vec![vec![0xff; 400]],
            };
            for answer in answers {
                let _ = socket.send_to(&answer, from).await;
            }
        }
    });
    server
}

/// The setting that lists `servers`, each with an operator of its own.
fn setting(servers: &[Server]) -> String {
    let rows: Vec<serde_json::Value> = servers
        .iter()
        .enumerate()
        .map(|(number, server)| {
            let key = server.key.verifying_key();
            serde_json::json!({
                "operator": format!("operator {number}"),
                "address": format!("127.0.0.1:{}", server.port),
                "key": base64::engine::general_purpose::STANDARD.encode(key.as_bytes()),
            })
        })
        .collect();
    serde_json::Value::from(rows).to_string()
}

fn no_names() -> NodeResolver {
    NodeResolver::with_options(Vec::new(), None, Options::default())
}

/// A server that asks `servers`.
fn asks(servers: &[Server]) -> Arc<TimeKeeper> {
    let setting = setting(servers);
    let time = TimeKeeper::of_this_server(1);
    time.begin(SignedServers::new(
        move || Some(setting.clone()),
        no_names(),
        BuildKind::Release,
    ));
    time
}

/// What each server said, in the order of the list.
fn said(time: &TimeKeeper) -> Vec<ServerAnswer> {
    let asked = time.status().asked;
    asked
        .into_iter()
        .map(|TimeServer { said, .. }| said)
        .collect()
}

/// Three operators sign the time of this machine: the clock is certain, and a purge may begin. RED when a question or an answer does not
/// have the form of the RFC, or when the way over the network loses one.
#[tokio::test]
async fn three_signed_answers_are_the_time() {
    let servers = [
        serves(1, Does::Signs(0)).await,
        serves(2, Does::Signs(1)).await,
        serves(3, Does::Signs(-1)).await,
    ];
    let time = asks(&servers);
    wait_until_certain(&time).await;
    for answer in said(&time) {
        assert!(
            matches!(answer, ServerAnswer::Time { clock_ahead_ms } if clock_ahead_ms.abs() < 10_000),
            "{answer:?}"
        );
    }
    for server in &servers {
        assert_eq!(
            server.questions.load(Ordering::SeqCst),
            2,
            "each is asked twice"
        );
    }
    let voters = [BTreeSet::from([1])];
    let permit = time
        .permit(MassKind::Purge, &voters, LeaderTime::from_secs(1))
        .await;
    assert!(permit.is_ok(), "{permit:?}");
}

/// Somebody on the way answers faster than the real server, with a time of tomorrow. RED when the first packet ends the wait, or when an
/// answer counts that the server did not sign.
#[tokio::test]
async fn a_faster_packet_of_somebody_else_silences_no_time_server() {
    let servers = [
        serves(1, Does::SignsAfterNoise).await,
        serves(2, Does::SignsAfterNoise).await,
        serves(3, Does::SignsAfterNoise).await,
    ];
    let time = asks(&servers);
    wait_until_certain(&time).await;
    let ClockState::Certain { ahead_ms } = time.status().clock else {
        panic!("{:?}", time.status());
    };
    assert!(ahead_ms.abs() < 10_000, "{ahead_ms}");
}

/// Two of five servers are of no use, and one of them says tomorrow. The other three are enough, the status names both, and the one that
/// did not answer is not asked again in this round.
#[tokio::test]
async fn a_server_without_an_answer_is_asked_once_and_named() {
    let servers = [
        serves(1, Does::Signs(0)).await,
        serves(2, Does::Noise).await,
        serves(3, Does::Signs(DAY)).await,
        serves(4, Does::Signs(0)).await,
        serves(5, Does::Signs(0)).await,
    ];
    let time = asks(&servers);
    wait_until_certain(&time).await;
    let said = said(&time);
    assert!(
        matches!(&said[1], ServerAnswer::Silent { text } if text.contains("thrown away")),
        "{said:?}"
    );
    assert!(
        matches!(said[2], ServerAnswer::OtherTime { .. }),
        "{said:?}"
    );
    for right in [0, 3, 4] {
        assert!(matches!(said[right], ServerAnswer::Time { .. }), "{said:?}");
    }
    assert_eq!(servers[1].questions.load(Ordering::SeqCst), 1);
}

/// Without a list a release build asks nobody and is certain of no time. A developer's build takes the clock of the machine, but not in
/// place of a list that does not read. RED when a server at a customer trusts its own clock because nobody has written the setting.
#[tokio::test]
async fn only_a_developers_build_goes_without_a_list() {
    let round = |setting: Option<&str>, kind| {
        let setting = setting.map(str::to_owned);
        let servers = SignedServers::new(move || setting.clone(), no_names(), kind);
        async move { servers.round(&ServerClocks).await }
    };
    let release = round(None, BuildKind::Release).await;
    assert!(
        matches!(release, Round::Nobody(NoServers::NotNamed)),
        "{release:?}"
    );
    let dev = round(None, BuildKind::Dev).await;
    assert!(
        matches!(&dev, Round::Asked { answers, .. } if answers.len() == 3),
        "{dev:?}"
    );
    for kind in [BuildKind::Dev, BuildKind::Release] {
        let broken = round(Some("[{}]"), kind).await;
        assert!(
            matches!(broken, Round::Nobody(NoServers::NotReadable(_))),
            "{broken:?}"
        );
    }
}
