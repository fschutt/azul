//! What a file has that the apps do not keep, as a list the app says in plain words.
//!
//! The report reads the package itself: which parts it holds and how often a marker occurs in the main part. It does not read the model
//! a library builds, so it is true whatever library read the file. A [`Feature`] is one thing a person would miss. The kit has one
//! sentence per feature, `kit-office-lost-<name>`, with the count.

use std::collections::BTreeMap;

use crate::{
    package::{count_marker, read_part, Package},
    xlsx_patch::{attributes, scan, Kind},
};

/// How much of a main part the report reads to count markers (a bigger part is a book, and its counts are still true for the first 128 MiB).
const SCAN_BYTES: u64 = 128 << 20;

/// One thing a file has that an app may not keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Feature {
    // Word
    /// Footnotes and endnotes (their text is not in the body).
    Notes,
    /// Comments in the margin.
    Comments,
    /// Tracked changes: the file shows the final text, the record of who changed what is not kept.
    TrackedChanges,
    /// Headers and footers.
    HeadersFooters,
    /// Text boxes and drawn shapes.
    TextBoxes,
    /// Charts.
    Charts,
    /// SmartArt diagrams.
    Diagrams,
    /// Equations.
    Equations,
    /// Embedded objects (another document inside this one).
    EmbeddedObjects,
    /// Macros (a `.docm`, `.xlsm` or `.pptm` carries code; the apps never run it and do not keep it).
    Macros,
    /// Fields (a table of contents, page numbers, cross references): the shown result is kept, the field is not.
    Fields,
    /// Content controls and forms: the text is kept, the control is not.
    ContentControls,
    /// Pictures the app does not show (a format it cannot decode, or the app does not keep pictures).
    Pictures,
    // Excel
    /// Pivot tables.
    PivotTables,
    /// Cell comments and notes.
    CellNotes,
    /// Pictures and shapes laid over the cells.
    Drawings,
    /// Slicers and timelines.
    Slicers,
    /// Links to other workbooks.
    ExternalLinks,
    /// Excel tables (a named range with its own look and filter buttons).
    Tables,
    /// Rules that limit what a cell may hold (drop-down lists, number ranges).
    DataValidation,
    /// Filter buttons on a sheet.
    Filters,
    // PowerPoint
    /// Animations of objects on a slide.
    Animations,
    /// Transitions the app has no look for.
    Transitions,
    /// Sound and video.
    Media,
    /// Slide masters and layouts: the look is applied, the master cannot be edited.
    Masters,
    /// Words the editor does not show (a table in a cell, hidden text) that went with the text around them.
    UnseenWords,
}

impl Feature {
    /// Every feature, in the order of the enum.
    pub const ALL: [Feature; 26] = [
        Self::Notes,
        Self::Comments,
        Self::TrackedChanges,
        Self::HeadersFooters,
        Self::TextBoxes,
        Self::Charts,
        Self::Diagrams,
        Self::Equations,
        Self::EmbeddedObjects,
        Self::Macros,
        Self::Fields,
        Self::ContentControls,
        Self::Pictures,
        Self::PivotTables,
        Self::CellNotes,
        Self::Drawings,
        Self::Slicers,
        Self::ExternalLinks,
        Self::Tables,
        Self::DataValidation,
        Self::Filters,
        Self::Animations,
        Self::Transitions,
        Self::Media,
        Self::Masters,
        Self::UnseenWords,
    ];

    /// The localization key of the sentence (`kit-office-lost-<name>`; its `count` is [`Dropped::count`]).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Notes => "kit-office-lost-notes",
            Self::Comments => "kit-office-lost-comments",
            Self::TrackedChanges => "kit-office-lost-tracked-changes",
            Self::HeadersFooters => "kit-office-lost-headers-footers",
            Self::TextBoxes => "kit-office-lost-text-boxes",
            Self::Charts => "kit-office-lost-charts",
            Self::Diagrams => "kit-office-lost-diagrams",
            Self::Equations => "kit-office-lost-equations",
            Self::EmbeddedObjects => "kit-office-lost-embedded-objects",
            Self::Macros => "kit-office-lost-macros",
            Self::Fields => "kit-office-lost-fields",
            Self::ContentControls => "kit-office-lost-content-controls",
            Self::Pictures => "kit-office-lost-pictures",
            Self::PivotTables => "kit-office-lost-pivot-tables",
            Self::CellNotes => "kit-office-lost-cell-notes",
            Self::Drawings => "kit-office-lost-drawings",
            Self::Slicers => "kit-office-lost-slicers",
            Self::ExternalLinks => "kit-office-lost-external-links",
            Self::Tables => "kit-office-lost-tables",
            Self::DataValidation => "kit-office-lost-data-validation",
            Self::Filters => "kit-office-lost-filters",
            Self::Animations => "kit-office-lost-animations",
            Self::Transitions => "kit-office-lost-transitions",
            Self::Media => "kit-office-lost-media",
            Self::Masters => "kit-office-lost-masters",
            Self::UnseenWords => "kit-office-lost-unseen-words",
        }
    }
}

/// A feature and how many of it the file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    /// What is lost.
    pub feature: Feature,
    /// How many there are (parts or markers; 1 for a whole part such as a header).
    pub count: usize,
}

/// Everything a file has that the app does not keep.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// One entry per feature, in the order of [`Feature`].
    pub dropped: Vec<Dropped>,
}

impl Report {
    /// Adds `count` of `feature` unless it is 0 or the app keeps it (`kept`).
    fn add(&mut self, feature: Feature, count: usize, kept: &[Feature]) {
        if count > 0 && !kept.contains(&feature) {
            self.dropped.push(Dropped { feature, count });
        }
    }

    /// Whether nothing is lost.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dropped.is_empty()
    }

    /// How many of `feature` the file has, 0 when it is not lost.
    #[must_use]
    pub fn count(&self, feature: Feature) -> usize {
        self.dropped.iter().find(|d| d.feature == feature).map_or(0, |d| d.count)
    }
}

/// The main part of the package, read for markers (empty when it is missing or damaged).
fn main_part(bytes: &[u8], name: &str) -> Vec<u8> {
    read_part(bytes, name, SCAN_BYTES).unwrap_or_default()
}

/// What the main part `xml` of a Word file has in it, by the elements that stand for it, whatever their prefix. A shape that is written twice, once
/// for old programs, counts once. Headers count by the sections that show them, charts and embedded objects by the places they are shown at.
pub(crate) fn in_word_text(xml: &str) -> BTreeMap<Feature, usize> {
    let mut found: BTreeMap<Feature, usize> = BTreeMap::new();
    // inside the version of a shape for old programs
    let mut old_version = 0usize;
    // a damaged text is counted as far as it goes
    let _ = scan(xml, |t| {
        let local = t.name.rsplit(':').next().unwrap_or(t.name);
        if local == "Fallback" || old_version > 0 {
            match t.kind {
                Kind::Open if local == "Fallback" => old_version += 1,
                Kind::Close if local == "Fallback" => old_version = old_version.saturating_sub(1),
                _ => {}
            }
            return;
        }
        if t.kind == Kind::Close {
            return;
        }
        let has = |name: &str| attributes(t.attrs).iter().any(|(k, _)| k.rsplit(':').next() == Some(name));
        let feature = match local {
            "footnoteReference" | "endnoteReference" => Feature::Notes,
            "commentReference" => Feature::Comments,
            "ins" | "del" | "moveFrom" | "moveTo" => Feature::TrackedChanges,
            "headerReference" | "footerReference" => Feature::HeadersFooters,
            "txbxContent" => Feature::TextBoxes,
            "chart" if has("id") => Feature::Charts,
            "relIds" => Feature::Diagrams,
            "oMath" => Feature::Equations,
            "OLEObject" | "altChunk" => Feature::EmbeddedObjects,
            "fldSimple" => Feature::Fields,
            "fldChar" if t.attrs.contains("\"begin\"") || t.attrs.contains("'begin'") => Feature::Fields,
            "sdt" => Feature::ContentControls,
            "blip" if has("embed") || has("link") => Feature::Pictures,
            "imagedata" if has("id") => Feature::Pictures,
            _ => return,
        };
        *found.entry(feature).or_default() += 1;
    });
    found
}

/// What a Word file at `bytes` has that AzWriter does not show, except what the app does (`kept`).
#[must_use]
pub fn docx(bytes: &[u8], package: &Package, kept: &[Feature]) -> Report {
    let doc = main_part(bytes, package.docx_main().unwrap_or("word/document.xml"));
    let text = in_word_text(&String::from_utf8_lossy(&doc));
    let of = |feature: Feature| text.get(&feature).copied().unwrap_or(0);
    let mut r = Report::default();
    for feature in [Feature::Notes, Feature::Comments, Feature::TrackedChanges, Feature::TextBoxes, Feature::Equations, Feature::Fields, Feature::ContentControls] {
        r.add(feature, of(feature), kept);
    }
    r.add(Feature::HeadersFooters, package.count("word/header", ".xml") + package.count("word/footer", ".xml"), kept);
    r.add(Feature::Charts, package.count("word/charts/chart", ".xml"), kept);
    r.add(Feature::Diagrams, package.count("word/diagrams/data", ".xml"), kept);
    r.add(Feature::EmbeddedObjects, package.count("word/embeddings/", ""), kept);
    r.add(Feature::Macros, usize::from(package.has("word/vbaProject.bin")), kept);
    r.add(Feature::Pictures, package.count("word/media/", ""), kept);
    r.dropped.sort_by_key(|d| d.feature);
    r
}

/// What an Excel file at `bytes` has that AzSheets does not keep, except what the app keeps (`kept`).
#[must_use]
pub fn xlsx(bytes: &[u8], package: &Package, kept: &[Feature]) -> Report {
    let mut r = Report::default();
    // the engine writes neither of these back: they are in the sheets, one part per sheet
    let (mut rules, mut filters) = (0, 0);
    for entry in package.entries.iter().filter(|e| e.name.starts_with("xl/worksheets/sheet") && e.name.ends_with(".xml")) {
        let sheet = main_part(bytes, &entry.name);
        rules += count_marker(&sheet, b"<dataValidation ");
        filters += count_marker(&sheet, b"<autoFilter");
    }
    r.add(Feature::Tables, package.count("xl/tables/table", ".xml"), kept);
    r.add(Feature::DataValidation, rules, kept);
    r.add(Feature::Filters, filters, kept);
    r.add(Feature::Charts, package.count("xl/charts/chart", ".xml") + package.count("xl/charts/chartEx", ".xml"), kept);
    r.add(Feature::PivotTables, package.count("xl/pivotTables/pivotTable", ".xml"), kept);
    r.add(Feature::CellNotes, package.count("xl/comments", ".xml") + package.count("xl/threadedComments/", ".xml"), kept);
    r.add(Feature::Drawings, package.count("xl/media/", "") + package.count("xl/drawings/drawing", ".xml"), kept);
    r.add(Feature::Slicers, package.count("xl/slicers/slicer", ".xml") + package.count("xl/timelines/", ".xml"), kept);
    r.add(Feature::ExternalLinks, package.count("xl/externalLinks/externalLink", ".xml"), kept);
    r.add(Feature::EmbeddedObjects, package.count("xl/embeddings/", ""), kept);
    r.add(Feature::Macros, usize::from(package.has("xl/vbaProject.bin")), kept);
    r.dropped.sort_by_key(|d| d.feature);
    r
}

/// What a PowerPoint file at `bytes` has that AzShow does not keep, except what the app keeps (`kept`).
#[must_use]
pub fn pptx(bytes: &[u8], package: &Package, kept: &[Feature]) -> Report {
    let mut r = Report::default();
    let mut animations = 0;
    let mut transitions = 0;
    for entry in package.entries.iter().filter(|e| e.name.starts_with("ppt/slides/slide") && e.name.ends_with(".xml")) {
        let slide = main_part(bytes, &entry.name);
        animations += usize::from(count_marker(&slide, b"<p:timing") > 0);
        // a fade, a push and a wipe are kept (`pptx::transition_in`); any other transition is lost
        transitions += usize::from(count_marker(&slide, b"<p:transition") > 0 && crate::pptx::transition_in(&slide).is_none());
    }
    r.add(Feature::Animations, animations, kept);
    r.add(Feature::Transitions, transitions, kept);
    r.add(Feature::Charts, package.count("ppt/charts/chart", ".xml"), kept);
    r.add(Feature::Diagrams, package.count("ppt/diagrams/data", ".xml"), kept);
    let media = package.entries.iter().filter(|e| e.name.starts_with("ppt/media/") && is_audio_video(&e.name)).count();
    r.add(Feature::Media, media, kept);
    r.add(Feature::EmbeddedObjects, package.count("ppt/embeddings/", ""), kept);
    r.add(Feature::Comments, package.count("ppt/comments/comment", ".xml") + package.count("ppt/comments/modernComment", ".xml"), kept);
    r.add(Feature::Macros, usize::from(package.has("ppt/vbaProject.bin")), kept);
    r.add(Feature::Masters, package.count("ppt/slideMasters/slideMaster", ".xml"), kept);
    r.dropped.sort_by_key(|d| d.feature);
    r
}

fn is_audio_video(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".mp4", ".m4v", ".mov", ".avi", ".wmv", ".mpg", ".mpeg", ".webm", ".mp3", ".wav", ".m4a", ".wma", ".ogg", ".mid", ".midi"].iter().any(|ext| lower.ends_with(ext))
}

#[cfg(test)]
#[path = "report_test.rs"]
mod report_test;
