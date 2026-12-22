//! Files that were changed by something else.

use super::*;
use crate::{
    model::{Block, Grid},
    op::Value,
    sim::{person, Rng},
};

fn doc(paragraphs: &[&str]) -> Node {
    Node::default().with_text("body", paragraphs.iter().map(|p| Block::plain(p).with("kind", Value::text("p"))).collect())
}

fn paragraphs(node: &Node) -> Vec<String> {
    node.texts.get("body").into_iter().flatten().map(Block::text).collect()
}

#[test]
fn two_versions_of_a_file_become_one() {
    let base = doc(&["one two three", "second", "third"]);
    let mine = doc(&["one two and three", "third"]);
    let theirs = doc(&["one TWO three", "second", "between", "third!"]);
    let merged = merge3(&base, &mine, &theirs).expect("merges");
    assert_eq!(paragraphs(&merged.node), ["one TWO and three", "between", "third!"]);
    assert!(merged.conflicts.is_empty() && merged.kept.is_empty());
    // The same three versions, the same document.
    assert_eq!(merge3(&base, &mine, &theirs).expect("merges"), merged);
}

#[test]
fn a_field_both_changed_is_named() {
    let sheet = |v: &str| {
        let cells = [((0, 0), Node::default().with("v", Value::text(v)))].into();
        let grid = Grid { rows: None, cols: None, cells };
        Node::default().with_list("sheets", vec![Node::default().with("name", Value::text("S")).with_grid("cells", grid)])
    };
    let merged = merge3(&sheet("1"), &sheet("2"), &sheet("3")).expect("merges");
    assert!(merged.node.same(&sheet("2")), "mine shows");
    assert_eq!(merged.conflicts.len(), 1);
    assert_eq!(merged.conflicts[0].others[0].1, Value::text("3"));
    let merged = merge3(&sheet("1"), &sheet("1"), &sheet("3")).expect("merges");
    assert!(merged.node.same(&sheet("3")) && merged.conflicts.is_empty());
}

/// A random document of paragraphs.
fn random(rng: &mut Rng, words: &mut u32) -> Vec<String> {
    (0..1 + rng.below(6)).map(|_| (0..1 + rng.below(5)).map(|_| word(words)).collect::<Vec<_>>().join(" ")).collect()
}

fn word(words: &mut u32) -> String {
    *words += 1;
    name(*words)
}

/// The word `k`: no two are alike in anything.
fn name(k: u32) -> String {
    char::from_u32(0x4e00 + k).into_iter().collect()
}

fn change(rng: &mut Rng, doc: &mut Vec<String>, words: &mut u32) {
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(doc.len() as u64 + 1) as usize;
        match rng.below(3) {
            0 => doc.insert(at, word(words)),
            1 if at < doc.len() => {
                doc.remove(at);
            }
            _ if at < doc.len() => {
                let mut parts: Vec<String> = doc[at].split(' ').map(str::to_string).collect();
                let k = rng.below(parts.len() as u64 + 1) as usize;
                parts.insert(k, word(words));
                doc[at] = parts.join(" ");
            }
            _ => {}
        }
    }
}

#[test]
fn no_word_either_version_added_is_lost() {
    for seed in 0..400 {
        let (mut rng, mut words) = (Rng(seed), 0);
        let base = random(&mut rng, &mut words);
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        change(&mut rng, &mut mine, &mut words);
        change(&mut rng, &mut theirs, &mut words);
        let node = |v: &Vec<String>| doc(&v.iter().map(String::as_str).collect::<Vec<_>>());
        let merged = merge3(&node(&base), &node(&mine), &node(&theirs)).expect("merges");
        let mut all = merged.node.all_text();
        merged.kept.iter().for_each(|k| all.push_str(&k.text));
        let has = |doc: &Vec<String>, w: &str| doc.iter().any(|p| p.split(' ').any(|x| x == w));
        for k in 1..=words {
            let w = name(k);
            let (b, m, t) = (has(&base, &w), has(&mine, &w), has(&theirs, &w));
            // What one of the two took out may have been typed again by the other.
            if b && m != t {
                continue;
            }
            assert_eq!(all.contains(&w), m || t, "seed {seed}: {w} of\n{base:?}\n{mine:?}\n{theirs:?}\n{all}");
        }
    }
}

#[test]
fn a_file_changed_outside_does_not_undo_what_others_did_since() {
    let mut r = Replica::new(person(0), 1);
    r.edit(1, false, |e| e.become_node(Owner::Root, &doc(&["alpha", "beta"]))).expect("writes");
    let mut r = Replica::open(person(0), 2, Some(&r.settle_alone().expect("settles")), None, &Nobody).expect("opens");
    let base = r.snapshot().expect("everything is saved");
    // The document goes on; the file is changed by an older app, which knows nothing of that.
    r.edit(2, false, |e| e.become_node(Owner::Root, &doc(&["alpha", "beta", "gamma"]))).expect("writes");
    assert_eq!(r.snapshot(), None, "a file written now has no snapshot yet");
    let file = doc(&["ALPHA", "beta"]);
    r.merge_outside(3, Some(&base), &file).expect("merges");
    assert_eq!(paragraphs(&r.read()), ["ALPHA", "beta", "gamma"]);
    r.merge_outside(4, Some(&base), &doc(&["alpha", "beta"])).expect("the same file is no change");
    assert_eq!(paragraphs(&r.read()), ["ALPHA", "beta", "gamma"]);
    assert!(r.undo(5), "it is one step of the person who took the file in");
    assert_eq!(paragraphs(&r.read()), ["alpha", "beta", "gamma"]);
}

#[test]
fn without_a_snapshot_nothing_is_removed() {
    let mut r = Replica::new(person(0), 1);
    r.edit(1, false, |e| e.become_node(Owner::Root, &doc(&["alpha", "beta"]).with("title", Value::text("T")))).expect("writes");
    r.merge_outside(2, None, &doc(&["beta", "new"]).with("title", Value::text("U"))).expect("merges");
    assert_eq!(paragraphs(&r.read()), ["alpha", "beta", "new"]);
    let conflicts = r.conflicts();
    assert_eq!((conflicts.len(), &conflicts[0].shown), (1, &Value::text("T")));
    assert_eq!(conflicts[0].others[0].1, Value::text("U"));
    assert!(r.merge_outside(3, Some(b"no snapshot"), &doc(&[])).is_err());
}

#[test]
fn a_paragraph_one_deletes_and_the_other_rewrites_stays_a_paragraph() {
    let base = doc(&["first", "old words here", "last"]);
    let merged = merge3(&base, &doc(&["first", "last"]), &doc(&["first", "quite another text", "last"])).expect("merges");
    assert_eq!(paragraphs(&merged.node), ["first", "quite another text", "last"]);
    // Two paragraphs that are joined stay joined when somebody writes in the second.
    let merged = merge3(&base, &doc(&["firstold words here", "last"]), &doc(&["first", "old words HERE", "last"]));
    assert_eq!(paragraphs(&merged.expect("merges").node), ["firstold words HERE", "last"]);
    // Nobody wrote in it: it goes.
    let merged = merge3(&base, &doc(&["first", "last"]), &doc(&["first!", "old words here", "last!"])).expect("merges");
    assert_eq!(paragraphs(&merged.node), ["first!", "last!"]);
}
