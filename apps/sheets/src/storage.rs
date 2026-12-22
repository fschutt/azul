//! Where workbooks live: FILES, in the per-user layout the S3 bucket will
//! have (the Azlin cloud storage split): `sheets/<uuid>.xlsx` and, beside it,
//! `sheets/<uuid>.json` - a small sidecar with what the `.xlsx` does not keep
//! (the title, the zoom, the sheet and cell the user was on). IronCalc keeps
//! column widths, row heights and frozen panes in the `.xlsx` itself.
//!
//! Every call goes through azlin-storage's [`Drive`] (a `LocalDrive` rooted at
//! the user's data folder today, an `S3Drive` later), and blocks: the app
//! calls these from an azul `Thread`, never from a callback.

use azul_storage::{Drive, DriveError};
use serde::{Deserialize, Serialize};

/// The folder of the workbooks under the data root.
pub const DIR: &str = "sheets";

/// A new workbook id: a v4-shaped UUID, lowercase and hyphenated, from the
/// one id mint of the Azlin apps (`azul_storage::ids::new_uuid`, INFRA6): it
/// names a file in the drive (an S3 bucket later), so no other launch or
/// device picks it.
#[must_use]
pub fn new_id() -> String {
    azul_storage::ids::new_uuid()
}

/// `sheets/<id>.xlsx`.
#[must_use]
pub fn xlsx_key(id: &str) -> String {
    format!("{DIR}/{id}.xlsx")
}

/// `sheets/<id>.json`.
#[must_use]
pub fn sidecar_key(id: &str) -> String {
    format!("{DIR}/{id}.json")
}

/// The UI state of a workbook that the `.xlsx` does not hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidecar {
    /// The name the user gave the workbook ("Budget 2027").
    pub title: String,
    /// Percent; 100 = actual size.
    pub zoom: u32,
    /// The sheet that was shown.
    pub sheet: u32,
    /// The active cell (row, column), 1-based.
    pub active: (i32, i32),
    /// The top-left scrolled cell (row, column), 1-based.
    pub top_left: (i32, i32),
    /// Last saved, seconds since 1970-01-01 UTC.
    pub modified: u64,
    /// The file the workbook was opened from on a desktop (a path the person picked or named): a save writes it back there too.
    /// `None` for a workbook made here, one the system handed over as a working copy, and every workbook on a phone.
    pub origin: Option<String>,
    /// What that file held when the app last read or wrote it ([`mark_of`]): a save does not write over what another app put there since.
    pub origin_seen: Option<u64>,
    /// The workbook in the data folder has changes that file does not have: it was written by itself, or the file could not be written.
    pub ahead: bool,
    /// The person saved, and the file did not take their version (another app had changed it, or this app cannot write all of it): they were
    /// told that it is here, so "Don't Save" leaves it here.
    pub apart: bool,
    /// The charts anchored in the workbook (`crate::charts`); a file written before charts were anchored has none.
    pub charts: Vec<crate::charts::ChartSpec>,
    /// The functions of the conditional formats (`crate::conditional_panel`), kept with the rules; a file written before has none.
    pub rule_texts: Vec<crate::conditional_panel::RuleText>,
}

impl Default for Sidecar {
    fn default() -> Self {
        Self {
            title: String::new(),
            zoom: 100,
            sheet: 0,
            active: (1, 1),
            top_left: (1, 1),
            modified: 0,
            origin: None,
            origin_seen: None,
            ahead: false,
            apart: false,
            charts: Vec::new(),
            rule_texts: Vec::new(),
        }
    }
}

impl Sidecar {
    /// A sidecar for a workbook called `title`, everything else at rest.
    #[must_use]
    pub fn titled(title: &str) -> Self {
        Self {
            title: title.to_string(),
            ..Self::default()
        }
    }
}

/// Now, in seconds since 1970-01-01 UTC (0 if the clock is before it).
#[must_use]
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Writes the workbook and its sidecar.
pub fn save(drive: &dyn Drive, id: &str, xlsx: &[u8], sidecar: &Sidecar) -> Result<(), DriveError> {
    let json = json_of(sidecar)?;
    drive.put(&xlsx_key(id), xlsx)?;
    drive.put(&sidecar_key(id), &json)
}

/// Writes the sidecar alone.
pub fn save_sidecar(drive: &dyn Drive, id: &str, sidecar: &Sidecar) -> Result<(), DriveError> {
    drive.put(&sidecar_key(id), &json_of(sidecar)?)
}

fn json_of(sidecar: &Sidecar) -> Result<Vec<u8>, DriveError> {
    serde_json::to_vec_pretty(sidecar).map_err(|e| DriveError::Protocol(format!("the sidecar: {e}")))
}

/// What a file holds, in one number (FNV-1a), the same on every device and in every version of the app. It tells whether another app
/// wrote a file since; it is no protection against somebody who wants two files to look the same.
#[must_use]
pub fn mark_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// The mark the file `sidecar` came from had the last time the app saw it: the one of the last write (in the data folder), else the one
/// of the open workbook, which is from the day it was opened.
#[must_use]
pub fn origin_seen(drive: &dyn Drive, id: &str, sidecar: &Sidecar) -> Option<u64> {
    let written = drive.get(&sidecar_key(id)).ok().and_then(|bytes| serde_json::from_slice::<Sidecar>(&bytes).ok());
    written.filter(|before| before.origin == sidecar.origin).and_then(|before| before.origin_seen).or(sidecar.origin_seen)
}

/// Whether the data folder has a version of `id` that the person saved and its file did not take ([`Sidecar::apart`]). A workbook there that
/// was not written by itself and is not what its file holds is such a version too, whatever its sidecar says: the versions of the app that
/// did not write by themselves left no word about it.
#[must_use]
pub fn stands_apart(drive: &dyn Drive, id: &str) -> bool {
    let Ok(sidecar) = read_sidecar(drive, id) else {
        return true;
    };
    if sidecar.apart || sidecar.ahead {
        return sidecar.apart;
    }
    match (sidecar.origin.as_ref(), drive.get(&xlsx_key(id))) {
        (Some(origin), Ok(here)) => std::fs::read(origin).map_or(true, |file| mark_of(&file) != mark_of(&here)),
        (Some(_), Err(DriveError::NotFound { .. })) | (None, _) => false,
        (Some(_), Err(_)) => true,
    }
}

/// Whether the file workbook `id` came from has the version in the data folder (a write that comes late leaves it alone then).
#[must_use]
pub fn origin_is_newest(drive: &dyn Drive, id: &str) -> bool {
    read_sidecar(drive, id).is_ok_and(|sidecar| sidecar.origin.is_some() && !sidecar.ahead && !sidecar.apart)
}

/// The file workbook `id` came from was written with an older version than the one in the data folder, and has the mark `seen` now.
pub fn origin_written(drive: &dyn Drive, id: &str, seen: Option<u64>) -> Result<(), DriveError> {
    let mut sidecar = read_sidecar(drive, id)?;
    sidecar.origin_seen = seen;
    save_sidecar(drive, id, &sidecar)
}

/// "Don't Save" for a workbook that has a file of its own: what was written by itself into the data folder goes, the workbook there is that
/// file again. Nothing happens when the data folder is not ahead of the file, when it has a version the person saved ([`Sidecar::apart`]),
/// or when the file cannot be read.
pub fn back_to_origin(drive: &dyn Drive, id: &str) -> Result<(), DriveError> {
    let mut sidecar = read_sidecar(drive, id)?;
    let Some(bytes) = sidecar.origin.as_ref().filter(|_| sidecar.ahead && !sidecar.apart).and_then(|path| std::fs::read(path).ok()) else {
        return Ok(());
    };
    sidecar.ahead = false;
    sidecar.origin_seen = Some(mark_of(&bytes));
    save(drive, id, &bytes, &sidecar)
}

/// The sidecar of `id`, or one titled by the id when it is missing or does
/// not parse (a workbook copied in by hand still opens).
fn read_sidecar(drive: &dyn Drive, id: &str) -> Result<Sidecar, DriveError> {
    match drive.get(&sidecar_key(id)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| Sidecar::titled(id))),
        Err(DriveError::NotFound { .. }) => Ok(Sidecar::titled(id)),
        Err(e) => Err(e),
    }
}

/// Reads the workbook and its sidecar.
pub fn load(drive: &dyn Drive, id: &str) -> Result<(Vec<u8>, Sidecar), DriveError> {
    let bytes = drive.get(&xlsx_key(id))?;
    Ok((bytes, read_sidecar(drive, id)?))
}

/// Every workbook under `sheets/`, newest first (by the sidecar's
/// `modified`, else the file's date).
pub fn list(drive: &dyn Drive) -> Result<Vec<(String, Sidecar)>, DriveError> {
    let prefix = format!("{DIR}/");
    let mut out = Vec::new();
    for object in &azul_storage::ops::list_folder_all(drive, &prefix)?.objects {
        let Some(id) = object.name().strip_suffix(".xlsx") else {
            continue;
        };
        let mut sidecar = read_sidecar(drive, id)?;
        if sidecar.modified == 0 {
            sidecar.modified = object.modified.unwrap_or(0);
        }
        out.push((id.to_string(), sidecar));
    }
    out.sort_by(|a, b| b.1.modified.cmp(&a.1.modified).then_with(|| a.0.cmp(&b.0)));
    Ok(out)
}

/// Where an export of the workbook goes: `sheets/exports/<name>.<ext>` - in
/// the data tree, through the drive, like every durable file (user ruling
/// 2026-10-02: no direct writes, the later S3 sync only diffs the tree).
#[must_use]
pub fn export_key(name: &str, ext: &str) -> String {
    format!("{DIR}/exports/{name}.{ext}")
}

/// A key as the user reads it: the file on disk for a local drive, else the
/// key.
#[must_use]
pub fn shown_path(drive: &dyn Drive, key: &str) -> String {
    drive
        .local_path(key)
        .map_or_else(|| key.to_string(), |p| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use azul_storage::LocalDrive;

    use super::*;

    /// A LocalDrive on a fresh temporary folder, removed on drop.
    struct TempDrive {
        drive: LocalDrive,
        root: PathBuf,
    }

    impl TempDrive {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("azsheets-storage-{}", new_id()));
            Self {
                drive: LocalDrive::new(root.clone()),
                root,
            }
        }
    }

    impl Drop for TempDrive {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_workbook_is_an_xlsx_and_a_json_sidecar_in_the_sheets_folder() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(id, id.to_lowercase());
        assert_eq!(xlsx_key(&id), format!("sheets/{id}.xlsx"));
        assert_eq!(sidecar_key("abc"), "sheets/abc.json");
        assert_ne!(new_id(), id);
    }

    #[test]
    fn the_sidecar_round_trips_through_json_and_fills_what_is_missing() {
        let sidecar = Sidecar {
            title: String::from("Budget 2027"),
            zoom: 125,
            sheet: 2,
            active: (7, 2),
            top_left: (3, 1),
            modified: 1_790_000_000,
            origin: Some(String::from("/home/me/Budget.xlsx")),
            origin_seen: Some(u64::MAX),
            ahead: true,
            apart: true,
            charts: Vec::new(),
            rule_texts: vec![crate::conditional_panel::RuleText::of(
                crate::engine::CellArea::spanning(0, 3, 2, 12, 2),
                "def style(value):\n    return None",
                false,
            )],
        };
        let json = serde_json::to_string(&sidecar).unwrap();
        assert_eq!(serde_json::from_str::<Sidecar>(&json).unwrap(), sidecar);
        let partial: Sidecar = serde_json::from_str(r#"{"title":"Old"}"#).unwrap();
        assert_eq!(partial.zoom, 100);
        assert_eq!(partial.active, (1, 1));
    }

    #[test]
    fn an_export_is_a_file_in_the_apps_folder_of_the_data_tree() {
        assert_eq!(export_key("Budget-2027", "csv"), "sheets/exports/Budget-2027.csv");
        let t = TempDrive::new();
        let key = export_key("x", "pdf");
        assert_eq!(
            shown_path(&t.drive, &key),
            t.root.join("sheets").join("exports").join("x.pdf").display().to_string()
        );
    }

    #[test]
    fn a_saved_workbook_loads_back_with_its_sidecar() {
        let t = TempDrive::new();
        let sidecar = Sidecar::titled("Trip");
        save(&t.drive, "w1", b"xlsx bytes", &sidecar).unwrap();
        let (bytes, back) = load(&t.drive, "w1").unwrap();
        assert_eq!(bytes, b"xlsx bytes");
        assert_eq!(back, sidecar);
        assert!(t.root.join("sheets").join("w1.xlsx").is_file());
        assert!(t.root.join("sheets").join("w1.json").is_file());
    }

    #[test]
    fn a_workbook_without_a_sidecar_is_titled_by_its_id() {
        let t = TempDrive::new();
        t.drive.put(&xlsx_key("bare"), b"x").unwrap();
        let (_, sidecar) = load(&t.drive, "bare").unwrap();
        assert_eq!(sidecar.title, "bare");
        assert!(matches!(
            load(&t.drive, "missing"),
            Err(DriveError::NotFound { .. })
        ));
    }

    #[test]
    fn the_list_has_every_workbook_newest_first_and_skips_other_files() {
        let t = TempDrive::new();
        assert!(list(&t.drive).unwrap().is_empty(), "no folder yet");
        for (id, modified) in [("old", 100), ("new", 300), ("mid", 200)] {
            let mut sidecar = Sidecar::titled(id);
            sidecar.modified = modified;
            save(&t.drive, id, b"x", &sidecar).unwrap();
        }
        t.drive.put("sheets/notes.txt", b"not a workbook").unwrap();
        let ids: Vec<String> = list(&t.drive)
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, vec!["new", "mid", "old"]);
    }
}
