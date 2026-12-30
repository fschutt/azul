//! Rows of the registry, all read from one state of the database.
//!
//! Example: somebody asks for the links of a folder. Whether he may see them and the links themselves come from the
//! same state. If the first look were at one state and the second at the next, a person who was taken out in between
//! would still get the newest list.

use azlin_registry::{RegistryRead, StoreError};
use rusqlite::Connection;

use super::super::db::MetaError;
use super::super::sm::StateMachine;
use super::SqlRegistry;

/// Reads with `rows` from one state of this server's copy.
///
/// # Errors
/// The database did not answer in time, or is damaged. That is never "there is no such row".
pub async fn look<T: Send + 'static>(
    sm: &StateMachine,
    rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, MetaError> {
    sm.read(move |db| in_one_state(&db.conn, rows)).await
}

/// The same on a connection that has begun a transaction.
pub(super) fn in_one_state<T>(
    conn: &Connection,
    rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError>,
) -> Result<T, MetaError> {
    if conn.is_autocommit() {
        // each question would then see a state of its own
        return Err(MetaError::Unread(
            "the read of the registry has no transaction".into(),
        ));
    }
    let registry = SqlRegistry::new(conn);
    rows(&registry).map_err(|error| registry.why(error))
}
