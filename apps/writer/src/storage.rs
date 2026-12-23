//! Where AzWriter's files live in the data tree (user ruling, the S3
//! split): `writer/<uuid>.md` per document, `writer/exports/<title>.pdf`
//! (and `.md`) for exports. Every read and write is an azlin-appkit file job
//! on an azul `Thread` against the data root's azlin-storage drive (a
//! `LocalDrive` today, the user's bucket later) - never from a callback.

use std::borrow::Cow;

use azlin_together_ui::TextMark;
use azul_appkit::{safe_write::Was, FileJob};

/// AzWriter's folder in the data root.
pub const APP_FOLDER: &str = "writer";

/// The write-back tags of AzWriter's file jobs.
pub mod tag {
    /// Every document's file (the backstage's list).
    pub const LIST: u64 = 1;
    /// One document's file, to open it.
    pub const OPEN: u64 = 2;
    /// The open document saved.
    pub const SAVE: u64 = 3;
    /// An export written.
    pub const EXPORT: u64 = 4;
    /// A document's file deleted.
    pub const DELETE: u64 = 5;
    /// The open document saved before the window closes.
    pub const SAVE_AND_CLOSE: u64 = 6;
    /// A file to import read (outside the data tree; its key is its name).
    pub const IMPORT: u64 = 7;
    /// The Word file of a document kept beside it.
    pub const KEEP: u64 = 8;
}

/// The key of document `id`: `writer/<id>.md`.
#[must_use]
pub fn doc_key(id: &str) -> String {
    azul_appkit::data::app_key(APP_FOLDER, &format!("{id}.md"))
}

/// The document id a key names (`writer/<id>.md`, not an export).
#[must_use]
pub fn id_of_key(key: &str) -> Option<&str> {
    let name = key.strip_prefix(APP_FOLDER)?.strip_prefix('/')?;
    let id = name.strip_suffix(".md")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

/// The last line of the file of a document that was made from a Word file. The Word file lies beside it, and where the data folder is synced
/// it may arrive later or not at all: then an export says that it is missing.
const WORD_MARK: &str = "<!-- made from a Word file -->";

/// The start of the line in the file of a document that became one of its own, because another device changed the file it had: where and when.
const OWN_MARK: &str = "<!-- own version: ";
const MARK_END: &str = " -->";

/// The start of the last line in the file of a document that several people write: which of their texts it was written from.
const TOGETHER_MARK: &str = "<!-- written together: ";

/// `text` ([`file_text`]) with the line that says which text of several people it was written from.
#[must_use]
pub fn with_text_mark(text: String, mark: Option<TextMark>) -> String {
    match mark {
        Some(mark) => format!("{text}\n{TOGETHER_MARK}{mark}{MARK_END}\n"),
        None => text,
    }
}

/// What the file of a document holds: its Markdown and, for one that was made from a Word file or is a device's own version (`own`), the
/// lines that say so.
#[must_use]
pub fn file_text(markdown: &str, from_word: bool, own: Option<&str>) -> String {
    let mut text = markdown.to_string();
    if let Some(own) = own {
        text = format!("{text}\n{OWN_MARK}{own}{MARK_END}\n");
    }
    if from_word {
        text = format!("{text}\n{WORD_MARK}\n");
    }
    text
}

/// The file of a document, read: its Markdown and what its last lines say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText<'a> {
    pub markdown: Cow<'a, str>,
    /// The document was made from a Word file.
    pub from_word: bool,
    /// Where and when it became a version of its own.
    pub own: Option<&'a str>,
    /// Which text of several people it was written from.
    pub together: Option<TextMark>,
}

/// The parts of a document's file.
#[must_use]
pub fn from_file_text(text: &str) -> FileText<'_> {
    let (text, together, behind) = match together_line(text) {
        Some((before, mark, behind)) => (before.strip_suffix('\n').unwrap_or(before), Some(mark), behind.trim_matches('\n')),
        None => (text, None, ""),
    };
    let (text, from_word) = match text.trim_end().strip_suffix(WORD_MARK) {
        Some(markdown) => (markdown, true),
        None => (text, false),
    };
    let own = text.trim_end().strip_suffix(MARK_END).and_then(|t| t.rsplit_once(OWN_MARK)).filter(|(_, own)| !own.contains('\n'));
    let (markdown, own) = match own {
        // a version of the program that does not know the line writes it back as text, with a backslash before it
        Some((markdown, own)) => (markdown.strip_suffix('\\').unwrap_or(markdown), Some(own)),
        None => (text, None),
    };
    let markdown = if behind.trim().is_empty() {
        Cow::Borrowed(markdown)
    } else {
        Cow::Owned(format!("{}\n\n{behind}\n", markdown.trim_end_matches('\n')))
    };
    FileText { markdown, from_word, own, together }
}

/// The line that says which text of several people the file was written from: what stands before it, the mark, and what somebody wrote behind it
/// with another program.
fn together_line(text: &str) -> Option<(&str, TextMark, &str)> {
    let mut end = text.len();
    text.split_inclusive('\n').rev().find_map(|line| {
        let behind = text.get(end..)?;
        end -= line.len();
        // (Another program may write the line back as text, with a backslash before it.)
        let mark = line.trim().trim_start_matches('\\').strip_prefix(TOGETHER_MARK)?.strip_suffix(MARK_END)?;
        Some((text.get(..end)?, TextMark::read(mark)?, behind))
    })
}

/// The title of a document as a person sees it: the one its text has, and for a device's own version where and when it became one.
#[must_use]
pub fn shown_title(title: &str, own: Option<&str>) -> String {
    own.map_or_else(|| title.to_string(), |own| azul_appkit::own_version::titled(title, own))
}

/// The key of the Word file document `id` was made from: `writer/<id>/original.docx`.
#[must_use]
pub fn original_key(id: &str) -> String {
    azul_appkit::data::app_key(APP_FOLDER, &format!("{id}/original.docx"))
}

/// The key of document `id` as it was when it was made from the Word file: `writer/<id>/imported.markdown` (not `.md`: it is no document).
#[must_use]
pub fn imported_key(id: &str) -> String {
    azul_appkit::data::app_key(APP_FOLDER, &format!("{id}/imported.markdown"))
}

/// The document id that the key of a kept Word file (`true`) or of the document as it was imported (`false`) names.
#[must_use]
pub fn id_of_origin(key: &str) -> Option<(&str, bool)> {
    let (id, name) = key.strip_prefix(APP_FOLDER)?.strip_prefix('/')?.split_once('/')?;
    match name {
        "original.docx" => Some((id, true)),
        "imported.markdown" => Some((id, false)),
        _ => None,
    }
}

/// `title` as a file name: letters, digits, blanks, `-` and `_` kept, the
/// rest dropped; "Document" when nothing is left.
#[must_use]
pub fn safe_file_name(title: &str) -> String {
    let kept: String = title
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    if kept.is_empty() {
        "Document".to_string()
    } else {
        kept.chars().take(80).collect()
    }
}

/// The key of an export of `title` with `extension` (`pdf`, `md`):
/// `writer/exports/<title>.<extension>`.
#[must_use]
pub fn export_key(title: &str, extension: &str) -> String {
    azul_appkit::data::app_key(
        APP_FOLDER,
        &format!("exports/{}.{extension}", safe_file_name(title)),
    )
}

/// One document in the data tree, for the backstage's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocEntry {
    pub id: String,
    pub title: String,
    pub words: usize,
}

/// The documents among a folder's files (`(key, bytes)`), by title.
#[must_use]
pub fn entries_from(files: &[(String, Vec<u8>)]) -> Vec<DocEntry> {
    let mut out: Vec<DocEntry> = files
        .iter()
        .filter_map(|(key, bytes)| {
            let id = id_of_key(key)?;
            let text = String::from_utf8_lossy(bytes);
            let file = from_file_text(&text);
            let doc = azul::widgets::RichTextDoc::create_from_markdown(file.markdown.to_string());
            Some(DocEntry {
                id: id.to_string(),
                title: shown_title(&crate::model::title_of(&doc), file.own),
                words: doc.word_count(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then(a.id.cmp(&b.id)));
    out
}

/// The job that lists every document.
#[must_use]
pub fn list_job() -> FileJob {
    FileJob::GetAll {
        prefix: azul_appkit::data::app_prefix(APP_FOLDER),
        suffix: ".md".to_string(),
    }
}

/// The jobs that read document `id`: the Word file it was made from and the document as it was then, when there are any, and the document last.
#[must_use]
pub fn open_jobs(id: &str) -> Vec<FileJob> {
    vec![FileJob::Get { key: original_key(id) }, FileJob::Get { key: imported_key(id) }, FileJob::Get { key: doc_key(id) }]
}

/// The job that writes `text` ([`file_text`]) as document `id`, when its file is still what the app knows (`was`): another device may have
/// written it.
#[must_use]
pub fn save_job(id: &str, text: String, was: Was) -> FileJob {
    FileJob::PutIf { key: doc_key(id), bytes: text.into_bytes(), was }
}

/// The jobs that keep the Word file document `id` was made from (`file`), and the document as it was then (`imported`, Markdown).
#[must_use]
pub fn keep_jobs(id: &str, file: &[u8], imported: Option<String>) -> Vec<FileJob> {
    let imported = imported.map(|text| FileJob::Put { key: imported_key(id), bytes: text.into_bytes() });
    imported.into_iter().chain([FileJob::Put { key: original_key(id), bytes: file.to_vec() }]).collect()
}

/// The jobs that remove document `id` and what is kept beside it.
#[must_use]
pub fn delete_jobs(id: &str) -> Vec<FileJob> {
    vec![FileJob::Delete { key: doc_key(id) }, FileJob::Delete { key: original_key(id) }, FileJob::Delete { key: imported_key(id) }]
}

/// The documents of `--sample` in `language`.
#[must_use]
pub fn samples(language: &str) -> &'static [&'static str; 3] {
    if azul_appkit::sample::is_german(language) {
        &crate::samples_de::SAMPLES
    } else {
        &SAMPLES
    }
}

/// The documents of `--sample`, for an empty data folder only. The first is a trip plan with a table, lists, check items and a page break.
/// Two short documents follow, so that the sidebar has open documents to list. The first is shown. All text is made up.
pub static SAMPLES: [&str; 3] = [
    "# Lake Sorrel weekend\n\n*A plan for the first weekend of June, written for the six of us.*\n\nWe leave on Friday after work and come back on Sunday evening. The cabin has four beds and a loft, so two of us will sleep upstairs. The lake is a ten minute walk from the door, and the nearest shop is in the village, twenty minutes by car.\n\n## Itinerary\n\n| Day | Plan | Meet at |\n|---|---|---|\n| Friday | Drive up, a light dinner, a walk to the jetty | 6:30 pm, the car park |\n| Saturday | Canoes in the morning, a long lunch, the ridge trail | 9:00 am, the boathouse |\n| Sunday | Pancakes, a last swim, pack up and drive home | 10:30 am, the cabin |\n\n## What to bring\n\n- Warm layers for the evenings\n- Sunscreen and a hat\n- A towel for the lake\n- Something to read by the fire\n\n## Before we go\n\n- [x] Book the cabin\n- [x] Share the route with everyone\n- [ ] Order the groceries\n- [ ] Charge the speaker\n\n> The forecast looks good. The water will still be cold.\n\n<!-- pagebreak -->\n\n## Getting there\n\nTake the coast road north and turn inland at the second bridge. The last four kilometres are gravel, so drive slowly after dark. The cabin key is in the grey box by the woodshed.\n\n## Costs\n\n| Item | Per person |\n|---|---|\n| The cabin, two nights | 64 |\n| Groceries | 38 |\n| Canoe hire | 15 |\n| Fuel | 12 |\n| **Total** | **129** |\n",
    "# Packing list\n\n## Clothes\n\n- [x] Rain jacket\n- [x] Two warm layers\n- [ ] Swimsuit and towel\n- [ ] Walking shoes\n\n## Kitchen\n\n- [ ] Coffee and a pot\n- [ ] Pancake mix\n- [ ] Cutting board and a sharp knife\n",
    "# Notes from the planning call\n\nThe six of us agreed on the first weekend of June.\n\n## Decisions\n\n- Two canoes are enough, three of us per boat.\n- Dinner on Friday is simple, the long meal is on Saturday.\n- Nobody drives after the Saturday lunch.\n\n## Open questions\n\n1. Who brings the speaker?\n2. Is the ridge trail too long for the afternoon?\n",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_a_markdown_file_named_by_its_id() {
        assert_eq!(doc_key("abc"), "writer/abc.md");
        assert_eq!(id_of_key("writer/abc.md"), Some("abc"));
        assert_eq!(id_of_key("writer/exports/Report.md"), None, "an export is no document");
        assert_eq!(id_of_key("writer/settings.json"), None);
        assert_eq!(id_of_key("notes/abc.md"), None);
    }

    #[test]
    fn a_document_says_that_it_was_made_from_a_word_file_and_its_text_does_not_have_it() {
        let text = file_text("# Report\n\nWords\n", true, None);
        let FileText { markdown, from_word, .. } = from_file_text(&text);
        assert!(from_word && !markdown.contains("<!--") && markdown.starts_with("# Report"));
        assert_eq!(from_file_text("# Report\n"), FileText { markdown: "# Report\n".into(), from_word: false, own: None, together: None });
        assert_eq!(file_text("a\n", false, None), "a\n");
        let entries = entries_from(&[("writer/a.md".to_string(), text.into_bytes())]);
        assert_eq!((entries[0].title.as_str(), entries[0].words), ("Report", 2));
    }

    #[test]
    fn a_file_says_which_text_of_several_people_it_was_written_from() {
        let mark = TextMark::read("0123456789abcdef0123456789abcdef");
        assert!(mark.is_some());
        for (from_word, own) in [(false, None), (true, None), (false, Some("14:05")), (true, Some("14:05"))] {
            let plain = file_text("# Report\n\nWords\n", from_word, own);
            let text = with_text_mark(plain.clone(), mark);
            assert_eq!(from_file_text(&text), FileText { together: mark, ..from_file_text(&plain) });
            assert_eq!(with_text_mark(plain.clone(), None), plain);
        }
        for (from_word, own) in [(false, None), (true, Some("14:05"))] {
            // Somebody wrote below the line, with another program: all the lines are still lines of the file, and theirs is text.
            let text = with_text_mark(file_text("# Report\n\nWords\n", from_word, own), mark);
            for text in [format!("{text}\nMore\n\nand more\n"), format!("{text}More\n\nand more"), text.replace("<!-- written", "\\<!-- written") + "More\n\nand more\n"] {
                let read = from_file_text(&text);
                assert_eq!((read.together, read.from_word, read.own), (mark, from_word, own));
                assert_eq!(read.markdown, "# Report\n\nWords\n\nMore\n\nand more\n");
            }
        }
        let own_words = "# Report\n\n<!-- written together: us -->\n";
        assert_eq!(from_file_text(own_words).markdown, own_words);
    }

    #[test]
    fn a_devices_own_version_says_so_in_its_file_and_in_the_list_and_not_in_its_text() {
        for from_word in [false, true] {
            let text = file_text("# Report\n\nWords\n", from_word, Some("from Laptop, 14:05"));
            let read = from_file_text(&text);
            assert_eq!((read.from_word, read.own), (from_word, Some("from Laptop, 14:05")));
            assert!(read.markdown.starts_with("# Report") && !read.markdown.contains("<!--"));
            let entries = entries_from(&[("writer/a.md".to_string(), text.into_bytes())]);
            assert_eq!(entries[0].title, "Report (from Laptop, 14:05)");
            assert_eq!(entries[0].words, 2);
        }
        // as an older version of the program writes it back
        let older = file_text("# Report\n\nWords\n", false, Some("14:05")).replace("<!--", "\\<!--");
        let read = from_file_text(&older);
        assert_eq!((read.own, read.markdown.contains('\\')), (Some("14:05"), false));
        let plain = "# Report\n\n<!-- own version: x --> in the text\n";
        assert_eq!(from_file_text(plain).own, None, "a line of the person's own text stays");
        assert_eq!(from_file_text(plain).markdown, plain);
    }

    #[test]
    fn the_word_file_a_document_was_made_from_is_kept_beside_it_and_is_no_document() {
        for (key, is_file) in [(original_key("abc"), true), (imported_key("abc"), false)] {
            assert_eq!(id_of_origin(&key), Some(("abc", is_file)), "{key}");
            assert_eq!(id_of_key(&key), None);
            assert!(!key.ends_with(".md"), "the list of documents does not read it");
        }
        assert_eq!(id_of_origin("writer/abc.md"), None);
        assert_eq!(id_of_origin("writer/exports/Report.docx"), None);
        assert_eq!(delete_jobs("abc").len(), open_jobs("abc").len(), "what is read is what goes");
    }

    #[test]
    fn an_export_is_named_after_the_title_in_the_exports_folder() {
        assert_eq!(export_key("Quarterly report", "pdf"), "writer/exports/Quarterly report.pdf");
        assert_eq!(export_key("a/b: c?", "md"), "writer/exports/ab c.md");
        assert_eq!(export_key("???", "pdf"), "writer/exports/Document.pdf");
    }

    #[test]
    fn the_list_names_documents_by_title_and_skips_other_files() {
        let files = vec![
            ("writer/b.md".to_string(), b"# Zebra\n\ntext".to_vec()),
            ("writer/a.md".to_string(), b"Apple pie\n".to_vec()),
            ("writer/exports/x.md".to_string(), b"# Export\n".to_vec()),
        ];
        let entries = entries_from(&files);
        let titles: Vec<&str> = entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["Apple pie", "Zebra"]);
        assert_eq!(entries[1].id, "b");
    }

    #[test]
    fn the_samples_in_german_are_built_like_the_english_ones() {
        let kinds = |md: &&'static str| -> Vec<std::mem::Discriminant<azul::widgets::RichBlockKind>> {
            azul::widgets::RichTextDoc::create_from_markdown(*md).blocks.as_slice().iter().map(|b| std::mem::discriminant(&b.kind)).collect()
        };
        for (english, german) in samples("en-US").iter().zip(samples("de-DE")) {
            assert_ne!(english, german);
            assert_eq!(kinds(english), kinds(german));
        }
    }

    #[test]
    fn the_samples_are_three_documents_and_the_first_has_a_table_and_two_pages() {
        let titles: Vec<String> = SAMPLES
            .iter()
            .copied()
            .map(|md| crate::model::title_of(&azul::widgets::RichTextDoc::create_from_markdown(md)))
            .collect();
        assert_eq!(titles, ["Lake Sorrel weekend", "Packing list", "Notes from the planning call"]);
        let plan = azul::widgets::RichTextDoc::create_from_markdown(SAMPLES[0]);
        let has = |kind: fn(&azul::widgets::RichBlockKind) -> bool| plan.blocks.as_slice().iter().any(|b| kind(&b.kind));
        assert!(has(|k| matches!(k, azul::widgets::RichBlockKind::PageBreak)), "a page break starts the second page");
        assert!(has(|k| matches!(k, azul::widgets::RichBlockKind::Table(..))), "the itinerary is a table");
    }
}
