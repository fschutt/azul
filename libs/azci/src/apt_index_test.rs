use super::*;
use crate::scratch::Scratch;
use crate::apt::PackageUse;

const PACKAGES: &str = "Package: curl
Version: 7.81.0-1
Source: curl
Section: web
Depends: libcurl4 (= 7.81.0-1), libc6 (>= 2.34)
Recommends: ca-certificates
Description: a long
 description that goes on

Package: libcurl4
Version: 7.81.0-1
Source: curl
Pre-Depends: libc6
Depends: zlib1g

Package: ca-certificates
Version: 2021
Depends: openssl (>= 1.1.1) | libssl-tool, debconf:any

Package: openssl
Version: 3.0.2
Source: openssl (3.0.2-0ubuntu1)
Depends: libc6

Package: libc6
Version: 2.35

Package: zlib1g
Version: 1.2

Package: debconf
Version: 1.5

Package: clang
Version: 14
Source: llvm-defaults (0.56)
Depends: clang-14

Package: clang-14
Version: 14.0.0
Source: llvm-toolchain-14
Depends: libc6

Package: libx11-dev
Version: 1.7
Source: libx11
Depends: libx11-6

Package: libx11-6
Version: 1.7
Source: libx11

Package: fonts-dejavu-core
Version: 2.37
Source: fonts-dejavu

Package: build-essential
Version: 12
Depends: gcc, make

Package: gcc
Version: 11
Source: gcc-defaults
Depends: gcc-11

Package: gcc-11
Version: 11.2
Source: gcc-11

Package: make
Version: 4.3

Package: git
Version: 2.34
Depends: libc6

Package: mixed
Version: 1
Depends: libc6

Package: nativeapp
Version: 1
Source: nativesrc (1.0-1)
Depends: libc6

Package: postfix
Version: 3.6
Provides: mail-transport-agent
Depends: libc6

Package: mailer
Version: 1
Depends: mail-transport-agent
";

const CONTENTS: &str = "FILE                                                    LOCATION
usr/bin/curl                                            web/curl
usr/share/doc/curl/copyright                            web/curl
usr/lib/x86_64-linux-gnu/libcurl.so.4.7.0               net/libcurl4
usr/share/ca-certificates/mozilla/Root.crt              misc/ca-certificates
usr/bin/openssl                                         utils/openssl
usr/bin/clang                                           devel/clang
usr/bin/clang-14                                        devel/clang-14
usr/include/X11/Xlib.h                                  libdevel/libx11-dev
usr/lib/x86_64-linux-gnu/libX11.so                      libdevel/libx11-dev
usr/lib/x86_64-linux-gnu/libX11.a                       libdevel/libx11-dev
usr/lib/x86_64-linux-gnu/libX11.so.6.4.0                x11/libx11-6
usr/share/fonts/truetype/dejavu/DejaVuSans.ttf          fonts/fonts-dejavu-core
usr/bin/gcc                                             devel/gcc
usr/bin/gcc-11                                          devel/gcc-11
usr/bin/make                                            devel/make
usr/bin/git                                             vcs/git
usr/bin/git                                             vcs/mixed
usr/bin/Xvfb-run-for-test                               x11/mixed
usr/bin/zzz-native-tool                                 x11/nativeapp
a file with spaces/in name.txt                          misc/curl,misc/make
";

fn catalogue() -> Catalogue {
    Catalogue::from_manifest(include_str!("../testdata/tools.json.sample"), "sample").unwrap()
}

fn index() -> Index {
    let mut index = Index::default();
    index.read(PACKAGES.as_bytes());
    index
}

fn names(list: &BTreeSet<String>) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

fn roots(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn relations_keep_the_first_name_of_each_alternative() {
    assert_eq!(relations("a (>= 1.2) | b:any, c [amd64], d <!nocheck>"), vec![vec!["a", "b"], vec!["c"], vec!["d"]]);
    assert!(relations("").is_empty());
    assert!(relations(" , ,").is_empty());
}

#[test]
fn the_package_index_is_read_by_stanza() {
    let index = index();
    let curl = index.get("curl").unwrap();
    assert_eq!((curl.version.as_str(), curl.source.as_str(), curl.section.as_str()), ("7.81.0-1", "curl", "web"));
    assert_eq!(curl.depends, vec![vec!["libcurl4"], vec!["libc6"]]);
    assert_eq!(curl.recommends, vec![vec!["ca-certificates"]]);
    // a source with a version, and a source that is missing
    assert_eq!(index.get("openssl").unwrap().source, "openssl");
    assert_eq!(index.get("libc6").unwrap().source, "libc6");
    // a pre-dependency counts as a dependency
    assert_eq!(index.get("libcurl4").unwrap().depends, vec![vec!["libc6"], vec!["zlib1g"]]);
    // the last stanza is read although no blank line follows it
    assert!(index.get("mailer").is_some());
}

#[test]
fn a_later_index_replaces_a_package_of_the_earlier_one() {
    let mut index = index();
    index.read("Package: curl\nVersion: 8.0\nSource: curl\n".as_bytes());
    assert_eq!(index.get("curl").unwrap().version, "8.0");
    assert!(index.get("curl").unwrap().depends.is_empty());
}

#[test]
fn a_virtual_package_is_resolved_to_a_provider() {
    let index = index();
    assert_eq!(index.resolve("mail-transport-agent").unwrap().name, "postfix");
    assert!(index.resolve("no-such").is_none());
    let closure = index.closure(&roots(&["mailer"]), false);
    assert_eq!(names(&closure.packages), vec!["libc6", "mailer", "postfix"]);
}

#[test]
fn the_closure_follows_dependencies_and_recommends_only_on_request() {
    let index = index();
    let without = index.closure(&roots(&["curl"]), false);
    assert_eq!(names(&without.packages), vec!["curl", "libc6", "libcurl4", "zlib1g"]);
    let with = index.closure(&roots(&["curl"]), true);
    assert_eq!(
        names(&with.packages),
        vec!["ca-certificates", "curl", "debconf", "libc6", "libcurl4", "openssl", "zlib1g"]
    );
    // a root the index does not know is said, not dropped
    let unknown = index.closure(&roots(&["curl", "no-such"]), false);
    assert_eq!(names(&unknown.missing), vec!["no-such"]);
    assert!(!unknown.cut);
}

#[test]
fn a_line_of_the_contents_index_has_a_path_and_packages() {
    assert_eq!(contents_line("usr/bin/curl      web/curl"), Some(("usr/bin/curl", vec!["curl"])));
    assert_eq!(contents_line("a file/x y.txt    misc/a,universe/misc/b"), Some(("a file/x y.txt", vec!["a", "b"])));
    assert_eq!(contents_line("nothing"), None);
    assert_eq!(contents_line(""), None);
}

#[test]
fn only_the_files_of_the_wanted_packages_are_kept() {
    let wanted: BTreeSet<String> = ["curl", "make"].iter().map(|s| s.to_string()).collect();
    let files = read_contents(CONTENTS.as_bytes(), &wanted);
    assert_eq!(files.len(), 2);
    assert_eq!(files["curl"].len(), 3);
    assert!(files["curl"].contains(&"a file with spaces/in name.txt".to_string()));
    assert_eq!(files["make"], vec!["usr/bin/make", "a file with spaces/in name.txt"]);
}

#[test]
fn a_path_is_classed_by_where_it_is_and_what_it_is_called() {
    let cases = [
        ("usr/bin/curl", FileClass::Program),
        ("sbin/ldconfig", FileClass::Program),
        ("usr/include/zlib.h", FileClass::Header),
        ("usr/lib/x86_64-linux-gnu/libz.so", FileClass::LinkLibrary),
        ("usr/lib/x86_64-linux-gnu/libz.so.1.2.11", FileClass::SharedLibrary),
        ("usr/lib/x86_64-linux-gnu/dri/swrast_dri.so", FileClass::SharedLibrary),
        ("usr/lib/x86_64-linux-gnu/libz.a", FileClass::StaticLibrary),
        ("usr/share/fonts/truetype/a.ttf", FileClass::Data),
        ("etc/ssl/openssl.cnf", FileClass::Data),
        ("usr/share/doc/curl/copyright", FileClass::Docs),
        ("usr/share/man/man1/curl.1.gz", FileClass::Docs),
        ("usr/lib/python3/dist-packages/x.py", FileClass::Other),
    ];
    for (path, class) in cases {
        assert_eq!(file_class(path), class, "{path}");
    }
}

fn summary() -> BTreeMap<String, Files> {
    read_contents_summary(CONTENTS.as_bytes()).unwrap()
}

fn deep<'a>(index: &'a Index, files: &'a BTreeMap<String, Files>, catalogue: &'a Catalogue, table: &'a Table) -> Deep<'a> {
    Deep { index, files, catalogue, table, recommends: false }
}

#[test]
fn a_package_is_what_its_files_and_the_store_say() {
    let (index, catalogue, table) = (index(), catalogue(), Table::builtin());
    let files = summary();
    let deep = deep(&index, &files, &catalogue, &table);
    let role = |name: &str| deep.look(name).role;
    // git has a tool in the sample; the program of nativeapp has none
    assert_eq!(role("git"), Role::Store);
    assert_eq!(role("nativeapp"), Role::Native);
    assert_eq!(role("mixed"), Role::Partial);
    assert_eq!(role("libx11-dev"), Role::LinkOnly);
    assert_eq!(role("libx11-6"), Role::Library);
    assert_eq!(role("fonts-dejavu-core"), Role::Data);
    assert_eq!(role("build-essential"), Role::Meta);
    assert_eq!(role("no-such"), Role::Unknown);
    let app = deep.look("nativeapp");
    assert_eq!((app.source.as_str(), app.missing.clone()), ("nativesrc", vec!["zzz-native-tool".to_string()]));
    // the hand table stays beside what the files say
    assert_eq!(deep.look("clang").table, Class::Toolchain);
    let mixed = deep.look("mixed");
    assert_eq!(mixed.in_store, 1);
    assert_eq!(mixed.missing, vec!["Xvfb-run-for-test".to_string()]);
    assert_eq!(deep.look("libx11-dev").table, Class::Native);
}

#[test]
fn a_metapackage_stands_for_what_it_depends_on() {
    let (index, catalogue, table) = (index(), catalogue(), Table::builtin());
    let files = summary();
    let deep = deep(&index, &files, &catalogue, &table);
    let meta = deep.look("build-essential");
    assert_eq!(meta.leaves, vec!["gcc".to_string(), "make".to_string()]);
}

fn used(job: &str, package: &str) -> PackageUse {
    PackageUse {
        job: job.to_string(),
        cell: job.to_string(),
        step: Some(0),
        package: package.to_string(),
        dynamic: false,
        recommends: false,
    }
}

#[test]
fn jobs_are_sorted_by_what_their_packages_hold() {
    let (index, catalogue, table) = (index(), catalogue(), Table::builtin());
    let files = summary();
    let deep = deep(&index, &files, &catalogue, &table);
    let mut uses = vec![
        used("a", "git"),
        used("a", "fonts-dejavu-core"),
        used("b", "libx11-dev"),
        used("b", "git"),
        used("c", "nativeapp"),
        used("c", "libx11-dev"),
        used("d", "no-such"),
        used("e", "nativeapp"),
        used("f", "build-essential"),
    ];
    uses.push(PackageUse { dynamic: true, package: "$LIST".to_string(), ..used("e", "x") });
    uses.push(PackageUse { dynamic: true, package: "$LIST".to_string(), ..used("a", "x") });
    let summary = DeepSummary::of(&deep, &uses, "ubuntu-22.04", "Release test");
    let standing = |job: &str| summary.jobs.iter().find(|j| j.job == job).unwrap().standing;
    // a list made up when the job runs hides nothing that is known to be native
    assert_eq!(standing("a"), Standing::Unknown);
    assert_eq!(standing("b"), Standing::WithLinkOnly);
    assert_eq!(standing("c"), Standing::Native);
    assert_eq!(standing("d"), Standing::Unknown);
    assert_eq!(standing("e"), Standing::Native);
    // build-essential is gcc and make: the sample has no tool for make
    assert_eq!(standing("f"), Standing::Native);
    assert_eq!(summary.in_standing(Standing::Native), 3);
    // the source of nativeapp would unblock c and e
    let source = summary.sources.iter().find(|s| s.0 == "nativesrc").unwrap();
    assert_eq!((source.1, source.2), (2, 2));
    let document = summary.json();
    let looked = |name: &str| summary.packages.iter().find(|p| p.name == name).unwrap();
    assert!(looked("nativeapp").missing.iter().any(|m| m == "zzz-native-tool"));
    assert!(looked("nativeapp").source == "nativesrc");
    assert!(looked("build-essential").leaves.iter().any(|l| l == "gcc") && looked("build-essential").leaves.iter().any(|l| l == "make"));
    assert_eq!(document["totals"]["native"], 3);
    assert_eq!(document["packages"].as_array().unwrap().iter().filter(|p| p["package"] == "git").count(), 1);
}

#[test]
fn the_release_file_gives_the_digests_of_the_indexes() {
    let digest = "a".repeat(64);
    let md5 = "b".repeat(32);
    let text = format!(
        "Origin: Ubuntu\nMD5Sum:\n {md5} 5 main/binary-amd64/Packages.gz\nSHA256:\n {digest} 1234 main/binary-amd64/Packages.gz\n {digest} 99 Contents-amd64.gz\n short 1 bad\nSHA512:\n {md5} 5 other\n",
    );
    let found = release_digests(&text);
    assert_eq!(found.len(), 2);
    assert_eq!(found["Contents-amd64.gz"], digest);
}

#[test]
fn the_images_of_github_map_to_ubuntu_releases() {
    assert_eq!(image_of("ubuntu-22.04").unwrap().codename, "jammy");
    assert_eq!(image_of("ubuntu-24.04").unwrap().codename, "noble");
    assert_eq!(image_of("ubuntu-latest").unwrap().codename, "noble");
    assert!(image_of("ubuntu-18.04").is_none());
}

#[test]
fn the_arm_images_have_the_same_releases_with_the_packages_of_arm64() {
    let (x64, arm) = (image_of("ubuntu-22.04").unwrap(), image_of("ubuntu-22.04-arm").unwrap());
    assert_eq!((x64.codename, x64.arch), ("jammy", "amd64"));
    assert_eq!((arm.codename, arm.arch), ("jammy", "arm64"));
    assert_eq!(image_of("ubuntu-24.04-arm").unwrap().codename, "noble");
    assert_eq!(x64.mirror(), "https://archive.ubuntu.com/ubuntu");
    assert_eq!(arm.mirror(), "https://ports.ubuntu.com/ubuntu-ports");
}

#[test]
fn the_summary_of_a_contents_file_equals_the_classed_paths_of_the_same_packages() {
    let summary = summary();
    let wanted: BTreeSet<String> = summary.keys().cloned().collect();
    assert!(wanted.len() >= 10, "{wanted:?}");
    let paths = read_contents(CONTENTS.as_bytes(), &wanted);
    assert_eq!(paths.len(), summary.len());
    for (package, list) in &paths {
        assert_eq!(&summary[package], &Files::of(list), "{package}");
    }
    assert_eq!(summary["curl"].programs, vec!["curl".to_string()]);
    assert_eq!(summary["libx11-dev"].headers, 1);
}

#[test]
fn every_line_is_read_with_either_line_break_and_an_error_of_the_reader_is_the_answer() {
    let mut seen = Vec::new();
    each_line(&b"one\r\ntwo\nthree\xff\n\nlast"[..], |line| seen.push(line.to_string())).unwrap();
    assert_eq!(seen, vec!["one", "two", "three\u{fffd}", "", "last"]);
    struct Cut(bool);
    impl io::Read for Cut {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::Error::other("cut"));
            }
            self.0 = true;
            buf[..4].copy_from_slice(b"a: b");
            Ok(4)
        }
    }
    let why = Index::default().try_read(std::io::BufReader::new(Cut(false))).unwrap_err();
    assert_eq!(why.to_string(), "cut");
}

/// How many `.part` files lie in the folder.
fn parts_in(folder: &Path) -> usize {
    fs::read_dir(folder).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count()
}

#[cfg(unix)]
#[test]
fn a_transfer_that_fails_halfway_starts_again_into_a_new_file_and_the_part_is_named_by_the_process() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-apt-retry-{}", std::process::id())));
    fs::create_dir_all(&folder).unwrap();
    // the first run writes a prefix and ends with curl's code for a transfer cut short; the second writes the whole body
    let flaky = folder.join("flaky.sh");
    let script = format!(
        "#!/bin/sh\nls '{0}' > '{0}/seen.txt'\nif [ -f '{0}/second' ]; then printf 'whole body'; exit 0; fi\n: > '{0}/second'\nprintf 'prefix'\necho 'curl: (18) transfer closed' >&2\nexit 18\n",
        folder.display()
    );
    fs::write(&flaky, script).unwrap();
    fs::set_permissions(&flaky, fs::Permissions::from_mode(0o755)).unwrap();
    let to = folder.join("Release");
    download_with(flaky.to_str().unwrap(), "https://archive.example/Release", &to, 1000, MOST_DOWNLOAD_SECONDS).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "whole body", "the prefix of the failed try is gone");
    assert_eq!(parts_in(&folder), 0);
    let seen = fs::read_to_string(folder.join("seen.txt")).unwrap();
    assert!(seen.lines().any(|l| l == format!("Release.{}.part", std::process::id())), "{seen}");
    // a program that fails every time ends after three tries with its message
    let always = folder.join("always.sh");
    fs::write(&always, format!("#!/bin/sh\necho x >> '{0}/tries'\necho 'curl: (35) the handshake failed' >&2\nexit 35\n", folder.display())).unwrap();
    fs::set_permissions(&always, fs::Permissions::from_mode(0o755)).unwrap();
    let why = download_with(always.to_str().unwrap(), "https://archive.example/Packages.gz", &folder.join("Packages.gz"), 1000, MOST_DOWNLOAD_SECONDS).unwrap_err();
    assert!(why.contains("the handshake failed"), "{why}");
    assert_eq!(fs::read_to_string(folder.join("tries")).unwrap().lines().count(), 3);
    assert_eq!(parts_in(&folder), 0);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_download_takes_https_only_and_stops_at_the_size_limit() {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-apt-download-{}", std::process::id())));
    fs::create_dir_all(&folder).unwrap();
    let args = download_arguments("https://archive.example/ubuntu/dists/x/Release", MOST_DOWNLOAD_SECONDS);
    assert_eq!(args[0], "-q", "{args:?}");
    let pair = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    assert!(pair("--proto", "=https") && pair("--proto-redir", "=https"), "{args:?}");
    assert!(pair("--max-time", &MOST_DOWNLOAD_SECONDS.to_string()) && pair("--max-filesize", &MOST_INDEX_BYTES.to_string()), "{args:?}");
    assert_eq!(args.last().unwrap(), "https://archive.example/ubuntu/dists/x/Release");
    // an address that is neither https nor a folder is refused with the address named, before any program starts
    for url in ["http://archive.example/Release", "ftp://archive.example/Release", "gopher://archive.example/x"] {
        let to = folder.join("refused");
        let why = download_with("false", url, &to, 1024, MOST_DOWNLOAD_SECONDS).unwrap_err();
        assert!(why.contains(url) && why.contains("only https:// and file://"), "{why}");
        assert!(!to.exists() && parts_in(&folder) == 0);
    }
    // a program whose body runs on: the download stops at the limit, says so and leaves no .part file
    let endless = folder.join("endless.sh");
    fs::write(&endless, "#!/bin/sh\nexec yes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&endless, fs::Permissions::from_mode(0o755)).unwrap();
        let to = folder.join("endless.gz");
        let began = std::time::Instant::now();
        let why = download_with(endless.to_str().unwrap(), "https://archive.example/big.gz", &to, 100_000, MOST_DOWNLOAD_SECONDS).unwrap_err();
        assert!(why.contains("longer than 100000 bytes"), "{why}");
        assert!(!to.exists() && parts_in(&folder) == 0);
        assert!(began.elapsed() < std::time::Duration::from_secs(20), "{:?}", began.elapsed());
        // a program that fails: its message comes back, and no .part file stays
        let fails = folder.join("fails.sh");
        fs::write(&fails, "#!/bin/sh\necho 'curl: (35) the handshake failed' >&2\nexit 35\n").unwrap();
        fs::set_permissions(&fails, fs::Permissions::from_mode(0o755)).unwrap();
        let why = download_with(fails.to_str().unwrap(), "https://archive.example/x", &to, 100_000, MOST_DOWNLOAD_SECONDS).unwrap_err();
        assert!(why.contains("the handshake failed"), "{why}");
        assert!(!to.exists() && parts_in(&folder) == 0);
        // a body within the limit arrives whole
        let fine = folder.join("fine.sh");
        fs::write(&fine, "#!/bin/sh\nprintf 'index body'\n").unwrap();
        fs::set_permissions(&fine, fs::Permissions::from_mode(0o755)).unwrap();
        download_with(fine.to_str().unwrap(), "https://archive.example/x", &to, 100_000, MOST_DOWNLOAD_SECONDS).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "index body");
    }
    // a folder mirror is copied
    let source = folder.join("source.txt");
    fs::write(&source, "from a folder").unwrap();
    let to = folder.join("copied.txt");
    download_with("false", &format!("file://{}", source.display()), &to, 1024, MOST_DOWNLOAD_SECONDS).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "from a folder");
    // the apt step has seconds left: curl ends the transfer with its code 28, and the line names the limit
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let late = folder.join("late.sh");
        fs::write(&late, "#!/bin/sh\nexit 28\n").unwrap();
        fs::set_permissions(&late, fs::Permissions::from_mode(0o755)).unwrap();
        let to = folder.join("late.gz");
        let why = download_with(late.to_str().unwrap(), "https://archive.example/x", &to, 100_000, 7).unwrap_err();
        assert!(why.contains(DOWNLOAD_TOO_LONG) && why.contains("the 7 s"), "{why}");
        assert!(!to.exists() && parts_in(&folder) == 0);
    }
    let args = download_arguments("https://archive.example/x", 40);
    let pair = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    assert!(pair("--max-time", "40"), "{args:?}");
    assert!(!args.iter().any(|a| a.starts_with("--retry")), "the retry is the job of download_with: {args:?}");
    let _ = fs::remove_dir_all(&folder);
}
