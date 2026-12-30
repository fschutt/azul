//! The files that a link opens. Nobody deletes one of them while a link opens it, so each file counts its links.
//!
//! The count changes in the step that makes, changes or ends the link. Example: Bob shares a folder with 40 files and Anna deletes one of them.
//! Her device hears that a link needs it. She ends the link, and in that step the 40 files are free again.
//!
//! A link whose time has passed still counts: no order says that it is over, and the one who made it can give it more time.

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{AccountId, Named, ObjectName, SpaceId};
use azlin_wire::verbs::LinkGrant;

use super::{not_there, Stop};
use crate::dispatch::sync::objects::{opened_by_a_link, LinkCount};
use crate::dispatch::sync::step::object_row;
use crate::share_rows::LinkNow;
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{ObjectAt, SyncFact, SyncRow};

/// How many links more, or fewer, open each file after one order. Two links that end in one order can open the same file, and its row is written
/// once.
#[derive(Default)]
pub(super) struct Files {
    links: BTreeMap<(SpaceId, ObjectName), i64>,
}

impl Files {
    /// A link begins to open these files. A file of which it opens three parts counts once.
    pub(super) fn opens(&mut self, space: SpaceId, manifest: &ObjectName, grants: &[LinkGrant]) {
        self.count(space, manifest, grants, 1);
    }

    /// A link ends to open its files.
    pub(super) fn lets_go(&mut self, row: &LinkNow) {
        let manifest = &row.what.header().manifest;
        let grants = row.parts.header().grants.as_slice();
        self.count(row.space(), manifest, grants, -1);
    }

    fn count(&mut self, space: SpaceId, manifest: &ObjectName, grants: &[LinkGrant], by: i64) {
        let grants = grants.iter().map(|grant| &grant.object);
        let names: BTreeSet<&ObjectName> = std::iter::once(manifest).chain(grants).collect();
        for name in names {
            let links = self.links.entry((space, name.clone())).or_default();
            *links = links.saturating_add(by);
        }
    }

    /// The rows of the files. A file that the link opened before and after the order stays as it is.
    pub(super) fn changes(
        self,
        view: &impl RegistryRead,
        account: AccountId,
    ) -> Result<Vec<Change>, Stop> {
        let mut changes = Vec::new();
        for ((space, name), links) in self.links {
            let count = match links {
                0 => continue,
                1.. => LinkCount::More,
                _ => LinkCount::Less,
            };
            let at = ObjectAt {
                account,
                space,
                name,
            };
            // The end of a link is written at once, also when the file is still on its way out of a copy: the row about it is here already.
            let named = match view.object(&at)? {
                Some(fact) => Some(Named {
                    name: at.name,
                    hash: fact.hash,
                }),
                None => object_row(view, &at)?.map(|row| row.object),
            };
            let change = match named {
                Some(named) => opened_by_a_link(view, account, space, &named, count)?,
                None => None,
            };
            match (change, count) {
                (Some(change), _) => changes.push(and_so_many_more(change, links)),
                (None, LinkCount::More) => return Err(not_there(view, account, space)?.into()),
                (None, LinkCount::Less) => {}
            }
        }
        Ok(changes)
    }
}

/// The first link is counted in `change`, and this counts the others.
fn and_so_many_more(mut change: Change, links: i64) -> Change {
    let others = u32::try_from(links.unsigned_abs().saturating_sub(1)).unwrap_or(u32::MAX);
    if let Change::PutSyncRow(SyncRow {
        fact: SyncFact::Object(_, row),
        ..
    }) = &mut change
    {
        row.links = if links > 0 {
            row.links.saturating_add(others)
        } else {
            row.links.saturating_sub(others)
        };
    }
    change
}
