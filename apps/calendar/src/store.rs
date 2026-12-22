//! Every durable write of AzCalendar - events, calendars, the settings, the To-Do bar's tasks,
//! exports - goes through the azlin-storage `Drive` (a `LocalDrive` on the data folder today,
//! the user's `S3Drive` later), on an azul `Thread`, never from a callback (DEDUP_EDITORS B2).
//!
//! A callback queues the write in one of two write-behind queues (`azul_pim::write_queue`,
//! AzTasks' queue: one write per key, one batch in flight, failures kept for a retry): the
//! calendar's data folder and the task store's folder (the same folder when a data folder was
//! named). A short timer hands each queue's batch to a file thread
//! (`azul_appkit::shared_folder`), which merges it with what another device wrote meanwhile; the
//! outcomes come back to the UI thread, which finishes the batch. The main window does not close
//! while a write waits.

use azcal_core::shared;
use azul_appkit::shared_folder::Rules;
use azul_pim::{task_merge, task_sync};

/// The events, the calendars and the settings in the calendar's data folder.
pub const DATA_RULES: Rules = Rules {
    prefixes: &shared::PREFIXES,
    reads: shared::is_merged,
    merged: shared::is_merged,
    merge: shared::merge_file,
    kind: shared::kind,
};

/// The To-Do bar's tasks in the task store.
pub const TASK_RULES: Rules = Rules {
    prefixes: &[task_sync::PREFIX],
    reads: task_sync::reads,
    merged: task_sync::reads,
    merge: task_merge::merge_file,
    kind: task_sync::kind,
};

/// The reply tag of a batch written into the calendar's data folder.
pub const TAG_DATA: u64 = 1;
/// The reply tag of a batch written into the task store.
pub const TAG_TASKS: u64 = 2;
/// The reply tag of an import file's read.
pub const TAG_IMPORT: u64 = 4;

/// The folder an export goes to, in the data folder (the data tree is what a sync sees).
pub const EXPORTS_DIR: &str = "exports";

/// The key an export named `file_name` (`Work.ics`) is written to: its file name alone, in
/// [`EXPORTS_DIR`].
#[must_use]
pub fn export_key(file_name: &str) -> String {
    let name = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim();
    let name = if name.is_empty() || name == "." || name == ".." {
        "AzCalendar.ics"
    } else {
        name
    };
    format!("{EXPORTS_DIR}/{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_goes_into_the_exports_folder_of_the_data_tree() {
        assert_eq!(export_key("Work.ics"), "exports/Work.ics");
        // Only a file name: no folders of its own, no way out of the tree.
        assert_eq!(export_key("../../etc/Work.ics"), "exports/Work.ics");
        assert_eq!(export_key("C:\\Users\\me\\Work.ics"), "exports/Work.ics");
        assert_eq!(export_key(""), "exports/AzCalendar.ics");
    }
}
