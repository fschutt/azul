#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use super::*;
use std::os::unix::net::UnixStream;

/// One request through a pair of sockets: what the signer answers (the whole reply) and the error line it reports.
fn exchange(signing: &Signing, request: &[u8]) -> (Vec<u8>, Option<String>) {
    let (mut client, mut server) = UnixStream::pair().unwrap();
    client.write_all(request).unwrap();
    client.shutdown(std::net::Shutdown::Write).unwrap();
    let failed = serve_one(signing, &mut server);
    drop(server);
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).unwrap();
    (reply, failed)
}

#[test]
fn the_step_verb_signs_a_text_that_verifies_in_the_step_domain_only() {
    let signing = Signing::generate().unwrap();
    let text = b"the text of a step entry";
    let (reply, failed) = exchange(&signing, format!("step {}\n", text.len()).as_bytes().iter().chain(text.iter()).copied().collect::<Vec<u8>>().as_slice());
    assert_eq!(failed, None);
    let split = reply.iter().position(|b| *b == b'\n').unwrap();
    let head = String::from_utf8(reply[..split].to_vec()).unwrap();
    let sig = String::from_utf8(reply[split + 1..].to_vec()).unwrap();
    assert_eq!(head, format!("ok {}", sig.len()));
    cache_trust::check_bytes(&signing.verify_keys(), DOMAIN_STEP, text, &sig).unwrap();
    assert!(cache_trust::check_bytes(&signing.verify_keys(), cache_trust::DOMAIN_ENTRY, text, &sig).is_err());
}

#[test]
fn a_request_over_the_limit_an_unknown_verb_and_a_broken_line_are_refused_with_one_line_each() {
    let signing = Signing::generate().unwrap();
    let (reply, failed) = exchange(&signing, format!("step {}\n", MOST_REQUEST + 1).as_bytes());
    assert!(reply.starts_with(b"err a request of "), "{}", String::from_utf8_lossy(&reply));
    assert!(failed.unwrap().contains("at most"));
    // the pool list and every other domain are no verb of the signer
    let (reply, failed) = exchange(&signing, b"pool 2\nab");
    assert!(reply.starts_with(b"err pool: a verb of the signer is entry, step, id or public"), "{}", String::from_utf8_lossy(&reply));
    assert!(failed.is_some());
    let (reply, _) = exchange(&signing, b"nonsense\n");
    assert!(reply.starts_with(b"err a request is a verb and a length"));
    let (reply, _) = exchange(&signing, b"step many\n");
    assert!(reply.starts_with(b"err the length of a request is a number"));
    let long = vec![b'x'; MOST_LINE + 5];
    let (reply, _) = exchange(&signing, &long);
    assert!(reply.starts_with(b"err a request line is longer than"), "{}", String::from_utf8_lossy(&reply));
    // a body that ends before its length
    let (reply, _) = exchange(&signing, b"step 10\nabc");
    assert!(reply.starts_with(b"err the body ends early"), "{}", String::from_utf8_lossy(&reply));
    // every refusal is one line
    assert_eq!(reply.iter().filter(|b| **b == b'\n').count(), 1);
}

#[test]
fn a_client_gets_a_signed_entry_from_a_signer_on_a_socket_with_modes_0700_and_0600() {
    use std::os::unix::fs::PermissionsExt;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-signer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let socket = base.canonicalize().unwrap().join("run").join("signer.sock");
    if socket.as_os_str().len() > 100 {
        leave_out(Needs::ShortPath, &format!("{} is too long for a unix socket", socket.display()));
        return;
    }
    let signing = Signing::generate().unwrap();
    let (id, keys) = (signing.key_id().to_string(), signing.verify_keys());
    let served = socket.clone();
    std::thread::spawn(move || {
        let _ = serve(&served, &signing, Askers::SameUser);
    });
    for _ in 0..200 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(socket.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    let remote = Remote::new(socket);
    let sig = remote.sign_step(b"a step").unwrap();
    cache_trust::check_bytes(&keys, DOMAIN_STEP, b"a step", &sig).unwrap();
    assert!(!id.is_empty());
}

#[test]
fn a_client_without_a_signer_says_where_it_looked() {
    let remote = Remote::new(PathBuf::from("/nonexistent-folder/signer.sock"));
    let why = remote.sign_step(b"a step").unwrap_err();
    assert!(why.starts_with("the signer at /nonexistent-folder/signer.sock: "), "{why}");
    let big = vec![0u8; MOST_REQUEST + 1];
    assert!(remote.sign_step(&big).unwrap_err().contains("over the limit of the signer"));
    let none = |_: &str| None;
    assert_eq!(socket_path(&none), None);
}

#[test]
fn the_id_and_public_verbs_answer_what_a_reader_needs_to_believe_the_signer() {
    let signing = Signing::generate().unwrap();
    let ask = |verb: &str| {
        let (reply, failed) = exchange(&signing, format!("{verb} 0\n").as_bytes());
        assert_eq!(failed, None);
        let split = reply.iter().position(|b| *b == b'\n').unwrap();
        String::from_utf8(reply[split + 1..].to_vec()).unwrap()
    };
    assert_eq!(ask("id"), signing.key_id());
    assert_eq!(ask("public"), signing.public_hex());
    let keys = cache_trust::release_key_from(Some(&ask("public"))).unwrap();
    assert_eq!(keys.bundle_id().to_hex(), signing.key_id());
}

#[test]
fn the_signer_answers_three_bad_requests_on_three_connections_and_then_signs() {
    use std::os::unix::net::UnixStream;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-signer-keeps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let socket = base.canonicalize().unwrap().join("run").join("signer.sock");
    if socket.as_os_str().len() > 100 {
        leave_out(Needs::ShortPath, &format!("{} is too long for a unix socket", socket.display()));
        return;
    }
    let signing = Signing::generate().unwrap();
    let keys = signing.verify_keys();
    let served = socket.clone();
    std::thread::spawn(move || {
        let _ = serve(&served, &signing, Askers::SameUser);
    });
    for _ in 0..200 {
        if socket.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let long = vec![b'x'; MOST_LINE + 5];
    let bad: [&[u8]; 3] = [b"pool 2\nab", b"step 99999999\n", &long];
    for request in bad {
        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.write_all(request).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        assert!(reply.starts_with(b"err "), "{}", String::from_utf8_lossy(&reply));
    }
    let sig = Remote::new(socket).sign_step(b"after the bad ones").unwrap();
    cache_trust::check_bytes(&keys, DOMAIN_STEP, b"after the bad ones", &sig).unwrap();
}

#[test]
fn a_signer_for_a_group_wants_a_folder_that_is_closed_to_others() {
    use std::os::unix::fs::PermissionsExt;
    let folder = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azsg-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    let mode = |mode: u32| std::fs::set_permissions(&*folder, std::fs::Permissions::from_mode(mode)).unwrap();
    for open in [0o755, 0o770, 0o777] {
        mode(open);
        let why = serve(&folder.join("s"), &Signing::generate().unwrap(), Askers::Group).unwrap_err();
        assert!(why.contains("750") && !folder.join("s").exists(), "{why}");
    }
    mode(0o750);
    let (signing, socket) = (Signing::generate().unwrap(), folder.join("s"));
    let (id, served) = (signing.key_id().to_string(), socket.clone());
    std::thread::spawn(move || {
        let _ = serve(&served, &signing, Askers::Group);
    });
    for _ in 0..200 {
        if Remote::new(socket.clone()).key_id().is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(Remote::new(socket.clone()).key_id().unwrap(), id);
    assert_eq!(std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o660);
}
