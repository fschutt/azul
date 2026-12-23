//! The tables follow `upload-artifact` 4 and `@actions/glob`: what a line takes, and where the names in the artifact begin.
use super::*;
use crate::scratch::Scratch;

/// A folder of a job with these files.
fn job(name: &str, files: &[&str]) -> Scratch {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-upload-{name}-{}", std::process::id())));
    for file in files {
        fs::create_dir_all(folder.join(file).parent().unwrap()).unwrap();
        fs::write(folder.join(file), file).unwrap();
    }
    folder
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

/// The names in the artifact.
fn names(work: &Path, text: &str) -> Vec<String> {
    let mut names: Vec<String> = choose(work, &lines(text), Hidden::LeftOut, Seen::Here).unwrap().files.into_iter().map(|(_, name)| name).collect();
    names.sort_unstable();
    names
}

#[test]
fn each_line_takes_what_it_takes_on_github_and_the_names_begin_where_they_begin_there() {
    let work = job("table", &["a/out.txt", "b/out.txt", "dist/app.js", "dist/app.js.map", "dist/css/a.css", "target/linux/release/x", "target/mac/release/x", "target/mac/debug/x", "one.log", "logs/two.log", "logs/deep/three.log"]);
    for (text, want) in [
        // two files of one name in two folders: both stay
        ("a/out.txt\nb/out.txt", &["a/out.txt", "b/out.txt"][..]),
        // one file, one folder, a folder with a stroke at its end
        ("a/out.txt", &["out.txt"]),
        ("dist", &["app.js", "app.js.map", "css/a.css"]),
        ("./dist/", &["app.js", "app.js.map", "css/a.css"]),
        // the names begin behind what all lines share
        ("dist/app.js\ndist/css", &["app.js", "css/a.css"]),
        ("dist/css/a.css\nlogs/deep", &["dist/css/a.css", "logs/deep/three.log"]),
        // a line inside another one changes nothing
        ("dist\ndist/css/a.css", &["app.js", "app.js.map", "css/a.css"]),
        // a star in every part, and the names begin at the first one
        ("target/*/release/x", &["linux/release/x", "mac/release/x"]),
        ("dist/*.js", &["app.js"]),
        ("dist/*", &["app.js", "app.js.map", "css/a.css"]),
        ("d?st/app.js", &["dist/app.js"]),
        ("[ab]/out.txt", &["a/out.txt", "b/out.txt"]),
        ("[!a]/out.txt", &["b/out.txt"]),
        // any number of folders, none too
        ("**/*.log", &["logs/deep/three.log", "logs/two.log", "one.log"]),
        ("logs/**/three.log", &["deep/three.log"]),
        ("logs/**", &["deep/three.log", "two.log"]),
        // what stays out, and what comes back behind it
        ("dist\n!dist/**/*.map", &["app.js", "css/a.css"]),
        ("dist\n!dist/css", &["app.js", "app.js.map"]),
        ("dist/*\n!dist/app.*\ndist/app.js", &["app.js", "css/a.css"]),
        ("!dist/css", &[]),
        ("# a remark\na/out.txt", &["out.txt"]),
        // nothing of this name
        ("there/is/none", &[]),
        ("dist/*.wasm", &[]),
    ] {
        assert_eq!(names(&work, text), want, "{text:?}");
    }
}

#[test]
fn a_name_with_a_dot_stays_out_unless_the_step_asks_for_it() {
    let work = job("hidden", &["out/a", "out/.env", "out/.cache/b", ".next/cache/c"]);
    let of = |text: &str, hidden: Hidden| choose(&work, &lines(text), hidden, Seen::Here).unwrap();
    let closed = of("out", Hidden::LeftOut);
    assert_eq!((closed.files.len(), closed.files[0].1.as_str(), closed.hidden), (1, "a", 2));
    assert_eq!((of("out", Hidden::Taken).files.len(), of("out", Hidden::Taken).hidden), (3, 0));
    // the folder itself has a dot; a line that goes on below it does not stop there
    assert_eq!((of(".next", Hidden::LeftOut).files.len(), of(".next", Hidden::LeftOut).hidden), (0, 1));
    assert_eq!(names(&work, ".next/cache"), ["c"]);
}

#[test]
fn a_line_that_leaves_the_folder_of_the_job_or_asks_for_what_is_azcis_is_refused() {
    let work = job("refused", &["a"]);
    for line in ["../a", "/etc/passwd", "~/.ssh", "a/../../b", "!../a"] {
        assert_eq!(choose(&work, &lines(line), Hidden::Taken, Seen::Here), Err(Refused::NotBelow(line.to_string())));
    }
    assert_eq!(choose(&work, &lines(".azci-job/home"), Hidden::Taken, Seen::Here), Err(Refused::OfAzci(".azci-job/home".to_string())));
}

#[cfg(unix)]
#[test]
fn a_link_is_the_file_of_the_job_that_it_names_and_never_one_outside() {
    use std::os::unix::fs::symlink;
    let (work, outside) = (job("links", &["real.txt", "out/a.txt"]), job("links-outside", &["secret.txt"]));
    symlink("../real.txt", work.join("out/link.txt")).unwrap();
    assert_eq!(names(&work, "out"), ["a.txt", "link.txt"]);
    symlink(outside.canonicalize().unwrap().join("secret.txt"), work.join("out/leak")).unwrap();
    symlink(outside.canonicalize().unwrap(), work.join("leakdir")).unwrap();
    for line in ["out", "out/*", "out/leak", "leakdir", "leakdir/*", "leakdir/secret.txt"] {
        assert!(matches!(choose(&work, &lines(line), Hidden::LeftOut, Seen::Here), Err(Refused::Link { line: of, .. }) if of == line), "{line}");
    }
    // the same link, and a line that leaves it out
    assert_eq!(names(&work, "out\n!out/leak"), ["a.txt", "link.txt"]);
    // what azci keeps in the folder of the job is not in it on GitHub
    fs::create_dir_all(work.join(".azci-job/home")).unwrap();
    symlink("../.azci-job/home", work.join("out/home")).unwrap();
    assert!(matches!(choose(&work, &lines("out/home"), Hidden::LeftOut, Seen::Here), Err(Refused::Link { .. })));
}

#[cfg(unix)]
#[test]
fn a_link_to_a_folder_of_the_job_is_that_folder_as_on_github() {
    use std::os::unix::fs::symlink;
    let work = job("folder-links", &["lib/x.js", "lib/deep/y.js", "out/a.js"]);
    symlink("../lib", work.join("out/lib")).unwrap();
    let all = ["a.js", "lib/deep/y.js", "lib/x.js"];
    // on the way of a pattern, taken by one, taken with its folder
    for line in ["out/**/*.js", "out/*", "out"] {
        assert_eq!(names(&work, line), all, "{line}");
    }
    assert_eq!(names(&work, "out/lib"), ["deep/y.js", "x.js"]);
    assert_eq!(names(&work, "out/lib/deep/*.js"), ["y.js"]);
    assert_eq!(names(&work, "out\n!out/lib/deep"), ["a.js", "lib/x.js"]);
    // the real place of a file has no link on its way
    for (place, _) in choose(&work, &lines("out"), Hidden::LeftOut, Seen::Here).unwrap().files {
        assert!(!place.starts_with(work.join("out/lib")), "{place:?}");
    }
    // a link that the shell made with the full path, on this machine and in a guest
    symlink(work.canonicalize().unwrap().join("lib/deep"), work.join("out/full")).unwrap();
    assert_eq!(names(&work, "out/full/*.js"), ["y.js"]);
    fs::remove_file(work.join("out/full")).unwrap();
    symlink("/work/lib/deep", work.join("out/full")).unwrap();
    let guest = || Seen::At(PathBuf::from("/work"));
    assert_eq!(choose(&work, &lines("out/full/*.js"), Hidden::LeftOut, guest()).unwrap().files.len(), 1);
}

#[cfg(unix)]
#[test]
fn links_in_a_circle_end_and_what_a_link_leaves_behind_is_told() {
    use std::os::unix::fs::symlink;
    // two packages of a workspace that name each other
    let work = job("circle", &["a/a.js", "b/b.js"]);
    for (from, to) in [("a", "b"), ("b", "a")] {
        fs::create_dir_all(work.join(from).join("modules")).unwrap();
        symlink(format!("../../{to}"), work.join(from).join("modules").join(to)).unwrap();
    }
    assert_eq!(names(&work, "a/**/*.js"), ["a.js", "modules/b/b.js"]);
    symlink("itself", work.join("a/itself")).unwrap();
    assert!(matches!(choose(&work, &lines("a/**/*.js"), Hidden::LeftOut, Seen::Here), Err(Refused::Unreadable(why)) if why.contains("back to itself")));
    fs::remove_file(work.join("a/itself")).unwrap();
    // a link to nothing stays out as on GitHub; one to a folder outside is told, one to a file outside only when a line takes it
    let outside = job("circle-outside", &["x.js", "folder/y.js"]);
    symlink("gone", work.join("a/broken")).unwrap();
    symlink(outside.canonicalize().unwrap().join("folder"), work.join("a/away")).unwrap();
    symlink(outside.canonicalize().unwrap().join("x.js"), work.join("a/python")).unwrap();
    let chosen = choose(&work, &lines("a/**/*.js"), Hidden::LeftOut, Seen::Here).unwrap();
    assert_eq!((chosen.files.len(), chosen.broken, chosen.outside), (2, 0, vec![work.join("a/away")]));
    assert_eq!(choose(&work, &lines("a/bro*"), Hidden::LeftOut, Seen::Here).map(|chosen| (chosen.files.len(), chosen.broken)), Ok((0, 1)));
    // in a guest a full path is one of the guest: a program of the system is no file of the job, and what stands in /tmp is not seen from here
    let inside = job("circle-guest", &["venv/a.js"]);
    symlink("/usr/lib/node_modules", inside.join("venv/modules")).unwrap();
    let guest = |line: &str| choose(&inside, &lines(line), Hidden::LeftOut, Seen::At(PathBuf::from("/work")));
    assert_eq!(guest("**/*.js").map(|chosen| (chosen.files.len(), chosen.outside.len(), chosen.system)), Ok((1, 0, 1)));
    symlink("/opt/hostedtoolcache/Python/3.14/x64/bin/python3", inside.join("venv/python")).unwrap();
    assert_eq!(guest("**/*.js").map(|chosen| (chosen.files.len(), chosen.outside.len(), chosen.system)), Ok((1, 0, 2)));
    assert!(matches!(guest("venv"), Err(Refused::Link { .. })));
    // what a step can have put there itself is told
    for (count, place) in ["/tmp/build", "/tmp/build/bin/Release", "/opt/sdk", "/usr/local/include", "/home/runner/cache"].iter().enumerate() {
        symlink(place, inside.join(format!("venv/link{count}"))).unwrap();
        assert_eq!(guest("**/*.js").map(|chosen| (chosen.files.len(), chosen.outside.len(), chosen.system)), Ok((1, count + 1, 2)), "{place}");
    }
}
