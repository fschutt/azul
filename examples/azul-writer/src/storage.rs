//! Where AzWriter's files live in the data tree (user ruling, the S3
//! split): `writer/<uuid>.md` per document, `writer/exports/<title>.pdf`
//! (and `.md`) for exports. Every read and write is an azlin-appkit file job
//! on an azul `Thread` against the data root's azlin-storage drive (a
//! `LocalDrive` today, the user's bucket later) - never from a callback.

use azul_appkit::FileJob;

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
            let markdown = String::from_utf8_lossy(bytes).into_owned();
            let doc = azul::widgets::RichTextDoc::create_from_markdown(markdown);
            Some(DocEntry {
                id: id.to_string(),
                title: crate::model::title_of(&doc),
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

/// The job that reads document `id`.
#[must_use]
pub fn open_job(id: &str) -> FileJob {
    FileJob::Get { key: doc_key(id) }
}

/// The job that writes `markdown` as document `id`.
#[must_use]
pub fn save_job(id: &str, markdown: &str) -> FileJob {
    FileJob::Put {
        key: doc_key(id),
        bytes: markdown.as_bytes().to_vec(),
    }
}

/// The job that removes document `id`.
#[must_use]
pub fn delete_job(id: &str) -> FileJob {
    FileJob::Delete { key: doc_key(id) }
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
