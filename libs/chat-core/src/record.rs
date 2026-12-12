//! One record of a conversation as the store and the backup keep it: the id, who wrote it, and what it says.

use azul_room_core::chatroom::RoomEntry;
use azul_room_core::entry::Entry;
use serde::{Deserialize, Serialize};

/// A record: written once, never changed. An edit or a delete is a record of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    /// The writer's device id.
    pub sender: String,
    pub entry: Entry,
}

impl Record {
    /// The record a room's opened entry is.
    pub fn of(entry: &RoomEntry) -> Record {
        Record { id: entry.id.clone(), sender: entry.sender.clone(), entry: entry.entry.clone() }
    }

    /// When it was written and its id: the order every device agrees on.
    pub fn order(&self) -> (u64, &str) {
        (self.entry.ts, &self.id)
    }
}
