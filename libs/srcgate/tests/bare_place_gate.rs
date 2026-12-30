//! Gate: a signed thing names an entry of a list by its place, never by its number alone.
//!
//! A hacked server can show Anna a team log in which entry 57 takes Bob out, and Carl one in which entry 57 changes a
//! name. When both sign "I had read up to 57", neither notices. With the hash of the entry beside the number, which is a
//! `Place` of azlin-regbase, the two texts differ.
//!
//! A `ChainSeq` has no form in the codec of the signed things, so a new field of that type does not compile. The two ways
//! past that are counted here: `OwnNumber`, which is for the number of the entry itself, and a codec that makes a
//! `ChainSeq` out of a number that it has read.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Rule, PROGRAMS};

const OWN: &str = "own-number";

const READ: &str = "number-of-an-entry-read-from-bytes";

const ALLOWED: &[Allow] = &[
    Allow::file("libs/regbase/src/written.rs", "where it is made"),
    Allow::file("libs/regbase/src/lib.rs", "where it is handed out"),
    Allow::exactly(
        "libs/regbase/src/place.rs",
        OWN,
        3,
        "a place: the hash stands beside the number",
    ),
    Allow::exactly(
        "libs/chain/src/heads.rs",
        OWN,
        4,
        "a head: the hash stands beside the number",
    ),
    Allow::exactly(
        "libs/spaces/src/codec.rs",
        OWN,
        3,
        "the own number of an entry of a member list",
    ),
    Allow::exactly(
        "libs/teamlog/src/codec.rs",
        OWN,
        3,
        "the own number of an entry of a team log",
    ),
    Allow::exactly(
        "libs/teamlog/src/rows.rs",
        OWN,
        3,
        "the rows of a team: the head that signs their root signs the hash of the newest entry with it",
    ),
    Allow::exactly(
        "libs/space-log/src/codec.rs",
        READ,
        4,
        "how far the author of an entry of a file log had read: two numbers, which get their hash with the new form of \
         that entry",
    ),
];

fn own(t: &[Located]) -> Vec<usize> {
    t.iter()
        .filter(|x| x.tok.is_ident("OwnNumber"))
        .map(|x| x.line)
        .collect()
}

/// `ChainSeq::new(number(`, as a codec writes it whose helper `number` reads one out of a value.
fn read(t: &[Located]) -> Vec<usize> {
    let word = |at: usize, name: &str| t.get(at).is_some_and(|x| x.tok.is_ident(name));
    let sign = |at: usize, c: char| t.get(at).is_some_and(|x| x.tok.is_punct(c));
    t.iter()
        .enumerate()
        .filter(|(at, x)| {
            x.tok.is_ident("ChainSeq")
                && sign(at + 1, ':')
                && sign(at + 2, ':')
                && word(at + 3, "new")
                && sign(at + 4, '(')
                && word(at + 5, "number")
                && sign(at + 6, '(')
        })
        .map(|(_, x)| x.line)
        .collect()
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "a signed thing names an entry by its place",
        roots: PROGRAMS,
        rules: vec![
            Rule::new(
                OWN,
                own,
                &[
                    "use azlin_regbase::{OwnNumber, Written};",
                    "let read_up_to = OwnNumber(self.seq).to_value();",
                    "seq: OwnNumber::from_value(seq)?.0,",
                ],
                &[
                    "pub struct Head { pub place: Place }",
                    "let text = \"OwnNumber\";",
                    "// an OwnNumber is no place",
                ],
            ),
            Rule::new(
                READ,
                read,
                &[
                    "log: ChainSeq::new(number(log)?),",
                    "let at = azlin_seams::ChainSeq::new(number(value)?);",
                ],
                &[
                    "let next = ChainSeq::new(seq);",
                    "let place = Place::from_value(value)?;",
                    "let at = RecordNumber::new(number(value)?);",
                ],
            ),
        ],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn nobody_signs_a_bare_number_of_an_entry() {
    gate(ALLOWED).run();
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
