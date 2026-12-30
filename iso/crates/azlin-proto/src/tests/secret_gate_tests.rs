//! ARCH27 RF10's gate (class K11: secrets reaching text sinks). A field that holds a secret is a
//! [`Secret`](crate::secret::Secret) wherever it is declared: its `Debug` never shows it and it is
//! serialized only through `secret::exposed`. A field holds a secret by its name - a token, a seed,
//! a password or passphrase, a secret, a credential, a private, API, JWS, trans, cash or account key,
//! a key's PEM, issuer keys - or, named `key` or `*_key`, by its raw bytes.
//!
//! The scan reads every struct and struct-like enum variant of the crates, the Workers and AzCtl,
//! outside their tests (the shared gate's reading, `crate::pins::gate`: the files their builds
//! compile, `#[cfg(test)]` items cut by the lexer, a file it cannot read failing it). A field is flagged when it
//! holds its value in a plain type (`String`, `Vec<u8>`, `[u8; N]`, `Box<str>`, `Zeroizing<..>`; a
//! map's value type counts) and not in a `Secret`. A name that only looks like a secret's (a URL,
//! a hash, a sealed value, a file, an id, a time, a public key) is not one by [`looks_public`]; the
//! few others are in [`NOT_SECRETS`] with why. [`BYPASSES`], secret fields knowingly left plain,
//! is empty and stays empty. A newtype over a secret (`Seed`, `Secret32`, `RecoveryKey`) has no
//! named field and redacts its own `Debug`.
//!
//! Two more rules close what a name cannot say: [`MUST_BE_SECRET`] lists the secret fields whose
//! names lack the words (an alert hook's URL, a provider call's bearer), and the type rule finds a
//! key type ([`KEY_TYPES`]: a private key, a `Zeroizing` buffer, a type of ours that holds a key)
//! in a struct whose derived `Debug` would print it, whatever the field is called. The scan's
//! [`ROOTS`] are asserted, so nothing drops out of it unread.
//!
//! `~/tools/state/secret27/gate.py` runs the same rules without cargo.

use std::path::{Path, PathBuf};

use crate::pins::gate::{self, Needle, Root};

/// Parts of a name that make it a secret's.
const SECRET_WORDS: &[&str] = &[
    "token",
    "seed",
    "password",
    "passwd",
    "passphrase",
    "secret",
    "credential",
    "private_key",
    "api_key",
    "apikey",
    "jws_key",
    "trans_key",
    "cash_key",
    "account_key",
    "key_pem",
    "issuer_keys",
    "link_key",
    // TESTREVIEW27 secret_gate_tests.rs:232: a provider call's bearer, a login, a webhook's
    // secret, a signed token by its format
    "bearer",
    "login",
    "webhook",
    "jwt",
];

/// Endings of names that hold no secret, though they name one: where it is (`_url`, `_file`,
/// `_server`), its hash, its sealed (encrypted) form, its id, a time, where it came from.
const NOT_SECRET_SUFFIXES: &[&str] = &[
    "_url", "_urls", "_server", "_sha256", "_hash", "_sealed", "_file", "_files", "_path", "_dir",
    "_id", "_ids", "_kid", "_name", "_names", "_at", "_since", "_until", "_secs", "_days",
    "_source", "_kind", "_label", "_count", "_len", "_rows",
];

/// Beginnings of names that hold no secret: a sealed value, a flag, a list of what is missing, a
/// public key.
const NOT_SECRET_PREFIXES: &[&str] = &["sealed_", "has_", "missing_", "public"];

/// `*_key` names whose role is public whatever the type ([`raw_key`] flags any other `*_key`
/// held plain): an object's key in a bucket, a provider's publishable key, an S3 access key's id
/// (its secret is a field of its own), an SSH public key or a host key's fingerprint.
const PUBLIC_KEY_NAMES: &[&str] = &[
    "object_key",
    "manifest_key",
    "publishable_key",
    "access_key",
    "ssh_key",
    "host_key",
];

/// The plain types a secret must not be held in.
const PLAIN: &[&str] = &["String", "Vec<u8>", "[u8;", "Box<str>", "Zeroizing<"];

/// The borrowed plain types (lifetimes left out): a view of a secret its owner holds as a
/// `Secret`. They count only in a struct that derives `Debug` or `Serialize`, where the view is
/// printed or sent; a struct that derives neither cannot show it (TESTREVIEW27 node_toml.rs k11:
/// `SigningParams.secret_access_key: &str`, `HttpRequest.bearer: Option<&str>`).
const BORROWED: &[&str] = &["&str", "&[u8]"];

/// `(file from the repository root, struct, field, why)`: fields whose name reads like a secret's
/// but that hold none. Each names exactly one field the gate finds (a stale entry fails it, and a
/// second plain field of the same name in the same file is not excused by it; TESTREVIEW27
/// secret_gate_tests.rs:68).
const NOT_SECRETS: &[(&str, &str, &str, &str)] = &[
    (
        "iso/crates/azlin-proto/src/s3req.rs",
        "ListResult",
        "next_token",
        "S3's continuation token of a listing",
    ),
    (
        "iso/crates/azlin-proto/src/raft.rs",
        "ListPage",
        "next_token",
        "a listing's continuation cursor",
    ),
    (
        "iso/crates/azlin-proto/src/acme/mock.rs",
        "Authz",
        "token",
        "an ACME challenge token, public by design (it is served or published)",
    ),
    (
        "iso/crates/azinit/src/s3d/cluster/tls.rs",
        "KeyPin",
        "key",
        "the pinned public key of a node's admin certificate",
    ),
    (
        "iso/crates/azinit/src/contract/requests.rs",
        "InitRequest::Rescan",
        "token",
        "the number s3d makes for one rescan request and init writes back into the blank list that answers it: it names the request and opens nothing (X-DELTA-TESTFIX-12)",
    ),
    (
        "iso/crates/azinit/src/s3d/pg/plan.rs",
        "View",
        "key",
        "a fingerprint of a plan's inputs",
    ),
    (
        "iso/crates/azctl/src/ctl/devenv.rs",
        "AppsConfig",
        "token",
        "the token server's URL the apps use",
    ),
    (
        "iso/crates/azctl/src/ctl/stack.rs",
        "Endpoints",
        "token",
        "the token server's URL",
    ),
    (
        "iso/crates/azctl/src/ctl/fleet.rs",
        "Lister",
        "token",
        "S3's continuation token of a listing",
    ),
    (
        "iso/crates/azctl/src/ctl/testing/purchase.rs",
        "Stack",
        "token",
        "the token server's URL",
    ),
    (
        "iso/crates/azctl/src/ctl/cert_setup.rs",
        "SetupDoc",
        "secrets",
        "the secrets' names, each with whether it is set",
    ),
    (
        "iso/crates/azctl/src/ctl/providers/configured.rs",
        "ProviderView",
        "secrets",
        "the names of a provider's secret fields",
    ),
    (
        "iso/crates/azlin-token/src/archive.rs",
        "Archive",
        "proof_key",
        "which key proved the owner's claim (`recovery_key:<id>`), an id",
    ),
    (
        "iso/crates/azctl/src/ctl/archive.rs",
        "ArchiveRow",
        "proof_key",
        "which key proved the owner's claim (`recovery_key:<id>`), an id",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Secrets",
        "notify_key",
        "the provider's public key its notifications are signed with",
    ),
    (
        "iso/crates/azctl/src/ctl/setup.rs",
        "ReleaseKeysDoc",
        "dev_key",
        "the sealed development key's id",
    ),
    (
        "iso/crates/azctl/src/ctl/paysetup.rs",
        "Provider",
        "secrets",
        "the names of a provider's secrets",
    ),
    (
        "iso/crates/azctl/src/ctl/secrets.rs",
        "PushTarget",
        "secrets",
        "the names of the secrets a target takes, each with where it goes",
    ),
    (
        "apps/azctl/src/setup.rs",
        "SetupAction",
        "secret",
        "the name of the secret an action sets",
    ),
    (
        "apps/azctl/src/model.rs",
        "AppsConfig",
        "token",
        "the token server's URL the apps use",
    ),
];

/// Secret fields knowingly left in a plain type: none (ARCH27 "bypass count 0").
const BYPASSES: &[(&str, &str)] = &[];

/// Where the scan reads, each with the fewest `.rs` files it must find there (TESTREVIEW27
/// report 5): a crate, a Worker or the app that drops out of the scan - moved, renamed, a new one
/// not listed - fails the gate instead of passing it unread. Each is read as `gate::files` reads
/// it (its compiled files; one no build compiles fails it).
const ROOTS: &[Root] = &[
    root("iso/crates/azlin-proto", 50),
    root("iso/crates/azlin-token", 20),
    root("iso/crates/azlin-tax", 20),
    root("iso/crates/azinit", 90),
    root("iso/crates/azctl", 100),
    root("iso/crates/azlin-pair", 5),
    root("iso/crates/azlin-registry", 1),
    root("iso/crates/azlin-metabatch", 1),
    root("iso/crates/azlin-metasafety", 1),
    root("iso/crates/azlin-timeguard", 1),
    root("iso/crates/azlin-clusterkeys", 1),
    root("iso/crates/azlin-keycert", 1),
    root("iso/crates/azlin-oprows", 1),
    root("iso/crates/azlin-activate", 1),
    root("iso/crates/azlin-fairshare", 1),
    root("iso/crates/azlin-drr", 1),
    root("iso/crates/azlin-erasure", 1),
    root("iso/crates/azlin-entitle", 1),
    root("iso/crates/azlin-iap", 1),
    root("iso/crates/azlin-payadmin", 1),
    root("iso/crates/azlin-pay-router", 1),
    root("iso/crates/azlin-pay-service", 1),
    root("iso/crates/azlin-cfdeploy", 1),
    root("iso/crates/azlin-priceview", 1),
    root("iso/crates/azlin-idp-groups", 1),
    root("iso/crates/azlin-node-setup", 10),
    root("iso/azworker/token/src", 1),
    root("iso/azworker/watcher/src", 1),
    root("apps/azctl/src", 40),
    // the root key and the map keys of the storage cluster
    root("libs/cluster-map", 7),
];

const fn root(dir: &'static str, min_files: usize) -> Root {
    Root { dir, min_files }
}

/// Types that hold key material whatever their field is called (TESTREVIEW27 report 5: a secret
/// field's role need not be in its name). A field of one of these, in a struct that derives
/// `Debug`, prints what the type's own `Debug` prints; unless the type is in [`REDACTING_TYPES`],
/// that is the key.
const KEY_TYPES: &[&str] = &[
    "Zeroizing",
    "SecretKey",
    "StaticSecret",
    "EphemeralSecret",
    "SigningKey",
    "KeyPair",
    "EcdsaKeyPair",
    "PrivateKeyDer",
    "PrivatePkcs8KeyDer",
    "RsaPrivateKey",
    "Sk",
    "x25519::Identity",
    "CertifiedKey",
    "shamir::Share",
    "Seed",
    "MasterKey",
    "MapKey",
    "RootKey",
    "EpochSecret",
    "BoxKey",
    "Secret32",
    "RecoveryKey",
    "Credentials",
    "ShareLink",
];

/// How a key type keeps its key out of its own `Debug`.
#[derive(Clone, Copy, PartialEq)]
enum Redacts {
    /// A dependency's own `Debug`, read at the version in Cargo.lock (the evidence says where).
    Upstream,
    /// A hand-written `impl Debug` of ours (the gate finds it in the sources).
    HandWritten,
    /// A derived `Debug` over fields that are `Secret`s (in [`MUST_BE_SECRET`]).
    SecretFields,
}

/// The key types whose own `Debug` prints no key material, how, and the evidence.
const REDACTING_TYPES: &[(&str, Redacts, &str)] = &[
    (
        "SigningKey",
        Redacts::Upstream,
        "ed25519-dalek 3.0.0 prints the verifying key, ecdsa 0.16.9 nothing (finish_non_exhaustive)",
    ),
    (
        "EcdsaKeyPair",
        Redacts::Upstream,
        "aws-lc-rs 1.18.1 prints the public key only",
    ),
    (
        "KeyPair",
        Redacts::Upstream,
        "rcgen 0.14.10 prints \"[secret key elided]\"",
    ),
    (
        "CertifiedKey",
        Redacts::Upstream,
        "rustls 0.23.46: its aws-lc signing keys print their algorithm only",
    ),
    ("Seed", Redacts::HandWritten, "Seed(..)"),
    ("MapKey", Redacts::HandWritten, "the generation only"),
    ("RootKey", Redacts::HandWritten, "the name of the root only"),
    ("Secret32", Redacts::HandWritten, "azlin-pair: no byte of it"),
    ("RecoveryKey", Redacts::HandWritten, "azctl's secrets: no key"),
    ("MasterKey", Redacts::SecretFields, "its key"),
    ("EpochSecret", Redacts::SecretFields, "its secret"),
    ("Credentials", Redacts::SecretFields, "its secret key and session token"),
    ("ShareLink", Redacts::SecretFields, "its key"),
];

/// `(file, struct or `Enum::Variant`, field)`: the fields that hold a secret and must stay a
/// `Secret`, whatever their name says - an alert hook's URL, a provider call's bearer, an off-site
/// key, a login (TESTREVIEW27 report 4: the name gate alone misses them). Every field RF10 made a
/// `Secret` is here, so none goes back to a plain type unnoticed.
const MUST_BE_SECRET: &[(&str, &str, &str)] = &[
    // the root key and the map keys of the storage cluster
    ("libs/cluster-map/src/keys.rs", "SecretKeys", "seed"),
    // the watcher Worker's own alert hooks (TESTREVIEW27 secret_gate_tests.rs:1090)
    ("iso/azworker/watcher/src/lib.rs", "Channels", "discord"),
    ("iso/azworker/watcher/src/lib.rs", "Channels", "webhook"),
    (
        "iso/crates/azlin-proto/src/node_toml.rs",
        "NodeToml",
        "control_token",
    ),
    (
        "iso/crates/azlin-proto/src/node_toml.rs",
        "OffsiteToml",
        "password",
    ),
    (
        "iso/crates/azlin-proto/src/node_toml.rs",
        "OffsiteToml",
        "key",
    ),
    (
        "iso/crates/azlin-proto/src/creds.rs",
        "Credentials",
        "secret_access_key",
    ),
    (
        "iso/crates/azlin-proto/src/creds.rs",
        "Credentials",
        "session_token",
    ),
    (
        "iso/crates/azlin-proto/src/creds.rs",
        "EpochSecret",
        "secret",
    ),
    (
        "iso/crates/azlin-proto/src/s3req.rs",
        "S3Client",
        "secret_access_key",
    ),
    (
        "iso/crates/azlin-proto/src/s3req.rs",
        "S3Client",
        "session_token",
    ),
    ("iso/crates/azlin-proto/src/master.rs", "MasterKey", "key"),
    ("iso/crates/azlin-proto/src/share.rs", "ShareLink", "key"),
    ("iso/crates/azlin-proto/src/hrana.rs", "Client", "token"),
    (
        "iso/crates/azlin-proto/src/acme/mod.rs",
        "ChallengeZone",
        "token",
    ),
    (
        "iso/crates/azlin-proto/src/acme/mock.rs",
        "MockCa",
        "dns_token",
    ),
    (
        "iso/crates/azinit/src/s3d/admin.rs",
        "ConfigRequest",
        "control_token",
    ),
    (
        "iso/crates/azlin-proto/src/admin_doc.rs",
        "ControlTokenRequest",
        "token",
    ),
    ("iso/crates/azinit/src/s3d/offsite.rs", "DavClient", "auth"),
    (
        "iso/crates/azlin-proto/src/node_toml.rs",
        "LogsToml",
        "token",
    ),
    (
        "iso/crates/azinit/src/contract/started.rs",
        "LogDatabase::Own",
        "token",
    ),
    (
        "iso/crates/azinit/src/contract/started.rs",
        "LogDatabase::Shared",
        "token",
    ),
    (
        "iso/crates/azlin-token/src/lib.rs",
        "Config",
        "token_master",
    ),
    (
        "iso/crates/azlin-token/src/lib.rs",
        "Config",
        "token_masters",
    ),
    ("iso/crates/azlin-token/src/lib.rs", "Config", "issuer_keys"),
    (
        "iso/crates/azlin-token/src/lib.rs",
        "Config",
        "webhook_secret",
    ),
    ("iso/crates/azlin-token/src/cash.rs", "CashConfig", "key"),
    (
        "iso/crates/azlin-token/src/upkeep.rs",
        "TursoPlatform",
        "api_token",
    ),
    (
        "iso/crates/azlin-token/src/drives.rs",
        "PlannedFamily",
        "token",
    ),
    (
        "iso/crates/azlin-token/src/renew.rs",
        "Renewer",
        "zone_token",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Secrets",
        "secret_key",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Secrets",
        "webhook_secrets",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Secrets",
        "login",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Secrets",
        "trans_key",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Secrets",
        "jws_key",
    ),
    (
        "iso/crates/azlin-token/src/providers/mod.rs",
        "Surface::Fields",
        "client_secret",
    ),
    (
        "iso/crates/azlin-token/src/providers/stripe.rs",
        "Object",
        "client_secret",
    ),
    (
        "iso/crates/azlin-pair/src/iroh_transport.rs",
        "Setup",
        "secret",
    ),
    (
        "iso/crates/azctl/src/token_native.rs",
        "Opts",
        "control_token",
    ),
    (
        "iso/crates/azctl/src/token_native.rs",
        "Opts",
        "webhook_secret",
    ),
    ("iso/crates/azctl/src/token_native.rs", "Opts", "cash_key"),
    (
        "iso/crates/azctl/src/token_native.rs",
        "Opts",
        "acme_account_key",
    ),
    (
        "iso/crates/azctl/src/token_native.rs",
        "Opts",
        "challenge_token",
    ),
    // the providers' settings map: its secret keys sit among public values (SECRET27 leftover)
    (
        "iso/crates/azctl/src/token_native.rs",
        "Opts",
        "provider_env",
    ),
    ("iso/crates/azctl/src/ctl/alerts.rs", "Channels", "discord"),
    ("iso/crates/azctl/src/ctl/alerts.rs", "Channels", "webhook"),
    ("iso/crates/azctl/src/ctl/alerts.rs", "Channels", "ping"),
    ("iso/crates/azctl/src/ctl/providers.rs", "Creds", "basic"),
    ("iso/crates/azctl/src/ctl/providers.rs", "Creds", "bearer"),
    ("iso/crates/azctl/src/ctl/providers.rs", "Creds", "header"),
    (
        "iso/crates/azctl/src/ctl/providers/adapter.rs",
        "Rescue",
        "password",
    ),
    (
        "iso/crates/azctl/src/ctl/servers.rs",
        "AddSpec",
        "ipmi_password",
    ),
    (
        "iso/crates/azctl/src/ctl/mod.rs",
        "OverflowCmd::Up",
        "secret_key",
    ),
    (
        "iso/crates/azctl/src/ctl/mod.rs",
        "ServerCmd::Add",
        "ipmi_password",
    ),
    (
        "iso/crates/azctl/src/ctl/mod.rs",
        "BlockCmd::RemoteSet",
        "secret_key",
    ),
    ("iso/crates/azctl/src/ctl/mod.rs", "NodeCmd::Add", "token"),
    ("iso/crates/azctl/src/ctl/mod.rs", "NodeAdd", "token"),
    (
        "iso/crates/azctl/src/ctl/overflow.rs",
        "UpOpts",
        "secret_key",
    ),
    (
        "iso/crates/azctl/src/ctl/overflow.rs",
        "Remote",
        "secret_key",
    ),
    (
        "iso/crates/azctl/src/ctl/devworkers.rs",
        "Inputs",
        "control_token",
    ),
    (
        "iso/crates/azctl/src/ctl/devworkers.rs",
        "Inputs",
        "token_master",
    ),
    (
        "iso/crates/azctl/src/ctl/devworkers.rs",
        "Inputs",
        "issuer_keys",
    ),
    (
        "iso/crates/azctl/src/ctl/devworkers.rs",
        "Inputs",
        "webhook_secret",
    ),
    ("iso/crates/azctl/src/ctl/devworkers.rs", "Inputs", "cash"),
    ("iso/crates/azctl/src/ctl/devworkers.rs", "Inputs", "acme"),
    (
        "iso/crates/azctl/src/ctl/devworkers.rs",
        "Inputs",
        "apps_db_token",
    ),
    ("iso/crates/azctl/src/ctl/dev.rs", "DevNode", "admin_token"),
    (
        "iso/crates/azctl/src/ctl/dev.rs",
        "DevNode",
        "admin_token_next",
    ),
    (
        "iso/crates/azctl/src/ctl/devenv.rs",
        "DevDrive",
        "secret_access_key",
    ),
    (
        "iso/crates/azctl/src/ctl/devenv.rs",
        "DevDrive",
        "drive_token",
    ),
    ("iso/crates/azctl/src/ctl/github.rs", "GitHub", "token"),
    (
        "iso/crates/azctl/src/ctl/approvers.rs",
        "Cosign",
        "passphrase",
    ),
    (
        "iso/crates/azctl/src/ctl/relkey.rs",
        "NewOpts",
        "passphrases",
    ),
    ("iso/crates/azctl/src/ctl/acme.rs", "Issued", "key_pem"),
    (
        "iso/crates/azctl/src/ctl/ops.rs",
        "ReportDetail",
        "link_key",
    ),
    (
        "iso/crates/azctl/src/ctl/testing/isolation.rs",
        "Drive",
        "token",
    ),
    (
        "iso/crates/azctl/src/ctl/testing/purchase.rs",
        "Purchase",
        "secret",
    ),
    ("apps/azctl/src/model.rs", "TestDrive", "secret_access_key"),
    ("apps/azctl/src/model.rs", "TestDrive", "drive_token"),
];

/// `src` with its comments, string literals and char literals blanked (newlines kept), so braces
/// and colons in them count for nothing and byte offsets stay the source's.
fn clean(src: &[u8]) -> String {
    let mut b = src.to_vec();
    let n = b.len();
    let blank = |b: &mut Vec<u8>, a: usize, z: usize| {
        for c in b.iter_mut().take(z.min(n)).skip(a) {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut i = 0;
    while i < n {
        let c = b[i];
        let next = b.get(i + 1).copied().unwrap_or(0);
        if c == b'/' && next == b'/' {
            let mut j = i;
            while j < n && b[j] != b'\n' {
                j += 1;
            }
            blank(&mut b, i, j);
            i = j;
            continue;
        }
        if c == b'/' && next == b'*' {
            let (mut depth, mut j) = (1, i + 2);
            while j < n && depth > 0 {
                if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                    depth += 1;
                    j += 2;
                } else if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            blank(&mut b, i, j);
            i = j;
            continue;
        }
        // raw strings: r"..", r#".."#, br#".."#
        if (c == b'r' || c == b'b') && (i == 0 || !ident(b[i - 1])) {
            let mut j = i;
            if b[j] == b'b' && next == b'r' {
                j += 1;
            }
            if b[j] == b'r' {
                let mut k = j + 1;
                let mut hashes = 0;
                while k < n && b[k] == b'#' {
                    hashes += 1;
                    k += 1;
                }
                if k < n && b[k] == b'"' {
                    let mut end = vec![b'"'];
                    end.extend(std::iter::repeat_n(b'#', hashes));
                    let z = b[k + 1..]
                        .windows(end.len())
                        .position(|w| w == end.as_slice())
                        .map_or(n, |p| k + 1 + p + end.len());
                    blank(&mut b, i, z);
                    i = z;
                    continue;
                }
            }
        }
        if c == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            blank(&mut b, i, j + 1);
            i = j + 1;
            continue;
        }
        if c == b'\'' {
            if next == b'\\' {
                let mut j = i + 2;
                while j < n && b[j] != b'\'' {
                    j += 1;
                }
                blank(&mut b, i, j + 1);
                i = j + 1;
                continue;
            }
            // one character (of any length in UTF-8) and a quote: a char literal; else a lifetime
            let mut k = i + 2;
            while k < n && (b[k] & 0xC0) == 0x80 {
                k += 1;
            }
            if i + 1 < n && k < n && b[k] == b'\'' {
                blank(&mut b, i, k + 1);
                i = k + 1;
                continue;
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&b).into_owned()
}

/// `s` with its attributes (`#[..]`) blanked.
fn strip_attrs(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' && b.get(i + 1) == Some(&b'[') {
            let (mut depth, mut j) = (0i32, i + 1);
            while j < b.len() {
                match b[j] {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            out.push_str(&" ".repeat(j + 1 - i));
            i = j + 1;
            continue;
        }
        // the cleaned text is ASCII where it matters; keep any other byte's character whole
        let ch = s[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `s` split at its commas outside `<>`, `()` and `[]` (a `->` closes nothing): each part with
/// its offset.
fn split_top(s: &str) -> Vec<(usize, &str)> {
    let b = s.as_bytes();
    let (mut parts, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, c) in b.iter().enumerate() {
        match c {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if !(i > 0 && b[i - 1] == b'-') => depth -= 1,
            b')' | b']' => depth -= 1,
            b',' if depth == 0 => {
                parts.push((start, &s[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push((start, &s[start..]));
    parts
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `pub(crate) name: Type` as `(name, type)` (the type's white space made single).
fn field(part: &str) -> Option<(String, String)> {
    let mut p = part.trim();
    if let Some(rest) = p.strip_prefix("pub") {
        if rest.starts_with(|c: char| c.is_whitespace() || c == '(') {
            p = rest.trim_start();
            if p.starts_with('(') {
                p = p[p.find(')')? + 1..].trim_start();
            }
        }
    }
    let p = p.strip_prefix("r#").unwrap_or(p);
    let name_len = p.find(|c: char| !is_ident(c)).unwrap_or(p.len());
    let name = &p[..name_len];
    if name.is_empty() || !name.starts_with(is_ident_start) {
        return None;
    }
    let rest = p[name_len..].trim_start();
    let ty = rest.strip_prefix(':')?;
    if ty.starts_with(':') {
        return None;
    }
    let ty = ty.split_whitespace().collect::<Vec<_>>().join(" ");
    (!ty.is_empty()).then(|| (name.to_string(), ty))
}

/// Whether `h` names `kw` followed by an identifier (`pub struct Config<T>`).
fn declares(h: &str, kw: &str) -> bool {
    let mut from = 0;
    while let Some(p) = h[from..].find(kw) {
        let at = from + p;
        let before_ok = at == 0 || !h[..at].ends_with(is_ident);
        let after = &h[at + kw.len()..];
        if before_ok
            && after.starts_with(char::is_whitespace)
            && after.trim_start().starts_with(is_ident_start)
        {
            return true;
        }
        from = at + kw.len();
    }
    false
}

/// The module `h` ends with declaring (`#[cfg(test)] mod tests`): its name.
fn mod_name(h: &str) -> Option<&str> {
    let t = h.trim_end();
    let start = t.rfind(|c: char| !is_ident(c)).map_or(0, |i| i + 1);
    let name = &t[start..];
    let before = t[..start].trim_end();
    (!name.is_empty() && before.ends_with("mod") && {
        let kw_at = before.len() - 3;
        kw_at == 0 || !before[..kw_at].ends_with(is_ident)
    })
    .then_some(name)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Struct,
    Enum,
    Variant,
    Test,
    Other,
}

/// One field: its line, its struct (`Enum::Variant` for a variant's), its name and type.
struct Field {
    line: usize,
    owner: String,
    /// Whether its struct (or the enum of its variant) derives `Debug`.
    debug: bool,
    /// Whether its struct (or the enum of its variant) derives `Debug` or `Serialize`: what it
    /// holds can be printed or sent.
    shown: bool,
    name: String,
    ty: String,
}

/// Whether `header` (an item's attributes and declaration, cleaned) derives `Debug`.
fn derives_debug(header: &str) -> bool {
    derives(header, "Debug")
}

/// Whether `header` (an item's attributes and declaration, cleaned) derives `name`.
fn derives(header: &str, name: &str) -> bool {
    let mut from = 0;
    while let Some(p) = header[from..].find("derive(") {
        let open = from + p + "derive(".len();
        let mut depth = 1;
        let mut end = header.len();
        for (k, c) in header[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + k;
                        break;
                    }
                }
                _ => {}
            }
        }
        if mentions(&header[open..end], name) {
            return true;
        }
        from = end;
    }
    false
}

/// Whether `ty` names `name` as a whole identifier (or path tail: `x25519::Identity`).
fn mentions(ty: &str, name: &str) -> bool {
    let mut from = 0;
    while let Some(p) = ty[from..].find(name) {
        let at = from + p;
        let before = ty[..at].chars().next_back();
        let after = ty[at + name.len()..].chars().next();
        if !before.is_some_and(is_ident) && !after.is_some_and(is_ident) {
            return true;
        }
        from = at + name.len();
    }
    false
}

/// The identifier after `kw` in `h` (`pub struct Config<T>` -> `Config`).
fn declared(h: &str, kw: &str) -> String {
    let mut from = 0;
    while let Some(p) = h[from..].find(kw) {
        let at = from + p;
        let after = &h[at + kw.len()..];
        if (at == 0 || !h[..at].ends_with(is_ident)) && after.starts_with(char::is_whitespace) {
            let t = after.trim_start();
            let end = t.find(|c: char| !is_ident(c)).unwrap_or(t.len());
            if end > 0 {
                return t[..end].to_string();
            }
        }
        from = at + kw.len();
    }
    String::new()
}

/// Every struct and struct-like variant field of `text` (cleaned) outside test modules; the
/// files of its `#[cfg(test)] mod x;` go into `skip`. `orig` is the source (for `#[path]`).
fn fields_of(path: &Path, text: &str, orig: &str, skip: &mut Vec<PathBuf>) -> Vec<Field> {
    let mut out = Vec::new();
    let mut stack: Vec<(Kind, usize, String, bool, bool)> = Vec::new();
    let mut last = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' => {
                let header = &text[last..i];
                let h = strip_attrs(header);
                let h = h.trim();
                let parent = stack.last().map(|(k, _, _, _, _)| *k);
                let parent_owner = stack
                    .last()
                    .map(|(_, _, o, _, _)| o.clone())
                    .unwrap_or_default();
                let parent_debug = stack.last().is_some_and(|(_, _, _, d, _)| *d);
                let parent_shown = stack.last().is_some_and(|(_, _, _, _, w)| *w);
                let test_attr = header.replace(' ', "").contains("cfg(test)");
                let last_segment = h.rsplit(',').next().unwrap_or("").trim();
                let (kind, owner) =
                    if parent == Some(Kind::Test) || (test_attr && mod_name(h).is_some()) {
                        (Kind::Test, String::new())
                    } else if declares(h, "struct") {
                        (Kind::Struct, declared(h, "struct"))
                    } else if declares(h, "enum") {
                        (Kind::Enum, declared(h, "enum"))
                    } else if parent == Some(Kind::Enum)
                        && last_segment.starts_with(|c: char| c.is_ascii_uppercase())
                        && last_segment.chars().all(is_ident)
                    {
                        (Kind::Variant, format!("{parent_owner}::{last_segment}"))
                    } else {
                        (Kind::Other, String::new())
                    };
                let debug = match kind {
                    Kind::Struct | Kind::Enum => derives_debug(header),
                    Kind::Variant => parent_debug,
                    Kind::Test | Kind::Other => false,
                };
                let shown = match kind {
                    Kind::Struct | Kind::Enum => debug || derives(header, "Serialize"),
                    Kind::Variant => parent_shown,
                    Kind::Test | Kind::Other => false,
                };
                stack.push((kind, i + 1, owner, debug, shown));
                last = i + 1;
            }
            '}' => {
                if let Some((kind, start, owner, debug, shown)) = stack.pop() {
                    if matches!(kind, Kind::Struct | Kind::Variant) {
                        let body = strip_attrs(&text[start..i]);
                        for (off, part) in split_top(&body) {
                            if let Some((name, ty)) = field(part) {
                                let lead = part.len() - part.trim_start().len();
                                let at = start + off + lead;
                                let line = text[..at].matches('\n').count() + 1;
                                out.push(Field {
                                    line,
                                    owner: owner.clone(),
                                    debug,
                                    shown,
                                    name,
                                    ty,
                                });
                            }
                        }
                    }
                }
                last = i + 1;
            }
            ';' => {
                let header = &text[last..i];
                let h = strip_attrs(header);
                if let Some(name) = mod_name(h.trim()) {
                    if header.replace(' ', "").contains("cfg(test)") {
                        let dir = path.parent().unwrap_or(Path::new("."));
                        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        let base = if matches!(stem, "mod" | "lib" | "main") {
                            dir.to_path_buf()
                        } else {
                            dir.join(stem)
                        };
                        let given = orig.get(last..i).and_then(|a| {
                            let at = a.find("path")?;
                            let q = a[at..].find('"')? + at + 1;
                            let e = a[q..].find('"')? + q;
                            Some(a[q..e].to_string())
                        });
                        match given {
                            Some(p) => skip.push(dir.join(p)),
                            None => {
                                skip.push(base.join(format!("{name}.rs")));
                                skip.push(base.join(name));
                            }
                        }
                    }
                }
                last = i + 1;
            }
            _ => {}
        }
    }
    out
}

/// A name that only looks like a secret's ([`NOT_SECRET_SUFFIXES`], [`NOT_SECRET_PREFIXES`]).
fn looks_public(name: &str) -> bool {
    NOT_SECRET_SUFFIXES.iter().any(|s| name.ends_with(s))
        || NOT_SECRET_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn secret_named(name: &str) -> bool {
    SECRET_WORDS.iter().any(|w| name.contains(w)) && !looks_public(name)
}

/// The type a field holds its values in: a map's value type, else the type itself.
fn held(ty: &str) -> &str {
    for m in ["BTreeMap<", "HashMap<"] {
        if let Some(i) = ty.find(m) {
            let inner = &ty[i + m.len()..];
            let mut depth = 0i32;
            for (k, c) in inner.char_indices() {
                match c {
                    '<' | '(' | '[' => depth += 1,
                    '>' | ')' | ']' => depth -= 1,
                    ',' if depth == 0 => return held(&inner[k + 1..]),
                    _ => {}
                }
            }
        }
    }
    ty
}

fn plain(ty: &str) -> bool {
    let ty = held(ty);
    !ty.contains("Secret<") && PLAIN.iter().any(|p| ty.contains(p))
}

/// `ty` without its lifetimes (`&'a str` -> `&str`).
fn unlifetimed(ty: &str) -> String {
    let mut out = String::new();
    let mut chars = ty.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' && chars.peek().is_some_and(|c| is_ident_start(*c)) {
            while chars.peek().is_some_and(|c| is_ident(*c)) {
                chars.next();
            }
            while chars.peek() == Some(&' ') {
                chars.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Whether `f` holds a value in a plain type where it can be shown: an owned [`PLAIN`] type
/// anywhere, a [`BORROWED`] one in a struct that derives `Debug` or `Serialize`.
fn plain_field(f: &Field) -> bool {
    let ty = unlifetimed(held(&f.ty));
    plain(&f.ty) || (f.shown && !ty.contains("Secret<") && BORROWED.iter().any(|b| ty.contains(b)))
}

/// A key: `key` held as bytes, or `*_key` held in any plain type (TESTREVIEW27
/// secret_gate_tests.rs:232: a `*_key: String` was not flagged).
fn raw_key(name: &str, ty: &str) -> bool {
    let ty = held(ty);
    !looks_public(name)
        && !ty.contains("Secret<")
        && ((name == "key" && (ty.contains("[u8;") || ty.contains("Vec<u8>")))
            || (name.ends_with("_key") && !PUBLIC_KEY_NAMES.contains(&name)))
}

/// The key types `f` holds where a derived `Debug` prints them: a [`KEY_TYPES`] type, not under a
/// `Secret`, not one of the [`REDACTING_TYPES`], in a struct that derives `Debug`.
fn leaky_key_types(f: &Field) -> Vec<&'static str> {
    if !f.debug || f.ty.contains("Secret<") {
        return Vec::new();
    }
    KEY_TYPES
        .iter()
        .copied()
        .filter(|k| mentions(&f.ty, k))
        .filter(|k| !REDACTING_TYPES.iter().any(|(t, _, _)| t == k))
        .collect()
}

/// Whether `f` holds a secret in a plain type.
fn flagged(f: &Field) -> bool {
    plain_field(f) && (secret_named(&f.name) || raw_key(&f.name, &f.ty))
}

/// The fields of `code` (a file as [`gate::code`] gives it: test items and comments blanked).
fn fields_in(path: &Path, code: &str, source: &str) -> Vec<Field> {
    let mut skip = Vec::new();
    fields_of(path, &clean(code.as_bytes()), source, &mut skip)
}

/// What the scan read.
struct Scan {
    /// `(file, line, struct, field, type)` of every field that holds a secret in a plain type.
    found: Vec<(String, usize, String, String, String)>,
    /// `(file, line, struct, field, key types)` of every field whose key type a derived `Debug`
    /// prints.
    leaky: Vec<(String, usize, String, String, Vec<&'static str>)>,
    /// `(file, struct, field, type)` of every field read.
    seen: Vec<(String, String, String, String)>,
    /// The compiled files read under each of [`ROOTS`].
    files: Vec<usize>,
    /// The cleaned text of every file read, by its path from the repository root.
    texts: Vec<(String, String)>,
}

fn scan(_repo: &Path) -> Scan {
    let (mut found, mut leaky, mut seen) = (Vec::new(), Vec::new(), Vec::new());
    let (mut per_root, mut texts) = (Vec::new(), Vec::new());
    for r in ROOTS {
        let files = gate::files(std::slice::from_ref(r));
        per_root.push(files.len());
        for f in files {
            for field in fields_in(&f.path, &f.text, &f.source) {
                if flagged(&field) {
                    found.push((
                        f.rel.clone(),
                        field.line,
                        field.owner.clone(),
                        field.name.clone(),
                        field.ty.clone(),
                    ));
                }
                let keys = leaky_key_types(&field);
                if !keys.is_empty() {
                    leaky.push((
                        f.rel.clone(),
                        field.line,
                        field.owner.clone(),
                        field.name.clone(),
                        keys,
                    ));
                }
                seen.push((f.rel.clone(), field.owner, field.name, field.ty));
            }
            texts.push((f.rel, clean(f.text.as_bytes())));
        }
    }
    Scan {
        found,
        leaky,
        seen,
        files: per_root,
        texts,
    }
}

/// The rule's needles, each with its own cases: one per secret word (a `String` field so named is
/// found, the same field in a `Secret` is not) and one per plain type (a token field of that type
/// is found, in a `Secret` it is not).
fn needles() -> Vec<Needle> {
    let flagged_lines = |code: &str, hit: &dyn Fn(&Field) -> bool| -> Vec<usize> {
        fields_in(Path::new("planted.rs"), code, code)
            .into_iter()
            .filter(|f| flagged(f) && hit(f))
            .map(|f| f.line)
            .collect()
    };
    let mut out = Vec::new();
    for w in SECRET_WORDS {
        let word = w.to_string();
        out.push(Needle::spanning(
            &format!("a secret named {w}"),
            move |code| flagged_lines(code, &|f: &Field| f.name.contains(word.as_str())),
            &[format!("struct Planted {{\n    pub {w}: String,\n}}")],
            &[format!(
                "struct Planted {{\n    pub {w}: azlin_proto::Secret<String>,\n}}"
            )],
        ));
    }
    let types = [
        "Option<String>",
        "Vec<u8>",
        "[u8; 32]",
        "Box<str>",
        "zeroize::Zeroizing<String>",
    ];
    assert_eq!(types.len(), PLAIN.len(), "one planted type per plain type");
    for (plain_ty, ty) in PLAIN.iter().zip(types) {
        let p = plain_ty.to_string();
        out.push(Needle::spanning(
            &format!("a secret held in {plain_ty}"),
            move |code| flagged_lines(code, &|f: &Field| held(&f.ty).contains(p.as_str())),
            &[format!("struct Planted {{\n    pub api_token: {ty},\n}}")],
            &[format!(
                "struct Planted {{\n    pub api_token: azlin_proto::Secret<{ty}>,\n}}"
            )],
        ));
    }
    out
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The gate: no field holds a secret in a plain type, outside [`NOT_SECRETS`]; the bypass count is
/// 0; every exception still names a field that exists.
#[test]
fn rf10_no_field_holds_a_secret_outside_a_secret() {
    let repo = repo_root();
    let Scan { found, seen, .. } = scan(&repo);
    // the scan observed the code: thousands of fields, and node.toml's control token as a Secret
    assert!(seen.len() > 2_000, "only {} fields read", seen.len());
    assert!(
        seen.iter()
            .any(|(f, o, n, t)| f.ends_with("azlin-proto/src/node_toml.rs")
                && o == "NodeToml"
                && n == "control_token"
                && t.contains("Secret<")),
        "node.toml's control token not read as a Secret"
    );
    let mut used = vec![0usize; NOT_SECRETS.len()];
    let left: Vec<String> = found
        .iter()
        .filter(|(file, _, owner, name, _)| {
            match NOT_SECRETS
                .iter()
                .position(|(f, o, n, _)| f == file && o == owner && n == name)
            {
                Some(i) => {
                    used[i] += 1;
                    false
                }
                None => true,
            }
        })
        .map(|(file, line, owner, name, ty)| format!("{file}:{line}: {owner}.{name}: {ty}"))
        .collect();
    assert!(
        left.is_empty(),
        "secrets held in plain types (make each an azlin_proto::Secret, ARCH27 RF10):\n{}",
        left.join("\n")
    );
    // each exception excuses exactly one field: a second one of the same name in the same struct
    // (a `#[cfg]` twin) is listed on its own, and a stale one fails
    let stale: Vec<(&(&str, &str, &str, &str), usize)> = NOT_SECRETS
        .iter()
        .zip(used.iter().copied())
        .filter(|(_, u)| *u != 1)
        .collect();
    assert!(
        stale.is_empty(),
        "NOT_SECRETS entries that excuse no field (it no longer reads like a secret's) or more than one: {stale:?}"
    );
    assert_eq!(BYPASSES.len(), 0, "the bypass count: {BYPASSES:?}");
}

/// TESTREVIEW27 report 4: the secrets whose names do not say so (an alert hook's URL, a provider
/// call's bearer, a login, an off-site key) stay `Secret`s: each listed field is found in its file
/// and struct, and its type is a `Secret`.
#[test]
fn rf10_every_listed_secret_field_is_a_secret() {
    let Scan { seen, .. } = scan(&repo_root());
    let missing: Vec<String> = MUST_BE_SECRET
        .iter()
        .filter(|(file, owner, name)| {
            !seen.iter().any(|(f, o, n, t)| {
                // azlin-pair depends on no crate of ours: its `Secret32` is wiped and shows nothing
                let secret = t.contains("Secret<") || t.trim() == "Secret32";
                f == file && o == owner && n == name && secret
            })
        })
        .map(|(file, owner, name)| format!("{file}: {owner}.{name}"))
        .collect();
    assert!(
        missing.is_empty(),
        "not a Secret any more, or moved (follow it in MUST_BE_SECRET):\n{}",
        missing.join("\n")
    );
    // the list itself holds: no entry twice, each one a field the parser reads
    let mut sorted: Vec<_> = MUST_BE_SECRET.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), MUST_BE_SECRET.len(), "an entry twice");
}

/// The gate's rules on made-up fields: ONE planted field per secret word and per plain type is
/// found, and nothing in a `Secret`, a name that only looks like a secret's, a public key, a test
/// module, a tuple variant, a doc comment, a string or a char literal.
#[test]
fn rf10_the_gate_finds_each_word_and_each_plain_type_and_nothing_else() {
    let mut src = String::from("pub struct Planted<T: Clone> {\n");
    // one field per word, each a String
    for w in SECRET_WORDS {
        src.push_str(&format!("    pub {w}: String,\n"));
    }
    // one field per plain type, each named for a token
    let types = [
        "Option<String>",
        "Vec<u8>",
        "[u8; 32]",
        "Box<str>",
        "zeroize::Zeroizing<String>",
    ];
    for (i, ty) in types.iter().enumerate() {
        src.push_str(&format!("    pub(crate) api_token_{i}: {ty},\n"));
    }
    assert_eq!(types.len(), PLAIN.len(), "one planted type per plain type");
    // a raw key by its bytes, and a `*_key` as text
    src.push_str("    master_key: [u8; 32],\n");
    src.push_str("    shared_key: String,\n");
    // nothing of these
    src.push_str(concat!(
        "    /// a \"{\" in a doc and a '{' char: `fn x() { }`\n",
        "    pub fine: azlin_proto::Secret<String>,\n",
        "    pub also_fine: Option<azlin_proto::Secret<Vec<u8>>>,\n",
        "    #[serde(default = \"nothing\")]\n",
        "    pub token_url: String,\n",
        "    pub object_key: String,\n",
        "    pub admin_token_sha256: String,\n",
        "    pub secret_sealed: Option<String>,\n",
        "    pub public_key: Vec<u8>,\n",
        "    pub label: &'static str,\n",
        "    pub cb: fn(&str) -> Option<String>,\n",
        "    issuer_keys_parsed: std::collections::BTreeMap<String, Issuer>,\n",
        "}\n",
        "#[derive(Debug, Clone)]\n",
        "pub struct Shown<'a> { pub api_token: &'a str, pub hook: Option<&'a [u8]>, pub label: &'a str }\n",
        "#[derive(Clone, serde::Serialize)]\n",
        "pub struct Sent<'a> { pub bearer: Option<&'a str> }\n",
        "#[derive(Clone, Copy)]\n",
        "pub struct Hidden<'a> { pub secret_access_key: &'a str }\n",
        "pub enum Surface {\n",
        "    Unit,\n",
        "    Tuple(String),\n",
        "    Fields { client_secret: Option<String>, page: String },\n",
        "}\n",
        "#[cfg(test)]\n",
        "mod tests {\n",
        "    struct Fake { password: String }\n",
        "}\n",
        "fn f() { let s = \"struct X { token: String }\"; let c = '}'; let r = r#\"{ seed: String }\"#; }\n",
    ));
    let mut skip = Vec::new();
    let text = clean(src.as_bytes());
    let fields = fields_of(Path::new("x/src/lib.rs"), &text, &src, &mut skip);
    let flagged: Vec<(String, String)> = fields
        .iter()
        .filter(|f| flagged(f))
        .map(|f| (f.owner.clone(), f.name.clone()))
        .collect();
    let mut want: Vec<(String, String)> = SECRET_WORDS
        .iter()
        .map(|w| ("Planted".to_string(), w.to_string()))
        .collect();
    want.extend((0..types.len()).map(|i| ("Planted".to_string(), format!("api_token_{i}"))));
    want.push(("Planted".into(), "master_key".into()));
    want.push(("Planted".into(), "shared_key".into()));
    want.push(("Shown".into(), "api_token".into()));
    want.push(("Sent".into(), "bearer".into()));
    want.push(("Surface::Fields".into(), "client_secret".into()));
    assert_eq!(flagged, want);
    // the fields read, by struct: none of the test module's, the tuple variant's or a literal's
    assert!(fields.iter().all(
        |f| ["Planted", "Shown", "Sent", "Hidden", "Surface::Fields"].contains(&f.owner.as_str())
    ));
    assert!(fields
        .iter()
        .any(|f| f.name == "fine" && f.ty.contains("Secret<")));
    // every field of the structs and the variant: the planted ones, the ten that are no
    // secret's, the borrowing structs' five, the variant's two; none of the test module's or a
    // literal's
    assert_eq!(
        fields.len(),
        SECRET_WORDS.len() + types.len() + 2 + 10 + 5 + 2,
        "{:?}",
        fields.iter().map(|f| &f.name).collect::<Vec<_>>()
    );
    // `#[cfg(test)] mod name;` and its `#[path]` are test files
    let src = "#[cfg(test)]\nmod scrub_tests;\n#[cfg(test)]\n#[path = \"t/x.rs\"]\nmod x;\npub mod real;\n";
    let mut skip = Vec::new();
    fields_of(
        Path::new("a/src/m.rs"),
        &clean(src.as_bytes()),
        src,
        &mut skip,
    );
    assert!(
        skip.contains(&PathBuf::from("a/src/m/scrub_tests.rs")),
        "{skip:?}"
    );
    assert!(skip.contains(&PathBuf::from("a/src/t/x.rs")), "{skip:?}");
    assert!(!skip.iter().any(|p| p.ends_with("real.rs")), "{skip:?}");
}

/// TESTREVIEW27 report 5: the scan's roots are asserted, so a crate, a Worker or the app that
/// drops out (moved, renamed, a new one not listed) fails the gate instead of passing unread.
#[test]
fn rf10_the_scan_reads_every_crate_worker_and_app() {
    let repo = repo_root();
    let s = scan(&repo);
    for (r, n) in ROOTS.iter().zip(&s.files) {
        assert!(
            *n >= r.min_files,
            "{}: {n} files read, at least {} expected",
            r.dir,
            r.min_files
        );
    }
    let total: usize = s.files.iter().sum();
    assert!(total >= 400, "only {total} files read");
    // every crate, Worker and app there is is a root
    let dirs = |at: &str| -> Vec<String> {
        let mut d: Vec<String> = std::fs::read_dir(repo.join(at))
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().join("Cargo.toml").is_file())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        d.sort();
        d
    };
    let listed = |prefix: &str, suffix: &str| -> Vec<String> {
        let mut l: Vec<String> = ROOTS
            .iter()
            .filter_map(|r| {
                r.dir
                    .strip_prefix(prefix)?
                    .strip_suffix(suffix)
                    .map(String::from)
            })
            .collect();
        l.sort();
        l
    };
    let crates = dirs("iso/crates");
    assert!(crates.len() >= 7, "{crates:?}");
    assert_eq!(
        crates,
        listed("iso/crates/", ""),
        "a crate the scan does not read"
    );
    let workers = dirs("iso/azworker");
    assert!(workers.len() >= 2, "{workers:?}");
    assert_eq!(
        workers,
        listed("iso/azworker/", "/src"),
        "a Worker the scan does not read"
    );
    // AzCtl is the one app of azul that links azctl and holds keys of the storage service
    assert!(dirs("apps").contains(&String::from("azctl")));
    assert_eq!(
        listed("apps/", "/src"),
        ["azctl"],
        "an app the scan does not read"
    );
}

/// TESTREVIEW27 report 5 (secrets whose role is not in their name): no field holds a key type in a
/// struct whose derived `Debug` would print it. Each redacting type says how, and the gate checks
/// it: a hand-written `Debug` is found in the sources, a derived one has its key in
/// [`MUST_BE_SECRET`].
#[test]
fn rf10_no_key_type_prints_in_a_derived_debug() {
    let s = scan(&repo_root());
    let left: Vec<String> = s
        .leaky
        .iter()
        .map(|(file, line, owner, name, keys)| format!("{file}:{line}: {owner}.{name}: {keys:?}"))
        .collect();
    assert!(
        left.is_empty(),
        "key material a derived Debug prints (hold it in a Secret, or give the struct a redacting Debug):\n{}",
        left.join("\n")
    );
    // the scan saw key types in Debug structs at all (node.toml's seed, the drive credentials)
    assert!(s.seen.iter().any(|(f, o, n, t)| f.ends_with("node_toml.rs")
        && o == "NodeToml"
        && n == "seed"
        && t == "Seed"));
    for (ty, how, why) in REDACTING_TYPES {
        assert!(KEY_TYPES.contains(ty), "{ty} is no key type");
        match how {
            Redacts::Upstream => assert!(!why.is_empty()),
            Redacts::HandWritten => assert!(
                s.texts
                    .iter()
                    .any(|(_, t)| t.contains(&format!("Debug for {ty} {{"))),
                "{ty}: no hand-written Debug found ({why})"
            ),
            Redacts::SecretFields => assert!(
                MUST_BE_SECRET.iter().any(|(_, owner, _)| owner == ty),
                "{ty}: no field of it in MUST_BE_SECRET ({why})"
            ),
        }
    }
}

/// The type rule on made-up structs: a `Zeroizing` share, a raw `SecretKey` and a variant's
/// `StaticSecret` under a derived `Debug` are found, whatever their names; a redacting key type,
/// a `Secret`, and the same `Zeroizing` in a struct without a derived `Debug` are not.
#[test]
fn rf10_the_type_rule_finds_key_material_a_derived_debug_prints() {
    let src = concat!(
        "#[derive(Debug, Clone)]\n",
        "pub struct Printed {\n",
        "    pub share_c: zeroize::Zeroizing<String>,\n",
        "    sk: crypto_box::SecretKey,\n",
        "    pub signer: ed25519_dalek::SigningKey,\n",
        "    pub seed: Seed,\n",
        "    pub wrapped: azlin_proto::Secret<Vec<u8>>,\n",
        "    pub label: String,\n",
        "}\n",
        "#[derive(Clone, Default)]\n",
        "pub struct NotPrinted {\n",
        "    pub share_c: zeroize::Zeroizing<String>,\n",
        "}\n",
        "#[derive(Debug)]\n",
        "pub enum Exchange {\n",
        "    Done,\n",
        "    Pair { ours: x25519_dalek::StaticSecret, peer: [u8; 32] },\n",
        "}\n",
        "#[cfg(test)]\n",
        "mod tests {\n",
        "    #[derive(Debug)]\n",
        "    struct Fake { k: zeroize::Zeroizing<String> }\n",
        "}\n",
    );
    let mut skip = Vec::new();
    let text = clean(src.as_bytes());
    let fields = fields_of(Path::new("x/src/lib.rs"), &text, src, &mut skip);
    let leaky: Vec<(String, String, Vec<&str>)> = fields
        .iter()
        .map(|f| (f.owner.clone(), f.name.clone(), leaky_key_types(f)))
        .filter(|(_, _, k)| !k.is_empty())
        .collect();
    assert_eq!(
        leaky,
        [
            (
                "Printed".to_string(),
                "share_c".to_string(),
                vec!["Zeroizing"]
            ),
            ("Printed".to_string(), "sk".to_string(), vec!["SecretKey"]),
            (
                "Exchange::Pair".to_string(),
                "ours".to_string(),
                vec!["StaticSecret"]
            ),
        ]
    );
    // the derives were read: Printed and Exchange's variant print, NotPrinted does not
    assert!(fields.iter().all(|f| f.debug == (f.owner != "NotPrinted")));
    // and the name rule, which knows none of these names, finds none of them
    assert!(!fields.iter().any(flagged));
    assert!(derives_debug(
        "#[derive(Clone, serde::Serialize, Debug)]\npub struct X "
    ));
    assert!(!derives_debug(
        "#[derive(Clone)]\n#[doc = DebugText]\npub struct X "
    ));
    assert!(mentions(
        "Option<age::x25519::Identity>",
        "x25519::Identity"
    ));
    assert!(!mentions("EcdsaKeyPair", "KeyPair"));
}

/// The coordinator's gate rules (ARCH27 RF12): every needle - each secret word, each plain type -
/// has its own cases, run through the shared gate's reading (found in code, not in a test module
/// or a comment; the same field in a `Secret` not found).
#[test]
fn rf10_every_secret_word_and_plain_type_has_its_own_cases() {
    let needles = needles();
    assert_eq!(needles.len(), SECRET_WORDS.len() + PLAIN.len());
    gate::self_test(&needles);
}
