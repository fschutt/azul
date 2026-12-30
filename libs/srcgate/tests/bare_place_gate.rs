//! Gate: a signed thing names an entry of a list by its place, never by its number alone.
//!
//! A hacked server can show Anna a team log in which entry 57 takes Bob out, and Carl one in which entry 57 changes a
//! name. When both sign "I had read up to 57", neither notices. With the hash of the entry beside the number, which is a
//! `Place` of azlin-regbase, the two texts differ.
//!
//! A `ChainSeq` has no form in the codec of the signed things, so a new field of that type does not compile. The two ways
//! past that are counted here: `OwnNumber`, which is for the number of the entry itself, and a library that makes a
//! `ChainSeq` out of any number, as a codec does with one that it has read.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule, PROGRAMS};

const OWN: &str = "own-number";

const MADE: &str = "number-of-an-entry-made-of-any-number";

/// Everything that is signed is written and read in the libraries. The registry reads its own tables, and nobody signs those.
static LIBRARIES: &[Root] = &[Root {
    dir: "libs",
    min_files: 500,
}];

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
        4,
        "the own number of an entry of a team log",
    ),
    Allow::exactly(
        "libs/teamlog/src/rows.rs",
        OWN,
        9,
        "rows under the root in a head: the hash of the newest entry stands in that head",
    ),
];

const MADE_IN: &[Allow] = &[
    Allow::exactly(
        "libs/regbase/src/written.rs",
        MADE,
        1,
        "`OwnNumber` is read here",
    ),
    Allow::exactly(
        "libs/space-log/src/codec.rs",
        MADE,
        4,
        "how far the author of an entry of a file log had read: two numbers, which get their hash with the new form of \
         that entry",
    ),
    Allow::exactly(
        "libs/guest-proof/src/entries.rs",
        MADE,
        2,
        "the entry before a place, to look it up",
    ),
    Allow::exactly(
        "libs/guest-proof/src/right.rs",
        MADE,
        1,
        "the entry before a place, to look it up",
    ),
    Allow::exactly(
        "libs/guest-proof/src/show.rs",
        MADE,
        1,
        "the entry before a place, to look it up",
    ),
    Allow::exactly(
        "libs/spaces/src/writers.rs",
        MADE,
        1,
        "the entry before a place, to look it up",
    ),
    Allow::exactly(
        "libs/teamlog/src/group_keys.rs",
        MADE,
        1,
        "the entry before a place, to look it up",
    ),
    Allow::exactly(
        "libs/storage-client/src/signed_in/view.rs",
        MADE,
        1,
        "the entry before a place, to look it up in the team of this device",
    ),
    Allow::exactly(
        "libs/space-kit/src/chain.rs",
        MADE,
        2,
        "the number of the entry that is written now, and the last entry of a list whose length was read",
    ),
    Allow::exactly(
        "libs/guest-proof/src/testkit.rs",
        MADE,
        1,
        "the next entry of a log for tests",
    ),
    Allow::exactly(
        "libs/space-log/src/testkit.rs",
        MADE,
        3,
        "entries for tests",
    ),
    Allow::exactly(
        "libs/escalate-e1/src/compare.rs",
        MADE,
        1,
        "entries for tests",
    ),
    Allow::exactly(
        "libs/escalate-e34/src/operator.rs",
        MADE,
        1,
        "entries for tests",
    ),
];

fn own(t: &[Located]) -> Vec<usize> {
    t.iter()
        .filter(|x| x.tok.is_ident("OwnNumber"))
        .map(|x| x.line)
        .collect()
}

/// `ChainSeq::new` with anything but a number that stands in the source, or handed on as a function.
fn made(t: &[Located]) -> Vec<usize> {
    let word = |at: usize, name: &str| t.get(at).is_some_and(|x| x.tok.is_ident(name));
    let sign = |at: usize, c: char| t.get(at).is_some_and(|x| x.tok.is_punct(c));
    let digits = |at: usize| {
        let text = t.get(at).and_then(|x| x.tok.ident());
        text.is_some_and(|text| text.starts_with(|c: char| c.is_ascii_digit()))
    };
    t.iter()
        .enumerate()
        .filter(|(at, x)| {
            x.tok.is_ident("ChainSeq")
                && sign(at + 1, ':')
                && sign(at + 2, ':')
                && word(at + 3, "new")
                && !(sign(at + 4, '(') && digits(at + 5) && sign(at + 6, ')'))
        })
        .map(|(_, x)| x.line)
        .collect()
}

fn gate(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "a signed thing names an entry by its place",
        roots: PROGRAMS,
        rules: vec![Rule::new(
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
        )],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

fn gate_of_numbers(allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "a library makes the number of an entry only where it says why",
        roots: LIBRARIES,
        rules: vec![Rule::new(
            MADE,
            made,
            &[
                "log: ChainSeq::new(number(log)?),",
                "let at = azlin_seams::ChainSeq::new(value.as_uint()?);",
                "let before = place.checked_sub(1).map(ChainSeq::new);",
                "let next = ChainSeq::new(7 + read);",
            ],
            &[
                "let first = ChainSeq::new(0);",
                "let place = Place::from_value(value)?;",
                "let at = RecordNumber::new(number(value)?);",
            ],
        )],
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn nobody_signs_a_bare_number_of_an_entry() {
    gate(ALLOWED).run();
}

#[test]
fn no_library_reads_a_bare_number_of_an_entry_unnoticed() {
    gate_of_numbers(MADE_IN).run();
}

#[test]
fn without_its_allowance_each_place_is_a_finding() {
    let tree = azul_srcgate::workspace();
    let of_both = [
        (gate(&[]).check(&tree), ALLOWED),
        (gate_of_numbers(&[]).check(&tree), MADE_IN),
    ];
    for (found, allowances) in of_both {
        let wrong = found.unwrap_err();
        for allowed in allowances {
            assert!(
                wrong
                    .iter()
                    .any(|w| w.starts_with(&format!("{}:", allowed.file))),
                "{} is not read: {wrong:#?}",
                allowed.file
            );
        }
    }
}
