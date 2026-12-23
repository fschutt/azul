use super::*;
use crate::{
    scratch::Scratch,
    workflow::{self, Options},
};

fn folder(name: &str, files: &[(&str, &str)]) -> Scratch {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-handover-{name}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&*dir);
    fs::create_dir_all(&*dir).unwrap();
    for (path, text) in files {
        let at = dir.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }
    dir
}

fn at(path: &str) -> Uploaded {
    Uploaded::At(path.to_string())
}

fn site(root: &str) -> String {
    format!("{{\"format\": 3, \"package\": {{\"root\": \"{root}\"}}}}")
}

fn of_flow(steps: &str) -> Uploaded {
    let flow = workflow::read(&format!("jobs:\n  all:\n    runs-on: ubuntu-22.04\n    steps:\n{steps}"), "w.yml", &Options::default()).unwrap();
    uploaded(&flow, "github-pages")
}

#[test]
fn the_folder_of_the_upload_is_read_from_the_workflow() {
    let one = |path: &str| of_flow(&format!("      - uses: actions/upload-pages-artifact@v3\n        with:\n          path: {path}\n"));
    for (path, folder) in [("dist", "dist"), ("./docs/build/", "docs/build"), (".", ""), ("\"${{ github.workspace }}/out\"", "out")] {
        assert_eq!(one(path), at(folder), "{path}");
    }
    for path in ["../dist", "/srv/www", "\"${{ matrix.site }}/dist\""] {
        assert_eq!(one(path), Uploaded::NotKnown, "{path}");
    }
    assert_eq!(of_flow("      - uses: actions/upload-pages-artifact@v3\n"), at("_site"));
    assert_eq!(of_flow("      - run: make\n"), Uploaded::NotKnown);
    let two = |second: &str| of_flow(&format!("      - uses: actions/upload-pages-artifact@v3\n        with:\n          path: a\n      - uses: actions/upload-pages-artifact@v3\n        with:\n          path: {second}\n"));
    assert_eq!((two("a"), two("b")), (at("a"), Uploaded::NotKnown));
}

#[test]
fn the_nearest_file_whose_folder_is_the_one_of_the_pages_goes_with_them() {
    let (top, docs) = (site("www"), site("./build/"));
    let dir = folder("nearest", &[("azproxy.json", &top), ("docs/azproxy.json", &docs), ("plain/index.html", "x")]);
    let of = |path: &str| find(Built::Folder(&dir), &at(path));
    assert_eq!(of("docs/build"), Ok(SiteFile::There { text: docs.clone(), root: "build".to_string() }));
    assert_eq!(of("www"), Ok(SiteFile::There { text: top.clone(), root: "www".to_string() }));
    assert_eq!(of("plain"), Err(Unfit::OtherFolder { file: "azproxy.json".to_string(), root: "www".to_string(), uploaded: "plain".to_string() }));
    // pages that bring their own file need no other one
    assert_eq!(of("docs"), Ok(SiteFile::None));
    assert_eq!(find(Built::Folder(&dir), &Uploaded::NotKnown), Err(Unfit::FolderNotKnown { file: "azproxy.json".to_string() }));
    let none = folder("none", &[("index.html", "x")]);
    assert_eq!(find(Built::Folder(&none), &at("dist")), Ok(SiteFile::None));
    assert_eq!(find(Built::Folder(&none), &Uploaded::NotKnown), Ok(SiteFile::None));
}

#[test]
fn a_file_that_cannot_be_used_is_named() {
    for (name, text) in [("nojson", "{"), ("number", "{\"package\": {\"root\": 4}}"), ("outside", "{\"package\": {\"root\": \"../x\"}}")] {
        let dir = folder(name, &[("azproxy.json", text)]);
        assert!(matches!(find(Built::Folder(&dir), &at("dist")), Err(Unfit::Broken { .. })), "{name}");
    }
    let dir = folder("folder", &[("azproxy.json/x", "x")]);
    assert!(matches!(find(Built::Folder(&dir), &at("dist")), Err(Unfit::Unreadable { .. })));
}

#[test]
fn the_file_comes_from_the_commit_and_not_from_the_checkout() {
    let text = site("dist");
    let dir = folder("commit", &[("azproxy.json", &text), ("other/azproxy.json", &site("dist"))]);
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(&*dir).args(["-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q"]);
    git(&["add", "azproxy.json"]);
    git(&["commit", "-q", "-m", "one"]);
    let sha = git(&["rev-parse", "HEAD"]);
    fs::write(dir.join("azproxy.json"), site("changed")).unwrap();
    let built = Built::Commit { root: &dir, sha: &sha };
    assert_eq!(find(built, &at("dist")), Ok(SiteFile::There { text, root: "dist".to_string() }));
    assert_eq!(find(built, &at("other/dist")), Err(Unfit::NotCommitted { file: "other/azproxy.json".to_string() }));
}

#[test]
fn the_pages_are_laid_where_the_file_says_and_the_copy_goes_after_the_deploy() {
    let dir = folder("lay", &[("art/site/github-pages/index.html", "page"), ("art/site/github-pages/a/b.css", "css"), ("art/site/github-pages/azproxy.json", "old")]);
    let made = dir.join("art/site/github-pages");
    let text = site("docs/build");
    let laid = lay(&dir, "deploy", &made, &SiteFile::There { text: text.clone(), root: "docs/build".to_string() }).unwrap();
    let place = laid.folder().to_path_buf();
    assert_eq!(fs::read_to_string(place.join("azproxy.json")).unwrap(), text);
    assert_eq!(fs::read_to_string(place.join("docs/build/a/b.css")).unwrap(), "css");
    drop(laid);
    assert!(!place.exists());
    let laid = lay(&dir, "deploy", &made, &SiteFile::There { text: text.clone(), root: String::new() }).unwrap();
    assert_eq!(fs::read_to_string(laid.folder().join("azproxy.json")).unwrap(), text);
    assert_eq!(fs::read_to_string(made.join("azproxy.json")).unwrap(), "old");
    drop(laid);
    assert_eq!(lay(&dir, "deploy", &made, &SiteFile::None).unwrap().folder(), made);
}
