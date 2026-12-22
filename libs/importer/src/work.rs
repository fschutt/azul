//! The jobs of the import window, without a window: look around, read and plan, import, undo. Each runs on a thread and hands back plain
//! data.

use std::path::{Path, PathBuf};

use azul_appkit::{
    job::{Failure, Token},
    phrase::{Phrase, Text},
};
use azul_storage::{Drive, LocalDrive};

use crate::{
    archive::Bundle,
    model::Kind,
    plan::{self, Failed, Places, Plan, Shown},
    run::{self, Ended, Outcome, Run, Undone},
    sources::{self, Words},
};

/// The folder the browser extension saves to, in the downloads folder.
pub const DRAIN_FOLDER: &str = "Drain";

/// What the window shows before a file is chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// The folder of the extension and how many runs are in it.
    pub drain: Option<(PathBuf, usize)>,
    pub runs: Vec<Run>,
}

/// A plan with the files it reads from.
#[derive(Debug)]
pub struct Ready {
    pub bundle: Bundle,
    pub plan: Plan,
}

/// An import that ended.
#[derive(Debug)]
pub struct Finished {
    pub plan: Plan,
    pub outcome: Outcome,
}

fn failed(e: Failed) -> Failure {
    match e {
        Failed::Stopped(stop) => Failure::Stopped(stop),
        Failed::Busy => Failure::Said(Text::key("azimport-busy")),
        Failed::Data(said) => Failure::Said(Text::from(Phrase::new("azimport-failed").arg("why", said))),
    }
}

/// The past imports of the app and the extension's folder, when there is one with a finished run in it.
#[must_use]
pub fn look(places: &Places, app: &str, downloads: Option<&Path>) -> Look {
    let drain = downloads.map(|d| d.join(DRAIN_FOLDER)).filter(|d| d.is_dir()).map(|dir| {
        // Drain/<service>/<run>/drain.json
        let folders = |dir: &Path| -> Vec<PathBuf> {
            std::fs::read_dir(dir).map(|l| l.flatten().take(1_000).filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()).unwrap_or_default()
        };
        let runs = folders(&dir).iter().flat_map(|service| folders(service)).filter(|run| run.join("drain.json").is_file()).count();
        (dir, runs)
    });
    Look { drain: drain.filter(|(_, runs)| *runs > 0), runs: run::runs(places, app).into_iter().filter(|r| r.items > 0 || r.ended == Ended::Running).collect() }
}

/// Reads the picked files and compares them with what is there.
///
/// # Errors
///
/// Stopped, or the app's own data could not be read.
pub fn read(picked: &[PathBuf], kinds: &[Kind], places: &Places, words: &Words, token: &Token) -> Result<Ready, Failure> {
    let mut bundle = Bundle::open(picked, token)?;
    let now = chrono::Local::now().naive_local();
    let found = sources::read(&mut bundle, kinds, words, now, token)?;
    let plan = plan::plan(found, &mut bundle, kinds, places, token).map_err(failed)?;
    Ok(Ready { bundle, plan })
}

/// Writes the plan. `stop` is the person's Stop button: what was written until then stays, and is in the outcome.
///
/// # Errors
///
/// The journal could not be written: nothing was imported.
pub fn import(mut ready: Ready, places: &Places, app: &str, copies: bool, stop: &Token) -> Result<Finished, Failure> {
    let outcome = run::apply(&ready.plan, &mut ready.bundle, places, app, copies, stop).map_err(failed)?;
    Ok(Finished { plan: ready.plan, outcome })
}

/// Takes an import back.
///
/// # Errors
///
/// Its journal cannot be read: nothing was removed.
pub fn undo(places: &Places, app: &str, id: &str, token: &Token) -> Result<Undone, Failure> {
    run::undo(places, app, id, token).map_err(failed)
}

/// Keeps the report beside the journal of its import.
pub fn keep_report(places: &Places, app: &str, id: &str, text: &str) {
    let _ = places.data.put(&format!("imports/{app}/{id}/report.txt"), text.as_bytes());
}

/// The drives of an app whose data is under `data`; `documents` and `pictures` for the apps that take files.
#[must_use]
pub fn places(data: std::sync::Arc<dyn Drive>, documents: Option<PathBuf>, pictures: Option<PathBuf>) -> Places {
    // the person's own folders: no bookkeeping of ours in them
    let folder = |path: PathBuf| -> std::sync::Arc<dyn Drive> { std::sync::Arc::new(LocalDrive::without_manifest(path)) };
    Places { data, documents: documents.map(folder), pictures: pictures.map(folder), shown: Shown::default() }
}

#[cfg(test)]
#[path = "work_test.rs"]
mod work_test;
