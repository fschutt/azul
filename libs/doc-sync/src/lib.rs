//! Working together on a document: two people edit the same text, sheet or deck, at once or offline, and
//! nothing that was typed is lost. This crate is the core, without windows, threads, network or files.
//!
//! An app turns its model into a [`Node`] and back ([`Replica::edit`] with [`Edit::become_node`],
//! [`Replica::read`]), calls [`Session::tick`] from a thread, and implements six small traits: [`Log`],
//! [`Rights`], [`Peers`], [`Store`], [`Journal`], [`Device`].
//!
//! # How it merges
//!
//! **The log decides, the merge is for what is not in it yet.** A document has a log in its space (lane S:
//! sealed, signed lines in one order). Every client applies the same lines in the same order by the same
//! rules, so whoever has read as far has the same document, bit for bit (`gate.rs`). A person's own steps
//! before they are in the log, an evening offline, and what peers send in the meantime are merged on top
//! ([`Replica`]). For that the steps are made so that their order does not matter:
//!
//! - **Text** is a sequence whose characters have ids for good and hang on each other as a tree (Fugue).
//!   A deletion names the characters its author saw, so what somebody typed between them stays. Two
//!   people's words at one place do not mix letter by letter.
//! - **Formats** are ranges between two characters: what is typed inside one at the same time gets it.
//! - **Blocks, tables, slides, objects** are a tree: an item of a sequence has fields and sequences of its
//!   own. The rows and columns of a grid are sequences too, so a cell stays the same cell when somebody
//!   inserts a row, and a formula names rows and columns by id.
//! - **Fields** (a cell, the place of an object) are written whole. If neither of two authors had seen the
//!   other, the later one shows and the other stays beside it until somebody decides ([`Conflict`]).
//! - **An edit beats a deletion.** A row, a slide or an object somebody deleted while somebody else wrote
//!   in it stays; so does a paragraph that is deleted as a whole. The task store of azlin-pim has the same two
//!   rules for its records.
//! - **Undo** takes back the person's own steps and nothing else: a step can be marked as not done, and the
//!   document is what the steps that stand make of it.
//!
//! # Why not something else
//!
//! *Operational transformation* over the log's order would do for people who are online. A device that was
//! away for a month would transform a month of steps against a month of steps, and steps between peers
//! before the log has them would need a second algorithm. *A register per paragraph* loses one of two
//! people's words. *Automerge, Yrs, Loro* are good crates, each with its own format, a history that only
//! grows or a collection that must know every device, and no notion of who may write. Here the log already
//! says who wrote and in which order, which is what makes forgetting safe (below). *Merging the files* three
//! ways needs no log; it is what [`merge3`] does for a document that is not shared.
//!
//! # How it stays small
//!
//! Removed text and replaced values are kept as long as somebody may still name them. A snapshot line says
//! up to where everybody lets go (`State::cut`); the cut is moved back to a line that every later change
//! had seen, so no later step can touch what was let go of. After it a document has as many pieces as its
//! living parts need, however often it was edited. A device that was away for longer (45 days) finds the
//! place of its steps by what stands around them (`carry.rs`). Text that finds none at all is in the list
//! [`Replica::kept`].
//!
//! # A file that was changed outside
//!
//! The file stays the document. An app remembers the snapshot it wrote a file from
//! ([`Replica::snapshot`]). If the file is another one later, the difference between the two is a set of
//! steps like any other person's ([`Replica::merge_outside`]). Without the snapshot nothing is deleted.
//!
//! # Rights
//!
//! A line counts by the role its signer had, by the number of the signed list of members it was signed
//! with; that number never goes back within a log. So a viewer's line is refused by every client, and a
//! removed person's line is refused as soon as one line was signed after the removal. Steps from peers show
//! before the log has them; if their line is refused they are taken off again. Who may only comment writes in
//! the comments and takes back only what they wrote there. What a member with the right to write can do is
//! spoil the document (delete everything, let go of the past early); that is in the log under their name.
//!
//! A snapshot is believed when the line right behind what it covers names it, so that everybody who reads the
//! log has compared it with their own state. If somebody finds it wrong, whoever opened it reads the log again.
//!
//! One thing only the log can do ([`Entry::rights`]): refuse a line that names an entry the list of members
//! does not have, and a line of somebody who may not write one. Without that, one such line stops everybody.
//!
//! # What it does not do
//!
//! It seals and signs nothing: the log, the store and the peers do, and this crate believes them about who
//! wrote what. It does not read office files.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

mod carry;
mod comments;
mod diff;
mod edit;
mod formula;
mod gate;
mod id;
mod model;
mod op;
mod outside;
mod presence;
mod replica;
mod seq;
mod session;
mod state;
mod wire;

pub use comments::{Note, On, Thread};
pub use edit::{Edit, Refused};
pub use formula::column_name;
pub use gate::{Entry, Rights, Stop, HISTORY};
pub use id::{Actor, Id, Person};
pub use model::{Block, Grid, Item, Node, Piece, CELLS, NAME, SHEETS, SHEET_COLS, SHEET_ROWS};
pub use op::{Attrs, Change, Kind, Line, Name, Op, Owner, Part, Place, Side, Value, What, LEVEL, LINE_MAX, VALUE_MAX};
pub use outside::{merge3, Merged};
pub use presence::{Cursor, Message, Roster, Spot};
pub use replica::{Conflict, Kept, Replica, Unsent};
pub use session::{Added, Basis, Device, Journal, LinkError, Links, Log, Pace, Peers, Report, Reread, Session, Standing, Store};
pub use state::{Field, Role, Why};
pub use wire::Bad;

#[cfg(test)]
mod measure_test;
#[cfg(test)]
mod sim;
