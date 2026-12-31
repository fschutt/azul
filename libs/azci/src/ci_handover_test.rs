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

const NOTHING: SiteFile = SiteFile::None { beside: Beside::Nothing };

/// Makes a repository of the folder, with a commit of these files.
fn commit(dir: &Path, files: &[&str]) -> String {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q"]);
    git(&[&["add"], files].concat());
    git(&["commit", "-q", "--allow-empty", "-m", "one"]);
    git(&["rev-parse", "HEAD"])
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
    // a step that does not run hands nothing over
    let off = "      - uses: actions/upload-pages-artifact@v3\n        if: false\n        with:\n          path: b\n      - uses: actions/upload-pages-artifact@v3\n        with:\n          path: a\n";
    assert_eq!(of_flow(off), at("a"));
}

/// The workflow that azproxy and the window write (`libs/sdt/src/workflow.rs`): its writer and the reader here are held together by this file.
#[test]
fn the_workflow_that_azproxy_writes_is_read_whole() {
    let flow = workflow::read(include_str!("../../sdt/testdata/pages.yml"), "pages.yml", &Options::default()).unwrap();
    let [job] = flow.jobs.as_slice() else { panic!("{:?}", flow.jobs) };
    let deploy = crate::ci_pages::deploy_of(&flow, job).unwrap();
    assert_eq!((&deploy.uploaded, deploy.wanted), (&at("dist"), true));
    assert!(crate::ci_pages::uploads(job));
}

#[test]
fn the_nearest_file_whose_folder_is_the_one_of_the_pages_goes_with_them() {
    let (top, docs) = (site("www"), site("./build/"));
    let dir = folder("nearest", &[("azproxy.json", &top), ("docs/azproxy.json", &docs), ("plain/index.html", "x")]);
    let of = |path: &str| find(Built::Folder(&dir), &at(path));
    assert_eq!(of("docs/build"), Ok(SiteFile::There { text: docs.clone(), root: "build".to_string() }));
    assert_eq!(of("www"), Ok(SiteFile::There { text: top.clone(), root: "www".to_string() }));
    assert_eq!(of("plain"), Err(Unfit::OtherFolder { file: "azproxy.json".to_string(), root: "www".to_string(), uploaded: "plain".to_string() }));
    // pages that bring their own file go with it, as it was before a job started
    assert_eq!(of("docs"), Ok(SiteFile::There { text: docs.clone(), root: String::new() }));
    assert_eq!(of(""), Ok(SiteFile::There { text: top.clone(), root: String::new() }));
    assert_eq!(find(Built::Folder(&dir), &Uploaded::NotKnown), Err(Unfit::FolderNotKnown { file: "azproxy.json".to_string() }));
    let none = folder("none", &[("index.html", "x")]);
    commit(&none, &["index.html"]);
    assert_eq!(find(Built::Folder(&none), &at("dist")), Ok(NOTHING));
    assert_eq!(find(Built::Folder(&none), &Uploaded::NotKnown), Ok(NOTHING));
}

#[test]
fn a_file_for_another_folder_is_named_and_one_for_a_folder_that_is_not_known_stops_the_deploy() {
    let dir = folder("beside", &[("web/azproxy.json", &site("dist")), ("index.html", "x")]);
    let sha = commit(&dir, &["."]);
    for built in [Built::Folder(&dir), Built::Commit { root: &dir, sha: &sha }] {
        let found = find(built, &at("out")).unwrap();
        assert_eq!(found, SiteFile::None { beside: Beside::Files(vec!["web/azproxy.json".to_string()]) });
        assert!(found.note().unwrap().contains("web/azproxy.json"));
        assert_eq!(find(built, &Uploaded::NotKnown), Err(Unfit::FolderNotKnown { file: "web/azproxy.json".to_string() }));
        assert!(matches!(find(built, &at("web/dist")), Ok(SiteFile::There { .. })));
    }
    assert!(matches!(find(Built::Commit { root: &dir, sha: "1f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c" }, &at("web/dist")), Err(Unfit::Unreadable { .. })));
}

#[cfg(unix)]
#[test]
fn a_link_is_not_read_as_the_file_of_the_site() {
    let dir = folder("link", &[("secret", &site("dist")), ("index.html", "x")]);
    std::os::unix::fs::symlink("secret", dir.join("azproxy.json")).unwrap();
    let sha = commit(&dir, &["azproxy.json"]);
    for built in [Built::Folder(&dir), Built::Commit { root: &dir, sha: &sha }] {
        assert!(matches!(find(built, &at("dist")), Err(Unfit::Unreadable { .. })));
    }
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
    let sha = commit(&dir, &["azproxy.json"]);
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
    let laid = lay(Worker::locked(), &dir, "deploy", &made, &SiteFile::There { text: text.clone(), root: "docs/build".to_string() }).unwrap();
    let place = laid.folder().to_path_buf();
    assert_eq!(fs::read_to_string(place.join("azproxy.json")).unwrap(), text);
    assert_eq!(fs::read_to_string(place.join("docs/build/a/b.css")).unwrap(), "css");
    drop(laid);
    assert!(!place.exists());
    let laid = lay(Worker::locked(), &dir, "deploy", &made, &SiteFile::There { text: text.clone(), root: String::new() }).unwrap();
    assert_eq!(fs::read_to_string(laid.folder().join("azproxy.json")).unwrap(), text);
    assert_eq!(fs::read_to_string(made.join("azproxy.json")).unwrap(), "old");
    drop(laid);
    // the commit has none: the one that a job made does not count, whatever its name is spelled like
    assert!(lay(Worker::locked(), &dir, "deploy", &made, &NOTHING).unwrap_err().contains("azproxy.json"));
    fs::remove_file(made.join("azproxy.json")).unwrap();
    fs::write(made.join("sdt.toml"), "old").unwrap();
    assert!(lay(Worker::locked(), &dir, "deploy", &made, &NOTHING).unwrap_err().contains("sdt.toml"));
    fs::remove_file(made.join("sdt.toml")).unwrap();
    // another spelling counts where the disk takes it for the name: what matters is what azproxy finds in the copy
    for name in ["Azproxy.JSON", "azproxy.j\u{17f}on", "\u{17f}dt.toml"] {
        fs::write(made.join(name), "old").unwrap();
        match lay(Worker::locked(), &dir, "deploy", &made, &NOTHING) {
            Ok(laid) => assert!(["azproxy.json", "sdt.toml"].iter().all(|known| fs::symlink_metadata(laid.folder().join(known)).is_err()), "{name}"),
            Err(why) => assert!(why.contains("a job made the"), "{name}: {why}"),
        }
        fs::remove_file(made.join(name)).unwrap();
    }
    // azproxy writes into the copy, and the artifact stays as it was made
    let laid = lay(Worker::locked(), &dir, "deploy", &made, &NOTHING).unwrap();
    assert!(laid.folder().join("a/b.css").is_file() && laid.folder() != made);
}
