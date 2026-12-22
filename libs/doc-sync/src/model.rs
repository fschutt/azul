//! A document as an app sees it: fields, texts, lists and grids, without steps and stamps.
//!
//! An app turns its own model into a [`Node`] and back. The names are the app's: a text document has the
//! text `body`, a deck the list `slides`, whose items have the text `notes` and the list `objects`, a
//! workbook the list [`SHEETS`], whose items have the field [`NAME`] and the grid [`CELLS`].
//!
//! Every block of a text begins with a mark, which has the block's fields (what kind it is, how it is
//! aligned) and may hold a grid (a table). Characters before the first mark are a block without an id: a
//! plain paragraph. A field that is not named is one the app does not know; one it knows and that is empty is
//! [`Value::Null`]. When two people edit at once, a block that shows no text (a picture, a table) can have
//! some behind it: the app shows it as a paragraph after the block.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    formula,
    id::Id,
    op::{Attrs, Kind, Name, Owner, Place, Value},
    state::State,
};

/// The list of sheets of a workbook; formulas look their names up here.
pub const SHEETS: &str = "sheets";
/// The field with a sheet's name.
pub const NAME: &str = "name";
/// The grid of a sheet.
pub const CELLS: &str = "cells";
/// The rows a grid without a count has.
pub const SHEET_ROWS: u64 = 1 << 20;
/// The columns a grid without a count has.
pub const SHEET_COLS: u64 = 1 << 14;

/// Something with fields, texts, lists and grids: the document, an item, a block, a cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub fields: BTreeMap<Name, Value>,
    pub texts: BTreeMap<Name, Vec<Block>>,
    pub lists: BTreeMap<Name, Vec<Item>>,
    pub grids: BTreeMap<Name, Grid>,
}

/// An item of a list. The id is for good; an app that keeps it gets moves right.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: Option<Id>,
    pub node: Node,
}

/// A paragraph, a heading, a picture, a table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub id: Option<Id>,
    pub node: Node,
    pub pieces: Vec<Piece>,
}

/// Characters with the same attributes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub text: String,
    pub attrs: Attrs,
}

/// Rows and columns, and the cells that are not empty, by row and column from 0. A sheet has no counts:
/// it goes on below and to the right of what is in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub rows: Option<u64>,
    pub cols: Option<u64>,
    pub cells: BTreeMap<(u64, u64), Node>,
}

impl Node {
    #[must_use]
    pub fn with(mut self, field: &str, value: Value) -> Node {
        self.fields.insert(Arc::from(field), value);
        self
    }

    #[must_use]
    pub fn with_text(mut self, name: &str, blocks: Vec<Block>) -> Node {
        self.texts.insert(Arc::from(name), blocks);
        self
    }

    #[must_use]
    pub fn with_list(mut self, name: &str, nodes: Vec<Node>) -> Node {
        let items = nodes.into_iter().map(|node| Item { id: None, node }).collect();
        self.lists.insert(Arc::from(name), items);
        self
    }

    #[must_use]
    pub fn with_grid(mut self, name: &str, grid: Grid) -> Node {
        self.grids.insert(Arc::from(name), grid);
        self
    }

    /// Nothing is in it: no field has a value and nothing is written in it.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.fields.values().all(|v| *v == Value::Null)
            && self.texts.values().flatten().all(|b| b.node.is_blank() && b.pieces.iter().all(|p| p.text.is_empty()))
            && self.lists.values().all(Vec::is_empty)
            && self.grids.is_empty()
    }

    /// Whether the two show the same, whatever their ids are.
    #[must_use]
    pub fn same(&self, other: &Node) -> bool {
        self.clone().without_ids() == other.clone().without_ids()
    }

    /// The node without ids, and without what says nothing.
    #[must_use]
    pub fn without_ids(mut self) -> Node {
        self.fields.retain(|_, v| *v != Value::Null);
        for blocks in self.texts.values_mut() {
            for b in blocks.iter_mut() {
                b.id = None;
                b.node = std::mem::take(&mut b.node).without_ids();
                b.pieces = joined(std::mem::take(&mut b.pieces));
            }
            if matches!(blocks.as_slice(), [b] if *b == Block::default()) {
                blocks.clear();
            }
        }
        self.texts.retain(|_, b| !b.is_empty());
        for items in self.lists.values_mut() {
            for item in items.iter_mut() {
                item.id = None;
                item.node = std::mem::take(&mut item.node).without_ids();
            }
        }
        self.lists.retain(|_, i| !i.is_empty());
        for grid in self.grids.values_mut() {
            for cell in grid.cells.values_mut() {
                *cell = std::mem::take(cell).without_ids();
            }
            grid.cells.retain(|_, c| !c.is_blank());
        }
        self
    }

    /// All the text in it, for a search or a count.
    #[must_use]
    pub fn all_text(&self) -> String {
        let mut out = String::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut String) {
        for value in self.fields.values() {
            if let Value::Text(t) = value {
                out.push_str(t);
                out.push('\n');
            }
        }
        for block in self.texts.values().flatten() {
            block.pieces.iter().for_each(|p| out.push_str(&p.text));
            out.push('\n');
            block.node.collect(out);
        }
        self.lists.values().flatten().for_each(|i| i.node.collect(out));
        self.grids.values().flat_map(|g| g.cells.values()).for_each(|c| c.collect(out));
    }
}

impl Block {
    /// A plain paragraph.
    #[must_use]
    pub fn plain(text: &str) -> Block {
        let pieces = if text.is_empty() { Vec::new() } else { vec![Piece { text: text.to_string(), attrs: Attrs::default() }] };
        Block { pieces, ..Block::default() }
    }

    #[must_use]
    pub fn with(mut self, field: &str, value: Value) -> Block {
        self.node.fields.insert(Arc::from(field), value);
        self
    }

    /// Its characters.
    #[must_use]
    pub fn text(&self) -> String {
        self.pieces.iter().map(|p| p.text.as_str()).collect()
    }
}

/// Pieces without empty ones and without two of the same attributes in a row.
pub(crate) fn joined(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for mut piece in pieces {
        if piece.attrs.values().any(|v| *v == Value::Null) {
            let attrs = piece.attrs.iter().filter(|(_, v)| **v != Value::Null);
            piece.attrs = Arc::new(attrs.map(|(k, v)| (k.clone(), v.clone())).collect());
        }
        match out.last_mut() {
            _ if piece.text.is_empty() => {}
            Some(last) if last.attrs == piece.attrs => last.text.push_str(&piece.text),
            _ => out.push(piece),
        }
    }
    out
}

/// The rows (`true`) or the columns of the grid `name`.
pub(crate) fn axis(owner: Owner, name: &str, rows: bool) -> Place {
    Place::new(owner, Kind::Axis, &format!("{name}.{}", if rows { "r" } else { "c" }))
}

/// The cells that have something, by the sequence their row is in.
pub(crate) fn cells_by_rows(state: &State) -> BTreeMap<Place, BTreeSet<(Id, Id)>> {
    let first = Owner::Cell(Id::default(), Id::default());
    let of_regs = state.regs.range((first, Arc::from(""))..).map(|((o, _), _)| *o);
    let of_places = state.places.range(Place { owner: first, kind: Kind::Text, name: Arc::from("") }..).map(|(p, _)| p.owner);
    let mut out: BTreeMap<Place, BTreeSet<(Id, Id)>> = BTreeMap::new();
    for owner in of_regs.chain(of_places) {
        if let Owner::Cell(row, col) = owner {
            if let Some(place) = state.home_of(row) {
                out.entry(place.clone()).or_default().insert((row, col));
            }
        }
    }
    out
}

/// What `owner` has and shows.
pub(crate) fn read(state: &State, owner: Owner) -> Node {
    node(state, owner, &cells_by_rows(state))
}

fn node(state: &State, owner: Owner, cells: &BTreeMap<Place, BTreeSet<(Id, Id)>>) -> Node {
    let mut out = Node::default();
    for (name, value) in state.fields(owner) {
        let value = if let Value::Formula(parts) = &value { Value::text(&formula::show(state, parts)) } else { value };
        out.fields.insert(name, value);
    }
    for (place, seq) in state.places_of(owner) {
        if place.name.starts_with('@') {
            continue;
        }
        match place.kind {
            Kind::Text => {
                out.texts.insert(place.name.clone(), blocks(state, place, cells));
            }
            Kind::List => {
                let items = state.segments(place).into_iter().flat_map(|s| (0..s.len).map(move |k| s.item.plus(k)));
                let items = items.map(|id| Item { id: Some(id), node: node(state, Owner::Item(id), cells) });
                out.lists.insert(place.name.clone(), items.collect());
            }
            Kind::Axis => {
                let Some(name) = place.name.strip_suffix(".r") else { continue };
                let cols = state.places.get(&axis(owner, name, false));
                // As many as a sheet has are no count: it is a sheet.
                let count = |n: u64, sheet: u64| Some(n).filter(|n| *n < sheet);
                let (rows, columns) = (seq.len(), cols.map_or(0, |c| c.len()));
                let mut grid = Grid {
                    rows: count(rows, SHEET_ROWS / 2),
                    cols: count(columns, SHEET_COLS / 2),
                    cells: BTreeMap::new(),
                };
                for (row, col) in cells.get(place).into_iter().flatten() {
                    let at = (seq.index_of(*row), cols.and_then(|c| c.index_of(*col)));
                    if let (Some((r, true)), Some((c, true))) = at {
                        let cell = node(state, Owner::Cell(*row, *col), cells);
                        if !cell.is_blank() {
                            grid.cells.insert((r, c), cell);
                        }
                    }
                }
                out.grids.insert(Arc::from(name), grid);
            }
        }
    }
    out
}

fn blocks(state: &State, place: &Place, cells: &BTreeMap<Place, BTreeSet<(Id, Id)>>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for seg in state.segments(place) {
        let Some(text) = seg.text else {
            for k in 0..seg.len {
                let id = seg.item.plus(k);
                out.push(Block { id: Some(id), node: node(state, Owner::Item(id), cells), pieces: Vec::new() });
            }
            continue;
        };
        if out.is_empty() {
            out.push(Block::default());
        }
        if let Some(block) = out.last_mut() {
            match block.pieces.last_mut() {
                Some(last) if last.attrs == seg.attrs => last.text.push_str(text),
                _ => block.pieces.push(Piece { text: text.to_string(), attrs: seg.attrs }),
            }
        }
    }
    out
}
