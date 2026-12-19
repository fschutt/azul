// Tests of docs_pages.rs. This file is the body of the module `docs_pages_test`.

use super::*;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn map() -> SiteMap {
    crate::docgen::apps::site_map()
}

#[test]
fn a_slug_is_lower_case_letters_digits_and_dashes() {
    for good in ["install", "connect-your-domain", "a1"] {
        assert!(is_slug(good), "{good}");
    }
    for bad in ["", "Install", "a b", "-a", "a-", "a_b", "a/b", "a.b"] {
        assert!(!is_slug(bad), "{bad}");
    }
}

#[test]
fn every_family_names_a_product_and_a_page_of_the_site_map_and_has_pages() {
    let map = map();
    let pages = read(&root()).expect("the sub-pages are readable");
    for family in FAMILIES {
        let product = map.product(family.product).unwrap_or_else(|| panic!("{}: no product", family.folder));
        assert!(product.pages().any(|p| p.id == family.page_id), "{}: no page {}", family.folder, family.page_id);
        let base = base_of(family, &map).unwrap();
        assert!(!base.starts_with('/') && !base.ends_with('/') && !base.is_empty(), "{base}");
        assert!(pages.iter().any(|p| p.folder == family.folder), "{} has no sub-page", family.folder);
    }
}

#[test]
fn every_sub_page_is_a_docs_page_and_is_written_under_its_entry_page() {
    let map = map();
    let written = pages(&root(), &map).unwrap_or_else(|e| panic!("{e}"));
    let read = read(&root()).unwrap();
    assert_eq!(written.len(), read.len());
    assert!(written.len() >= 40, "{} sub-pages", written.len());
    for (path, html) in &written {
        assert!(html.contains("<nav class=\"pd-toc\""), "{path}: no list of contents");
        assert!(!html.contains("<!-- insert:"), "{path}: an insert is left");
        assert!(!html.contains("<table"), "{path}: a table");
    }
    for want in ["ci/docs/install", "storage/docs/try-locally", "sdk/docs/quick-start", "pages/proxy/docs/connect-your-domain", "apps/workspace/docs/connect-your-domain", "docs/browsers", "de/docs/browsers"] {
        assert!(written.iter().any(|(path, _)| path == want), "{want} is not written");
    }
    let german = &written.iter().find(|(path, _)| path == "de/docs/browsers").unwrap().1;
    assert!(german.contains("<html lang=\"de\""), "the translation says its language");
}

/// The targets of the Markdown links of a text that are site paths: `](/ci/docs/install)` gives `/ci/docs/install`.
fn site_links(markdown: &str) -> Vec<String> {
    markdown
        .split("](/")
        .skip(1)
        .filter_map(|rest| rest.split(')').next())
        .map(|target| format!("/{}", target.split('#').next().unwrap_or("").trim_end_matches('/')))
        .collect()
}

#[test]
fn a_link_to_a_sub_page_names_a_sub_page_that_exists() {
    let map = map();
    let root = root();
    let all = read(&root).unwrap();
    let mut addresses = Vec::new();
    let mut bases = Vec::new();
    for family in FAMILIES {
        let base = base_of(family, &map).unwrap();
        for page in all.iter().filter(|p| p.folder == family.folder && p.lang.is_none()) {
            addresses.push(format!("/{base}/{}", page.slug));
        }
        bases.push(format!("/{base}/"));
    }
    let entry_pages = [
        "doc/ci_docs/docs.md",
        "doc/pages_docs/docs.md",
        "doc/storage_pages/storage_docs.md",
        "doc/sync_sdk/docs.md",
    ];
    let mut texts: Vec<(String, String)> = all.iter().map(|p| (format!("{}/{}", p.folder, p.slug), p.markdown.clone())).collect();
    for file in entry_pages {
        texts.push((file.to_string(), std::fs::read_to_string(root.join(file)).unwrap()));
    }
    let mut dead = Vec::new();
    for (name, text) in &texts {
        for link in site_links(text) {
            let below = bases.iter().any(|base| link.starts_with(base.as_str()) && link.len() > base.len());
            if below && !addresses.contains(&link) {
                dead.push(format!("{name}: {link}"));
            }
        }
    }
    assert!(dead.is_empty(), "{} link(s) to a sub-page that is not there:\n{}", dead.len(), dead.join("\n"));
    // every sub-page of a product is linked by its entry page
    for (file, folder) in entry_pages.iter().zip(["ci", "pages", "storage", "sdk"]) {
        let entry = &texts.iter().find(|(name, _)| name == file).unwrap().1;
        let family = FAMILIES.iter().find(|f| f.folder == folder).unwrap();
        let base = base_of(family, &map).unwrap();
        for page in all.iter().filter(|p| p.folder == folder && p.lang.is_none()) {
            assert!(site_links(entry).contains(&format!("/{base}/{}", page.slug)), "{file} does not link {}", page.slug);
        }
    }
}
