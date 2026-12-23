//! The size of every picture of the site, written into the markup.
//!
//! A picture whose size the browser learns only when the file arrives pushes the text under it
//! down when it does. The generator knows the files. After the pages are written,
//! [`annotate_tree`] gives every `<img>` a `width` and a `height` from the header of its file
//! (PNG, JPEG, GIF, WebP, SVG), and a `loading="lazy"` and `decoding="async"` unless the picture
//! is at the top of a page. The text of the pages is not changed: the pass works on the finished
//! HTML, so the markdown of the guide and the blog, the templates and the generated pages all
//! get the same.
//!
//! A picture may have a file for another language of the site next to it: `desktop-1.de.webp` next to
//! `desktop-1.webp` (`site_pictures::language_file`). A page under `/de/` shows that file. Every other
//! page names it in `data-src-de`, and the script of the languages (`doc/templates/i18n.js`) shows it to a reader of
//! German. A picture with no such file is the English one in every language.
//!
//! [`verify_tree`] holds the result: a picture without a size, whose size the pass could not
//! read, fails the build. A picture may be left out of the rule only by an entry in [`ALLOWED`]
//! with its reason. A picture that has a light and a dark file must have the same size in both,
//! so that the page does not shift when the theme changes.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use super::{html_scan::attribute, site_pictures};

/// Pictures that may have no size in the markup: part of the `src`, and why. The list is empty on
/// purpose. An entry needs a reason that a reader of the list can check.
pub static ALLOWED: &[(&str, &str)] = &[];

// ---------------------------------------------------------------------------------------------
// The size of a picture file
// ---------------------------------------------------------------------------------------------

/// The pixel size a picture file declares, read from its header. A file that is not a picture of
/// a known kind, or is damaged, is an error and not a panic.
pub fn dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    let (kind, found) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("PNG", png(bytes))
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        ("JPEG", jpeg(bytes))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        ("GIF", gif(bytes))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        ("WebP", super::site_screens::webp_dimensions(bytes))
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) if text.contains("<svg") => ("SVG", svg(text)),
            _ => return Err("not a picture of a known kind".to_string()),
        }
    };
    match found {
        Some((w, h)) if w > 0 && h > 0 => Ok((w, h)),
        Some(_) => Err(format!("the {kind} declares a size of zero")),
        None => Err(format!("the {kind} header is damaged or cut short")),
    }
}

fn png(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    Some((w, h))
}

fn gif(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 10 {
        return None;
    }
    let w = u32::from(u16::from_le_bytes([b[6], b[7]]));
    let h = u32::from(u16::from_le_bytes([b[8], b[9]]));
    Some((w, h))
}

/// A JPEG is a list of segments. The frame header (SOF) holds the size.
fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xff {
            return None;
        }
        let marker = b[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        // Markers without a length.
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            if i + 9 > b.len() {
                return None;
            }
            let h = u32::from(u16::from_be_bytes([b[i + 5], b[i + 6]]));
            let w = u32::from(u16::from_be_bytes([b[i + 7], b[i + 8]]));
            return Some((w, h));
        }
        if len < 2 {
            return None;
        }
        i += 2 + len;
    }
    None
}

/// An attribute of the root tag of an SVG.
fn svg_attr(tag: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let at = tag.find(&key)? + key.len();
    let rest = &tag[at..];
    Some(rest[..rest.find('"')?].to_string())
}

/// The size an SVG declares: its `width` and `height` when both are plain numbers (or pixels),
/// else the size of its `viewBox`.
fn svg(text: &str) -> Option<(u32, u32)> {
    let start = text.find("<svg")?;
    let end = text[start..].find('>')? + start;
    let tag = &text[start..end];
    let number = |v: String| v.trim().trim_end_matches("px").trim().parse::<f64>().ok();
    if let (Some(w), Some(h)) = (
        svg_attr(tag, "width").and_then(number),
        svg_attr(tag, "height").and_then(number),
    ) {
        return Some((w.round() as u32, h.round() as u32));
    }
    let view_box = svg_attr(tag, "viewBox")?;
    let parts: Vec<f64> = view_box
        .split(|c: char| c == ' ' || c == ',')
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect();
    if parts.len() == 4 {
        Some((parts[2].round() as u32, parts[3].round() as u32))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// The tags of a page
// ---------------------------------------------------------------------------------------------

/// Does `rest` open the tag `name`, as in `<script ` or `<script>`?
fn opens(rest: &str, name: &str) -> bool {
    let b = rest.as_bytes();
    b.len() > name.len() + 1
        && rest[1..].starts_with(name)
        && matches!(b[1 + name.len()], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
}

/// The places of the `<img>` tags of a page, as (start, end) byte offsets. Tags inside a comment,
/// a `<script>` or a `<style>` are text and are skipped.
fn find_tags(html: &str) -> Vec<(usize, usize)> {
    let bytes = html.as_bytes();
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &lower[i..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(bytes.len(), |p| i + p + 3);
            continue;
        }
        if opens(rest, "script") || opens(rest, "style") {
            let close = if opens(rest, "script") { "</script" } else { "</style" };
            i = rest.find(close).map_or(bytes.len(), |p| i + p + close.len());
            continue;
        }
        if opens(rest, "img") {
            let mut j = i + 4;
            let mut quote = 0u8;
            while j < bytes.len() {
                let c = bytes[j];
                if quote != 0 {
                    if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            out.push((i, j + 1));
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}

/// The attributes of an `<img>` tag, names in lower case, in order.
fn attrs(tag: &str) -> Vec<(String, String)> {
    let inner = &tag[4..tag.len() - 1];
    let b = inner.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        if start == i {
            break;
        }
        let name = inner[start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let quote = b[i];
                i += 1;
                let from = i;
                while i < b.len() && b[i] != quote {
                    i += 1;
                }
                value = inner[from..i].to_string();
                if i < b.len() {
                    i += 1;
                }
            } else {
                let from = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = inner[from..i].trim_end_matches('/').to_string();
            }
        }
        out.push((name, value));
    }
    out
}

/// A size written as a plain number of pixels.
fn pixels(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok().filter(|v| *v > 0)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file a `src` names: root-relative from the root of the site, else relative to the page.
/// `None` for an address of another site and for a `data:` address.
fn resolve(root: &Path, page: &Path, src: &str) -> Option<PathBuf> {
    let src = src.split(['?', '#']).next().unwrap_or("");
    if src.is_empty() || src.starts_with("data:") || src.starts_with("http://") || src.starts_with("https://") || src.starts_with("//") {
        return None;
    }
    let src = percent_decode(src);
    let file = match src.strip_prefix('/') {
        Some(rest) => root.join(rest),
        None => page.parent()?.join(&src),
    };
    file.is_file().then_some(file)
}

/// `x/index.html` is the twin of `x.html`: the generator writes the same page to both. A relative
/// address written for `x.html` is one folder off in the twin. This finds the file such an address
/// names from the place of `x.html`, and gives it as a root-relative address that is right in both.
fn resolve_twin(root: &Path, page: &Path, src: &str) -> Option<(PathBuf, String)> {
    if page.file_name()? != "index.html" || src.starts_with('/') {
        return None;
    }
    let dir = page.parent()?;
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let flat = dir.parent()?.join(format!("{name}.html"));
    if !flat.is_file() {
        return None;
    }
    let file = resolve(root, &flat, src)?;
    let rel = file.strip_prefix(root).ok()?;
    let rooted = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
    Some((file, rooted))
}

/// A picture at the top of a page is loaded at once. The others wait until they are near.
fn is_eager(attrs: &[(String, String)]) -> bool {
    let class = attribute(attrs, "class").unwrap_or("");
    class.contains("hero") || class.contains("nav-") || class.contains("logo") || attribute(attrs, "loading").is_some()
}

/// What the pass found in the pages.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Pictures that got a size.
    pub sized: usize,
    /// Pictures that had one.
    pub had_size: usize,
    /// Pictures that have a file for another language.
    pub in_languages: usize,
    /// Pages that were rewritten.
    pub pages_changed: usize,
    /// Pictures whose address was one folder off in the twin of a page and was corrected.
    pub fixed: usize,
    /// What is wrong: a picture without a size that is not allowed, a file that cannot be read,
    /// a light and a dark file of different sizes.
    pub problems: Vec<String>,
}

type Cache = HashMap<PathBuf, Result<(u32, u32), String>>;

fn file_size(cache: &mut Cache, file: &Path) -> Result<(u32, u32), String> {
    if let Some(known) = cache.get(file) {
        return known.clone();
    }
    let result = fs::read(file)
        .map_err(|e| format!("cannot be read: {e}"))
        .and_then(|bytes| dimensions(&bytes));
    cache.insert(file.to_path_buf(), result.clone());
    result
}

fn allowed(src: &str) -> bool {
    ALLOWED.iter().any(|(part, _)| src.contains(part))
}

/// One page: the same HTML with a size and the loading hints in every `<img>` that lacks them.
/// The problems it finds are added to `report`.
fn annotate_page(root: &Path, page: &Path, html: &str, write: bool, languages: &[String], cache: &mut Cache, report: &mut Report) -> String {
    let mut out = String::with_capacity(html.len() + 256);
    let mut at = 0;
    let shown = page.strip_prefix(root).unwrap_or(page).display().to_string();
    for (start, end) in find_tags(html) {
        out.push_str(&html[at..start]);
        at = end;
        let mut tag_text = html[start..end].to_string();
        let a = attrs(&tag_text);
        let mut src = attribute(&a, "src").unwrap_or("").to_string();
        // A twin page with an address that is one folder off gets the right one (see resolve_twin).
        let mut twin_file = None;
        if write && resolve(root, page, &src).is_none() {
            if let Some((file, rooted)) = resolve_twin(root, page, &src) {
                let old = format!("src=\"{src}\"");
                if tag_text.contains(&old) {
                    tag_text = tag_text.replacen(&old, &format!("src=\"{rooted}\""), 1);
                    report.fixed += 1;
                    src = rooted;
                    twin_file = Some(file);
                }
            }
        }
        let mut add = String::new();
        if write {
            let shown_in = Path::new(&shown).components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
            let english = resolve(root, page, &src).and_then(|f| fs::canonicalize(f).ok());
            for code in languages {
                let (Some(named), Some(english)) = (site_pictures::language_file(&src, code), &english) else { continue };
                let Some(file) = resolve(root, page, &named) else { continue };
                match (file_size(cache, english), file_size(cache, &file)) {
                    (Ok(a), Ok(b)) if a != b => {
                        report.problems.push(format!("{shown}: the picture {named} is {}x{}, the English one {}x{}", b.0, b.1, a.0, a.1));
                        continue;
                    }
                    (_, Err(e)) => {
                        report.problems.push(format!("{shown}: the picture {named} {e}"));
                        continue;
                    }
                    _ => {}
                }
                let old = format!("src=\"{src}\"");
                if shown_in.as_deref() == Some(code.as_str()) && tag_text.contains(&old) {
                    tag_text = tag_text.replacen(&old, &format!("src=\"{named}\""), 1);
                    src = named;
                    report.in_languages += 1;
                    break;
                }
                let attr = format!("data-src-{}", code.to_ascii_lowercase());
                if attribute(&a, &attr).is_none() {
                    add.push_str(&format!(" {attr}=\"{named}\""));
                    report.in_languages += 1;
                }
            }
        }
        let tag = tag_text.as_str();
        let width = attribute(&a, "width");
        let height = attribute(&a, "height");
        let (w, h) = (width.and_then(pixels), height.and_then(pixels));
        let (mut now_w, mut now_h) = (w, h);
        let sized = w.is_some() && h.is_some();
        let broken = (width.is_some() && w.is_none()) || (height.is_some() && h.is_none());
        let style_box = attribute(&a, "style").is_some_and(|s| s.contains("aspect-ratio"));
        if sized {
            report.had_size += 1;
        } else if write && !broken {
            if let Some(file) = twin_file.clone().or_else(|| resolve(root, page, &src)) {
                match file_size(cache, &file) {
                    Ok((fw, fh)) => {
                        let (nw, nh) = match (w, h) {
                            (Some(w), None) => (w, ((f64::from(w) * f64::from(fh)) / f64::from(fw)).round().max(1.0) as u32),
                            (None, Some(h)) => (((f64::from(h) * f64::from(fw)) / f64::from(fh)).round().max(1.0) as u32, h),
                            _ => (fw, fh),
                        };
                        if w.is_none() {
                            add.push_str(&format!(" width=\"{nw}\""));
                            now_w = Some(nw);
                        }
                        if h.is_none() {
                            add.push_str(&format!(" height=\"{nh}\""));
                            now_h = Some(nh);
                        }
                        report.sized += 1;
                    }
                    Err(e) => report.problems.push(format!("{shown}: the picture {src} {e}")),
                }
            }
        }
        if write && !is_eager(&a) && !src.is_empty() {
            add.push_str(" loading=\"lazy\" decoding=\"async\"");
        }
        let now_sized = now_w.is_some() && now_h.is_some();
        if !now_sized && !style_box && !allowed(&src) {
            let why = if broken {
                "has a width or a height that is not a number of pixels"
            } else if resolve(root, page, &src).is_none() {
                "has no size, and its file is not in the site"
            } else {
                "has no size"
            };
            report.problems.push(format!("{shown}: <img src=\"{src}\"> {why}"));
        }
        if add.is_empty() {
            out.push_str(tag);
        } else {
            let body = &tag[..tag.len() - 1];
            let (body, slash) = match body.strip_suffix('/') {
                Some(b) => (b.trim_end(), " /"),
                None => (body, ""),
            };
            out.push_str(&format!("{body}{add}{slash}>"));
        }
    }
    out.push_str(&html[at..]);
    out
}

/// Every page under `root`. With `write`, a page that changes is written back.
fn process_tree(root: &Path, write: bool) -> anyhow::Result<Report> {
    process_pages(root, &site_pictures::html_pages(root), write)
}

/// Gives the pictures of the listed pages a size and the loading hints, like [`annotate_tree`]
/// does for every page. The pictures are looked up under `root`. The local run of the marketing
/// pages (`azul-doc marketing`) writes a few pages into a finished site and sizes just these.
pub fn annotate_pages(root: &Path, pages: &[PathBuf]) -> anyhow::Result<Report> {
    process_pages(root, pages, true)
}

/// The given pages. With `write`, a page that changes is written back.
fn process_pages(root: &Path, pages: &[PathBuf], write: bool) -> anyhow::Result<Report> {
    let mut cache = Cache::new();
    let mut report = Report::default();
    let languages = site_pictures::released_languages()?;
    for page in pages {
        let Ok(html) = fs::read_to_string(page) else { continue };
        let changed = annotate_page(root, page, &html, write, &languages, &mut cache, &mut report);
        if write && changed != html {
            fs::write(page, changed)?;
            report.pages_changed += 1;
        }
    }
    // A light and a dark file of one picture have the same size.
    let mut pairs: Vec<(&PathBuf, &(u32, u32))> = cache
        .iter()
        .filter_map(|(p, r)| r.as_ref().ok().map(|d| (p, d)))
        .collect();
    pairs.sort();
    for (path, size) in pairs {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.contains(".light.") && !allowed(&name) {
            let twin = path.with_file_name(name.replace(".light.", ".dark."));
            if let Some(Ok(other)) = cache.get(&twin) {
                if other != size {
                    report.problems.push(format!(
                        "{} is {}x{} and its dark twin is {}x{}: the page would shift when the theme changes",
                        path.strip_prefix(root).unwrap_or(path).display(),
                        size.0,
                        size.1,
                        other.0,
                        other.1
                    ));
                }
            }
        }
    }
    report.problems.sort();
    report.problems.dedup();
    Ok(report)
}

/// Gives every picture of the finished site a size and the loading hints, and says what is wrong.
pub fn annotate_tree(root: &Path) -> anyhow::Result<Report> {
    process_tree(root, true)
}

/// What is wrong with the pictures of a finished site, without changing it: one line each.
pub fn verify_tree(root: &Path) -> Vec<String> {
    process_tree(root, false).map(|r| r.problems).unwrap_or_else(|e| vec![e.to_string()])
}

#[cfg(test)]
#[path = "img_dims_test.rs"]
mod img_dims_test;
