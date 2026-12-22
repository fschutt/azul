//! Exceptions at the site (ARCH29 C3a): where a hit of a gate's needle is a permanent, reasoned
//! exception, the comment at the hit is the allowance, and there is no count anywhere to
//! recompute.
//!
//! ```text
//! // gate:<needle> allow: <one sentence> [<register-id>]
//! ```
//!
//! stands on the hit's own line (after the code) or alone on the line above it. `<needle>` is the
//! [`Needle`]'s name, the sentence says why this hit is right, and the id (optional) is a row of
//! the register and matches [`ID_GRAMMAR`]. A plain `//` comment states an annotation; a doc
//! comment (`///`, `//!`), a block comment and a string never do.
//!
//! [`read`] finds the hits of some needles in some files and gives each its annotation. Three
//! things about the comments fail a gate, whatever it counts: a `gate:` comment that is not an
//! annotation (no `allow:`, no needle, no reason, an id that is no register id), an annotation of
//! one of the gate's needles that takes no hit (the violation is gone, or the comment moved), and
//! a hit with none (that one the judgement reports).
//!
//! The annotation is read from the file's source, the hit from its code: a comment is blanked in
//! [`Code::text`] and whole in [`Code::source`]. [`Hit`] keeps its four fields (three gate files
//! build one by a struct literal, and they compile unchanged), so the annotation travels with it
//! in a [`Site`].

use std::collections::BTreeSet;

use crate::pins::gate::{hits, Code, Hit, Needle};
use crate::pins::source::lex_spans;

/// The grammar of an annotation, for the messages that name it.
pub const GRAMMAR: &str = "// gate:<needle> allow: <one sentence> [<register-id>]";

/// The grammar of a register id, for the messages that name it (checked by [`id_is_valid`]).
///
/// Deviation from the plan (ARCH29 C3a wrote `^[A-Z][A-Z0-9]*(-[A-Za-z0-9]+)*-[0-9]+$`, which ends
/// every id on digits): that one refuses 493 of the register's 1,194 ids (`A1-TS1`, `X-AR3-NE1`,
/// `B2-N1`, `TR29-latency`, `AZS-RUSTLS`), so an annotation could not cite them.
/// `every_id_of_the_register_matches_the_id_grammar` reads the committed register and keeps this
/// grammar from drifting off it.
pub const ID_GRAMMAR: &str = "^[A-Z][A-Z0-9]*(-[A-Za-z0-9]+)+$";

/// A parsed `// gate:<needle> allow: <reason> [<id>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// The name of the needle whose hit it excuses.
    pub needle: String,
    /// Why the hit is right: one sentence.
    pub reason: String,
    /// The register row it belongs to, if it names one.
    pub id: Option<String>,
}

/// Whether `id` matches [`ID_GRAMMAR`]: a head that starts with a capital and holds capitals and
/// digits, then at least one dash-separated word of ASCII letters and digits (`X-DELTA-OPS-CMD-32`,
/// `AR3-2`, `A1-TS1`, `TR29-latency`).
pub fn id_is_valid(id: &str) -> bool {
    let mut parts = id.split('-');
    let head_ok = parts.next().is_some_and(|head| {
        let mut letters = head.chars();
        letters.next().is_some_and(|c| c.is_ascii_uppercase())
            && letters.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    });
    let mut words = 0usize;
    for word in parts {
        if word.is_empty() || !word.chars().all(|c| c.is_ascii_alphanumeric()) {
            return false;
        }
        words += 1;
    }
    head_ok && words > 0
}

/// The annotation that `after_gate` says, the comment's text after its `gate:`; or what is wrong
/// with it (the text of a finding).
pub fn parse_annotation(after_gate: &str) -> Result<Annotation, String> {
    // the blank before ` allow:` is part of the grammar, so the front is not trimmed yet
    let body = after_gate.trim_end();
    let shown = body.trim_start();
    let Some((needle, rest)) = body.split_once(" allow:") else {
        return Err(format!(
            "`gate:{shown}` has no ` allow: <reason>`; the grammar is `{GRAMMAR}`"
        ));
    };
    let needle = needle.trim();
    if needle.is_empty() {
        return Err(format!(
            "`gate:{shown}` names no needle; the grammar is `{GRAMMAR}`"
        ));
    }
    let rest = rest.trim();
    // a trailing `[..]` is the register id; any other bracket belongs to the sentence
    let (reason, id) = match rest
        .strip_suffix(']')
        .and_then(|head| head.rsplit_once('['))
    {
        Some((reason, id)) => (reason.trim(), Some(id.trim())),
        None => (rest, None),
    };
    if reason.is_empty() {
        return Err(format!(
            "`gate:{shown}` gives no reason; an exception says why in one sentence: `{GRAMMAR}`"
        ));
    }
    if let Some(id) = id.filter(|id| !id_is_valid(id)) {
        return Err(format!(
            "`[{id}]` in `gate:{shown}` is no register id (`{ID_GRAMMAR}`, e.g. X-DELTA-OPS-CMD-32)"
        ));
    }
    Ok(Annotation {
        needle: needle.to_string(),
        reason: reason.to_string(),
        id: id.map(str::to_string),
    })
}

/// One `gate:` comment of a file, whether it is an annotation or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The file, from the repository's root.
    pub rel: String,
    /// The comment's line, from 1.
    pub line: usize,
    /// Nothing but blanks before the comment on its line: it may excuse the hit on the next line.
    pub own_line: bool,
    /// The annotation it states, or what is wrong with it.
    pub annotation: Result<Annotation, String>,
}

impl Note {
    /// Whether this note stands where it can excuse a hit on `line`: on that line, or alone on the
    /// line above.
    fn covers(&self, line: usize) -> bool {
        self.line == line || (self.own_line && self.line + 1 == line)
    }
}

/// Every plain `//` comment of `file` that begins with `gate:`, in the order of the file. The
/// comments are the lexer's, so a string that holds one, a doc comment and a block comment are
/// none.
pub fn notes_of(file: &Code) -> Vec<Note> {
    // every note says `gate:`, so a file without the word holds none (and is not lexed again)
    if !file.source.contains("gate:") {
        return Vec::new();
    }
    let (_, comments) = lex_spans(&file.source);
    let mut out = Vec::new();
    for range in comments {
        let Some(comment) = file.source.get(range.clone()) else {
            continue;
        };
        let Some(body) = comment.strip_prefix("//") else {
            continue;
        };
        if body.starts_with('/') || body.starts_with('!') {
            continue;
        }
        let Some(after) = body.trim_start().strip_prefix("gate:") else {
            continue;
        };
        // `gate::files` in a comment is a path, not an annotation
        if after.starts_with(':') {
            continue;
        }
        // collapse-ok: the ranges are the lexer's, char boundaries of this very source, so a miss
        // cannot happen; were it to, the comment reads as no note, never as an annotation
        let before = file.source.get(..range.start).unwrap_or_default();
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        out.push(Note {
            rel: file.rel.clone(),
            line: before.matches('\n').count() + 1,
            own_line: before
                .get(line_start..)
                .unwrap_or_default()
                .trim()
                .is_empty(),
            annotation: parse_annotation(after),
        });
    }
    out
}

/// A hit with the annotation that excuses it, if one does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub hit: Hit,
    pub annotation: Option<Annotation>,
}

/// What the files hold for some needles: every hit with its annotation, and the findings about the
/// annotations themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    pub sites: Vec<Site>,
    /// One finding (`file:line: what`) per `gate:` comment that is no annotation, and per
    /// annotation of these needles that takes no hit.
    pub strays: Vec<String>,
    /// The files that were read, from the repository's root: a baseline is written only when none
    /// of them differs from the last commit.
    pub read: Vec<String>,
}

impl Reading {
    /// The hits an annotation excuses.
    pub fn excused(&self) -> usize {
        self.sites.iter().filter(|s| s.annotation.is_some()).count()
    }
}

/// The hits of `needles` in `files` ([`hits`]), each with the annotation on its line or alone on
/// the line above that names its needle; and the findings about the `gate:` comments of `files`.
/// An annotation of a needle that is not among `needles` belongs to another gate and is left
/// alone; a `gate:` comment that is no annotation fails whichever gate reads its file.
pub fn read(files: &[Code], needles: &[Needle]) -> Reading {
    for n in needles {
        assert!(
            !n.name.is_empty()
                && n.name == n.name.trim()
                && !n.name.starts_with(':')
                && !n.name.contains(" allow:")
                && !n.name.contains(['\t', '\n']),
            "a needle's name is the word of its annotations and a column of its baseline, so it \
             is not empty, has no blank at either end, does not start with `:` (`gate::` is a \
             path) and holds no ` allow:`, tab or line break: {:?}",
            n.name
        );
    }
    let names: BTreeSet<&str> = needles.iter().map(|n| n.name.as_str()).collect();
    let mut out = Reading {
        read: files.iter().map(|f| f.rel.clone()).collect(),
        ..Reading::default()
    };
    for file in files {
        let notes = notes_of(file);
        // which notes excused a hit
        let mut used = vec![false; notes.len()];
        for hit in hits(std::slice::from_ref(file), needles) {
            let mut annotation = None;
            for (note, flag) in notes.iter().zip(used.iter_mut()) {
                if let Ok(a) = &note.annotation {
                    if a.needle == hit.needle && note.covers(hit.line) {
                        *flag = true;
                        if annotation.is_none() {
                            annotation = Some(a.clone());
                        }
                    }
                }
            }
            out.sites.push(Site { hit, annotation });
        }
        for (note, flag) in notes.iter().zip(&used) {
            match &note.annotation {
                Err(why) => out
                    .strays
                    .push(format!("{}:{}: {why}", note.rel, note.line)),
                Ok(a) if names.contains(a.needle.as_str()) && !*flag => {
                    out.strays.push(format!(
                        "{}:{}: `gate:{} allow:` takes no hit: no hit of that needle stands on \
                         its line, or on the next when the comment has the line to itself \
                         (the violation is gone or the comment moved: delete or move it)",
                        note.rel, note.line, a.needle
                    ));
                }
                Ok(_) => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::committed;
    use super::*;
    use crate::pins::gate::{code, files, Root};

    const REL: &str = "iso/crates/x/src/lib.rs";

    fn file(source: &str) -> Code {
        Code {
            rel: REL.to_string(),
            path: Default::default(),
            source: source.to_string(),
            text: code(source),
        }
    }

    fn rename() -> Needle {
        Needle::text(
            "fs::rename(",
            &["std::fs::rename(a, b)?;"],
            &["rename_synced(a, b)?;"],
        )
    }

    fn other() -> Needle {
        Needle::text(
            "fs::copy(",
            &["std::fs::copy(a, b)?;"],
            &["copy_synced(a, b)?;"],
        )
    }

    #[test]
    fn a_planted_annotation_on_the_line_above_excuses_its_hit() {
        let src = "fn f() {\n    // gate:fs::rename( allow: the one atomic publish of the state file [X-AR1-4]\n    std::fs::rename(a, b)?;\n}\n";
        let got = read(&[file(src)], &[rename()]);
        assert_eq!(got.sites.len(), 1, "{got:?}");
        assert_eq!(got.sites[0].hit.line, 3);
        let note = got.sites[0]
            .annotation
            .as_ref()
            .expect("the comment above excuses the hit below it");
        assert_eq!(note.needle, "fs::rename(");
        assert_eq!(note.reason, "the one atomic publish of the state file");
        assert_eq!(note.id.as_deref(), Some("X-AR1-4"));
        assert!(got.strays.is_empty(), "{:?}", got.strays);
        assert_eq!(got.excused(), 1);
    }

    #[test]
    fn a_planted_annotation_after_the_code_excuses_the_hit_on_its_line() {
        let src = "fn f() {\n    std::fs::rename(a, b)?; // gate:fs::rename( allow: the publish itself\n}\n";
        let got = read(&[file(src)], &[rename()]);
        assert_eq!(got.sites.len(), 1);
        let note = got.sites[0].annotation.as_ref().expect("same line");
        assert_eq!(note.id, None, "the id is optional");
        assert!(got.strays.is_empty(), "{:?}", got.strays);
    }

    #[test]
    fn a_planted_violation_with_no_annotation_stays_a_bare_hit_with_its_file_and_line() {
        let src = "fn f() {\n    let a = 1;\n    std::fs::rename(a, b)?;\n}\n";
        let got = read(&[file(src)], &[rename()]);
        assert_eq!(got.sites.len(), 1);
        assert_eq!(got.sites[0].annotation, None);
        assert_eq!(got.sites[0].hit.rel, REL);
        assert_eq!(got.sites[0].hit.line, 3);
        assert_eq!(got.sites[0].hit.text, "std::fs::rename(a, b)?;");
        assert!(got.strays.is_empty());
        assert_eq!(got.excused(), 0);
    }

    #[test]
    fn a_comment_two_lines_up_or_after_other_code_on_the_line_above_excuses_nothing() {
        // two lines up
        let far = "fn f() {\n    // gate:fs::rename( allow: far away\n    let a = 1;\n    std::fs::rename(a, b)?;\n}\n";
        let got = read(&[file(far)], &[rename()]);
        assert_eq!(got.sites[0].annotation, None, "{got:?}");
        assert_eq!(got.strays.len(), 1, "it takes no hit: {:?}", got.strays);
        assert!(
            got.strays[0].starts_with(&format!("{REL}:2: ")),
            "{:?}",
            got.strays
        );
        // after the code of the line above: that comment belongs to its own line
        let trailing = "fn f() {\n    let a = 1; // gate:fs::rename( allow: this line's\n    std::fs::rename(a, b)?;\n}\n";
        let got = read(&[file(trailing)], &[rename()]);
        assert_eq!(got.sites[0].annotation, None, "{got:?}");
        assert_eq!(got.strays.len(), 1, "{:?}", got.strays);
    }

    #[test]
    fn an_annotation_that_takes_no_hit_fails_and_so_does_one_whose_violation_is_gone() {
        let src = "fn f() {\n    // gate:fs::rename( allow: was the publish, the code moved on [X-AR1-4]\n    publish(a, b)?;\n}\n";
        let got = read(&[file(src)], &[rename()]);
        assert!(got.sites.is_empty());
        assert_eq!(got.strays.len(), 1, "{:?}", got.strays);
        assert!(
            got.strays[0].contains("takes no hit") && got.strays[0].contains("fs::rename("),
            "{:?}",
            got.strays
        );
    }

    #[test]
    fn an_annotation_of_another_needle_excuses_nothing_here_and_is_not_this_gates_business() {
        let src = "fn f() {\n    // gate:fs::copy( allow: the backup copy\n    std::fs::rename(a, b)?;\n    // gate:fs::copy( allow: the backup copy\n    std::fs::copy(a, b)?;\n}\n";
        // the gate of fs::rename( alone: its hit is bare, the fs::copy( comments are another gate's
        let got = read(&[file(src)], &[rename()]);
        assert_eq!(got.sites.len(), 1);
        assert_eq!(got.sites[0].annotation, None);
        assert!(got.strays.is_empty(), "{:?}", got.strays);
        // both gates in one reading: the copy is excused, the rename still is not, and the
        // comment above the rename takes no hit of its needle there
        let got = read(&[file(src)], &[rename(), other()]);
        let by_needle = |name: &str| {
            got.sites
                .iter()
                .find(|s| s.hit.needle == name)
                .expect("a site of each needle")
        };
        assert_eq!(by_needle("fs::rename(").annotation, None);
        assert!(by_needle("fs::copy(").annotation.is_some());
        assert_eq!(got.strays.len(), 1, "{:?}", got.strays);
        assert!(got.strays[0].contains(":2: "), "{:?}", got.strays);
    }

    #[test]
    fn a_gate_comment_that_is_no_annotation_fails_with_its_file_and_line() {
        let table = [
            ("gate:fs::rename(", "has no ` allow:"),
            ("gate:fs::rename( allow:", "gives no reason"),
            ("gate:fs::rename( allow:   [X-AR1-4]", "gives no reason"),
            ("gate: allow: because", "names no needle"),
            ("gate:fs::rename( allow: because [x-1]", "no register id"),
            ("gate:fs::rename( allow: because [X]", "no register id"),
            (
                "gate:fs::rename( allow: because [see above]",
                "no register id",
            ),
            ("gate:fs::rename( allow: because []", "no register id"),
        ];
        for (comment, why) in table {
            let src = format!("fn f() {{\n    // {comment}\n    std::fs::rename(a, b)?;\n}}\n");
            let got = read(&[file(&src)], &[rename()]);
            assert_eq!(got.sites[0].annotation, None, "{comment:?} excuses nothing");
            assert_eq!(got.strays.len(), 1, "{comment:?}: {:?}", got.strays);
            assert!(
                got.strays[0].starts_with(&format!("{REL}:2: ")) && got.strays[0].contains(why),
                "{comment:?}: {:?}",
                got.strays
            );
        }
    }

    #[test]
    fn the_register_id_grammar_is_a_truth_table() {
        for good in [
            "X-DELTA-OPS-CMD-32",
            "AR3-2",
            "B30-FIXBACK-OPS-7",
            "X-AR6-3b33d489-1",
            "NODE-INIT-16",
            "A-0",
            // the ids the plan's regex refused: they end on a word, not on digits
            "A1-TS1",
            "X-AR3-NE1",
            "C3-TS5",
            "B2-N1",
            "TR29-latency",
            "AZS-RUSTLS",
            "ENT27-n41",
            "LEDGER-AD-RUNS",
        ] {
            assert!(id_is_valid(good), "{good}");
        }
        for bad in [
            "",
            "X",
            "X-",
            "-1",
            "x-1",
            "X--1",
            "X-1-",
            "X_1-2",
            "1X-2",
            "aX-1",
            "X-AR 1-2",
            "X-1 ",
            " X-1",
            "X-é-1",
            "see above",
        ] {
            assert!(!id_is_valid(bad), "{bad:?}");
        }
    }

    /// The grammar is the register's: an annotation cites a row of the register, so every id the
    /// committed register holds must pass `id_is_valid` (the plan's regex refused 493 of them).
    /// The register is read as the last commit has it ([`committed::read`]), not as a lane's
    /// half-edit of it.
    #[test]
    fn every_id_of_the_register_matches_the_id_grammar() {
        let rel = "notes/audits/closeout-2026-11/ISSUES.tsv";
        let register = committed::read(rel).expect("the register is part of the checkout");
        let mut lines = register.text.lines();
        let header = lines.next().unwrap_or_default();
        assert!(header.starts_with("id\t"), "the header: {header:?}");
        let ids: Vec<&str> = lines
            .map(|l| l.split('\t').next().unwrap_or_default())
            .collect();
        assert!(ids.len() > 1000, "{} ids read from {rel}", ids.len());
        let bad: Vec<&&str> = ids.iter().filter(|id| !id_is_valid(id)).collect();
        assert!(
            bad.is_empty(),
            "ids of the register that the grammar {ID_GRAMMAR} refuses: {bad:?}"
        );
    }

    #[test]
    fn a_sentence_may_hold_brackets_and_only_the_trailing_one_is_the_id() {
        let a = parse_annotation("fs::rename( allow: reads [a] then [b] [X-1]").unwrap();
        assert_eq!(a.reason, "reads [a] then [b]");
        assert_eq!(a.id.as_deref(), Some("X-1"));
        let a = parse_annotation("fs::rename( allow: reads [a] then b").unwrap();
        assert_eq!(a.reason, "reads [a] then b");
        assert_eq!(a.id, None);
        let a = parse_annotation("decision-read   allow:  why  ").unwrap();
        assert_eq!(
            (a.needle.as_str(), a.reason.as_str()),
            ("decision-read", "why")
        );
    }

    #[test]
    fn only_a_plain_line_comment_states_an_annotation() {
        let src = "\
//! gate:fs::rename( allow: the module's doc
/// gate:fs::rename( allow: an item's doc
/* gate:fs::rename( allow: a block */
fn f() {
    let s = \"// gate:fs::rename( allow: inside a string\";
    //gate:fs::rename( allow: no space is needed
    //   gate:fs::rename( allow: more blanks are fine
    // see gate:fs::rename( allow: not at the start of the comment
    // gate::files reads the files: a path, not an annotation
}
";
        let notes = notes_of(&file(src));
        let lines: Vec<usize> = notes.iter().map(|n| n.line).collect();
        assert_eq!(lines, vec![6, 7], "{notes:?}");
        assert!(notes.iter().all(|n| n.own_line && n.annotation.is_ok()));
    }

    #[test]
    fn a_hit_in_a_test_module_is_no_hit_and_an_annotation_there_takes_none() {
        let src = "fn f() {}\n#[cfg(test)]\nmod t {\n    fn g() {\n        // gate:fs::rename( allow: a test\n        std::fs::rename(a, b);\n    }\n}\n";
        let got = read(&[file(src)], &[rename()]);
        assert!(got.sites.is_empty(), "test items are blanked: {got:?}");
        assert_eq!(got.strays.len(), 1, "{:?}", got.strays);
    }

    #[test]
    fn two_hits_on_one_line_share_the_annotation_of_that_line() {
        let src = "fn f() {\n    // gate:fs::rename( allow: both are the same publish\n    std::fs::rename(a, b)?; std::fs::rename(c, d)?;\n}\n";
        let got = read(&[file(src)], &[rename()]);
        assert_eq!(got.sites.len(), 2);
        assert_eq!(got.excused(), 2);
        assert!(got.strays.is_empty());
    }

    #[test]
    #[should_panic(expected = "a needle's name is the word of its annotations")]
    fn a_needle_name_that_an_annotation_could_not_say_is_refused() {
        let n = Needle::text("x allow: y", &["x allow: y"], &["z"]);
        read(&[], &[n]);
    }

    #[test]
    #[should_panic(expected = "a needle's name is the word of its annotations")]
    fn a_needle_name_with_a_blank_at_its_end_is_refused() {
        // the comment's needle is trimmed, so a name with a trailing blank could never be said
        let n = Needle::text("fs::rename( ", &["fs::rename( a"], &["z"]);
        read(&[], &[n]);
    }

    #[test]
    fn the_files_read_are_listed_for_the_dirty_tree_check() {
        let got = read(&[file("fn f() {}\n")], &[rename()]);
        assert_eq!(got.read, vec![REL.to_string()]);
        assert!(got.sites.is_empty() && got.strays.is_empty());
    }

    /// The workspace holds no `gate:` comment that is no annotation (a gate that does not read
    /// its file yet would not say so).
    #[test]
    fn every_gate_comment_of_the_workspace_is_well_formed() {
        let all = files(&[Root {
            dir: "iso/crates",
            min_files: 300,
        }]);
        let bad: Vec<String> = all
            .iter()
            .flat_map(notes_of)
            .filter_map(|n| {
                n.annotation
                    .err()
                    .map(|why| format!("{}:{}: {why}", n.rel, n.line))
            })
            .collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
