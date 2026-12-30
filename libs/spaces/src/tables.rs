//! The tables that travel beside an entry (planning/architecture.md section 5.9, short entries).
//!
//! A new key names the end of each log of the space. With 20,000 logs that is 1.4 MB, and every device reads
//! every entry of the member list. So the entry has only the hash and the length of the table. Whoever gets a
//! table compares both before he reads it.

use azlin_seams::{hash48, mutant, ByteCount};

use crate::admit::SpaceRefusal;
use crate::ops::{SpaceOp, TableName};

/// The hash domain of a table beside an entry of a member list.
const TABLE_DOMAIN: &str = "azlin-space-table-v1";

/// The longest table with the ends of the logs.
const ENDS_MOST: ByteCount = ByteCount::mib(4);

/// The longest table with the places of the guests: 1,024 accounts with a place each.
const GUESTS_MOST: ByteCount = ByteCount::kib(128);

impl TableName {
    /// The name of a table with these bytes.
    pub fn of(table: &[u8]) -> TableName {
        TableName {
            hash: hash48(TABLE_DOMAIN, &[table]),
            length: ByteCount::of_len(table.len()),
        }
    }
}

/// Whether the tables that came with an entry are the ones that it names: each one that it names is there with
/// these bytes, and no other one came along. Only a new key names tables.
///
/// `ends` is the table with the ends of the logs, `guests` the one with the places of the guests, both as they
/// travel. What stands in them is checked by whoever reads them.
///
/// # Errors
///
/// [`SpaceRefusal::TooBig`] for a table that is too long, whatever the entry says about it.
/// [`SpaceRefusal::AnotherTable`] for everything else.
///
/// Implements planning/architecture.md section 5.9 and section 5.13 (the logs of a space).
///
/// Caller: the node when a new key comes in (SPACES-APPLY); the device that gets a table back (CLIENT).
pub fn check_tables(
    op: &SpaceOp,
    ends: Option<&[u8]>,
    guests: Option<&[u8]>,
) -> Result<(), SpaceRefusal> {
    let (named_ends, named_guests) = match op {
        SpaceOp::Rekey { ends, guests, .. } => (*ends, *guests),
        SpaceOp::Create { .. }
        | SpaceOp::Grant { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => (None, None),
    };
    is_the_named(named_ends, ends, ENDS_MOST, "the table with the ends")?;
    is_the_named(
        named_guests,
        guests,
        GUESTS_MOST,
        "the table with the guests",
    )
}

fn is_the_named(
    named: Option<TableName>,
    came: Option<&[u8]>,
    most: ByteCount,
    what: &'static str,
) -> Result<(), SpaceRefusal> {
    if came.is_some_and(|table| ByteCount::of_len(table.len()) > most) {
        return Err(SpaceRefusal::TooBig(what));
    }
    if named == came.map(TableName::of) || mutant!("spaces_table_unchecked") {
        Ok(())
    } else {
        Err(SpaceRefusal::AnotherTable)
    }
}
