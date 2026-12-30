//! In which spaces of other accounts somebody is a guest, in SQLite.
//!
//! The rule stands in [`azlin_registry::as_guest`]. A row of this table is written and taken away in the step that writes the grant, so both
//! are there after a crash, or neither is.

use azlin_regbase::{AccountId, MemberId, SpaceId};
use azlin_registry::as_guest::{AsGuest, Stands};
use azlin_registry::canon::to_vec;
use azlin_registry::{PageLimit, StoreError};
use rusqlite::params;

use super::{read_back, rows_of, SqlRegistry};

impl SqlRegistry<'_> {
    /// Keeps what a row of a space says about a guest. `None`: the row is about something else.
    pub(super) fn put_guest(&self, said: Option<(AsGuest, Stands)>) -> Result<(), StoreError> {
        let Some((guest, stands)) = said else {
            return Ok(());
        };
        let write = match stands {
            Stands::There => {
                "insert or ignore into reg_as_guest(account, member, space) values(?1, ?2, ?3)"
            }
            Stands::Gone => {
                "delete from reg_as_guest where account = ?1 and member = ?2 and space = ?3"
            }
        };
        let AsGuest {
            account,
            member,
            space,
        } = guest;
        self.run(
            write,
            params![to_vec(&account), to_vec(&member), to_vec(&space)],
        )
    }

    /// The spaces of one person behind `after`, in the order of their numbers.
    pub(super) fn as_guest_behind(
        &self,
        (account, member): (&AccountId, &MemberId),
        after: Option<&SpaceId>,
        limit: PageLimit,
    ) -> Result<Vec<SpaceId>, StoreError> {
        // no bytes at all sort before every number
        let after = after.map_or_else(Vec::new, to_vec);
        let answer = self
            .conn
            .prepare_cached(
                "select space from reg_as_guest where account = ?1 and member = ?2 and space > ?3 \
                 order by space limit ?4",
            )
            .and_then(|mut ask| {
                let page = params![to_vec(account), to_vec(member), after, rows_of(limit)];
                let spaces = ask.query_map(page, |r| r.get(0))?;
                spaces.collect()
            });
        let found: Vec<Vec<u8>> = self.ran(answer)?;
        let spaces = found.iter();
        spaces
            .map(|bytes| read_back(bytes, "reg_as_guest"))
            .collect()
    }
}

#[cfg(test)]
#[path = "as_guest_test.rs"]
pub(super) mod tests;
