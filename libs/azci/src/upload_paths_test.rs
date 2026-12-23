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
    let mut names: Vec<String> = choose(work, &lines(text), Hidden::LeftOut).unwrap().files.into_iter().map(|(_, name)| name).collect();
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
    let of = |text: &str, hidden: Hidden| choose(&work, &lines(text), hidden).unwrap();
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
        assert_eq!(choose(&work, &lines(line), Hidden::Taken), Err(Refused::NotBelow(line.to_string())));
    }
    assert_eq!(choose(&work, &lines(".azci-job/home"), Hidden::Taken), Err(Refused::OfAzci(".azci-job/home".to_string())));
}

#[cfg(unix)]
#[test]
fn a_link_is_the_file_of_the_job_that_it_names_and_never_one_outside() {
    use std::os::unix::fs::symlink;
    let (work, outside) = (job("links", &["real.txt", "out/a.txt", "deep/er/b.txt"]), job("links-outside", &["secret.txt"]));
    symlink("../real.txt", work.join("out/link.txt")).unwrap();
    assert_eq!(names(&work, "out"), ["a.txt", "link.txt"]);
    // a link to a folder of the job on the way of a pattern: not looked at, and counted
    symlink("er", work.join("deep/again")).unwrap();
    let chosen = choose(&work, &lines("deep/**/b.txt"), Hidden::LeftOut).map(|chosen| (chosen.files.len(), chosen.links));
    assert_eq!(chosen, Ok((1, 1)));
    symlink(outside.canonicalize().unwrap().join("secret.txt"), work.join("out/leak")).unwrap();
    symlink(outside.canonicalize().unwrap(), work.join("leakdir")).unwrap();
    for line in ["out", "out/*", "out/leak", "leakdir", "leakdir/*", "leakdir/secret.txt"] {
        assert!(matches!(choose(&work, &lines(line), Hidden::LeftOut), Err(Refused::Link { line: of, .. }) if of == line), "{line}");
    }
    // the same link, and a line that leaves it out
    assert_eq!(names(&work, "out\n!out/leak"), ["a.txt", "link.txt"]);
}
