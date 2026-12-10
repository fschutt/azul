//! The downloads of the Storage Server: the buttons of its page and the table of its docs page.
//!
//! The data is at the top of `doc/storage_pages/storage_server.toml`: where the files are
//! (`[downloads]`), one `[[download]]` for each button, and the files that have no button
//! (`[[extra_file]]`). The files are not in this repository.
//! A job of the private repository builds them and puts them, as the assets of one release, into a
//! public repository that holds nothing else (`.github/workflows/storage-publish.yml` there).
//! The links are computed from the repository and the stable tag of that release, so the site build
//! needs no network and no access to the private repository.
//!
//! A file that is not published (yet) must not be a dead link. The page lists its files in
//! `storage-downloads.json`, and the deploy of the site (rust.yml) asks GitHub which assets the
//! release has and runs `scripts/prune_dead_release_links.py` on the page. A button whose file is
//! missing becomes a disabled button that says "Not yet available".

use serde_derive::Deserialize;

/// Where the files are.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// `owner/name` of the public repository that holds the release.
    pub repo: String,
    /// The tag of the release whose assets are the newest files. It is stable: the files change, the
    /// address does not.
    pub tag: String,
    /// The file with the SHA-256 of every other file.
    pub checksums: File,
}

/// One file of a release: the words of its link and its name in the release.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// The words of the link.
    pub name: String,
    /// The name of the file in the release.
    pub file: String,
    /// What the file is, in a few words: the docs page says it beside the link.
    #[serde(default)]
    pub about: String,
    /// Optional OS family (`linux`, `macos`, `windows`, `android`) for browser OS auto-detection.
    #[serde(default)]
    pub os: String,
    /// Optional human OS name (`Linux`, `macOS`, `Windows`, `Android`) for the auto-detected button.
    #[serde(default)]
    pub os_label: String,
}

/// One button. Its first file is what the button downloads. The other files of the download are
/// listed on the docs page.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    /// The words on the button.
    pub label: String,
    pub files: Vec<File>,
}

fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Everything that is wrong with the data of the buttons.
pub fn problems(settings: &Option<Settings>, downloads: &[Download], extra: &[File]) -> Vec<String> {
    let mut out = Vec::new();
    let Some(s) = settings else {
        if !downloads.is_empty() || !extra.is_empty() {
            out.push("[[download]] needs the [downloads] table (repo, tag)".to_string());
        }
        return out;
    };
    let repo_ok = s.repo.split('/').count() == 2 && s.repo.split('/').all(plain_name);
    if !repo_ok {
        out.push(format!("[downloads] repo `{}` is not owner/name", s.repo));
    }
    if !plain_name(&s.tag) {
        out.push(format!("[downloads] tag `{}` is not a plain tag", s.tag));
    }
    let mut files: Vec<&str> = vec![s.checksums.file.as_str()];
    let check_file = |what: &str, f: &File, out: &mut Vec<String>| {
        if f.name.trim().is_empty() || !f.name.is_ascii() {
            out.push(format!("{what}: a file needs words in ASCII for its link"));
        }
        if !plain_name(&f.file) {
            out.push(format!("{what}: `{}` is not a plain file name", f.file));
        }
        if f.about.trim().is_empty() {
            out.push(format!("{what}: `{}` needs words that say what it is", f.file));
        }
    };
    check_file("[downloads] checksums", &s.checksums, &mut out);
    for d in downloads {
        let what = format!("`{}`", d.label);
        if d.label.trim().is_empty() || !d.label.is_ascii() {
            out.push("a download needs a label in ASCII".to_string());
        }
        if d.files.is_empty() {
            out.push(format!("{what}: no file"));
        }
        for f in &d.files {
            check_file(&what, f, &mut out);
            if files.contains(&f.file.as_str()) {
                out.push(format!("{what}: `{}` is listed twice", f.file));
            }
            files.push(&f.file);
        }
    }
    for f in extra {
        check_file("[[extra_file]]", f, &mut out);
        if files.contains(&f.file.as_str()) {
            out.push(format!("[[extra_file]]: `{}` is listed twice", f.file));
        }
        files.push(&f.file);
    }
    let mut labels: Vec<&str> = Vec::new();
    for d in downloads {
        if labels.contains(&d.label.as_str()) {
            out.push(format!("`{}` is listed twice", d.label));
        }
        labels.push(&d.label);
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The address of a file of the release.
pub fn url(settings: &Settings, file: &str) -> String {
    format!(
        "https://github.com/{}/releases/download/{}/{}",
        settings.repo, settings.tag, file
    )
}

/// The button of one download: the first one is the accent stone, the others raised paper.
fn button(settings: &Settings, d: &Download, primary: bool) -> String {
    let first = &d.files[0];
    format!(
        "<a class=\"btn {}\" href=\"{}\" title=\"{}\">{}</a>\n",
        if primary { "btn-primary" } else { "btn-secondary" },
        esc(&url(settings, &first.file)),
        esc(&first.name),
        esc(&d.label)
    )
}

/// The buttons, below the title of the page: one for each download, then one quiet button for each
/// of `links` (the label and the path of a page of the site). Empty when the data has no download.
pub fn buttons_html(
    settings: &Option<Settings>,
    downloads: &[Download],
    links: &[(&str, &str)],
) -> String {
    let Some(s) = settings else {
        return String::new();
    };
    if downloads.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n\
         <div class=\"app-actions sp-dl\" role=\"group\" aria-label=\"Downloads\">\n",
    );
    for (i, d) in downloads.iter().enumerate() {
        out.push_str(&button(s, d, i == 0));
    }
    for (label, href) in links {
        out.push_str(&format!(
            "<a class=\"btn btn-secondary\" href=\"{}\">{}</a>\n",
            esc(href),
            esc(label)
        ));
    }
    out.push_str("</div>\n");
    out
}

/// The Storage Server hero actions: the primary button (`Download AzCtl`, rewritten by a small
/// browser OS auto-detection script to `Download AzCtl for <OS>` including Android) and a second
/// button linking to the ISO Releases page.
pub fn server_hero_buttons_html(
    settings: &Option<Settings>,
    downloads: &[Download],
    releases_label: &str,
    releases_href: &str,
) -> String {
    let Some(s) = settings else {
        return String::new();
    };
    let Some(primary) = downloads.first() else {
        return String::new();
    };
    let mut out = String::from(
        "<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n\
         <div class=\"app-actions sp-dl\" role=\"group\" aria-label=\"Downloads\">\n",
    );
    out.push_str(&button(s, primary, true));
    out.push_str(&format!(
        "<a class=\"btn btn-secondary\" href=\"{}\">{}</a>\n",
        esc(releases_href),
        esc(releases_label)
    ));
    out.push_str("</div>\n");
    // Build first-per-OS lookup for browser auto-detection (Linux, macOS, Windows, Android).
    let mut entries = Vec::new();
    let mut seen = Vec::new();
    for f in &primary.files {
        if !f.os.is_empty() && !f.os_label.is_empty() && !seen.contains(&f.os.as_str()) {
            seen.push(f.os.as_str());
            entries.push(format!(
                "\"{}\":[\"{}\",\"{}\",\"{}\"]",
                f.os,
                url(s, &f.file),
                f.os_label,
                f.name.replace('"', "")
            ));
        }
    }
    if !entries.is_empty() {
        out.push_str(&format!(
            "<script>(function(){{var m={{{}}};var p=(navigator.userAgentData&&navigator.userAgentData.platform)||navigator.userAgent||\"\";var os=/Android/i.test(p)?\"android\":/Win/i.test(p)?\"windows\":/Mac/i.test(p)?\"macos\":/Linux|X11|CrOS/i.test(p)?\"linux\":\"\";var b=document.querySelector(\".sp-dl a.btn-primary\");var e=m[os];if(b&&e){{b.href=e[0];b.textContent=\"{} for \"+e[1];b.title=e[2];}}}})();</script>\n",
            entries.join(","),
            esc(&primary.label),
        ));
    }
    out
}

/// One row of the table of the docs page: the file, linked by its name, and what it is.
fn row_html(settings: &Settings, f: &File) -> String {
    format!(
        "<tr><td><a href=\"{}\">{}</a></td><td>{}</td></tr>\n",
        esc(&url(settings, &f.file)),
        esc(&f.file),
        esc(&f.about)
    )
}

/// The table of the docs page: every file of the release in the order of [`files`], each linked by
/// its name beside the words that say what it is. A file that is not published shows "Not yet available"
/// in place of its link (the deploy of the site).
pub fn table_html(settings: &Settings, downloads: &[Download], extra: &[File]) -> String {
    let mut out = String::from(
        "<table class=\"sp-files\">\n<thead><tr><th>File</th><th>What it is</th></tr></thead>\n<tbody>\n",
    );
    for f in downloads.iter().flat_map(|d| d.files.iter()).chain(extra.iter()) {
        out.push_str(&row_html(settings, f));
    }
    out.push_str(&row_html(settings, &settings.checksums));
    out.push_str("</tbody>\n</table>\n");
    out
}

/// Every file name of the release the page links, the checksums file last.
pub fn files(settings: &Settings, downloads: &[Download], extra: &[File]) -> Vec<String> {
    let mut out: Vec<String> = downloads
        .iter()
        .flat_map(|d| d.files.iter())
        .chain(extra.iter())
        .map(|f| f.file.clone())
        .collect();
    out.push(settings.checksums.file.clone());
    out
}

/// `storage-downloads.json`: where the files are and which ones the page links. The deploy reads it.
pub fn json(settings: &Settings, downloads: &[Download], extra: &[File]) -> String {
    let mut text = serde_json::to_string_pretty(&serde_json::json!({
        "repo": settings.repo,
        "tag": settings.tag,
        "files": files(settings, downloads, extra),
    }))
    .unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
#[path = "downloads_test.rs"]
mod downloads_test;
