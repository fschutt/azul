//! The tests of `acme_owner.rs`: what the owner's computer asks, writes and says. The authority is the one of `ca_test.rs`; the servers
//! are a scripted ssh that answers each script from a list (`scripted_test.rs`), and the scripts themselves are read, never run on a
//! server, except that each is given to `sh -n`.

use std::{cell::RefCell, sync::Arc};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::ca::{ca, Ca, SharedCa, Zone, DIRECTORY, HOST, NOW};

fn authority() -> Arc<Ca> {
    let zone: Zone = Arc::default();
    Arc::new(ca(&zone))
}

fn connect_to(authority: &Arc<Ca>) -> impl Fn(&str) -> Result<Box<dyn Transport>, String> {
    let authority = Arc::clone(authority);
    move |_| Ok(Box::new(SharedCa(Arc::clone(&authority))) as Box<dyn Transport>)
}

fn ask() -> Ask<'static> {
    Ask { host: HOST, names: Vec::new(), dns: None, staging: false, directory: Some(DIRECTORY), accept_terms: true, email: None, new_account: false, renew: false, wait_seconds: 30, now: crate::ca::NOW }
}

fn rng() -> SeqRng {
    SeqRng::counting(1, 4096)
}

fn no_sleep(_: u64) {}

/// The two steps before anything goes to a server, for servers that have nothing for the host.
fn planned(home: &Home, scope: &str, ask: &Ask<'_>, connect: Connect<'_>, rng: &mut SeqRng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Plan, Failure> {
    let agreed = agree(ask, connect, rng, &no_sleep, err)?;
    prepare(home, &acme::Holder::proxy(scope), ask, &[], agreed, rng, out, err)
}

/// Fails when a network that was founded again goes on with the account of the old one: the servers that were thrown out have its key, and could get certificates
/// for the websites of the new one.
#[test]
fn a_network_that_was_founded_again_gets_an_account_of_its_own() {
    let dir = TempDir::new("azproxy-acme-owner");
    let home = Home::new(dir.path().join("home"));
    let connect = connect_to(&authority());
    let account = |origin: [u8; 16], seed: u8| {
        let (mut rng, mut out) = (SeqRng::counting(seed, 4096), Vec::new());
        let agreed = agree(&ask(), &connect, &mut rng, &no_sleep, &mut Vec::new()).unwrap();
        let plan = prepare(&home, &acme::Holder::network("main", &origin), &ask(), &[], agreed, &mut rng, &mut out, &mut Vec::new()).unwrap();
        assert!(String::from_utf8(out).unwrap().starts_with("account of main at "), "a person reads the name");
        (plan.account, plan.thumbprint)
    };
    let (old, new) = (account([1; 16], 1), account([2; 16], 100));
    assert!(old.0 != new.0 && old.1 != new.1, "{old:?} {new:?}");
    assert_eq!(account([1; 16], 200), old, "the key is made once");
}

fn plan_of(dir: &TempDir, renew: bool) -> Plan {
    let home = Home::new(dir.path().join("home"));
    let (account, _) = acme::account_key(&home, "main", DIRECTORY, &mut rng(), false).unwrap();
    let settings = acme_site::Settings { directory: DIRECTORY.to_string(), contact: Some("me@example.org".to_string()), terms: Some("https://ca.test/terms.pdf".to_string()), way: crate::acme_site::Way::Http, names: Vec::new() };
    Plan::new(HOST, "main", settings, &account, renew, 30).unwrap()
}

#[test]
fn the_authority_is_a_word_for_the_two_that_are_known_and_an_address_for_any_other() {
    assert_eq!(directory_of(None, false).unwrap(), acme::LETS_ENCRYPT);
    assert_eq!(directory_of(Some("letsencrypt"), false).unwrap(), acme::LETS_ENCRYPT);
    assert_eq!(directory_of(None, true).unwrap(), acme::LETS_ENCRYPT_STAGING);
    assert_eq!(directory_of(Some("letsencrypt-staging"), false).unwrap(), acme::LETS_ENCRYPT_STAGING);
    assert_eq!(directory_of(Some("https://ca.test/dir"), false).unwrap(), "https://ca.test/dir");
    let both = directory_of(Some("https://ca.test/dir"), true).unwrap_err();
    assert_eq!(both.exit, exit::USAGE);
    assert!(both.message.contains("--staging") && both.message.contains("--acme-directory"), "{}", both.message);
}

#[test]
fn a_plan_has_the_thumbprint_of_the_key_and_refuses_a_host_that_is_no_name() {
    let dir = TempDir::new("azproxy-acme-owner");
    let plan = plan_of(&dir, false);
    assert_eq!(plan.thumbprint.len(), 43);
    assert!(plan.key_pem.starts_with("-----BEGIN PRIVATE KEY-----"));
    let account = Es256Key::from_secret(&[3u8; 32]).unwrap();
    for bad in ["", "localhost", "Upper.test", "a b.test", "a;b.test", "*.test"] {
        assert_eq!(Plan::new(bad, "main", plan.settings.clone(), &account, false, 30).err().unwrap().exit, exit::USAGE, "{bad:?}");
    }
}

#[test]
fn what_a_server_says_about_port_80_is_read_and_each_trouble_is_a_sentence_with_the_command_that_fixes_it() {
    let said = |https: &str, redirect: &str, port80: &str| format!("AZ-ACME-THUMBPRINT=abc-_\nAZ-ACME-HTTPS={https}\nAZ-ACME-REDIRECT={redirect}\nAZ-ACME-DIRECTORY=ca.test\nAZ-ACME-PORT80={port80}\n");
    let good = Facts::read(&said("on", "80", "ours")).unwrap();
    assert_eq!(good, Facts { https: true, redirect: Some(80), port80: Port80::Ours, thumbprint: "abc-_".to_string() });
    assert_eq!(good.problem("web1", Way::Http), None);
    assert_eq!(Facts::read(&said("on", "80", "unknown")).unwrap().problem("web1", Way::Http), None, "a server without ss cannot tell, and is not refused for that");
    let off = Facts::read(&said("off", "none", "free")).unwrap().problem("web1", Way::Http).unwrap();
    assert!(off.starts_with("web1: HTTPS is off") && off.ends_with("azproxy install --server web1 --public"), "{off}");
    let none = Facts::read(&said("on", "none", "free")).unwrap().problem("web1", Way::Http).unwrap();
    assert!(none.contains("no listener on port 80") && none.ends_with("azproxy install --server web1 --public"), "{none}");
    let moved = Facts::read(&said("on", "8080", "free")).unwrap().problem("web1", Way::Http).unwrap();
    assert!(moved.contains("on port 8080") && moved.ends_with("azproxy install --server web1 --public --redirect-port 80"), "{moved}");
    let taken = Facts::read(&said("on", "80", "taken:nginx (pid 412)")).unwrap();
    assert_eq!(taken.port80, Port80::Taken("nginx (pid 412)".to_string()));
    assert!(taken.problem("web1", Way::Http).unwrap().contains("port 80 is taken by nginx (pid 412)"), "{:?}", taken.problem("web1", Way::Http));
    let free = Facts::read(&said("on", "80", "free")).unwrap().problem("web1", Way::Http).unwrap();
    assert!(free.contains("nothing listens on port 80") && free.ends_with("azproxy status --proxy web1"), "{free}");
}

#[test]
fn an_answer_that_is_not_the_facts_is_not_read_and_what_is_read_is_made_clean() {
    assert_eq!(Facts::read(""), None);
    assert_eq!(Facts::read("AZ-ACME-HTTPS=on\nAZ-ACME-REDIRECT=80\nAZ-ACME-PORT80=ours\n"), None, "no thumbprint");
    assert_eq!(Facts::read("AZ-ACME-THUMBPRINT=a\nAZ-ACME-HTTPS=maybe\nAZ-ACME-REDIRECT=80\nAZ-ACME-PORT80=ours\n"), None);
    assert_eq!(Facts::read("AZ-ACME-THUMBPRINT=a\nAZ-ACME-HTTPS=on\nAZ-ACME-REDIRECT=99999\nAZ-ACME-PORT80=ours\n"), None);
    let dirty = Facts::read("AZ-ACME-THUMBPRINT=a b\u{7}c;$(x)\nAZ-ACME-HTTPS=on\nAZ-ACME-REDIRECT=80\nAZ-ACME-PORT80=taken:ng\u{1b}[31minx\n").unwrap();
    assert_eq!(dirty.thumbprint, "abcx");
    assert_eq!(dirty.port80, Port80::Taken("ng[31minx".to_string()), "no escape sequence reaches the terminal");
}

#[test]
fn a_report_of_a_server_is_words_for_the_person_and_says_whether_it_is_good() {
    let reported = |outcome: &str, certificate: &str, note: &str| Reported { outcome: outcome.to_string(), certificate: certificate.to_string(), note: note.to_string(), done: None, tried: None };
    let issued = reported("issued", "serving, 89 days left", "89 days left, serving. This proxy renews it by itself, at a third of its lifetime, from 2027-03-01 00:00 UTC.");
    assert!(issued.good() && issued.words("web1").starts_with("web1: 89 days left, serving."));
    let limit = reported("limit", "none", "no certificate yet: waiting for the CA's weekly limit. Next try in 24 h.");
    assert!(limit.good(), "a wait for the limit is not a failure");
    assert_eq!(limit.words("web6"), "web6: no certificate yet: waiting for the CA's weekly limit. Next try in 24 h.");
    let failed = reported("failed", "none", "URGENT: no certificate. The authority did not give one 1 time since 2027-01-15 08:00 UTC; last: \"no\". Next try in 1 h.");
    assert!(!failed.good() && failed.words("web2").starts_with("web2: URGENT: no certificate."));
    let waiting = reported("", "none", "");
    assert!(!waiting.good());
    assert!(waiting.words("web3").contains("did not come in the time that was waited. The request stays on the server") && waiting.words("web3").ends_with("azproxy status --proxy web3"));
    let had = reported("", "serving, 40 days left", "40 days left, serving. This proxy renews it by itself, at a third of its lifetime, from 2027-02-01 00:00 UTC.");
    assert!(had.good() && had.words("web4").starts_with("web4: 40 days left, serving."), "a server that had a certificate before is good");
    let read = Reported::read("AZ-ACME-CERT=serving, 89 days left\nAZ-ACME-NOTE=ok\u{7}\nAZ-ACME-OUTCOME=issued\n");
    assert_eq!(read, reported("issued", "serving, 89 days left", "ok"));
    assert_eq!(Reported::read(""), Reported::default());
}

#[test]
fn the_sentences_about_the_terms_and_staging_say_what_to_do() {
    assert_eq!(terms_sentence(acme::LETS_ENCRYPT, "https://letsencrypt.org/terms.pdf"), "acme-v02.api.letsencrypt.org has terms of service: https://letsencrypt.org/terms.pdf. Read them, and if you agree add --accept-terms");
    let mut out = Vec::new();
    say_staging(&mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("staging: ") && text.contains("no browser trusts") && text.contains("without --staging"), "{text}");
    assert_eq!((no_transport("cannot be made").exit, no_transport("x").code.as_str()), (exit::REFUSED, "acme-transport"));
}

#[test]
fn terms_that_are_not_accepted_stop_everything_before_a_key_is_made() {
    let dir = TempDir::new("azproxy-acme-owner");
    let home = Home::new(dir.path().join("home"));
    let authority = authority();
    let connect = connect_to(&authority);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let refused = planned(&home, "main", &Ask { accept_terms: false, ..ask() }, &connect, &mut rng(), &mut out, &mut err).err().unwrap();
    assert_eq!((refused.exit, refused.code.as_str()), (exit::REFUSED, "terms-not-accepted"));
    assert!(refused.message.contains("ca.test has terms of service: https://ca.test/terms.pdf") && refused.message.contains("--accept-terms"), "{}", refused.message);
    assert!(!acme::acme_dir(&home).exists(), "no account key is made before the person has read the terms");
    assert_eq!(authority.log(), ["GET /directory"], "nothing but the directory was asked");
    assert!(out.is_empty());
}

#[test]
fn accepted_terms_make_the_account_key_once_and_the_plan_has_what_the_person_typed_and_nothing_else() {
    let dir = TempDir::new("azproxy-acme-owner");
    let home = Home::new(dir.path().join("home"));
    let authority = authority();
    let connect = connect_to(&authority);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let plan = planned(&home, "main", &ask(), &connect, &mut rng(), &mut out, &mut err).unwrap();
    assert_eq!(plan.settings, acme_site::Settings { directory: DIRECTORY.to_string(), contact: None, terms: Some("https://ca.test/terms.pdf".to_string()), way: crate::acme_site::Way::Http, names: Vec::new() }, "no contact address unless the person typed one");
    let (out, err) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
    assert_eq!(out, format!("account of main at ca.test: key {}\n", plan.thumbprint));
    assert!(err.contains("you agreed to the terms of service of ca.test: https://ca.test/terms.pdf") && err.contains("a new account key for ca.test is in "), "{err}");
    assert!(!out.contains("PRIVATE KEY") && !err.contains("PRIVATE KEY"));
    let again = planned(&home, "main", &ask(), &connect, &mut rng(), &mut Vec::new(), &mut Vec::new()).unwrap();
    assert_eq!(again.thumbprint, plan.thumbprint, "the account key is kept");
    let renewed = planned(&home, "main", &Ask { new_account: true, email: Some("me@example.org"), ..ask() }, &connect, &mut SeqRng::counting(100, 4096), &mut Vec::new(), &mut Vec::new()).unwrap();
    assert_ne!(renewed.thumbprint, plan.thumbprint, "--new-account makes a new key");
    assert_eq!(renewed.settings.contact.as_deref(), Some("me@example.org"));
    let other = planned(&home, "pages", &ask(), &connect, &mut SeqRng::counting(50, 4096), &mut Vec::new(), &mut Vec::new()).unwrap();
    assert_ne!(other.thumbprint, renewed.thumbprint, "a proxy of its own has an account of its own");
}

#[test]
fn staging_is_said_and_the_directory_that_is_asked_is_the_staging_one() {
    let dir = TempDir::new("azproxy-acme-owner");
    let home = Home::new(dir.path().join("home"));
    let asked = RefCell::new(Vec::new());
    let connect = |directory: &str| -> Result<Box<dyn Transport>, String> {
        asked.borrow_mut().push(directory.to_string());
        Err("not reached in this test".to_string())
    };
    let mut err = Vec::new();
    let failure = planned(&home, "main", &Ask { staging: true, directory: None, ..ask() }, &connect, &mut rng(), &mut Vec::new(), &mut err).err().unwrap();
    assert_eq!(failure.code, "acme-transport");
    assert_eq!(asked.into_inner(), [acme::LETS_ENCRYPT_STAGING]);
    assert!(String::from_utf8(err).unwrap().starts_with("staging: this is the test service of Let's Encrypt"));
    let usage = planned(&home, "main", &Ask { staging: true, ..ask() }, &connect_to(&authority()), &mut rng(), &mut Vec::new(), &mut Vec::new()).err().unwrap();
    assert_eq!(usage.exit, exit::USAGE);
    let no_wait = planned(&home, "main", &Ask { wait_seconds: 0, ..ask() }, &connect_to(&authority()), &mut rng(), &mut Vec::new(), &mut Vec::new()).err().unwrap();
    assert_eq!(no_wait.exit, exit::USAGE);
}

#[test]
fn a_proxy_on_this_computer_gets_the_files_with_the_modes_of_a_secret() {
    let dir = TempDir::new("azproxy-acme-owner");
    let home = Home::new(dir.path().join("home"));
    let authority = authority();
    let proxy = Store::new(dir.path().join("proxy"));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = run_local(&home, &proxy, &Ask { renew: true, ..ask() }, &connect_to(&authority), &mut rng(), &no_sleep, &mut out, &mut err).unwrap();
    assert_eq!(status, 0);
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("in place for www.example.test: the account key and the settings") && out.contains("renews it by itself"), "{out}");
    assert!(out.lines().last().unwrap().starts_with("Next: azproxy status --root "), "{out}");
    let site = proxy.site(HOST).unwrap();
    let settings = acme_site::Settings::load(&site).unwrap();
    assert_eq!(settings.directory, DIRECTORY);
    let (key, account) = (acme_site::account_key_of_site(&site).unwrap(), acme_site::account_of_site(&site).unwrap());
    assert_eq!(std::fs::read_to_string(proxy.acme_thumbprint_file(&account)).unwrap(), format!("{}\n", acme::thumbprint(&key)));
    assert!(site.acme_now_file().is_file(), "--renew asks for a certificate now");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&proxy.acme_account_file(&account)), mode(&proxy.acme_thumbprint_file(&account)), mode(&site.acme_file())), (0o600, 0o600, 0o600));
        assert_eq!(mode(&proxy.acme_dir()), 0o700);
    }
    let again = Store::new(dir.path().join("second"));
    run_local(&home, &again, &ask(), &connect_to(&authority), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap();
    assert!(again.site(HOST).unwrap().acme_now_file().exists(), "a site without a certificate asks now");
}

#[test]
fn install_local_replaces_the_files_of_an_earlier_run() {
    let dir = TempDir::new("azproxy-acme-owner");
    let proxy = Store::new(dir.path().join("proxy"));
    let first = plan_of(&dir, false);
    assert!(install_local(&proxy, &first, NOW).unwrap(), "a site that was not kept by ACME asks");
    let second = Plan { settings: acme_site::Settings { contact: None, ..first.settings.clone() }, ..plan_of(&dir, false) };
    install_local(&proxy, &second, NOW).unwrap();
    assert_eq!(acme_site::Settings::load(&proxy.site(HOST).unwrap()).unwrap().contact, None);
}

fn dns() -> Option<acme_dns::Config> {
    Some(acme_dns::Config::cloudflare(b"tok-secret".to_vec(), 40).unwrap())
}

#[test]
fn a_proxy_on_this_computer_keeps_the_names_and_the_proof_when_they_are_not_said_again_and_acme_off_ends_it() {
    let dir = TempDir::new("azproxy-acme-owner");
    let home = Home::new(dir.path().join("home"));
    let authority = authority();
    let proxy = Store::new(dir.path().join("proxy"));
    let run = |ask: &Ask<'_>| {
        let mut err = Vec::new();
        run_local(&home, &proxy, ask, &connect_to(&authority), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).map(|_| String::from_utf8(err).unwrap())
    };
    let wild = vec!["*.example.test".to_string()];
    let refused = run(&Ask { names: wild.clone(), ..ask() }).unwrap_err();
    assert!(refused.exit == exit::USAGE && refused.message.contains("--dns-01"), "{}", refused.message);
    assert!(!proxy.root().exists() && authority.log().is_empty(), "refused before anything is asked or made");
    let err = run(&Ask { names: wild.clone(), dns: dns(), ..ask() }).unwrap();
    assert!(!err.contains("tok-secret"));
    let site = proxy.site(HOST).unwrap();
    let kept = |names: &[String]| {
        let settings = acme_site::Settings::load(&site).unwrap();
        assert_eq!((settings.way, settings.names.as_slice()), (Way::Dns, names));
        assert_eq!(acme_dns::Config::load(&site).unwrap().wait, 40);
    };
    kept(&wild);
    let err = run(&ask()).unwrap();
    assert!(err.contains("as before, the names *.example.test and the proof over DNS"), "{err}");
    kept(&wild);
    run(&Ask { names: vec![HOST.to_string(), "b.test".to_string()], ..ask() }).unwrap();
    kept(&["*.example.test".to_string(), "b.test".to_string()]);
    let mut out = Vec::new();
    assert_eq!(off_local(&proxy, HOST, crate::ca::NOW, &mut out).unwrap(), 0);
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("www.example.test is off ACME") && out.lines().last().unwrap().starts_with("Next: azproxy cert www.example.test --acme --root "), "{out}");
    assert!(!site.acme_file().exists() && !acme_dns::file(&site).exists());
    run(&ask()).unwrap();
    let afresh = acme_site::Settings::load(&site).unwrap();
    assert_eq!((afresh.way, afresh.names.len()), (Way::Http, 0));
    assert_eq!(off_local(&proxy, "none.test", crate::ca::NOW, &mut Vec::new()).unwrap_err().code, "unknown-site");
    let missing = run(&Ask { names: vec!["c.test".to_string()], ..ask() }).unwrap_err();
    assert!(missing.message.contains("no site c.test"), "over HTTP a name needs its site: {}", missing.message);
}

#[cfg(feature = "install")]
mod ssh_flow {
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::ProxyRecord,
        pki,
        scripted::{output, Scripted},
        unit::Instance,
    };
    use azlin_sdt::network::Network;

    const SHA: &str = "sha256 0123456789abcdef";

    fn parses(script: &str) {
        use std::{
            io::Write as _,
            process::{Command, Stdio},
        };
        let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
    }

    fn record(name: &str) -> ProxyRecord {
        ProxyRecord { name: name.to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    /// A home with the servers `web1` and `web2` in the network `main`, and a scripted ssh that answers in turn.
    /// What [`Step::Look`] prints for a server with these settings for the host.
    fn looked(settings: &str) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::Output> {
        output(0, &format!("AZ-SETTINGS-BEGIN\n{settings}AZ-SETTINGS-END\nAZ-SITE=www.example.test\n"), "")
    }

    /// The scripts of a run after the reading of what the servers have.
    fn after_the_look(ssh: &Scripted) -> Vec<String> {
        ssh.scripts().into_iter().filter(|script| !script.contains("AZ-SETTINGS-BEGIN")).collect()
    }

    fn setup(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>) -> (TempDir, Home, Scripted) {
        let dir = TempDir::new("azproxy-acme-owner");
        let home = Home::new(dir.path().join("home"));
        let mut network = Network::new("main").unwrap();
        for name in ["web1", "web2"] {
            home.save_record(&record(name)).unwrap();
            network.add(name).unwrap();
        }
        home.save_network(&network).unwrap();
        let owner = crate::records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap().1;
        let list = crate::fixtures::no_servers("main");
        crate::fixtures::keep_list(&home, &list, &owner);
        let ssh = Scripted::new(1).answering(answers);
        *ssh.list.lock().unwrap() = Some(crate::fixtures::signed_list(&list, &owner));
        pin(&home.known_hosts(), &ssh.key).unwrap();
        (dir, home, ssh)
    }

    /// The network `main` in the names of the files of its account.
    fn main_id() -> String {
        crate::fixtures::no_servers("main").id()
    }

    fn thumbprint_of_account(home: &Home) -> String {
        let (key, _) = acme::account_key(home, &main_id(), DIRECTORY, &mut rng(), false).unwrap();
        acme::thumbprint(&key)
    }

    fn facts(thumbprint: &str, https: &str, redirect: &str, port80: &str) -> String {
        format!("AZ-ACME-THUMBPRINT={thumbprint}\nAZ-ACME-HTTPS={https}\nAZ-ACME-REDIRECT={redirect}\nAZ-ACME-DIRECTORY=ca.test\nAZ-ACME-PORT80={port80}\n")
    }

    fn armed(thumbprint: &str) -> String {
        format!("{}AZ-SITE=www.example.test\nAZ-STATE=armed\n", facts(thumbprint, "on", "80", "ours"))
    }

    fn went(outcome: &str, note: &str) -> String {
        format!("AZ-ACME-CERT=serving, 89 days left, {SHA}\nAZ-ACME-NOTE={note}\nAZ-ACME-OUTCOME={outcome}\nAZ-SITE=www.example.test\nAZ-STATE=changed\n")
    }

    const OK_NOTE: &str = "89 days left, serving. This proxy renews it by itself, at a third of its lifetime, from 2027-03-01 00:00 UTC.";

    /// A server that has no certificate: its report says `none`.
    fn went_without(outcome: &str, note: &str) -> String {
        format!("AZ-ACME-CERT=none\nAZ-ACME-NOTE={note}\nAZ-ACME-OUTCOME={outcome}\nAZ-SITE=www.example.test\nAZ-STATE=changed\n")
    }

    /// What `Step::Take` prints: the text of a certificate file between the two lines.
    fn took(bundle: &[u8]) -> String {
        format!("AZ-BUNDLE-BEGIN\n{}AZ-BUNDLE-END\nAZ-SITE=www.example.test\n", String::from_utf8(bundle.to_vec()).unwrap())
    }

    fn bundle_for(hosts: &[&str]) -> Vec<u8> {
        let pki = pki::make(hosts, pki::LONG, 9);
        crate::certs::join_bundle(&pki.chain_pem, &pki.key_pem)
    }

    /// What the script that puts a certificate in place says when the server took it.
    fn put_in_place() -> String {
        "AZ-TAKEN=yes\nAZ-CERTIFICATE=serving, 89 days left\nAZ-SITE=www.example.test\nAZ-STATE=changed\n".to_string()
    }

    /// The server of `main` that orders the certificate of the host of these tests (see `orderer.rs`), and the other one.
    const ORDERS: &str = "web2";
    const TAKES: &str = "web1";

    #[test]
    fn every_step_is_valid_shell_and_the_key_is_in_a_here_document_and_in_no_argument() {
        let dir = TempDir::new("azproxy-acme-owner");
        let plan = plan_of(&dir, false);
        let body: Vec<&str> = plan.key_pem.lines().filter(|line| !line.starts_with("-----")).collect();
        for step in [Step::Check, Step::Arm, Step::Go] {
            let script = script(&plan, &Instance::default(), step, &mut SeqRng::new(&[0xab; 64])).unwrap();
            parses(&script);
            for line in script.lines().filter(|line| line.contains("$ROOT")) {
                for command in ["install", "mv", "rm", "chown", "cp", "tee", "mkdir"] {
                    assert!(!line.trim_start().starts_with(&format!("$SUDO {command}")), "{step:?}: the folder of the proxy is written as the user of the proxy, not as root: {line}");
                }
            }
            assert!(script.contains("az_put 0600 ") || step == Step::Check, "{step:?}: the files of the folder of the proxy are written through the functions");
            for placeholder in ["@ROOT@", "@BIN@", "@USER@", "@CONFIG@", "@SITE@", "@MARKER@", "@RENEW@", "@TRIES@", "@KEY@", "@SETTINGS@", "@PRIVILEGE@", "@FUNCTIONS@", "@ORDERER@", "@DNS@", "@HASDNS@"] {
                assert!(!script.contains(placeholder), "{step:?}: {placeholder} was not replaced\n{script}");
            }
            for line in script.lines().filter(|line| line.contains("$BIN") || line.contains("$SUDO")) {
                assert!(!body.iter().any(|part| line.contains(part)), "{step:?}: the key is in an argument: {line}");
            }
            assert_eq!(script.contains(body[0]), step != Step::Go, "{step:?}: only the steps that need the key carry it");
            assert!(script.contains("SITE=www.example.test\n"), "{step:?}");
        }
        let check = script(&plan, &Instance::default(), Step::Check, &mut SeqRng::new(&[0xab; 64])).unwrap();
        assert!(check.contains("<<'AZPROXY_END_ABABABABABABABAB'\n-----BEGIN PRIVATE KEY-----") && check.contains("$AS \"$BIN\" acme-check --root \"$ROOT\" --site \"$SITE\" --key-file \"$OWN/key\" --settings-file \"$OWN/settings\""), "{check}");
        assert!(!check.contains("acme-hold") && !check.contains("$ROOM/acme/"), "the check writes nothing");
        assert!(check.contains("AZ-ACME-PORT80=ours") && check.contains("sport = :80"));
    }

    #[test]
    fn the_hold_is_put_in_place_before_the_settings_and_taken_away_last() {
        let dir = TempDir::new("azproxy-acme-owner");
        let plan = plan_of(&dir, false);
        let arm = script(&plan, &Instance::default(), Step::Arm, &mut SeqRng::new(&[1; 64])).unwrap();
        let (hold, key, acme_txt) = (arm.find("acme-hold\"").unwrap(), arm.find("$ACCOUNT.key\"").unwrap(), arm.find("acme.txt\"").unwrap());
        assert!(hold < key && key < acme_txt, "the hold first, the settings (which make a server answer) last\n{arm}");
        assert!(arm.find("acme-check").unwrap() < hold, "the pair is checked before anything is put in place");
        assert!(arm.contains("az_put 0600 \"$ROOM/acme/$ACCOUNT.key\" < \"$TMP/key\"") && arm.contains("\naccount-main-ca.test\n") && arm.contains("az_dir \"$ROOM/sites\""), "{arm}");
        let go = script(&plan, &Instance::default(), Step::Go, &mut SeqRng::new(&[1; 64])).unwrap();
        assert!(go.contains("az_rm \"$ROOM/sites/$SITE/state/acme-hold\""), "{go}");
        assert!(go.contains(&format!("seq 1 {}", plan.wait_seconds / 2)));
        assert!(go.contains("if [ 0 = 1 ]") && !go.contains("if [ 1 = 1 ]"));
        let renew = script(&plan_of(&dir, true), &Instance::default(), Step::Go, &mut SeqRng::new(&[1; 64])).unwrap();
        assert!(renew.contains("if [ 1 = 1 ]") && renew.contains("acme-now\""), "{renew}");
    }

    #[test]
    fn a_marker_that_is_in_the_text_is_not_used_and_a_host_that_is_no_name_is_refused() {
        let dir = TempDir::new("azproxy-acme-owner");
        let mut plan = plan_of(&dir, false);
        plan.settings.contact = Some("AZPROXY_END_ABABABABABABABAB@example.org".to_string());
        let mut bytes = vec![0xab; 8];
        bytes.extend_from_slice(&[0xcd; 8]);
        let text = script(&plan, &Instance::default(), Step::Check, &mut SeqRng::new(&bytes)).unwrap();
        assert!(text.contains("<<'AZPROXY_END_CDCDCDCDCDCDCDCD'"), "{text}");
        plan.host = "../x".to_string();
        assert_eq!(script(&plan, &Instance::default(), Step::Check, &mut SeqRng::new(&[1; 64])).unwrap_err().exit, exit::USAGE);
    }

    /// `web1` still holds the list of before a server was taken out. RED when `cert HOST --acme` puts the key of the account on it before it has the newest one.
    #[test]
    fn a_server_with_an_old_list_gets_no_account_key() {
        let (dir, home, ssh) = setup(Vec::new());
        let owner = crate::records::generate_control_key(&mut rng()).unwrap().1;
        let before = crate::fixtures::no_servers("main");
        let now = crate::serverlist::ServerList { serial: before.serial + 1, ..before.clone() };
        crate::fixtures::keep_list(&home, &now, &owner);
        *ssh.list.lock().unwrap() = Some(crate::fixtures::signed_list(&before, &owner));
        let plan = Plan { network: Some("main".to_string()), ..plan_of(&dir, false) };
        for step in [Step::Check, Step::Arm] {
            // It says that it took the list, and holds the old one all the same.
            ssh.answers.lock().unwrap().push(output(0, "AZ-RC=0\nAZ-LINE=taken\nAZ-STATE=changed\n", ""));
            assert_eq!(run_on(&ssh, &home, "web1", &plan, step, &mut rng(), &mut Vec::new()).err().unwrap().code, "list-not-there");
        }
        let scripts = ssh.scripts();
        assert!(scripts.len() == 2 && scripts.iter().all(|script| script.contains(crate::serverlist::LIST_START) && !script.contains("PRIVATE KEY")), "{scripts:?}");
        *ssh.list.lock().unwrap() = Some(crate::fixtures::signed_list(&now, &owner));
        ssh.answers.lock().unwrap().push(output(0, &armed(&plan.thumbprint), ""));
        run_on(&ssh, &home, "web1", &plan, Step::Arm, &mut rng(), &mut Vec::new()).unwrap();
        assert!(ssh.scripts().last().unwrap().contains("PRIVATE KEY"));
    }

    /// Another computer of the owner made the account of `main`. RED when this one puts a second key on every server and says nothing of the first, or when
    /// `--new-account` does not put one key on all of them.
    #[test]
    fn a_second_account_of_a_network_is_made_only_when_the_owner_says_that_the_first_computer_is_gone() {
        let foreign = "k".repeat(43);
        let file = |home: &Home| acme::account_file(home, &main_id(), DIRECTORY).unwrap();
        let bed = |answers: Vec<_>| {
            let (dir, home, ssh) = setup(answers);
            *ssh.accounts.lock().unwrap() = vec![(acme::AccountName::of(&main_id(), DIRECTORY).unwrap().as_str().to_string(), foreign.clone())];
            (dir, home, ssh)
        };
        let order = |home: &Home, ssh: &Scripted, new_account: bool| {
            let mut err = Vec::new();
            let done = run_remote(ssh, home, Scope::Network("main"), &Ask { new_account, ..ask() }, &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err);
            (done, String::from_utf8(err).unwrap())
        };
        let (_dir, home, ssh) = bed(vec![looked(""), looked("")]);
        assert_eq!(order(&home, &ssh, false).0.unwrap_err().code, "account-elsewhere");
        assert!(!file(&home).exists() && after_the_look(&ssh).is_empty(), "no key is made, and nothing goes to a server");

        // The servers do not know the new key yet, so this stops at the check. It tells which key the same randomness makes.
        let (_dir, home, ssh) = bed(vec![looked(""), looked(""), output(0, &facts("x", "on", "80", "ours"), ""), output(0, &facts("x", "on", "80", "ours"), "")]);
        assert_eq!(order(&home, &ssh, true).0.unwrap_err().code, "acme-not-ready");
        let thumb = acme::thumbprint(&acme::read_key(&file(&home), "the key").unwrap());
        let bundle = bundle_for(&[HOST]);
        let checked = || output(0, &facts(&thumb, "on", "80", "ours"), "");
        let (_dir, home, ssh) = bed(vec![looked(""), looked(""), checked(), checked(), output(0, &armed(&thumb), ""), output(0, &armed(&thumb), ""), output(0, &went("issued", OK_NOTE), ""), output(0, &took(&bundle), ""), output(0, &put_in_place(), ""), output(0, &went("", OK_NOTE), "")]);
        let (done, err) = order(&home, &ssh, true);
        assert_eq!(done.unwrap(), 0, "{err}");
        assert!(err.contains("The old one is not ended") && err.contains("30 days at Let's Encrypt"), "{err}");
        let key = acme::key_pem(&acme::read_key(&file(&home), "the key").unwrap());
        let body = key.lines().nth(1).unwrap();
        assert!(matches!(after_the_look(&ssh).as_slice(), [_, _, one, two, ..] if one.contains(body) && two.contains(body)), "both servers get this key");
    }

    #[test]
    fn one_server_orders_the_certificate_and_this_computer_puts_it_on_the_other_and_the_person_reads_each() {
        assert_eq!(crate::orderer::orderer(&["web1", "web2"], HOST), Some(ORDERS), "the server that these tests say orders is the one the function names");
        let (dir, home, ssh) = setup(Vec::new());
        let thumb = thumbprint_of_account(&home);
        let bundle = bundle_for(&[HOST]);
        *ssh.answers.lock().unwrap() = vec![
            looked(""),
            looked(""),
            output(0, &facts(&thumb, "on", "80", "ours"), ""),
            output(0, &facts(&thumb, "on", "80", "ours"), ""),
            output(0, &armed(&thumb), ""),
            output(0, &armed(&thumb), ""),
            output(0, &went("issued", OK_NOTE), ""),
            output(0, &took(&bundle), ""),
            output(0, &put_in_place(), ""),
            output(0, &went("", OK_NOTE), ""),
        ];
        let authority = authority();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority), &mut rng(), &no_sleep, &mut out, &mut err).unwrap();
        assert_eq!(status, 0, "{}", String::from_utf8_lossy(&err));
        let (out, err) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
        assert!(out.contains("web1: can answer the authority on port 80\nweb2: can answer the authority on port 80\n"), "{out}");
        assert!(out.contains(&format!("{ORDERS}: {OK_NOTE}\n{TAKES}: {OK_NOTE}\n")), "the server that orders is read first: {out}");
        assert!(out.contains("main: 2 of 2 servers have their certificate\n") && out.lines().last() == Some("Next: azproxy status --network main"), "{out}");
        for step in ["[1/4] checking 2 servers", "[2/4] putting the account key and the settings on 2 servers", "[3/4] web2 orders the certificate of www.example.test for the 2 servers", "[4/4] putting the certificate of web2 on the other 1 server"] {
            assert!(err.contains(step), "{step}\n{err}");
        }
        let scripts = after_the_look(&ssh);
        assert_eq!(scripts.len(), 8, "two checks, two arms, the order, the reading of the certificate, the certificate in place, the release");
        for script in &scripts {
            parses(script);
        }
        let kind = |script: &str| {
            if script.contains("acme-check") && !script.contains("acme-hold\"") {
                "check"
            } else if script.contains("acme-hold\"") && !script.contains("seq 1 ") {
                "arm"
            } else if script.contains("AZ-BUNDLE-BEGIN") {
                "take"
            } else if script.contains("cert-check") {
                "put"
            } else if script.contains("seq 1 ") {
                "go"
            } else {
                "?"
            }
        };
        let kinds: Vec<&str> = scripts.iter().map(|script| kind(script)).collect();
        assert_eq!(kinds, ["check", "check", "arm", "arm", "go", "take", "put", "go"], "{kinds:?}");
        assert!(scripts[2].contains("printf '%s\\n' 'web2' > \"$TMP/orderer\"") && scripts[2].contains("az_put 0600 \"$ROOM/sites/$SITE/acme-orderer\""), "the server that does not order is told which one does\n{}", scripts[2]);
        assert!(scripts[3].contains("az_rm \"$ROOM/sites/$SITE/acme-orderer\"") && !scripts[3].contains("$TMP/orderer"), "the server that orders gets no orderer line, and a file of an earlier arrangement is taken away\n{}", scripts[3]);
        assert!(scripts[7].contains("if [ 0 = 1 ]"), "the server that takes is not asked to order, whatever --renew said");
        let key = acme::key_pem(&acme::read_key(&acme::account_file(&home, &main_id(), DIRECTORY).unwrap(), "key").unwrap());
        let tls_key = String::from_utf8(bundle).unwrap();
        for line in key.lines().chain(tls_key.lines()).filter(|line| !line.starts_with("-----") && !line.starts_with("MI") || line.len() > 40) {
            assert!(!out.contains(line) && !err.contains(line), "a key is shown");
        }
        drop(dir);
    }

    #[test]
    fn a_renewal_that_is_asked_for_goes_to_the_server_that_orders_and_not_to_the_one_that_takes() {
        let (_dir, home, ssh) = setup(Vec::new());
        let thumb = thumbprint_of_account(&home);
        let bundle = bundle_for(&[HOST]);
        *ssh.answers.lock().unwrap() = vec![
            looked(""),
            looked(""),
            output(0, &facts(&thumb, "on", "80", "ours"), ""),
            output(0, &facts(&thumb, "on", "80", "ours"), ""),
            output(0, &armed(&thumb), ""),
            output(0, &armed(&thumb), ""),
            output(0, &went("issued", OK_NOTE), ""),
            output(0, &took(&bundle), ""),
            output(0, &put_in_place(), ""),
            output(0, &went("", OK_NOTE), ""),
        ];
        let status = run_remote(&ssh, &home, Scope::Network("main"), &Ask { renew: true, ..ask() }, &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap();
        assert_eq!(status, 0);
        let scripts = after_the_look(&ssh);
        assert!(scripts[4].contains("if [ 1 = 1 ]") && scripts[4].contains("acme-now\""), "{}", scripts[4]);
        assert!(scripts[7].contains("if [ 0 = 1 ]") && !scripts[7].contains("if [ 1 = 1 ]"), "{}", scripts[7]);
    }

    #[test]
    fn a_certificate_that_does_not_serve_the_host_is_not_put_on_the_other_servers() {
        let (_dir, home, ssh) = setup(Vec::new());
        let thumb = thumbprint_of_account(&home);
        *ssh.answers.lock().unwrap() = vec![
            looked(""),
            looked(""),
            output(0, &facts(&thumb, "on", "80", "ours"), ""),
            output(0, &facts(&thumb, "on", "80", "ours"), ""),
            output(0, &armed(&thumb), ""),
            output(0, &armed(&thumb), ""),
            output(0, &went("issued", OK_NOTE), ""),
            output(0, &took(&bundle_for(&["other.test"])), ""),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut out, &mut err).unwrap();
        assert_ne!(status, 0);
        let (out, err) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
        assert!(err.contains("azproxy: web2: the certificate it holds does not serve www.example.test"), "{err}");
        assert!(out.contains("main: 1 of 2 servers have their certificate"), "{out}");
        assert_eq!(after_the_look(&ssh).len(), 6, "the other server was left as it was");
    }

    #[test]
    fn a_server_that_orders_and_has_no_certificate_leaves_the_others_to_ask_for_themselves_and_a_limit_is_not_a_failure() {
        for (outcome, note, status) in [("failed", "URGENT: no certificate. The authority did not give one 1 time since 2027-01-15 08:00 UTC; last: \"no\". Next try in 1 h.", exit::FAILED), ("limit", "no certificate yet: waiting for the CA's weekly limit. Next try in 24 h.", 0)] {
            let (_dir, home, ssh) = setup(Vec::new());
            let thumb = thumbprint_of_account(&home);
            *ssh.answers.lock().unwrap() = vec![
                looked(""),
                looked(""),
                output(0, &facts(&thumb, "on", "80", "ours"), ""),
                output(0, &facts(&thumb, "on", "80", "ours"), ""),
                output(0, &armed(&thumb), ""),
                output(0, &armed(&thumb), ""),
                output(0, &went_without(outcome, note), ""),
            ];
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut out, &mut err).unwrap();
            assert_eq!(code, status, "{outcome}");
            let (out, err) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
            assert!(out.contains(&format!("web2: {note}\n")), "{out}");
            assert!(out.contains("main: 0 of 2 servers have their certificate; the others try again by themselves"), "{out}");
            assert!(err.contains("[4/4] web2 does not have it yet, so there is none to put on the other 1 server"), "{err}");
            assert_eq!(after_the_look(&ssh).len(), 5, "{outcome}: no script was sent to the other server after the arm");
        }
    }

    #[test]
    fn the_answer_that_carries_a_certificate_is_read_between_its_two_lines_and_only_so() {
        let text = "AZ-SITE=a\nAZ-BUNDLE-BEGIN\n-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\nAZ-BUNDLE-END\nAZ-STATE=x\n";
        assert_eq!(bundle_of(text, 1000).unwrap(), b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n");
        assert_eq!(bundle_of("AZ-BUNDLE-BEGIN\nAAAA\n", 1000), None, "no end line");
        assert_eq!(bundle_of("AZ-BUNDLE-BEGIN\nAZ-BUNDLE-END\n", 1000), None, "the lines have no text between them");
        assert_eq!(bundle_of("hello\n", 1000), None);
        assert_eq!(bundle_of(text, 20), None, "more than the cap");
    }

    #[test]
    fn a_plan_for_a_server_that_takes_names_the_one_that_orders_and_does_not_ask() {
        let dir = TempDir::new("azproxy-acme-owner");
        let plan = plan_of(&dir, true);
        let taking = plan.taking_from("web2").unwrap();
        assert_eq!((taking.orderer.as_deref(), taking.renew, taking.host.as_str(), taking.thumbprint.as_str()), (Some("web2"), false, plan.host.as_str(), plan.thumbprint.as_str()));
        assert!(plan.renew && plan.orderer.is_none(), "the plan it was made from is as it was");
        for bad in ["", "a'b", "a b", "a;b", "$(x)", &"a".repeat(65)] {
            assert_eq!(plan.taking_from(bad).err().unwrap().exit, exit::USAGE, "{bad:?}");
        }
        let take = script(&taking, &Instance::default(), Step::Take, &mut SeqRng::new(&[1; 64])).unwrap();
        parses(&take);
        assert!(take.contains("AZ-BUNDLE-BEGIN") && take.contains("$AS cat \"$ROOM/sites/$SITE/tls/bundle.pem\"") && !take.contains("BEGIN PRIVATE KEY"), "the script reads the file as the user of the proxy and carries no key: {take}");
        assert!(!take.contains("@ORDERER@") && !take.contains("$ACCOUNT"), "{take}");
    }

    #[test]
    fn a_server_that_cannot_answer_the_authority_stops_the_command_before_anything_is_written() {
        let (_dir, home, ssh) = setup(Vec::new());
        let thumb = thumbprint_of_account(&home);
        *ssh.answers.lock().unwrap() = vec![looked(""), looked(""), output(0, &facts(&thumb, "on", "80", "ours"), ""), output(0, &facts(&thumb, "on", "80", "taken:nginx (pid 7)"), "")];
        let authority = authority();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority), &mut rng(), &no_sleep, &mut out, &mut err).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "acme-not-ready"));
        assert!(failure.message.contains("1 of 2 servers cannot take the request") && failure.message.contains("nothing was changed on any of them"), "{}", failure.message);
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("azproxy: web2: port 80 is taken by nginx (pid 7)"), "{err}");
        assert_eq!(after_the_look(&ssh).len(), 2, "two checks and nothing else");
        assert!(ssh.scripts().iter().all(|script| !script.contains("acme-hold\"")));
        assert!(authority.problems().is_empty());
    }

    #[test]
    fn every_trouble_is_one_sentence_for_its_server_and_a_server_that_does_not_answer_is_one_of_them() {
        let (_dir, home, ssh) = setup(Vec::new());
        let thumb = thumbprint_of_account(&home);
        *ssh.answers.lock().unwrap() = vec![looked(""), looked(""), output(0, &facts(&thumb, "off", "none", "free"), ""), output(0, &facts("WRONG", "on", "80", "ours"), "")];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut out, &mut err).unwrap_err();
        assert!(failure.message.contains("2 of 2 servers cannot take the request"), "{}", failure.message);
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("azproxy: web1: HTTPS is off on this server") && err.contains("azproxy install --server web1 --public"), "{err}");
        assert!(err.contains("azproxy: web2: the server made another thumbprint of the account key"), "{err}");
        let (_dir, home, ssh) = setup(vec![output(40, "", "AZ-ERROR=not-installed\n")]);
        let thumb = thumbprint_of_account(&home);
        let _ = thumb;
        ssh.answers.lock().unwrap().push(looked(""));
        let mut err = Vec::new();
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).unwrap_err();
        assert!(failure.message.contains("1 of 2 servers cannot take the request"), "{}", failure.message);
        assert!(String::from_utf8(err).unwrap().contains("azproxy: web1: "), "the server that is not installed is named");
    }

    #[test]
    fn terms_that_are_not_accepted_and_a_proxy_that_is_not_there_stop_before_any_script() {
        let (_dir, home, ssh) = setup(Vec::new());
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &Ask { accept_terms: false, ..ask() }, &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(failure.code, "terms-not-accepted");
        let failure = run_remote(&ssh, &home, Scope::Proxy("nope"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "unknown-proxy"));
        let failure = run_remote(&ssh, &home, Scope::Network("none"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(failure.exit, exit::REFUSED);
        assert!(ssh.scripts().is_empty());
    }

    #[test]
    fn one_proxy_is_a_scope_of_its_own_with_an_account_of_its_own() {
        let (_dir, home, ssh) = setup(Vec::new());
        let (key, _) = acme::account_key(&home, "web1", DIRECTORY, &mut SeqRng::counting(9, 4096), false).unwrap();
        let thumb = acme::thumbprint(&key);
        *ssh.answers.lock().unwrap() = vec![looked(""), output(0, &facts(&thumb, "on", "80", "ours"), ""), output(0, &armed(&thumb), ""), output(0, &went("issued", OK_NOTE), "")];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = run_remote(&ssh, &home, Scope::Proxy("web1"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut out, &mut err).unwrap();
        assert_eq!(status, 0);
        assert!(String::from_utf8(out).unwrap().ends_with("Next: azproxy status --proxy web1\n"));
        assert_eq!(after_the_look(&ssh).len(), 3);
        assert!(acme::account_file(&home, "web1", DIRECTORY).unwrap().is_file());
        assert!(!acme::account_file(&home, &main_id(), DIRECTORY).unwrap().exists(), "the account of the network was not made for one proxy");
    }

    #[test]
    fn the_token_of_the_zone_goes_to_every_server_in_a_here_document_and_a_second_run_does_not_need_it() {
        let (_dir, home, ssh) = setup(Vec::new());
        let thumb = thumbprint_of_account(&home);
        let bundle = bundle_for(&["*.example.test"]);
        let answers = |has: &str| {
            vec![
                looked(has),
                looked(has),
                output(0, &facts(&thumb, "on", "none", "free"), ""),
                output(0, &facts(&thumb, "on", "8080", "taken:nginx (pid 1)"), ""),
                output(0, &armed(&thumb), ""),
                output(0, &armed(&thumb), ""),
                output(0, &went("issued", OK_NOTE), ""),
                output(0, &took(&bundle), ""),
                output(0, &put_in_place(), ""),
                output(0, &went("", OK_NOTE), ""),
            ]
        };
        *ssh.answers.lock().unwrap() = answers("");
        let wild = Ask { names: vec!["*.example.test".to_string()], dns: dns(), ..ask() };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = run_remote(&ssh, &home, Scope::Network("main"), &wild, &connect_to(&authority()), &mut rng(), &no_sleep, &mut out, &mut err).unwrap();
        let said = String::from_utf8([out, err].concat()).unwrap();
        assert_eq!(status, 0, "nothing is asked of port 80: {said}");
        assert!(!said.contains("tok-secret"), "{said}");
        ssh.scripts().iter().for_each(|script| parses(script));
        let scripts = after_the_look(&ssh);
        for (index, script) in scripts.iter().enumerate() {
            assert_eq!(script.contains("tok-secret"), index == 2 || index == 3, "only the two scripts that put it in place carry the token: {index}");
        }
        for script in &scripts[2..4] {
            assert!(script.contains("challenge dns-01\nnames *.example.test\n") && script.contains("token tok-secret\nAZPROXY_END_"), "{script}");
            assert!(script.contains("az_put 0600 \"$ROOM/sites/$SITE/acme-dns.txt\" < \"$TMP/dns\""), "{script}");
            assert!(!script.lines().any(|line| line.contains("tok-secret") && line != "token tok-secret"), "{script}");
        }
        assert!(!scripts[0].contains("acme-dns.txt"), "the check does not look for what the command brings");
        // Again without the flags: the names and the proof stay, and each server is asked whether it has its token.
        let before = scripts.len();
        *ssh.answers.lock().unwrap() = answers("azproxy-acme 1\ndirectory https://ca.test/directory\ncontact -\nterms -\nchallenge dns-01\nnames *.example.test\n");
        let mut err = Vec::new();
        assert_eq!(run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).unwrap(), 0);
        assert!(String::from_utf8(err).unwrap().contains("as before, the names *.example.test and the proof over DNS"));
        let again = &after_the_look(&ssh)[before..];
        assert!(again[0].contains("AZ-ERROR=no-dns-token") && again[2].contains("names *.example.test\n") && !again[2].contains("az_put 0600 \"$ROOM/sites/$SITE/acme-dns.txt\"") && !again[2].contains("az_rm \"$ROOM/sites/$SITE/acme-dns.txt\""), "{}", again[2]);
        again.iter().for_each(|script| parses(script));
    }

    const DNS_WILD: &str = "azproxy-acme 1\ndirectory https://ca.test/directory\ncontact -\nterms -\nchallenge dns-01\nnames *.example.test\n";

    #[test]
    fn a_computer_that_never_set_the_host_up_keeps_the_names_and_the_proof_that_any_server_has_and_says_so() {
        let (_dir, home, ssh) = setup(vec![looked(DNS_WILD), looked(DNS_WILD), output(47, "", "AZ-ERROR=no-dns-token\n"), output(0, &facts("x", "on", "80", "ours"), "")]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let again = Ask { names: vec!["b.test".to_string()], ..ask() };
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &again, &connect_to(&authority()), &mut rng(), &no_sleep, &mut out, &mut err).unwrap_err();
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("as before, the names *.example.test and the proof over DNS with the token that the servers have (says web1, web2)"), "{err}");
        assert!(err.contains("That www.example.test is proven over DNS is the word of web1, web2:"), "a token is not asked for without saying whose word it is: {err}");
        assert!(failure.message.contains("nothing was changed"), "{}", failure.message);
        assert!(err.contains("azproxy: web1: certificate authority: the server has no token to write the DNS record"), "a server that joined later and has no token is named: {err}");
        let check = &after_the_look(&ssh)[0];
        assert!(check.contains("challenge dns-01\nnames *.example.test,b.test\n"), "--name adds to what is there: {check}");
        ssh.scripts().iter().for_each(|script| parses(script));
    }

    #[test]
    fn a_name_that_one_server_alone_says_is_not_taken_over_to_the_others() {
        // web2 was broken into and names a site that only web1 has: the certificate for it, with its key, would go to web2 too.
        const OTHERS: &str = "azproxy-acme 1\ndirectory https://ca.test/directory\ncontact -\nterms -\nchallenge http-01\nnames shop.other.test\n";
        let (_dir, home, ssh) = setup(vec![looked(""), looked(OTHERS)]);
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "acme-names-differ"));
        assert!(failure.message.contains("shop.other.test is in its certificate only on web2") && failure.message.contains("azproxy cert www.example.test --acme --network main --acme-directory https://ca.test/directory --accept-terms --name \"shop.other.test\". When they are not") && failure.message.contains("azproxy acme off www.example.test --proxy NAME"), "{}", failure.message);
        assert!(after_the_look(&ssh).is_empty() && !acme::acme_dir(&home).exists(), "nothing was asked of a server and no key was made");

        let had = |server: &str, names: &str| Before { server: server.to_string(), settings: acme_site::Settings::parse(&OTHERS.replace("shop.other.test", names)).unwrap(), dns_wait: None };
        let said = |ask: &Ask<'_>, before: &[Before], count: usize| unconfirmed(ask, before, count, "--network main").map(|failure| failure.message);
        let one = had("web1", "shop.other.test");
        assert_eq!(said(&ask(), &[], 2), None);
        assert_eq!(said(&ask(), std::slice::from_ref(&one), 1), None, "the only server there is");
        assert_eq!(said(&ask(), &[one.clone(), had("web2", "shop.other.test")], 3), None, "two say the same, the third has no settings");
        assert_eq!(said(&Ask { names: vec!["shop.other.test".to_string()], ..ask() }, std::slice::from_ref(&one), 2), None, "the person typed it");
        assert_eq!(said(&ask(), &[had("web1", HOST)], 2), None, "the host itself is no further name");
        assert_eq!(said(&Ask { dns: dns(), ..ask() }, std::slice::from_ref(&one), 2), None, "every server gets the token of the command");
        let odd = said(&ask(), &[one.clone(), had("web2", "shop.other.test"), had("web3", "b.test,c.test")], 3).unwrap();
        assert!(odd.contains("shop.other.test is in its certificate only on web1, web2; b.test is in its certificate only on web3; c.test") && odd.contains("--name \"shop.other.test\" --name \"b.test\" --name \"c.test\""), "{odd}");
        let typed = said(&Ask { names: vec!["a.test".to_string()], staging: true, directory: None, ..ask() }, std::slice::from_ref(&one), 2).unwrap();
        assert!(typed.contains("--network main --staging --accept-terms --name \"a.test\" --name \"shop.other.test\""), "{typed}");
        let all = said(&Ask { email: Some("ann@example.test"), new_account: true, renew: true, ..ask() }, std::slice::from_ref(&one), 2).unwrap();
        assert!(all.contains(" --email \"ann@example.test\" --new-account --renew --accept-terms --name"), "what was typed is in the command: {all}");
        // The word of one server about the proof is said as its word, before a token goes to it.
        let (_dir, home, ssh) = setup(vec![looked(""), looked("azproxy-acme 1\ndirectory https://ca.test/directory\ncontact -\nterms -\nchallenge dns-01\n"), output(47, "", "AZ-ERROR=no-dns-token\n"), output(0, &facts("x", "on", "80", "ours"), "")]);
        let mut err = Vec::new();
        run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).unwrap_err();
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("is the word of web2: when you never set that up, give no token and look at that server first") && !err.contains("give it again"), "{err}");

        // The proof over DNS is no reason to believe one server: it says so itself, and perhaps it has no token.
        let wild = Before { settings: acme_site::Settings::parse(DNS_WILD).unwrap(), ..one };
        assert!(said(&ask(), &[wild], 2).unwrap().contains("*.example.test is in its certificate only on web1"));
    }

    #[test]
    fn the_command_waits_as_long_as_the_servers_wait_for_their_record_when_the_proof_is_kept() {
        let kept = |dns_wait: Option<u64>| Before { server: "web1".to_string(), settings: acme_site::Settings::parse(DNS_WILD).unwrap(), dns_wait };
        let wait = |ask: &Ask<'_>, before: &[Before]| {
            let (_dir, home, _ssh) = setup(Vec::new());
            let agreed = Agreed { directory: DIRECTORY.to_string(), terms: None };
            prepare(&home, &acme::Holder::proxy("main"), ask, before, agreed, &mut rng(), &mut Vec::new(), &mut Vec::new()).unwrap().wait_seconds
        };
        assert_eq!(wait(&ask(), &[]), 30, "over HTTP nothing is waited for");
        assert_eq!(wait(&ask(), &[kept(Some(300)), kept(Some(20)), kept(None)]), 330, "the longest of the servers");
        assert_eq!(wait(&ask(), &[kept(None)]), 30 + acme::DNS_WAIT_DEFAULT);
        assert_eq!(wait(&ask(), &[kept(Some(99_999))]), 30 + acme::DNS_WAIT_MAX, "a number of a server is capped");
        assert_eq!(wait(&Ask { dns: dns(), ..ask() }, &[kept(Some(300))]), 70, "what the command says itself");
        // And it reaches the script that waits: two seconds for each look.
        let (_dir, home, ssh) = setup(vec![output(0, &format!("AZ-SETTINGS-BEGIN\n{DNS_WILD}AZ-SETTINGS-END\nAZ-DNS-WAIT=300\n"), "")]);
        let (key, _) = acme::account_key(&home, "web1", DIRECTORY, &mut rng(), false).unwrap();
        let thumb = acme::thumbprint(&key);
        ssh.answers.lock().unwrap().extend([output(0, &facts(&thumb, "on", "80", "ours"), ""), output(0, &armed(&thumb), ""), output(0, &went("issued", OK_NOTE), "")]);
        assert_eq!(run_remote(&ssh, &home, Scope::Proxy("web1"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap(), 0);
        assert!(after_the_look(&ssh)[2].contains("seq 1 165)"), "{}", after_the_look(&ssh)[2]);
    }

    #[test]
    fn settings_that_cannot_be_read_and_a_server_that_does_not_answer_stop_the_command_before_it_replaces_anything() {
        let (_dir, home, ssh) = setup(vec![looked("azproxy-acme 1\nanother line\n"), output(40, "", "AZ-ERROR=not-installed\n")]);
        let mut err = Vec::new();
        let failure = run_remote(&ssh, &home, Scope::Network("main"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).unwrap_err();
        assert!(failure.message.contains("2 of 2 servers cannot take the request; nothing was changed"), "{}", failure.message);
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("web1: the settings it has for www.example.test cannot be read, so they are not replaced") && err.contains("web2: "), "{err}");
        assert_eq!(ssh.scripts().len(), 2);
        assert!(!acme::acme_dir(&home).exists(), "no account key was made");
    }

    #[test]
    fn a_server_that_does_not_have_what_was_asked_for_is_never_reported_as_done() {
        // What it serves is another certificate: a file that was made by hand, one without the new name.
        let serving = |outcome: &str, note: &str, order: &str| format!("AZ-ACME-CERT=serving, 26 days left, {SHA}\nAZ-ACME-NOTE={note}\nAZ-ACME-DONE={order}\nAZ-ACME-OUTCOME={outcome}\nAZ-SITE=www.example.test\n");
        for (outcome, note, order, status, last) in [
            ("issued", OK_NOTE, "no", 0, "azproxy: "),
            ("", OK_NOTE, "again", exit::FAILED, "azproxy: web1: the certificate that was asked for did not come in the time that was waited"),
            // The state is about the certificate before: another one was asked for, and the server has not come to it.
            ("issued", OK_NOTE, "again", exit::FAILED, "azproxy: web1: the certificate that was asked for did not come in the time that was waited"),
            ("failed", "WARNING: Renewal failed 1 time", "again", exit::FAILED, "azproxy: web1: WARNING: Renewal failed 1 time"),
            ("limit", "waiting for the CA's weekly limit", "again", exit::TRY_LATER, "azproxy: web1: waiting for the CA's weekly limit"),
        ] {
            let (_dir, home, ssh) = setup(Vec::new());
            let (key, _) = acme::account_key(&home, "web1", DIRECTORY, &mut rng(), false).unwrap();
            let thumb = acme::thumbprint(&key);
            *ssh.answers.lock().unwrap() = vec![looked(""), output(0, &facts(&thumb, "on", "80", "ours"), ""), output(0, &armed(&thumb), ""), output(0, &serving(outcome, note, order), "")];
            let mut err = Vec::new();
            let code = run_remote(&ssh, &home, Scope::Proxy("web1"), &ask(), &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).unwrap();
            assert_eq!(code, status, "{outcome} {order}");
            let err = String::from_utf8(err).unwrap();
            assert_eq!(err.lines().last().unwrap().starts_with(last), status != 0, "the reason is the last line, which is what a window shows: {err}");
        }
    }

    #[test]
    fn a_certificate_that_is_not_the_one_that_was_asked_for_does_not_go_to_the_other_servers() {
        let hand_made = crate::selfsigned::make(HOST, crate::ca::NOW, &mut rng()).unwrap();
        for held in [bundle_for(&[HOST]), hand_made] {
            let (_dir, home, ssh) = setup(Vec::new());
            let thumb = thumbprint_of_account(&home);
            let names = Ask { names: vec!["b.test".to_string()], ..ask() };
            *ssh.answers.lock().unwrap() = vec![
                looked(""),
                looked(""),
                output(0, &facts(&thumb, "on", "80", "ours"), ""),
                output(0, &facts(&thumb, "on", "80", "ours"), ""),
                output(0, &armed(&thumb), ""),
                output(0, &armed(&thumb), ""),
                output(0, &went("issued", OK_NOTE), ""),
                output(0, &took(&held), ""),
            ];
            let mut err = Vec::new();
            assert_ne!(run_remote(&ssh, &home, Scope::Network("main"), &names, &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut err).unwrap(), 0);
            let err = String::from_utf8(err).unwrap();
            assert!(err.contains("web2: the certificate it holds is not one of the authority for www.example.test, b.test: the other servers keep what they have"), "{err}");
            assert_eq!(after_the_look(&ssh).len(), 6);
        }
    }

    #[test]
    fn a_server_with_an_older_program_that_refuses_the_new_settings_is_told_apart() {
        let (_dir, home, ssh) = setup(vec![looked(""), output(43, "", "AZ-ERROR=azproxy: the ACME settings of the site (acme.txt): the challenge is http-01\n")]);
        let failure = run_remote(&ssh, &home, Scope::Proxy("web1"), &Ask { dns: dns(), ..ask() }, &connect_to(&authority()), &mut rng(), &no_sleep, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert!(failure.message.ends_with("The program on this server is older than this command: update it first (azproxy update)"), "the one line that a window shows says what to do: {}", failure.message);
    }

    #[test]
    fn a_proof_over_http_takes_a_token_of_an_earlier_time_away() {
        let dir = TempDir::new("azproxy-acme-owner");
        let arm = script(&plan_of(&dir, false), &Instance::default(), Step::Arm, &mut SeqRng::new(&[1; 64])).unwrap();
        assert!(arm.contains("az_rm \"$ROOM/sites/$SITE/acme-dns.txt\""), "{arm}");
    }

    #[test]
    fn acme_off_goes_to_every_server_and_one_that_does_not_answer_is_named() {
        let (_dir, home, ssh) = setup(vec![
            output(0, "AZ-ACME-WAS=yes\nAZ-ACME-CERT=serving, 61 days left (until X)\nAZ-SITE=www.example.test\nAZ-STATE=changed\n", ""),
            output(40, "", "AZ-ERROR=not-installed\n"),
        ]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_ne!(run_off(&ssh, &home, Scope::Network("main"), HOST, &mut out, &mut err).unwrap(), 0);
        let (said, trouble) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
        assert!(said.starts_with("web1: www.example.test is off ACME; certificate serving, 61 days left (until X)\n"), "{said}");
        assert!(trouble.starts_with("azproxy: web2: www.example.test is still on ACME: ") && said.contains("Next: azproxy acme off www.example.test --network main"), "{said}{trouble}");
        let script = &ssh.scripts()[0];
        parses(script);
        assert!(!script.contains("@ROOT@") && !script.contains("@CONFIG@") && !script.contains("@SITE@") && script.contains("/acme.txt\" ") && !script.contains("bundle.pem"), "{script}");
        *ssh.answers.lock().unwrap() = vec![output(0, "AZ-ACME-WAS=no\nAZ-ACME-CERT=self-signed\n", ""), output(0, "AZ-ACME-WAS=yes\nAZ-ACME-CERT=\n", "")];
        let mut out = Vec::new();
        assert_eq!(run_off(&ssh, &home, Scope::Network("main"), HOST, &mut out, &mut Vec::new()).unwrap(), 0);
        assert!(String::from_utf8(out).unwrap().starts_with("web1: www.example.test was not kept by ACME; certificate self-signed\nweb2: www.example.test is off ACME\n"));
    }

    #[test]
    fn the_certificate_that_was_made_for_the_test_has_the_serial_and_the_key_identifier_of_the_renewal_name() {
        let pki = pki::make(&[HOST], pki::LONG, 9);
        let facts = crate::der::facts(&pki.leaf_der).unwrap();
        assert_eq!(acme::certificate_id(facts.authority_key.as_deref().unwrap(), &facts.serial), acme::certificate_id(&pki::authority_key_of(9), &[2]));
    }
}
