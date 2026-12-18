//! `azul-doc l10n sync-pages` and `azul-doc l10n audit`: the words of the pages that no generator keyed by hand.
//!
//! `sync-pages --site <folder>` reads a built site, gives each text that no marker covers its key ([`super::autokey`]) and
//! writes the English of the keys the catalog lacks into `doc/l10n/en/pages-<group>.ftl` (a text that is on pages of several
//! groups goes to `pages-shared.ftl`). It never removes a key, unless `--prune` says that the site is the whole site.
//!
//! `audit --site <folder>` counts what is left: the words that no key covers, by group of pages.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::Context;

use super::{
    autokey::{self, Keyed},
    catalog::Catalog,
    pass::brand_words,
    resolve::{resolve_page, OPEN},
    tree,
};

/// Whether a page is outside the offer: the blog and the pages of the hidden demos.
pub fn exempt(address: &str, hidden: &[String]) -> bool {
    address == "/blog"
        || address.starts_with("/blog/")
        || address == "/ui/blog"
        || address.starts_with("/ui/blog/")
        || crate::docgen::apps::is_hidden_path(hidden, address)
}

/// A page of the site, read.
pub struct SitePage {
    pub address: String,
    /// The page with the keys of the generators resolved.
    pub resolved: String,
    /// The page keyed by the text, and what the keying found.
    pub keyed: Keyed,
}

/// The pages of `site` that are in the offer, each once (a page and its twin `x/index.html` are one page).
pub fn read_site(site: &Path, english: &Catalog) -> anyhow::Result<Vec<SitePage>> {
    anyhow::ensure!(site.is_dir(), "{}: the folder of the built site is missing", site.display());
    let hidden = crate::docgen::apps::hidden_paths();
    let brands = brand_words(english);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for path in crate::docgen::site_pictures::html_pages(site) {
        let rel = path.strip_prefix(site).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let address = tree::page_address(&rel);
        if exempt(&address, &hidden) || !seen.insert(address.clone()) {
            continue;
        }
        let text = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
        // a redirect stub or an embedded fragment has no footer: it is no page a reader sees
        if !text.contains("<footer") {
            continue;
        }
        let resolved = if text.contains(OPEN) { resolve_page(&text, english).html } else { text };
        let resolved = super::docs::mark_islands(&address, &resolved);
        let keyed = autokey::key_page(&resolved, english, &brands);
        out.push(SitePage { address, resolved, keyed });
    }
    Ok(out)
}

/// How many words a text has.
fn word_count(text: &str) -> usize {
    tree::words_of(text).len()
}

/// `l10n audit`: the words no key covers, by group, and the pages with the most. With `group`, the pages of that group; with `texts`,
/// the texts of those pages that no key covers, each once.
pub fn audit(project_root: &Path, site: &Path, group: Option<&str>, texts: bool) -> anyhow::Result<()> {
    let english = Catalog::load_dir("en", &project_root.join("doc").join("l10n").join("en")).context("doc/l10n/en")?;
    let brands = brand_words(&english);
    let pages = read_site(site, &english)?;
    // groups: pages, words with no key, words the catalog can key by text (after the keying), texts refused, sentences cut
    let mut groups: BTreeMap<String, (usize, usize, usize, usize, usize)> = BTreeMap::new();
    let mut per_page: Vec<(usize, String)> = Vec::new();
    let mut shown: BTreeMap<String, usize> = BTreeMap::new();
    for page in &pages {
        let name = autokey::group_of(&page.address);
        let before: usize = tree::unmarked_full(&page.resolved, &brands).iter().map(|t| word_count(t)).sum();
        let left = tree::unmarked_full(&page.keyed.html, &brands);
        let after: usize = left.iter().map(|t| word_count(t)).sum();
        let entry = groups.entry(name.clone()).or_default();
        entry.0 += 1;
        entry.1 += before;
        entry.2 += after;
        entry.3 += page.keyed.refused.len();
        entry.4 += page.keyed.fragments;
        if group.is_none_or(|g| g == name) {
            per_page.push((after, page.address.clone()));
            if texts {
                for text in left {
                    *shown.entry(text).or_default() += 1;
                }
            }
        }
    }
    println!("l10n audit: {} page(s) of the offer in {}", pages.len(), site.display());
    println!("l10n audit: group: pages, words with no key, words with no key in the catalog, texts refused, sentences cut");
    let (mut total_before, mut total_after) = (0, 0);
    for (name, (count, before, after, refused, cut)) in &groups {
        println!("  {name}: {count} page(s), {before} word(s), {after} word(s), {refused} refused, {cut} cut");
        total_before += before;
        total_after += after;
    }
    println!("l10n audit: all: {total_before} word(s) with no key, {total_after} word(s) with no key in the catalog");
    per_page.sort_by(|a, b| b.cmp(a));
    for (words, address) in per_page.iter().take(if group.is_some() { 400 } else { 25 }) {
        println!("  {words:>6}  {address}");
    }
    for (text, count) in &shown {
        println!("  text x{count}: {}", text.chars().take(160).collect::<String>());
    }
    Ok(())
}

/// The file of a group.
fn file_of(group: &str) -> String {
    format!("pages-{group}")
}

/// `l10n sync-pages`: writes the English of the texts that have no key yet.
pub fn sync_pages(project_root: &Path, site: &Path, prune: bool) -> anyhow::Result<()> {
    let en_dir = project_root.join("doc").join("l10n").join("en");
    let english = Catalog::load_dir("en", &en_dir).context("doc/l10n/en")?;
    let pages = read_site(site, &english)?;
    // key -> (source, groups of the pages that use it)
    let mut learned: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut refused: BTreeSet<String> = BTreeSet::new();
    let mut conflicts: Vec<String> = Vec::new();
    for page in &pages {
        let group = autokey::group_of(&page.address);
        for (key, source) in &page.keyed.learned {
            match learned.get_mut(key) {
                Some((had, groups)) => {
                    if had != source {
                        conflicts.push(format!("{key}: `{had}` and `{source}`"));
                    }
                    groups.insert(group.clone());
                }
                None => {
                    learned.insert(key.clone(), (source.clone(), BTreeSet::from([group.clone()])));
                }
            }
        }
        // the keys the page already uses by text: they are in use
        for key in used_keys(&page.keyed.html) {
            used.insert(key);
        }
        for text in &page.keyed.refused {
            refused.insert(format!("{}: {text}", page.address));
        }
    }
    if !conflicts.is_empty() {
        anyhow::bail!("two texts have the same key (change the longer one):\n  {}", conflicts.join("\n  "));
    }
    // where each new key goes
    let mut files: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (key, (source, groups)) in &learned {
        let file = if groups.len() == 1 { file_of(groups.iter().next().map_or("shared", String::as_str)) } else { file_of("shared") };
        files.entry(file).or_default().push((key.clone(), source.clone()));
    }
    let mut written_total = 0usize;
    for (file, entries) in &files {
        let dest = en_dir.join(format!("{file}.ftl"));
        let mut text = fs::read_to_string(&dest).unwrap_or_else(|_| {
            format!("# The texts of the pages {}, keyed by their English (the key is a hash of the value).\n# `azul-doc l10n sync-pages --site <folder>` writes this file from a built site. Change the English at its source and write the file again.\n\n", file.trim_start_matches("pages-"))
        });
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let mut added = 0usize;
        for (key, source) in entries {
            if super::catalog::find_entry(&text, key).is_none() {
                text.push_str(&format!("{key} = {source}\n"));
                added += 1;
            }
        }
        fs::write(&dest, text).with_context(|| dest.display().to_string())?;
        written_total += added;
        println!("l10n sync-pages: {file}: {added} text(s) written");
    }
    if prune {
        let mut removed = 0usize;
        for entry in fs::read_dir(&en_dir)?.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.starts_with("pages-") && name.ends_with(".ftl")) {
                continue;
            }
            let text = fs::read_to_string(entry.path())?;
            let mut kept = String::new();
            for line in text.split_inclusive('\n') {
                let key = line.split_once(" = ").map(|(k, _)| k).filter(|k| k.starts_with("t-"));
                match key {
                    Some(k) if !used.contains(k) && !learned.contains_key(k) => removed += 1,
                    _ => kept.push_str(line),
                }
            }
            fs::write(entry.path(), kept)?;
        }
        println!("l10n sync-pages: {removed} text(s) of no page removed");
    }
    println!("l10n sync-pages: {written_total} text(s) written, {} page(s) read", pages.len());
    for line in refused.iter().take(40) {
        println!("l10n sync-pages: cannot be a key: {line}");
    }
    if refused.len() > 40 {
        println!("l10n sync-pages: and {} more", refused.len() - 40);
    }
    Ok(())
}

/// The keys of the form `t-...` that a keyed page uses (in tokens).
fn used_keys(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(OPEN) {
        let tail = &rest[i + OPEN.len_utf8()..];
        let end = tail.find(|c| c == super::resolve::SEP || c == super::resolve::CLOSE).unwrap_or(tail.len());
        out.push(tail[..end].to_string());
        rest = &tail[end..];
    }
    out
}
