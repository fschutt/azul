//! The pass over a finished site: tokens out, markers in, the script into the pages that are offered, the dictionaries.
//!
//! `azul-doc deploy` runs it on the whole site (`full`), and `azul-doc marketing` on the root pages it wrote. The steps:
//!
//! 1. every page that holds a token is resolved ([`super::resolve::resolve_page`]), a page below `/<code>/` with the words of that
//!    released language, and any other page in English;
//! 2. every page that `doc/l10n/offered.toml` lists is held to its promise (no text that is not a key), checked against
//!    every released language (every key it uses is translated), and gets the script, the switcher and its areas;
//! 3. in a full run, a key that no page uses and no script asks for is an error;
//! 4. for the released languages the dictionaries and `i18n.js` are written into the site.
//!
//! Anything wrong is collected over the whole site and reported at the end, so one run says everything.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::Context;

use super::{
    autokey,
    catalog::{is_generated_area, Catalog},
    json,
    langs::{self, Language, Languages},
    report,
    resolve::{resolve_page, Use, OPEN},
    tree,
};

/// The most a page that is offered may download for its dictionaries, gzip, in one language. The dictionaries are files of their
/// own (`/i18n/<code>/<area>.json`): the page of a reader of English does not fetch them.
pub static DICTIONARY_BUDGET_GZ: usize = 16 * 1024;

/// What a run did, as lines for the log.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    pub lines: Vec<String>,
}

/// The names of the terms as words: the words no text needs a key for.
pub fn brand_words(catalog: &Catalog) -> BTreeSet<String> {
    catalog
        .terms
        .values()
        .flat_map(|v| v.split(|c: char| !c.is_alphanumeric()).map(str::to_string).collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .collect()
}

/// The area of a key of a page: the file of English it is defined in.
fn area_of(key: &str, english: &Catalog) -> Option<String> {
    english.message(key).map(|m| m.area.clone())
}

/// What the pass reads besides the site.
pub struct Inputs {
    pub english: Catalog,
    pub languages: Languages,
    /// The addresses of the pages that are offered.
    pub offered: BTreeSet<String>,
    /// The text of `i18n.js`.
    pub script: String,
}

impl Inputs {
    /// The files of the build: the compiled-in ones, or those of the checkout in a run that reads the checkout.
    ///
    /// # Errors
    ///
    /// A file of `doc/l10n/` that is not valid.
    pub fn embedded() -> anyhow::Result<Inputs> {
        Ok(Inputs {
            english: Catalog::english(),
            languages: Languages::parse(&langs::languages_text())
                .map_err(|p| anyhow::anyhow!("languages.toml:\n  {}", p.join("\n  ")))?,
            offered: langs::parse_offered(&langs::offered_text())
                .map_err(|p| anyhow::anyhow!("offered.toml:\n  {}", p.join("\n  ")))?,
            script: crate::live_templates::template!("i18n.js").into_owned(),
        })
    }
}

/// Runs the pass on `site` with the files of the build. `project_root` holds `doc/l10n/`. `full` is a run over the
/// whole site.
///
/// # Errors
///
/// Every problem, one per line, or a file that cannot be read or written.
pub fn run(site: &Path, project_root: &Path, full: bool) -> anyhow::Result<Summary> {
    let inputs = Inputs::embedded()?;
    run_with(site, &project_root.join("doc").join("l10n"), full, &inputs)
}

/// [`run`] with the inputs given. `l10n_dir` holds the folders of the languages.
///
/// # Errors
///
/// As [`run`].
pub fn run_with(site: &Path, l10n_dir: &Path, full: bool, inputs: &Inputs) -> anyhow::Result<Summary> {
    let english = &inputs.english;
    let languages = &inputs.languages;
    let offered = &inputs.offered;
    let mut problems: Vec<String> = english.problems.clone();
    problems.extend(report::brand_literals(english));
    let english_language = languages
        .get("en")
        .cloned()
        .context("languages.toml has no `en`")?;
    let released: Vec<&Language> = languages.released();

    let mut catalogs: BTreeMap<String, Catalog> = BTreeMap::new();
    for language in languages.translated() {
        let dir = l10n_dir.join(&language.code);
        if dir.is_dir() {
            let catalog = Catalog::load_dir(&language.code, &dir).with_context(|| format!("reading {}", dir.display()))?;
            if language.status == "released" {
                problems.extend(catalog.problems.clone());
                problems.extend(report::brand_literals(&catalog));
                problems.extend(report::plural_problems(&catalog, language));
            }
            catalogs.insert(language.code.clone(), catalog);
        } else if language.status == "released" {
            problems.push(format!("{} is released and has no folder doc/l10n/{}/", language.code, language.code));
        }
    }

    // a page below `/de/` is a document in German: its menu and its footer are in German too
    let localized: BTreeMap<String, Catalog> = released
        .iter()
        .filter_map(|language| Some((language.code.clone(), english.in_language_of(catalogs.get(&language.code)?))))
        .collect();

    let brands = brand_words(english);
    let hidden = crate::docgen::apps::hidden_paths();
    let mut keyed_texts = 0usize;
    let mut learned_total: BTreeSet<String> = BTreeSet::new();
    let mut used_keys: BTreeSet<String> = BTreeSet::new();
    let mut offered_seen: BTreeSet<String> = BTreeSet::new();
    let mut offered_areas: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut pages_total = 0usize;
    let mut prepared_pages = 0usize;
    let mut prepared_missing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut with_tokens = 0usize;
    let mut unmarked_total = 0usize;
    // the texts without a key on the pages that are only prepared: they stay English
    let mut without_key: BTreeSet<String> = BTreeSet::new();
    let mut missing_mirrors = 0usize;
    let mut drifted: BTreeSet<String> = BTreeSet::new();
    // The pages that have keys and are not offered yet: how many texts of each are no key, to see which page is next.
    let mut near: Vec<(usize, String, Vec<String>)> = Vec::new();

    for page in crate::docgen::site_pictures::html_pages(site) {
        pages_total += 1;
        let Ok(text) = fs::read_to_string(&page) else { continue };
        let rel = page
            .strip_prefix(site)
            .unwrap_or(&page)
            .to_string_lossy()
            .replace('\\', "/");
        let address = tree::page_address(&rel);
        // an address below a listed one is offered when it is a page (it has a footer) and no page outside the offer
        let is_offered = !released.is_empty()
            && !super::pages::exempt(&address, &hidden)
            && (offered.contains(&address) || (langs::is_offered(offered, &address) && text.contains("<footer")));
        let has_keys = text.contains(OPEN) || text.contains("data-i18n-dc=");
        if !has_keys && !is_offered {
            continue;
        }
        let mut html = text.clone();
        if is_offered {
            html = super::docs::mark_islands(&address, &html);
        }
        // a page the offer lists itself is translated in every released language; a page that only a prefix covers is
        // prepared: its texts are keys, and a text without a key, or a key a language lacks, shows its English
        let strict = offered.contains(&address);
        let mut page_use = Use::default();
        if has_keys {
            let words = address.trim_start_matches('/').split('/').next().and_then(|code| localized.get(code)).unwrap_or(english);
            let resolved = resolve_page(&html, words);
            for problem in &resolved.problems {
                problems.push(format!("{rel}: {problem}"));
            }
            html = resolved.html;
            page_use = resolved.used;
            with_tokens += 1;
            if !is_offered {
                let left = tree::unmarked(&html, &brands);
                // the log of a build is public: the legal pages hold the imprint, so their texts are counted and not shown
                let shown = if address.contains("/legal/") { 0 } else { 16 };
                near.push((left.len(), rel.clone(), left.into_iter().take(shown).collect()));
            }
        }
        // the texts that no generator keyed get the key of their English (autokey.rs)
        if is_offered {
            let keyed = autokey::key_page(&html, english, &brands);
            if strict {
                learned_total.extend(keyed.learned.keys().cloned());
            }
            if keyed.html != html {
                let again = resolve_page(&keyed.html, english);
                for problem in &again.problems {
                    problems.push(format!("{rel}: {problem}"));
                }
                keyed_texts += again.used.keys.len();
                page_use.keys.extend(again.used.keys);
                page_use.mirrors.extend(again.used.mirrors);
                html = again.html;
            }
        }
        // a mirrored key is a key of the catalog whose English is kept in another file
        let mut page_keys: BTreeSet<String> = page_use.keys.clone();
        for (key, english_text) in &page_use.mirrors {
            if let Some(message) = english.message(key) {
                if super::message::plain_text(&message.parts) != *english_text {
                    drifted.insert(key.clone());
                }
                page_keys.insert(key.clone());
            } else if !is_offered {
                missing_mirrors += 1;
            } else {
                problems.push(format!(
                    "{rel}: the mirrored key {key} is not in doc/l10n/en/ (`azul-doc l10n sync-mirrors` writes nav.ftl): {english_text}"
                ));
            }
        }
        used_keys.extend(page_keys.iter().cloned());
        if is_offered {
            if !strict {
                prepared_pages += 1;
            }
            offered_seen.insert(address.clone());
            let left = tree::unmarked(&html, &brands);
            unmarked_total += left.len();
            if strict {
                for line in left.iter().take(12) {
                    problems.push(format!("{rel}: offered, and not a key: {line}"));
                }
                if left.len() > 12 {
                    problems.push(format!("{rel}: and {} more texts that are not keys", left.len() - 12));
                }
            } else {
                without_key.extend(left.iter().map(|line| format!("{address}: {line}")));
            }
            let mut areas: BTreeSet<String> = BTreeSet::new();
            if english.areas().contains("shell") {
                areas.insert("shell".to_string());
            }
            for key in &page_keys {
                if let Some(area) = area_of(key, english) {
                    areas.insert(area);
                }
            }
            for language in &released {
                let Some(catalog) = catalogs.get(&language.code) else { continue };
                let missing: Vec<&String> = page_keys.iter().filter(|k| !catalog.messages.contains_key(*k)).collect();
                if !missing.is_empty() && !strict {
                    // a page that is only prepared shows English where its language has no text yet
                    prepared_missing.entry(language.code.clone()).or_default().extend(missing.iter().map(|k| (*k).clone()));
                } else if !missing.is_empty() {
                    let shown: Vec<&str> = missing.iter().take(6).map(|k| k.as_str()).collect();
                    problems.push(format!(
                        "{rel}: offered in {}, and {} key(s) are not translated: {}",
                        language.code,
                        missing.len(),
                        shown.join(", ")
                    ));
                }
            }
            used_keys.insert("shell-language".to_string());
            let area_list: Vec<String> = areas.iter().cloned().collect();
            match tree::add_runtime(&html, &area_list, &released, &english_language) {
                Ok(with_runtime) => html = with_runtime,
                Err(why) => problems.push(format!("{rel}: {why}")),
            }
            offered_areas.insert(address, areas);
        }
        if html != text {
            fs::write(&page, &html).with_context(|| format!("writing {}", page.display()))?;
        }
    }

    if full {
        // A key in a file that is no page (a script, a JSON, a text) is never resolved: it would be shown as a key.
        for entry in walkdir::WalkDir::new(site).into_iter().filter_map(Result::ok) {
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if entry.file_type().is_file() && matches!(ext, "js" | "json" | "xml" | "txt" | "md" | "svg" | "css") {
                if let Ok(text) = fs::read_to_string(path) {
                    if text.contains(OPEN) {
                        let rel = path.strip_prefix(site).unwrap_or(path).display();
                        problems.push(format!("{rel}: holds a key, and no pass resolves a file that is no page"));
                    }
                }
            }
        }
        for entry in offered {
            let address = entry.strip_prefix(langs::PREPARED).unwrap_or(entry);
            if !released.is_empty() && !entry.ends_with(langs::BELOW) && !offered_seen.contains(address) {
                problems.push(format!("offered.toml lists {address}, and the site has no such page"));
            }
        }
        for (key, message) in &english.messages {
            if is_generated_area(&message.area) {
                continue;
            }
            if !used_keys.contains(key) && !languages.js_keys.contains(key) {
                problems.push(format!("{key}: defined in doc/l10n/en/ and used by no page (a key of a script goes in js_keys of languages.toml)"));
            }
        }
    }

    let mut lines = Vec::new();
    lines.push(format!(
        "l10n: {pages_total} page(s), {with_tokens} with keys, {} key(s) used, {} offered",
        used_keys.len(),
        offered_seen.len()
    ));
    if prepared_pages > 0 {
        let lacks: Vec<String> = prepared_missing.iter().map(|(code, keys)| format!("{code} lacks {} key(s)", keys.len())).collect();
        lines.push(format!(
            "l10n: {prepared_pages} page(s) are prepared (every text is a key), the rest shows English{}",
            if lacks.is_empty() { String::new() } else { format!(": {}", lacks.join(", ")) }
        ));
    }
    if !without_key.is_empty() {
        let shown: Vec<&str> = without_key.iter().take(8).map(String::as_str).collect();
        lines.push(format!(
            "l10n: {} text(s) of prepared pages have no key and stay English (azul-doc l10n sync-pages --site <folder>): {}",
            without_key.len(),
            shown.join(" | ")
        ));
    }
    near.sort();
    // the six pages that are nearest to being offered show their texts, the others a few
    for (at, (count, rel, first)) in near.iter().take(14).enumerate() {
        let shown: Vec<&str> = first.iter().take(if at < 6 { 16 } else { 3 }).map(String::as_str).collect();
        lines.push(format!("l10n: not offered, {rel}: {count} text(s) that are no key{}", if shown.is_empty() { String::new() } else { format!(": {}", shown.join(" | ")) }));
    }
    if !drifted.is_empty() {
        let shown: Vec<&str> = drifted.iter().take(5).map(String::as_str).collect();
        lines.push(format!(
            "l10n: {} name(s) differ from doc/l10n/en/ (the English of the site map changed; the translations may need a look): {}",
            drifted.len(),
            shown.join(", ")
        ));
    }
    if missing_mirrors > 0 {
        lines.push(format!(
            "l10n: {missing_mirrors} name(s) of pages that are not offered have no line in doc/l10n/en/ (azul-doc l10n sync-mirrors)"
        ));
    }
    if !learned_total.is_empty() {
        problems.push(format!(
            "{} text(s) of offered pages have no key: `azul-doc l10n sync-pages --site <folder>` writes their English to doc/l10n/en/",
            learned_total.len()
        ));
    }
    if keyed_texts > 0 {
        lines.push(format!("l10n: {keyed_texts} key(s) of texts that no generator keyed, found by their English"));
    }
    if !released.is_empty() {
        let mut sizes: BTreeMap<(String, String), usize> = BTreeMap::new();
        for language in &released {
            let Some(catalog) = catalogs.get(&language.code) else { continue };
            for area in json::areas(catalog) {
                let text = json::dictionary(catalog, language, &area);
                let dest = site.join("i18n").join(&language.code);
                fs::create_dir_all(&dest)?;
                fs::write(dest.join(format!("{area}.json")), &text)?;
                sizes.insert((language.code.clone(), area), json::gzip_len(&text));
            }
        }
        for (address, areas) in &offered_areas {
            for language in &released {
                let total: usize = areas
                    .iter()
                    .map(|a| sizes.get(&(language.code.clone(), a.clone())).copied().unwrap_or(0))
                    .sum();
                if total > DICTIONARY_BUDGET_GZ {
                    problems.push(format!(
                        "{address}: the dictionaries of {} are {total} bytes gzip, the budget is {DICTIONARY_BUDGET_GZ}",
                        language.code
                    ));
                }
            }
        }
        fs::write(site.join("i18n.js"), &inputs.script)?;
        lines.push(format!(
            "l10n: {} language(s) released, {} dictionary file(s), {} text(s) of offered pages that are no key",
            released.len(),
            sizes.len(),
            unmarked_total
        ));
    }

    if !problems.is_empty() {
        let shown: Vec<String> = problems.iter().take(80).cloned().collect();
        anyhow::bail!(
            "l10n: {} problem(s):\n  {}{}",
            problems.len(),
            shown.join("\n  "),
            if problems.len() > 80 { "\n  ..." } else { "" }
        );
    }
    Ok(Summary { lines })
}

#[cfg(test)]
#[path = "pass_test.rs"]
mod pass_test;
