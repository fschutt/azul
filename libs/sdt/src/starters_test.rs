use std::collections::{BTreeSet, HashSet};

use super::*;
use crate::{
    framework::ROWS,
    path::check_path,
    sitefile::{self, FILE},
    sitemeta::Kind,
};

/// A name with everything that a text file, a page or a settings file could trip over.
const NAME: &str = "Anna's Caf\u{e9} {1} & more";

fn english(group: Group) -> String {
    match group {
        Group::Websites => "Websites",
        Group::Documentation => "Documentation",
        Group::Blogs => "Blogs",
        Group::Servers => "Apps with server",
    }
    .to_string()
}

fn names(query: &str) -> Vec<&'static str> {
    search(query, &english).iter().map(|starter| starter.name).collect()
}

#[test]
fn every_framework_is_offered_or_has_its_reason() {
    for row in &ROWS {
        let offered = STARTERS.iter().filter(|starter| starter.with == MadeWith::Framework(row.framework)).count();
        let left = NOT_OFFERED.iter().filter(|(with, _)| *with == MadeWith::Framework(row.framework)).count();
        assert_eq!(offered + left, 1, "{} is offered {offered} times and left out {left} times", row.name);
    }
}

#[test]
fn every_template_is_offered_or_has_its_reason() {
    for template in templates::names() {
        let offered = STARTERS.iter().any(|starter| starter.id() == template || starter.template().is_some_and(|own| own.name == template));
        let left = NOT_OFFERED.iter().any(|(with, _)| with.id() == template);
        assert!(offered != left, "{template}: offered {offered}, left out {left}");
    }
}

#[test]
fn every_folder_of_files_has_its_row_and_every_row_has_files() {
    let folders: BTreeSet<&str> = FILES.iter().map(|(starter, _, _)| *starter).collect();
    let ids: BTreeSet<&str> = STARTERS.iter().map(Starter::id).collect();
    // Pages in HTML are finished as they lie: the files of their template are all there is.
    let bare: Vec<&str> = ids.difference(&folders).copied().collect();
    assert_eq!(bare, ["static"]);
    // Laravel is ready and not offered.
    let left: Vec<&str> = folders.difference(&ids).copied().collect();
    assert_eq!(left, ["laravel"]);
    assert!(left.iter().all(|id| NOT_OFFERED.iter().any(|(with, _)| with.id() == *id)));
    assert_eq!(ids.len(), STARTERS.len(), "an id stands there twice");
}

#[test]
fn the_list_is_shown_group_by_group() {
    let groups: Vec<Group> = STARTERS.iter().map(|starter| starter.group).collect();
    let mut sorted = groups.clone();
    sorted.sort();
    assert_eq!(groups, sorted);
    assert_eq!(groups.into_iter().collect::<HashSet<_>>().len(), Group::ALL.len());
}

#[test]
fn every_website_has_a_site_file_that_the_packager_reads() {
    for starter in &STARTERS {
        let files = starter.render(NAME, OWN_LANGUAGE);
        let (_, text) = files.iter().find(|(path, _)| path == FILE).unwrap_or_else(|| panic!("{} has no azproxy.json", starter.name));
        let meta = sitefile::parse(text, crate::pack::AZPROXY_VERSION).unwrap_or_else(|error| panic!("{}: {error}", starter.name)).meta;
        assert_eq!(meta.site.name, NAME, "{}", starter.name);
        assert_eq!(meta.site.hosts, [templates::host_of(NAME)], "{}", starter.name);
        assert_eq!(starter.group == Group::Servers, meta.site.kind == Kind::Wasix, "{}", starter.name);
        // The placeholder of the template of Angular: only the project knows the name of the app.
        assert!(!text.contains("APP/"), "{} does not say where its pages lie", starter.name);
    }
}

#[test]
fn every_file_has_a_plain_path_and_no_placeholder_is_left() {
    for starter in &STARTERS {
        let mut seen = HashSet::new();
        for (path, text) in starter.render(NAME, OWN_LANGUAGE) {
            assert!(seen.insert(path.to_lowercase()), "{} writes {path} twice", starter.name);
            check_path(&format!("/{path}"), 2048).unwrap_or_else(|error| panic!("{} {path}: {error}", starter.name));
            for placeholder in ["@NAME@", "@HOST@", "@DIR@", "@@"] {
                assert!(!text.contains(placeholder), "{} {path} keeps {placeholder}", starter.name);
            }
            assert!(text.ends_with('\n'), "{} {path} ends without a new line", starter.name);
        }
        assert_ne!(seen.contains("readme.md"), starter.is_finished(), "{} does not say how it is built", starter.name);
    }
}

/// A version that is named exactly, and a lock file from the public registry with a checksum for each package.
#[test]
fn a_starter_with_packages_names_their_versions_and_brings_its_lock_file() {
    let text = |id: &str, name: &str| FILES.iter().find(|(starter, path, _)| *starter == id && *path == name).map(|(_, _, text)| *text);
    for id in STARTERS.iter().map(Starter::id) {
        if let Some(package) = text(id, "package.json") {
            let lock = text(id, "package-lock.json").unwrap_or_else(|| panic!("{id} has no package-lock.json"));
            assert!(!package.contains(": \"^") && !package.contains(": \"~") && !package.contains("latest"), "{id} leaves a version open");
            let resolved = lock.matches("\"resolved\": ").count();
            assert_eq!(resolved, lock.matches("\"resolved\": \"https://registry.npmjs.org/").count(), "{id}");
            assert_eq!(resolved, lock.matches("\"integrity\": \"sha512-").count(), "{id}");
            assert!(resolved > 0, "{id}");
            // Nothing that a package brings runs at the installation.
            assert!(text(id, ".npmrc").is_some_and(|own| own.contains("ignore-scripts=true")), "{id}");
        }
        if let Some(list) = text(id, "requirements.txt") {
            let packages = list.lines().filter(|line| line.contains("==")).count();
            assert!(packages > 0 && list.matches("--hash=sha256:").count() >= packages, "{id}");
        }
        if text(id, "Gemfile").is_some() {
            assert!(text(id, "Gemfile.lock").is_some_and(|lock| lock.contains("\nCHECKSUMS\n")), "{id}");
        }
        if FILES.iter().any(|(starter, path, _)| *starter == id && path.ends_with(".csproj")) {
            assert!(text(id, "packages.lock.json").is_some_and(|lock| lock.contains("\"contentHash\"")), "{id}");
        }
        if let Some(composer) = text(id, "composer.json") {
            assert!(text(id, "composer.lock").is_some() && !composer.contains("\"^"), "{id}");
        }
    }
}

#[test]
fn what_measures_its_users_is_switched_off() {
    let config = |id: &str, name: &str| FILES.iter().find(|(starter, path, _)| *starter == id && *path == name).map(|(_, _, text)| *text).unwrap_or_default();
    assert!(config("next", "next.config.mjs").contains("NEXT_TELEMETRY_DISABLED"));
    assert!(config("astro", "astro.config.mjs").contains("ASTRO_TELEMETRY_DISABLED"));
    assert!(config("nuxt", "nuxt.config.ts").contains("telemetry: false"));
    assert!(config("angular", "angular.json").contains("\"analytics\": false"));
}

#[test]
fn a_search_finds_names_as_they_are_typed_and_the_groups() {
    assert_eq!(names("").len(), STARTERS.len());
    assert_eq!(names("next"), ["Next.js"]);
    assert_eq!(names("nextjs"), ["Next.js"]);
    assert_eq!(names("  Next.JS "), ["Next.js"]);
    assert_eq!(names("svelte"), ["SvelteKit"]);
    // the older name of React Router
    assert_eq!(names("remix"), ["React Router"]);
    assert_eq!(names("blog"), ["Hexo", "Hugo", "Jekyll", "Pelican", "Zola"]);
    assert_eq!(names("press"), ["VitePress", "WordPress"]);
    assert_eq!(names("cobol"), [""; 0]);
    assert_eq!(names("..."), names(""));
}

#[test]
fn a_wordpress_starts_in_the_language_of_the_app() {
    assert_eq!(wordpress_language("de"), "de_DE_formal");
    assert_eq!(wordpress_language("de-AT"), "de_DE_formal");
    assert_eq!(wordpress_language("en-GB"), OWN_LANGUAGE);
    let wordpress = STARTERS.iter().find(|starter| starter.with == MadeWith::WordPress).unwrap();
    let files = wordpress.render("Blog", "de_DE_formal");
    assert!(files.iter().any(|(path, text)| path == "setup.json" && text.contains("\"language\": \"de_DE_formal\"") && text.contains("\"title\": \"Blog\"")));
    assert_eq!(wordpress.parts("de_DE_formal").len(), 3);
    assert_eq!(wordpress.parts(OWN_LANGUAGE).len(), 2);
    assert!(STARTERS.iter().filter(|starter| starter.with != MadeWith::WordPress).all(|starter| starter.parts("de_DE_formal").is_empty()));
}
