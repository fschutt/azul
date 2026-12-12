//! The change file: one committed transaction, as row images (design sections 7.3 and 14.6).
//!
//! ```json
//! { "kind": "azerp-changes", "version": 1,
//!   "state": { "device": "d-7f3a", "seq": 41, "hlc": "2026-12-12T09:14:03.120Z-0007-d-7f3a",
//!              "rows": [ { "table": "journal_entries", "pk": ["je-1"], "op": "put",
//!                          "row": { "id": "je-1", "status": "POSTED" } },
//!                        { "table": "drafts", "pk": ["d-9"], "op": "del" } ] } }
//! ```
//!
//! A change file is written once and never changed. Replay does not run SQL: it puts the row images
//! in, so `CURRENT_TIMESTAMP` and the numbers are the same on every device.
//!
//! The envelope is the one of the scenes (`azlin-appkit`'s `app_state`): `kind`, `version`, `state`,
//! `deny_unknown_fields`, a text over the cap refused before it is parsed. The cap here is 1 MiB
//! ([`MAX_CHANGE_FILE_BYTES`]). A value of a row is the JSON of [`Val::to_json`].
//!
//! lane L4: owns this file. It adds the split of a large transaction into numbered parts.

use azul_appkit::app_state::{self, SceneState, StateError};
use azul_erp_core::db::Val;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::SyncError;
use crate::hlc::{valid_device_id, Hlc};
use crate::limits::MAX_CHANGE_FILE_BYTES;

/// The kind of the envelope: a file of another kind is refused by this name.
pub const CHANGE_KIND: &str = "azerp-changes";
/// The version of the change file this build writes and reads.
pub const CHANGE_VERSION: u32 = 1;

/// What a change does to a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    /// The row is there with this image (an insert or an update).
    Put,
    /// The row is gone.
    Del,
}

/// One row of a transaction: the table, the primary key, what happened, and the image after it.
#[derive(Clone, Debug, PartialEq)]
pub struct RowChange {
    /// The table.
    pub table: String,
    /// The primary key, one value per key column.
    pub pk: Vec<Val>,
    /// What happened.
    pub op: Op,
    /// The columns after the change; none for a delete. A file lists them by column name.
    pub row: Option<Vec<(String, Val)>>,
}

/// One committed transaction of one device. The device of `hlc` is `device`.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeFile {
    /// The device that wrote the file.
    pub device: String,
    /// The number of the file among the files of this device, from 1.
    pub seq: u64,
    /// The clock of the transaction.
    pub hlc: Hlc,
    /// The rows it wrote.
    pub rows: Vec<RowChange>,
}

/// The JSON of a change file's `state`. Public because it is the scene type of [`ChangeFile`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeScene {
    /// The device.
    pub device: String,
    /// The number of the file.
    pub seq: u64,
    /// The clock as text (see [`Hlc::to_text`]).
    pub hlc: String,
    /// The rows.
    pub rows: Vec<RowScene>,
}

/// The JSON of one row of a change file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowScene {
    /// The table.
    pub table: String,
    /// The primary key as JSON values.
    pub pk: Vec<Value>,
    /// What happened.
    pub op: Op,
    /// The columns after the change, as an object; absent for a delete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<Map<String, Value>>,
}

impl SceneState for ChangeFile {
    const KIND: &'static str = CHANGE_KIND;
    const VERSION: u32 = CHANGE_VERSION;
    type Scene = ChangeScene;

    fn to_scene(&self) -> ChangeScene {
        ChangeScene {
            device: self.device.clone(),
            seq: self.seq,
            hlc: self.hlc.to_text(),
            rows: self
                .rows
                .iter()
                .map(|change| RowScene {
                    table: change.table.clone(),
                    pk: change.pk.iter().map(Val::to_json).collect(),
                    op: change.op,
                    row: change.row.as_ref().map(|columns| {
                        columns.iter().map(|(name, value)| (name.clone(), value.to_json())).collect()
                    }),
                })
                .collect(),
        }
    }

    fn from_scene(scene: ChangeScene, _version: u32) -> Result<Self, String> {
        if !valid_device_id(&scene.device) {
            return Err("the device id is 1 to 64 letters, digits, - or _".to_string());
        }
        let hlc = Hlc::parse(&scene.hlc)?;
        if hlc.device != scene.device {
            return Err("the clock names another device than the file".to_string());
        }
        let mut rows = Vec::with_capacity(scene.rows.len());
        for (n, change) in scene.rows.into_iter().enumerate() {
            rows.push(row_change(n, change)?);
        }
        Ok(ChangeFile { device: scene.device, seq: scene.seq, hlc, rows })
    }
}

fn row_change(n: usize, change: RowScene) -> Result<RowChange, String> {
    if change.table.is_empty() {
        return Err(format!("row {n}: the table is empty"));
    }
    if change.pk.is_empty() {
        return Err(format!("row {n}: the primary key is empty"));
    }
    let pk = change
        .pk
        .iter()
        .map(Val::from_json)
        .collect::<Result<Vec<Val>, String>>()
        .map_err(|why| format!("row {n}: the primary key: {why}"))?;
    let row = match (change.op, change.row) {
        (Op::Put, Some(columns)) => {
            let mut image = Vec::with_capacity(columns.len());
            for (name, value) in columns {
                let converted = Val::from_json(&value).map_err(|why| format!("row {n}: column {name}: {why}"))?;
                image.push((name, converted));
            }
            Some(image)
        }
        (Op::Put, None) => return Err(format!("row {n}: a put needs the row")),
        (Op::Del, None) => None,
        (Op::Del, Some(_)) => return Err(format!("row {n}: a delete carries no row")),
    };
    Ok(RowChange { table: change.table, pk, op: change.op, row })
}

impl ChangeFile {
    /// The file as compact JSON text in its envelope.
    ///
    /// # Errors
    ///
    /// [`SyncError::TooLarge`] when the text is over [`MAX_CHANGE_FILE_BYTES`], [`SyncError::Format`]
    /// when it cannot be written.
    pub fn to_text(&self) -> Result<String, SyncError> {
        let text = app_state::encode(self).map_err(|error| SyncError::Format(error.to_string()))?;
        if text.len() > MAX_CHANGE_FILE_BYTES {
            return Err(SyncError::TooLarge { bytes: text.len(), cap: MAX_CHANGE_FILE_BYTES });
        }
        Ok(text)
    }

    /// The file of a text [`ChangeFile::to_text`] wrote. A text over the cap is refused before it is
    /// parsed.
    ///
    /// # Errors
    ///
    /// [`SyncError::TooLarge`], or [`SyncError::Format`] with the reason: not JSON, not an envelope,
    /// the wrong kind, a newer version, an unknown field, a value that is none of the database's.
    pub fn from_text(text: &str) -> Result<ChangeFile, SyncError> {
        app_state::decode_capped::<ChangeFile>(text, MAX_CHANGE_FILE_BYTES).map_err(|error| match error {
            StateError::TooLarge { bytes, cap } => SyncError::TooLarge { bytes, cap },
            other => SyncError::Format(other.to_string()),
        })
    }
}

#[cfg(test)]
#[path = "change_file_test.rs"]
mod change_file_test;
