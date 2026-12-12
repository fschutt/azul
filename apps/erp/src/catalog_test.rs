//! The catalog: what the 30 view files make of the sidebar. Plain data, no window.

use std::collections::BTreeSet;

use super::Catalog;
use crate::{
    l10n::{view_label_key, DE, EN},
    views::{ViewFile, ViewKind},
};

/// The numbers the design's section 4.3 asks for, and what the script made of them. The old files
/// had 93 top-level views; 3 of them are the same view twice (dropped), AzERP's own asset file adds
/// 6, so the output has 96, of which 83 are pages and 13 are not (each with its reason in
/// `menu.json`).
const GROUPS: usize = 16;
const PAGES: usize = 83;
const EXCLUDED: usize = 13;
const DROPPED: usize = 3;
const VIEW_FILES: usize = 30;
const VIEWS: usize = 233;

fn loaded() -> (Catalog, ViewFile) {
    Catalog::load(azul_erp_core::data_ui::files()).expect("the packed view files read")
}

/// A top-level view: one of the kinds a page can show, with a path (a path with a record parameter
/// counts: such a view is no page, and `menu.json` says why).
fn top_level(view: &crate::views::View) -> bool {
    let kind_ok = matches!(
        view.kind,
        ViewKind::Table
            | ViewKind::Report
            | ViewKind::Dashboard
            | ViewKind::Kanban
            | ViewKind::Calendar
            | ViewKind::Inbox
            | ViewKind::Custom
            | ViewKind::Wizard
            | ViewKind::SearchResults
    );
    kind_ok && !view.path.all().is_empty()
}

#[test]
fn the_packed_files_are_the_30_view_files_and_the_two_index_files() {
    let files = azul_erp_core::data_ui::files();
    let views = files.iter().filter(|(name, _)| name.starts_with("ui/ui.")).count();
    assert_eq!(views, VIEW_FILES);
    assert!(files.iter().any(|(name, _)| *name == "ui/menu.json"));
    assert!(files.iter().any(|(name, _)| *name == "ui/api_index.json"));
    assert_eq!(files.len(), VIEW_FILES + 2);
}

#[test]
fn the_sidebar_has_16_groups_and_83_pages_and_the_views_are_233() {
    let (catalog, views) = loaded();
    assert_eq!(catalog.groups.len(), GROUPS);
    assert_eq!(catalog.pages.len(), PAGES);
    assert_eq!(views.views.len(), VIEWS);
    assert_eq!(catalog.excluded.len(), EXCLUDED);
    assert_eq!(catalog.dropped.len(), DROPPED);
}

#[test]
fn every_top_level_view_is_a_page_or_is_excluded_with_its_reason() {
    let (catalog, views) = loaded();
    let top: BTreeSet<&str> = views.views.values().filter(|v| top_level(v)).map(|v| v.id.as_str()).collect();
    let pages: BTreeSet<&str> = catalog.pages.iter().filter_map(|p| p.view.as_deref()).collect();
    let excluded: BTreeSet<&str> = catalog.excluded.keys().map(String::as_str).collect();
    assert_eq!(top.len(), PAGES + EXCLUDED, "the arithmetic: pages + excluded = top-level views");
    assert!(pages.is_disjoint(&excluded), "a view is a page or excluded, not both");
    let union: BTreeSet<&str> = pages.union(&excluded).copied().collect();
    let lost: Vec<&&str> = top.difference(&union).collect();
    let stray: Vec<&&str> = union.difference(&top).collect();
    assert!(lost.is_empty(), "top-level views that are neither a page nor excluded: {lost:?}");
    assert!(stray.is_empty(), "pages or exclusions that are no top-level view: {stray:?}");
    for (view, reason) in &catalog.excluded {
        assert!(reason.len() > 10, "{view} is excluded without a reason");
    }
}

#[test]
fn view_ids_and_page_paths_are_unique_and_every_page_shows_its_view() {
    let (catalog, views) = loaded();
    let paths: BTreeSet<&str> = catalog.pages.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths.len(), catalog.pages.len(), "two pages with one path");
    let keys: BTreeSet<&str> = catalog.pages.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys.len(), catalog.pages.len(), "two pages with one label key");
    for page in &catalog.pages {
        let id = page.view.as_deref().expect("a page names its view");
        let view = views.view(id).unwrap_or_else(|| panic!("{} names the view {id}, which does not exist", page.key));
        let routed = views.route(&page.path).unwrap_or_else(|| panic!("{} shows no view", page.path));
        assert_eq!(routed.view.id, view.id, "{} shows another view than its page says", page.path);
    }
}

#[test]
fn every_group_and_page_has_its_words_in_english_and_german() {
    let (catalog, _views) = loaded();
    for group in &catalog.groups {
        let key = format!("azerp-group-{}", group.id);
        for (tag, source) in [("en", EN), ("de", DE)] {
            assert!(source.contains(&format!("\n{key} = ")), "{tag} lacks {key}");
        }
        assert!(!group.icon.is_empty(), "{} has no icon", group.id);
    }
    for page in &catalog.pages {
        let key = view_label_key(&page.key);
        for (tag, source) in [("en", EN), ("de", DE)] {
            assert!(source.contains(&format!("\n{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn every_page_of_a_table_view_reads_an_endpoint_the_index_knows() {
    let (catalog, views) = loaded();
    for page in &catalog.pages {
        let view = views.view(page.view.as_deref().unwrap_or_default()).expect("the page's view");
        // the asset pages list the files of the register, not the database
        if view.kind != ViewKind::Table || view.kind_of_records().is_some() {
            continue;
        }
        let (method, path) = view.api_path().unwrap_or_else(|| panic!("{} reads no endpoint", view.id));
        let endpoint = catalog
            .endpoint(method, path)
            .unwrap_or_else(|| panic!("{} reads {method} {path}, which the index does not have", view.id));
        // an endpoint the old API JSON gives no required permission (the discount rules) is open to
        // every signed-in user: the index says so with an empty list
        assert!(endpoint.table.is_some() || endpoint.query.is_some(), "{} has nothing that reads it", view.id);
    }
}

#[test]
fn the_catalog_holds_every_permission_key_of_the_index() {
    let (catalog, _views) = loaded();
    let all = catalog.all_permissions();
    assert!(all.len() > 200, "{} keys", all.len());
    assert!(all.contains("assets:asset:read"));
    assert!(all.contains("accounting:journal:post"));
    // no junk key from a string taken for a list
    assert!(all.iter().all(|k| k.contains(':')), "a key without a colon");
}

#[test]
fn an_administrator_sees_every_page_and_a_role_with_nothing_sees_the_pages_of_no_permission() {
    let (catalog, views) = loaded();
    let admin = catalog.all_permissions();
    let seen = catalog.visible_groups(&views, &admin);
    let pages: usize = seen.iter().map(|(_, pages)| pages.len()).sum();
    assert_eq!(pages, PAGES);
    assert_eq!(seen.len(), GROUPS);
    let nothing = BTreeSet::new();
    let seen = catalog.visible_groups(&views, &nothing);
    let shown: usize = seen.iter().map(|(_, pages)| pages.len()).sum();
    assert!(shown < PAGES, "a role with no permission sees {shown} pages");
    // a group with no visible page is not listed
    assert!(seen.iter().all(|(_, pages)| !pages.is_empty()));
}

#[test]
fn the_page_of_a_path_is_its_view_then_the_path_above_it_then_the_home_of_its_file() {
    let (catalog, views) = loaded();
    let register = catalog.page_of(&views, "/accounting/assets").expect("the register is a page");
    let page = &catalog.pages[register];
    assert_eq!(page.path, "/accounting/assets");
    // a new asset is under the register
    assert_eq!(catalog.page_of(&views, "/accounting/assets/new"), Some(register));
    // the CSV import and the depreciation run belong to the asset group
    let import = catalog.page_of(&views, crate::app::IMPORT).expect("the import belongs somewhere");
    assert_eq!(catalog.pages[import].group, page.group);
    assert_eq!(catalog.page_of(&views, "/nowhere/at/all"), None);
}
