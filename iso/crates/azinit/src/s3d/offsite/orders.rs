//! What the store and the program that has the login of the off-site target say to each other.
//!
//! Each order has a connection of its own ([`talk`]). The bytes of a file follow the order or the
//! answer in pieces.

use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncRead;

use super::dav::{Capabilities, DavError, LISTING_MAX};
use crate::s3d::node_rows::talk;

/// The most bytes of an order without the file.
pub const ORDER_MAX: usize = 16 << 10;
/// The most bytes of an answer without a file: the names of a directory are the longest one.
const ANSWER_MAX: usize = 2 * LISTING_MAX.get() as usize;

/// An order of the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    /// The directory of the group, empty for the root ([`super::layout::is_group`]). The names in
    /// `what` are below it.
    pub group: String,
    pub what: What,
}

/// What is to be done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum What {
    /// Look what the target is, and make the directory of the group.
    Probe,
    /// Store the `bytes` bytes that follow at `path`, the name of a part.
    Put {
        path: String,
        bytes: u64,
    },
    /// The part of `path` takes its place.
    Whole {
        path: String,
    },
    /// Send the file at `path`, or its bytes `range.0..=range.1`. More than `most` is an error.
    Get {
        path: String,
        range: Option<(u64, u64)>,
        most: u64,
    },
    /// Send the file at `path` as it comes. `bytes` is how large it should be: the time limit counts
    /// from it.
    Read {
        path: String,
        bytes: u64,
    },
    Delete {
        path: String,
    },
    /// Say the names in the directory `dir`.
    List {
        dir: String,
    },
}

/// What the program says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Answer {
    Done,
    /// The version was in the copy already, and its part is gone ([`super::dav::Placed`]).
    ThereAlready,
    Target(Capabilities),
    Names(Vec<String>),
    /// The bytes follow.
    File,
    /// The target does not have this file.
    NoFile,
    Failed(DavError),
}

/// Reads an answer without the file.
///
/// # Errors
/// The program is gone, or it says something else.
pub async fn hear(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Answer> {
    talk::take(from, ANSWER_MAX).await
}
