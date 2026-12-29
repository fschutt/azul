//! A Markdown file on the disk and the deck it makes: the pictures beside the file are read into the new deck's folder,
//! a deck is written as a folder (`<title>/deck.md` and `media/`) the way Marp and Slidev users keep theirs.
//!
//! - [`import_markdown`]: reads the file (`markdown::import`), then each picture it names, from the folder the file is in. A
//!   picture is stored under a plain name of the deck's folder (`media/md-<n>-<name>`), whatever path the file gave it. A
//!   picture that is missing, too big for the caps or past the count is left out and counted; the deck draws a
//!   placeholder in its place. So is a file that is no picture and no video: the text of somebody else can name `![](taxes.pdf)`,
//!   and the deck would carry the person's file to whoever gets it back.
//! - [`export_markdown`]: writes `show/exports/<title>/deck.md` and the pictures it names beside it under the keys the
//!   text uses.
//!
//! Blocking calls on the storage thread, like the deck's own. The words of a failure are English (a worker has no language).

use std::path::Path;

use azul_appkit::files::read_beside;
use azul_storage::{Drive, DriveError};

use crate::{
    limits::{MAX_FILE_PICTURE_BYTES, MAX_MARKDOWN_PICTURES},
    markdown::{export, import, ExportOptions, ExportReport, ImportOptions, ImportReport},
    model::{Deck, Element, ElementKind},
    storage::{deck_key, good_media_key, media_key, LoadedDeck, APP_FOLDER},
    template::slug,
};

fn why(e: DriveError) -> String {
    e.to_string()
}

/// A deck made from a Markdown file.
#[derive(Debug, Clone)]
pub struct MarkdownImport {
    /// The deck and its pictures (key, bytes); both are written to the deck's folder already.
    pub loaded: LoadedDeck,
    /// The name of the template the file asks for; the window looks for one of that name.
    pub template: Option<String>,
    /// What was read as plain text, cut or left out.
    pub report: ImportReport,
    /// Pictures the file names that could not be read, were too many or too big, and files it names that are no pictures.
    pub pictures_missing: usize,
}

/// The key a picture of the file has in the deck's folder: one plain name, the number first so that two files of the
/// same name stay two.
fn flat_key(n: usize, path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let flat: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
        .take(60)
        .collect();
    format!("media/md-{n:03}-{flat}")
}

/// What the first bytes of a file say that it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Content {
    Picture,
    Video,
    Other,
}

/// What `bytes` are, whatever the file is called.
fn content_of(bytes: &[u8]) -> Content {
    let pictures: [&[u8]; 6] = [b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff", b"GIF87a", b"GIF89a", b"II*\0", b"MM\0*"];
    if pictures.iter().any(|start| bytes.starts_with(start))
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
        // the two bytes after "BM" and its length are zero in every bitmap; a text that begins with "BM" has none
        || (bytes.starts_with(b"BM") && bytes.get(6..10) == Some(&[0; 4]))
        || is_svg(bytes)
    {
        return Content::Picture;
    }
    let boxes: [&[u8]; 4] = [b"ftyp", b"moov", b"mdat", b"wide"];
    let is_video = boxes.iter().any(|kind| bytes.get(4..8) == Some(*kind)) || bytes.starts_with(b"\x1a\x45\xdf\xa3") || bytes.starts_with(b"OggS");
    if is_video { Content::Video } else { Content::Other }
}

/// Whether `bytes` are an SVG drawing: XML whose first element is `<svg`.
fn is_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned();
    let mut rest = head.trim_start_matches('\u{feff}').trim_start();
    // what may stand before the first element: the declaration, comments, a document type
    loop {
        let end = if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            ">"
        } else {
            break;
        };
        let Some((_, after)) = rest.split_once(end) else {
            return false;
        };
        rest = after.trim_start();
        // the end of a document type that names entities
        rest = rest.strip_prefix("]>").unwrap_or(rest).trim_start();
    }
    rest.starts_with("<svg")
}

fn rekey_element(element: &mut Element, renames: &[(String, String)]) {
    match &mut element.kind {
        ElementKind::Image { media, .. } | ElementKind::Video { media } => {
            if let Some((_, new)) = renames.iter().find(|(old, _)| old == media) {
                media.clone_from(new);
            }
        }
        ElementKind::Group { children } => {
            for child in children {
                rekey_element(child, renames);
            }
        }
        _ => {}
    }
}

/// The deck's picture keys changed as `renames` say, `(key in the file, key in the deck)`.
pub fn rekey_deck(deck: &mut Deck, renames: &[(String, String)]) {
    for slide in &mut deck.slides {
        for element in &mut slide.elements {
            rekey_element(element, renames);
        }
        if let Some(background) = &mut slide.background_image {
            if let Some((_, new)) = renames.iter().find(|(old, _)| *old == background.media) {
                background.media.clone_from(new);
            }
        }
    }
}

/// Reads the Markdown file at `path` as a deck of its own (`options.id` is its folder), with the pictures beside the file,
/// and writes the deck and the pictures to `drive` (the pictures first, `deck.json` last).
///
/// # Errors
/// The file cannot be read, or the drive fails. A file that is no good Markdown is read as far as it goes: the report says
/// what was cut.
pub fn import_markdown(drive: &dyn Drive, path: &Path, options: &ImportOptions) -> Result<MarkdownImport, String> {
    let bytes = azul_appkit::files::read_outside(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let made = import(&text, options);
    let mut deck = made.deck;
    let mut renames: Vec<(String, String)> = Vec::new();
    let mut pictures: Vec<(String, Vec<u8>)> = Vec::new();
    let mut missing = 0_usize;
    let mut total = 0_usize;
    for (n, relative) in made.media.iter().enumerate() {
        if n >= MAX_MARKDOWN_PICTURES {
            missing += made.media.len() - n;
            break;
        }
        let new = flat_key(n, relative);
        renames.push((relative.clone(), new.clone()));
        match read_beside(path, relative, MAX_FILE_PICTURE_BYTES.saturating_sub(total)) {
            Ok(bytes) if content_of(&bytes) != Content::Other && good_media_key(&deck.id, &new) => {
                total += bytes.len();
                pictures.push((new, bytes));
            }
            Ok(_) | Err(_) => missing += 1,
        }
    }
    rekey_deck(&mut deck, &renames);
    for (key, bytes) in &pictures {
        drive.put(&media_key(&deck.id, key), bytes).map_err(why)?;
    }
    drive.put(&deck_key(&deck.id), deck.to_json().as_bytes()).map_err(why)?;
    Ok(MarkdownImport {
        loaded: (Box::new(deck), pictures),
        template: made.template,
        report: made.report,
        pictures_missing: missing,
    })
}

/// A deck written as Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownExport {
    /// The key of the Markdown file (`show/exports/<title>/deck.md`).
    pub key: String,
    /// What stays in the deck file only.
    pub report: ExportReport,
    /// Pictures the text names that the deck's folder lacks.
    pub pictures_missing: usize,
}

/// The folder an export goes to: the title as a plain name, `deck` when it has none.
#[must_use]
pub fn export_folder(title: &str) -> String {
    let name = slug(title);
    let name = if name.is_empty() { String::from("deck") } else { name };
    format!("{APP_FOLDER}/exports/{name}")
}

/// The folder an export goes to: `base`, or `base-2` and so on when another deck of the same title was exported there.
fn free_folder(drive: &dyn Drive, base: &str, text: &[u8]) -> Result<String, String> {
    for n in 1..=1_000 {
        let folder = if n == 1 { base.to_string() } else { format!("{base}-{n}") };
        match drive.get(&format!("{folder}/deck.md")) {
            Err(azul_storage::DriveError::NotFound { .. }) => return Ok(folder),
            Ok(there) if there == text => return Ok(folder),
            Ok(_) => {}
            Err(e) => return Err(why(e)),
        }
    }
    Err(why(azul_storage::DriveError::Conflict { key: base.to_string() }))
}

/// Writes `deck` as `show/exports/<title>/deck.md` and the pictures it names beside it, under the keys the text uses
/// (the text last: a file that is there has its pictures).
///
/// # Errors
/// The drive fails.
pub fn export_markdown(drive: &dyn Drive, deck: &Deck, options: &ExportOptions) -> Result<MarkdownExport, String> {
    let written = export(deck, options);
    let base = free_folder(drive, &export_folder(azul_appkit::own_version::without_mark(&deck.title)), written.markdown.as_bytes())?;
    let mut missing = 0_usize;
    for key in &written.media {
        if !good_media_key(&deck.id, key) {
            missing += 1;
            continue;
        }
        match drive.get(&media_key(&deck.id, key)) {
            Ok(bytes) => drive.put(&format!("{base}/{key}"), &bytes).map_err(why)?,
            Err(_) => missing += 1,
        }
    }
    let key = format!("{base}/deck.md");
    drive.put(&key, written.markdown.as_bytes()).map_err(why)?;
    Ok(MarkdownExport {
        key,
        report: written.report,
        pictures_missing: missing,
    })
}

#[cfg(test)]
#[path = "md_files_test.rs"]
mod md_files_test;
