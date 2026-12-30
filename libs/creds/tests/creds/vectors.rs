//! The golden vectors of the credential family (the brief's S9E-14, the credential and certificate
//! half): `tests/vectors/credential_cert_v1.json`, `tests/vectors/credential_v3.json` and
//! `tests/vectors/key_probe_v1.json`. They pin the
//! CANONICAL BYTES (the integer keys, the order, the shortest forms), the signing keys' secrets and the
//! signature sets, so that a change of the wire form is a red test and not a silent fork. INT-WIRE copies
//! them to azlin-contract's `fixtures/c4_*.json`. A post-quantum signature takes random bytes: the tests
//! take them from a seeded generator, so the same sets come out on every machine.
//!
//! The files are written only under `UPDATE_VECTORS=1` and never when `CI` is set; otherwise the test
//! compares the rows it computes with the file and fails with the first difference. A second test reads
//! the FILE alone, decodes every row through the crate's decoders and verifies every signature set with
//! the verifier of azlin-regbase, so a vector is checked by something that did not compute it.
//!
//! BEFORE NEW VALUES GO IN they are checked once by something that is no code of this repository. A value
//! that our code prints and that is copied into a file only shows that the code does today what it did
//! yesterday. `tests/vectors/by_hand.py` writes the bytes of one document of each kind down by hand, from
//! the table "the signed documents and the bytes a signature covers" of planning/tables.md, and OpenSSL
//! verifies its Ed25519 and its ML-DSA-87 signature. It needs Python and OpenSSL 3.5 or newer:
//!
//! ```text
//! env -u CI UPDATE_VECTORS=1 cargo test -p azlin-creds
//! python3 -I libs/creds/tests/vectors/by_hand.py --openssl /path/to/openssl
//! cargo test -p azlin-creds
//! ```
//!
//! The first command may report the two tests that only read the files as failed: the tests run side by
//! side, and these two can come before the others have written. The third command has to be green.
//!
//! `by_hand.py` has thirteen documents: the certificate, the credential of a device and of an app, the
//! assertion and what its holder signs for a connection, a room and a service, the entitlement for an
//! account and for whoever shows a secret, the probe of a key, and the refresh request of a device, of an
//! app and of somebody who comes back with his code.

use std::path::PathBuf;

use azlin_creds::{
    verify_credential_bytes, AppPerms, AppScope, Canonical, Certificate, Credential,
    CredentialClaims, KeyProbe, LinkRef, ProbedKey, Scope, Scopes, Signer, SsoClaim,
    CREDENTIAL_CERT_V1, CREDENTIAL_V3, KEY_PROBE_V1,
};
use azlin_regbase::{DocumentKey, SignatureSet, SmallText, SpaceId};

use crate::support::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub kind: String,
    pub context: String,
    pub hex: String,
    pub extra: String,
    pub expect: String,
}

impl Row {
    pub fn new(name: &str, kind: &str, context: &str, hex: &str, extra: &str, expect: &str) -> Row {
        Row {
            name: name.to_string(),
            kind: kind.to_string(),
            context: context.to_string(),
            hex: hex.to_string(),
            extra: extra.to_string(),
            expect: expect.to_string(),
        }
    }
}

pub fn vector_path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/vectors")
        .join(file)
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            other => panic!("vector files hold printable ASCII only, not {other:?}"),
        }
    }
    out.push('"');
    out
}

/// One object per line, so a diff shows one vector.
fn render_json(rows: &[Row]) -> String {
    let mut out = String::from("[\n");
    for (i, r) in rows.iter().enumerate() {
        out.push_str(&format!(
            "  {{\"name\": {}, \"valid\": true, \"kind\": {}, \"context\": {}, \"hex\": {}, \"extra\": {}, \"expect\": {}}}",
            json_str(&r.name),
            json_str(&r.kind),
            json_str(&r.context),
            json_str(&r.hex),
            json_str(&r.extra),
            json_str(&r.expect)
        ));
        out.push_str(if i + 1 < rows.len() { ",\n" } else { "\n" });
    }
    out.push_str("]\n");
    out
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|b| b.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) {
        self.ws();
        assert_eq!(
            self.s.get(self.i),
            Some(&c),
            "vector file: expected {:?} at byte {}",
            c as char,
            self.i
        );
        self.i += 1;
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn string(&mut self) -> String {
        self.eat(b'"');
        let mut out = String::new();
        loop {
            let b = *self.s.get(self.i).expect("unterminated string");
            self.i += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let e = *self.s.get(self.i).expect("unterminated escape");
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        other => panic!("vector file: bad escape {:?}", other as char),
                    }
                }
                _ => out.push(b as char),
            }
        }
        out
    }

    fn boolean(&mut self) -> bool {
        self.ws();
        for (word, value) in [("true", true), ("false", false)] {
            if self.s[self.i..].starts_with(word.as_bytes()) {
                self.i += word.len();
                return value;
            }
        }
        panic!("vector file: expected a boolean at byte {}", self.i)
    }

    fn object(&mut self) -> Row {
        self.eat(b'{');
        let mut row = Row::new("", "", "", "", "", "");
        loop {
            let key = self.string();
            self.eat(b':');
            match key.as_str() {
                "name" => row.name = self.string(),
                "valid" => assert!(self.boolean(), "every row of these files is a valid vector"),
                "kind" => row.kind = self.string(),
                "context" => row.context = self.string(),
                "hex" => row.hex = self.string(),
                "extra" => row.extra = self.string(),
                "expect" => row.expect = self.string(),
                other => panic!("vector file: unknown key {other:?}"),
            }
            if self.peek() == Some(b',') {
                self.i += 1;
            } else {
                break;
            }
        }
        self.eat(b'}');
        row
    }

    fn rows(&mut self) -> Vec<Row> {
        self.eat(b'[');
        let mut rows = Vec::new();
        loop {
            rows.push(self.object());
            if self.peek() == Some(b',') {
                self.i += 1;
            } else {
                break;
            }
        }
        self.eat(b']');
        rows
    }
}

pub fn parse_json(text: &str) -> Vec<Row> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    let rows = p.rows();
    p.ws();
    assert_eq!(p.i, text.len(), "vector file: trailing bytes");
    rows
}

/// Compares `computed` with the vector file, or writes it under `UPDATE_VECTORS=1` (never in CI).
pub fn check_or_update(file: &str, computed: &[Row]) {
    let path = vector_path(file);
    if std::env::var_os("UPDATE_VECTORS").is_some_and(|v| v == "1") {
        assert!(
            std::env::var_os("CI").is_none(),
            "UPDATE_VECTORS=1 refuses to write {file} when CI is set"
        );
        std::fs::create_dir_all(path.parent().expect("a parent folder")).expect("vectors folder");
        std::fs::write(&path, render_json(computed)).expect("write the vector file");
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!("{file} is missing or unreadable ({e}): UPDATE_VECTORS=1 writes it, never in CI")
    });
    let on_disk = parse_json(&text);
    assert_eq!(on_disk.len(), computed.len(), "{file}: the number of rows");
    for (disk, mine) in on_disk.iter().zip(computed) {
        assert_eq!(
            disk, mine,
            "{file}: row {} differs from what the crate computes",
            mine.name
        );
    }
}

/// The secret of key `n` as a row carries it: the suite, then the seeds of its algorithms.
pub fn secret_text(n: u8) -> String {
    format!("secret={}", to_hex(&secret_of(n)))
}

fn cert_rows() -> Vec<Row> {
    let f = fixture();
    let body = f.cert.canonical_bytes().expect("body");
    vec![
        Row::new(
            "cert_fixture_body",
            "cert_body",
            "azlin-credential-cert-v1",
            &to_hex(&body),
            &secret_text(1),
            &to_hex(f.cert.identity_sig.as_bytes()),
        ),
        Row::new(
            "cert_fixture_wire",
            "cert_wire",
            "",
            &to_hex(&f.cert.encode().expect("wire")),
            &secret_text(1),
            "ok",
        ),
    ]
}

/// The claims of an app principal's credential: scopes and an sso fact, no device.
fn app_claims() -> CredentialClaims {
    let scopes = Scopes::new(vec![
        Scope::App(AppScope {
            space: SpaceId::from_bytes([9; 16]),
            perms: AppPerms::READ.union(AppPerms::WRITE),
        }),
        Scope::LinkRead {
            link: LinkRef::from_bytes([1; 16]),
        },
    ])
    .expect("two scopes");
    let mut c = as_app(claims_of(grant()), scopes);
    c.sso = Some(SsoClaim {
        provider: SmallText::new("entra-contoso").expect("a provider"),
        auth_time: at(ISSUED - 60),
    });
    c
}

/// The claims of an app that does what its grants say.
fn app_itself_claims() -> CredentialClaims {
    let scopes = Scopes::new(vec![Scope::AppItself]).expect("one scope");
    as_app(claims_of(grant()), scopes)
}

/// The app's credential, the one of the row `credential_app_wire`.
pub fn app_credential() -> Credential {
    let f = fixture();
    signed_credential(&f.cred, &f.cert, app_claims())
}

fn credential_rows() -> Vec<Row> {
    let f = fixture();
    let mut rows = Vec::new();
    for (name, claims) in [
        ("credential_device", claims_of(grant())),
        ("credential_app", app_claims()),
        ("credential_app_itself", app_itself_claims()),
    ] {
        let credential = signed_credential(&f.cred, &f.cert, claims);
        rows.push(Row::new(
            &format!("{name}_payload"),
            "credential_payload",
            "azlin-credential-v3",
            &to_hex(credential.payload()),
            &secret_text(2),
            &to_hex(credential.signature().as_bytes()),
        ));
        rows.push(Row::new(
            &format!("{name}_wire"),
            "credential_wire",
            "",
            &to_hex(&credential.encode().expect("wire")),
            &format!("{} group=1 now={ISSUED}", secret_text(1)),
            "ok",
        ));
    }
    rows
}

/// The probe of the fixture's credential key.
fn probe_rows() -> Vec<Row> {
    let f = fixture();
    let probe = KeyProbe {
        of: ProbedKey::Credential,
        group: GROUP,
        epoch: EPOCH,
        key: f.cred.public().id(),
    };
    let body = probe.canonical_bytes().expect("body");
    vec![Row::new(
        "probe_credential_payload",
        "probe_payload",
        "azlin-key-probe-v1",
        &to_hex(&body),
        &secret_text(2),
        &to_hex(f.cred.over(&KEY_PROBE_V1, &body).as_bytes()),
    )]
}

#[test]
fn s9f_the_probe_vector_is_what_the_crate_computes() {
    check_or_update("key_probe_v1.json", &probe_rows());
}

#[test]
fn s9e_14_the_certificate_vectors_are_what_the_crate_computes() {
    check_or_update("credential_cert_v1.json", &cert_rows());
}

#[test]
fn s9e_14_the_credential_vectors_are_what_the_crate_computes() {
    check_or_update("credential_v3.json", &credential_rows());
}

/// Whether `expect` holds the signature set of the row's key over the row's bytes under `domain`.
pub fn row_holds(row: &Row, domain: &azlin_regbase::Domain) -> bool {
    let secret = row
        .extra
        .split_whitespace()
        .find_map(|part| part.strip_prefix("secret="))
        .expect("a secret in the row");
    let key = DocumentKey::from_secret(&from_hex(secret)).expect("a key");
    let set = SignatureSet::from_bytes(&from_hex(&row.expect)).expect("a signature set");
    holds(domain, &from_hex(&row.hex), key.public(), &set)
}

#[test]
fn s9e_14_the_vector_files_verify_without_the_code_that_wrote_them() {
    for file in [
        "credential_cert_v1.json",
        "credential_v3.json",
        "key_probe_v1.json",
    ] {
        let text = std::fs::read_to_string(vector_path(file)).unwrap_or_else(|e| {
            panic!("{file} is missing ({e}): UPDATE_VECTORS=1 writes it, never in CI")
        });
        let rows = parse_json(&text);
        assert!(!rows.is_empty());
        for row in rows {
            let bytes = from_hex(&row.hex);
            match row.kind.as_str() {
                "cert_body" | "credential_payload" | "probe_payload" => {
                    let domain = match row.context.as_str() {
                        "azlin-credential-cert-v1" => CREDENTIAL_CERT_V1,
                        "azlin-credential-v3" => CREDENTIAL_V3,
                        "azlin-key-probe-v1" => KEY_PROBE_V1,
                        other => panic!("{}: an unknown domain {other}", row.name),
                    };
                    assert!(
                        row_holds(&row, &domain),
                        "{}: the signature set over domain || 0x00 || bytes",
                        row.name
                    );
                    if row.kind == "credential_payload" {
                        let claims = CredentialClaims::decode_payload(&bytes).expect("claims");
                        assert_eq!(
                            claims.canonical_bytes().expect("again"),
                            bytes,
                            "{}",
                            row.name
                        );
                    }
                }
                "cert_wire" => {
                    let cert = Certificate::decode(&bytes).expect("a certificate");
                    assert_eq!(cert.encode().expect("again"), bytes, "{}", row.name);
                    let anchors = fixture_anchors(GROUP, 1, &[(0, None)]);
                    azlin_creds::verify_cert(&cert, &anchors).expect("verifies");
                }
                "credential_wire" => {
                    let credential = Credential::decode(&bytes).expect("a credential");
                    assert_eq!(credential.encode().expect("again"), bytes, "{}", row.name);
                    let anchors = fixture_anchors(GROUP, 1, &[(0, None)]);
                    let shown = match credential.claims().device {
                        Some(_) => shown(),
                        None => shown_app(),
                    };
                    verify_credential_bytes(
                        &bytes,
                        &shown,
                        &anchors,
                        &placement(),
                        now(ISSUED),
                        &azlin_creds::VerifyRules::default(),
                    )
                    .unwrap_or_else(|e| panic!("{}: {e}", row.name));
                }
                other => panic!("{}: an unknown kind {other}", row.name),
            }
        }
    }
}
