use super::*;

/// A folder of the tests, new for each test.
fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("createrepo-test").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

#[test]
fn the_pinned_version_is_the_one_that_is_printed() {
    let manifest = include_str!("../Cargo.toml");
    assert!(manifest.contains(&format!("rpmrepo_metadata = {{ version = \"={RPMREPO_VERSION}\"")), "{manifest}");
    assert!(version_line().contains("rpmrepo_metadata 0.9.1"));
    assert_eq!(run(&strings(&["--version"])), Ok(version_line()));
    assert!(run(&[]).unwrap().starts_with("usage: createrepo_c"));
    assert!(run(&strings(&["--help"])).unwrap().contains("DIR/repodata"));
}

#[test]
fn the_arguments_of_the_repository_job_are_taken() {
    let asked = parse(&strings(&["/site/ui/rpm"])).unwrap();
    assert_eq!(asked.dir.as_deref(), Some("/site/ui/rpm"));
    assert!(matches!(asked.compression, CompressionType::Zstd) && !asked.quiet && !asked.simple_names);
    let asked = parse(&strings(&["-q", "--general-compress-type", "gz", "--simple-md-filenames", "repo"])).unwrap();
    assert!(matches!(asked.compression, CompressionType::Gzip) && asked.quiet && asked.simple_names);
    assert!(matches!(parse(&strings(&["--general-compress-type=xz", "d"])).unwrap().compression, CompressionType::Xz));
    assert!(matches!(parse(&strings(&["--general-compress-type", "bz2", "d"])).unwrap().compression, CompressionType::Bz2));
    assert!(parse(&strings(&["--general-compress-type", "lz4", "d"])).unwrap_err().contains("gz, bz2, xz and zstd"));
    assert!(parse(&strings(&["--general-compress-type"])).unwrap_err().contains("takes a value"));
    assert!(parse(&strings(&["--update", "d"])).unwrap_err().contains("--update"));
    // a database is not written, so the option that asks for one is named and --no-database is taken
    let why = parse(&strings(&["--database", "d"])).unwrap_err();
    assert!(why.contains("--database") && why.contains("writes no database"), "{why}");
    assert_eq!(parse(&strings(&["--no-database", "d"])).unwrap().dir.as_deref(), Some("d"));
    assert!(parse(&strings(&["a", "b"])).unwrap_err().contains("one folder at a time"));
}

#[test]
fn the_rpm_files_below_a_folder_are_found_in_order_and_the_repodata_is_left_out() {
    let dir = folder("find");
    for path in ["b.rpm", "a.rpm", "sub/c.rpm", "sub/deeper/d.rpm", "repodata/old.rpm", "notes.txt", "sub/e.rpm.sig"] {
        let file = dir.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"x").unwrap();
    }
    let found: Vec<String> = find_rpms(&dir, MAX_RPMS).unwrap().iter().map(|p| href_of(&dir, p)).collect();
    assert_eq!(found, ["a.rpm", "b.rpm", "sub/c.rpm", "sub/deeper/d.rpm"]);
}

#[test]
fn a_folder_with_no_rpm_file_and_a_path_that_is_no_folder_name_the_problem() {
    let dir = folder("empty");
    let why = run(&[dir.display().to_string()]).unwrap_err();
    assert!(why.contains("no .rpm file below"), "{why}");
    let why = run(&strings(&["/this/folder/is/missing"])).unwrap_err();
    assert!(why.contains("is not a folder"), "{why}");
    // a file that is called .rpm and holds no package is named
    fs::write(dir.join("broken.rpm"), b"not an rpm").unwrap();
    let why = run(&[dir.display().to_string()]).unwrap_err();
    assert!(why.contains("broken.rpm"), "{why}");
    assert!(!dir.join("repodata").join("repomd.xml").exists());
}

#[test]
fn the_metadata_of_an_earlier_run_is_removed_and_a_comps_file_stays() {
    let dir = folder("clear");
    let repodata = dir.join("repodata");
    fs::create_dir_all(&repodata).unwrap();
    for name in ["repomd.xml", "abc-primary.xml.zst", "abc-filelists.xml.gz", "def-other.xml.xz", "primary.xml.gz", "comps.xml", "repomd.xml.asc"] {
        fs::write(repodata.join(name), b"old").unwrap();
    }
    clear_old_metadata(&repodata).unwrap();
    let mut left: Vec<String> = fs::read_dir(&repodata).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["comps.xml"]);
}

#[test]
fn a_relative_path_is_joined_to_the_working_folder_that_bash_sets() {
    use std::ffi::OsStr;
    assert_eq!(join_pwd("repo", Some(OsStr::new("/w"))), PathBuf::from("/w/repo"));
    assert_eq!(join_pwd("/abs/repo", Some(OsStr::new("/w"))), PathBuf::from("/abs/repo"));
    assert_eq!(join_pwd("repo", None), PathBuf::from("repo"));
    assert_eq!(join_pwd("repo", Some(OsStr::new("relative"))), PathBuf::from("repo"));
    // this build is not WASI: the path stays as it is
    assert_eq!(open_path("repo"), PathBuf::from("repo"));
}

/// An rpm file of the tests, made by the rpm crate: one noarch package with one file, no payload compression.
fn write_rpm(path: &Path, name: &str, version: &str) {
    let mut builder = rpm::PackageBuilder::new(name, version, "MIT", "noarch", &format!("the package {name} of a test"));
    builder
        .using_config(rpm::BuildConfig::default().compression(rpm::CompressionType::None))
        .with_file_contents(format!("{name} {version}\n").into_bytes(), rpm::FileOptions::new(format!("/usr/share/{name}/version.txt")))
        .unwrap();
    let package = builder.build().unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    package.write_file(path).unwrap();
}

fn names_of(dir: &Path) -> Vec<(String, String)> {
    let reader = rpmrepo_metadata::RepositoryReader::new_from_directory(dir).unwrap();
    let mut found: Vec<(String, String)> = reader
        .iter_packages()
        .unwrap()
        .map(|p| {
            let p = p.unwrap();
            (p.nevra().to_string(), p.location_href().to_string())
        })
        .collect();
    found.sort();
    found
}

fn repodata_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir.join("repodata")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn the_repodata_of_two_rpm_files_names_both_with_their_place_in_the_folder() {
    let dir = folder("two-rpms");
    write_rpm(&dir.join("hello-1.0-1.noarch.rpm"), "hello", "1.0");
    write_rpm(&dir.join("Packages/world-2.1-1.noarch.rpm"), "world", "2.1");
    let said = run(&[dir.display().to_string()]).unwrap();
    assert!(said.starts_with("createrepo_c: 2 packages written to "), "{said}");
    // the files are named by their sha256, as createrepo_c names them, and repomd.xml lists the same names
    let names = repodata_names(&dir);
    assert_eq!(names.len(), 4, "{names:?}");
    let repomd = fs::read_to_string(dir.join("repodata/repomd.xml")).unwrap();
    for kind in ["filelists", "other", "primary"] {
        let name = names.iter().find(|n| n.ends_with(&format!("-{kind}.xml.zst"))).unwrap_or_else(|| panic!("{kind}: {names:?}"));
        let sum = name.split('-').next().unwrap();
        assert!(sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
        assert!(repomd.contains(&format!("<checksum type=\"sha256\">{sum}</checksum>")), "{repomd}");
        assert!(repomd.contains(&format!("href=\"repodata/{name}\"")), "{repomd}");
    }
    assert!(names.contains(&"repomd.xml".to_string()) && !repomd.contains("repodata/primary.xml.zst"), "{names:?}");
    let found = names_of(&dir);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].0.contains("hello") && found[0].1 == "hello-1.0-1.noarch.rpm", "{found:?}");
    assert!(found[1].0.contains("world") && found[1].1 == "Packages/world-2.1-1.noarch.rpm", "{found:?}");
    assert!(fs::read_to_string(dir.join("repodata/repomd.xml")).unwrap().contains("<data type=\"primary\">"));
}

#[test]
fn a_second_run_replaces_the_metadata_and_the_compression_can_be_named() {
    let dir = folder("second-run");
    write_rpm(&dir.join("hello-1.0-1.noarch.rpm"), "hello", "1.0");
    run(&[dir.display().to_string()]).unwrap();
    write_rpm(&dir.join("world-2.1-1.noarch.rpm"), "world", "2.1");
    assert_eq!(run(&strings(&["-q", "--general-compress-type", "gz", &dir.display().to_string()])), Ok(String::new()));
    let names = repodata_names(&dir);
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names.iter().all(|n| n == "repomd.xml" || (n.ends_with(".xml.gz") && n.len() > 70)), "{names:?}");
    assert_eq!(names_of(&dir).len(), 2);
    run(&strings(&["--simple-md-filenames", "--general-compress-type", "xz", &dir.display().to_string()])).unwrap();
    let names = repodata_names(&dir);
    assert_eq!(names, ["filelists.xml.xz", "other.xml.xz", "primary.xml.xz", "repomd.xml"]);
    // with the flag the bare names are listed in repomd.xml, and the reader follows them
    let repomd = fs::read_to_string(dir.join("repodata/repomd.xml")).unwrap();
    assert!(repomd.contains("href=\"repodata/primary.xml.xz\""), "{repomd}");
    assert_eq!(names_of(&dir).len(), 2);
    // the run that omits the flag after it replaces the bare names by the named ones
    run(&strings(&["--general-compress-type", "xz", &dir.display().to_string()])).unwrap();
    let names = repodata_names(&dir);
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names.iter().all(|n| n == "repomd.xml" || n.len() > 64), "{names:?}");
}

#[test]
fn the_names_in_repomd_get_the_checksum_in_front_and_a_second_pass_changes_nothing() {
    let sum = |c: char| c.to_string().repeat(64);
    let block = |kind: &str, c: char, name: &str| {
        format!(
            "  <data type=\"{kind}\">\n    <checksum type=\"sha256\">{}</checksum>\n    <open-checksum type=\"sha256\">{}</open-checksum>\n    <location href=\"repodata/{name}\"/>\n    <timestamp>1</timestamp>\n  </data>\n",
            sum(c),
            sum('f')
        )
    };
    let repomd = format!(
        "<?xml version=\"1.0\"?>\n<repomd>\n  <revision>1</revision>\n{}{}{}</repomd>\n",
        block("primary", 'a', "primary.xml.zst"),
        block("filelists", 'b', "filelists.xml.zst"),
        block("other", 'c', "other.xml.zst")
    );
    let (text, renames) = prefix_with_checksums(&repomd).unwrap();
    let expected = [("primary.xml.zst", 'a'), ("filelists.xml.zst", 'b'), ("other.xml.zst", 'c')];
    for (name, c) in expected {
        assert!(text.contains(&format!("<location href=\"repodata/{}-{name}\"/>", sum(c))), "{text}");
        assert!(renames.contains(&(name.to_string(), format!("{}-{name}", sum(c)))), "{renames:?}");
    }
    // the text around the locations is as it was: the open-checksum is the one of the file content, not of the name
    assert!(text.contains(&format!("<open-checksum type=\"sha256\">{}</open-checksum>", sum('f'))) && text.starts_with("<?xml"), "{text}");
    assert_eq!(text.len(), repomd.len() + 3 * 65);
    let (again, renames) = prefix_with_checksums(&text).unwrap();
    assert_eq!(again, text);
    assert!(renames.iter().all(|(old, new)| old == new), "{renames:?}");
    // a block that lacks a sha256 checksum and a block that lacks a location are named
    let no_sum = repomd.replace("type=\"sha256\">aaaa", "type=\"md5\">aaaa");
    assert!(prefix_with_checksums(&no_sum).unwrap_err().contains("without a sha256 checksum"));
    let no_location = repomd.replace("<location href", "<place href");
    assert!(prefix_with_checksums(&no_location).unwrap_err().contains("without a location"));
}

#[test]
fn more_rpm_files_than_the_limit_are_refused_and_the_limit_itself_is_taken() {
    let dir = folder("count");
    for name in ["a.rpm", "b.rpm", "c.rpm"] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    assert_eq!(find_rpms(&dir, 3).unwrap().len(), 3);
    let why = find_rpms(&dir, 2).unwrap_err();
    assert!(why.contains("more than 2 .rpm files") && why.contains("the limit of this tool"), "{why}");
    assert_eq!(MAX_RPMS, 100_000);
}

/// The bytes of a file that starts like an rpm: the lead, a signature header of `sig` entries and `sig_data` bytes (with
/// the padding), and a main header of `main` entries and `main_data` bytes named in the intro; the file holds only `body` bytes
/// after the intros, so a large number in an intro names more than the file has.
fn fake_rpm(sig: (u32, u32), main: Option<(u32, u32)>, body: usize) -> Vec<u8> {
    let mut bytes = vec![0xed, 0xab, 0xee, 0xdb];
    bytes.resize(96, 0);
    let intro = |entries: u32, data: u32| {
        let mut intro = vec![0x8e, 0xad, 0xe8, 0x01, 0, 0, 0, 0];
        intro.extend(entries.to_be_bytes());
        intro.extend(data.to_be_bytes());
        intro
    };
    bytes.extend(intro(sig.0, sig.1));
    if sig.0 == 0 {
        bytes.resize(96 + 16 + sig.1 as usize, 0);
        let padded = bytes.len().div_ceil(8) * 8;
        bytes.resize(padded, 0);
    }
    if let Some((entries, data)) = main {
        bytes.extend(intro(entries, data));
    }
    bytes.resize(bytes.len() + body, 0);
    bytes
}

#[test]
fn a_header_that_names_more_than_the_file_has_is_refused_before_the_rpm_is_read() {
    let dir = folder("headers");
    let check = |name: &str, bytes: Vec<u8>| {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        check_rpm_headers(&path)
    };
    // 2 billion entries and 4 billion data bytes in the signature header: the rpm crate would make a buffer of that size
    let why = check("huge-signature.rpm", fake_rpm((0x7fff_ffff, 0xffff_fff0), None, 64)).unwrap_err();
    assert!(why.contains("huge-signature.rpm") && why.contains("the signature header names") && why.contains("cut or damaged"), "{why}");
    // a good signature header and a main header that is longer than the rest of the file
    let why = check("huge-main.rpm", fake_rpm((0, 0), Some((0x1000_0000, 0xffff_ff00)), 64)).unwrap_err();
    assert!(why.contains("the main header names") && why.contains("cut or damaged"), "{why}");
    // headers that fit are taken, also with data in the signature header and the padding after it
    assert_eq!(check("fits.rpm", fake_rpm((0, 13), Some((1, 4)), 16 + 4)), Ok(()));
    // a file that is too short, and files that do not start like an rpm
    assert!(check("short.rpm", vec![0xed, 0xab, 0xee, 0xdb, 0, 0]).unwrap_err().contains("too few for an rpm package"));
    let mut wrong_lead = fake_rpm((0, 0), Some((0, 0)), 0);
    wrong_lead[0] = 0;
    assert!(check("wrong-lead.rpm", wrong_lead).unwrap_err().contains("rpm magic"));
    let mut wrong_header = fake_rpm((0, 0), Some((0, 0)), 0);
    wrong_header[96] = 0;
    assert!(check("wrong-header.rpm", wrong_header).unwrap_err().contains("header magic"));
    // a package that the rpm crate wrote is taken
    write_rpm(&dir.join("real.rpm"), "real", "1.0");
    assert_eq!(check_rpm_headers(&dir.join("real.rpm")), Ok(()));
    // a run over a folder with such a file names the file and writes no repodata
    let bad = folder("headers-run");
    fs::write(bad.join("huge.rpm"), fake_rpm((0x7fff_ffff, 0xffff_fff0), None, 64)).unwrap();
    let why = run(&[bad.display().to_string()]).unwrap_err();
    assert!(why.contains("huge.rpm") && why.contains("cut or damaged"), "{why}");
    assert!(!bad.join("repodata").exists());
}
