//! `azul-doc l10n`: the checks and the reports of the words of the site.
//!
//! ```text
//! azul-doc l10n check                    every file of doc/l10n/ parses, the languages hold against English
//! azul-doc l10n report [--lang <code>]   what a language lacks, what it leaves as English, what is long, what is stale
//! azul-doc l10n build --site <folder>    the dictionaries and i18n.js of the released languages
//! azul-doc l10n sync-mirrors             writes doc/l10n/en/nav.ftl from the site map (the English stays in the map)
//! azul-doc l10n sync-pages --site <folder> [--prune]   writes the English of the texts of a built site that have no key
//! azul-doc l10n audit --site <folder> [--group <name> [--texts]]   the words of the pages that no key covers, by group of pages
//! azul-doc l10n docs                     the long documents and how many have a translation
//! ```

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;

use super::{
    catalog::Catalog,
    json,
    langs::{self, Languages},
    report,
};

const USAGE: &str = "usage: azul-doc l10n check | report [--lang <code>] | build --site <folder> | sync-mirrors | sync-pages --site <folder> [--prune] | audit --site <folder> [--group <name> [--texts]] | docs";

/// The catalogs of the checkout: English and every language that has a folder, with the languages file.
fn load(project_root: &Path) -> anyhow::Result<(Languages, Catalog, Vec<Catalog>)> {
    let dir = project_root.join("doc").join("l10n");
    let languages = Languages::parse(&fs::read_to_string(dir.join("languages.toml")).context("languages.toml")?)
        .map_err(|p| anyhow::anyhow!("languages.toml:\n  {}", p.join("\n  ")))?;
    let english = Catalog::load_dir("en", &dir.join("en")).context("doc/l10n/en")?;
    let mut others = Vec::new();
    for language in languages.translated() {
        let folder = dir.join(&language.code);
        if folder.is_dir() {
            others.push(Catalog::load_dir(&language.code, &folder).with_context(|| folder.display().to_string())?);
        }
    }
    Ok((languages, english, others))
}

/// The keys whose English was reworded after a language was translated, by language (`doc/l10n/stale.toml`).
fn load_stale(project_root: &Path) -> anyhow::Result<BTreeMap<String, BTreeSet<String>>> {
    let path = project_root.join("doc").join("l10n").join("stale.toml");
    match fs::read_to_string(&path) {
        Ok(text) => langs::parse_stale(&text).map_err(|p| anyhow::anyhow!("stale.toml:\n  {}", p.join("\n  "))),
        Err(_) => Ok(BTreeMap::new()),
    }
}

/// `l10n check`.
fn check(project_root: &Path) -> anyhow::Result<()> {
    let (languages, english, others) = load(project_root)?;
    let mut errors: Vec<String> = english.problems.clone();
    let stale = load_stale(project_root)?;
    for (code, keys) in &stale {
        for key in keys {
            if english.message(key).is_none() {
                errors.push(format!("stale.toml: `{key}` ({code}) is no key of English"));
            }
        }
    }
    errors.extend(report::brand_literals(&english));
    if let Some(en) = languages.get("en") {
        errors.extend(report::plural_problems(&english, en));
    }
    println!("en: {} key(s) in {} area(s)", english.messages.len(), english.areas().len());
    for other in &others {
        let Some(language) = languages.get(&other.lang) else { continue };
        errors.extend(other.problems.clone());
        errors.extend(report::brand_literals(other));
        errors.extend(report::plural_problems(other, language));
        let parity = report::compare(&english, other, &BTreeSet::new());
        println!(
            "{}: {} key(s), {} missing, {} extra, {} error(s), {} warning(s) [{}]",
            other.lang,
            other.messages.len(),
            parity.missing.len(),
            parity.extra.len(),
            parity.errors.len(),
            parity.warnings.len(),
            language.status
        );
        errors.extend(parity.errors);
        if language.status == "released" {
            // a language that ships is complete and up to date: every key is there, none is the translation of old English
            // the texts of the prepared pages (areas `pages-*`) may lack: the page shows English there, and the count is told
            let (prepared, missing): (Vec<&String>, Vec<&String>) =
                parity.missing.iter().partition(|k| report::is_prepared_key(&english, k));
            errors.extend(missing.iter().map(|k| format!("{}/{k}: missing in a released language", other.lang)));
            if !prepared.is_empty() {
                println!(
                    "{}: {} key(s) of the prepared pages have no text yet, those pages show English there",
                    other.lang,
                    prepared.len()
                );
            }
            let held = report::stale_keys(stale.get(&other.lang), other);
            errors.extend(held.iter().map(|k| format!("{}/{k}: stale in a released language (reworded English)", other.lang)));
        }
    }
    if errors.is_empty() {
        println!("l10n check: ok");
        Ok(())
    } else {
        anyhow::bail!("l10n check: {} problem(s):\n  {}", errors.len(), errors.join("\n  "))
    }
}

/// `l10n report`.
fn report_cmd(project_root: &Path, only: Option<&str>) -> anyhow::Result<()> {
    let (languages, english, others) = load(project_root)?;
    let stale = load_stale(project_root)?;
    for other in &others {
        if only.is_some_and(|code| code != other.lang) {
            continue;
        }
        let Some(language) = languages.get(&other.lang) else { continue };
        let parity = report::compare(&english, other, &BTreeSet::new());
        println!("== {} ({}): {} of {} key(s)", other.lang, language.status, other.messages.len(), english.messages.len());
        // a draft language holds the translation of the English of its day: a reworded key is stale in it
        let held = report::stale_keys(stale.get(&other.lang), other);
        for key in &held {
            println!("  stale: {key}");
        }
        println!("  summary: {} missing, {} stale, {} extra", parity.missing.len(), held.len(), parity.extra.len());
        for key in &parity.missing {
            println!("  missing: {key}");
        }
        for key in &parity.extra {
            println!("  extra: {key}");
        }
        for key in &parity.identical {
            println!("  as English: {key}");
        }
        for line in &parity.warnings {
            println!("  long: {line}");
        }
        for line in &parity.errors {
            println!("  ERROR: {line}");
        }
        for area in json::areas(other) {
            let text = json::dictionary(other, language, &area);
            println!("  area {area}: {} bytes, {} gzip", text.len(), json::gzip_len(&text));
        }
    }
    Ok(())
}

/// `l10n build`.
fn build(project_root: &Path, site: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(site.is_dir(), "{}: the folder of the built site is missing", site.display());
    let (languages, _english, others) = load(project_root)?;
    let mut count = 0;
    for other in &others {
        let Some(language) = languages.get(&other.lang) else { continue };
        if language.status != "released" {
            continue;
        }
        let dest = site.join("i18n").join(&language.code);
        fs::create_dir_all(&dest)?;
        for area in json::areas(other) {
            fs::write(dest.join(format!("{area}.json")), json::dictionary(other, language, &area))?;
            count += 1;
        }
    }
    if count > 0 {
        fs::write(site.join("i18n.js"), fs::read_to_string(project_root.join("doc/templates/i18n.js"))?)?;
    }
    println!("l10n build: {count} dictionary file(s) in {}", site.display());
    Ok(())
}

/// A name as the value of a line of a file: a name that is a term is written as the term, a brace as a literal.
fn ftl_value(text: &str, terms: &BTreeMap<String, String>) -> String {
    let mut out = text.replace('{', "{ \"{\" }").replace('}', "{ \"}\" }");
    // a `<` that looks like the start of a tag is a literal, or the file would be refused
    let chars: Vec<char> = out.chars().collect();
    let mut escaped = String::with_capacity(out.len());
    for (i, c) in chars.iter().enumerate() {
        if *c == '<' && chars.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == '/') {
            escaped.push_str("{ \"<\" }");
        } else {
            escaped.push(*c);
        }
    }
    out = escaped;
    for (id, name) in terms {
        let mut written = String::new();
        let mut rest = out.as_str();
        while let Some(i) = rest.find(name.as_str()) {
            let before = rest[..i].chars().next_back();
            let after = rest[i + name.len()..].chars().next();
            let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            written.push_str(&rest[..i]);
            if edge(before) && edge(after) {
                written.push_str(&format!("{{ -{id} }}"));
            } else {
                written.push_str(name);
            }
            rest = &rest[i + name.len()..];
        }
        written.push_str(rest);
        out = written;
    }
    if out.starts_with(['[', '*', '.']) {
        let first: String = out.chars().take(1).collect();
        out = format!("{{ \"{first}\" }}{}", &out[first.len()..]);
    }
    out
}

/// One entry of a file: `key = value`, a value of several lines as the first line after the `=` and the others indented.
fn ftl_entry(key: &str, text: &str, terms: &BTreeMap<String, String>) -> String {
    let lines: Vec<String> = text.split('\n').map(|line| ftl_value(line, terms)).collect();
    format!("{key} = {}\n", lines.join("\n    "))
}

/// A file of `doc/l10n/en/` whose English another file owns.
struct Mirror {
    /// The name of the file, without `.ftl`.
    area: String,
    /// How many names it has.
    names: usize,
    /// What it has to say.
    text: String,
}

impl Mirror {
    fn new(area: &str, why: &str, entries: &[(String, String)], terms: &BTreeMap<String, String>) -> Mirror {
        let mut text = format!("# {why}\n# `azul-doc l10n sync-mirrors` writes this file. The English is not edited here: change its source and write the file again.\n\n");
        let mut seen = BTreeSet::new();
        for (key, english) in entries {
            if seen.insert(key.as_str()) {
                text.push_str(&ftl_entry(key, english, terms));
            }
        }
        Mirror { area: area.to_string(), names: seen.len(), text }
    }

    /// Where the file is, below `doc/`.
    fn path(&self, doc_dir: &Path) -> PathBuf {
        doc_dir.join("l10n").join("en").join(format!("{}.ftl", self.area))
    }
}

/// The words that other files own, from those files: the names of the navigation (the site map and the list of the apps),
/// the words of the front page that come from the apps' copy in `api.json` and the scenes of the screenshots, and the pages
/// of the products.
fn mirrors(project_root: &Path) -> anyhow::Result<Vec<Mirror>> {
    let english = Catalog::load_dir("en", &project_root.join("doc").join("l10n").join("en")).context("doc/l10n/en")?;
    let terms = &english.terms;
    let map = crate::docgen::apps::site_map();
    let api = crate::load_api_json(&project_root.join("api.json"))?;
    let latest = api.get_latest_version_str().unwrap_or("0.0.0").to_string();
    let no_copy = indexmap::IndexMap::new();
    let copies = api.get_version(&latest).map(|v| &v.apps).unwrap_or(&no_copy);
    let entries = crate::docgen::app_copy::front_entries(&map, &|package: &str| copies.get(package));
    let suite_prefix = map.suite_app().map(|suite| format!("app-{}-", suite.slug));
    let (suite, cards): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|(key, _)| suite_prefix.as_ref().is_some_and(|prefix| key.starts_with(prefix.as_str())));
    let mut files = vec![
        Mirror::new(
            "nav",
            "The names of the navigation, from doc/site_map.toml and the list of the apps.",
            &crate::docgen::site_nav::mirror_entries(&map),
            terms,
        ),
        Mirror::new(
            "appcards",
            "The cards of the apps on the front page and the descriptions of their pictures, from the copy of the apps in api.json and scripts/site_screens.toml.",
            &cards,
            terms,
        ),
        Mirror::new(
            "app-workspace",
            "The section of the app of the suite on the front page, from the copy of the app in api.json.",
            &suite,
            terms,
        ),
        Mirror::new(
            "products",
            "The pages of the products, from doc/product_pages.toml, doc/page_headlines.toml and doc/page_cta.toml.",
            &crate::docgen::product_page::mirror_entries(),
            terms,
        ),
    ];
    for (slug, entries) in crate::docgen::app_copy::page_entries(&map, &|package: &str| copies.get(package)) {
        files.push(Mirror::new(
            &format!("{}{slug}", super::catalog::APP_PAGES),
            &format!("The sections of the page /apps/{slug}, from the copy of the app in api.json."),
            &entries,
            terms,
        ));
    }
    Ok(files)
}

/// `l10n sync-mirrors`: writes the files of [`mirrors`] and says which of them changed.
fn sync_mirrors(project_root: &Path) -> anyhow::Result<()> {
    let doc_dir = project_root.join("doc");
    // the data files are looked up from `doc/`, see live_templates
    std::env::set_current_dir(&doc_dir)?;
    crate::live_templates::enable();
    for mirror in mirrors(project_root)? {
        let (area, names, dest) = (&mirror.area, mirror.names, mirror.path(&doc_dir));
        if holds(&dest, &mirror.text)? {
            println!("l10n sync-mirrors: {area}: {names} name(s), as it was");
        } else {
            fs::write(&dest, &mirror.text)?;
            println!("l10n sync-mirrors: {area}: {names} name(s) written to {}", dest.display());
        }
    }
    Ok(())
}

/// Whether the file `path` has exactly this text. A file that is not there does not; one that cannot be read is an error, and nothing is
/// written over it.
fn holds(path: &Path, text: &str) -> anyhow::Result<bool> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes == text.as_bytes()),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(why) => Err(why).with_context(|| format!("{} cannot be read", path.display())),
    }
}

/// `l10n docs`: the long documents of the checkout and how many are translated, per language that is released or a draft.
fn docs_cmd(project_root: &Path) -> anyhow::Result<()> {
    let (languages, _, _) = load(project_root)?;
    let codes: Vec<String> = languages.translated().iter().map(|l| l.code.clone()).collect();
    for line in super::docs::report(project_root, &codes) {
        println!("l10n docs: {line}");
    }
    println!("l10n docs: a document with no translation is shown in English (doc/l10n/DOCS.md)");
    Ok(())
}

#[cfg(test)]
#[path = "cli_test.rs"]
mod cli_test;

/// The folder of a built site as the command line names it: a relative folder is relative to the folder the tool was started in
/// (`start`), because the tool enters `doc/` ahead of the command.
pub(crate) fn site_folder(start: Option<&Path>, folder: &str) -> PathBuf {
    match start {
        Some(start) => start.join(folder),
        None => PathBuf::from(folder),
    }
}

/// `azul-doc l10n ...`.
pub fn run(args: &[&str], project_root: &Path, start: Option<&Path>) -> anyhow::Result<()> {
    let site = |folder: &str| site_folder(start, folder);
    match args {
        ["check"] => check(project_root),
        ["report"] => report_cmd(project_root, None),
        ["report", "--lang", code] => report_cmd(project_root, Some(*code)),
        ["build", "--site", folder] => build(project_root, &site(folder)),
        ["sync-mirrors"] => sync_mirrors(project_root),
        ["sync-pages", "--site", folder] => super::pages::sync_pages(project_root, &site(folder), false),
        ["sync-pages", "--site", folder, "--prune"] => super::pages::sync_pages(project_root, &site(folder), true),
        ["audit", "--site", folder] => super::pages::audit(project_root, &site(folder), None, false),
        ["audit", "--site", folder, "--group", group] => super::pages::audit(project_root, &site(folder), Some(*group), false),
        ["audit", "--site", folder, "--group", group, "--texts"] => {
            super::pages::audit(project_root, &site(folder), Some(*group), true)
        }
        ["docs"] => docs_cmd(project_root),
        _ => anyhow::bail!("{USAGE}"),
    }
}
