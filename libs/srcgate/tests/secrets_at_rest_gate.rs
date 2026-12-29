//! Gate: a secret goes to the disk through the keyring gate and nowhere else (owner's requirement of
//! 2026-12-21: "make sure we don't store anything important unencrypted, the keys must be in the keyring").
//!
//! Where a secret belongs: an entry of the keyring (`azul_storage::keyring`), or, for a private key that a
//! program looks for at a path, `azul_storage::key_file`, which keeps it in the keyring and leaves a reference
//! in the file. Three rules find code that goes another way:
//!
//! - `secret-written-by-hand`: one function takes the text of a secret out of its type (`.expose()`,
//!   `private_pem`, `to_secret_json()`, `to_keyring_secret()`, ...) and writes a file (`fs::write`, `File::create`,
//!   `write_private`, `write_file`, `durable::replace`, an open with `create_new`, ...). Each function that does is
//!   in the list with the reason why the file is right: ciphertext, a file the person asked for, a server without a
//!   keyring.
//! - `secret-type-that-prints`: a type named `Secret`, `SecretText` or `SecretString` that derives `Debug`,
//!   `Serialize` or `Display`, or implements `Display` or `Serialize`. Such a type ends up in a log or in a JSON file
//!   without anybody writing it there. (A `Debug` written by hand that shows no text is fine.)
//!
//! - `names-a-key-file`: a text that ends with `.key`. A program that keeps a private key at a path of its own names that
//!   path somewhere; each file that does is in the list with what is at the path.
//!
//! What it cannot see: a secret that is a plain `String` from the start, and one that is handed to another
//! function as text and written there. New code holds a secret in `azul_storage::secret::SecretText` (or in the
//! `Secret` of its crate), whose text comes out through `expose` only. Comments and test items are not read.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
];

const WRITTEN: &str = "secret-written-by-hand";
const PRINTS: &str = "secret-type-that-prints";
const NAMES: &str = "names-a-key-file";

/// What takes the text of a secret out of its type.
const TAKES_OUT: &[&str] = &[
    "expose",
    "private_pem",
    "to_secret_json",
    "to_keyring_secret",
    "to_secret",
    "secret_text",
    "to_private_pem",
];

/// Functions that write a file, by their own name.
const WRITERS: &[&str] = &[
    "write_private",
    "write_private_file",
    "write_file",
    "write_json",
    "write_atomic",
    "replace_cache",
    "replace_cache_private",
    "open_private",
    "create_new",
];

/// Functions that write a file, by the name of their module or type and their own.
const WRITERS_OF: &[(&str, &str)] = &[
    ("fs", "write"),
    ("File", "create"),
    ("durable", "replace"),
    ("durable", "publish"),
];

const SECRET_TYPES: &[&str] = &["Secret", "SecretText", "SecretString"];
const PRINTERS: &[&str] = &["Debug", "Display", "Serialize"];

fn ident(t: &[Located], i: usize) -> Option<&str> {
    t.get(i).and_then(|l| l.tok.ident())
}

fn punct(t: &[Located], i: usize, c: char) -> bool {
    t.get(i).is_some_and(|l| l.tok.is_punct(c))
}

fn writes(t: &[Located], i: usize) -> bool {
    let Some(name) = ident(t, i) else { return false };
    if !punct(t, i + 1, '(') || i > 0 && ident(t, i - 1) == Some("fn") {
        return false;
    }
    let of = (i >= 3 && punct(t, i - 1, ':') && punct(t, i - 2, ':')).then(|| ident(t, i - 3)).flatten();
    WRITERS.contains(&name) || WRITERS_OF.iter().any(|(module, own)| *own == name && of == Some(module))
}

/// The functions of `t`: the line of each and the tokens of its body.
fn bodies(t: &[Located]) -> Vec<(usize, std::ops::Range<usize>)> {
    let mut found = Vec::new();
    for i in 0..t.len() {
        if ident(t, i) != Some("fn") || ident(t, i + 1).is_none() {
            continue;
        }
        // the body: from the first `{` outside parentheses and brackets, unless a `;` ends the declaration first
        let (mut at, mut round) = (i + 2, 0_i32);
        while at < t.len() && !(round == 0 && (punct(t, at, '{') || punct(t, at, ';'))) {
            if punct(t, at, '(') || punct(t, at, '[') {
                round += 1;
            } else if punct(t, at, ')') || punct(t, at, ']') {
                round -= 1;
            }
            at += 1;
        }
        if !punct(t, at, '{') {
            continue;
        }
        let (start, mut depth) = (at, 0_i32);
        while at < t.len() {
            if punct(t, at, '{') {
                depth += 1;
            } else if punct(t, at, '}') {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            at += 1;
        }
        found.push((t[i].line, start..at.min(t.len())));
    }
    found
}

/// The lines of the functions that take a secret out of its type and write a file. A function inside another
/// one is looked at by itself.
fn written(t: &[Located]) -> Vec<usize> {
    let all = bodies(t);
    let mut found = Vec::new();
    for (line, body) in &all {
        let inner: Vec<_> = all.iter().filter(|(_, b)| b.start > body.start && b.end <= body.end).map(|(_, b)| b.clone()).collect();
        let own = || body.clone().filter(|k| !inner.iter().any(|b| b.contains(k)));
        let takes = own().any(|k| ident(t, k).is_some_and(|name| TAKES_OUT.contains(&name)));
        if takes && own().any(|k| writes(t, k)) {
            found.push(*line);
        }
    }
    found
}

/// The lines of the secret types that print or serialize themselves.
fn prints(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for i in 0..t.len() {
        if ident(t, i) == Some("struct") && ident(t, i + 1).is_some_and(|name| SECRET_TYPES.contains(&name)) {
            // back over `pub`, `(crate)` and the attributes to the end of the item before
            let mut back = i;
            while back > 0 && !punct(t, back - 1, ';') && !punct(t, back - 1, '}') && i - back < 200 {
                back -= 1;
            }
            let derives = (back..i).any(|k| ident(t, k) == Some("derive"));
            if derives && (back..i).any(|k| ident(t, k).is_some_and(|name| PRINTERS.contains(&name))) {
                found.push(t[i].line);
            }
        }
        let printer = ident(t, i).is_some_and(|name| name == "Display" || name == "Serialize");
        if printer && ident(t, i + 1) == Some("for") && ident(t, i + 2).is_some_and(|name| SECRET_TYPES.contains(&name)) {
            found.push(t[i].line);
        }
    }
    found
}

const ALLOWED: &[Allow] = &[
    // ---- secrets written by a function of the file ----
    Allow::rule("libs/storage/src/key_file.rs", WRITTEN, "create: the one place that writes a key in the clear, on a computer whose keyring answers Unavailable; the caller is told (`Kept::File`)"),
    Allow::rule("libs/room-core/src/identity.rs", WRITTEN, "load_or_create: the file of `--identity-file`, which the person names for an unattended machine; the apps keep the seed in the keyring"),
    Allow::rule("libs/workspace-core/src/ssh_keys.rs", WRITTEN, "generate_and_store: for the tests of a real server; the app calls generate_in_store, which writes no file"),
    Allow::rule("libs/workspace-core/src/ssh_agent.rs", WRITTEN, "PrivateAgent::start: writes the public line; the key goes to ssh-add on its standard input"),
    Allow::rule("apps/mail/src/bin/azmail_send.rs", WRITTEN, "`--dkim-generate FILE` of the test tool azmail-send: the person names the file"),
    Allow::rule("apps/drive-cli/src/tools/keys.rs", WRITTEN, "`azdrive keygen` makes a key file for a backup: it is what the person carries to the computer that restores"),
    // ---- files that name a key file ----
    Allow::rule("libs/azci/src/mesh/net/util.rs", NAMES, "node.key and owner.key: a reference to the keyring, or the key where custody.rs keeps it in a file; `azci status` says which"),
    Allow::rule("libs/azci/src/mesh/net/custody.rs", NAMES, "node.key: asks whether it is a reference"),
    Allow::rule("libs/azci/src/mesh/net/network.rs", NAMES, "the owner key of an ended network under its name: the same reference, renamed"),
    Allow::rule("libs/azci/src/cache_trust.rs", NAMES, "cache-sign.key: only `azci cache pool-key --create` on a CI machine makes it; every compiler process of a job reads it, where no person opens a keyring. `signer.key` is a field name"),
    Allow::rule("libs/azci/src/landlock.rs", NAMES, "finds the key files of a machine, writes none"),
    Allow::rule("libs/azci/src/engine_lock.rs", NAMES, "node.key: finds the key files of a machine, so that the engine of a step cannot open them"),
    Allow::rule("libs/sdt/src/path.rs", NAMES, "`*.key` as a person reads it: names of files that a website leaves out"),
    Allow::rule("libs/azci/src/cache_step.rs", NAMES, "names of files that are never cached"),
    Allow::rule("libs/azci/src/context_pack.rs", NAMES, "names of files that are never packed"),
    Allow::rule("libs/azci/src/offload.rs", NAMES, "names of files that are never sent"),
    Allow::rule("libs/azci/src/step_plan.rs", NAMES, "the output `key` of a cache step"),
    Allow::rule("libs/azproxy/src/home.rs", NAMES, "owner.key and control.key: the keyring has them, the file is for a computer without one (keychain.rs)"),
    Allow::rule("libs/azproxy/src/home_import.rs", NAMES, "owner.key and control.key of the command line on this computer: read into the keyring; the files stay until the person deletes them, and only what the keyring holds is deleted"),
    Allow::rule("libs/azproxy/src/numbers/key.rs", NAMES, "count.key: what the server turns addresses into numbers with, for one day; only in the service's folder under /run, which is memory, mode 0600"),
    Allow::rule("libs/azproxy/examples/sign_list.rs", NAMES, "trial.key: the throw-away key of a test bed, made in the folder the person names"),
    Allow::rule("libs/azproxy/src/store.rs", NAMES, "the server's own bridge and account keys: a server has no keyring; the unit's credentials or a file of the service user"),
    Allow::rule("libs/azproxy/src/acme.rs", NAMES, "the server's account key at the certificate authority"),
    Allow::rule("libs/azproxy/src/package/mod.rs", NAMES, "sqlkeys/HOST.key, the key of the handles of a site's SQL statements on the computer that packages: still in the clear, for lane R (go-live SECRETS.md)"),
    Allow::rule("libs/azproxy/src/package/htaccess.rs", NAMES, "a word the packager looks for in a site"),
    Allow::rule("libs/keyfind/src/lib.rs", NAMES, "names of files that a search for lost keys reads"),
    Allow::rule("libs/azproxy/src/relay/command.rs", NAMES, "bridge.key: asks whether this computer is a server"),
    Allow::rule("libs/azproxy/src/relay/remote.rs", NAMES, "bridge.key: asks whether this computer is a server"),
    Allow::rule("libs/storage/src/crypto/keys.rs", NAMES, "`.azlin/keys/` in the drive: the drive key sealed to the recovery code and the members"),
    Allow::rule("libs/storage/src/rotation.rs", NAMES, "`.azlin/keys/` in the drive: keys sealed to the members"),
    Allow::rule("libs/storage/src/crypto/device.rs", NAMES, "`.azlin/keys/` in the drive: keys sealed to the members and the recovery code"),
    Allow::rule("libs/storage/src/crypto/drops.rs", NAMES, "`.azlin/keys/` in the drive: the drop key sealed with the drive key"),
    Allow::rule("libs/storage/src/crypto/hybrid_drop.rs", NAMES, "`.azlin/keys/` in the drive: the drop key sealed with the drive key"),
    Allow::rule("libs/storage/src/meta/policy.rs", NAMES, "`.azlin/keys/` in the drive: a member's sealed key"),
    Allow::rule("libs/drop/src/handover.rs", NAMES, "`.azlin/keys/` in the drive: the drop key sealed with the drive key"),
    Allow::rule("libs/cloud-kit/src/sealing.rs", NAMES, "secrets.key: a reference to the entry of the keyring that seals the session's file (`azul_storage::key_file`)"),
    Allow::rule("libs/workspace-core/src/fleet_fake.rs", NAMES, "made-up paths of the stand-in for the servers; nothing is read or written"),
    Allow::rule("libs/mail-crypt/src/custody.rs", NAMES, "FINGERPRINT.key: an own OpenPGP key of AzMail, sealed (XChaCha20-Poly1305); the 32 bytes that open it are an entry of the keyring"),
    Allow::rule("apps/drive/src/page_deploy.rs", NAMES, "looks whether the command line's old owner.key is there, to say so"),
    Allow::rule("apps/drive/src/e2e/remote.rs", NAMES, "the simulated bucket of the scenarios keeps a long object name in a file of that ending"),
    Allow::rule("apps/workspace/src/ws_e2e.rs", NAMES, "made-up paths of a scene; nothing is read or written"),
    Allow::rule("apps/drive-cli/src/tools/keys.rs", NAMES, "`azdrive keygen` writes NAME.key where the person says"),
    Allow::rule("apps/drive-cli/src/tools/spec.rs", NAMES, "the examples of the help"),
    Allow::rule("libs/workspace-testbeds/src/bin/azworkspace-vmtest.rs", NAMES, "the throw-away key of a test server"),
    Allow::rule("libs/workspace-testbeds/src/bin/azworkspace-vmupgrade.rs", NAMES, "the throw-away key of a test server"),
    Allow::rule("libs/workspace-testbeds/src/bin/azworkspace-vmorders.rs", NAMES, "the throw-away owner key of a trial, in the trial's work folder"),
];

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            WRITTEN,
            written,
            &[
                "fn keep(p: &Path, key: &SecretText) { std::fs::write(p, key.expose()); }",
                "fn keep(p: &Path, pair: &KeyPair) { let text = pair.private_pem.clone(); write_private(p, text.as_bytes()); }",
                "fn keep(p: &Path, k: &Identity) -> io::Result<()> { durable::replace(p, k.to_secret_json().as_bytes(), Mode::Private) }",
                "fn keep(p: &Path, key: &Secret) { let mut f = OpenOptions::new().write(true).create_new(true).open(p)?; f.write_all(key.expose().as_bytes()) }",
            ],
            &[
                "fn keep(ring: &dyn KeyringStore, key: &SecretText) { ring.set(\"entry\", key.expose()); }",
                "fn note(p: &Path, name: &str) { std::fs::write(p, name); }",
                "fn a(key: &SecretText) -> usize { key.expose().len() } fn b(p: &Path) { fs::write(p, \"x\"); }",
                "fn keep(ring: &dyn KeyringStore, p: &Path, key: &SecretText) { key_file::create(ring, p, key, &check); }",
            ],
        ),
        Rule::new(
            NAMES,
            |t| azul_srcgate::strings(t, |text| text.len() < 200 && text.ends_with(".key")),
            &["let p = dir.join(\"session.key\");", "let p = format!(\"{name}-{id}.key\");"],
            &["let k = map.key;", "let p = dir.join(\"keys.json\");", "let e = \"the .key file is not there\";"],
        ),
        Rule::new(
            PRINTS,
            prints,
            &[
                "#[derive(Clone, Debug)] pub struct Secret(String);",
                "#[derive(serde::Serialize)] pub(crate) struct SecretText { text: String }",
                "impl std::fmt::Display for Secret { fn fmt(&self, f: &mut F) -> R { f.write_str(&self.0) } }",
                "impl serde::Serialize for SecretString { fn serialize<S>(&self, s: S) -> R { x } }",
            ],
            &[
                "#[derive(Clone, PartialEq, Eq)] pub struct Secret(String);",
                "impl std::fmt::Debug for Secret { fn fmt(&self, f: &mut F) -> R { f.write_str(\"Secret(..)\") } }",
                "#[derive(Debug)] pub struct SecretInfo { name: String }",
                "#[derive(Debug)] struct Other; pub struct Secret(String);",
            ],
        ),
    ]
}

#[test]
fn a_secret_reaches_the_disk_through_the_keyring_gate_only() {
    Gate {
        name: "a secret reaches the disk through the keyring gate only",
        roots: ROOTS,
        rules: rules(),
        budget: Budget(ALLOWED),
        orphans: Orphans::Ignore,
    }
    .run();
}
