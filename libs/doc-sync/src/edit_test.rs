//! Whole new versions: whatever an app hands over, the document is that afterwards.

use std::sync::Arc;

use super::*;
use crate::{
    model::CELLS,
    sim::{brief, person, Rng},
    Replica,
};

struct Make<'a> {
    rng: &'a mut Rng,
    words: u32,
}

impl Make<'_> {
    fn word(&mut self) -> String {
        self.words += 1;
        if self.rng.one_in(4) { "again".into() } else { format!("w{}", self.words) }
    }

    fn attrs(&mut self) -> Attrs {
        let mut out = BTreeMap::new();
        if self.rng.one_in(4) {
            out.insert(Arc::from("bold"), Value::Bool(true));
        }
        if self.rng.one_in(6) {
            out.insert(Arc::from("size"), Value::Int(self.rng.below(3) as i64 + 10));
        }
        Arc::new(out)
    }

    fn block(&mut self) -> Block {
        let mut block = Block::default().with("kind", Value::Null);
        if self.rng.one_in(2) {
            block = block.with("kind", Value::text(["h1", "li", "p"][self.rng.below(3) as usize]));
        }
        if self.rng.one_in(8) {
            let (rows, cols) = (1 + self.rng.below(4), 1 + self.rng.below(4));
            let mut grid = Grid { rows: Some(rows), cols: Some(cols), cells: BTreeMap::new() };
            for at in 0..rows * cols {
                if self.rng.one_in(2) {
                    let text = vec![Block::plain(&self.word())];
                    grid.cells.insert((at / cols, at % cols), Node::default().with_text("text", text));
                }
            }
            block.node = block.node.with_grid("table", grid);
            return block;
        }
        for _ in 0..self.rng.below(4) {
            let text = format!("{} ", self.word());
            block.pieces.push(Piece { text, attrs: self.attrs() });
        }
        block
    }

    fn sheet(&mut self) -> Node {
        let mut cells = BTreeMap::new();
        for _ in 0..self.rng.below(20) {
            let value = if self.rng.one_in(4) { "=B2+A1".to_string() } else { self.word() };
            cells.insert((self.rng.below(12), self.rng.below(5)), Node::default().with("v", Value::text(&value)));
        }
        let name = self.word();
        Node::default().with("name", Value::text(&name)).with_grid(CELLS, Grid { rows: None, cols: None, cells })
    }

    fn slide(&mut self) -> Node {
        let objects = (0..self.rng.below(4)).map(|_| {
            let x = Value::num(self.rng.below(100) as f64 / 3.0);
            let text = (0..self.rng.below(3)).map(|_| self.block()).collect();
            Node::default().with("x", x).with_text("text", text)
        });
        let objects = objects.collect();
        Node::default().with_list("objects", objects).with_text("notes", vec![self.block()])
    }

    fn node(&mut self) -> Node {
        let blocks = (0..self.rng.below(8)).map(|_| self.block()).collect();
        let slides = (0..self.rng.below(4)).map(|_| self.slide()).collect();
        let sheets = (0..self.rng.below(3)).map(|_| self.sheet()).collect();
        Node::default().with_text("body", blocks).with_list("slides", slides).with_list("sheets", sheets)
    }

    /// Another version of `node`: a few things are different, items keep their ids.
    fn next(&mut self, node: &Node) -> Node {
        let mut node = node.clone();
        name_kinds(&mut node);
        for _ in 0..1 + self.rng.below(4) {
            match self.rng.below(6) {
                0..=1 => {
                    let new = self.block();
                    let blocks = node.texts.entry(Arc::from("body")).or_default();
                    let at = self.rng.below(blocks.len() as u64 + 1) as usize;
                    match self.rng.below(3) {
                        0 => blocks.insert(at, new),
                        1 if at < blocks.len() => {
                            blocks.remove(at);
                        }
                        _ if at < blocks.len() => blocks[at].pieces.extend(new.pieces),
                        _ => {}
                    }
                }
                2..=3 => {
                    let new = Item { id: None, node: self.slide() };
                    let items = node.lists.entry(Arc::from("slides")).or_default();
                    let at = self.rng.below(items.len() as u64 + 1) as usize;
                    match self.rng.below(3) {
                        0 => items.insert(at, new),
                        1 if at < items.len() => {
                            items.remove(at);
                        }
                        _ if at < items.len() => {
                            let item = items.remove(at);
                            let to = self.rng.below(items.len() as u64 + 1) as usize;
                            items.insert(to, item);
                        }
                        _ => {}
                    }
                }
                _ => {
                    let value = Value::text(&self.word());
                    let Some(item) = node.lists.get_mut("sheets").and_then(|s| s.first_mut()) else { continue };
                    let grid = item.node.grids.get_mut(CELLS).expect("cells");
                    let row = self.rng.below(12);
                    if self.rng.one_in(2) {
                        grid.cells.insert((row, 1), Node::default().with("v", value));
                    } else {
                        // A row is put in (or taken out), as an app's engine does it: the cells below move.
                        let down = self.rng.one_in(2);
                        let cells = std::mem::take(&mut grid.cells).into_iter().filter(|((r, _), _)| down || *r != row);
                        let moved = |r: u64| if r < row { r } else if down { r + 1 } else { r - 1 };
                        grid.cells = cells.map(|((r, c), n)| ((moved(r), c), n)).collect();
                    }
                }
            }
        }
        node
    }
}

/// An app names the fields it knows, also where there is none.
fn name_kinds(node: &mut Node) {
    for block in node.texts.values_mut().flatten() {
        block.node.fields.entry(Arc::from("kind")).or_default();
        name_kinds(&mut block.node);
    }
    node.lists.values_mut().flatten().for_each(|i| name_kinds(&mut i.node));
}

#[test]
fn a_document_becomes_what_it_is_given() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let mut make = Make { rng: &mut rng, words: 0 };
        let mut r = Replica::new(person(0), 1);
        let mut history = vec![r.read()];
        for step in 0..8 {
            let target = if step == 0 || make.rng.one_in(6) { make.node() } else { make.next(&r.read()) };
            let before = r.heard_to(r.me());
            r.edit(step, false, |e| e.become_node(Owner::Root, &target)).expect("becomes");
            let now = r.read();
            let (x, y) = (format!("{:?}", now.clone().without_ids()), format!("{:?}", target.clone().without_ids()));
            let at = x.chars().zip(y.chars()).take_while(|(a, b)| a == b).count().saturating_sub(160);
            let near = |s: &str| s.chars().skip(at).take(420).collect::<String>();
            assert!(now.same(&target), "seed {seed}, step {step}:\n{}\n{}", near(&x), near(&y));
            let steps = r.steps_from(0).iter().map(|c| c.ops.len()).sum::<usize>();
            r.edit(step, true, |e| e.become_node(Owner::Root, &target)).expect("becomes");
            assert_eq!(r.steps_from(0).iter().map(|c| c.ops.len()).sum::<usize>(), steps, "it is that already");
            // (Two alike that change places are a step nobody sees.)
            if r.heard_to(r.me()) != before {
                history.push(now);
            }
        }
        // Undo goes back through every version, redo forth.
        for was in history.iter().rev().skip(1) {
            if r.undo(100) {
                assert!(r.read().same(was), "seed {seed}: undo\n{}\n{}", brief(&r.read()), brief(was));
            }
        }
        while r.redo(200) {}
        assert!(r.read().same(history.last().expect("a version")), "seed {seed}: redo");
    }
}

#[test]
fn a_small_change_is_a_small_step() {
    let mut r = Replica::new(person(0), 1);
    let page = |words: &str| Node::default().with_text("body", (0..200).map(|k| Block::plain(&format!("{k} {words}"))).collect());
    r.edit(1, false, |e| e.become_node(Owner::Root, &page("some words of a paragraph"))).expect("writes");
    let from = r.steps_from(0).iter().map(crate::Change::end).max().expect("steps");
    let mut target = page("some words of a paragraph");
    let block = &mut target.texts.get_mut("body").expect("body")[100];
    *block = Block::plain("100 some more words of a paragraph");
    r.edit(2, false, |e| e.become_node(Owner::Root, &target)).expect("changes");
    let steps: Vec<Op> = r.steps_from(from).into_iter().flat_map(|c| c.ops).collect();
    assert!(matches!(&steps[..], [Op::Insert { what: What::Text(t), .. }] if t.trim() == "more"), "{steps:?}");
}

#[test]
fn a_long_text_and_a_large_value_have_their_bounds() {
    let mut r = Replica::new(person(0), 1);
    let body = Place::new(Owner::Root, Kind::Text, "body");
    let long = "ä€𝄞x".repeat(20_000);
    r.edit(1, false, |e| e.text(&body, 0, &long, &Attrs::default())).expect("a long paste");
    assert_eq!(r.read().texts["body"][0].text(), long);
    assert!(r.steps_from(0).iter().all(|c| c.encode().len() <= crate::LINE_MAX));
    let big = Value::text(&"x".repeat(VALUE_MAX + 1));
    assert_eq!(r.edit(2, false, |e| e.set(Owner::Root, "f", big.clone())), Err(Refused::TooBig));
    let fits = Value::text(&"x".repeat(VALUE_MAX - 10));
    r.edit(3, false, |e| e.set(Owner::Root, "f", fits.clone())).expect("fits");
    while let Some(line) = r.line_to_add() {
        assert!(line.len() <= crate::LINE_MAX, "{}", line.len());
        let entry = crate::Entry { number: r.line() + 1, by: person(0), rights: 0, body: line };
        r.fold(&entry, &crate::sim::members(1)).expect("folds");
    }
    assert!(r.is_saved());
}

#[test]
fn an_app_leaves_alone_what_it_does_not_know() {
    let mut r = Replica::new(person(0), 1);
    let attrs = |names: &[&str]| Arc::new(names.iter().map(|n| (Name::from(*n), Value::Bool(true))).collect::<BTreeMap<_, _>>());
    let piece = |attrs| vec![Piece { text: "words".into(), attrs }];
    let mut newer = Block::default().with("kind", Value::text("p")).with("indent", Value::Int(3));
    newer.pieces = piece(attrs(&["bold", "spoken"]));
    let node = Node::default().with_text("body", vec![newer]).with("theme", Value::text("dark"));
    r.edit(1, false, |e| e.become_node(Owner::Root, &node)).expect("a newer app writes");
    let mut older = Block::default().with("kind", Value::Null);
    older.pieces = piece(attrs(&["italic"]));
    r.edit(2, false, |e| {
        e.knows_attributes(&["bold", "italic"]);
        e.become_node(Owner::Root, &Node::default().with_text("body", vec![older]))
    })
    .expect("an older app writes");
    let now = r.read();
    assert_eq!(now.fields["theme"], Value::text("dark"));
    let block = &now.texts["body"][0];
    assert_eq!(block.node.fields, [(Name::from("indent"), Value::Int(3))].into());
    assert_eq!(block.pieces, piece(attrs(&["italic", "spoken"])));
}
