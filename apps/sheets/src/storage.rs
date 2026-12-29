//! Where workbooks live: FILES, in the per-user layout the S3 bucket will
//! have (the Azlin cloud storage split): `sheets/<uuid>.xlsx` and, beside it,
//! `sheets/<uuid>.json` - a small sidecar with what the `.xlsx` does not keep
//! (the title, the zoom, the sheet and cell the user was on). IronCalc keeps
//! column widths, row heights and frozen panes in the `.xlsx` itself.
//!
//! Every call goes through azlin-storage's [`Drive`] (a `LocalDrive` rooted at
//! the user's data folder today, an `S3Drive` later), and blocks: the app
//! calls these from an azul `Thread`, never from a callback.

use azul_appkit::{
    opened_from::{self, Kept},
    safe_write::{put_beside, Landed, Mark, Seen, Was},
};
use azul_storage::{file_name::FileName, Drive, DriveError};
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
///
/// The file is synced, so another device or another member of a team may have written it. What it says about files of this computer
/// is not read: [`Sidecar::origin`] and the three fields after it are this computer's word ([`OpenedFrom`]), and are not written into it.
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
    #[serde(skip)]
    pub origin: Option<String>,
    /// What that file held when the app last read or wrote it ([`mark_of`]): a save does not write over what another app put there since.
    #[serde(skip)]
    pub origin_seen: Option<u64>,
    /// The workbook in the data folder has changes that file does not have: it was written by itself, or the file could not be written.
    #[serde(skip)]
    pub ahead: bool,
    /// The person saved, and the file did not take their version (another app had changed it, or this app cannot write all of it): they were
    /// told that it is here, so "Don't Save" leaves it here. Or another device wrote the version that is here.
    #[serde(skip)]
    pub apart: bool,
    /// The charts anchored in the workbook (`crate::charts`); a file written before charts were anchored has none.
    pub charts: Vec<crate::charts::ChartSpec>,
    /// The functions of the conditional formats (`crate::conditional_panel`), kept with the rules; a file written before has none.
    pub rule_texts: Vec<crate::conditional_panel::RuleText>,
    /// What the workbook is called if it has to become one of its own, because another device changed the file. The window says it, which has
    /// the words, and it is not written. Empty: the title it has.
    #[serde(skip)]
    pub own_title: String,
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
            own_title: String::new(),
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

/// What this computer knows of the file a workbook was opened from: the fields of [`Sidecar`] that are not synced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct OpenedFrom {
    /// [`Sidecar::origin`].
    path: String,
    /// [`Sidecar::origin_seen`].
    seen: Option<u64>,
    /// [`Sidecar::ahead`].
    ahead: bool,
    /// [`Sidecar::apart`].
    apart: bool,
    /// The workbook in the data folder that the two words before are about. Another one there was written by another device.
    book: Mark,
}

/// Puts what this computer knows of the file of workbook `id` into its sidecar. `book` is the workbook in the data folder. When another
/// device wrote it, the file never had it, so it counts as a version that "Don't Save" leaves here.
fn put_file(drive: &dyn Drive, id: &str, sidecar: &mut Sidecar, book: Option<&Mark>) {
    match opened_from::read::<OpenedFrom>(drive, &sidecar_key(id)) {
        Kept::Nothing => {}
        Kept::This(file) => {
            let same = book == Some(&file.book);
            sidecar.origin = Some(file.path);
            sidecar.origin_seen = file.seen;
            sidecar.ahead = same && file.ahead;
            sidecar.apart = !same || file.apart;
        }
        Kept::Unreadable(why) => {
            eprintln!("[azsheets] the file the workbook came from is not known: {why}");
            sidecar.apart = true;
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

/// Writes the workbook and its sidecar, and gives the id they are under: `id`, or a new one when another device changed one of the two files
/// since the window saw them (`seen`). Then both workbooks are there. The person is told so, and "Don't Save" leaves theirs
/// ([`Sidecar::apart`]). The one with the new id is called [`Sidecar::own_title`], which says where it is from and when; it is `sidecar`'s title
/// then. `number`: [`Seen::number`] from when the workbook was sent.
///
/// A try that failed goes on under the same new id ([`home`]).
pub fn save(drive: &dyn Drive, seen: &Seen, id: &str, xlsx: &[u8], sidecar: &mut Sidecar, number: u64) -> Result<String, DriveError> {
    if write_both(drive, seen, id, xlsx, sidecar, number)? {
        return Ok(id.to_string());
    }
    let own = seen.part(&xlsx_key(id), &new_id(), number);
    sidecar.apart = sidecar.origin.is_some();
    if !sidecar.own_title.is_empty() {
        sidecar.title.clone_from(&sidecar.own_title);
    }
    if write_both(drive, seen, &own, xlsx, sidecar, number)? {
        return Ok(own);
    }
    Err(DriveError::Conflict { key: xlsx_key(&own) })
}

/// Writes both files of workbook `id` when they are what the window knows. `false`: another device changed one of them, and it was left as it
/// is. The sidecar counts like the workbook: it alone has the title, the charts and the rules' functions, and it can arrive first.
fn write_both(drive: &dyn Drive, seen: &Seen, id: &str, xlsx: &[u8], sidecar: &Sidecar, number: u64) -> Result<bool, DriveError> {
    if !seen.is_current(drive, &sidecar_key(id))? {
        return Ok(false);
    }
    let workbook = seen.write(drive, &xlsx_key(id), xlsx, number)?;
    Ok(matches!(workbook, Landed::Written(_)) && matches!(save_sidecar(drive, seen, id, sidecar, number)?, Landed::Written(_)))
}

/// Writes the sidecar alone, when it is still the one the window knows, and then what this computer knows of the workbook's file. A crash
/// between the two leaves the older word, which is about another workbook then: "Don't Save" leaves the workbook here.
pub fn save_sidecar(drive: &dyn Drive, seen: &Seen, id: &str, sidecar: &Sidecar, number: u64) -> Result<Landed, DriveError> {
    let landed = seen.write(drive, &sidecar_key(id), &json_of(sidecar)?, number)?;
    if let (Landed::Written(_), Some(path), Was::Known(book)) = (&landed, sidecar.origin.as_ref(), seen.known(&xlsx_key(id))) {
        let file = OpenedFrom { path: path.clone(), seen: sidecar.origin_seen, ahead: sidecar.ahead, apart: sidecar.apart, book };
        opened_from::write(drive, &sidecar_key(id), &file)?;
    }
    Ok(landed)
}

/// The id the write `number` of workbook `id` goes to: another one when [`save`] found out, after it was sent, that `id` is another device's.
#[must_use]
pub fn home(seen: &Seen, id: &str, number: u64) -> String {
    let mut id = id.to_string();
    // every step leads to an id that was made later
    while let Some(own) = seen.parted(&xlsx_key(&id), number) {
        id = own;
    }
    id
}

/// The sidecar of `id` as this window left it: the one in the data folder, or `last`, what the window wrote, when another device wrote there
/// since.
#[must_use]
pub fn known_sidecar(drive: &dyn Drive, seen: &Seen, id: &str, last: Option<&Sidecar>) -> Option<Sidecar> {
    own_sidecar(drive, seen, id).or_else(|| last.cloned())
}

/// The sidecar in the data folder, when it is the one the window knows.
fn own_sidecar(drive: &dyn Drive, seen: &Seen, id: &str) -> Option<Sidecar> {
    let key = sidecar_key(id);
    let bytes = drive.get(&key).ok().filter(|bytes| seen.known(&key) == Was::Known(Mark::of(bytes)))?;
    let mut sidecar = serde_json::from_slice(&bytes).ok()?;
    let book = match seen.known(&xlsx_key(id)) {
        Was::Known(book) => Some(book),
        Was::Absent => None,
    };
    put_file(drive, id, &mut sidecar, book.as_ref());
    Some(sidecar)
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

/// The mark the file `sidecar` came from had the last time the app saw it: the one of the last write (`before`), else the one of the open
/// workbook, which is from the day it was opened.
#[must_use]
pub fn origin_seen(before: Option<&Sidecar>, sidecar: &Sidecar) -> Option<u64> {
    before.filter(|before| before.origin == sidecar.origin).and_then(|before| before.origin_seen).or(sidecar.origin_seen)
}

/// Whether the data folder has a version of `id` that its file did not take and that "Don't Save" leaves here ([`Sidecar::apart`]): one the
/// person saved, or one of another device. A workbook there that was not written by itself and is not what its file holds is such a version
/// too, and so is one of which it cannot be said.
#[must_use]
pub fn stands_apart(drive: &dyn Drive, id: &str) -> bool {
    let file = match opened_from::read::<OpenedFrom>(drive, &sidecar_key(id)) {
        Kept::Nothing => return false,
        Kept::Unreadable(_) => return true,
        Kept::This(file) => file,
    };
    match drive.get(&xlsx_key(id)) {
        Ok(here) if file.book != Mark::of(&here) => true,
        Ok(_) if file.apart || file.ahead => file.apart,
        Ok(here) => std::fs::read(&file.path).map_or(true, |now| mark_of(&now) != mark_of(&here)),
        Err(DriveError::NotFound { .. }) => file.apart,
        Err(_) => true,
    }
}

/// Whether the file a workbook came from has the newest version, as its last write left it (a write that comes late leaves it alone then).
#[must_use]
pub fn origin_is_newest(before: &Sidecar) -> bool {
    before.origin.is_some() && !before.ahead && !before.apart
}

/// The file workbook `id` came from was written with an older version than the one in the data folder, and has the mark `mark` now.
/// `number`: the one of the version in the data folder, whose sidecar this is.
pub fn origin_written(drive: &dyn Drive, seen: &Seen, id: &str, mark: Option<u64>, number: u64) -> Result<(), DriveError> {
    let Some(mut sidecar) = own_sidecar(drive, seen, id) else {
        return Ok(());
    };
    sidecar.origin_seen = mark;
    save_sidecar(drive, seen, id, &sidecar, number).map(|_| ())
}

/// "Don't Save" for a workbook that has a file of its own: what was written by itself into the data folder goes, the workbook there is that
/// file again. Nothing happens when the data folder is not ahead of the file, when it has a version the person saved ([`Sidecar::apart`]),
/// when the file cannot be read, or when another device changed the workbook since: its version is not this window's to take back.
pub fn back_to_origin(drive: &dyn Drive, seen: &Seen, id: &str, number: u64) -> Result<(), DriveError> {
    let Some(mut sidecar) = own_sidecar(drive, seen, id) else {
        return Ok(());
    };
    let Some(bytes) = sidecar.origin.as_ref().filter(|_| sidecar.ahead && !sidecar.apart).and_then(|path| std::fs::read(path).ok()) else {
        return Ok(());
    };
    sidecar.ahead = false;
    sidecar.origin_seen = Some(mark_of(&bytes));
    write_both(drive, seen, id, &bytes, &sidecar, number).map(|_| ())
}

/// The sidecar of `id`, or one titled by the id when it is missing or does
/// not parse (a workbook copied in by hand still opens). For the list: it says
/// nothing of the file the workbook was opened from.
fn read_sidecar(drive: &dyn Drive, id: &str) -> Result<Sidecar, DriveError> {
    match drive.get(&sidecar_key(id)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| Sidecar::titled(id))),
        Err(DriveError::NotFound { .. }) => Ok(Sidecar::titled(id)),
        Err(e) => Err(e),
    }
}

/// The marks of the two files of a workbook, from the read whose content the window shows ([`shown`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    xlsx: Option<Mark>,
    sidecar: Option<Mark>,
}

/// Reads the workbook and its sidecar.
pub fn load(drive: &dyn Drive, id: &str) -> Result<(Vec<u8>, Sidecar, Marks), DriveError> {
    let bytes = drive.get(&xlsx_key(id))?;
    let (mut sidecar, mark) = match drive.get(&sidecar_key(id)) {
        Ok(json) => match serde_json::from_slice(&json) {
            Ok(sidecar) => (sidecar, Some(Mark::of(&json))),
            Err(why) => {
                // it may hold charts: it is kept beside, and one that cannot be moved is not known to the window, so a save leaves it
                let kept = put_beside(drive, &sidecar_key(id));
                eprintln!("[azsheets] {id}: the side file is damaged: {why}; {kept:?}");
                (Sidecar::titled(id), None)
            }
        },
        Err(DriveError::NotFound { .. }) => (Sidecar::titled(id), None),
        Err(e) => return Err(e),
    };
    let marks = Marks { xlsx: Some(Mark::of(&bytes)), sidecar: mark };
    put_file(drive, id, &mut sidecar, marks.xlsx.as_ref());
    Ok((bytes, sidecar, marks))
}

/// The window shows workbook `id` as it was read with `marks`: from now on it may write over exactly that. Said when it is shown, not when it
/// is read: a read that is not shown (the workbook was open already, the person cancelled) leaves what the window knows.
pub fn shown(seen: &Seen, id: &str, marks: Marks) {
    if let Some(mark) = marks.xlsx {
        seen.saw_mark(&xlsx_key(id), mark);
    }
    if let Some(mark) = marks.sidecar {
        seen.saw_mark(&sidecar_key(id), mark);
    }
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
pub fn export_key(title: &str, ext: &str) -> String {
    format!("{DIR}/exports/{}", FileName::of_title(title, "workbook", ext))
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
            own_title: String::new(),
        };
        let json = serde_json::to_string(&sidecar).unwrap();
        // what it says of the file on this computer is not in the synced file, and is not read from one
        let synced = Sidecar { origin: None, origin_seen: None, ahead: false, apart: false, ..sidecar };
        assert_eq!(serde_json::from_str::<Sidecar>(&json).unwrap(), synced);
        assert!(!json.contains("/home/me"), "{json}");
        let partial: Sidecar =
            serde_json::from_str(r#"{"title":"Old","origin":"/home/me/.ssh/config","origin_seen":7,"ahead":true,"apart":true}"#).unwrap();
        assert_eq!(partial.zoom, 100);
        assert_eq!(partial.active, (1, 1));
        assert_eq!((partial.origin, partial.origin_seen, partial.ahead, partial.apart), (None, None, false, false));
    }

    #[test]
    fn an_export_is_a_file_in_the_apps_folder_of_the_data_tree() {
        assert_eq!(export_key("Budget-2027", "csv"), "sheets/exports/Budget-2027.csv");
        assert_eq!(export_key("Budget 2027 / Q1", "csv"), "sheets/exports/Budget 2027 _ Q1.csv");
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
        assert_eq!(save(&t.drive, &Seen::default(), "w1", b"xlsx bytes", &mut sidecar.clone(), 1).unwrap(), "w1");
        let (bytes, back, _) = load(&t.drive, "w1").unwrap();
        assert_eq!(bytes, b"xlsx bytes");
        assert_eq!(back, sidecar);
        assert!(t.root.join("sheets").join("w1.xlsx").is_file());
        assert!(t.root.join("sheets").join("w1.json").is_file());
    }

    #[test]
    fn a_workbook_that_another_device_changed_is_not_written_over() {
        let t = TempDrive::new();
        let (seen, sidecar) = (Seen::default(), Sidecar::titled("Trip"));
        let put = |id: &str, bytes: &[u8]| {
            let number = seen.number();
            save(&t.drive, &seen, &home(&seen, id, number), bytes, &mut sidecar.clone(), number).unwrap()
        };
        assert_eq!(put("w1", b"one"), "w1");
        assert_eq!(put("w1", b"two"), "w1", "its own write is known");
        t.drive.put(&xlsx_key("w1"), b"theirs").unwrap();
        let own = put("w1", b"three");
        assert_ne!(own, "w1");
        assert_eq!(load(&t.drive, "w1").unwrap().0, b"theirs");
        let (bytes, stored, _) = load(&t.drive, &own).unwrap();
        assert_eq!((bytes.as_slice(), &stored), (b"three".as_slice(), &sidecar));
        assert_eq!(put("w1", b"four"), own, "a save that was sent before the window knew makes no third workbook");
        assert_eq!(put(&own, b"five"), own, "from here on it is its own workbook");
        // changed again, now under the new id: a write sent under the first id finds the last one
        t.drive.put(&xlsx_key(&own), b"theirs too").unwrap();
        let third = put(&own, b"six");
        assert!(third != own && third != "w1");
        assert_eq!(put("w1", b"seven"), third);
        assert_eq!(load(&t.drive, &own).unwrap().0, b"theirs too");
        // the window that shows the other one may change it
        let before = seen.number();
        let (bytes, _, marks) = load(&t.drive, "w1").unwrap();
        assert_eq!(bytes, b"theirs");
        shown(&seen, "w1", marks);
        assert_eq!(put("w1", b"eight"), "w1");
        assert_eq!(home(&seen, "w1", before), third, "what was sent before is of the text the window had then");
    }

    #[test]
    fn a_read_that_is_not_shown_gives_no_leave_to_write_over_it() {
        let t = TempDrive::new();
        let (seen, mut sidecar) = (Seen::default(), Sidecar::titled("Trip"));
        save(&t.drive, &seen, "w1", b"one", &mut sidecar, seen.number()).unwrap();
        t.drive.put(&xlsx_key("w1"), b"theirs").unwrap();
        let _ = load(&t.drive, "w1").unwrap();
        assert_ne!(save(&t.drive, &seen, "w1", b"two", &mut sidecar, seen.number()).unwrap(), "w1");
        assert_eq!(load(&t.drive, "w1").unwrap().0, b"theirs");
    }

    #[test]
    fn the_charts_of_another_device_that_arrived_before_its_workbook_stay() {
        let t = TempDrive::new();
        let (seen, mut sidecar) = (Seen::default(), Sidecar::titled("Trip"));
        save(&t.drive, &seen, "w1", b"one", &mut sidecar, seen.number()).unwrap();
        let theirs = Sidecar::titled("Their title");
        t.drive.put(&sidecar_key("w1"), &json_of(&theirs).unwrap()).unwrap();
        assert_ne!(save(&t.drive, &seen, "w1", b"two", &mut sidecar, seen.number()).unwrap(), "w1");
        let (bytes, stored, _) = load(&t.drive, "w1").unwrap();
        assert_eq!((bytes.as_slice(), stored), (b"one".as_slice(), theirs));
    }

    #[test]
    fn a_workbook_without_a_sidecar_is_titled_by_its_id() {
        let t = TempDrive::new();
        t.drive.put(&xlsx_key("bare"), b"x").unwrap();
        let (_, sidecar, _) = load(&t.drive, "bare").unwrap();
        assert_eq!(sidecar.title, "bare");
        assert!(matches!(
            load(&t.drive, "missing"),
            Err(DriveError::NotFound { .. })
        ));
    }

    #[test]
    fn a_damaged_sidecar_is_kept_when_the_workbook_is_saved() {
        let t = TempDrive::new();
        t.drive.put(&xlsx_key("w1"), b"one").unwrap();
        t.drive.put(&sidecar_key("w1"), br#"{"title": "Trip", "charts": [{"#).unwrap();
        let seen = Seen::default();
        let (_, mut sidecar, marks) = load(&t.drive, "w1").unwrap();
        shown(&seen, "w1", marks);
        assert_eq!(save(&t.drive, &seen, "w1", b"two", &mut sidecar, seen.number()).unwrap(), "w1");
        let kept: Vec<Vec<u8>> = std::fs::read_dir(t.root.join(DIR))
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".damaged-"))
            .map(|entry| std::fs::read(entry.path()).unwrap())
            .collect();
        assert_eq!(kept, [br#"{"title": "Trip", "charts": [{"#.to_vec()]);
    }

    #[test]
    fn the_list_has_every_workbook_newest_first_and_skips_other_files() {
        let t = TempDrive::new();
        assert!(list(&t.drive).unwrap().is_empty(), "no folder yet");
        for (id, modified) in [("old", 100), ("new", 300), ("mid", 200)] {
            let mut sidecar = Sidecar::titled(id);
            sidecar.modified = modified;
            save(&t.drive, &Seen::default(), id, b"x", &mut sidecar, 1).unwrap();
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
