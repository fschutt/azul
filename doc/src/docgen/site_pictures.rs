//! The pictures of a finished site and the pages that show them.
//!
//! The hero pictures (`/heroes/`) and the screenshots of the apps (`/apps/`) are held against the pages of the site
//! the same way: a page that names a picture needs its file, and a file needs a page that shows it. The walk over the
//! pages and the scan for the addresses are here, once. The callers say which pages may show a picture and which
//! files the folder holds.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// The codes of the languages of the site besides English.
pub fn released_languages() -> anyhow::Result<Vec<String>> {
    let languages = crate::l10n::langs::Languages::parse(&crate::l10n::langs::languages_text())
        .map_err(|problems| anyhow::anyhow!("doc/l10n/languages.toml: {}", problems.join("; ")))?;
    Ok(languages.released().iter().map(|l| l.code.clone()).collect())
}

/// The address or the name of the file of a picture in another language: `a/b.webp` is `a/b.de.webp` in German.
/// `None` for an address with no ending, with a query, or of a file that is in that language already.
pub fn language_file(name: &str, code: &str) -> Option<String> {
    let (stem, ending) = name.rsplit_once('.')?;
    if stem.is_empty() || ending.is_empty() || ending.contains(['/', '?', '#']) || stem.ends_with(&format!(".{code}")) {
        return None;
    }
    Some(format!("{stem}.{code}.{ending}"))
}

/// The files of `dir` that show the pictures `english` in the languages `codes`, with what is wrong: such a file is a WebP
/// picture of the size of the English one and within `max_bytes`. `english` are the file names with their pixel sizes.
pub fn language_files(dir: &Path, english: &[(String, (u32, u32))], codes: &[String], max_bytes: impl Fn(&str) -> u64) -> (Vec<String>, Vec<String>) {
    let (mut files, mut problems) = (Vec::new(), Vec::new());
    for (name, size) in english {
        for file in codes.iter().filter_map(|code| language_file(name, code)) {
            let Ok(bytes) = fs::read(dir.join(&file)) else { continue };
            let found = super::site_screens::webp_dimensions(&bytes);
            if found != Some(*size) {
                problems.push(format!("{file}: the size is {found:?}, the English picture is {size:?}"));
            }
            if bytes.len() as u64 > max_bytes(name) {
                problems.push(format!("{file}: {} bytes, the budget of the picture is {}", bytes.len(), max_bytes(name)));
            }
            files.push(file);
        }
    }
    (files, problems)
}

/// Every HTML file below `dir`, in the order of their paths. A folder that cannot be read has no pages.
pub fn html_pages(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .follow_links(true)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && entry.path().extension().is_some_and(|e| e == "html"))
        .map(walkdir::DirEntry::into_path)
        .collect()
}

/// The input folder of a kind of picture, checked by `check`. `Ok(None)` when the folder does not exist and the build
/// does not need it. It is an error when the build requires the folder (`required`): the problem is the path of the
/// folder, `is missing and the build requires`, and `why`.
pub fn load_folder<T>(
    dir: &Path,
    required: bool,
    why: &str,
    check: impl FnOnce(&Path) -> Result<T, Vec<String>>,
) -> Result<Option<T>, Vec<String>> {
    if !dir.is_dir() {
        if required {
            return Err(vec![format!("{} is missing and the build requires {why}", dir.display())]);
        }
        return Ok(None);
    }
    check(dir).map(Some)
}

/// Holds the pictures of a folder against the pages that may show them. `prefix` is the start of the address of a
/// picture (`/heroes/`), `on_disk` the addresses of the `.webp` files the folder holds, in order, and `pages` the files
/// that may show one. A page that names a picture the folder does not hold is a problem, and so is a picture that no
/// page shows. The problems of the pages come first, in the order of the pages.
pub fn scan_pages(site_root: &Path, prefix: &str, on_disk: &[String], pages: &[PathBuf]) -> Vec<String> {
    let mut shown: BTreeSet<String> = BTreeSet::new();
    let mut problems = Vec::new();
    for page in pages {
        let Ok(text) = fs::read_to_string(page) else { continue };
        let mut rest = text.as_str();
        while let Some(at) = rest.find(prefix) {
            rest = &rest[at..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || "/-_.".contains(c))).unwrap_or(rest.len());
            let url = &rest[..end];
            rest = &rest[end..];
            if url.ends_with(".webp") {
                if !on_disk.iter().any(|u| u == url) {
                    problems.push(format!(
                        "{} shows {url}, which is not in the site",
                        page.strip_prefix(site_root).unwrap_or(page.as_path()).display()
                    ));
                }
                shown.insert(url.to_string());
            }
        }
    }
    for url in on_disk {
        if !shown.contains(url) {
            problems.push(format!("{url} is in the site but no page shows it"));
        }
    }
    problems
}

#[cfg(test)]
#[path = "site_pictures_test.rs"]
mod site_pictures_test;
