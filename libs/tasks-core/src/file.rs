//! The files of a project.
//!
//! On the drive: `tasks/projects/<project>.json`, `tasks/<project>/<number>.json` for every number that was given to a task, and the log
//! `tasks/<project>` that the numbers come from. A file of a number is never deleted, so the number is never used again.

use std::collections::BTreeSet;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    ids::{ProjectId, Uid, MAX_NUMBER},
    project::Project,
    sheet::{Cell, Sheet},
    task::Task,
};

/// The version of the files that this program writes, and the newest that it reads.
pub const VERSION: u32 = 1;
/// The files of the projects of a group begin with this.
pub const PROJECTS: &str = "tasks/projects/";

/// What lies under a number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    /// The task that has the number. `None`: it has another number now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Task>,
    /// Other tasks that had it: whoever comes with the old number is shown them too.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub also: BTreeSet<Uid>,
}

/// The outside of every file.
#[derive(Debug, Serialize, Deserialize)]
struct Cover<T> {
    version: u32,
    /// The project and the number, so that a file that was put in another place is noticed.
    of: String,
    is: T,
}

/// Only the version, for files that this program cannot read otherwise.
#[derive(Deserialize)]
struct Version {
    version: u32,
}

/// What a file turned out to be.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read<T> {
    /// This.
    Is(T),
    /// A newer version of AzTasks wrote it. It is left alone.
    Newer(u32),
    /// Nobody can read it. It is left alone.
    Damaged(String),
}

/// The name of a project's file.
#[must_use]
pub fn project_name(project: ProjectId) -> String {
    format!("{PROJECTS}{project}.json")
}

/// The project whose file this is.
#[must_use]
pub fn project_of(name: &str) -> Option<ProjectId> {
    ProjectId::read(name.strip_prefix(PROJECTS)?.strip_suffix(".json")?).ok()
}

/// What the names of the files of a project's tasks begin with.
#[must_use]
pub fn tasks_of(project: ProjectId) -> String {
    format!("tasks/{project}/")
}

/// The name of the file of a number.
#[must_use]
pub fn slot_name(project: ProjectId, number: u64) -> String {
    format!("tasks/{project}/{number}.json")
}

/// The number whose file this is.
#[must_use]
pub fn number_of(project: ProjectId, name: &str) -> Option<u64> {
    let digits = name.strip_prefix(&tasks_of(project))?.strip_suffix(".json")?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|number| (1..=MAX_NUMBER).contains(number))
}

/// The name of the log that the numbers of a project come from.
#[must_use]
pub fn log_name(project: ProjectId) -> String {
    format!("tasks/{project}")
}

/// Any file with its cover.
pub(crate) fn write<T: Serialize>(of: &str, is: &T) -> Vec<u8> {
    // Nothing in these types can fail to be written: there is no map whose keys are no texts, and no writer that ends early.
    serde_json::to_vec(&Cover { version: VERSION, of: of.to_owned(), is }).unwrap_or_default()
}

/// Reads a file that [`write`] wrote for `of`.
pub(crate) fn read<T: DeserializeOwned>(of: &str, bytes: &[u8]) -> Read<T> {
    match serde_json::from_slice::<Version>(bytes) {
        Ok(Version { version }) if version > VERSION => return Read::Newer(version),
        Ok(_) => {}
        Err(why) => return Read::Damaged(why.to_string()),
    }
    match serde_json::from_slice::<Cover<T>>(bytes) {
        Ok(cover) if cover.of == of => Read::Is(cover.is),
        Ok(cover) => Read::Damaged(format!("it is the file of {} and lies at {of}", cover.of)),
        Err(why) => Read::Damaged(why.to_string()),
    }
}

/// Settles what was read, or says what is wrong with it.
fn settled<C: Cell>(sheet: &mut Sheet<C>) -> bool {
    let before = sheet.clone();
    sheet.settle();
    *sheet == before
}

/// A project's file.
#[must_use]
pub fn write_project(project: &Project) -> Vec<u8> {
    write(&project.id.to_string(), project)
}

/// Reads a project's file.
pub fn read_project(id: ProjectId, bytes: &[u8]) -> Read<Project> {
    match read::<Project>(&id.to_string(), bytes) {
        Read::Is(project) if project.id != id => Read::Damaged(format!("it is the project {}", project.id)),
        Read::Is(mut project) => {
            if settled(&mut project.sheet) {
                Read::Is(project)
            } else {
                Read::Damaged("its changes are out of order".to_owned())
            }
        }
        other => other,
    }
}

/// The file of a number.
#[must_use]
pub fn write_slot(project: ProjectId, number: u64, slot: &Slot) -> Vec<u8> {
    write(&format!("{project}/{number}"), slot)
}

/// Reads the file of a number.
pub fn read_slot(project: ProjectId, number: u64, bytes: &[u8]) -> Read<Slot> {
    match read::<Slot>(&format!("{project}/{number}"), bytes) {
        Read::Is(mut slot) => {
            if let Some(task) = &mut slot.task {
                if !settled(&mut task.sheet) {
                    return Read::Damaged("its changes are out of order".to_owned());
                }
                if slot.also.contains(&task.uid) {
                    return Read::Damaged("it names the same task twice".to_owned());
                }
            }
            Read::Is(slot)
        }
        other => other,
    }
}

#[cfg(test)]
#[path = "file_test.rs"]
mod tests;
