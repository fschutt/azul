//! KML and KMZ: Google My Maps, Organic Maps and MAPS.ME bookmarks. A placemark with a `Point`
//! is a place, one with a `LineString` a line; the placemarks of a `Folder` are a list named by
//! the folder, the others a list named by the document (else by the file). A KMZ is a zip with
//! the KML inside (`doc.kml`, else the first `.kml`).

use std::io::Read;

use roxmltree::{Document, Node};

use super::{gpx::child_text, Imported};
use crate::saved::{slug, ListKind, PlaceList, SavedPlace, SavedRoute};

/// The most bytes the KML of a KMZ unpacks to: 64 MiB, some hundred thousand places. The file is somebody
/// else's, and one of a few kilobytes unpacks to gigabytes when it was made for that.
const MAX_KML_BYTES: u64 = 64 << 20;
/// The most lists a KML file makes.
const MAX_LISTS: usize = 10_000;

/// KML's coordinates (`lon,lat[,alt]` tuples split by white space) as `(lat, lon)`.
fn coordinates(text: &str) -> Vec<(f64, f64)> {
    text.split_whitespace()
        .filter_map(|tuple| {
            let mut parts = tuple.split(',');
            let lon: f64 = parts.next()?.trim().parse().ok()?;
            let lat: f64 = parts.next()?.trim().parse().ok()?;
            (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
        })
        .collect()
}

/// The placemarks directly in `document` (or in a Document inside it) into the first list; its folders
/// into lists of their own. A folder without a name belongs to the list it stands in.
///
/// The open folders are a list here and not calls of this function: a file may nest them as deep as it
/// likes, and the stack of a thread is small.
fn read_document(document: Node<'_, '_>, imported: &mut Imported) -> Result<(), String> {
    let mut open = vec![(document.children(), 0)];
    while let Some((children, list)) = open.last_mut() {
        let list = *list;
        let Some(node) = children.next() else {
            open.pop();
            continue;
        };
        if node.has_tag_name("Folder") {
            let name = child_text(node, "name");
            if name.is_empty() {
                open.push((node.children(), list));
                continue;
            }
            if imported.lists.len() >= MAX_LISTS {
                return Err(format!("it has more than {MAX_LISTS} folders"));
            }
            imported.lists.push(PlaceList::new(&slug(&name), &name, ListKind::Named));
            open.push((node.children(), imported.lists.len() - 1));
        } else if node.has_tag_name("Document") {
            open.push((node.children(), list));
        } else if node.has_tag_name("Placemark") {
            read_placemark(node, list, imported);
        }
    }
    Ok(())
}

/// A placemark: its point is a place, its line a route; anything else is skipped.
fn read_placemark(node: Node<'_, '_>, list: usize, imported: &mut Imported) {
    let name = child_text(node, "name");
    let geometry_text = |tag: &str| {
        node.descendants()
            .find(|d| d.has_tag_name(tag))
            .and_then(|g| g.children().find(|c| c.has_tag_name("coordinates")))
            .and_then(|c| c.text())
            .map(coordinates)
    };
    if let Some(points) = geometry_text("Point") {
        let Some(&at) = points.first() else {
            imported.skipped += 1;
            return;
        };
        imported.lists[list].places.push(SavedPlace {
            name,
            at,
            note: child_text(node, "description"),
            address: child_text(node, "address"),
            ..SavedPlace::default()
        });
    } else if let Some(points) = geometry_text("LineString").filter(|p| p.len() >= 2) {
        imported.lists[list].routes.push(SavedRoute { name, points });
    } else {
        imported.skipped += 1;
    }
}

/// The lists of a KML file named `name`.
///
/// # Errors
///
/// The file is no XML, no KML, or has more than [`MAX_LISTS`] folders.
pub fn parse_kml(text: &str, name: &str) -> Result<Imported, String> {
    let doc = Document::parse(text).map_err(|e| format!("not XML: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("kml") {
        return Err("not a KML file".to_string());
    }
    let document = root.children().find(|c| c.has_tag_name("Document"));
    let title = document
        .map(|d| child_text(d, "name"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| name.to_string());
    let mut imported = Imported {
        lists: vec![PlaceList::new(&slug(&title), &title, ListKind::Named)],
        ..Imported::default()
    };
    read_document(document.unwrap_or(root), &mut imported)?;
    // A document whose placemarks are all in folders leaves its own list empty.
    if imported.lists.len() > 1 && imported.lists[0].places.is_empty() && imported.lists[0].routes.is_empty() {
        imported.lists.remove(0);
    }
    Ok(imported)
}

/// The lists of a KMZ file named `name`.
///
/// # Errors
///
/// The file is no zip, has no KML in it, or one that is too large ([`MAX_KML_BYTES`]).
pub fn parse_kmz(bytes: &[u8], name: &str) -> Result<Imported, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a KMZ: {e}"))?;
    // zip 9 reads a name as a Result (a name that is no UTF-8 and has no usable fallback is an error): such an entry is skipped.
    let names: Vec<String> = archive.file_names().filter_map(Result::ok).map(std::borrow::Cow::into_owned).collect();
    let kml = names
        .iter()
        .find(|n| n.eq_ignore_ascii_case("doc.kml"))
        .or_else(|| names.iter().find(|n| n.to_ascii_lowercase().ends_with(".kml")))
        .ok_or_else(|| "the KMZ has no KML in it".to_string())?
        .clone();
    let entry = archive.by_name(&kml).map_err(|e| format!("{kml}: {e}"))?;
    parse_kml(&read_text(entry, MAX_KML_BYTES).map_err(|e| format!("{kml}: {e}"))?, name)
}

/// The text of `entry`, refused when it is longer than `most` bytes. They are counted as they come:
/// the size an archive states is its own word.
pub(super) fn read_text(entry: impl Read, most: u64) -> Result<String, String> {
    let mut bytes = Vec::new();
    let read = entry.take(most + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if read as u64 > most {
        return Err(format!("it is larger than {} MB", most >> 20));
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
