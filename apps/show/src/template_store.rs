//! Templates in the person's data folder, through the same [`Drive`] as the decks: `show/templates/<id>/template.json`
//! with the template's pictures beside it under their keys. A template that is listed has its pictures (they are written
//! first, `template.json` last).
//!
//! - [`list_templates`], [`load_template`], [`save_template`]: the folder.
//! - [`import_template_file`], [`export_template_file`]: a `.azshowtpl` file, the form a template is shipped in.
//! - [`apply_to_deck`]: a deck takes a template; the template's pictures are copied into the deck's folder under names of
//!   the deck's own, so a deck stays whole when the template is gone or changed.
//!
//! Blocking calls: they run on the storage thread like the deck's own (`storage::run_job`), never in a callback. The
//! words of a failure are English (a worker has no language).

use std::{collections::BTreeMap, path::Path};

use azul_appkit::phrase::Text;
use azul_storage::{Drive, DriveError};

use crate::{
    limits::{MAX_TEMPLATE_BYTES, MAX_TITLE_CHARS},
    model::{Deck, SlideSize},
    storage::{export_key, good_media_key, media_key, read_picked, APP_FOLDER},
    template::{builtins, read_file, slug, write_file, Template, TemplateFile, TEMPLATE_EXTENSION},
};

/// `show/templates`.
#[must_use]
pub fn templates_folder() -> String {
    format!("{APP_FOLDER}/templates")
}

/// `show/templates/<id>/template.json`.
#[must_use]
pub fn template_key(id: &str) -> String {
    format!("{}/{id}/template.json", templates_folder())
}

/// `show/templates/<id>/<media>`, `media` being the key a template names a picture by.
#[must_use]
pub fn template_media_key(id: &str, media: &str) -> String {
    format!("{}/{id}/{media}", templates_folder())
}

/// The template id of a `show/templates/<id>/template.json` key; `None` for any other key (a picture, a stray file).
#[must_use]
pub fn template_id_of(key: &str) -> Option<&str> {
    let prefix = format!("{}/", templates_folder());
    let id = key.strip_prefix(prefix.as_str())?.strip_suffix("/template.json")?;
    (!id.is_empty() && !id.contains('/') && slug(id) == id).then_some(id)
}

fn why(e: DriveError) -> String {
    e.to_string()
}

/// A template as the Template page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateSummary {
    pub id: String,
    pub name: String,
}

/// A template the person can pick: one saved in the data folder or one the app brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The id of the folder under `show/templates`.
    Saved(String),
    /// The id of a built-in template ([`builtins`]).
    Built(String),
}

/// The template a Markdown file names (`template: Brand`): a saved one whose name or id is `wanted`, else a
/// built-in one, case and punctuation aside (`brand`, `BRAND `, `Brand!` all name "Brand"). A saved template
/// wins over a built-in of the same name: it is the person's own.
#[must_use]
pub fn find_by_name(wanted: &str, saved: &[TemplateSummary], size: SlideSize) -> Option<Pick> {
    let wanted = slug(wanted);
    if wanted.is_empty() {
        return None;
    }
    if let Some(found) = saved.iter().find(|t| slug(&t.name) == wanted || t.id == wanted) {
        return Some(Pick::Saved(found.id.clone()));
    }
    builtins(size)
        .into_iter()
        .find(|t| slug(&t.name) == wanted || t.id == wanted)
        .map(|t| Pick::Built(t.id))
}

/// The built-in template `id` on `size`.
#[must_use]
pub fn built_in(size: SlideSize, id: &str) -> Option<Template> {
    builtins(size).into_iter().find(|t| t.id == id)
}

/// The templates of the folder, by name. A folder that holds no readable `template.json` is not listed.
///
/// # Errors
/// The words of the drive's failure.
pub fn list_templates(drive: &dyn Drive) -> Result<Vec<TemplateSummary>, String> {
    let prefix = format!("{}/", templates_folder());
    let objects = azul_storage::ops::list_all(drive, &prefix).map_err(why)?;
    let mut out = Vec::new();
    for object in objects {
        let Some(id) = template_id_of(&object.key) else {
            continue;
        };
        if object.size > MAX_TEMPLATE_BYTES as u64 {
            continue;
        }
        let Ok(bytes) = drive.get(&object.key) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let Ok(file) = Template::from_json(&text) else {
            continue;
        };
        out.push(TemplateSummary {
            id: id.to_string(),
            name: file.template.name,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// Writes a template and its pictures (by key) to the folder: the pictures first, `template.json` last.
///
/// # Errors
/// The id is no folder name, or the words of the drive's failure.
pub fn save_template(drive: &dyn Drive, template: &Template, media: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    if template.id.is_empty() || slug(&template.id) != template.id {
        return Err(format!("{:?} is no name for a template folder", template.id));
    }
    for (key, bytes) in media {
        let drive_key = template_media_key(&template.id, key);
        if azul_storage::key::check_path_key(&drive_key).is_err() {
            return Err(format!("{key:?} is no name for a picture of a template"));
        }
        drive.put(&drive_key, bytes).map_err(why)?;
    }
    drive.put(&template_key(&template.id), template.to_json().as_bytes()).map_err(why)
}

/// Reads template `id` and the pictures it names (the ones the folder lacks are left out, the template draws without them).
///
/// # Errors
/// The folder has no such template, or it is no template.
pub fn load_template(drive: &dyn Drive, id: &str) -> Result<TemplateFile, String> {
    if slug(id) != id {
        return Err(format!("{id:?} is no name of a template"));
    }
    let bytes = drive.get(&template_key(id)).map_err(why)?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{id}: {e}"))?;
    let mut file = Template::from_json(&text)?;
    // the folder is the template's id
    file.template.id = id.to_string();
    let mut total = 0_usize;
    for key in file.template.media_keys() {
        let Ok(bytes) = drive.get(&template_media_key(id, &key)) else {
            continue;
        };
        total = total.saturating_add(bytes.len());
        if total > MAX_TEMPLATE_BYTES {
            break;
        }
        file.media.insert(key, bytes);
    }
    Ok(file)
}

/// Reads a `.azshowtpl` file from outside the data tree and stores it in the folder. Whoever made the file chose its id, so a template that
/// is there under it stays: the new one gets an id and a name of its own beside it (`brand-2`, "Brand (2)"). The same file added a second time
/// is there already and is not stored again.
///
/// # Errors
/// The file cannot be read, is no template file, is of a newer version, or the drive fails.
pub fn import_template_file(drive: &dyn Drive, path: &Path) -> Result<TemplateFile, Text> {
    let bytes = read_picked(path, MAX_TEMPLATE_BYTES)?;
    let text = String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut file = read_file(&text)?;
    let (id, name) = (file.template.id.clone(), file.template.name.clone());
    // (each round but the last meets another template of the folder, so it ends)
    for number in 1_usize.. {
        if number > 1 {
            file.template.id = numbered(&id, &format!("-{number}"));
            file.template.name = numbered(&name, &format!(" ({number})"));
        }
        match drive.get(&template_key(&file.template.id)) {
            Err(DriveError::NotFound { .. }) => break,
            Err(e) => return Err(why(e).into()),
            Ok(_) => {}
        }
        // (one that is there and is no template any more stays too: it may be a newer version's)
        if load_template(drive, &file.template.id).is_ok_and(|there| there.template == file.template && there.media == file.media) {
            return Ok(file);
        }
    }
    save_template(drive, &file.template, &file.media)?;
    Ok(file)
}

/// `text` with `end` behind it, cut so that both are no longer than an id or a name may be.
fn numbered(text: &str, end: &str) -> String {
    let room = MAX_TITLE_CHARS.saturating_sub(end.chars().count());
    let start: String = text.chars().take(room).collect();
    // (an id has no two dashes in a row, and a name no blank before the next one)
    format!("{}{end}", start.trim_end_matches(['-', ' ']))
}

/// Writes template `id` and its pictures as one `.azshowtpl` file to `show/exports/`; returns the file's key.
///
/// # Errors
/// There is no such template, its pictures do not fit one file, or the drive fails.
pub fn export_template_file(drive: &dyn Drive, id: &str) -> Result<String, String> {
    let file = load_template(drive, id)?;
    let text = write_file(&file.template, &file.media)?;
    let key = export_key(&format!("{id}.{TEMPLATE_EXTENSION}"));
    azul_appkit::safe_write::write_new(drive, &key, text.as_bytes()).map_err(why)
}

/// What a deck took from a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Pictures the template names that its file did not hold: the layouts draw without them.
    pub missing: usize,
    /// The pictures copied into the deck's folder (key in the deck, bytes), for the window to decode.
    pub pictures: Vec<(String, Vec<u8>)>,
}

/// The deck takes the template: its pictures are written to the deck's folder under names of the deck's
/// ([`Template::for_deck`]), then the deck takes the copy ([`Deck::apply_template`]). The deck itself is not saved here.
///
/// # Errors
/// The drive fails.
pub fn apply_to_deck(drive: &dyn Drive, deck: &mut Deck, file: &TemplateFile) -> Result<Applied, String> {
    let (copy, applied) = store_for_deck(drive, &deck.id, file)?;
    deck.apply_template(&copy);
    Ok(applied)
}

/// The first half of [`apply_to_deck`]: the pictures of the template are written to the folder of deck `deck`. Returns the copy of the
/// template the deck takes ([`Deck::apply_template`]).
///
/// # Errors
/// The drive fails.
pub fn store_for_deck(drive: &dyn Drive, deck: &str, file: &TemplateFile) -> Result<(Template, Applied), String> {
    let (copy, changed) = file.template.for_deck();
    let mut pictures = Vec::new();
    let mut missing = 0;
    for (old, new) in changed {
        match file.media.get(&old) {
            Some(bytes) if good_media_key(deck, &new) => {
                drive.put(&media_key(deck, &new), bytes).map_err(why)?;
                pictures.push((new, bytes.clone()));
            }
            _ => missing += 1,
        }
    }
    Ok((copy, Applied { missing, pictures }))
}

#[cfg(test)]
#[path = "template_store_test.rs"]
mod template_store_test;
