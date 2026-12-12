use super::*;

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let site = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let full = site.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    site
}

fn relative(root: &Path, pages: &[PathBuf]) -> Vec<String> {
    pages.iter().map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned()).collect()
}

#[test]
fn the_pages_are_the_html_files_at_any_depth_in_the_order_of_their_paths() {
    let dir = site(&[
        ("z.html", ""),
        ("a/b/c/page.html", ""),
        ("a/p.html", ""),
        ("a.html", ""),
        ("a-b/x.html", ""),
        ("index.html", ""),
        ("notes.txt", ""),
        ("page.htm", ""),
        ("folder.html/inside.txt", ""),
    ]);
    assert_eq!(
        relative(dir.path(), &html_pages(dir.path())),
        ["a/b/c/page.html", "a/p.html", "a-b/x.html", "a.html", "index.html", "z.html"]
    );
}

#[test]
fn the_order_of_the_pages_is_the_order_of_their_sorted_paths() {
    let dir = site(&[("b.html", ""), ("a/z.html", ""), ("a/y/q.html", ""), ("a.html", ""), ("a-b/x.html", ""), ("c/d.html", "")]);
    let mut sorted = html_pages(dir.path());
    sorted.sort();
    assert_eq!(html_pages(dir.path()), sorted);
}

#[test]
fn a_folder_that_does_not_exist_has_no_pages() {
    let dir = tempfile::tempdir().unwrap();
    assert!(html_pages(&dir.path().join("gone")).is_empty());
}

#[test]
fn a_folder_that_is_missing_is_no_problem_unless_the_build_requires_it() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    assert_eq!(load_folder(&gone, false, "the pictures: say so", |_| Ok::<_, Vec<String>>(1)), Ok(None));
    let problems = load_folder(&gone, true, "the pictures: say so", |_| Ok::<_, Vec<String>>(1)).unwrap_err();
    assert_eq!(problems, vec![format!("{} is missing and the build requires the pictures: say so", gone.display())]);
}

#[test]
fn a_folder_that_exists_is_handed_to_the_check_whatever_it_says() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(load_folder(dir.path(), false, "x", |_| Ok::<_, Vec<String>>(7)), Ok(Some(7)));
    assert_eq!(load_folder(dir.path(), true, "x", |_| Err::<u8, _>(vec!["bad".to_string()])), Err(vec!["bad".to_string()]));
}

#[test]
fn a_scan_names_the_missing_pictures_page_by_page_and_then_the_pictures_no_page_shows() {
    let dir = site(&[
        ("a.html", "<img src=\"/pics/one.webp\"><img src=\"/pics/gone-a.webp\"><a href=\"/pics/page.html\">x</a>"),
        ("b.html", "<img src=\"/pics/gone-b.webp\"><img src=\"/pics/one.webp\"> /pics/one.png /pics/"),
    ]);
    let on_disk = ["/pics/one.webp".to_string(), "/pics/two.webp".to_string()];
    let pages = [dir.path().join("a.html"), dir.path().join("b.html"), dir.path().join("gone.html")];
    assert_eq!(
        scan_pages(dir.path(), "/pics/", &on_disk, &pages),
        [
            "a.html shows /pics/gone-a.webp, which is not in the site",
            "b.html shows /pics/gone-b.webp, which is not in the site",
            "/pics/two.webp is in the site but no page shows it",
        ]
    );
}

#[test]
fn a_scan_of_pages_that_show_everything_the_folder_holds_has_nothing_to_say() {
    let dir = site(&[("a.html", "<img src=\"/pics/one.webp\">")]);
    let on_disk = ["/pics/one.webp".to_string()];
    assert!(scan_pages(dir.path(), "/pics/", &on_disk, &[dir.path().join("a.html")]).is_empty());
    assert!(scan_pages(dir.path(), "/pics/", &[], &[]).is_empty());
}
