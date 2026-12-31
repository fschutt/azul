//! What the operator has said since the copy was made goes into the prepared database, before the first client gets in.
//!
//! Example: the copy is of Thursday noon. In the evening the key of the payments service was stolen, the operator ended it and signed a map
//! without it, and he locked an account. On Friday the servers burn down. In the rows of the copy the stolen key counts, and the account is open.
//!
//! The leader of every group brings such things in: the signed map with the map keys, the words that end a key, and the orders about accounts
//! ([`Bringer`], [`Operator`]). It looks once in five seconds, and for the orders once a minute. A storage that began with the rows of Thursday
//! would answer everybody in these seconds as on Thursday. So the same two looks are taken here, on the database that is not in use yet, and
//! every server that gets this database has them.
//!
//! What cannot be read stops the restore. The tables of the control database are read first, because the work on the database waits for nobody.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use azlin_proto::raft::Sure;
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::map::MapRefused;
use azlin_registry::dispatch::{Answer, Checks, Command};
use azlin_registry::{RegistryRead, StoreError};

use crate::s3d::map::MapState;
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::meta::registry::issue::{Leads, NoSigner, Signs};
use crate::s3d::meta::registry::map::{Bringer, Brought};
use crate::s3d::meta::registry::operator::{Operator, Row, Stopped, Table, Tables, PAGES_MOST};
use crate::s3d::meta::registry::{order, SqlRegistry};
use crate::s3d::NodeError;

/// The words of the operator, as this server has read them for the restore.
pub struct Says {
    /// The newest map and the map keys.
    pub maps: Arc<MapState>,
    pub orders: Orders,
}

/// The two tables of the control database with his orders.
#[derive(Debug, Default)]
pub struct Orders {
    ends: Vec<Vec<Row>>,
    accounts: Vec<Vec<Row>>,
}

impl Orders {
    /// Reads both tables.
    ///
    /// # Errors
    /// The database does not answer, or it does not have one of the tables. Nobody knows then who was locked. The leader of a storage that runs
    /// goes on without a table, because what it has brought in earlier is in the registry. Here it is not.
    pub async fn read(tables: &impl Tables) -> Result<Orders, String> {
        Ok(Orders {
            ends: pages(tables, Table::KeyEnds).await?,
            accounts: pages(tables, Table::AccountOrders).await?,
        })
    }

    const fn of(&self, table: Table) -> &Vec<Vec<Row>> {
        match table {
            Table::KeyEnds => &self.ends,
            Table::AccountOrders => &self.accounts,
        }
    }
}

/// The pages of a table, one more than the leader reads: then he says that there are too many.
async fn pages(tables: &impl Tables, table: Table) -> Result<Vec<Vec<Row>>, String> {
    let mut pages = Vec::new();
    let mut after = i64::MIN;
    for _ in 0..=PAGES_MOST {
        let page = match tables.page(table, after).await {
            Ok(page) => page,
            Err(Stopped::NoSuchTable(why)) => {
                return Err(format!(
                    "the control database has no table {}: is it the right one? If it is, `azctl schema apply` makes the table. Without it nobody knows which accounts and keys the operator has locked since: {why}",
                    table.name()
                ))
            }
            Err(Stopped::Waits(why)) => {
                return Err(format!(
                    "the table {} of the control database cannot be read, so nobody knows which accounts and keys the operator has locked since: {why}",
                    table.name()
                ))
            }
        };
        let Some(last) = page.last() else { break };
        after = last.at;
        pages.push(page);
    }
    Ok(pages)
}

impl Tables for Orders {
    async fn page(&self, table: Table, after: i64) -> Result<Vec<Row>, Stopped> {
        let behind = |page: &&Vec<Row>| page.first().is_some_and(|first| first.at > after);
        Ok(self
            .of(table)
            .iter()
            .find(behind)
            .cloned()
            .unwrap_or_default())
    }
}

/// Why the words of the operator did not get into the database.
#[derive(Debug, thiserror::Error)]
pub enum NotBrought {
    #[error("this server has no signed map that counts: there are two with one number, or none")]
    NoMap,
    #[error("the accounts of the copy do not take the newest map: {0:?}")]
    Map(MapRefused),
    #[error("the orders of the operator: {0}")]
    Rows(String),
}

/// The prepared database, with this server as its leader. It is its only copy, so an entry counts when it is written.
struct Prepared {
    db: Mutex<MetaDb>,
    me: u64,
    now: LeaderTime,
    /// The number of the last entry.
    index: AtomicU64,
    /// The first thing that went wrong. The two looks go on after a fault, because the next look would try again. Here there is none.
    fault: Mutex<Option<String>>,
}

impl Prepared {
    fn went_wrong(&self, why: &impl ToString) -> NodeError {
        let why = why.to_string();
        let mut fault = self.fault.lock().unwrap_or_else(PoisonError::into_inner);
        fault.get_or_insert_with(|| why.clone());
        NodeError::Internal(why)
    }

    fn applies(&self, order: &Command) -> Result<Answer, NodeError> {
        let mut entry = order::request_of_the_leader(order);
        let now = i64::try_from(self.now.as_secs()).map_err(|why| self.went_wrong(&why))?;
        // Nobody has to agree on the time here: the restore has compared this clock with the operator's.
        entry.stamp(now, Sure::Agreed);
        let index = self.index.fetch_add(1, Ordering::SeqCst).saturating_add(1);
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let applied = || {
            let tx = db.conn.unchecked_transaction()?;
            let said = MetaDb::apply_logged(&tx, index, Some(self.me), &entry, &db.checker)?;
            tx.commit()?;
            Ok::<_, MetaError>(said)
        };
        let said = applied().map_err(|why| self.went_wrong(&why))?;
        order::every_answer(said).map_err(|why| self.went_wrong(&why))
    }
}

impl Leads for Prepared {
    fn signs(&self) -> &dyn Signs {
        &NoSigner
    }

    fn now(&self) -> Result<LeaderTime, NodeError> {
        Ok(self.now)
    }

    async fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let read = rows(&SqlRegistry::new(&db.conn), &db.checker.checks());
        read.map_err(|why| self.went_wrong(&why))
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        self.applies(order)
    }
}

/// Brings into `db` what the operator has said. `last` is the number of the last entry of the group that is gone, and the entries of this look
/// follow it.
///
/// # Errors
/// See [`NotBrought`]. Then the database is not used.
pub fn first_look(
    db: MetaDb,
    says: &Says,
    me: u64,
    now: LeaderTime,
    last: u64,
) -> Result<MetaDb, NotBrought> {
    let prepared = Prepared {
        db: Mutex::new(db),
        me,
        now,
        index: AtomicU64::new(last),
        fault: Mutex::new(None),
    };
    // nothing in it waits: the tables were read before, and the database is a file
    futures::executor::block_on(looks(&prepared, says))?;
    let fault = prepared.fault.into_inner();
    match fault.unwrap_or_else(PoisonError::into_inner) {
        Some(why) => Err(NotBrought::Rows(why)),
        None => Ok(prepared
            .db
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)),
    }
}

/// The map first: the orders count by the map keys that come with it.
async fn looks(prepared: &Prepared, says: &Says) -> Result<(), NotBrought> {
    if says.maps.dispute().is_some() || says.maps.current().is_none() {
        return Err(NotBrought::NoMap);
    }
    let brought = Bringer::default().look(prepared, &says.maps).await;
    match brought.map_err(|why| NotBrought::Rows(why.to_string()))? {
        Brought::IsThere | Brought::Taken | Brought::TakenKeys => {}
        Brought::Waits | Brought::RefusedBefore => return Err(NotBrought::NoMap),
        // That is about the map keys alone, and the newest map is there. The first word of the root key for a number stays, as in a storage that runs.
        Brought::Refused(MapRefused::AnotherKeyWithThisNumber) => {}
        Brought::Refused(why) => return Err(NotBrought::Map(why)),
    }
    for notice in Operator::default().look(prepared, &says.orders).await {
        notice.write();
    }
    Ok(())
}

#[cfg(test)]
#[path = "first_look_test.rs"]
pub(super) mod tests;
