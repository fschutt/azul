use super::*;
use crate::git_wire::{
    tests::{commit, everywhere, git, id, word, Bed, Servers},
    Door,
};

static ONE: &str = "https://git.example.org/o/one";
static TWO: &str = "https://git.example.org/o/two.git";

fn nobody(_: &Address) -> Login {
    Login::Nobody
}

fn package(address: &str, commit: &str) -> Wanted {
    Wanted { krate: "a".to_string(), package: Package { address: Address::read(address).unwrap(), commit: id(commit) } }
}

/// Two repositories: the first one has the second one as a submodule.
fn two(bed: &Bed) -> (Servers, String, String) {
    let (one, two) = (bed.folder("one"), bed.folder("two"));
    let inner = commit(&two, &[("lib.rs", "// two\n")]);
    commit(&one, &[("Cargo.toml", "[package]\nname = \"one\"\n"), (".gitmodules", "[submodule \"two\"]\n\tpath = sub\n\turl = ../two.git\n")]);
    git(&one, &["update-index", "--add", "--cacheinfo", &format!("160000,{inner},sub")], b"");
    git(&one, &["commit", "-q", "-m", "sub"], b"");
    let outer = word(&one, &["rev-parse", "HEAD"]);
    (Servers::with(&[(ONE, &one), (TWO, &two)]), outer, inner)
}

#[test]
fn a_lock_names_each_repository_once() {
    let commit = "09723a514ca0a1908283d5c160e6d0596942d8c2";
    let line = format!("source = \"git+https://github.com/fschutt/wasmer?rev={commit}#{commit}\"\n");
    let lock = format!("[[package]]\nname = \"a\"\n{line}[[package]]\nname = \"b\"\n{line}[[package]]\nname = \"c\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n");
    assert_eq!(named_in(&lock).unwrap(), [package("https://github.com/fschutt/wasmer", commit)]);
    for bad in ["https://github.com/a/b", "ssh://git@github.com/a/b#09723a514ca0a1908283d5c160e6d0596942d8c2", "https://github.com/a/b#main"] {
        assert!(matches!(named_in(&format!("source = \"git+{bad}\"")), Err(NoPackages::Lock(_))), "{bad}");
    }
}

#[test]
fn a_package_comes_with_its_submodule_and_the_second_time_no_server_is_asked() {
    let bed = Bed::new("packages");
    let (servers, outer, inner) = two(&bed);
    let shelf = Shelf::of(&bed.folder("store"));
    let wanted = [package(ONE, &outer)];
    let bring = |servers: &Servers| shelf.bring(servers, &nobody, &everywhere, &wanted, &Limits::default(), &|_| {});
    let packages = bring(&servers).unwrap();
    assert_eq!(packages.found.keys().map(Address::as_str).collect::<Vec<_>>(), [ONE, TWO]);
    assert_eq!(packages.modules, [package(TWO, &inner)], "a crate and what it needs beside it");
    assert_eq!(bring(&Servers::default()).unwrap(), packages);

    let step = bed.0.join("step");
    packages.lay(&step, "/azci-git").unwrap();
    let settings = fs::read_to_string(step.join(SETTINGS)).unwrap();
    for (address, (commits, at)) in &packages.found {
        let own = step.join(at.file_name().unwrap());
        assert!(settings.contains(&format!("[url \"file:///azci-git/{}\"]\n\tinsteadOf = \"{address}\"\n", at.file_name().unwrap().to_str().unwrap())), "{settings}");
        // git reads the copy, and clones it with the commit
        git(&own, &["fsck", "--strict"], b"");
        let clone = bed.0.join(format!("clone-{}", address.name()));
        git(&bed.0, &["clone", "-q", "--no-checkout", &format!("file://{}", own.display()), clone.to_str().unwrap()], b"");
        assert_eq!(word(&clone, &["rev-parse", "HEAD"]), commits[0].to_string());
    }
    assert_eq!(packages.found[&Address::read(TWO).unwrap()].0, [id(&inner)]);
}

#[test]
fn a_step_sees_only_the_commits_of_its_own_lock_as_branches() {
    let bed = Bed::new("packages-own");
    let one = bed.folder("one");
    let (first, second) = (commit(&one, &[("a", "1")]), commit(&one, &[("a", "2")]));
    let servers = Servers::with(&[(ONE, &one)]);
    let shelf = Shelf::of(&bed.folder("store"));
    for commit in [&first, &second] {
        let packages = shelf.bring(&servers, &nobody, &everywhere, &[package(ONE, commit)], &Limits::default(), &|_| {}).unwrap();
        let step = bed.0.join(format!("step-{commit}"));
        packages.lay(&step, "/azci-git/").unwrap();
        let own = step.join(packages.found.values().next().unwrap().1.file_name().unwrap());
        assert_eq!(word(&own, &["for-each-ref", "--format=%(objectname) %(refname)"]), format!("{commit} refs/heads/azci-{commit}"));
    }
}

#[test]
fn a_closed_host_and_a_missing_commit_are_named() {
    let bed = Bed::new("packages-no");
    let (servers, outer, _) = two(&bed);
    let bring = |name: &str, hosts: Judge, commit: &str, limits: &Limits| Shelf::of(&bed.folder(name)).bring(&servers, &nobody, hosts, &[package(ONE, commit)], limits, &|_| {}).unwrap_err();
    let closed = bring("a", &|_| Door::Closed, &outer, &Limits::default());
    assert!(matches!(&closed, NoPackages::Fetch { fault: Fault::Closed(host), .. } if host == "git.example.org"), "{closed:?}");
    assert!(servers.asked.lock().unwrap().is_empty());
    let late = bring("c", &everywhere, &outer, &Limits { time: Duration::ZERO, ..Limits::default() });
    assert!(matches!(late, NoPackages::TooLate(_) | NoPackages::Fetch { fault: Fault::TooLate(_), .. }), "{late:?}");
}

#[test]
fn a_refused_commit_gets_no_branch() {
    let bed = Bed::new("packages-bad");
    let one = bed.folder("one");
    commit(&one, &[("a", "1")]);
    // a link to a file of the machine, written without a link on the disk
    let target = String::from_utf8(git(&one, &["hash-object", "-w", "--stdin"], b"/etc/passwd")).unwrap();
    git(&one, &["update-index", "--add", "--cacheinfo", &format!("120000,{},l", target.trim())], b"");
    git(&one, &["commit", "-q", "-m", "l"], b"");
    let bad = word(&one, &["rev-parse", "HEAD"]);
    let servers = Servers::with(&[(ONE, &one)]);
    let shelf = Shelf::of(&bed.folder("store"));
    for _ in 0..2 {
        let why = shelf.bring(&servers, &nobody, &everywhere, &[package(ONE, &bad)], &Limits::default(), &|_| {}).unwrap_err();
        assert!(matches!(&why, NoPackages::Refused { why: Refused::LinkOut { path, .. }, .. } if path == "l"), "{why:?}");
    }
    assert_eq!(held(&shelf.place(&Address::read(ONE).unwrap())).unwrap(), []);
}

#[test]
fn a_lock_file_below_the_top_that_is_left_out_is_named() {
    let bed = Bed::new("packages-below");
    let work = bed.folder("work");
    let git = "source = \"git+https://github.com/a/b?rev=x#09723a514ca0a1908283d5c160e6d0596942d8c2\"\n";
    for (name, text) in [("Cargo.lock", git), ("tools/x/Cargo.lock", git), ("plain/Cargo.lock", "version = 4\n"), ("target/package/Cargo.lock", git)] {
        fs::create_dir_all(work.join(name).parent().unwrap()).unwrap();
        fs::write(work.join(name), text).unwrap();
    }
    assert_eq!(other_locks(&work), ["tools/x/Cargo.lock"]);
}

/// The real packages of this repository, from GitHub: `cargo test --features real-network-tests`.
#[test]
#[cfg_attr(not(feature = "real-network-tests"), ignore = "reaches github.com")]
fn the_packages_of_azul_come_from_github() {
    let bed = Bed::new("packages-real");
    let wanted = [
        package("https://github.com/yukiyokotani/office-open-xml-viewer", "7b0be4e1641b87310a16769443c86844c87bcf6f"),
        package("https://github.com/fschutt/wasmer", "09723a514ca0a1908283d5c160e6d0596942d8c2"),
    ];
    let github = |host: &str| if host == "github.com" { Door::Open } else { Door::Closed };
    let web = crate::door_out::Web::new(&[]).unwrap();
    let started = Instant::now();
    let packages = Shelf::of(&bed.folder("store")).bring(&web, &nobody, &github, &wanted, &Limits::default(), &|line| println!("{line}")).unwrap();
    println!("{} repositories in {:?}", packages.found.len(), started.elapsed());
    assert_eq!(packages.found.len(), 6);
    let step = std::env::var_os("AZCI_TEST_LAY").map_or_else(|| bed.0.join("step"), PathBuf::from);
    packages.lay(&step, &step.display().to_string()).unwrap();
}
