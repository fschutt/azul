//! Google Photos in a Takeout: a folder per album and per year, every picture with a JSON file of its information beside it.
//!
//! The name of the information file is the picture's name and `.supplemental-metadata.json`, cut to 46 characters before `.json`, and a
//! number of a second picture of the same name stands in another place (`IMG_1.jpg.supplemental-metadata(1).json` belongs to
//! `IMG_1(1).jpg`). An older export writes `IMG_1.jpg.json`. The information has no place inside the picture here: the date becomes the
//! file's date, and an information file that says more (a description, a place, people) is kept in the folder `Metadata`.

use std::collections::{HashMap, HashSet};

use azul_appkit::job::Stop;

use super::{file_item, list, number, str_of, Reader};
use crate::{
    clean::{base, extension, folder, plausible, split_ext},
    limits::MAX_SMALL_BYTES,
    model::{Kind, Service, Why},
};

/// The characters of an information file's name before `.json`.
const NAME_CHARS: usize = 46;

/// Whether the extension is a picture's or a film's.
#[must_use]
pub fn is_picture(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff" | "dng" | "raw" | "cr2" | "nef" | "arw" | "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "3gp" | "mpg" | "mts" | "mp"
    )
}

/// The information file names a picture `name` can have, best first.
#[must_use]
pub fn info_names(name: &str) -> Vec<String> {
    let cut = |s: String| s.chars().take(NAME_CHARS).collect::<String>();
    let (stem, ext) = split_ext(name);
    // an edited copy has no information of its own: it is the original's
    let original = ["-edited", "-bearbeitet", "-modifié", "-editado", "-modificato", "-bewerkt"].iter().find_map(|e| stem.strip_suffix(e));
    let mut names = Vec::new();
    for stem in std::iter::once(stem).chain(original) {
        let full = if ext.is_empty() { stem.to_string() } else { format!("{stem}.{ext}") };
        names.push(format!("{}.json", cut(format!("{full}.supplemental-metadata"))));
        names.push(format!("{}.json", cut(full.clone())));
        // the number of a second picture of one name
        if let Some((head, number)) = stem.strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
                let plain = if ext.is_empty() { head.to_string() } else { format!("{head}.{ext}") };
                names.push(format!("{}({number}).json", cut(format!("{plain}.supplemental-metadata"))));
                names.push(format!("{}({number}).json", cut(plain)));
            }
        }
        // the oldest exports: without the picture's extension
        names.push(format!("{}.json", cut(stem.to_string())));
    }
    names
}

/// The pictures of the folders that hold information files.
pub(super) fn read(r: &mut Reader<'_>, infos: &[usize], perhaps_albums: &[usize]) -> Result<(), Stop> {
    let full = r.wants(Kind::Pictures);
    let mut by_path: HashMap<String, usize> = HashMap::new();
    let mut dirs: HashSet<String> = HashSet::new();
    let mut albums: HashMap<String, String> = HashMap::new();
    let mut ticker = r.token.ticker(256);
    let mut told: Vec<usize> = Vec::new();
    for &index in perhaps_albums {
        ticker.tick()?;
        let Ok(text) = r.bundle.text(index, MAX_SMALL_BYTES) else { continue };
        let Ok(info) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        // Google writes the date as an object with a timestamp; a metadata.json of the person's own is a file like any other
        if info.get("date").and_then(|d| d.get("timestamp")).is_none() {
            continue;
        }
        let dir = folder(&r.entry(index).path).to_string();
        let title = crate::clean::line(str_of(&info, "title"), 100);
        if !title.is_empty() {
            albums.insert(dir.clone(), title);
        }
        dirs.insert(dir);
        let mut more = std::collections::BTreeMap::new();
        super::unread(&info, &["title", "date", "access"], &mut more);
        if more.is_empty() && str_of(&info, "title").chars().count() <= 100 {
            r.take(index); // its title is the folder's name now
        } else {
            told.push(index);
        }
    }
    for &index in infos {
        ticker.tick()?;
        let path = r.entry(index).path.clone();
        dirs.insert(folder(&path).to_string());
        by_path.insert(path, index);
    }
    if dirs.is_empty() {
        return Ok(());
    }
    // an album that says more than its title keeps its file
    for index in told {
        let dir = folder(&r.entry(index).path).to_string();
        let folders = vec![String::from("Metadata"), album_of(&dir, &albums)];
        let item = file_item(r, index, Service::GooglePhotos, folders, true);
        r.found.files.push(item);
    }
    let mut dates: HashMap<usize, Option<u64>> = HashMap::new();
    let mut telling: HashSet<usize> = HashSet::new();
    let mut used: HashSet<usize> = HashSet::new();
    for index in r.free() {
        ticker.tick()?;
        let path = r.entry(index).path.clone();
        let dir = folder(&path).to_string();
        if !dirs.contains(&dir) || !is_picture(base(&path)) {
            continue;
        }
        let info = info_names(base(&path)).into_iter().find_map(|name| by_path.get(&if dir.is_empty() { name } else { format!("{dir}/{name}") }).copied());
        let mut taken_at = None;
        if let Some(info) = info {
            used.insert(info);
            if full {
                taken_at = match dates.get(&info) {
                    Some(date) => *date,
                    None => {
                        let (date, tells) = information(r, info);
                        if tells {
                            telling.insert(info);
                        }
                        dates.insert(info, date);
                        date
                    }
                };
            }
        }
        let folders = vec![album_of(&dir, &albums)];
        let mut item = file_item(r, index, Service::GooglePhotos, folders, true);
        item.modified = taken_at.or(item.modified);
        r.found.files.push(item);
    }
    if !full {
        for &index in infos {
            r.take(index);
        }
        return Ok(());
    }
    // information that says more than the date, and information whose picture is not here (in a part that is missing)
    let mut without = 0;
    for &index in infos {
        if r.is_taken(index) {
            continue;
        }
        let lonely = !used.contains(&index);
        if lonely {
            without += 1;
        }
        if lonely || telling.contains(&index) {
            let dir = folder(&r.entry(index).path).to_string();
            let folders = vec![String::from("Metadata"), album_of(&dir, &albums)];
            let item = file_item(r, index, Service::GooglePhotos, folders, true);
            r.found.files.push(item);
        } else {
            // its date is the date of the picture's file: nothing is left behind
            r.take(index);
        }
    }
    r.leave_many("Google Photos", Why::NotInExport, without);
    Ok(())
}

/// The album of a folder: its full title, else its name; a picture beside no folder is in the service's own.
fn album_of(dir: &str, albums: &HashMap<String, String>) -> String {
    albums.get(dir).cloned().unwrap_or_else(|| base(dir).to_string())
}

/// When the picture was taken, and whether its information says more than that.
fn information(r: &mut Reader<'_>, index: usize) -> (Option<u64>, bool) {
    let Some(text) = r.bundle.text(index, MAX_SMALL_BYTES).ok() else { return (None, true) };
    let Ok(info) = serde_json::from_str::<serde_json::Value>(&text) else { return (None, true) };
    let date = info.get("photoTakenTime").and_then(|t| number(t, "timestamp")).and_then(plausible);
    let place = |field: &str| info.get(field).is_some_and(|g| ["latitude", "longitude"].iter().any(|k| g.get(k).and_then(serde_json::Value::as_f64).is_some_and(|v| v != 0.0)));
    let tells = !str_of(&info, "description").trim().is_empty()
        || place("geoData")
        || place("geoDataExif")
        || !list(&info, "people").is_empty()
        || !list(&info, "comments").is_empty()
        || super::flag(&info, "favorited")
        || super::flag(&info, "trashed")
        || super::flag(&info, "archived");
    (date, tells)
}
