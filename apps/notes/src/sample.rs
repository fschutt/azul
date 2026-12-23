//! The sample library (`--sample`): a few notebooks, nested; tagged notes
//! with headings, lists, checklists, code, quotes and links; two pinned.
//! The ids are fixed, so scripts can name a note; the dates are relative to
//! `now`, so the list's sections ("Today", "Yesterday", ...) are filled.

use crate::{
    markdown::{self, Meta},
    model, sample_de,
};

const HOUR: u64 = 3_600;
const DAY: u64 = 86_400;

/// A sample note: id suffix, notebook, title, tags, pinned, age, body.
struct Sample {
    n: u32,
    notebook: &'static str,
    title: &'static str,
    tags: &'static [&'static str],
    pinned: bool,
    age: u64,
    body: &'static str,
}

/// The id of sample note `n`.
#[must_use]
pub fn sample_id(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

const SAMPLES: &[Sample] = &[
    Sample {
        n: 1,
        notebook: "Work/Offsite",
        title: "Offsite agenda",
        tags: &["planning", "work"],
        pinned: true,
        age: 2 * HOUR,
        body: "# Goals\n\n- Agree on **Q4 priorities**\n- Pick the release date\n  - before the holidays\n\n## Checklist\n\n- [x] Book the room\n- [ ] Print agendas\n- [ ] Send the dial-in link\n\n> Keep the morning for decisions, the afternoon for the walk.\n\nVenue notes: [the lake house](https://example.org/lake-house).\n",
    },
    Sample {
        n: 2,
        notebook: "Work/Meetings",
        title: "Standup notes",
        tags: &["daily"],
        pinned: false,
        age: 30 * 60,
        body: "**Kai:** blocked on the build cache.\n\n**Mia:** shipping the *search* fix today.\n\n1. Retry the cache with a clean volume\n2. Pair on the flaky test\n",
    },
    Sample {
        n: 3,
        notebook: "Personal",
        title: "Packing list",
        tags: &["travel"],
        pinned: true,
        age: DAY + 3 * HOUR,
        body: "- [x] Passport\n- [ ] Charger\n- [ ] Rain jacket\n- [ ] Book for the train\n",
    },
    Sample {
        n: 4,
        notebook: "Personal/Recipes",
        title: "Pancakes",
        tags: &["recipes", "breakfast"],
        pinned: false,
        age: 3 * DAY,
        body: "## Ingredients\n\n- 200 g flour\n- 2 eggs\n- 300 ml milk\n- a pinch of salt\n\n## Steps\n\n1. Whisk everything into a smooth batter\n2. Rest it for 20 minutes\n3. Fry thin, flip once\n",
    },
    Sample {
        n: 5,
        notebook: "Work",
        title: "Release script",
        tags: &["ideas", "work"],
        pinned: false,
        age: 5 * DAY,
        body: "The release is three commands:\n\n```sh\ncargo build --release\n./scripts/sign.sh target/release/AzNotes\n./scripts/upload.sh\n```\n\nRun `sign.sh` on the build machine only.\n",
    },
    Sample {
        n: 6,
        notebook: "Reading",
        title: "Book club: Dune",
        tags: &["reading"],
        pinned: false,
        age: 9 * DAY,
        body: "Chapters 1-12 for Thursday.\n\n> I must not fear. Fear is the mind-killer.\n\nQuestions:\n\n- Why does Paul trust Jessica's training?\n- What does the spice *cost*?\n",
    },
    Sample {
        n: 7,
        notebook: "Reading",
        title: "Articles to read",
        tags: &["reading", "ideas"],
        pinned: false,
        age: 35 * DAY,
        body: "- [Local-first software](https://www.inkandswitch.com/local-first/)\n- [CommonMark spec](https://spec.commonmark.org/)\n- ~~The old wiki page~~ (moved)\n",
    },
    Sample {
        n: 8,
        notebook: "Personal",
        title: "Garden plan",
        tags: &["ideas"],
        pinned: false,
        age: 60 * DAY,
        body: "Two beds by the fence, herbs by the door.\n\n---\n\nOrder seeds before **March**.\n",
    },
    Sample {
        n: 9,
        notebook: "Work/Design",
        title: "Release notes",
        tags: &["design", "release"],
        pinned: false,
        age: 6 * HOUR,
        body: "## What changed in 2.4\n\n- The photo grid loads twice as fast\n- Albums can be sorted by date or by name\n- The settings page has a search field\n\n## Known issues\n\n- [ ] Dark mode: the code block needs more contrast\n- [ ] Large albums scroll slowly on the old tablet\n\nThe full list is in the [changelog](https://example.org/lantern/changelog).\n",
    },
    Sample {
        n: 10,
        notebook: "Work/Design",
        title: "Ideas",
        tags: &["ideas", "design"],
        pinned: false,
        age: 2 * DAY,
        body: "- A calmer empty state with one sentence and one button\n- Larger tap targets in the settings list\n- A *quiet* dark theme for night reading\n\n> Start with the smallest change a person would notice.\n",
    },
    Sample {
        n: 11,
        notebook: "Work/Design",
        title: "Review checklist",
        tags: &["design", "planning"],
        pinned: false,
        age: 4 * DAY,
        body: "## Before the review\n\n- [x] Export the icons at 1x and 2x\n- [x] Update the color tokens\n- [ ] Check the contrast of every label\n- [ ] Record a short walkthrough\n- [ ] Send the files to Mia\n",
    },
    Sample {
        n: 12,
        notebook: "Work/Release",
        title: "Launch plan",
        tags: &["release", "planning"],
        pinned: false,
        age: 7 * DAY,
        body: "## Timeline\n\n1. Freeze the branch on Monday\n2. Run the full test pass on Tuesday\n3. Publish the notes on Wednesday\n\n## Owners\n\n**Kai:** build and signing.\n\n**Mia:** notes and screenshots.\n",
    },
    Sample {
        n: 13,
        notebook: "Personal/Recipes",
        title: "Tomato soup",
        tags: &["recipes", "dinner"],
        pinned: false,
        age: 12 * DAY,
        body: "## Ingredients\n\n- 1 kg ripe tomatoes\n- 1 onion, 2 cloves of garlic\n- a spoon of olive oil\n- basil and a pinch of sugar\n\n## Steps\n\n1. Soften the onion and garlic in the oil\n2. Add the tomatoes and simmer for 25 minutes\n3. Blend, season, serve with bread\n",
    },
];

/// The sample library in `language` as `(key, file text)` pairs, dated relative to `now`,
/// with an empty `Archive` notebook.
#[must_use]
pub fn sample_files(now: u64, language: &str) -> Vec<(String, String)> {
    let german = azul_appkit::sample::is_german(language);
    let mut files: Vec<(String, String)> = SAMPLES
        .iter()
        .zip(&sample_de::NOTES)
        .map(|(s, de)| {
            let (notebook, title, tags, body) =
                if german { (de.notebook, de.title, de.tags, de.body) } else { (s.notebook, s.title, s.tags, s.body) };
            let modified = now.saturating_sub(s.age);
            let meta = Meta {
                title: title.to_string(),
                tags: tags.iter().map(|t| (*t).to_string()).collect(),
                pinned: s.pinned,
                created: modified.saturating_sub(DAY),
                modified,
                extra: Vec::new(),
            };
            // The title is the first line and the tags are written into the
            // text, as AzNotes keeps every note.
            let tags: Vec<String> = tags.iter().map(|t| format!("#{t}")).collect();
            let body = format!("# {title}\n\n{}\n\n{}\n", body.trim_end(), tags.join(" "));
            let doc = azul::widgets::RichTextDoc::create_from_markdown(body.as_str());
            (model::note_key(notebook, &sample_id(s.n)), markdown::note_to_file(&meta, &doc))
        })
        .collect();
    files.push((model::marker_key(if german { sample_de::ARCHIVE } else { "Archive" }), String::new()));
    files
}

/// The most notes the QA op `aznotes_load_many` writes in one call.
pub const MANY_MAX: usize = 20_000;

/// The notebooks and topics the generated notes cycle through.
static MANY_NOTEBOOKS: [&str; 8] = [
    "Work/Meetings",
    "Work/Offsite",
    "Personal",
    "Personal/Recipes",
    "Reading",
    "Garden",
    "Travel/Trips",
    "Archive/2025",
];
static MANY_TOPICS: [&str; 10] = [
    "Standup", "Packing list", "Recipe", "Book notes", "Plan", "Ideas", "Checklist", "Agenda", "Draft", "Reminder",
];
static MANY_TAGS: [&str; 6] = ["planning", "daily", "travel", "reading", "ideas", "work"];

/// `count` generated notes (at most [`MANY_MAX`]) as `(key, file text)` pairs, for the scenarios that
/// look at a library of thousands: titles that sort and search, a checklist and two paragraphs each,
/// ages from a minute to years, one note in twenty pinned. The ids are fixed (from 1000), so a script
/// can name a note.
#[must_use]
pub fn many_files(now: u64, count: usize) -> Vec<(String, String)> {
    (0..count.min(MANY_MAX))
        .map(|i| {
            let notebook = MANY_NOTEBOOKS[i % MANY_NOTEBOOKS.len()];
            let title = format!("{} {}", MANY_TOPICS[i % MANY_TOPICS.len()], i + 1);
            let tag = MANY_TAGS[i % MANY_TAGS.len()];
            let modified = now.saturating_sub(60 + u64::try_from(i).unwrap_or(0) * 7_919);
            let meta = Meta {
                title: title.clone(),
                tags: vec![tag.to_string()],
                pinned: i % 20 == 0,
                created: modified.saturating_sub(DAY),
                modified,
                extra: Vec::new(),
            };
            let body = format!(
                "# {title}\n\nNumber {n} of the generated library: a paragraph the search can find.\n\n- [x] first step\n- [ ] second step\n\nThe last paragraph of note {n}.\n\n#{tag}\n",
                n = i + 1
            );
            let doc = azul::widgets::RichTextDoc::create_from_markdown(body.as_str());
            (model::note_key(notebook, &sample_id(1000 + u32::try_from(i).unwrap_or(0))), markdown::note_to_file(&meta, &doc))
        })
        .collect()
}

/// The most paragraphs the QA op `aznotes_load_long` writes into its one note.
pub const LONG_MAX: usize = 100_000;

/// One pinned note of `paragraphs` paragraphs (at most [`LONG_MAX`]), a heading and a checklist item
/// every tenth, for the scenarios that look at a very long page. Its id is fixed.
#[must_use]
pub fn long_file(now: u64, paragraphs: usize) -> (String, String) {
    let meta = Meta {
        title: "A very long page".to_string(),
        tags: vec!["long".to_string()],
        pinned: true,
        created: now.saturating_sub(DAY),
        modified: now,
        extra: Vec::new(),
    };
    let mut body = String::from("# A very long page\n\n");
    for i in 0..paragraphs.min(LONG_MAX) {
        match i % 10 {
            0 => body.push_str(&format!("## Part {}\n\n", i / 10 + 1)),
            5 => body.push_str(&format!("- [ ] Check item {}\n\n", i + 1)),
            _ => body.push_str(&format!(
                "Paragraph {} of the long page: some words so that the line has a length like a real sentence.\n\n",
                i + 1
            )),
        }
    }
    body.push_str("#long\n");
    let doc = azul::widgets::RichTextDoc::create_from_markdown(body.as_str());
    (model::note_key("Long", &sample_id(9000)), markdown::note_to_file(&meta, &doc))
}

/// The folder of the data root the QA op `aznotes_arrive_files` puts its files in.
pub const ARRIVALS_FOLDER: &str = "arrivals";

/// The files that op delivers, as files that were downloaded or shared to the app arrive: a Markdown
/// note, a plain text list, and a file named like a note whose bytes are a picture (the arrival
/// refuses it with its reason).
pub static ARRIVALS: [(&str, &[u8]); 3] = [
    (
        "Trip plan.md",
        b"# Trip plan\n\nTrain at 8:15, the lake house by noon.\n\n- [ ] Book the return ticket\n- [ ] Pack the rain jacket\n\n#travel\n",
    ),
    ("shopping.txt", b"Shopping\nmilk\neggs\nbread\n"),
    ("picture.md", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\0"),
];

/// Writes [`ARRIVALS`] into `dir` (made if it is not there) and names the files, in order.
///
/// # Errors
/// The system's reason when the folder or a file cannot be written.
pub fn write_arrivals(dir: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let mut paths = Vec::with_capacity(ARRIVALS.len());
    for (name, bytes) in &ARRIVALS {
        let path = dir.join(name);
        std::fs::write(&path, bytes)?;
        paths.push(path);
    }
    Ok(paths)
}

/// A small Google Takeout, for the scenario of the import window: two notes, one in Keep's trash, and a task list that is AzTasks'.
pub static TAKEOUT: [(&str, &str); 4] = [
    (
        "Takeout/Keep/shopping.json",
        r#"{"color":"DEFAULT","isTrashed":false,"isPinned":false,"isArchived":false,"textContent":"Milk\nEggs","title":"Import sample: shopping","userEditedTimestampUsec":1766000000000000,"createdTimestampUsec":1765000000000000,"labels":[{"name":"home"}]}"#,
    ),
    (
        "Takeout/Keep/packing.json",
        r#"{"color":"DEFAULT","isTrashed":false,"isPinned":false,"isArchived":false,"listContent":[{"text":"Socks","isChecked":true},{"text":"Book","isChecked":false}],"title":"Import sample: packing","userEditedTimestampUsec":1766000001000000,"createdTimestampUsec":1765000001000000}"#,
    ),
    (
        "Takeout/Keep/old.json",
        r#"{"color":"DEFAULT","isTrashed":true,"isPinned":false,"isArchived":false,"textContent":"old","title":"Old","userEditedTimestampUsec":1766000002000000,"createdTimestampUsec":1765000002000000}"#,
    ),
    (
        "Takeout/Tasks/Tasks.json",
        r#"{"kind":"tasks#taskLists","items":[{"kind":"tasks#tasks","id":"L1","title":"Home","items":[{"id":"t1","title":"Rent","status":"needsAction"}]}]}"#,
    ),
];

/// Writes [`TAKEOUT`] into the folder `takeout-sample` of `dir` and says where that is.
///
/// # Errors
/// The system's reason when the folder or a file cannot be written.
pub fn write_takeout(dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let root = dir.join("takeout-sample");
    for (name, text) in &TAKEOUT {
        let path = root.join(name);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&path, text)?;
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Library, Note};

    #[test]
    fn the_arrival_files_are_a_note_a_list_and_a_picture_that_is_refused() {
        let dir = std::env::temp_dir().join(format!("aznotes-arrivals-{}", std::process::id()));
        let paths = write_arrivals(&dir).expect("written");
        assert_eq!(paths.len(), ARRIVALS.len());
        let trip = crate::arrive::read_page(&paths[0]).expect("a note");
        assert!(trip.markdown.starts_with("# Trip plan"), "{:?}", trip.markdown);
        let note = Note::arrived("a", "Inbox", &trip.markdown, trip.modified, 1_790_769_600);
        assert_eq!(note.display_title(), "Trip plan");
        assert_eq!(note.meta.tags, vec!["travel".to_string()]);
        let list = crate::arrive::read_page(&paths[1]).expect("a list");
        assert_eq!(list.markdown, "Shopping\n\nmilk\n\neggs\n\nbread\n");
        assert_eq!(
            crate::arrive::read_page(&paths[2]),
            Err(azul_appkit::arrive::Refusal::NotText),
            "the picture is no page"
        );
        for path in &paths {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn the_library_in_german_reads_back_as_the_same_notes() {
        let now = 1_790_769_600;
        for ((key, text), (german_key, german)) in sample_files(now, "en").into_iter().zip(sample_files(now, "de-DE")) {
            assert_ne!((&key, &text), (&german_key, &german));
            let Some(note) = Note::from_file(&german_key, &german, 0) else {
                assert_eq!(model::parse_marker_key(&german_key).as_deref(), Some(sample_de::ARCHIVE), "{german_key}");
                continue;
            };
            assert_eq!(note.to_file(), german, "{german_key}: the file is canonical");
        }
    }

    #[test]
    fn every_sample_file_reads_back_as_a_note_and_the_library_is_filled() {
        let now = 1_790_769_600;
        let mut lib = Library::default();
        for (key, text) in sample_files(now, "en") {
            if let Some(notebook) = model::parse_marker_key(&key) {
                lib.notebooks.insert(notebook);
                continue;
            }
            let note = Note::from_file(&key, &text, 0).expect("a note key");
            assert!(!note.meta.title.is_empty(), "{key}");
            assert_eq!(note.to_file(), text, "{key}: the file is canonical");
            lib.upsert(note);
        }
        assert_eq!(lib.notes.len(), SAMPLES.len());
        assert_eq!(lib.counts().pinned, 2);
        assert!(lib.notebook_paths().contains(&"Archive".to_string()));
        assert!(lib.notebook_paths().contains(&"Work/Offsite".to_string()));
        let offsite = lib.get(&sample_id(1)).expect("the offsite note");
        assert_eq!((offsite.doc.checklist_done(), offsite.doc.checklist_total()), (1, 3));
    }
}
