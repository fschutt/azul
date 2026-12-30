//! Gate: a certificate authority the person has blocked is blocked in every Azlin app, and a company's own root is taken by
//! every one (owner's requirement of 2026-12-22, after AzCalendar, AzMeet and AzTasks were found to follow the public roots
//! whatever the shared config said).
//!
//! The shared config of the apps (`trust` in `~/.azlin/config.json`) says which certificates count. An app gets that with the
//! one way a program of ours is made: `azlin_app_identity::this_app!().create_app(..)`, which puts it into the `AppConfig` last,
//! and `azlin_app_identity::with_shared_trust(..)` for a program without an `app.toml`. Two rules keep it so:
//!
//! - `app-made-by-hand`: `App::create(` is written in the files of the list only, so many times, each with the reason why
//!   azul's connections follow the shared config all the same, or why there are none. Where the reason is a function
//!   ([`SETS_IT`]), the text of the program is read for the call.
//! - `roots-by-hand`: a client of its own (rustls, ureq) with the Mozilla roots does not follow the shared config. Such a
//!   client takes `azlin_tls::trust::Trust` and `Agents::trusting`, which have the roots and the blocked keys in one
//!   piece. `RootCerts::WebPki` and `webpki_roots::TLS_SERVER_ROOTS` are written in the files of the list only.
//! - `client-by-hand`: a TLS client that is not made by `Agents::trusting` or `Agents::following` has to put the blocked keys
//!   into its provider itself. `ClientConfig::builder`, `azlin_tls::strict_provider`, `Agents::strict`, `Agents::new` and
//!   ureq's own agents are written in the files of the list only, each with the way it does that.
//! - `nothing-blocked`: `Blocked::none` and `Trust::public` believe what the person has blocked. The list says why each may.
//! - `trust-set-by-hand`: `with_trust_roots(` and `set_trust_roots(` are the business of the shared way and of the kit.
//!
//! What this gate does not see: azctl and the server programs under `iso`, a workspace of their own, whose clients (reqwest) have
//! the Mozilla roots; and the places a person connects AzDrive to that are read by other crates (`libs/storage`: PostgreSQL and
//! MySQL through sqlx, FTPS and `rediss://` through opendal), which believe every authority of the system. The programs under `examples/` are not read: they show azul to other people, and the one
//! that ships, azul-widgets, is made by `create_app`. Comments and test items are not read. A file that stops using a rule has
//! to leave the list.

use std::path::{Path, PathBuf};

use azul_srcgate::{calls, code, idents, method_calls, workspace, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root { dir: "apps", min_files: 150 }, Root { dir: "libs", min_files: 250 }];

const MADE: &str = "app-made-by-hand";
const TRUST: &str = "trust-set-by-hand";
const ROOTS_BY_HAND: &str = "roots-by-hand";
const CLIENT: &str = "client-by-hand";
const NOTHING_BLOCKED: &str = "nothing-blocked";

fn made(t: &[Located]) -> Vec<usize> {
    calls(t, "App::create")
}

fn trust_set(t: &[Located]) -> Vec<usize> {
    let mut lines = method_calls(t, "with_trust_roots");
    lines.extend(method_calls(t, "set_trust_roots"));
    lines.sort_unstable();
    lines
}

/// The Mozilla roots, by the names ureq and webpki give them.
fn mozilla(t: &[Located]) -> Vec<usize> {
    let mut lines = idents(t, "WebPki");
    lines.extend(idents(t, "TLS_SERVER_ROOTS"));
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// The calls that make a TLS client, or its provider, without what the person has blocked.
const CLIENTS: &[&str] = &[
    "ClientConfig::builder",
    "ClientConfig::builder_with_provider",
    "ClientConfig::builder_with_details",
    "ClientConfig::with_platform_verifier",
    "azlin_tls::strict_provider",
    "strict_provider",
    "Agents::strict",
    "Agents::new",
    "Agent::new_with_defaults",
    "ureq::agent",
    "ureq::get",
    "ureq::post",
    "ureq::put",
];

fn clients(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = CLIENTS.iter().flat_map(|path| calls(t, path)).collect();
    lines.sort_unstable();
    lines
}

fn nothing_blocked(t: &[Located]) -> Vec<usize> {
    let mut lines = calls(t, "Blocked::none");
    lines.extend(calls(t, "Trust::public"));
    lines.sort_unstable();
    lines
}

const ALLOWED: &[Allow] = &[
    Allow::exactly(
        "libs/tls/src/trust.rs",
        ROOTS_BY_HAND,
        1,
        "Trust::public: the one place, for who has no list of its own",
    ),
    Allow::exactly(
        "libs/mail-core/src/tls.rs",
        ROOTS_BY_HAND,
        1,
        "root_store without the roots of an app (a command line, a test); what a blocked key has signed is refused all the same",
    ),
    Allow::exactly(
        "libs/azproxy/src/certlook.rs",
        ROOTS_BY_HAND,
        1,
        "browser_roots: what a browser of a stranger believes, for `look`. `deploy` takes the same roots, and its connection has the blocked keys",
    ),
    Allow::exactly(
        "libs/azproxy/src/certlook.rs",
        CLIENT,
        3,
        "shown (2): a handshake that says what a stranger's browser would see at a site, blocked or not; nothing is sent. trusted (1): the \
         same question about a certificate that is at hand, for example one that another server of the network hands over; it connects to nobody",
    ),
    Allow::exactly(
        "libs/azproxy/src/deploykey/send.rs",
        CLIENT,
        2,
        "connect: `Blocked::read_of_this_person` guards its provider (send_test.rs, it_follows_what_the_person_has_blocked)",
    ),
    Allow::exactly(
        "libs/azproxy/src/relay/mysql.rs",
        CLIENT,
        1,
        "build_tls_config: `ClientTls::blocking` with `Blocked::read_of_this_person` (mysql_test.rs, the same test); the mail to visitors takes it too",
    ),
    Allow::exactly(
        "libs/azproxy/src/peers/mod.rs",
        CLIENT,
        1,
        "net_of: hands the provider to `Net::new` of azlin-mesh, for links between the servers of one owner. They have no certificate (libs/mesh/src/me.rs)",
    ),
    Allow::exactly(
        "libs/mail-core/src/tls.rs",
        CLIENT,
        1,
        "configuration: the provider comes from `strict`, which has the blocked keys, or from the memory of a mail server, which is made with it",
    ),
    Allow::exactly(
        "libs/mail-core/src/submit.rs",
        CLIENT,
        1,
        "install_crypto_provider: `Blocked::guard` around it (submit.rs, it_follows_what_the_person_has_blocked)",
    ),
    Allow::exactly(
        "libs/tls/src/lib.rs",
        CLIENT,
        1,
        "ClientTls::strict_provider: guarded with the blocked keys of the policy",
    ),
    Allow::exactly(
        "libs/tls/src/lib.rs",
        NOTHING_BLOCKED,
        1,
        "ClientTls::strict: the policy before `blocking`, which `Agents::following` calls",
    ),
    Allow::exactly(
        "libs/tls/src/agents.rs",
        CLIENT,
        2,
        "Agents::following, after `ClientTls::blocking`, and Agents::strict itself",
    ),
    Allow::exactly(
        "libs/tls/src/agents.rs",
        NOTHING_BLOCKED,
        1,
        "Agents::following with a list that cannot be read: the roots stand next to `Blocked::everything`",
    ),
    Allow::exactly(
        "libs/tls/src/trust.rs",
        NOTHING_BLOCKED,
        3,
        "Trust::public itself, and the roots of `Trust::of` and `Trust::public_of_this_person`, next to the keys of the list",
    ),
    Allow::exactly(
        "libs/mesh/src/me.rs",
        CLIENT,
        1,
        "Me::new: a link between the servers of one owner has no certificate, so nobody's authority counts. Who is there says a signature under the owner's list, after the handshake. The configuration does not leave the crate",
    ),
    // Counts only as long as three tests in libs/storage-client/tests/link.rs stand: `nothing_is_sent_to_a_node_with_another_key` (its second case is a proof
    // that was made on another connection), `a_proof_of_another_node_of_the_same_storage_is_refused` and `nothing_leaves_before_the_proof_is_there`.
    Allow::exactly(
        "libs/storage-client/src/tls.rs",
        CLIENT,
        1,
        "connection: no certificate authority is asked. The node signs the exporter of this very connection, and link.rs has no function that sends \
         anything before that proof is checked against the wanted node id",
    ),
    Allow::exactly(
        "libs/azci/src/mesh/net/keys.rs",
        CLIENT,
        1,
        "Identity::me: the provider goes into `Me::new` alone, for the links between the machines of one network (libs/mesh/src/me.rs above)",
    ),
    Allow::exactly(
        "libs/tls/src/run_ca.rs",
        CLIENT,
        1,
        "Guest: azci tries the door on its own machine, with the root of that door only",
    ),
    Allow::exactly(
        "libs/tls-server/src/pki.rs",
        CLIENT,
        1,
        "client_config: a throw-away authority of a test and nothing else",
    ),
    Allow::exactly(
        "libs/workspace-testbeds/src/test_cert.rs",
        CLIENT,
        1,
        "client_config_with: the throw-away authority of a test bed, or none at all",
    ),
    Allow::exactly(
        "libs/tls/examples/probe.rs",
        NOTHING_BLOCKED,
        1,
        "a tool that says which groups a host takes, for a developer; it signs in nowhere",
    ),
    Allow::exactly(
        "apps/drive-cli/src/transport.rs",
        NOTHING_BLOCKED,
        1,
        "only: the roots a caller names itself, a test's or those of a test bed",
    ),
    Allow::exactly(
        "apps/drive-cli/src/tools/ping.rs",
        NOTHING_BLOCKED,
        1,
        "with_policy: the roots a caller names itself, a test's",
    ),
    Allow::exactly(
        "apps/drive-cli/src/cloud/https.rs",
        NOTHING_BLOCKED,
        2,
        "HttpsTransport::new, for a caller without a shared config (a test), and the roots of `agents`, next to the keys its caller gives",
    ),
    Allow::exactly(
        "apps/bridge/src/transport.rs",
        NOTHING_BLOCKED,
        1,
        "the roots alone: `with_root_certs` puts `Blocked::of_this_person` next to them",
    ),
    Allow::exactly(
        "libs/routing/src/source.rs",
        NOTHING_BLOCKED,
        2,
        "the roots alone: `agents_trusting` puts `Blocked::of_this_person` next to them",
    ),
    Allow::exactly(
        "libs/fn/src/https.rs",
        NOTHING_BLOCKED,
        1,
        "Https::new runs inside the sandbox of a site on a server; no person's shared config is there to read a blocked key from. \
         A program that wants fewer authorities uses Https::believing",
    ),
    Allow::exactly(
        "libs/app-identity/src/lib.rs",
        MADE,
        1,
        "create_app: the shared way itself, after `with_shared_trust`",
    ),
    Allow::exactly(
        "libs/app-identity/src/lib.rs",
        TRUST,
        1,
        "with_shared_trust: what the shared config says, set last",
    ),
    Allow::exactly(
        "libs/appkit/src/ui.rs",
        TRUST,
        1,
        "app_config: the same words of the shared config, for a program that is not made by `create_app`",
    ),
    Allow::exactly(
        "apps/azctl/src/lib.rs",
        MADE,
        1,
        "azctl has a workspace of its own and no app.toml; its config is the kit's `app_config`, which sets the trust (the client \
         of its library, reqwest, has roots of its own)",
    ),
    Allow::exactly(
        "apps/bridge/src/tray_main.rs",
        MADE,
        1,
        "the tray of the Bridge has no app.toml: its config goes through `with_shared_trust`",
    ),
    Allow::exactly(
        "apps/workspace/src/ws_secrets.rs",
        MADE,
        1,
        "read_test_switches: an app that never runs, so that a library built for tests reads its switches; no connection through azul",
    ),
    Allow::exactly(
        "apps/review/src/recorder_demo.rs",
        MADE,
        1,
        "a tool for the recorder's window; its config is the kit's `app_config`, which sets the trust",
    ),
    Allow::exactly(
        "apps/review/src/recorder_probe.rs",
        MADE,
        1,
        "a tool that looks whether a window is in a recording; no connection",
    ),
    Allow::exactly(
        "apps/review/src/whiteboard_demo.rs",
        MADE,
        1,
        "a tool for the whiteboard; its config is the kit's `app_config`, which sets the trust",
    ),
    Allow::exactly(
        "libs/forge-ui/src/preview.rs",
        MADE,
        1,
        "a window that shows the forge's screens; its config is the kit's `app_config`, which sets the trust",
    ),
    Allow::exactly(
        "libs/storage-azul/src/azul_iroh.rs",
        TRUST,
        1,
        "Azlin's relays: pinned to the few authorities they use, whatever the shared config says",
    ),
    Allow::exactly(
        "libs/storage-azul/src/azul_transport.rs",
        TRUST,
        2,
        "Azlin's own hosts: pinned to the few authorities they use, whatever the shared config says; a storage operator's: the public ones the shared config \
         leaves (`trust::public_among`)",
    ),
    Allow::exactly(
        "libs/azci/src/gui.rs",
        MADE,
        1,
        "azci's window: no connection through azul (azci's own client takes `Trust::public_of_this_person`)",
    ),
    Allow::exactly(
        "libs/azci/src/keychain.rs",
        MADE,
        2,
        "azci's keychain: a window that asks for one entry, and an app that never runs; no connection through azul",
    ),
];

/// The programs of the list whose reason is that a function sets the trust: the file, what makes the app, and the call that
/// has to be in it.
const SETS_IT: &[(&str, &str, &str)] = &[
    ("libs/app-identity/src/lib.rs", "fn create_app(", "with_shared_trust("),
    ("apps/bridge/src/tray_main.rs", "App::create(", "with_shared_trust("),
    ("apps/azctl/src/lib.rs", "", "app_config("),
    ("apps/review/src/recorder_demo.rs", "", "app_config("),
    ("apps/review/src/whiteboard_demo.rs", "", "app_config("),
    ("libs/forge-ui/src/preview.rs", "", "app_config("),
];

/// Whether `src` has the call `sets`: in the body that begins at `begin` (to its closing brace), on the line of a call
/// `begin`, or anywhere when `begin` is empty.
fn sets_the_trust(src: &str, begin: &str, sets: &str) -> bool {
    let text = code(src);
    let Some(at) = text.find(begin) else { return false };
    let part = if begin.starts_with("fn ") {
        let end = text[at..].find("\n    }").map_or(text.len(), |end| at + end);
        &text[at..end]
    } else if begin.is_empty() {
        text.as_str()
    } else {
        text[at..].lines().next().unwrap_or_default()
    };
    part.contains(sets)
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            MADE,
            made,
            &[
                "let app = App::create(data, AppConfig::create());",
                "azul::app::App::create(RefAny::new(state), config).run(window);",
            ],
            &[
                "let app = azlin_app_identity::this_app!().create_app(data, config);",
                "let state = MailApp::create(root, kit);",
                "let config = AppConfig::create();",
                "pub fn create(data: RefAny) -> App { x }",
            ],
        ),
        Rule::new(
            TRUST,
            trust_set,
            &[
                "let config = AppConfig::create().with_trust_roots(TrustRoots::public_roots());",
                "config.set_trust_roots(roots);",
            ],
            &["let roots = config.trust_roots.clone();", "fn with_trust_roots(mut self) -> Self { self }"],
        ),
        Rule::new(
            ROOTS_BY_HAND,
            mozilla,
            &[
                "let tls = TlsConfig::builder().root_certs(ureq::tls::RootCerts::WebPki).build();",
                "None => RootCerts::WebPki,",
                "store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());",
            ],
            &[
                "let trust = Trust::public();",
                "let verifier = WebPkiServerVerifier::builder(roots).build();",
                "let text = \"RootCerts::WebPki\";",
            ],
        ),
        Rule::new(
            CLIENT,
            clients,
            &[
                "let config = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();",
                "let config = ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions();",
                "let provider = Arc::new(azlin_tls::strict_provider());",
                "let agents = Agents::strict(|tls| agent(tls));",
                "let agents = azlin_tls::agents::Agents::new(ClientTls::strict(), make);",
                "let answer = ureq::get(url).call();",
            ],
            &[
                "let agents = Agents::trusting(&trust, ClientTls::strict(), make);",
                "let agents = Agents::following(Trust::of_this_person(), ClientTls::strict(), make);",
                "let provider = strict().strict_provider();",
                "let server = ServerConfig::builder_with_provider(provider);",
                "let config = ureq::Agent::config_builder().tls_config(tls).build();",
            ],
        ),
        Rule::new(
            NOTHING_BLOCKED,
            nothing_blocked,
            &["let blocked = Blocked::none();", "let trust = azlin_tls::trust::Trust::public();"],
            &["let blocked = Blocked::of_this_person();", "let trust = Trust::public_of_this_person();"],
        ),
    ]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "every Azlin app trusts the certificates the shared config says",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn every_app_is_made_the_way_that_follows_the_shared_config() {
    gate(ROOTS, ALLOWED).run();
}

#[test]
fn the_programs_of_the_list_set_the_trust_where_their_reason_says_so() {
    for (file, begin, sets) in SETS_IT {
        let src = std::fs::read_to_string(workspace().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(sets_the_trust(&src, begin, sets), "{file}: `{sets}` is gone, so its connections trust the public roots");
    }
    // what was there before, and a door that lost the setting
    assert!(!sets_the_trust("fn main() {\n    let app = App::create(data, AppConfig::create());\n}\n", "App::create(", "with_shared_trust("));
    let door = "impl A {\n    pub fn create_app(&self) -> App {\n        App::create(data, config)\n    }\n    pub fn other() {\n        with_shared_trust(config);\n    }\n}\n";
    assert!(!sets_the_trust(door, "fn create_app(", "with_shared_trust("));
    assert!(!sets_the_trust("fn a() {\n    // app_config(\n}\n", "", "app_config("), "a comment sets nothing");
}

const SMALL: &[Root] = &[Root { dir: "apps/new/src", min_files: 1 }];

fn check(base: &Path) -> Result<usize, Vec<String>> {
    gate(SMALL, &[]).check(base).map(|hits| hits.len())
}

#[test]
fn a_new_app_made_by_hand_is_caught_with_its_line() {
    let base: PathBuf = std::env::temp_dir().join(format!("azul-srcgate-trust-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("apps/new/src")).unwrap();
    let file = base.join("apps/new/src/lib.rs");
    std::fs::write(&file, "pub fn start() {\n    let config = AppConfig::create().with_trust_roots(TrustRoots::public_roots());\n    App::create(data, config).run(window);\n}\n").unwrap();
    let wrong = check(&base).expect_err("both are findings");
    assert!(wrong.iter().any(|w| w.contains("lib.rs:2") && w.contains(TRUST)), "{wrong:?}");
    assert!(wrong.iter().any(|w| w.contains("lib.rs:3") && w.contains(MADE)), "{wrong:?}");
    std::fs::write(&file, "pub fn start() {\n    azlin_app_identity::this_app!().create_app(data, AppConfig::create()).run(window);\n}\n").unwrap();
    assert_eq!(check(&base), Ok(0));
    let _ = std::fs::remove_dir_all(base);
}
