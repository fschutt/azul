//! Gate: the TLS provider of the tree (`rustls-rustcrypto-azul`, the owner's fork) is built in the files of the list
//! only, each with the reason (azproxy, 2026-12-12).
//!
//! Every system must be able to exchange its algorithm, and a TLS provider is where the key exchange groups and the
//! signature algorithms of a connection come from. So a call of `provider()`, `provider_hybrid()` or
//! `provider_post_quantum_only()` is a decision (which groups, whether a classical fallback is allowed), and the
//! person who writes a new one says where it is and why. The provider's README says that it is not audited and that
//! its ML-KEM crate is not audited either; ring, the other provider in the tree's lock, has classical groups only and
//! is not built by any program of ours.
//!
//! Since D1-2 (2026-12-14) a client of ours does not fall back to a classical group: `azlin-tls` is the one place in
//! apps and libs that builds the provider for a client, and a host without a hybrid group is refused unless the
//! caller named it, with a reason. A program that calls the provider itself, instead of `azlin-tls`, is a finding
//! here: it would make its own policy.
//!
//! The counts are exact: one more call is a new site, one fewer a stale count. Comments, strings and test items are
//! not read. The roots are apps, libs and examples, and the three engine crates core, layout and doc (doc calls
//! `azlin-tls` now and builds no provider); no other directory of the repository calls it.

use std::path::{Path, PathBuf};

use azul_srcgate::{calls, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
    Root { dir: "examples", min_files: 2 },
    // the engine crates build the provider too (the file counts are those of env_gate and keyring_gate)
    Root { dir: "core/src", min_files: 20 },
    Root { dir: "layout/src", min_files: 50 },
    Root { dir: "doc/src", min_files: 5 },
];

const BUILT: &str = "tls-provider-built";

/// The functions that make the provider, as paths.
const BUILDERS: &[&str] = &[
    "rustls_rustcrypto::provider",
    "rustls_rustcrypto::provider_hybrid",
    "rustls_rustcrypto::provider_post_quantum_only",
];

fn built(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = BUILDERS.iter().flat_map(|path| calls(t, path)).collect();
    lines.sort_unstable();
    lines
}

const ALLOWED: &[Allow] = &[
    Allow::exactly(
        "libs/tls/src/run_ca.rs",
        BUILT,
        2,
        "the certificate authority of one run of azci: the door shows the guest of a job a certificate of its own, on this machine, and a \
         guest has the TLS it was built with, so `provider_hybrid`: the hybrid groups first, the classical ones after them. The \
         second (`Guest`) is the program with which azci tries its own door. What azci sends on to a host goes through `ClientTls`",
    ),
    Allow::exactly(
        "libs/tls-server/src/lib.rs",
        BUILT,
        3,
        "the HTTPS server side of azproxy and of azul's web backend (`AZ_BACKEND=web://` with `tls_cert`) has two \
         server configs: `provider_post_quantum_only` (the hybrid groups only) and `provider` (the classical groups \
         only). The first message of a browser is read, and a browser that lists a hybrid group is served by the \
         first config, one that does not by the second (unless the policy is post-quantum only: the setting \
         `tls-require-post-quantum` of azproxy). The third is the classical provider for the proof that a key is the \
         key of its certificate. The certificate of a connection comes from a table with one certificate for each \
         site, chosen by the name the browser sends (SNI), or from the one certificate of a server that has one for \
         everything; the table builds no provider, so the count stays three. No other server code of the libs, apps \
         and engine names the provider; `azproxy status` counts the handshakes of each kind, for each site",
    ),
    Allow::exactly(
        "libs/tls/src/lib.rs",
        BUILT,
        2,
        "`azlin-tls`, the one place in apps and libs where a client builds the TLS provider (D1-2, 2026-12-14). \
         `strict_provider` is `provider_post_quantum_only`: the hybrid groups only, TLS 1.3 only, so a host that has \
         no hybrid group is refused with a diagnostic that names the host and the groups, and there is no fallback. \
         `ClientTls::relaxed_provider_at` is `provider_hybrid`: the hybrid groups first and the classical ones after \
         them, and it is handed out only for a host or rule the caller named with a reason (a `PeerRule`), on every \
         use logged, never for a host of ours. The drive, the bridge, the mail client, the routing client and the \
         developer tools call these two functions and build no provider themselves",
    ),
    Allow::exactly(
        "core/src/tls_testing.rs",
        BUILT,
        5,
        "the loopback TLS server of the trust tests (feature `tls-testing`, never part of an app): the classical \
         provider for `serve_tls_classical_only_with` (the host with no hybrid group) and for the key of a throwaway \
         certificate; the hybrid provider for `serve_tls_with` (a server of today that has been updated) and for \
         `serve_tls_hybrid`; and the hybrid provider cut down to one key exchange group for \
         `serve_tls_group_only_with`, so a test can say which group a client takes",
    ),
    Allow::exactly(
        "layout/src/http.rs",
        BUILT,
        3,
        "the HTTPS clients of azul (feature `http`). azul-layout is published and cannot use `azlin-tls`, so it builds \
         its own: `agent_config_trusting` (`provider_post_quantum_only`) is the ureq agent of every request and \
         `rustls_client_config` (`provider_post_quantum_only`) the rustls client configuration of the crash report's \
         STARTTLS; both offer the hybrid groups only and refuse a host without one. `agent_config_classical` \
         (`provider_hybrid`) is the agent for the hosts a caller named in `with_tls_classical_hosts`, with the \
         reason; it connects to those hosts only and logs each connection",
    ),
];

fn rules() -> Vec<Rule> {
    vec![Rule::new(
        BUILT,
        built,
        &[
            "let p = rustls_rustcrypto::provider();",
            "let p = rustls_rustcrypto::provider_hybrid();",
            "let p = Arc::new(rustls_rustcrypto::provider_post_quantum_only());",
        ],
        &[
            "let p = my_provider();",
            "let p = other::provider_hybrid();",
            "let p = rustls_rustcrypto::kx_memory::Notice::new();",
            "pub fn provider_hybrid() -> CryptoProvider { x }",
        ],
    )]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "the TLS provider is built in the files the list names",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn the_tls_provider_is_built_only_where_the_list_says() {
    gate(ROOTS, ALLOWED).run();
}

/// A tree on disk below a fresh base: (path below the base, text).
fn base_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let base = std::env::temp_dir().join(format!("azul-srcgate-tls-provider-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for (path, text) in files {
        let full = base.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    base
}

const SMALL: &[Root] = &[Root { dir: "examples/azul-newapp/src", min_files: 1 }];

const LISTED: &[Allow] = &[Allow::exactly("examples/azul-newapp/src/lib.rs", BUILT, 1, "the planted app")];

fn check(base: &Path, allowed: &'static [Allow]) -> Result<usize, Vec<String>> {
    gate(SMALL, allowed).check(base).map(|hits| hits.len())
}

#[test]
fn a_planted_provider_in_a_new_file_is_caught_with_its_line_and_a_listed_one_passes() {
    let planted = "pub fn start() {\n    let p = rustls_rustcrypto::provider_hybrid();\n}\n";
    let base = base_with("planted", &[("examples/azul-newapp/src/lib.rs", planted)]);
    let wrong = check(&base, &[]).expect_err("an unlisted file is a finding");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].contains("lib.rs:2") && wrong[0].contains(BUILT), "{wrong:?}");
    assert_eq!(check(&base, LISTED), Ok(1));
    // a second call is a new site: the count is exact
    std::fs::write(base.join("examples/azul-newapp/src/lib.rs"), format!("{planted}pub fn more() {{\n    let q = rustls_rustcrypto::provider();\n}}\n")).unwrap();
    assert!(check(&base, LISTED).is_err(), "one more call than the list says");
    // a listed file that stops using the provider leaves a stale count
    std::fs::write(base.join("examples/azul-newapp/src/lib.rs"), "pub fn start() {}\n").unwrap();
    assert!(check(&base, LISTED).is_err(), "a stale allowance");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_provider_named_in_a_comment_a_message_or_a_test_is_no_finding() {
    let base = base_with(
        "quiet",
        &[(
            "examples/azul-newapp/src/lib.rs",
            "// rustls_rustcrypto::provider_hybrid()\npub fn a() {\n    println!(\"rustls_rustcrypto::provider() is said here\");\n}\n#[cfg(test)]\nmod tests {\n    fn t() {\n        let p = rustls_rustcrypto::provider_hybrid();\n    }\n}\n",
        )],
    );
    assert_eq!(check(&base, &[]), Ok(0));
    let _ = std::fs::remove_dir_all(base);
}
