//! One way to show a picture, on every page of the site.
//!
//! The generators, the templates and the Markdown of the guide and the blog write a plain `<img>`. When the pages are finished,
//! [`dress_tree`] puts each picture that shows something (a screenshot, a drawing with words) into a link to its file:
//!
//! ```html
//! <a class="pic app-feature-shot" href="/apps/workspace/desktop-4.webp" title="Enlarge" style="..."><img ...><span class="pic-zoom"></span></a>
//! ```
//!
//! The link is a window on the picture. A screenshot of a whole program window is too small to be read on a page, so the page shows a
//! cutout of it: `gallery.css` lays the picture under the window at the size and the place the style names. There is no second
//! file: the cutout is as sharp as the picture, the German picture has it too, and the full picture is loaded already when
//! `gallery.js` opens the row of all pictures of the page. Without a script the link opens the file.
//!
//! Where a cutout begins and how large it is stands beside the scene in `scripts/site_screens.toml`; `scripts/site_screens.py` works it
//! out and writes it into `screens.json` (`cut`). A picture that is no scene has a `[[picture]]` entry in the same file.
//!
//! The classes of the picture move to the link, so the styles of a page meet the frame and not the picture inside it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde::Deserialize;

use super::{site_pictures, site_screens};
use crate::l10n::{
    self,
    catalog::Catalog,
    scan::{attr, scan, Attr, Ev},
};

/// A picture with fewer pixels than this stands on the page at its own size, and a larger one would show nothing more: a button of
/// the widgets page, an icon.
const LEAST_AREA: u32 = 120_000;

/// The elements in which a picture is part of something that can be pressed or of the frame of the site.
const CLOSED: [&str; 7] = ["a", "button", "summary", "label", "nav", "footer", "noscript"];

/// The size of the words of a program window, in px of the picture.
const TEXT: u32 = 13;

/// A part of a picture: left, top, width and height, in the px of its `width` and `height`.
pub type Rect = [u32; 4];

/// The cutouts of one picture. Without one the page shows all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct Cuts {
    #[serde(default)]
    pub wide: Option<Rect>,
    /// The closer one, for a phone and for a strip of small pictures.
    #[serde(default)]
    pub phone: Option<Rect>,
}

/// What the site knows of a picture besides its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    pub cuts: Cuts,
    /// The size of its words, in px of the picture. `None`: the picture is there for its look, and nobody has to read it on the page.
    pub text: Option<u32>,
}

/// The pictures by their address without the language and the ending: `/apps/workspace/desktop-4`.
pub type List = BTreeMap<String, Known>;

#[derive(Debug, Deserialize)]
struct Data {
    #[serde(default)]
    picture: Vec<Entry>,
}

/// A `[[picture]]` of `scripts/site_screens.toml`: a picture that is no scene of an app, or all pictures of a folder (`/heroes/*`).
/// `whole` is for a picture that is there for its look.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    address: String,
    #[serde(default)]
    wide: Option<Rect>,
    #[serde(default)]
    phone: Option<Rect>,
    #[serde(default)]
    text: Option<u32>,
    #[serde(default)]
    whole: bool,
}

/// The pictures of the `[[picture]]` list.
///
/// # Errors
///
/// The file is not readable, or an entry says two things at once.
pub fn listed(toml_text: &str) -> Result<List, String> {
    let data: Data = toml::from_str(toml_text).map_err(|e| format!("scripts/site_screens.toml: {e}"))?;
    let mut list = List::new();
    for entry in data.picture {
        if entry.whole && (entry.wide.is_some() || entry.phone.is_some()) {
            return Err(format!("[[picture]] {}: `whole` and a cutout", entry.address));
        }
        let known = Known {
            cuts: Cuts { wide: entry.wide, phone: entry.phone },
            text: (!entry.whole).then(|| entry.text.unwrap_or(TEXT)),
        };
        if list.insert(entry.address.clone(), known).is_some() {
            return Err(format!("[[picture]] {} is listed twice", entry.address));
        }
    }
    Ok(list)
}

/// The pictures of the apps, with the cutouts of their `screens.json`.
fn of_apps(apps: &[site_screens::AppScreens]) -> List {
    let mut list = List::new();
    for app in apps {
        for screen in &app.screens {
            list.insert(plain_address("", &app.url(screen), &[]), Known { cuts: screen.cut, text: Some(screen.text.unwrap_or(TEXT)) });
        }
    }
    list
}

/// The address of a picture of `page` from the root of the site, without its ending and without the code of a language before it.
fn plain_address(page: &str, src: &str, codes: &[String]) -> String {
    let src = src.split(['?', '#']).next().unwrap_or("");
    let base = if src.starts_with('/') { "" } else { page.rsplit_once('/').map_or("", |(dir, _)| dir) };
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(src.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let whole = format!("/{}", parts.join("/"));
    let slash = whole.rfind('/').map_or(0, |at| at + 1);
    let stem = whole[slash..].rfind('.').map_or(whole.as_str(), |dot| &whole[..slash + dot]);
    codes
        .iter()
        .find_map(|code| stem.strip_suffix(code.as_str()).and_then(|s| s.strip_suffix('.')))
        .unwrap_or(stem)
        .to_string()
}

/// The entry of a picture: the one with its address, or the one of its folder (`/docs-flow/*`).
fn entry_of<'a>(list: &'a List, address: &str) -> Option<(&'a String, &'a Known)> {
    list.get_key_value(address).or_else(|| {
        list.iter().find(|(name, _)| name.strip_suffix('*').is_some_and(|folder| address.starts_with(folder)))
    })
}

/// The style of the window on the part `rect` of a picture of `w` by `h` px. `n` tells the numbers of the closer cut from the others.
/// The picture is moved by parts of its own size, so a style sheet may give the window another height.
fn window(rect: Rect, w: u32, h: u32, n: &str) -> String {
    let [x, y, cw, ch] = rect.map(f64::from);
    let (w, h) = (f64::from(w), f64::from(h));
    // `0.0 - x`: no minus before a zero
    format!("--r{n}:{:.4};--z{n}:{:.3}%;--x{n}:{:.3}%;--y{n}:{:.3}%", cw / ch, 100.0 * w / cw, 0.0 - 100.0 * x / w, 0.0 - 100.0 * y / h)
}

/// Is `rect` a part of a picture of `w` by `h` px?
fn inside([x, y, cw, ch]: Rect, w: u32, h: u32) -> bool {
    cw > 0 && ch > 0 && x + cw <= w && y + ch <= h
}

/// A number of px in an attribute.
fn pixels(attrs: &[Attr], name: &str) -> Option<u32> {
    attr(attrs, name)?.trim().parse().ok().filter(|v| *v > 0)
}

/// The size of a picture that gets a link: one with a text for those who do not see it, a size, and more to show than fits.
fn shown(attrs: &[Attr]) -> Option<(u32, u32)> {
    if attr(attrs, "alt").is_none_or(|alt| alt.trim().is_empty()) || attr(attrs, "aria-hidden") == Some("true") {
        return None;
    }
    let (w, h) = (pixels(attrs, "width")?, pixels(attrs, "height")?);
    (w.saturating_mul(h) >= LEAST_AREA).then_some((w, h))
}

/// What the pass found.
#[derive(Debug, Default)]
pub struct Report {
    /// The pictures that got a link.
    pub pictures: usize,
    /// Those of them that show a cutout.
    pub cut: usize,
    pub pages: usize,
    /// The addresses of the list that a page shows.
    met: BTreeSet<String>,
    pub problems: Vec<String>,
}

/// One page: every picture in its link, and the two files of the gallery in the head. `None` when the page has no such picture.
fn dress_page(page: &str, html: &str, list: &List, codes: &[String], word: &str, report: &mut Report) -> Option<String> {
    let mut out = String::with_capacity(html.len() + 1024);
    let mut at = 0;
    let mut closed: usize = 0;
    let mut head_end = None;
    let mut found = false;
    for event in scan(html) {
        match event {
            Ev::Open { name, start, end, attrs, void, .. } => {
                if CLOSED.contains(&name.as_str()) && !void {
                    closed += 1;
                }
                if name != "img" || closed > 0 {
                    continue;
                }
                let Some((w, h)) = shown(&attrs) else { continue };
                let src = attr(&attrs, "src").unwrap_or("");
                let entry = entry_of(list, &plain_address(page, src, codes));
                if let Some((name, _)) = entry {
                    report.met.insert(name.clone());
                }
                let known = entry.map(|(_, known)| *known);
                let cuts = known.map_or_else(Cuts::default, |k| k.cuts);
                for rect in [cuts.wide, cuts.phone].into_iter().flatten() {
                    if !inside(rect, w, h) {
                        report.problems.push(format!("{page}: the cutout {rect:?} is not inside {src} ({w}x{h})"));
                        return None;
                    }
                }
                found = true;
                report.pictures += 1;
                report.cut += usize::from(cuts != Cuts::default());
                let wide = cuts.wide.unwrap_or([0, 0, w, h]);
                let mut style = format!("--w:{};{}", wide[2], window(wide, w, h, ""));
                if let Some(phone) = cuts.phone {
                    style.push_str(&format!(";{}", window(phone, w, h, "2")));
                }
                let text = known.map_or(Some(TEXT), |k| k.text).map_or_else(String::new, |t| format!(" data-text=\"{t}\""));
                let class = attr(&attrs, "class").unwrap_or("");
                let sep = if class.is_empty() { "" } else { " " };
                out.push_str(&html[at..start]);
                out.push_str(&format!(
                    "<a class=\"pic{sep}{class}\" href=\"{src}\" title=\"{word}\" data-i18n-attr=\"title:shell-enlarge\"{text} style=\"{style}\">"
                ));
                out.push_str(&without_class(html, start, end, &attrs));
                out.push_str("<span class=\"pic-zoom\"></span></a>");
                at = end;
            }
            Ev::Close { name, start, .. } => {
                if CLOSED.contains(&name.as_str()) {
                    closed = closed.saturating_sub(1);
                }
                if name == "head" && head_end.is_none() {
                    head_end = Some(start);
                }
            }
            Ev::Text { .. } | Ev::Raw { .. } | Ev::Skip { .. } => {}
        }
    }
    if !found {
        return None;
    }
    out.push_str(&html[at..]);
    // No picture stands before the end of the head, so its place is the same in `out`.
    match head_end {
        Some(place) => out.insert_str(place, "<link rel=\"stylesheet\" href=\"/gallery.css\"><script src=\"/gallery.js\" defer></script>"),
        None => {
            report.problems.push(format!("{page}: a page with pictures and without a head"));
            return None;
        }
    }
    report.pages += 1;
    Some(out)
}

/// The tag of a picture without its `class`.
fn without_class(html: &str, start: usize, end: usize, attrs: &[Attr]) -> String {
    let tag = &html[start..end];
    let Some(class) = attrs.iter().find(|a| a.name == "class") else { return tag.to_string() };
    let from = html[start..class.vstart].rfind("class").map_or(class.vstart, |at| start + at);
    // the value and the quote after it
    let to = (class.vend + 1).min(end);
    format!("{}{}", html[start..from].trim_end(), &html[to..end])
}

/// The word on the picture in the language of a page: `/de/...` is German, every other page English until the script changes it.
fn words(project_root: &Path, codes: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for code in codes {
        let catalog = Catalog::load_dir(code, &project_root.join("doc/l10n").join(code))?;
        if let Some(message) = catalog.message("shell-enlarge") {
            out.insert(code.clone(), l10n::message::plain_text(&message.parts));
        }
    }
    Ok(out)
}

/// Puts every picture of the finished site into its link.
///
/// # Errors
///
/// A cutout that is not inside its picture, an entry of the list that no page shows, a page that cannot be written.
pub fn dress_tree(project_root: &Path, site: &Path, with_screens: bool) -> anyhow::Result<Report> {
    let codes = site_pictures::released_languages()?;
    let toml_text = fs::read_to_string(project_root.join("scripts/site_screens.toml"))?;
    let mut list = listed(&toml_text).map_err(anyhow::Error::msg)?;
    let entries: Vec<String> = list.keys().cloned().collect();
    if let Some(apps) = site_screens::load_input(project_root, with_screens).map_err(|p| anyhow::anyhow!(p.join("\n  ")))? {
        list.extend(of_apps(&apps));
    }
    let english = l10n::plain("shell-enlarge");
    let words = words(project_root, &codes)?;
    let mut report = Report::default();
    for file in site_pictures::html_pages(site) {
        let Ok(html) = fs::read_to_string(&file) else { continue };
        let page = file.strip_prefix(site).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        let word = page.split('/').next().and_then(|code| words.get(code)).unwrap_or(&english);
        if let Some(dressed) = dress_page(&page, &html, &list, &codes, word, &mut report) {
            fs::write(&file, dressed)?;
        }
    }
    if with_screens {
        for address in entries.iter().filter(|a| !report.met.contains(*a)) {
            report.problems.push(format!("[[picture]] {address} is on no page"));
        }
    }
    Ok(report)
}

#[cfg(test)]
#[path = "pictures_test.rs"]
mod pictures_test;
