use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use azul_storage::testing::TempDir;
use russh::keys::{
    signature::{Signer, Verifier},
    ssh_key::{encoding::Encode, PrivateKey, PublicKey, Signature},
};

use super::*;
use crate::{
    key_store::MemoryKeyStore,
    ssh_agent_policy::{answer_within, Answer, AtLogin, Confirm, Grants, KeyPolicy, SignLog, Verdict},
    ssh_agent_proto::{self as proto, put_string, Bind, Bindings, Request},
    ssh_keys::{generate, generate_in_store_as, strongest_for},
};

/// Answers from a script; counts the questions.
struct Script {
    answers: Mutex<Vec<Answer>>,
    asked: AtomicUsize,
}

impl Asker for Script {
    fn ask(&self, _q: &Question) -> Answer {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.answers.lock().unwrap().pop().unwrap_or(Answer::Deny)
    }
}

fn script(answers: Vec<Answer>) -> Arc<Script> {
    Arc::new(Script { answers: Mutex::new(answers), asked: AtomicUsize::new(0) })
}

fn agent_with(vault: Arc<KeyVault>, asker: Arc<Script>, log: Option<SignLog>) -> Agent {
    Agent { vault, asker, log, grants: Mutex::new(Grants::default()), now: Box::new(|| 1_000) }
}

/// A vault with one key of the strongest type for OpenSSH 10.6 (the hybrid) and one Ed25519 key.
fn vault(policy: KeyPolicy) -> (Arc<KeyVault>, Vec<Vec<u8>>) {
    let store = MemoryKeyStore::new();
    let hybrid = generate_in_store_as(&store, "pq", strongest_for("OpenSSH_10.6p1")).unwrap();
    let classic = generate_in_store_as(&store, "ed", strongest_for("OpenSSH_9.6p1")).unwrap();
    let (vault, problems) = KeyVault::load(&store, &[(hybrid.clone(), policy.clone()), (classic.clone(), policy)]);
    assert!(problems.is_empty(), "{problems:?}");
    let blobs = [hybrid, classic].iter().map(|k| crate::ssh_keys::blob_of_line(k.public_line.as_deref().unwrap()).unwrap()).collect();
    (Arc::new(vault), blobs)
}

fn sign_in(session: &[u8], key: &[u8]) -> Vec<u8> {
    let mut d = Vec::new();
    put_string(&mut d, session);
    d.push(50);
    put_string(&mut d, b"root");
    put_string(&mut d, b"ssh-connection");
    put_string(&mut d, b"publickey");
    d.push(1);
    put_string(&mut d, b"ssh-ed25519");
    put_string(&mut d, key);
    d
}

fn host_bind(session: &[u8], signed: &[u8]) -> Bind {
    let host = PrivateKey::from_openssh(generate("host").unwrap().private_pem).unwrap();
    let signature: Signature = host.try_sign(signed).unwrap();
    Bind { host_key: host.public_key().to_bytes().unwrap(), session_id: session.to_vec(), signature: signature.encode_vec().unwrap(), forwarding: false }
}

fn kind(answer: &[u8]) -> u8 {
    answer[4]
}

fn signature_of(answer: &[u8]) -> Signature {
    let mut r = proto::Reader::new(&answer[4..]);
    assert_eq!(r.u8(), Some(proto::SIGN_RESPONSE));
    Signature::try_from(r.string().unwrap()).unwrap()
}

#[test]
fn both_key_types_sign_and_the_signatures_verify() {
    let (vault, blobs) = vault(KeyPolicy { automation_any_destination: true, ..KeyPolicy::default() });
    let asker = script(vec![]);
    let agent = agent_with(vault, asker.clone(), None);
    let mut binds = Bindings::default();
    let list = agent.answer(Request::Identities, &mut binds, &Peer::default());
    assert_eq!(kind(&list), proto::IDENTITIES_ANSWER);
    for blob in &blobs {
        let data = b"some data to sign".to_vec();
        let answer = agent.answer(Request::Sign { key: blob.clone(), data: data.clone(), flags: 0 }, &mut binds, &Peer::default());
        let signature = signature_of(&answer);
        Verifier::verify(&PublicKey::from_bytes(blob).unwrap(), &data, &signature).unwrap();
    }
    assert_eq!(signature_of(&agent.answer(Request::Sign { key: blobs[0].clone(), data: b"x".to_vec(), flags: 0 }, &mut binds, &Peer::default())).algorithm().as_str(), "ssh-mldsa44-ed25519");
    assert_eq!(asker.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn clients_cannot_add_and_unknown_keys_do_not_sign() {
    let (vault, _) = vault(KeyPolicy::default());
    let agent = agent_with(vault, script(vec![]), None);
    let mut binds = Bindings::default();
    for refused in [17u8, 18, 19, 22, 23, 25] {
        assert_eq!(kind(&agent.answer(Request::Refused(refused), &mut binds, &Peer::default())), proto::FAILURE);
    }
    assert_eq!(kind(&agent.answer(Request::UnknownExtension("x@y".into()), &mut binds, &Peer::default())), proto::EXTENSION_FAILURE);
    assert_eq!(kind(&agent.answer(Request::Query, &mut binds, &Peer::default())), proto::SUCCESS);
    let other = PrivateKey::from_openssh(generate("other").unwrap().private_pem).unwrap().public_key().to_bytes().unwrap();
    assert_eq!(kind(&agent.answer(Request::Sign { key: other, data: b"d".to_vec(), flags: 0 }, &mut binds, &Peer::default())), proto::FAILURE);
}

#[test]
fn a_forged_binding_is_refused_and_a_true_one_names_the_host() {
    let (vault, blobs) = vault(KeyPolicy::default());
    let asker = script(vec![Answer::AllowOnce, Answer::AllowOnce]);
    let agent = agent_with(vault.clone(), asker.clone(), None);
    let mut binds = Bindings::default();
    // signed over another session id: refused, nothing bound
    let forged = host_bind(b"session-1", b"session-2");
    assert_eq!(kind(&agent.answer(Request::Bind(forged), &mut binds, &Peer::default())), proto::FAILURE);
    assert!(binds.is_empty());
    let true_bind = host_bind(b"session-1", b"session-1");
    let host_fp = crate::ssh_keys::fingerprint(&true_bind.host_key);
    assert_eq!(kind(&agent.answer(Request::Bind(true_bind), &mut binds, &Peer::default())), proto::SUCCESS);
    // the key may sign in only to that host: allowed without a question
    let only_there = KeyPolicy { hosts: vec![host_fp], automation: true, ..KeyPolicy::default() };
    vault.set_policy(&crate::ssh_keys::fingerprint(&blobs[1]), only_there);
    let answer = agent.answer(Request::Sign { key: blobs[1].clone(), data: sign_in(b"session-1", &blobs[1]), flags: 0 }, &mut binds, &Peer::default());
    assert_eq!(kind(&answer), proto::SIGN_RESPONSE);
    assert_eq!(asker.asked.load(Ordering::SeqCst), 0);
    // the same key for a session no binding names: unknown destination, asked
    let answer = agent.answer(Request::Sign { key: blobs[1].clone(), data: sign_in(b"session-9", &blobs[1]), flags: 0 }, &mut binds, &Peer::default());
    assert_eq!(kind(&answer), proto::SIGN_RESPONSE);
    assert_eq!(asker.asked.load(Ordering::SeqCst), 1);
    // a sign-in that names another key than the one asked for
    let answer = agent.answer(Request::Sign { key: blobs[1].clone(), data: sign_in(b"session-1", &blobs[0]), flags: 0 }, &mut binds, &Peer::default());
    assert_eq!(kind(&answer), proto::FAILURE);
}

#[test]
fn a_question_answered_for_minutes_is_not_asked_again_and_everything_is_logged() {
    let dir = TempDir::new("agent-ask");
    let (vault, blobs) = vault(KeyPolicy::default());
    let asker = script(vec![Answer::AllowForMinutes(10), Answer::Deny]);
    let agent = agent_with(vault, asker.clone(), Some(SignLog::new(dir.path().join("signatures.jsonl"))));
    let mut binds = Bindings::default();
    let mut git = b"SSHSIG".to_vec();
    put_string(&mut git, b"git");
    let peer = Peer { pid: Some(7), program: "/usr/bin/ssh-keygen".into(), parents: vec!["git".into()] };
    // the script pops from the end: Deny first
    assert_eq!(kind(&agent.answer(Request::Sign { key: blobs[1].clone(), data: git.clone(), flags: 0 }, &mut binds, &peer)), proto::FAILURE);
    assert_eq!(kind(&agent.answer(Request::Sign { key: blobs[1].clone(), data: git.clone(), flags: 0 }, &mut binds, &peer)), proto::SIGN_RESPONSE);
    assert_eq!(kind(&agent.answer(Request::Sign { key: blobs[1].clone(), data: git.clone(), flags: 0 }, &mut binds, &peer)), proto::SIGN_RESPONSE);
    assert_eq!(asker.asked.load(Ordering::SeqCst), 2);
    agent.forget_grants();
    assert_eq!(kind(&agent.answer(Request::Sign { key: blobs[1].clone(), data: git, flags: 0 }, &mut binds, &peer)), proto::FAILURE);
    let lines = agent.log.as_ref().unwrap().newest(10);
    assert_eq!(lines.iter().map(|l| (l.verdict, l.asked)).collect::<Vec<_>>(), vec![(Verdict::Deny, true), (Verdict::Allow, false), (Verdict::Allow, true), (Verdict::Deny, true)]);
    assert!(lines.iter().all(|l| l.dest == "file:git" && l.name == "git" && l.peer.program == "/usr/bin/ssh-keygen"));
}

#[test]
fn the_socket_serves_and_tells_who_asks() {
    let dir = TempDir::new("agent-sock");
    let path = dir.path().join("a").join("agent.sock");
    let (vault, blobs) = vault(KeyPolicy { automation_any_destination: true, ..KeyPolicy::default() });
    let log = SignLog::new(dir.path().join("signatures.jsonl"));
    let agent = Arc::new(agent_with(vault, script(vec![]), Some(log.clone())));
    let running = start(&path, agent).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }
    let mut stream = UnixStream::connect(&path).unwrap();
    let ask = |stream: &mut UnixStream, body: &[u8]| {
        stream.write_all(&proto::frame(body)).unwrap();
        let mut head = [0u8; 4];
        stream.read_exact(&mut head).unwrap();
        let mut answer = vec![0u8; proto::frame_len(head).unwrap()];
        stream.read_exact(&mut answer).unwrap();
        answer
    };
    let list = ask(&mut stream, &[proto::REQUEST_IDENTITIES]);
    let mut r = proto::Reader::new(&list);
    assert_eq!((r.u8(), r.u32()), (Some(proto::IDENTITIES_ANSWER), Some(2)));
    let mut sign = vec![proto::SIGN_REQUEST];
    put_string(&mut sign, &blobs[1]);
    put_string(&mut sign, b"data");
    sign.extend_from_slice(&0u32.to_be_bytes());
    let signed = ask(&mut stream, &sign);
    assert_eq!(signed[0], proto::SIGN_RESPONSE);
    // a frame over the cap closes the connection
    stream.write_all(&u32::try_from(proto::MAX_MESSAGE + 1).unwrap().to_be_bytes()).unwrap();
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(rest.is_empty());
    let line = &log.newest(1)[0];
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        assert_eq!(line.peer.pid, Some(std::process::id()));
        assert!(!line.peer.program.is_empty());
    }
    running.stop();
    assert!(!path.exists());
    // a file that is not a socket is never removed
    std::fs::write(&path, b"keep").unwrap();
    assert!(bind_socket(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"keep");
}

/// The window's asker with nobody at the window: the question is sent and never answered.
struct NobodyThere;

impl Asker for NobodyThere {
    fn ask(&self, q: &Question) -> Answer {
        assert!(q.wait_seconds >= crate::ssh_agent_policy::ASK_SECONDS_MIN);
        let (_keep, answers) = std::sync::mpsc::channel();
        answer_within(&answers, std::time::Duration::from_millis(10))
    }
}

#[test]
fn an_unanswered_question_never_signs_whatever_the_policy() {
    let mut policies = Vec::new();
    for confirm in [Confirm::Always, Confirm::ForMinutes(10), Confirm::NeverForHosts] {
        for at_login in [AtLogin::Automation, AtLogin::Off, AtLogin::AskInWindow] {
            for ask_seconds in [0, 1, 300, u32::MAX] {
                for automation in [false, true] {
                    policies.push(KeyPolicy { confirm, at_login, ask_seconds, automation, ..KeyPolicy::default() });
                }
            }
        }
    }
    for policy in policies {
        let (vault, blobs) = vault(policy.clone());
        let agent = Agent { vault, asker: Arc::new(NobodyThere), log: None, grants: Mutex::new(Grants::default()), now: Box::new(|| 1_000) };
        let mut binds = Bindings::default();
        // no checked destination: every policy without automation for any destination asks
        let answer = agent.answer(Request::Sign { key: blobs[0].clone(), data: b"a commit".to_vec(), flags: 0 }, &mut binds, &Peer::default());
        assert_eq!(kind(&answer), proto::FAILURE, "{policy:?}");
    }
}
