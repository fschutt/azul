//! Word files that go out: "Export as Word" and "Save a Word file...".
//!
//! The document is read on the UI thread: its blocks are azul types, and `office::to_office` makes the neutral Word model of them
//! (`azoffice::docx::Document`, plain data). Writing the `.docx` (every block as XML, the zip) is the long part. It runs on a thread, as
//! a job of the board: the status bar says "Exporting ..." with Cancel. "Export as Word" then writes the file into the data tree's
//! exports folder on that thread. "Save a Word file..." hands the bytes back, and the window opens the system's save dialog for them.
//!
//! What stays on the UI thread: reading the blocks into the Word model, and the PDF export (`commands::export`): the PDF is laid out
//! from the window's own fonts (`Pdf::from_dom_in_callback`), and a PDF made on a thread from a snapshot of them is not known to look the
//! same.

use std::{sync::Arc, time::Duration};

use azoffice::{docx as w, text_patch::TextEdit};
use azul::callbacks::{CallbackInfo, RefAny, Update};
use azul_appkit::{
    job::{Failure, JobId, Outcome, Stop, Token},
    job_ui,
    l10n::{t, t_text},
    phrase::Phrase,
};
use azul_storage::Drive;

use crate::{
    app::AppState,
    commands,
    docx,
    model::DocumentModel,
    office, storage,
};

/// The most the writing of a file may take before the window gives up on it.
const EXPORT_BUDGET: Duration = Duration::from_secs(600);

/// The MIME type of a Word document.
const DOCX_MIME: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// Where the file goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goes {
    /// Into the data tree's exports folder, as this key (`writer/exports/<title>.docx`).
    Export { key: String },
    /// To where the person chooses: the thread hands the bytes back, and the window asks for the place. `name` is the file's name.
    Copy { name: String },
}

impl Goes {
    /// What the status line says the job is done to: the file's name.
    #[must_use]
    pub fn subject(&self) -> String {
        match self {
            Self::Export { key } => key.rsplit('/').next().unwrap_or(key).to_string(),
            Self::Copy { name } => name.clone(),
        }
    }
}

/// What the job hands over.
#[derive(Debug)]
enum Written {
    /// The file is in the data tree under this key.
    Exported { key: String },
    /// The file's bytes, for the person's save dialog. `rewritten`: the document came from a Word file and the bytes are written from the
    /// document, which does not have everything the file had.
    Packed { name: String, bytes: Vec<u8>, rewritten: bool },
}

/// How the Word file of the shown document came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// The file the document was made from: the document is as it was.
    Same,
    /// The file the document was made from, with the changes put in place (text typed, paragraphs added or removed, runs formatted):
    /// everything else of the file is as it was.
    Patched,
    /// Written from the document: what the editor does not show is not in it.
    Rewritten,
}

/// What a Word file is made of. It is decided on the UI thread, from the document, and holds plain data: the thread does the packing.
#[derive(Debug)]
enum Source {
    /// The file the document was made from (shared, not copied).
    File(Arc<Vec<u8>>),
    /// The file with the changed text put in place. `fallback` is written instead when a change does not apply to the file.
    Patch { file: Arc<Vec<u8>>, edits: Vec<TextEdit>, fallback: w::Document },
    /// The file with paragraphs added, removed or formatted. `fallback` is written instead when a change does not apply to the file.
    Paragraphs { file: Arc<Vec<u8>>, changes: Vec<azoffice::para_patch::Change>, fallback: w::Document },
    /// Written from the document.
    Document(w::Document),
}

/// The Word file of a document, decided: what it is made of, and whether the document came from a Word file.
#[derive(Debug)]
pub struct Plan {
    source: Source,
    from_file: bool,
}

impl Plan {
    /// A plan that writes `word` (the document came from no file).
    #[must_use]
    pub const fn written(word: w::Document) -> Self {
        Self { source: Source::Document(word), from_file: false }
    }

    /// The bytes of the file, and how they came about. Looks at the token between the steps.
    ///
    /// # Errors
    /// The job was stopped, or the file cannot be written.
    pub fn pack(self, token: &Token) -> Result<(Vec<u8>, Word), Failure> {
        let write = |word: &w::Document| {
            token.working("kit-job-word-packing");
            w::write(word).map_err(|why| Failure::from(Phrase::new("azwriter-word-failed").arg("why", why)))
        };
        token.check()?;
        let packed = match self.source {
            Source::File(file) => (file.as_ref().clone(), Word::Same),
            Source::Patch { file, edits, fallback } => {
                token.working("kit-job-word-packing");
                match azoffice::text_patch::patch(&file, &edits) {
                    Ok(bytes) => (bytes, Word::Patched),
                    Err(_) => (write(&fallback)?, Word::Rewritten),
                }
            }
            Source::Paragraphs { file, changes, fallback } => {
                token.working("kit-job-word-packing");
                match azoffice::para_patch::patch(&file, &changes) {
                    Ok(bytes) => (bytes, Word::Patched),
                    Err(_) => (write(&fallback)?, Word::Rewritten),
                }
            }
            Source::Document(word) => (write(&word)?, Word::Rewritten),
        };
        token.check()?;
        Ok(packed)
    }
}

/// The document as a Word model: the blocks are read here, on the UI thread.
fn word_model(doc: &DocumentModel) -> w::Document {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    office::to_office(doc.doc(), &doc.title(), now, &|_| None)
}

/// What the Word file of `doc` is made of, on the UI thread. A document that is as the file it was made from made it is that file; one in
/// which only the text of runs changed is that file with the text changed in place (`azoffice::text_patch`); one with paragraphs added,
/// removed or formatted is that file with those paragraphs changed (`azoffice::para_patch`); every other is written from the document.
#[must_use]
pub fn plan(doc: &DocumentModel) -> Plan {
    if let Some(origin) = &doc.docx_origin {
        if *doc.doc() == origin.doc {
            return Plan { source: Source::File(Arc::clone(&origin.bytes)), from_file: true };
        }
        if let Some(edits) = docx::text_edits(&origin.doc, doc.doc()) {
            return Plan { source: Source::Patch { file: Arc::clone(&origin.bytes), edits, fallback: word_model(doc) }, from_file: true };
        }
        if let Some(changes) = docx::paragraph_changes(&origin.doc, doc.doc()) {
            return Plan { source: Source::Paragraphs { file: Arc::clone(&origin.bytes), changes, fallback: word_model(doc) }, from_file: true };
        }
    }
    Plan { source: Source::Document(word_model(doc)), from_file: doc.docx_origin.is_some() }
}

/// Writes the `.docx` of `plan` and puts it where `goes` says. `root` is the data tree's root. Looks at the token between the steps.
fn write_word(plan: Plan, goes: Goes, root: &std::path::Path, token: &Token) -> Result<Written, Failure> {
    let from_file = plan.from_file;
    let (bytes, how) = plan.pack(token)?;
    match goes {
        Goes::Copy { name } => Ok(Written::Packed { name, bytes, rewritten: from_file && how == Word::Rewritten }),
        Goes::Export { key } => {
            token.working("kit-job-word-writing");
            let drive = azul_storage::LocalDrive::new(root);
            drive.put(&key, &bytes).map_err(|why| Failure::from(Phrase::new("azwriter-export-failed").arg("why", why.to_string())))?;
            Ok(Written::Exported { key })
        }
    }
}

/// Starts the job that writes the file `file` is the plan of.
fn start(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, file: Plan, goes: Goes) -> Update {
    let subject = goes.subject();
    let spec = job_ui::Spec { verb: "kit-job-exporting", subject: &subject, budget: Some(EXPORT_BUDGET) };
    let root = st.data_root.clone();
    let work = move |token: &Token| write_word(file, goes, &root, token);
    let job = job_ui::spawn(info, app, &st.board, spec, work, on_written, Some(crate::jobs::on_stopped));
    st.exporting.push(job);
    st.notice.clear();
    Update::RefreshDom
}

/// File > Export > Word: the shown document as a Word file in the data tree's exports folder.
pub fn export_word(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) -> Update {
    let Some(doc) = st.doc() else {
        return Update::DoNothing;
    };
    let goes = Goes::Export { key: storage::export_key(&doc.title(), "docx") };
    let file = plan(doc);
    start(st, info, app, file, goes)
}

/// File > Export > "Save a Word file...": the shown document as a Word file, where the person chooses.
pub fn save_copy_word(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) -> Update {
    commands::sync_doc(st, info);
    let Some(doc) = st.doc() else {
        return Update::DoNothing;
    };
    let goes = Goes::Copy { name: format!("{}.docx", storage::safe_file_name(&doc.title())) };
    let file = plan(doc);
    start(st, info, app, file, goes)
}

/// A job of an export was stopped from the outside: the window says so. `false` when the job is no export's.
pub fn stopped(st: &mut AppState, job: JobId, stop: Stop) -> bool {
    if !st.exporting.contains(&job) {
        return false;
    }
    st.notice = t(stop.key());
    true
}

/// The person answered the "Save a copy" dialog (a cancel says nothing).
extern "C" fn on_copy_saved(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(answer) = azul_appkit::share::copy_answer(result) else {
        return Update::DoNothing;
    };
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    st.notice = azul_appkit::share::copy_sentence(&answer);
    Update::RefreshDom
}

/// The file is written.
extern "C" fn on_written(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let Some((job, outcome)) = job_ui::finished::<Written>(&mut msg, &st.board) else {
        return Update::DoNothing;
    };
    st.exporting.retain(|j| *j != job);
    match outcome {
        Outcome::Done(Written::Exported { key }) => {
            st.notice = commands::share_out(st, &mut info, &key);
            println!("AZWRITER_EXPORTED {key}");
        }
        Outcome::Done(Written::Packed { name, bytes, rewritten }) => {
            azul_appkit::share::save_copy(&name, DOCX_MIME, bytes, handle, on_copy_saved);
            // the person is told when the file is written from the document, which does not have everything the Word file had
            if rewritten {
                st.notice = t("azwriter-word-rewritten");
            }
        }
        Outcome::Stopped(stop) => st.notice = t(stop.key()),
        Outcome::Failed(text) => st.notice = t_text(&text),
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "exporting_test.rs"]
mod exporting_test;
