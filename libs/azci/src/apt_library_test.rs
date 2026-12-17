use std::cell::Cell;

use super::*;
use crate::scratch::Scratch;

const PACKAGES_RELEASE: &str = "Package: curl
Version: 7.81
Source: curl
Section: web
Depends: libcurl4 (= 7.81), libc6 | libc-bin
Recommends: ca-certificates
Provides: http-client

Package: libcurl4
Version: 7.81
Pre-Depends: libc6

Package: libc6
Version: 2.35

Package: ca-certificates
Version: 2021
";

const PACKAGES_UPDATES: &str = "Package: curl
Version: 7.82
Source: curl
Depends: libcurl4 (= 7.82), libc6

Package: newpkg
Version: 1
Provides: http-client
";

const CONTENTS_RELEASE: &str = "FILE                                    LOCATION
usr/bin/curl                            web/curl
usr/share/doc/curl/copyright            web/curl
usr/lib/x86_64-linux-gnu/libcurl.so.4   net/libcurl4
usr/share/ca-certificates/Root.crt      misc/ca-certificates
usr/bin/a,b                             misc/libc6
";

const CONTENTS_UPDATES: &str = "usr/bin/curl                            web/curl
usr/bin/curl-config                     web/curl
usr/include/curl/curl.h                 libdevel/libcurl4-dev,libdevel/newpkg
";

/// A folder of the test, in the target folder of the build, empty.
pub(crate) fn root_of(name: &str) -> Scratch {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-lib-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    Scratch::new(root)
}

fn gz(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

/// What the files of a mirror hold, by the file of the release: the text of the main packages and of the contents, a cut (the main
/// packages file of the release stops in the middle).
struct Made {
    contents: String,
    cut: bool,
}

fn made() -> Made {
    Made { contents: CONTENTS_RELEASE.to_string(), cut: false }
}

/// A mirror in a folder, with the two releases `jammy` and `jammy-updates` and the indexes of `arch`, as their `Release` files list
/// them. The address of it.
fn mirror_of(root: &Path, arch: &str, made: &Made) -> String {
    let base = root.join("mirror");
    for (dist, packages, contents) in [("jammy", PACKAGES_RELEASE, made.contents.as_str()), ("jammy-updates", PACKAGES_UPDATES, CONTENTS_UPDATES)] {
        let folder = base.join("dists").join(dist);
        let mut lines = String::from("Origin: Ubuntu\nSHA256:\n");
        let files = [(format!("main/binary-{arch}/Packages.gz"), packages), (format!("universe/binary-{arch}/Packages.gz"), ""), (format!("Contents-{arch}.gz"), contents)];
        for (path, text) in files {
            let packed = folder.join(&path);
            fs::create_dir_all(packed.parent().unwrap()).unwrap();
            let mut bytes = gz(text);
            if made.cut && dist == "jammy" && path.starts_with("main/") {
                bytes.truncate(bytes.len() / 2);
            }
            fs::write(&packed, bytes).unwrap();
            lines.push_str(&format!(" {} {} {path}\n", crate::runtime::sha256(&packed).unwrap(), fs::metadata(&packed).unwrap().len()));
        }
        fs::write(folder.join("Release"), lines).unwrap();
    }
    format!("file://{}", base.display())
}

pub(crate) fn mirror(root: &Path, arch: &str) -> String {
    mirror_of(root, arch, &made())
}

type Said = Rc<RefCell<Vec<String>>>;

/// A library over the mirror, with a clock that stands at zero, and the lines it says.
pub(crate) fn library(root: &Path, base: &str) -> (Library, Said) {
    library_with(root, base, Duration::from_secs(900), Rc::new(|| Duration::ZERO))
}

fn library_with(root: &Path, base: &str, limit: Duration, clock: Rc<dyn Fn() -> Duration>) -> (Library, Said) {
    let said: Said = Rc::new(RefCell::new(Vec::new()));
    let sink = said.clone();
    let say: Rc<dyn Fn(&str)> = Rc::new(move |line: &str| sink.borrow_mut().push(line.to_string()));
    (Library::with(root.join("cache"), Some(base.to_string()), limit, Duration::from_secs(5), clock, say), said)
}

fn forms_in(folder: &Path, start: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "form") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(start)))
        .collect();
    found.sort();
    found
}

fn has(said: &Said, part: &str) -> bool {
    said.borrow().iter().any(|l| l.contains(part))
}

#[test]
fn an_image_is_read_once_for_every_file_of_the_call() {
    let root = root_of("once");
    let base = mirror(&root, "amd64");
    let (mut library, said) = library(&root, &base);
    assert!(library.load("ubuntu-22.04").is_ok());
    let first = library.counts.clone();
    for label in ["ubuntu-22.04", "ubuntu-22.04", "ubuntu-22.04", "ubuntu-22.04"] {
        assert!(library.load(label).is_ok());
    }
    assert_eq!(library.counts, first, "the next four files of the call are answered from memory");
    let expected = Counts { images: 1, releases: 2, package_indexes_parsed: 1, contents_indexes_parsed: 2, forms_written: 3, ..Counts::default() };
    assert_eq!(library.counts, expected);
    let loaded = library.load("ubuntu-22.04").unwrap();
    assert_eq!(loaded.index.packages["curl"].version, "7.82", "the updates replace the release");
    assert_eq!(loaded.index.packages.len(), 5);
    assert_eq!(loaded.index.provides["http-client"], vec!["curl".to_string(), "newpkg".to_string()]);
    assert_eq!(loaded.files["curl"].programs, vec!["curl".to_string(), "curl-config".to_string()], "the contents of the updates replace the release");
    assert_eq!(loaded.files["libc6"].programs, vec!["a,b".to_string()]);
    assert_eq!(loaded.files["libcurl4"].shared, 1);
    assert_eq!(loaded.files["newpkg"].headers, 1);
    assert!(loaded.release.starts_with("Release ") && loaded.release.contains('+'), "{}", loaded.release);
    assert!(has(&said, "ubuntu-22.04: package index: 5 packages parsed from"), "{:?}", said.borrow());
    assert!(has(&said, "Contents-amd64.gz of jammy-updates: 3 packages parsed from"), "{:?}", said.borrow());
    assert!(has(&said, "parsed form of"), "{:?}", said.borrow());
}

#[test]
fn a_second_run_reads_the_forms_and_none_of_the_index_files() {
    let root = root_of("second");
    let base = mirror(&root, "amd64");
    let (mut first, _) = library(&root, &base);
    let (index, files) = {
        let loaded = first.load("ubuntu-22.04").unwrap();
        (loaded.index.clone(), loaded.files.clone())
    };
    // the index files go: only the parsed forms can answer
    let cache = root.join("cache");
    for entry in fs::read_dir(&cache).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "gz") {
            fs::remove_file(&path).unwrap();
        }
    }
    let (mut second, said) = library(&root, &base);
    let loaded = second.load("ubuntu-22.04").unwrap();
    assert_eq!(loaded.index, index, "the parsed form of the package index equals the index that was parsed");
    assert_eq!(loaded.files, files, "the parsed forms of the contents equal the summaries that were parsed");
    assert_eq!(second.counts, Counts { images: 1, releases: 2, package_forms_read: 1, contents_forms_read: 2, ..Counts::default() });
    assert!(has(&said, "from the parsed form of"), "{:?}", said.borrow());
    // the folder of the indexes is private to the user
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&cache), 0o700);
        for form in forms_in(&cache, "") {
            assert_eq!(mode(&form), 0o600, "{}", form.display());
        }
    }
}

#[test]
fn the_parsed_form_of_a_package_index_reads_back_equal_with_odd_characters_whole() {
    let text = "Package: odd\nVersion: 1\\2\nSection: a\tb\nDepends: x\\y, z | w\nRecommends: r\nProvides: v\\p\n\nPackage: plain\nVersion: 2\nProvides: v\\p, other\n\n";
    let mut index = Index::default();
    index.read(text.as_bytes());
    assert_eq!(index.packages["odd"].section, "a\tb");
    assert_eq!(index.packages["odd"].depends, vec![vec!["x\\y".to_string()], vec!["z".to_string(), "w".to_string()]]);
    let root = root_of("form-index");
    fs::create_dir_all(&root).unwrap();
    let form = root.join("p.form");
    let bytes = write_form(&form, "head", &mut package_lines(&index)).unwrap();
    assert_eq!(bytes, fs::metadata(&form).unwrap().len());
    let mut back = Index::default();
    assert_eq!(read_form(&form, "head", &mut |line| add_package_line(&mut back, line)), Ok(Some(bytes)));
    assert_eq!(back, index);
    assert_eq!(read_form(&root.join("absent.form"), "head", &mut |_| Ok(())), Ok(None));
}

#[test]
fn the_parsed_form_of_a_contents_index_reads_back_equal_with_odd_names_whole() {
    let text = "usr/bin/a,b                  misc/odd\nusr/bin/x\ty                 misc/odd\nusr/bin/back\\slash          misc/odd\nusr/bin/same                 misc/odd,misc/two\nusr/bin/same                 misc/odd\nusr/include/h.h              misc/two\nusr/share/doc/odd/copyright  misc/odd\n";
    let files = apt_index::read_contents_summary(text.as_bytes()).unwrap();
    assert_eq!(files["odd"].programs, vec!["a,b".to_string(), "back\\slash".to_string(), "same".to_string(), "x\ty".to_string()]);
    assert_eq!(files["two"].programs, vec!["same".to_string()]);
    let root = root_of("form-contents");
    fs::create_dir_all(&root).unwrap();
    let form = root.join("c.form");
    let bytes = write_form(&form, "head", &mut contents_lines(&files)).unwrap();
    let mut back = BTreeMap::new();
    assert_eq!(read_form(&form, "head", &mut |line| add_contents_line(&mut back, line)), Ok(Some(bytes)));
    assert_eq!(back, files);
}

/// The damages that a form of a folder can have, each made on the file `form`.
fn damage(form: &Path, kind: &str) {
    let plain = || zstd::stream::decode_all(fs::File::open(form).unwrap()).map(|b| String::from_utf8(b).unwrap()).unwrap();
    match kind {
        "bytes of a text" => fs::write(form, b"a plain text where a frame should be").unwrap(),
        "cut in the middle" => {
            let bytes = fs::read(form).unwrap();
            fs::write(form, &bytes[..bytes.len() / 2]).unwrap();
        }
        "the digests of another index" => {
            let text = plain().replacen(" packages ", " packages x", 1).replacen(" contents ", " contents x", 1);
            fs::write(form, zstd::stream::encode_all(text.as_bytes(), 3).unwrap()).unwrap();
        }
        "a last line with the wrong count" => {
            let text = plain();
            let (body, _) = text.rsplit_once("end ").unwrap();
            fs::write(form, zstd::stream::encode_all(format!("{body}end 9999\n").as_bytes(), 3).unwrap()).unwrap();
        }
        "a line of an unknown kind" => {
            let text = plain().replacen("\nP\t", "\nX\t", 1).replacen("\nC\t", "\nX\t", 1);
            fs::write(form, zstd::stream::encode_all(text.as_bytes(), 3).unwrap()).unwrap();
        }
        other => panic!("{other}"),
    }
}

#[test]
fn a_damaged_parsed_form_is_named_made_again_and_good_for_the_next_run() {
    let kinds = ["bytes of a text", "cut in the middle", "the digests of another index", "a last line with the wrong count", "a line of an unknown kind"];
    for (n, kind) in kinds.iter().enumerate() {
        for which in ["packages-", "contents-"] {
            let root = root_of(&format!("damaged-{n}-{}", which.trim_end_matches('-')));
            let base = mirror(&root, "amd64");
            let (mut first, _) = library(&root, &base);
            let (index, files) = {
                let loaded = first.load("ubuntu-22.04").unwrap();
                (loaded.index.clone(), loaded.files.clone())
            };
            let forms = forms_in(&root.join("cache"), which);
            assert!(!forms.is_empty());
            damage(&forms[0], kind);
            let (mut second, said) = library(&root, &base);
            let loaded = second.load("ubuntu-22.04").unwrap_or_else(|e| panic!("{which} {kind}: {e}"));
            assert_eq!((&loaded.index, &loaded.files), (&index, &files), "{which} {kind}");
            assert_eq!(second.counts.forms_rebuilt, 1, "{which} {kind}");
            let (parsed, read) = if which == "packages-" {
                (second.counts.package_indexes_parsed, second.counts.package_forms_read)
            } else {
                (second.counts.contents_indexes_parsed, second.counts.contents_forms_read)
            };
            let other_forms_read = usize::from(which == "contents-");
            assert_eq!((parsed, read), (1, other_forms_read), "{which} {kind}: the damaged form is read from its index file, the other forms are read as they are");
            assert!(has(&said, "damaged"), "{which} {kind}: {:?}", said.borrow());
            assert!(has(&said, "is made again from the index file"), "{which} {kind}: {:?}", said.borrow());
            // the form that was made again is a good one
            let (mut third, _) = library(&root, &base);
            third.load("ubuntu-22.04").unwrap();
            assert_eq!((third.counts.package_indexes_parsed, third.counts.contents_indexes_parsed, third.counts.forms_rebuilt), (0, 0, 0), "{which} {kind}");
        }
    }
}

#[test]
fn a_library_over_its_limit_says_so_and_every_later_ask_gets_the_same_line() {
    let root = root_of("limit");
    let base = mirror(&root, "amd64");
    let (mut library, _) = library_with(&root, &base, Duration::from_secs(900), Rc::new(|| Duration::from_secs(901)));
    let why = library.load("ubuntu-22.04").err().unwrap();
    assert!(why.contains("the apt step is over its limit of 900 s"), "{why}");
    assert!(why.contains("AZCI_APT_LIMIT=SECONDS sets the limit"), "{why}");
    for label in ["ubuntu-22.04", "ubuntu-24.04"] {
        assert_eq!(library.load(label).err().unwrap(), why);
    }
    assert_eq!(library.counts, Counts::default());
    assert!(!root.join("cache").exists(), "the Release files were left unasked");
}

#[test]
fn a_read_that_would_end_after_the_limit_stops_at_the_first_beat_and_names_its_share() {
    let root = root_of("projection");
    // 150,000 lines of a contents index: a few thousand reads of the file
    let mut seed = 12345u64;
    let mut big = String::new();
    for n in 0..150_000 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        big.push_str(&format!("usr/share/doc/p{}/f{}.txt    misc/p{}\n", n % 500, seed >> 40, n % 500));
    }
    let base = mirror_of(&root, "amd64", &Made { contents: big, cut: false });
    // the clock goes one second with every look at it: the first line of progress comes after five reads of the file
    let ticks = Cell::new(0u64);
    let clock: Rc<dyn Fn() -> Duration> = Rc::new(move || {
        ticks.set(ticks.get() + 1);
        Duration::from_secs(ticks.get())
    });
    let (mut library, said) = library_with(&root, &base, Duration::from_secs(60), clock);
    let why = library.load("ubuntu-22.04").err().unwrap();
    assert!(why.contains("reading Contents-amd64.gz of jammy would end at about"), "{why}");
    assert!(why.contains("past its limit of 60 s"), "{why}");
    assert!(why.contains("AZCI_APT_LIMIT=SECONDS sets the limit"), "{why}");
    assert!(has(&said, "reading Contents-amd64.gz of jammy: "), "{:?}", said.borrow());
    assert_eq!(library.counts.contents_indexes_parsed, 0);
    assert!(forms_in(&root.join("cache"), "contents-").is_empty(), "a form is absent after a read that stopped");
    // and the next ask gets the same line at once
    assert_eq!(library.load("ubuntu-22.04").err().unwrap(), why);
}

#[test]
fn an_index_file_that_stops_in_the_middle_is_an_error_and_its_form_is_absent() {
    let root = root_of("cut");
    let base = mirror_of(&root, "amd64", &Made { cut: true, ..made() });
    let (mut library, _) = library(&root, &base);
    let why = library.load("ubuntu-22.04").err().unwrap();
    assert!(why.contains("main/binary-amd64/Packages.gz of jammy"), "{why}");
    assert!(forms_in(&root.join("cache"), "packages-").is_empty());
    // the image stays failed for the other files of the call, with the same line
    assert_eq!(library.load("ubuntu-22.04").err().unwrap(), why);
    assert_eq!(library.counts.package_indexes_parsed, 0);
}

#[test]
fn an_arm_image_reads_the_indexes_of_arm64_and_an_amd64_image_over_them_is_refused_by_name() {
    let root = root_of("arm");
    let base = mirror(&root, "arm64");
    let (mut arm, _) = library(&root, &base);
    let loaded = arm.load("ubuntu-22.04-arm").unwrap();
    assert_eq!(loaded.index.packages.len(), 5);
    assert_eq!(arm.counts.contents_indexes_parsed, 2);
    // the same mirror read as an amd64 image: its Release files list the indexes of arm64 only
    let (mut x64, _) = library(&root, &base);
    let why = x64.load("ubuntu-22.04").err().unwrap();
    assert_eq!(why, "ubuntu-22.04: no package index");
}

#[test]
fn an_index_file_of_two_gzip_members_is_read_whole_through_the_decoder_of_the_program() {
    let root = root_of("members");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("two.gz");
    let mut bytes = gz("Package: one\nVersion: 1\n\n");
    bytes.extend(gz("Package: two\nVersion: 2\n\n"));
    fs::write(&file, bytes).unwrap();
    let (library, _) = library(&root, "file:///unused");
    let mut index = Index::default();
    library.read_gz(&file, "two.gz", &mut |reader| index.try_read(reader)).unwrap();
    assert!(index.packages.contains_key("one") && index.packages.contains_key("two"));
    let why = library.read_gz(&root.join("missing.gz"), "missing.gz", &mut |_| Ok(())).unwrap_err();
    assert!(matches!(why, Stop::Other(_)), "{why:?}");
}

#[test]
fn the_limit_of_the_apt_step_is_read_from_its_text_and_corrected_with_a_line() {
    assert_eq!(limit_of(None), (900, None));
    assert_eq!(limit_of(Some("  ")), (900, None));
    assert_eq!(limit_of(Some("1800")), (1800, None));
    let (seconds, note) = limit_of(Some("5"));
    assert_eq!(seconds, 10);
    assert!(note.unwrap().contains("AZCI_APT_LIMIT=5 is taken as 10"));
    let (seconds, note) = limit_of(Some("99999999"));
    assert_eq!(seconds, 86_400);
    assert!(note.unwrap().contains("is taken as 86400"));
    let (seconds, note) = limit_of(Some("ten minutes"));
    assert_eq!(seconds, 900);
    assert!(note.unwrap().contains("digits only"));
}

#[test]
fn a_text_with_the_characters_of_the_form_goes_through_escape_and_back() {
    for text in ["", "plain", "a,b|c", "tab\there", "line\nbreak\r", "back\\slash", "\\c as a text", "end"] {
        assert_eq!(unescape(&escape(text)), Ok(text.to_string()), "{text:?}");
        assert!(!escape(text).contains(['\t', '\n', ',', '|']), "{text:?}");
    }
    assert!(unescape("a\\").is_err());
    assert!(unescape("a\\x").is_err());
}

/// The plan of the image over the mirror, and the first package index of it with the bytes it must have.
fn first_index(root: &Path, base: &str) -> (apt_index::IndexRef, Vec<u8>) {
    let image = apt_index::image_of("ubuntu-22.04").unwrap();
    let plan = apt_index::plan_mirror(base, image, &root.join("cache"), 30, &mut |_| {}).unwrap();
    let index = plan.packages[0].clone();
    let address = root.join("mirror/dists").join(&index.dist).join(&index.path);
    assert_eq!(crate::runtime::sha256(&address).unwrap(), index.digest);
    (index, fs::read(address).unwrap())
}

#[test]
fn a_file_with_another_digest_at_its_address_is_replaced_by_the_copy_under_the_name_of_its_digest() {
    let root = root_of("by-hash");
    let base = mirror(&root, "amd64");
    let (index, bytes) = first_index(&root, &base);
    let address = root.join("mirror/dists").join(&index.dist).join(&index.path);
    let copy = address.parent().unwrap().join("by-hash/SHA256").join(&index.digest);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(&copy, &bytes).unwrap();
    fs::write(&address, gz("Package: other\nVersion: 1\n")).unwrap();
    let said = RefCell::new(Vec::new());
    let file = apt_index::fetch_index(&index, &root.join("cache"), 30, &mut |line| said.borrow_mut().push(line)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(said.borrow().len(), 1, "{:?}", said.borrow());
    assert!(said.borrow()[0].contains("the copy under the name of the digest is read"), "{:?}", said.borrow());
    let again = apt_index::fetch_index(&index, &root.join("cache"), 30, &mut |_| panic!("a file with the digest of the Release file is kept")).unwrap();
    assert_eq!(again, file);
}

#[test]
fn a_file_with_another_digest_and_a_copy_that_is_missing_is_an_error_with_both_addresses() {
    let root = root_of("by-hash-missing");
    let base = mirror(&root, "amd64");
    let (index, _) = first_index(&root, &base);
    let address = root.join("mirror/dists").join(&index.dist).join(&index.path);
    fs::write(&address, gz("Package: other\nVersion: 1\n")).unwrap();
    let said = RefCell::new(Vec::new());
    let why = apt_index::fetch_index(&index, &root.join("cache"), 30, &mut |line| said.borrow_mut().push(line)).unwrap_err();
    assert!(why.contains("the digest is") && why.contains(&format!("the Release file says {}", index.digest)), "{why}");
    assert!(why.contains("by-hash/SHA256/") && why.contains("(os error 2)"), "{why}");
    assert_eq!(said.borrow().len(), 1, "{:?}", said.borrow());
    let kept = root.join("cache").join(format!("{}.gz", index.digest));
    assert_eq!(fs::metadata(&kept).map(|m| m.len()).unwrap_or(0), 0, "a file with the wrong digest is emptied");
}

#[test]
fn a_download_that_fails_for_another_reason_ends_after_one_try_with_its_own_error() {
    let root = root_of("by-hash-other");
    let base = mirror(&root, "amd64");
    let (index, _) = first_index(&root, &base);
    let address = root.join("mirror/dists").join(&index.dist).join(&index.path);
    fs::remove_file(&address).unwrap();
    let why = apt_index::fetch_index(&index, &root.join("cache"), 30, &mut |line| panic!("a line was said: {line}")).unwrap_err();
    assert!(why.ends_with("(os error 2)") && !why.contains("by-hash/SHA256/"), "{why}");
}

#[test]
fn the_rules_that_make_a_form_have_a_revision_that_goes_with_their_output() {
    // when a line below changes, the rules of the form changed: PARSER_REVISION goes up by one and the lines are written anew
    let mut index = Index::default();
    index.read("Package: a\nVersion: 1\nSource: s\nSection: x\nDepends: b (>= 1), c | d\nRecommends: e\nProvides: v\n\n".as_bytes());
    let lines: Vec<String> = package_lines(&index).collect();
    assert_eq!(lines, ["P\ta\t1\ts\tx\tb,c|d\te\tv", "V\tv\ta"], "revision {PARSER_REVISION}");
    let contents = "usr/bin/tool utils/pkg\nusr/lib/x86_64-linux-gnu/libz.so.1 libs/pkg\nusr/lib/x86_64-linux-gnu/libz.a libs/pkg\nusr/lib/x86_64-linux-gnu/libz.so libs/pkg\nusr/include/z.h libs/pkg\nusr/share/doc/pkg/readme libs/pkg\nusr/share/pkg/data.bin libs/pkg\nopt/pkg/file libs/pkg\n";
    let files = apt_index::read_contents_summary(contents.as_bytes()).unwrap();
    let lines: Vec<String> = contents_lines(&files).collect();
    assert_eq!(lines, ["C\tpkg\t1\t1\t1\t1\t1\t1\t1\ttool"], "revision {PARSER_REVISION}");
    assert_eq!(PARSER_REVISION, 1);
}

#[test]
fn a_form_of_another_revision_is_made_again_from_the_index_file() {
    let root = root_of("revision");
    fs::create_dir_all(&root).unwrap();
    let form = root.join("p.form");
    let old = format!("{FORM_MARK} parser {} packages abc", PARSER_REVISION + 1);
    write_form(&form, &old, &mut std::iter::once("V\tv\ta".to_string())).unwrap();
    let now = format!("{FORM_MARK} parser {PARSER_REVISION} packages abc");
    let why = read_form(&form, &now, &mut |_| Ok(())).unwrap_err();
    assert!(why.contains("the first line is"), "{why}");
}

#[test]
fn an_image_that_is_loaded_answers_after_the_limit_tripped_on_another_image() {
    let root = root_of("after-limit");
    let base = mirror(&root, "amd64");
    let clock = Rc::new(std::cell::Cell::new(Duration::ZERO));
    let seen = clock.clone();
    let (mut library, _) = library_with(&root, &base, Duration::from_secs(900), Rc::new(move || seen.get()));
    library.load("ubuntu-22.04").unwrap();
    clock.set(Duration::from_secs(901));
    let why = library.load("ubuntu-24.04").err().unwrap();
    assert!(why.contains("the apt step is over its limit of 900 s"), "{why}");
    assert!(library.load("ubuntu-22.04").is_ok(), "the image that was read keeps its answer");
    assert_eq!(library.load("ubuntu-24.04").err().unwrap(), why);
}

/// Sets the time of the last change of a file to `seconds` ago.
fn age(path: &Path, seconds: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(seconds)).unwrap();
}

#[test]
fn a_mirror_that_changes_its_indexes_between_two_calls_leaves_one_set_of_forms_in_the_folder() {
    let root = root_of("mirror-change");
    let base = mirror(&root, "amd64");
    let cache = root.join("cache");
    let (mut first, _) = library(&root, &base);
    first.load("ubuntu-22.04").unwrap();
    let before: Vec<PathBuf> = forms_in(&cache, "contents-");
    assert_eq!(before.len(), 2, "one contents form for each pocket");
    // the mirror serves another contents file for the main pocket; the forms and index files of the first call grow old
    let changed = Made { contents: format!("{CONTENTS_RELEASE}usr/bin/extra                             utils/extra\n"), cut: false };
    mirror_of(&root, "amd64", &changed);
    for entry in fs::read_dir(&cache).unwrap().flatten() {
        age(&entry.path(), 2 * STALE_SECONDS);
    }
    fs::write(cache.join("killed.1.part"), "half").unwrap();
    age(&cache.join("killed.1.part"), 2 * STALE_SECONDS);
    fs::write(cache.join("running.2.part"), "half").unwrap();
    let (mut second, _) = library(&root, &base);
    let loaded = second.load("ubuntu-22.04").unwrap();
    assert!(loaded.files.contains_key("extra"), "the new contents are read");
    assert_eq!(second.counts.contents_indexes_parsed, 1, "only the file that changed is parsed again");
    let after = forms_in(&cache, "contents-");
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(before.iter().filter(|f| after.contains(f)).count(), 1, "the form of the updates pocket is the same file");
    let gz = fs::read_dir(&cache).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".gz")).count();
    assert_eq!(gz, 5, "one set: two package files, the empty universe file that both pockets share, two contents files");
    assert!(!cache.join("killed.1.part").exists(), "a part file of an hour ago goes");
    assert!(cache.join("running.2.part").exists(), "a part file that is young stays");
    assert!(cache.join("current-ubuntu-22.04").is_file());
}

#[test]
fn two_threads_that_write_one_form_each_write_a_file_of_their_own() {
    let root = root_of("form-threads");
    fs::create_dir_all(&root).unwrap();
    let form = root.join("p.form");
    std::thread::scope(|scope| {
        for turn in 0..2 {
            let form = &form;
            scope.spawn(move || {
                for round in 0..30 {
                    let lines: Vec<String> = (0..200).map(|n| format!("V\tv{turn}-{round}-{n}\ta")).collect();
                    write_form(form, "head", &mut lines.into_iter()).unwrap();
                }
            });
        }
    });
    let mut index = Index::default();
    assert!(read_form(&form, "head", &mut |line| add_package_line(&mut index, line)).unwrap().is_some());
    assert_eq!(index.provides.len(), 200, "the form is one of the writes, whole");
    let parts = fs::read_dir(&root).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count();
    assert_eq!(parts, 0);
}
