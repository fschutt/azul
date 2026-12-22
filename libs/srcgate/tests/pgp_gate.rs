//! Gate: the OpenPGP library is named in one file, so it can be exchanged and nothing passes the look that
//! azlin-mail-crypt takes at a packet before the library sees it.
//!
//! `pgp` accepts signatures over MD5 and SHA-1, ciphertext without integrity protection and keys of any strength,
//! and hands secrets out as plain values. `libs/mail-crypt/src/rpgp.rs` is the engine that closes those doors
//! (`azmail_crypt::engine::Engine` is what everybody else calls). A second user of the crate would have to close
//! them again.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root { dir: "apps", min_files: 150 }, Root { dir: "libs", min_files: 250 }, Root { dir: "examples", min_files: 2 }];

const NAMED: &str = "pgp-named";

const ALLOWED: &[Allow] = &[Allow::file("libs/mail-crypt/src/rpgp.rs", "the engine that wraps the library")];

/// `pgp::..`, `use pgp;`, `extern crate pgp`: not a field, a method or a string of that name.
fn named(t: &[Located]) -> Vec<usize> {
    let mut lines = Vec::new();
    for (i, x) in t.iter().enumerate() {
        if !x.tok.is_ident("pgp") {
            continue;
        }
        let path = t.get(i + 1).is_some_and(|n| n.tok.is_punct(':')) && t.get(i + 2).is_some_and(|n| n.tok.is_punct(':'));
        let before = i.checked_sub(1).and_then(|at| t.get(at)).and_then(|b| b.tok.ident());
        if path || matches!(before, Some("use" | "crate")) {
            lines.push(x.line);
        }
    }
    lines
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "the OpenPGP library is named in azlin-mail-crypt's engine only",
        roots: ROOTS,
        rules: vec![Rule::new(
            NAMED,
            named,
            &[
                "use pgp::composed::Message;",
                "let key = pgp::composed::SignedPublicKey::from_bytes(b);",
                "use pgp;",
                "extern crate pgp;",
                "let x = ::pgp::crypto::hash::HashAlgorithm::Md5;",
            ],
            &["let pgp = 1;", "let x = key.pgp;", "let name = \"pgp::x\";", "let x = rpgp::Rpgp;"],
        )],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn the_openpgp_library_is_named_in_one_file() {
    gate(ALLOWED).run();
}

#[test]
fn without_its_allowance_the_engine_is_a_finding() {
    let wrong = gate(&[]).check(&azul_srcgate::workspace()).unwrap_err();
    assert!(!wrong.is_empty() && wrong.iter().all(|w| w.starts_with("libs/mail-crypt/src/rpgp.rs:")), "{wrong:#?}");
}
