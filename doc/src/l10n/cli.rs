//! `azul-doc l10n`: the checks and the reports of the words of the site.
//!
//! ```text
//! azul-doc l10n check                    every file of doc/l10n/ parses, the languages hold against English
//! azul-doc l10n report [--lang <code>]   what a language lacks, what it leaves as English, what is long
//! azul-doc l10n build --site <folder>    the dictionaries and i18n.js of the released languages
//! azul-doc l10n sync-mirrors             writes doc/l10n/en/nav.ftl from the site map (the English stays in the map)
//! ```

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::Context;

use super::{
    catalog::Catalog,
    json,
    langs::{self, Languages},
    report,
};

const USAGE: &str = "usage: azul-doc l10n check | report [--lang <code>] | build --site <folder> | sync-mirrors";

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

/// `l10n check`.
fn check(project_root: &Path) -> anyhow::Result<()> {
    let (languages, english, others) = load(project_root)?;
    let mut errors: Vec<String> = english.problems.clone();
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
            errors.extend(parity.missing.iter().map(|k| format!("{}/{k}: missing in a released language", other.lang)));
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
    for other in &others {
        if only.is_some_and(|code| code != other.lang) {
            continue;
        }
        let Some(language) = languages.get(&other.lang) else { continue };
        let parity = report::compare(&english, other, &BTreeSet::new());
        println!("== {} ({}): {} of {} key(s)", other.lang, language.status, other.messages.len(), english.messages.len());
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

/// `l10n sync-mirrors`: the names of the navigation, from the site map and the list of the apps.
fn sync_mirrors(project_root: &Path) -> anyhow::Result<()> {
    let doc_dir = project_root.join("doc");
    // the data files are looked up from `doc/`, see live_templates
    std::env::set_current_dir(&doc_dir)?;
    crate::live_templates::enable();
    let english = Catalog::load_dir("en", &doc_dir.join("l10n").join("en")).context("doc/l10n/en")?;
    let map = crate::docgen::apps::site_map();
    let entries = crate::docgen::site_nav::mirror_entries(&map);
    let mut out = String::from(
        "# The names of the navigation. `azul-doc l10n sync-mirrors` writes this file from doc/site_map.toml and the list of the\n\
         # apps. The English is not edited here: change the site map and write the file again.\n\n",
    );
    for (key, text) in &entries {
        out.push_str(&format!("{key} = {}\n", ftl_value(text, &english.terms)));
    }
    let dest = doc_dir.join("l10n").join("en").join("nav.ftl");
    let before = fs::read_to_string(&dest).unwrap_or_default();
    if before == out {
        println!("l10n sync-mirrors: {} name(s), nav.ftl is as it was", entries.len());
    } else {
        fs::write(&dest, out)?;
        println!("l10n sync-mirrors: {} name(s) written to {}", entries.len(), dest.display());
    }
    Ok(())
}

/// `azul-doc l10n ...`.
pub fn run(args: &[&str], project_root: &Path) -> anyhow::Result<()> {
    match args {
        ["check"] => check(project_root),
        ["report"] => report_cmd(project_root, None),
        ["report", "--lang", code] => report_cmd(project_root, Some(*code)),
        ["build", "--site", folder] => build(project_root, Path::new(folder)),
        ["sync-mirrors"] => sync_mirrors(project_root),
        _ => anyhow::bail!("{USAGE}"),
    }
}
