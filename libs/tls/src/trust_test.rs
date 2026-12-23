use std::time::Duration;

use rustls::{
    client::{danger::ServerCertVerifier, WebPkiServerVerifier},
    pki_types::{ServerName, UnixTime},
    RootCertStore,
};

use super::*;
use crate::{strict_provider, unix_now, ClientTls};

const ROOT_A: &str = include_str!("../testdata/root-a.pem");
const ROOT_B: &str = include_str!("../testdata/root-b.pem");
const MIDDLE_BY_A: &str = include_str!("../testdata/middle-by-a.pem");
const MIDDLE_BY_B: &str = include_str!("../testdata/middle-by-b.pem");
const OTHER_BY_A: &str = include_str!("../testdata/other-by-a.pem");
const SERVER_BY_MIDDLE: &str = include_str!("../testdata/server-by-middle.pem");
const SERVER_BY_OTHER: &str = include_str!("../testdata/server-by-other.pem");
const ROOT_C: &str = include_str!("../testdata/root-c.pem");
const ROOT_D: &str = include_str!("../testdata/root-d.pem");
const SHORT_BY_C: &str = include_str!("../testdata/short-by-c.pem");
const SHORT_BY_D_COMPRESSED: &str = include_str!("../testdata/short-by-d-compressed.pem");
const SERVER_BY_SHORT: &str = include_str!("../testdata/server-by-short.pem");
const ROOT_VERSION_1: &str = include_str!("../testdata/root-version-1.pem");

fn one(pem: &str) -> CertificateDer<'static> {
    certificates(pem).expect("a certificate").remove(0)
}

fn blocked(pems: &[&str]) -> Blocked {
    let pems: Vec<String> = pems.iter().map(ToString::to_string).collect();
    Blocked::keys_of(&pems).expect("the list reads")
}

/// Whether a client that has both roots and this list believes `server` with the certificates it sends along.
fn believes(blocked: &Blocked, server: &str, sent: &[&str]) -> bool {
    let mut roots = RootCertStore::empty();
    for root in [ROOT_A, ROOT_B, ROOT_C, ROOT_D] {
        roots.add(one(root)).expect("a root");
    }
    let provider = Arc::new(blocked.guard(strict_provider()));
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .expect("a verifier");
    let sent: Vec<_> = sent.iter().map(|pem| one(pem)).collect();
    let name = ServerName::try_from("store.example").expect("a name");
    let now = UnixTime::since_unix_epoch(Duration::from_secs(unix_now()));
    verifier
        .verify_server_cert(&one(server), &sent, &name, &[], now)
        .is_ok()
}

#[test]
fn without_a_list_every_chain_is_believed() {
    let none = Blocked::none();
    assert!(none.is_empty());
    for (server, sent) in [
        (SERVER_BY_MIDDLE, &[MIDDLE_BY_A][..]),
        (SERVER_BY_MIDDLE, &[MIDDLE_BY_B]),
        (SERVER_BY_OTHER, &[OTHER_BY_A]),
    ] {
        assert!(believes(&none, server, sent));
    }
}

#[test]
fn a_blocked_root_counts_no_more_and_the_other_one_does() {
    let list = blocked(&[ROOT_A]);
    assert!(!believes(&list, SERVER_BY_MIDDLE, &[MIDDLE_BY_A]));
    assert!(!believes(&list, SERVER_BY_OTHER, &[OTHER_BY_A]));
    assert!(believes(&list, SERVER_BY_MIDDLE, &[MIDDLE_BY_B]));
}

/// The case a list of roots cannot express: the key of an intermediate is known to strangers, its root is fine.
/// The copy that another root signed has the same key, and either certificate names it.
#[test]
fn a_blocked_intermediate_counts_no_more_whoever_signed_it() {
    for named in [MIDDLE_BY_A, MIDDLE_BY_B] {
        let list = blocked(&[named]);
        assert!(!believes(&list, SERVER_BY_MIDDLE, &[MIDDLE_BY_A]));
        assert!(!believes(&list, SERVER_BY_MIDDLE, &[MIDDLE_BY_B]));
        assert!(!believes(
            &list,
            SERVER_BY_MIDDLE,
            &[MIDDLE_BY_A, MIDDLE_BY_B]
        ));
        assert!(
            believes(&list, SERVER_BY_OTHER, &[OTHER_BY_A]),
            "its root still counts"
        );
    }
}

/// A second certificate of the same key can hold the point of its curve in the short form.
#[test]
fn a_blocked_key_counts_no_more_in_its_short_form() {
    assert!(believes(&Blocked::none(), SERVER_BY_SHORT, &[SHORT_BY_D_COMPRESSED]));
    let list = blocked(&[SHORT_BY_C]);
    assert!(!believes(&list, SERVER_BY_SHORT, &[SHORT_BY_C]));
    assert!(!believes(&list, SERVER_BY_SHORT, &[SHORT_BY_D_COMPRESSED]));
}

/// The oldest roots are certificates of version 1. azul's own connections take them out; here the whole list was an error,
/// and every connection was refused.
#[test]
fn a_root_of_version_1_can_be_blocked() {
    let list = blocked(&[ROOT_VERSION_1, ROOT_A]);
    assert!(!believes(&list, SERVER_BY_OTHER, &[OTHER_BY_A]));
    assert!(believes(&list, SERVER_BY_MIDDLE, &[MIDDLE_BY_B]));
}

/// The policy hands the guarded provider to every agent, also to the one for hosts with an allowance.
#[test]
fn a_policy_with_a_list_guards_both_of_its_providers() {
    let now = unix_now();
    let tls = ClientTls::strict()
        .allowing("old.example", "a test", "the test", now)
        .expect("an allowance")
        .blocking(blocked(&[ROOT_A]));
    let is_guarded = |provider: &CryptoProvider| {
        format!("{:?}", provider.signature_verification_algorithms.all).contains("without Blocked(")
    };
    assert!(is_guarded(&tls.provider_at("store.example", now).0));
    assert!(is_guarded(&tls.provider_at("old.example", now).0));
    assert!(is_guarded(
        &tls.relaxed_provider_at(now)
            .expect("an allowance is active")
    ));
    assert!(is_guarded(&tls.strict_provider()));
    assert!(!is_guarded(&ClientTls::strict().strict_provider()));
}

/// A list that exists and cannot be read: nothing is believed, not "nothing is blocked".
#[test]
fn a_client_that_blocks_everything_believes_nobody() {
    let all = Blocked::everything();
    assert!(!all.is_empty());
    assert!(!believes(&all, SERVER_BY_MIDDLE, &[MIDDLE_BY_A]));
    assert!(!believes(&all, SERVER_BY_OTHER, &[OTHER_BY_A]));
    assert_ne!(all, Blocked::none());
}

#[test]
fn the_same_list_is_guarded_with_the_same_table() {
    let (one, two) = (blocked(&[ROOT_A, ROOT_B]), blocked(&[ROOT_B, ROOT_A]));
    let table = |list: &Blocked| {
        list.guard(strict_provider())
            .signature_verification_algorithms
            .all
            .as_ptr()
    };
    assert_eq!(
        table(&one),
        table(&two),
        "nothing is made anew for a client that is built again"
    );
    assert_ne!(table(&one), table(&blocked(&[ROOT_A])));
}

#[test]
fn a_list_that_cannot_be_read_is_an_error_that_names_the_entry() {
    let list = |second: &str| Blocked::keys_of(&[ROOT_A.to_string(), second.to_string()]);
    for broken in [
        "",
        "eMudhra",
        "-----BEGIN CERTIFICATE-----\nMAA=\n-----END CERTIFICATE-----\n",
    ] {
        let why = list(broken).expect_err("no certificate");
        assert!(why.contains("blocked certificate 2"), "{why}");
    }
    let bundle = [ROOT_B, MIDDLE_BY_A].concat();
    assert_eq!(
        list(&bundle).expect("two in one text"),
        blocked(&[ROOT_A, ROOT_B, MIDDLE_BY_B])
    );
}

#[test]
fn a_key_is_read_out_of_its_certificate_whatever_its_length() {
    let info = |key: &[u8]| {
        let element = |tag: u8, body: &[u8]| {
            let mut out = vec![tag];
            match body.len() {
                len @ 0..=0x7F => out.push(len as u8),
                len => out.extend_from_slice(&[0x82, (len >> 8) as u8, len as u8]),
            }
            out.extend_from_slice(body);
            out
        };
        let bits = [&[0u8][..], key].concat();
        [element(0x30, &[5, 0]), element(3, &bits)].concat()
    };
    for len in [1, 65, 126, 127, 128, 526, 1952] {
        let key = vec![7u8; len];
        assert_eq!(key_in(&info(&key)), Some(&key[..]), "{len}");
        for cut in 0..info(&key).len() {
            assert_eq!(key_in(&info(&key)[..cut]), None, "{len} cut at {cut}");
        }
    }
}

/// A shared config that a test changes while something follows it.
#[cfg(feature = "shared-config")]
struct Config(std::path::PathBuf);

#[cfg(feature = "shared-config")]
impl Config {
    fn new(name: &str) -> Config {
        let dir = std::env::temp_dir().join(format!("azlin-tls-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a folder");
        Config(dir)
    }

    fn followed(&self) -> Blocked {
        Blocked::following(Source::File(self.0.join("config.json").display().to_string()))
    }

    fn write(&self, text: &str) {
        std::fs::write(self.0.join("config.json"), text).expect("the config");
    }

    fn block(&self, pem: &str) {
        std::fs::write(self.0.join("bad.pem"), pem).expect("the certificate");
        self.write("{\"trust\": {\"distrusted_roots\": [\"bad.pem\"]}}");
    }
}

#[cfg(feature = "shared-config")]
impl Drop for Config {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A service that runs for months follows the person: a provider that was made before believes what the list says now.
#[cfg(feature = "shared-config")]
#[test]
fn a_provider_follows_a_list_that_changes() {
    let config = Config::new("follow");
    let followed = config.followed();
    let mut roots = RootCertStore::empty();
    roots.add(one(ROOT_A)).expect("a root");
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(followed.guard(strict_provider())))
        .build()
        .expect("a verifier");
    let believes = || {
        let now = UnixTime::since_unix_epoch(Duration::from_secs(unix_now()));
        let name = ServerName::try_from("store.example").expect("a name");
        verifier.verify_server_cert(&one(SERVER_BY_MIDDLE), &[one(MIDDLE_BY_A)], &name, &[], now).is_ok()
    };
    assert!(believes() && followed.is_empty());
    let first = followed.turn();
    config.block(MIDDLE_BY_B);
    assert!(!believes(), "the key of the intermediate is blocked now");
    let second = followed.turn();
    assert_ne!(first, second);
    assert_eq!(second, followed.turn(), "nothing changed since");
    config.write("{\"trust\": {\"distrusted_roots\": [\"bad.pem\"]}, \"more\": 1}");
    assert_eq!(second, followed.turn(), "another text, the same list");
    config.write("{ broken");
    assert!(!believes());
    assert!(followed.unreadable().is_some_and(|why| why.contains("config.json")));
    config.write("{}");
    assert!(believes(), "it can be read again");
    assert_eq!(followed.unreadable(), None);
}

#[cfg(feature = "ureq")]
mod clients {
    use azul_core::tls_testing::{serve_tls_hybrid, TestCa};

    use super::*;
    use crate::agents::{connector, Agents};

    fn agents(trust: &Trust) -> Agents {
        Agents::trusting(trust, ClientTls::strict(), |tls| {
            let config = ureq::Agent::config_builder().tls_config(tls).build();
            ureq::Agent::with_parts(
                config,
                connector(8),
                ureq::unversioned::resolver::DefaultResolver::default(),
            )
        })
    }

    /// Over a real connection: a client that pins an authority reaches its server, and not any more when the same
    /// authority is blocked.
    #[test]
    fn a_client_does_not_reach_a_server_of_a_blocked_authority() {
        let ca = TestCa::new("azlin test trust");
        let pinned = [ca.cert_pem.clone()];
        for (distrusted, reached) in [(&[][..], true), (&pinned[..], false)] {
            let trust = Trust::of(Some(&pinned), distrusted).expect("the lists read");
            let (port, _seen, _groups) = serve_tls_hybrid(ca.server_for_loopback());
            let url = format!("https://127.0.0.1:{port}/");
            let agents = agents(&trust);
            match agents.for_url(&url).get(&url).call() {
                Ok(_) => assert!(reached),
                Err(error) => {
                    assert!(!reached, "{error}");
                    let words = agents.describe(&url, &error);
                    assert!(words.contains("blocked on this computer"), "{words}");
                }
            }
        }
    }

    /// A remembered TLS session signs nothing, so nobody would ask about its key: after a change the agents are other ones.
    #[cfg(feature = "shared-config")]
    #[test]
    fn a_client_forgets_its_servers_when_the_list_changes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ca = TestCa::new("azlin test follow");
        let config = Config::new("agents");
        let trust = Trust { blocked: config.followed(), ..Trust::of(Some(&[ca.cert_pem.clone()]), &[]).expect("a root") };
        let made = Arc::new(AtomicUsize::new(0));
        let count = made.clone();
        let agents = Agents::trusting(&trust, ClientTls::strict(), move |tls| {
            count.fetch_add(1, Ordering::SeqCst);
            let config = ureq::Agent::config_builder().tls_config(tls).build();
            ureq::Agent::with_parts(config, connector(8), ureq::unversioned::resolver::DefaultResolver::default())
        });
        let reach = |agents: &Agents| {
            let (port, _seen, _groups) = serve_tls_hybrid(ca.server_for_loopback());
            let url = format!("https://127.0.0.1:{port}/");
            agents.for_url(&url).get(&url).call().map(|_| ()).map_err(|why| agents.describe(&url, &why))
        };
        let clone = agents.clone();
        assert_eq!((reach(&agents), reach(&clone)), (Ok(()), Ok(())));
        assert_eq!(made.load(Ordering::SeqCst), 1);
        config.block(&ca.cert_pem);
        for agents in [&agents, &clone] {
            assert!(reach(agents).is_err_and(|why| why.contains("blocked on this computer")));
        }
        assert_eq!(made.load(Ordering::SeqCst), 2, "a clone shares the new agent too");
        config.write("{ broken");
        assert!(reach(&agents).is_err_and(|why| why.contains("config.json")), "the reason is said");
        assert!(agents.unreadable().is_some());
        config.write("{}");
        assert_eq!(reach(&agents), Ok(()));
    }

    #[test]
    fn without_pinned_roots_the_public_ones_stay() {
        let trust = Trust::of(None, &[ROOT_A.to_string()]).expect("the list reads");
        assert!(matches!(trust.roots, ureq::tls::RootCerts::WebPki));
        assert_eq!(trust.blocked, blocked(&[ROOT_A]));
        assert!(Trust::of(Some(&["nothing".to_string()]), &[]).is_err());
        assert!(Trust::of(None, &["nothing".to_string()]).is_err());
    }

    /// A list that cannot be read: nothing is believed, the reason is said, and what goes without TLS goes on.
    #[test]
    fn a_client_whose_list_cannot_be_read_believes_nobody_and_says_why() {
        let ca = TestCa::new("azlin test unreadable");
        let (port, _seen, _groups) = serve_tls_hybrid(ca.server_for_loopback());
        let root = ca.cert_pem.clone();
        let agents = Agents::following(Err(String::from("the list is gone")), ClientTls::strict(), move |tls| {
            // the server's own root, so that only the list can be the reason
            let roots = Trust::of(Some(std::slice::from_ref(&root)), &[]).expect("a root").roots;
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(tls.unversioned_rustls_crypto_provider().clone().expect("a provider"))
                .root_certs(roots)
                .build();
            let config = ureq::Agent::config_builder().tls_config(tls).build();
            ureq::Agent::with_parts(config, connector(8), ureq::unversioned::resolver::DefaultResolver::default())
        });
        let url = format!("https://127.0.0.1:{port}/");
        let error = agents.for_url(&url).get(&url).call().expect_err("nobody is believed");
        assert_eq!(agents.describe(&url, &error), "the list is gone");
    }
}
