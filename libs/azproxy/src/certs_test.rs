use std::sync::Arc;

use azul_storage::testing::TempDir;

use super::*;
use crate::{pki, tls::Certificates};

const NOW: u64 = 1_800_000_000;

fn limits() -> Limits {
    Limits::default()
}

fn bundle_of(pki: &pki::Pki) -> Vec<u8> {
    join_bundle(&pki.chain_pem, &pki.key_pem)
}

fn pki_of(hosts: &[&str]) -> pki::Pki {
    pki::make(hosts, pki::LONG, 1)
}

fn put(store: &Store, bytes: &[u8]) {
    perm::write_file(&store.bundle_file(), bytes, 0o600, true).unwrap();
}

/// The store of the site `a.test` of a proxy in `dir`, with its folders.
fn site(dir: &TempDir) -> Store {
    Store::new(dir.path().join("state")).ensure_site("a.test").unwrap()
}

#[test]
fn a_bundle_is_split_into_the_chain_and_the_key_in_any_order() {
    let pki = pki_of(&["a.test"]);
    let (chain, key) = split_bundle(&bundle_of(&pki), &limits()).unwrap();
    assert_eq!(chain, pki.chain_pem);
    assert_eq!(key, pki.key_pem);
    let swapped = [pki.key_pem.clone(), pki.chain_pem.clone()].concat();
    let (chain, key) = split_bundle(&swapped, &limits()).unwrap();
    assert_eq!((chain, key), (pki.chain_pem.clone(), pki.key_pem.clone()), "the key may come first");
    assert!(check(&swapped, &limits(), Policy::Hybrid, NOW, None).is_ok());
}

#[test]
fn text_between_the_blocks_and_blocks_of_other_kinds_are_left_out() {
    let pki = pki_of(&["a.test"]);
    let mut text = b"# my certificate\n".to_vec();
    text.extend_from_slice(b"-----BEGIN EC PARAMETERS-----\nBggqhkjOPQMBBw==\n-----END EC PARAMETERS-----\n");
    text.extend_from_slice(&bundle_of(&pki));
    text.extend_from_slice(b"trailing words\n");
    let (chain, key) = split_bundle(&text, &limits()).unwrap();
    assert_eq!((chain, key), (pki.chain_pem, pki.key_pem));
}

#[test]
fn a_bundle_that_is_not_usable_is_refused_with_the_reason() {
    let pki = pki_of(&["a.test"]);
    let key = String::from_utf8(pki.key_pem.clone()).unwrap();
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"hello".to_vec(), "no certificate"),
        (pki.chain_pem.clone(), "no private key"),
        (pki.key_pem.clone(), "no certificate"),
        (vec![0x30, 0x82, 0xff, 0xfe, 0x80], "not text"),
        (b"-----BEGIN CERTIFICATE-----\nAAAA\n".to_vec(), "not closed"),
        (b"-----BEGIN CERTIFICATE\nAAAA\n".to_vec(), "does not end with -----"),
        ([pki.chain_pem.clone(), pki.key_pem.clone(), pki.key_pem.clone()].concat(), "more than one private key"),
        ([pki.chain_pem.clone(), key.replace("PRIVATE KEY", "ENCRYPTED PRIVATE KEY").into_bytes()].concat(), "encrypted"),
    ];
    for (bytes, word) in cases {
        let error = split_bundle(&bytes, &limits()).unwrap_err();
        assert_eq!(error.exit, 65, "{word}");
        assert!(error.message.contains(word), "{word}: {}", error.message);
    }
}

#[test]
fn a_bundle_over_the_caps_is_refused_before_it_is_read() {
    let mut small = limits();
    small.chain_bytes = 1024;
    small.key_bytes = 1024;
    let error = split_bundle(&vec![b'a'; 2049], &small).unwrap_err();
    assert_eq!(error.code, "certificate-too-big");
    assert!(error.message.contains("chain-bytes"), "{}", error.message);
}

#[test]
fn a_pair_that_would_serve_is_imported_and_one_that_would_not_is_never_written() {
    let dir = TempDir::new("azproxy-certs");
    let store = Store::new(dir.path().join("state")).site("a.test").unwrap();
    let one = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    let loaded = import(&store, &bundle_of(&one), &limits(), Policy::Hybrid, NOW).unwrap();
    assert_eq!(loaded.facts.names, vec!["a.test".to_string()]);
    let written = std::fs::read(store.bundle_file()).unwrap();
    assert_eq!(written, bundle_of(&one));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(store.bundle_file()).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let other_key = pki::make_with(&["a.test"], pki::LONG, 1, 9);
    let wrong = join_bundle(&one.chain_pem, &other_key.key_pem);
    assert_eq!(import(&store, &wrong, &limits(), Policy::Hybrid, NOW).unwrap_err().code, "certificate-key");
    assert_eq!(std::fs::read(store.bundle_file()).unwrap(), written, "the pair that was refused did not touch the file");
}

#[test]
fn the_status_file_round_trips_and_a_damaged_one_is_refused() {
    let status = CertStatus { checked: NOW, state: State::Kept, sha256: Some([0xab; 32]), not_after: NOW + 90 * 86_400, names: vec!["a.test".to_string(), "*.b.test".to_string()], policy: Policy::PostQuantumOnly, hybrid: 7, classical: 2, note: "the key does not match".to_string() };
    assert_eq!(CertStatus::parse(&status.to_text()).unwrap(), status);
    let bare = CertStatus { state: State::None, sha256: None, not_after: 0, names: Vec::new(), note: String::new(), policy: Policy::Hybrid, ..status.clone() };
    assert_eq!(CertStatus::parse(&bare.to_text()).unwrap(), bare);
    assert_eq!(status.days_left(NOW), 90);
    assert_eq!(status.days_left(NOW + 100 * 86_400), 0);
    for (from, to) in [("state kept-old", "state fine"), ("sha256 abab", "sha256 zz"), ("hybrid 7", "hybrid x"), ("groups post-quantum-only", "groups none"), ("checked", "looked")] {
        assert!(CertStatus::parse(&status.to_text().replace(from, to)).is_err(), "{to}");
    }
    assert!(CertStatus::parse(&format!("{}extra 1\n", status.to_text())).is_err());
}

#[test]
fn a_note_cannot_carry_a_new_line() {
    let status = CertStatus { checked: 1, state: State::None, sha256: None, not_after: 0, names: Vec::new(), policy: Policy::Hybrid, hybrid: 0, classical: 0, note: "one\ntwo\rthree".to_string() };
    let parsed = CertStatus::parse(&status.to_text()).unwrap();
    assert_eq!(parsed.note, "onetwothree");
}

fn keeper() -> Keeper {
    Keeper::new(Arc::new(Certificates::new()), Policy::Hybrid, "a.test".to_string())
}

#[test]
fn a_look_with_no_file_serves_a_self_signed_pair_until_a_certificate_comes_and_says_which_of_the_two_it_is() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let (status, log) = keeper.look(&store, &limits(), NOW);
    assert_eq!((status.state, status.names.clone()), (State::SelfSigned, vec!["a.test".to_string()]));
    assert!(log.unwrap().contains("a self-signed pair answers HTTPS for a.test"));
    assert!(status.note.contains("no certificate yet") && status.note.contains("azproxy cert"), "{}", status.note);
    assert_eq!(CertStatus::load(&store).unwrap().unwrap(), status);
    let own = keeper.certificates.get("a.test").unwrap().leaf_sha256;
    let (again, log) = keeper.look(&store, &limits(), NOW + 30);
    assert_eq!((again.state, again.sha256, log), (State::SelfSigned, Some(own), None), "the same pair, said once");
    // A proxy that starts again has the same pair: a CDN that was told of it sees no change.
    let restarted = Keeper::new(Arc::new(Certificates::new()), Policy::Hybrid, "a.test".to_string());
    assert_eq!(restarted.look(&store, &limits(), NOW + 60).0.sha256, Some(own));
    // The certificate takes its place at the next look, in the same table, without a restart.
    let real = pki_of(&["a.test"]);
    put(&store, &bundle_of(&real));
    let (status, log) = keeper.look(&store, &limits(), NOW + 90);
    assert_eq!((status.state, status.sha256), (State::Serving, Some(azul_crypto::compat::sha256(&real.leaf_der))));
    assert!(log.unwrap().starts_with("certificate "));
    assert_eq!(keeper.look(&store, &limits(), NOW + 120).0.state, State::Serving);
}

#[test]
fn a_self_signed_pair_near_its_end_is_made_new_by_a_look() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let first = keeper.look(&store, &limits(), NOW).0.sha256;
    let (later, log) = keeper.look(&store, &limits(), NOW + 380 * 86_400);
    assert_eq!(later.state, State::SelfSigned);
    assert!(later.sha256 != first && log.is_some());
}

#[test]
fn a_look_takes_a_new_certificate_once_and_says_so() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let one = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    put(&store, &bundle_of(&one));
    let (status, log) = keeper.look(&store, &limits(), NOW);
    assert_eq!(status.state, State::Serving);
    assert_eq!(status.names, vec!["a.test".to_string()]);
    assert_eq!(status.sha256, Some(azul_crypto::compat::sha256(&one.leaf_der)));
    assert!(log.unwrap().starts_with("certificate "), "the first certificate is logged");
    assert_eq!(keeper.certificates.get("a.test").unwrap().chain, 2);
    let (again, log) = keeper.look(&store, &limits(), NOW + 30);
    assert_eq!((again.state, log), (State::Serving, None), "a look at the same file says nothing");
    assert_eq!(again.checked, NOW + 30);
}

#[test]
fn a_rotation_swaps_the_certificate_and_a_bad_file_leaves_the_old_one_serving() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let one = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    let two = pki::make_with(&["a.test", "b.test"], pki::LONG, 1, 3);
    put(&store, &bundle_of(&one));
    keeper.look(&store, &limits(), NOW);
    put(&store, &bundle_of(&two));
    let (status, log) = keeper.look(&store, &limits(), NOW + 30);
    assert_eq!(status.state, State::Serving);
    assert_eq!(status.names, vec!["a.test".to_string(), "b.test".to_string()]);
    assert!(log.is_some());
    assert_eq!(keeper.certificates.get("a.test").unwrap().leaf_sha256, azul_crypto::compat::sha256(&two.leaf_der));

    let mismatch = join_bundle(&one.chain_pem, &two.key_pem);
    put(&store, &mismatch);
    let (status, log) = keeper.look(&store, &limits(), NOW + 60);
    assert_eq!(status.state, State::Kept);
    assert!(status.note.contains("not the key of the certificate"), "{}", status.note);
    assert!(log.unwrap().contains("not taken"));
    assert_eq!(keeper.certificates.get("a.test").unwrap().leaf_sha256, azul_crypto::compat::sha256(&two.leaf_der), "the old certificate still serves");

    put(&store, b"garbage");
    assert_eq!(keeper.look(&store, &limits(), NOW + 90).0.state, State::Kept);
    let expired = pki::make_with(&["a.test"], (1_577_836_800, 1_580_515_200), 1, 4);
    put(&store, &bundle_of(&expired));
    let (status, _) = keeper.look(&store, &limits(), NOW + 120);
    assert_eq!(status.state, State::Kept);
    assert!(status.note.contains("ran out"), "{}", status.note);

    put(&store, &bundle_of(&one));
    assert_eq!(keeper.look(&store, &limits(), NOW + 150).0.state, State::Serving, "a good file after a bad one is taken");
}

#[test]
fn a_file_that_goes_away_leaves_the_certificate_in_use() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    put(&store, &bundle_of(&pki_of(&["a.test"])));
    keeper.look(&store, &limits(), NOW);
    std::fs::remove_file(store.bundle_file()).unwrap();
    assert_eq!(keeper.look(&store, &limits(), NOW + 30).0.state, State::Serving);
}

#[test]
fn a_bundle_file_over_the_cap_is_a_note_and_not_a_crash() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let mut small = limits();
    small.chain_bytes = 1024;
    small.key_bytes = 1024;
    put(&store, &vec![b'x'; 5000]);
    let (status, _) = keeper().look(&store, &small, NOW);
    assert_eq!(status.state, State::SelfSigned);
    assert!(status.note.contains("chain-bytes") || status.note.contains("bigger") || status.note.contains("larger"), "{}", status.note);
}

#[test]
fn the_days_left_note_starts_under_renew_days() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let soon = pki::make(&["a.test"], (NOW - 86_400, NOW + 10 * 86_400 + 100), 1);
    put(&store, &bundle_of(&soon));
    let keeper = keeper();
    let mut thirty = limits();
    thirty.renew_days = 30;
    let (status, _) = keeper.look(&store, &thirty, NOW);
    assert_eq!(status.state, State::Serving);
    assert!(status.note.contains("10 days left") && status.note.contains("renew-days 30"), "{}", status.note);
    let (status, _) = keeper.look(&store, &thirty, NOW + 9 * 86_400);
    assert!(status.note.contains("1 day left"), "{}", status.note);
    let mut early = limits();
    early.renew_days = 5;
    assert_eq!(keeper.look(&store, &early, NOW).0.note, "", "outside renew-days the note is empty");
}

#[test]
fn the_report_of_a_check_names_the_certificate() {
    let pki = pki_of(&["a.test", "b.test"]);
    let mut out = Vec::new();
    check_report(&bundle_of(&pki), &limits(), NOW, None, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains(&format!("AZ-CERT-SHA256={}\n", hex(&azul_crypto::compat::sha256(&pki.leaf_der)))), "{text}");
    assert!(text.contains("AZ-CERT-NAMES=a.test,b.test\n") && text.contains(&format!("AZ-CERT-NOT-AFTER={}\n", pki::LONG.1)), "{text}");
    assert!(text.contains(&format!("AZ-CERT-DAYS={}\n", (pki::LONG.1 - NOW) / 86_400)), "{text}");
    assert!(text.ends_with("AZ-CERT-SELF=no\n"), "{text}");
    let mut own = Vec::new();
    check_report(&crate::selfsigned::make("a.test", NOW, &mut azul_crypto::rng::testing::SeqRng::counting(3, 256)).unwrap(), &limits(), NOW, None, &mut own).unwrap();
    assert!(String::from_utf8(own).unwrap().ends_with("AZ-CERT-SELF=yes\n"));
    assert!(check_report(b"nope", &limits(), NOW, None, &mut Vec::new()).is_err());
}

#[test]
fn the_handshake_counts_are_in_the_status() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let (status, _) = keeper.look(&store, &limits(), NOW);
    assert_eq!((status.hybrid, status.classical), (0, 0));
}

#[test]
fn a_certificate_must_name_the_host_of_the_site_it_is_for() {
    let pki = pki_of(&["a.test", "www.a.test"]);
    let bundle = bundle_of(&pki);
    assert!(check(&bundle, &limits(), Policy::Hybrid, NOW, Some("a.test")).is_ok());
    assert!(check(&bundle, &limits(), Policy::Hybrid, NOW, Some("www.a.test")).is_ok());
    let error = check(&bundle, &limits(), Policy::Hybrid, NOW, Some("b.test")).unwrap_err();
    assert_eq!((error.code.as_str(), error.exit), ("certificate-host", 65));
    assert!(error.message.contains("a.test, www.a.test") && error.message.contains("not for b.test"), "{}", error.message);
    let wild = bundle_of(&pki_of(&["*.pages.test"]));
    assert!(check(&wild, &limits(), Policy::Hybrid, NOW, Some("shop.pages.test")).is_ok());
    assert!(check(&wild, &limits(), Policy::Hybrid, NOW, Some("a.b.pages.test")).is_err(), "a wildcard covers one label");
    assert!(check(&wild, &limits(), Policy::Hybrid, NOW, Some("pages.test")).is_err(), "and not the name without the label");
}

#[test]
fn a_host_that_is_no_host_name_is_a_usage_failure_before_the_certificate_is_read() {
    let bundle = bundle_of(&pki_of(&["a.test"]));
    for bad in ["A.test", "a b", "../a", "", "a.test:443"] {
        assert_eq!(check(&bundle, &limits(), Policy::Hybrid, NOW, Some(bad)).unwrap_err().exit, 64, "{bad:?}");
    }
    assert_eq!(check(b"not a bundle", &limits(), Policy::Hybrid, NOW, Some("A.test")).unwrap_err().exit, 64, "the name is looked at first");
}

#[test]
fn a_good_certificate_of_another_host_is_never_written_for_a_site() {
    let dir = TempDir::new("azproxy-certs");
    let proxy = Store::new(dir.path().join("state"));
    let site_a = proxy.ensure_site("a.test").unwrap();
    let for_b = bundle_of(&pki_of(&["b.test"]));
    let error = import(&site_a, &for_b, &limits(), Policy::Hybrid, NOW).unwrap_err();
    assert_eq!(error.code, "certificate-host");
    assert!(!site_a.bundle_file().exists(), "nothing was written");
    let own = import(&proxy.ensure_site("b.test").unwrap(), &for_b, &limits(), Policy::Hybrid, NOW);
    assert!(own.is_ok(), "the same bundle is fine for the site it names");
    assert_eq!(import(&proxy, &for_b, &limits(), Policy::Hybrid, NOW).unwrap_err().exit, 64, "the folder of the proxy is no site");
}

#[test]
fn a_look_does_not_take_a_certificate_for_another_host_and_the_old_one_keeps_serving() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let own = pki::make_with(&["a.test"], pki::LONG, 1, 2);
    let other = pki::make_with(&["b.test"], pki::LONG, 1, 3);
    put(&store, &bundle_of(&other));
    let (status, log) = keeper.look(&store, &limits(), NOW);
    assert_eq!(status.state, State::SelfSigned);
    assert!(status.note.contains("not for a.test"), "{}", status.note);
    assert!(log.unwrap().contains("not taken"), "why the file was not taken is said, not what stands in for it");
    assert!(keeper.look(&store, &limits(), NOW + 10).0.note.contains("not for a.test"), "the next look says it again");
    assert_eq!(keeper.certificates.get("a.test").unwrap().facts.names, ["a.test"], "the self-signed pair, and never the certificate of the other host");
    assert!(keeper.certificates.get("b.test").is_none(), "no table entry for the other name");
    put(&store, &bundle_of(&own));
    assert_eq!(keeper.look(&store, &limits(), NOW + 30).0.state, State::Serving);
    put(&store, &bundle_of(&other));
    let (status, _) = keeper.look(&store, &limits(), NOW + 60);
    assert_eq!(status.state, State::Kept, "a certificate of another host is a bad file like any other");
    assert_eq!(keeper.certificates.get("a.test").unwrap().leaf_sha256, azul_crypto::compat::sha256(&own.leaf_der));
}

#[test]
fn every_site_has_its_own_keeper_and_its_own_entry_of_the_table() {
    let dir = TempDir::new("azproxy-certs");
    let proxy = Store::new(dir.path().join("state"));
    let certificates = Arc::new(Certificates::new());
    let hosts = ["a.test", "b.test"];
    let mut sites = Vec::new();
    for host in hosts {
        let store = proxy.ensure_site(host).unwrap();
        put(&store, &bundle_of(&pki_of(&[host])));
        sites.push((store, Keeper::new(Arc::clone(&certificates), Policy::Hybrid, host.to_string())));
    }
    sites.push((proxy.ensure_site("c.test").unwrap(), Keeper::new(Arc::clone(&certificates), Policy::Hybrid, "c.test".to_string())));
    let states: Vec<State> = sites.iter().map(|(store, keeper)| keeper.look(store, &limits(), NOW).0.state).collect();
    assert_eq!(states, [State::Serving, State::Serving, State::SelfSigned], "a site with no file has its self-signed pair, and the others are not held up");
    assert_eq!(certificates.hosts(), ["a.test", "b.test", "c.test"]);
    assert_eq!(CertStatus::load(&sites[1].0).unwrap().unwrap().names, ["b.test"], "each site writes its own status file");
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        certs::remote_cert::{cert_script, TAKE_SECONDS},
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn parses(script: &str) -> bool {
        use std::{
            io::Write as _,
            process::{Command, Stdio},
        };
        let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
        true
    }

    fn record() -> ProxyRecord {
        ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    fn setup(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>) -> (TempDir, Home, Scripted) {
        let dir = TempDir::new("azproxy-certs");
        let home = Home::new(dir.path());
        home.save_record(&record()).unwrap();
        let ssh = Scripted::new(1).answering(answers);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        (dir, home, ssh)
    }

    #[test]
    fn the_script_is_valid_shell_and_carries_the_bundle_in_a_here_document() {
        let pki = pki_of(&["a.test"]);
        let bundle = bundle_of(&pki);
        let script = cert_script(&bundle, "0123456789abcdef", None, &Instance::default(), &mut SeqRng::new(&[0xab; 64])).unwrap();
        assert!(parses(&script));
        assert!(script.contains("<<'AZPROXY_END_ABABABABABABABAB'\n-----BEGIN CERTIFICATE-----"), "{script}");
        assert!(script.contains(&String::from_utf8(pki.key_pem.clone()).unwrap()));
        assert!(script.contains("AZPROXY_END_ABABABABABABABAB\n"));
        for line in ["cert-check --site \"$SITE\" <", "az_put 0600 \"$ROOT/sites/$SITE/tls/bundle.pem\" < \"$TMP/bundle\"", "az_dir \"$ROOT/sites\" \"$ROOT/sites/$SITE\" \"$ROOT/sites/$SITE/tls\"", "status --root \"$ROOT\" --site \"$SITE\"", "AZ-ERROR=not-installed", "*0123456789abcdef*"] {
            assert!(script.contains(line), "{line}\n{script}");
        }
        assert!(script.find("cert-check").unwrap() < script.find("bundle.pem").unwrap(), "the pair is checked before it is put in place");
        assert!(script.contains(&format!("seq 1 {}", TAKE_SECONDS / 2)));
    }

    #[test]
    fn the_command_line_has_no_secret_in_any_argument() {
        let pki = pki_of(&["a.test"]);
        let key = String::from_utf8(pki.key_pem).unwrap();
        let body: String = key.lines().filter(|line| !line.starts_with("-----")).collect();
        let script = cert_script(&bundle_of(&pki_of(&["a.test"])), "ab", None, &Instance::default(), &mut SeqRng::new(&[1; 64])).unwrap();
        for line in script.lines().filter(|line| line.contains("$BIN") || line.contains("$SUDO")) {
            assert!(!line.contains(&body), "{line}");
        }
    }

    #[test]
    fn a_marker_that_is_in_the_text_is_not_used() {
        let mut bundle = bundle_of(&pki_of(&["a.test"]));
        bundle.extend_from_slice(b"# AZPROXY_END_ABABABABABABABAB\n");
        let mut bytes = vec![0xab; 8];
        bytes.extend_from_slice(&[0xcd; 8]);
        let script = cert_script(&bundle, "ab", None, &Instance::default(), &mut SeqRng::new(&bytes)).unwrap();
        assert!(script.contains("<<'AZPROXY_END_CDCDCDCDCDCDCDCD'"), "{script}");
    }

    #[test]
    fn a_certificate_that_the_proxy_takes_is_reported_with_the_next_command() {
        let pki = pki_of(&["a.test", "www.a.test"]);
        let loaded = check(&bundle_of(&pki), &limits(), Policy::Hybrid, NOW, None).unwrap();
        let short = hex(&loaded.leaf_sha256)[..16].to_string();
        let said = format!("AZ-CERT-SHA256={}\nAZ-TAKEN=yes\nAZ-CERTIFICATE=serving, 90 days left, sha256 {short}\nAZ-SITE=a.test\nAZ-STATE=changed\n", hex(&loaded.leaf_sha256));
        let (_dir, home, ssh) = setup(vec![output(0, &said, "")]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        remote_cert::cert_remote(&ssh, &home, "web", None, &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut out, &mut err).unwrap();
        let (out, err) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
        assert!(out.contains("certificate for a.test, www.a.test:"), "{out}");
        assert!(out.contains("web serves it now: serving, 90 days left"), "{out}");
        assert_eq!(out.lines().last(), Some("Next: open https://a.test/"), "the site the script said it used");
        assert!(err.contains("[1/3]") && err.contains("[2/3]") && err.contains("[3/3]"), "{err}");
        assert_eq!(ssh.scripts().len(), 1);
        assert!(ssh.scripts()[0].contains(&format!("*{short}*")));
    }

    #[test]
    fn a_certificate_that_is_in_place_but_not_taken_yet_says_so() {
        let pki = pki_of(&["a.test"]);
        let loaded = check(&bundle_of(&pki), &limits(), Policy::Hybrid, NOW, None).unwrap();
        let (_dir, home, ssh) = setup(vec![output(0, "AZ-TAKEN=no\nAZ-CERTIFICATE=none\nAZ-STATE=changed\n", "")]);
        let mut out = Vec::new();
        remote_cert::cert_remote(&ssh, &home, "web", None, &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut out, &mut Vec::new()).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("has not taken it yet"));
    }

    #[test]
    fn a_server_that_refuses_the_pair_and_a_proxy_that_is_not_installed_are_failures() {
        let pki = pki_of(&["a.test"]);
        let loaded = check(&bundle_of(&pki), &limits(), Policy::Hybrid, NOW, None).unwrap();
        let (_d1, home, ssh) = setup(vec![output(43, "", "AZ-ERROR=azproxy: the certificate ran out on Mon, 01 Jan 2024\n")]);
        let refused = remote_cert::cert_remote(&ssh, &home, "web", None, &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert!(refused.message.contains("ran out"), "{}", refused.message);
        let (_d2, home, ssh) = setup(vec![output(40, "", "AZ-ERROR=not-installed\n")]);
        let missing = remote_cert::cert_remote(&ssh, &home, "web", None, &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(missing.code, "not-installed");
        let unknown = remote_cert::cert_remote(&ssh, &home, "nope", None, &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(unknown.code, "unknown-proxy");
    }

    #[test]
    fn the_script_names_the_site_or_asks_the_server_for_the_only_one() {
        let bundle = bundle_of(&pki_of(&["shop.a.test"]));
        let named = cert_script(&bundle, "ab", Some("shop.a.test"), &Instance::default(), &mut SeqRng::new(&[1; 64])).unwrap();
        assert!(parses(&named) && named.contains("SITE=shop.a.test\n") && named.contains("AZ-ERROR=sites-full"), "{named}");
        let only = cert_script(&bundle, "ab", None, &Instance::default(), &mut SeqRng::new(&[1; 64])).unwrap();
        assert!(parses(&only) && only.contains("AZ-ERROR=site-needed"), "{only}");
        for bad in ["Shop.a.test", "a b", "a;rm", "../x", "a/b", "$(x)", ""] {
            assert_eq!(cert_script(&bundle, "ab", Some(bad), &Instance::default(), &mut SeqRng::new(&[1; 64])).unwrap_err().exit, 64, "{bad:?}");
        }
    }

    #[test]
    fn a_server_that_has_no_site_or_several_says_to_name_one() {
        let pki = pki_of(&["a.test"]);
        let loaded = check(&bundle_of(&pki), &limits(), Policy::Hybrid, NOW, None).unwrap();
        let (_dir, home, ssh) = setup(vec![output(44, "", "AZ-ERROR=site-needed\n")]);
        let error = remote_cert::cert_remote(&ssh, &home, "web", None, &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(error.code, "site-needed");
        assert!(error.message.contains("--site HOST"), "{}", error.message);
        let (_dir, home, ssh) = setup(vec![output(45, "", "AZ-ERROR=sites-full\n")]);
        let full = remote_cert::cert_remote(&ssh, &home, "web", Some("z.test"), &bundle_of(&pki), &loaded, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(full.code, "sites-full");
        assert!(full.message.contains("sites"), "{}", full.message);
    }
}

#[cfg(feature = "install")]
mod instance {
    use azul_crypto::rng::testing::SeqRng;

    use super::*;
    use crate::{certs::remote_cert::cert_script, unit::Instance};

    #[test]
    fn the_script_of_an_instance_puts_the_certificate_in_its_own_folder_and_asks_its_own_settings() {
        let two = Instance::new(Some("two")).unwrap();
        let script = cert_script(&bundle_of(&pki_of(&["a.test"])), "ab", Some("a.test"), &two, &mut SeqRng::new(&[1; 64])).unwrap();
        for line in ["ROOT=/var/lib/azproxy-two\n", "AS='runuser -u azproxy-two --'", "az_dir \"$ROOT/sites\"", "status --config /etc/azproxy/azproxy-two.conf --root \"$ROOT\" --site \"$SITE\""] {
            assert!(script.contains(line), "{line:?}\n{script}");
        }
        for never in ["-o azproxy -g", "ROOT=/var/lib/azproxy\n", "azproxy.conf"] {
            assert!(!script.contains(never), "{never:?}\n{script}");
        }
    }
}

#[test]
fn a_look_at_a_bundle_that_has_not_changed_does_not_read_it_again_and_does_not_write_the_status_again() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let one = pki_of(&["a.test"]);
    let bytes = bundle_of(&one);
    put(&store, &bytes);
    let (first, _) = keeper.look(&store, &limits(), NOW);
    assert_eq!(first.state, State::Serving);
    let written = std::fs::metadata(store.certificate_file()).unwrap().modified().unwrap();
    let stamp = std::fs::metadata(store.bundle_file()).unwrap().modified().unwrap();
    // The same length and the same date, other content: a look that read the file again would find garbage and say Kept.
    std::fs::write(store.bundle_file(), vec![b'x'; bytes.len()]).unwrap();
    std::fs::OpenOptions::new().write(true).open(store.bundle_file()).unwrap().set_modified(stamp).unwrap();
    let (again, log) = keeper.look(&store, &limits(), NOW + 30);
    assert_eq!((again.state, log), (State::Serving, None), "the file is not read again");
    assert_eq!(again.checked, NOW + 30, "the answer says when the look was made");
    assert_eq!(CertStatus::load(&store).unwrap().unwrap().checked, NOW, "the file of the status is not written again for a look that found the same");
    assert_eq!(std::fs::metadata(store.certificate_file()).unwrap().modified().unwrap(), written);
    // A file with another date is read: here it is garbage, and the certificate in use keeps serving.
    std::fs::write(store.bundle_file(), vec![b'y'; bytes.len() + 1]).unwrap();
    let (kept, log) = keeper.look(&store, &limits(), NOW + 60);
    assert_eq!(kept.state, State::Kept);
    assert!(log.unwrap().contains("not taken"));
    assert_eq!(CertStatus::load(&store).unwrap().unwrap().state, State::Kept, "a changed finding is written");
}

#[test]
fn a_certificate_that_has_run_out_is_looked_at_again_whatever_the_date_of_the_file() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let short = pki::make_with(&["a.test"], (1_790_000_000, 1_800_100_000), 1, 2);
    put(&store, &bundle_of(&short));
    assert_eq!(keeper.look(&store, &limits(), NOW).0.state, State::Serving);
    let (later, log) = keeper.look(&store, &limits(), 1_800_100_000 + 10);
    assert_eq!(later.state, State::Kept, "the file is read again after the end of the certificate, and it is not good any more: {}", later.note);
    assert!(log.is_some());
    let fresh = pki::make_with(&["a.test"], (1_790_000_000, 1_900_000_000), 1, 3);
    put(&store, &bundle_of(&fresh));
    assert_eq!(keeper.look(&store, &limits(), 1_800_100_000 + 20).0.state, State::Serving);
}

#[test]
fn a_site_is_marked_while_its_certificate_is_its_own_issuer_and_not_when_an_authority_gave_it() {
    let dir = TempDir::new("azproxy-certs");
    let store = site(&dir);
    let keeper = keeper();
    let version = store.versions_dir().join("1-x");
    assert!(vouched(&version), "nothing was looked at yet");
    keeper.look(&store, &limits(), NOW);
    assert!(!vouched(&version), "the self-signed pair of the server");
    let real = pki_of(&["a.test"]);
    put(&store, &bundle_of(&real));
    keeper.look(&store, &limits(), NOW + 30);
    assert!(vouched(&version));
    let hand_made = crate::selfsigned::make("a.test", NOW, &mut azul_crypto::rng::testing::SeqRng::counting(3, 256)).unwrap();
    put(&store, &hand_made);
    assert_eq!(keeper.look(&store, &limits(), NOW + 60).0.state, State::Serving);
    assert!(!vouched(&version), "a file that was made by hand is no better");
}
