//! Word files that go out: "Export as Word" and "Save a Word file...".
//!
//! The document is read on the UI thread: its blocks are azul types, and `office::to_office` makes the neutral Word model of them
//! (`azoffice::docx::Document`, plain data). Writing the `.docx` (the changes in the Word file the document came from, or every block as XML,
//! the zip, and reading it back) is the long part. It runs on a thread, as
//! a job of the board: the status bar says "Exporting ..." with Cancel. "Export as Word" then writes the file into the data tree's
//! exports folder on that thread. "Save a Word file..." hands the bytes back, and the window opens the system's save dialog for them.
//!
//! What stays on the UI thread: reading the blocks into the Word model, and the PDF export (`commands::export`): the PDF is laid out
//! from the window's own fonts (`Pdf::from_dom_in_callback`), and a PDF made on a thread from a snapshot of them is not known to look the
//! same.

use std::{sync::Arc, time::Duration};

use azoffice::{
    docx as w,
    docx_keep::{self, How},
    package::STANDARD,
    report::Report,
};
use azul::callbacks::{CallbackInfo, RefAny, Update};
use azul_appkit::{
    safe_write,
    job::{Failure, JobId, Outcome, Stop, Token},
    job_ui,
    l10n::{t, t_text},
    phrase::Phrase,
    share::CopyAnswer,
};
use azul_storage::file_name::FileName;

use crate::{
    app::AppState,
    commands,
    model::DocumentModel,
    office, storage,
};

/// The most the writing of a file may take before the window gives up on it.
const EXPORT_BUDGET: Duration = Duration::from_secs(600);

/// The MIME type of a Word document.
const DOCX_MIME: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
/// The MIME type of a Word document with macros.
const DOCM_MIME: &str = "application/vnd.ms-word.document.macroEnabled.12";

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
    Exported { key: String, note: Note },
    /// The file's bytes, for the person's save dialog.
    Packed { name: String, bytes: Vec<u8>, note: Note },
}

/// How the Word file of the shown document came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// The file the document was made from: the document is as it was.
    Same,
    /// The file the document was made from, with the changes made in it: everything else of the file is as it was.
    Patched,
    /// Written from the document. A document that came from a Word file is written into the package of that file when that can be.
    Rewritten,
}

/// What a Word file is made of. It is decided on the UI thread, from the document, and holds plain data: the thread does the packing.
#[derive(Debug)]
enum Source {
    /// The file the document was made from (shared, not copied).
    File(Arc<Vec<u8>>),
    /// The file, the document as it was when it was made from it, and the document now (`azoffice::docx_keep`).
    Changed { file: Arc<Vec<u8>>, before: Option<w::Document>, after: w::Document },
    /// Written from the document.
    Document(w::Document),
}

/// A packed Word file.
#[derive(Debug)]
pub struct Packed {
    pub bytes: Vec<u8>,
    pub how: Word,
    /// A table could not be changed and was written anew.
    pub rebuilt: bool,
    /// What the file the document came from has and this one has not.
    pub lost: Report,
}

/// What the person is told of the new file beside its name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    /// What the file the document came from has and the new one has not.
    lost: Report,
    /// The changes could not be made in the file the document came from: the text was written anew, and its look may be another one.
    rewritten: bool,
    /// The document came from a Word file that is not here.
    missing: bool,
}

impl Note {
    /// The sentences, `None` when there is nothing to say.
    fn sentence(&self) -> Option<String> {
        let rewritten = self.rewritten.then(|| t("azwriter-word-rewritten"));
        let missing = self.missing.then(|| t("azwriter-word-missing"));
        let all: Vec<String> = [missing, rewritten, azul_appkit::office::lost(&self.lost)].into_iter().flatten().collect();
        (!all.is_empty()).then(|| all.join(" "))
    }

    /// `said` with the sentences behind it.
    fn behind(&self, said: String) -> String {
        [Some(said).filter(|s| !s.is_empty()), self.sentence()].into_iter().flatten().collect::<Vec<_>>().join(" ")
    }
}

/// The Word file of a document, decided: what it is made of.
#[derive(Debug)]
pub struct Plan {
    source: Source,
    /// The document came from a Word file that is not here.
    missing: bool,
}

impl Plan {
    /// A plan that writes `word` (the document came from no file).
    #[must_use]
    pub const fn written(word: w::Document) -> Self {
        Self { source: Source::Document(word), missing: false }
    }

    /// The file. Looks at the token between the steps.
    ///
    /// # Errors
    /// The job was stopped, or the file cannot be written.
    pub fn pack(self, token: &Token) -> Result<Packed, Failure> {
        let failed = |why: String| Failure::from(Phrase::new("azwriter-word-failed").arg("why", why));
        token.check()?;
        let packed = match self.source {
            Source::File(file) => Packed { bytes: file.as_ref().clone(), how: Word::Same, rebuilt: false, lost: Report::default() },
            Source::Changed { file, before, after } => {
                token.working("kit-job-word-packing");
                let before = before.or_else(|| docx_keep::as_reopened(&file, &STANDARD)).unwrap_or_default();
                let kept = docx_keep::save(&file, &before, &after, &STANDARD).map_err(failed)?;
                let how = match kept.how {
                    How::Same => Word::Same,
                    How::Changed => Word::Patched,
                    How::Body | How::New => Word::Rewritten,
                };
                Packed { bytes: kept.bytes, how, rebuilt: kept.rebuilt, lost: kept.lost }
            }
            Source::Document(word) => {
                token.working("kit-job-word-packing");
                Packed { bytes: w::write(&word).map_err(failed)?, how: Word::Rewritten, rebuilt: false, lost: Report::default() }
            }
        };
        token.check()?;
        Ok(packed)
    }
}

/// The blocks as a Word model, read here, on the UI thread. A picture is named: the thread finds its bytes in the Word file.
fn word_model(blocks: &azul::widgets::RichTextDoc, title: &str) -> w::Document {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    office::to_office(blocks, title, now, &|_| None)
}

/// What the Word file of `doc` is made of, on the UI thread. A document that is as the file it was made from made it is that file. One that
/// changed is that file with the changes made in it (`azoffice::docx_keep`): everything the editor does not show stays. A document that came
/// from no Word file is written from its blocks.
#[must_use]
pub fn plan(doc: &DocumentModel) -> Plan {
    let title = doc.title();
    let Some(origin) = &doc.docx_origin else {
        return Plan { source: Source::Document(word_model(doc.doc(), &title)), missing: doc.docx_missing };
    };
    if origin.doc.as_ref() == Some(doc.doc()) {
        return Plan { source: Source::File(Arc::clone(&origin.bytes)), missing: false };
    }
    let source = Source::Changed { file: Arc::clone(&origin.bytes), before: origin.doc.as_ref().map(|was| word_model(was, &title)), after: word_model(doc.doc(), &title) };
    Plan { source, missing: false }
}

/// `name` with the extension of the file: a document with macros is a `.docm`, or Word does not open it.
fn named(name: &str, extension: &str) -> String {
    match name.strip_suffix(".docx") {
        Some(stem) => format!("{stem}.{extension}"),
        None => name.to_string(),
    }
}

/// Writes the Word file of `plan` and puts it where `goes` says. `root` is the data tree's root. Looks at the token between the steps.
fn write_word(plan: Plan, goes: Goes, root: &std::path::Path, token: &Token) -> Result<Written, Failure> {
    let (missing, from_file) = (plan.missing, !matches!(plan.source, Source::Document(_)));
    let Packed { bytes, how, rebuilt, lost } = plan.pack(token)?;
    let note = Note { lost, rewritten: rebuilt || (from_file && how == Word::Rewritten), missing };
    let (bytes, extension) = docx_keep::as_document(bytes);
    match goes {
        Goes::Copy { name } => Ok(Written::Packed { name: named(&name, extension), bytes, note }),
        Goes::Export { key } => {
            token.working("kit-job-word-writing");
            let drive = azul_storage::LocalDrive::new(root);
            let key = safe_write::write_new(&drive, &named(&key, extension), &bytes)
                .map_err(|why| Failure::from(Phrase::new("azwriter-export-failed").arg("why", why.to_string())))?;
            Ok(Written::Exported { key, note })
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
    let goes = Goes::Copy { name: FileName::of_title(&doc.title(), "Document", "docx").into() };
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

/// The person answered the "Save a copy" dialog: with the copy goes what it does not have, a cancel says nothing.
extern "C" fn on_copy_saved(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let answer = azul_appkit::share::copy_answer(result);
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let lost = std::mem::take(&mut st.exported_lost);
    let said = answer.sentence().unwrap_or_default();
    st.notice = match answer {
        CopyAnswer::Saved(_) if !lost.is_empty() => format!("{said} {lost}"),
        CopyAnswer::Saved(_) | CopyAnswer::Cancelled | CopyAnswer::Failed(_) => said,
    };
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
        // the person is told what the Word file had and the new one has not
        Outcome::Done(Written::Exported { key, note }) => {
            st.notice = note.behind(commands::share_out(st, &mut info, &key));
            println!("AZWRITER_EXPORTED {key}");
        }
        Outcome::Done(Written::Packed { name, bytes, note }) => {
            let mime = if name.ends_with(".docm") { DOCM_MIME } else { DOCX_MIME };
            azul_appkit::share::save_copy(&name, mime, bytes, handle, on_copy_saved);
            st.exported_lost = note.sentence().unwrap_or_default();
            st.notice = st.exported_lost.clone();
        }
        Outcome::Stopped(stop) => st.notice = t(stop.key()),
        Outcome::Failed(text) => st.notice = t_text(&text),
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "exporting_test.rs"]
mod exporting_test;
