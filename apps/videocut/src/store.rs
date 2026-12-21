//! Where a project lives: files on a Drive, in the per-user layout the S3
//! bucket will have (the azlin cloud storage split) -
//!
//! ```text
//! videocut/<uuid>/project.json     the project (media bin + sequence)
//! videocut/<uuid>/media/<name>     media copied into the project (the sample clips)
//! videocut/<uuid>/exports/<name>   exports
//! ```
//!
//! Today the Drive is a `LocalDrive` on the user's data folder; an
//! `S3Drive` replaces it with no other change. Every call blocks, so the app
//! makes them on an azul `Thread`, never in a callback.

use azul_pim::write_queue::WriteQueue;
use azul_storage::Drive;

use crate::model::Project;

/// The app's folder at the root of the user's data.
pub const APP_FOLDER: &str = "videocut";

/// `name` as one key segment: no separators.
fn segment(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '-' } else { c })
        .collect();
    if clean.is_empty() {
        String::from("unnamed")
    } else {
        clean
    }
}

/// The key of project `id`'s `project.json`.
#[must_use]
pub fn project_key(id: &str) -> String {
    format!("{APP_FOLDER}/{}/project.json", segment(id))
}

/// The key of a media file `name` copied into project `id`.
#[must_use]
pub fn media_key(id: &str, name: &str) -> String {
    format!("{APP_FOLDER}/{}/media/{}", segment(id), segment(name))
}

/// The key of an export `name` of project `id`.
#[must_use]
pub fn export_key(id: &str, name: &str) -> String {
    format!("{APP_FOLDER}/{}/exports/{}", segment(id), segment(name))
}

/// The project id of a `project.json` key, `None` for any other key.
#[must_use]
pub fn project_id_of(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(APP_FOLDER)?.strip_prefix('/')?;
    let (id, file) = rest.split_once('/')?;
    (file == "project.json" && !id.is_empty()).then_some(id)
}

/// Queues a save of `project.json` on the app's write queue.
pub fn queue_project(queue: &mut WriteQueue, project: &Project) {
    queue.put(project_key(&project.id), project.to_json().into_bytes());
}

/// Writes `project.json`.
pub fn save_project(drive: &dyn Drive, project: &Project) -> Result<(), String> {
    drive
        .put(&project_key(&project.id), project.to_json().as_bytes())
        .map_err(|e| format!("saving the project failed: {e}"))
}

/// Reads project `id`.
pub fn load_project(drive: &dyn Drive, id: &str) -> Result<Project, String> {
    let bytes = drive
        .get(&project_key(id))
        .map_err(|e| format!("reading the project failed: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| String::from("project.json is not UTF-8"))?;
    Project::from_json(&text)
}

/// The project saved last: what a start without a project opens (of two saved in the same second,
/// or on a drive that knows no times, the first id).
pub fn newest_project(drive: &dyn Drive) -> Result<Option<String>, String> {
    let objects = azul_storage::ops::list_all(drive, &format!("{APP_FOLDER}/"))
        .map_err(|e| format!("listing the projects failed: {e}"))?;
    Ok(newest_of(objects.iter().map(|o| (o.key.as_str(), o.modified))))
}

fn newest_of<'a>(objects: impl Iterator<Item = (&'a str, Option<u64>)>) -> Option<String> {
    objects
        .filter_map(|(key, modified)| Some((project_id_of(key)?, modified)))
        .min_by_key(|(id, modified)| (std::cmp::Reverse(*modified), *id))
        .map(|(id, _)| id.to_string())
}

/// The key for a new export `name`.`extension` of project `id`: an export already there keeps its
/// file, the new one gets a number ("Film 2.mp4").
#[must_use]
pub fn free_export_key(drive: &dyn Drive, id: &str, name: &str, extension: &str) -> String {
    /// After this many the last number is used again.
    const MOST: u32 = 10_000;
    let key = |n: u32| {
        let file = if n == 1 { format!("{name}.{extension}") } else { format!("{name} {n}.{extension}") };
        export_key(id, &file)
    };
    // The sound lies beside the video under the same name: it is not to land on another export's.
    let sound = |k: &str| format!("{}.wav", k.rsplit_once('.').map_or(k, |(name, _)| name));
    (1..MOST)
        .map(key)
        .find(|k| drive.head(k).is_err() && drive.head(&sound(k)).is_err())
        .unwrap_or_else(|| key(MOST))
}

/// The ids of every project on `drive`.
pub fn list_projects(drive: &dyn Drive) -> Result<Vec<String>, String> {
    let objects = azul_storage::ops::list_all(drive, &format!("{APP_FOLDER}/"))
        .map_err(|e| format!("listing the projects failed: {e}"))?;
    Ok(objects
        .iter()
        .filter_map(|o| project_id_of(&o.key))
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
