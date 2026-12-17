use super::*;

/// A folder of documents: the English files and, where the test says so, translations.
fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in files {
        let path = dir.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn the_language_folder_or_the_code_before_the_extension_is_the_twin() {
    assert_eq!(twin_path(Path::new("doc/guide/en/dom/layout.md"), "de"), Path::new("doc/guide/de/dom/layout.md"));
    assert_eq!(twin_path(Path::new("doc/ci_docs/docs.md"), "de"), Path::new("doc/ci_docs/docs.de.md"));
    assert_eq!(twin_path(Path::new("doc/app_docs/drive/changelog.md"), "pt-BR"), Path::new("doc/app_docs/drive/changelog.pt-BR.md"));
    // a file that is called en is no language folder
    assert_eq!(twin_path(Path::new("doc/x/en"), "de"), Path::new("doc/x/en.de"));
    // a checkout in a folder that is called `en` is no language folder, and a document with a `doc` folder of its own is found
    assert_eq!(twin_path(Path::new("/home/en/azul/doc/guide/en/x.md"), "de"), Path::new("/home/en/azul/doc/guide/de/x.md"));
    assert_eq!(twin_path(Path::new("/home/en/azul/doc/ci_docs/docs.md"), "de"), Path::new("/home/en/azul/doc/ci_docs/docs.de.md"));
    assert_eq!(twin_path(Path::new("doc/guide/en/doc/x.md"), "de"), Path::new("doc/guide/de/doc/x.md"));
}

#[test]
fn a_translation_that_exists_is_read_and_says_its_language() {
    let dir = folder(&[("guide/en/a.md", "English"), ("guide/de/a.md", "Deutsch")]);
    let got = read(&dir.path().join("guide/en/a.md"), "de").unwrap();
    assert_eq!(got, Document { text: "Deutsch".to_string(), lang: "de".to_string() });
}

#[test]
fn a_missing_empty_or_unknown_translation_falls_back_to_english() {
    let dir = folder(&[("guide/en/a.md", "English"), ("guide/de/b.md", "  \n"), ("docs.md", "Docs")]);
    let english = |text: &str| Document { text: text.to_string(), lang: "en".to_string() };
    // no file for the language
    assert_eq!(read(&dir.path().join("guide/en/a.md"), "fr").unwrap(), english("English"));
    // a file with no text
    fs::write(dir.path().join("guide/en/b.md"), "English b").unwrap();
    assert_eq!(read(&dir.path().join("guide/en/b.md"), "de").unwrap(), english("English b"));
    // a document of another shape of path
    assert_eq!(read(&dir.path().join("docs.md"), "de").unwrap(), english("Docs"));
    // a code that is no code cannot reach another file
    assert_eq!(read(&dir.path().join("docs.md"), "../x").unwrap(), english("Docs"));
    assert_eq!(read(&dir.path().join("docs.md"), "en").unwrap(), english("Docs"));
    // the English file itself must exist
    assert!(read(&dir.path().join("none.md"), "de").is_err());
}

#[test]
fn the_report_counts_the_documents_and_their_translations() {
    let dir = folder(&[
        ("doc/guide/en/a.md", "A"),
        ("doc/guide/en/b.md", "B"),
        ("doc/guide/de/a.md", "A auf Deutsch"),
        ("doc/ci_docs/docs.md", "CI"),
        ("doc/ci_docs/docs.de.md", "CI auf Deutsch"),
    ]);
    let lines = report(dir.path(), &["de".to_string(), "fr".to_string()]);
    assert_eq!(lines, ["ci: 1 document(s), 1 in de, 0 in fr", "guide: 2 document(s), 1 in de, 0 in fr"]);
}

#[test]
fn the_elements_of_long_documents_are_marked_as_english_once() {
    let html = "<div class=\"docs-content\"><p>a</p></div><div class=\"app-docs x\"><p>b</p></div><div class=\"c doc-block\" data-i18n-en><p>c</p></div>";
    // a page of the API reference: the column holds chrome, only the documents are islands
    let api = mark_islands("/ui/api/0.2.0/dom", html);
    assert!(api.contains("<div class=\"docs-content\"><p>a</p>"), "{api}");
    assert!(api.contains("<div class=\"app-docs x\" data-i18n-en>"), "{api}");
    assert_eq!(api.matches("data-i18n-en").count(), 2, "{api}");
    // a page of the guide: the column is the document
    let guide = mark_islands("/ui/guide/architecture", html);
    assert!(guide.contains("<div class=\"docs-content\" data-i18n-en><p>a</p>"), "{guide}");
    assert_eq!(mark_islands("/ui/guide/architecture", &guide), guide, "a second run leaves the page as it is");
}
