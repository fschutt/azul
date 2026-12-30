//! Gate: `Hash32` is the hash of a secret, and stands only where one is hashed.
//!
//! azlin-seams has two hashes. `Hash48` is SHA-384 and names what anybody can compute: an entry, the head of a chain, a
//! state. `Hash32` is BLAKE3 with 32 bytes, for the hash of a secret. The compiler keeps the short one out of a place
//! that asks for a `Hash48` (the example in `libs/seams/src/hash.rs` that must not compile). This gate finds the place
//! that asks for a `Hash32` itself. Example: a new kind of record with `prev: Hash32`.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule, PROGRAMS};

const NAMED: &str = "short-hash-named";

const SIM: &str =
    "a sum that compares two runs of one seed, or a draw from the seed: it names no entry";

const ALLOWED: &[Allow] = &[
    Allow::file("libs/seams/src/hash.rs", "where it is made"),
    Allow::file("libs/seams/src/lib.rs", "where it is handed out"),
    Allow::file(
        "libs/teamlog/src/invite.rs",
        "the hash of the secret of an invite",
    ),
    Allow::file(
        "libs/teamlog/src/members.rs",
        "the hash of the secret of an invite, in the state",
    ),
    Allow::file(
        "libs/teamlog/src/ops.rs",
        "the hash of the secret of an invite, in the entry that makes it",
    ),
    Allow::file(
        "libs/spaces/src/grant.rs",
        "the hash of the secret of a capability",
    ),
    Allow::file(
        "libs/spaces/src/access.rs",
        "the lowest hash of a capability, where the grants to capabilities begin",
    ),
    Allow::file(
        "libs/links/src/record.rs",
        "the number of a device at a link, made from the secret token of the device",
    ),
    Allow::file(
        "libs/enroll/src/phrase.rs",
        "the words two devices show, made with the secret of the QR code; the hash of an invite",
    ),
    Allow::file("libs/sim/src/adversary.rs", SIM),
    Allow::file("libs/sim/src/device.rs", SIM),
    Allow::file("libs/sim/src/draw.rs", SIM),
    Allow::file(
        "libs/sim/src/keys.rs",
        "the keys of a simulated world, made from its seed",
    ),
    Allow::file("libs/sim/src/scenario.rs", SIM),
    Allow::file("libs/sim/src/world.rs", SIM),
];

/// The type and the function that makes it, by their names: also in an import, or behind the name of the crate.
fn named(t: &[Located]) -> Vec<usize> {
    t.iter()
        .filter(|x| x.tok.is_ident("Hash32") || x.tok.is_ident("hash32"))
        .map(|x| x.line)
        .collect()
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "the short hash stands only where a secret is hashed",
        roots: PROGRAMS,
        rules: vec![Rule::new(
            NAMED,
            named,
            &[
                "use azlin_seams::{hash48, Hash32};",
                "pub struct Entry { pub prev: Hash32 }",
                "let id = azlin_seams::hash32(DOMAIN, &[raw]);",
                "use azlin_seams::Hash32 as Id;",
            ],
            &[
                "pub struct Entry { pub prev: Hash48 }",
                "let text = \"Hash32\";",
                "// a Hash32 is no id",
                "let hash = hash48(DOMAIN, &[raw]);",
            ],
        )],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn a_short_hash_is_no_id() {
    gate(ALLOWED).run();
}

const DIRECT: &str = "blake3-direct";

/// The kit of the spaces called some things by a plain BLAKE3, past azlin-seams. What stays is no id.
const DIRECT_ALLOWED: &[Allow] = &[
    Allow::file(
        "libs/space-kit/src/documents.rs",
        "the name of a note that nobody else compares, and whether a file on the drive has changed",
    ),
    Allow::file(
        "libs/space-kit/src/folder.rs",
        "which of the 256 locks of a folder a file has",
    ),
    Allow::file(
        "libs/space-kit/src/service.rs",
        "the name in the keyring of this device",
    ),
    Allow::file(
        "libs/space-kit/src/uploads.rs",
        "what the index of a drive calls the bytes of a file",
    ),
];

fn direct(t: &[Located]) -> Vec<usize> {
    t.iter()
        .filter(|x| x.tok.is_ident("blake3_256"))
        .map(|x| x.line)
        .collect()
}

fn direct_gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "the kit of the spaces calls nothing by a short hash of its own",
        roots: &[Root {
            dir: "libs/space-kit/src",
            min_files: 20,
        }],
        rules: vec![Rule::new(
            DIRECT,
            direct,
            &[
                "use azul_crypto::hash::blake3_256;",
                "let id = hex(&blake3_256(sealed));",
            ],
            &[
                "let id = hash48(DOMAIN, &[sealed]);",
                "// blake3_256 is short",
                "let key = blake3_keyed(&key, raw);",
            ],
        )],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn the_kit_of_the_spaces_makes_no_short_id() {
    direct_gate(DIRECT_ALLOWED).run();
}

#[test]
fn without_its_allowance_each_place_is_a_finding() {
    let wrong = gate(&[]).check(&azul_srcgate::workspace()).unwrap_err();
    for allowed in ALLOWED {
        assert!(
            wrong
                .iter()
                .any(|w| w.starts_with(&format!("{}:", allowed.file))),
            "{} is not read: {wrong:#?}",
            allowed.file
        );
    }
}
