use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-dircache-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn put(root: &Path, name: &str, text: &str) {
    let file = root.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn expand_with(text: &str, root: &Path) -> String {
    listing(root).expand(text)
}

fn listing(root: &Path) -> Listing {
    Listing::new(root).read_by(&Ok(Worker::locked()))
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

#[test]
fn the_digest_is_sha256_in_hex() {
    assert_eq!(hex_of(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(hex_of(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn hash_files_reads_the_files_that_match_in_the_order_of_their_names() {
    let root = scratch("hash");
    put(&root, "Cargo.lock", "one");
    put(&root, "sub/Cargo.lock", "two");
    put(&root, "sub/other.txt", "three");
    put(&root, "target/Cargo.lock", "build output");
    put(&root, "node_modules/x/Cargo.lock", "a package");
    let top = listing(&root).hash_files(&words(&["Cargo.lock"])).unwrap();
    let all = listing(&root).hash_files(&words(&["**/Cargo.lock"])).unwrap();
    assert_eq!(top.len(), 64);
    assert_ne!(top, all, "`**/` reaches the folders below, and the top folder too");
    assert_eq!(all, listing(&root).hash_files(&words(&["sub/Cargo.lock", "Cargo.lock"])).unwrap(), "the same files in the same order, whatever the order of the patterns");
    assert_eq!(listing(&root).hash_files(&words(&["*.lock"])).unwrap(), all, "`*` is any text, a slash too");
    assert_eq!(listing(&root).hash_files(&words(&["none.lock"])).unwrap(), "", "no file, no digest");
    // a change in a file or in a name changes the digest
    put(&root, "sub/Cargo.lock", "two!");
    assert_ne!(listing(&root).hash_files(&words(&["**/Cargo.lock"])).unwrap(), all);
}

#[test]
fn two_stars_and_a_slash_are_any_number_of_folders_and_a_long_pattern_matches_too() {
    for (pattern, name, fits) in [
        ("libs/**/Cargo.toml", "libs/Cargo.toml", true),
        ("libs/**/Cargo.toml", "libs/a/b/Cargo.toml", true),
        ("libs/**/Cargo.toml", "libs/a/xCargo.toml", false),
        ("libs/**/Cargo.toml", "Cargo.toml", false),
        ("a/**/b", "a/b/c/b", true),
        ("a/**/b/**/c", "a/b/b/x/c", true),
        ("a/**/b/**/c", "a/c", false),
        ("**/**/x", "x", true),
        ("*/**/x", "a/x", true),
        ("*/**/x", "x", false),
        ("a**/x", "ab/x", true),
        ("a**/x", "ax", false),
        ("src/**", "src/a/b", true),
    ] {
        assert_eq!(matches_pattern(pattern, name), fits, "{pattern} and {name}");
    }
    let long = "deep/".repeat(200) + "Cargo.lock";
    assert!(matches_pattern(&long, &long) && matches_pattern(&("**/".repeat(50_000) + "x"), "a/x"));
    // it ends: one wildcard is tried again and not all of them
    assert!(!matches_pattern(&("**/a*".repeat(50_000) + "b"), &"a/".repeat(2_000)));
}

/// A run of wildcards is one of them, and what the pattern matches stays the same.
#[test]
fn a_run_of_wildcards_is_one_and_matches_the_same_names() {
    for (pattern, short) in [
        ("*".repeat(20_000).as_str(), "*"),
        ("a/****", "a/*"),
        ("**/**/**/b", "**/b"),
        ("a/**/**/***/b", "a/**/*/b"),
        ("***/b", "*/b"),
        ("a**/b", "a*/b"),
        ("**/*", "**/*"),
        ("ä**/ö***", "ä*/ö*"),
        ("web/Cargo.lock", "web/Cargo.lock"),
        ("", ""),
    ] {
        assert_eq!(shortened(pattern), short, "{pattern}");
        for name in ["b", "a", "a/b", "a/x/b", "a/x/y/b", "ab/b", "x/b", "/b", "a/", "ä/ö", "äa/öb", "web/Cargo.lock"] {
            assert_eq!(matches_pattern(short, name), matches_pattern(pattern, name), "{pattern} and {name}");
        }
    }
}

/// A stranger writes the workflow. RED when each star of his pattern is held against each of his files.
#[test]
fn patterns_longer_than_an_expression_of_github_give_no_digest() {
    let root = scratch("long-pattern");
    put(&root, "Cargo.lock", "one");
    let short = listing(&root).hash_files(&words(&["*"])).unwrap();
    assert_eq!(listing(&root).hash_files(&words(&["*".repeat(20_000).as_str()])).unwrap(), short);
    let many = vec!["a"; 15_000];
    for patterns in [words(&["*".repeat(30_000).as_str()]), words(&many)] {
        let why = listing(&root).hash_files(&patterns).unwrap_err();
        assert!(why.contains("at most 21000"), "{why}");
        assert!(why.chars().count() < 1_000, "the summary of a run cuts the reason off: {} letters", why.chars().count());
    }
}

#[test]
fn hash_files_in_a_key_is_put_in_and_the_rest_of_the_text_stays() {
    let root = scratch("expand");
    put(&root, "Cargo.lock", "one");
    let digest = listing(&root).hash_files(&words(&["**/Cargo.lock"])).unwrap();
    assert_eq!(expand_with("deps-${{ hashFiles('**/Cargo.lock') }}-x", &root), format!("deps-{digest}-x"));
    assert_eq!(expand_with("${{hashFiles(\"**/Cargo.lock\", 'none')}}", &root), digest);
    assert_eq!(expand_with("a-${{ runner.os }}-b", &root), "a-${{ runner.os }}-b");
    assert_eq!(expand_with("open ${{ hashFiles('x'", &root), "open ${{ hashFiles('x'");
    assert_eq!(expand_with("plain", &root), "plain");
}

#[test]
fn a_key_that_was_saved_is_found_exactly_and_by_a_restore_key() {
    let work = scratch("lookup-work");
    let kept = scratch("lookup-cache");
    let cache = DirCache { root: kept.to_path_buf() };
    put(&work, "deps/a.txt", "hello");
    let paths = words(&["deps"]);
    assert_eq!(cache.lookup("deps-1", &words(&["deps-"]), &paths), Hit::Miss);
    assert_eq!(cache.save(&Ok(Worker::locked()), "deps-1", &paths, &work, 1 << 20), Ok(Saved::Stored(5)));
    assert_eq!(cache.lookup("deps-1", &[], &paths), Hit::Exact);
    assert_eq!(cache.lookup("deps-2", &words(&["deps-"]), &paths), Hit::Prefix("deps-1".to_string()));
    assert_eq!(cache.lookup("deps-2", &words(&["other-", "deps-"]), &paths), Hit::Prefix("deps-1".to_string()), "the restore keys are tried in turn");
    assert_eq!(cache.lookup("deps-2", &words(&["other-"]), &paths), Hit::Miss);
    assert_eq!(cache.lookup("deps-2", &[], &paths), Hit::Miss, "a key alone is not a prefix of another key");
    assert_eq!(cache.lookup("deps-1", &words(&["deps-"]), &words(&["elsewhere"])), Hit::Miss, "the paths are part of what an entry is");
}

#[test]
fn the_newest_entry_of_a_restore_key_wins() {
    let work = scratch("newest-work");
    let kept = scratch("newest-cache");
    let cache = DirCache { root: kept.to_path_buf() };
    put(&work, "d/f", "1");
    let paths = words(&["d"]);
    cache.save(&Ok(Worker::locked()), "k-a", &paths, &work, 1 << 20).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    cache.save(&Ok(Worker::locked()), "k-b", &paths, &work, 1 << 20).unwrap();
    assert_eq!(cache.lookup("k-c", &words(&["k-"]), &paths), Hit::Prefix("k-b".to_string()));
    // a restore of the older one makes it the newest
    std::thread::sleep(std::time::Duration::from_millis(30));
    let into = scratch("newest-into");
    cache.restore(&Ok(Worker::locked()), "k-a", &paths, &into).unwrap();
    assert_eq!(cache.lookup("k-c", &words(&["k-"]), &paths), Hit::Prefix("k-a".to_string()));
}

#[test]
fn an_entry_is_put_back_as_it_was_saved() {
    let work = scratch("back-work");
    let kept = scratch("back-cache");
    let cache = DirCache { root: kept.to_path_buf() };
    put(&work, "deps/a.txt", "hello");
    put(&work, "deps/inner/b.txt", "world!");
    put(&work, "single.bin", "xyz");
    let paths = words(&["deps", "single.bin"]);
    assert_eq!(cache.save(&Ok(Worker::locked()), "k", &paths, &work, 1 << 20), Ok(Saved::Stored(14)));
    let into = scratch("back-into");
    assert_eq!(cache.restore(&Ok(Worker::locked()), "k", &paths, &into), Ok(14));
    assert_eq!(fs::read_to_string(into.join("deps/a.txt")).unwrap(), "hello");
    assert_eq!(fs::read_to_string(into.join("deps/inner/b.txt")).unwrap(), "world!");
    assert_eq!(fs::read_to_string(into.join("single.bin")).unwrap(), "xyz");
}

#[cfg(unix)]
#[test]
fn a_link_is_kept_as_a_link() {
    let work = scratch("link-work");
    let kept = scratch("link-cache");
    let cache = DirCache { root: kept.to_path_buf() };
    put(&work, "d/real", "data");
    std::os::unix::fs::symlink("real", work.join("d/link")).unwrap();
    cache.save(&Ok(Worker::locked()), "k", &words(&["d"]), &work, 1 << 20).unwrap();
    let into = scratch("link-into");
    cache.restore(&Ok(Worker::locked()), "k", &words(&["d"]), &into).unwrap();
    assert_eq!(fs::read_link(into.join("d/link")).unwrap(), Path::new("real"));
}

#[test]
fn a_key_is_saved_once_and_only_what_is_there_and_not_too_big() {
    let work = scratch("save-work");
    let kept = scratch("save-cache");
    let cache = DirCache { root: kept.to_path_buf() };
    put(&work, "a/f", "12345");
    let paths = words(&["a"]);
    assert_eq!(cache.save(&Ok(Worker::locked()), "k", &words(&["missing"]), &work, 100), Ok(Saved::Absent));
    assert_eq!(cache.save(&Ok(Worker::locked()), "k", &paths, &work, 4), Ok(Saved::TooBig(5)));
    assert_eq!(cache.lookup("k", &[], &paths), Hit::Miss, "an entry that was refused is not there");
    assert_eq!(cache.save(&Ok(Worker::locked()), "k", &paths, &work, 100), Ok(Saved::Stored(5)));
    put(&work, "a/f", "changed");
    assert_eq!(cache.save(&Ok(Worker::locked()), "k", &paths, &work, 100), Ok(Saved::Exists), "a key that has an entry is not saved again");
    let into = scratch("save-into");
    cache.restore(&Ok(Worker::locked()), "k", &paths, &into).unwrap();
    assert_eq!(fs::read_to_string(into.join("a/f")).unwrap(), "12345");
    // one path that is there is enough
    assert_eq!(cache.save(&Ok(Worker::locked()), "k2", &words(&["a", "missing"]), &work, 100), Ok(Saved::Stored(7)));
    let leftovers: Vec<String> = fs::read_dir(&cache.root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(".tmp")).collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn the_entries_used_longest_ago_go_first_when_the_folder_is_too_large() {
    let (node, work) = (scratch("trim-node"), scratch("trim-work"));
    let shelf = Shelf::of(&node, None, "r", &KeptFor::Main);
    put(&work, "a/f", "1234567890");
    let paths = words(&["a"]);
    for key in ["k-old", "k-mid", "k-new"] {
        shelf.save(&Ok(Worker::locked()), key, &paths, &work, 1 << 20).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert_eq!(shelf.trim(u64::MAX), 0);
    let one = size_of(&(DirCache { root: shelf.own.clone() }).entry("k-new"));
    assert_eq!(shelf.trim(one * 2), 1);
    let found = ["k-old", "k-mid", "k-new"].map(|key| shelf.lookup(key, &[], &paths).0);
    assert_eq!(found, [Hit::Miss, Hit::Exact, Hit::Exact]);
}

#[test]
fn a_listing_works_out_a_digest_once() {
    let root = scratch("memo");
    put(&root, "Cargo.lock", "one");
    let once = listing(&root);
    let first = once.hash_files(&words(&["Cargo.lock"])).unwrap();
    put(&root, "Cargo.lock", "two");
    assert_eq!(once.hash_files(&words(&["Cargo.lock"])).unwrap(), first, "the same patterns are not read again");
    assert_ne!(listing(&root).hash_files(&words(&["Cargo.lock"])).unwrap(), first);
    assert_eq!(once.root(), root.as_path());
}

#[test]
fn a_long_key_is_shortened_for_a_job_line() {
    assert_eq!(short_key("deps-1"), "deps-1");
    assert_eq!(short_key(&"k".repeat(24)), "k".repeat(24));
    assert_eq!(short_key(&"k".repeat(25)), format!("{}...", "k".repeat(24)));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_work_folder_leads_neither_a_restore_nor_a_save_out_of_it() {
    let (work, kept, outside) = (scratch("way-work"), scratch("way-cache"), scratch("way-outside"));
    let cache = DirCache { root: kept.to_path_buf() };
    put(&work, "s/deps/id", "mine");
    let paths = words(&["s/deps"]);
    assert_eq!(cache.save(&Ok(Worker::locked()), "k", &paths, &work, 1 << 20), Ok(Saved::Stored(4)));
    // a step replaces the folder by a link to a place of the machine that holds a file of the same name
    put(&outside, "deps/id", "the key of the person");
    fs::remove_dir_all(work.join("s")).unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), work.join("s")).unwrap();
    assert!(cache.restore(&Ok(Worker::locked()), "k", &paths, &work).is_err());
    assert_eq!(fs::read_to_string(outside.join("deps/id")).unwrap(), "the key of the person", "nothing was written through the link");
    assert!(cache.save(&Ok(Worker::locked()), "other", &paths, &work, 1 << 20).unwrap_err().contains("s is a link"));
    assert_eq!(cache.lookup("other", &[], &paths), Hit::Miss, "and nothing was read through it");
}

#[test]
fn a_run_restores_what_the_main_branch_kept_and_nothing_of_another_ref_or_repository() {
    let (node, work) = (scratch("refs-node"), scratch("refs-work"));
    let deps = words(&["deps"]);
    let site = |kept_for: &KeptFor| Shelf::of(&node, None, "github.com/acme/site", kept_for);
    let (pull, side) = (KeptFor::Pull("refs/pull/7/merge".to_string()), KeptFor::Side("refs/heads/feature".to_string()));
    let finds = |shelf: &Shelf| (shelf.lookup("deps-1", &[], &deps).0, shelf.lookup("deps-2", &words(&["deps-"]), &deps).0);
    // a stranger keeps his files under the key that the main branch will ask for
    put(&work, "deps/planted", "of the stranger");
    assert_eq!(site(&pull).save(&Ok(Worker::locked()), "deps-1", &deps, &work, 1 << 20), Ok(Saved::Stored(15)));
    for shelf in [site(&KeptFor::Main), site(&side), site(&KeptFor::Pull("refs/pull/8/merge".to_string())), site(&KeptFor::Unsaid), Shelf::of(&node, None, "github.com/acme/other", &pull), Shelf::of(&node, Some("id-a acme/site"), "github.com/acme/site", &pull)] {
        assert_eq!(finds(&shelf), (Hit::Miss, Hit::Miss), "{shelf:?}");
    }
    assert_eq!(finds(&site(&pull)), (Hit::Exact, Hit::Prefix("deps-1".to_string())), "the jobs of its own run find it");
    // what the main branch keeps is there for all of its repository, and its key is free although the stranger took it
    fs::remove_dir_all(work.join("deps")).unwrap();
    put(&work, "deps/good", "of main");
    assert_eq!(site(&KeptFor::Main).save(&Ok(Worker::locked()), "deps-1", &deps, &work, 1 << 20), Ok(Saved::Stored(7)));
    assert_eq!(finds(&site(&side)), (Hit::Exact, Hit::Prefix("deps-1".to_string())));
    let (_, cache) = site(&side).lookup("deps-1", &[], &deps);
    let job = scratch("refs-job");
    cache.restore(&Ok(Worker::locked()), "deps-1", &deps, &job).unwrap();
    assert!(job.join("deps/good").is_file() && !job.join("deps/planted").exists());
    assert_eq!(finds(&Shelf::of(&node, None, "github.com/acme/other", &side)), (Hit::Miss, Hit::Miss));
}

#[test]
fn a_full_cache_of_a_side_branch_drives_nothing_of_the_main_branch_out() {
    let (node, work) = (scratch("room-node"), scratch("room-work"));
    let deps = words(&["deps"]);
    put(&work, "deps/a", &"x".repeat(1000));
    let shelf = |kept_for: &KeptFor| Shelf { most: 5000, ..Shelf::of(&node, None, "r", kept_for) };
    let (main, side) = (shelf(&KeptFor::Main), shelf(&KeptFor::Side("b".to_string())));
    main.save(&Ok(Worker::locked()), "m", &deps, &work, 1 << 20).unwrap();
    for n in 0..9 {
        side.save(&Ok(Worker::locked()), &format!("s{n}"), &deps, &work, 1 << 20).unwrap();
    }
    assert_eq!(main.lookup("m", &[], &deps).0, Hit::Exact);
    let left = (0..9).filter(|n| side.lookup(&format!("s{n}"), &[], &deps).0 == Hit::Exact).count();
    assert!((1..5).contains(&left), "{left} are left");
    assert_eq!(shelf(&KeptFor::Main).trim(0), left + 1);
}

#[cfg(unix)]
#[test]
fn a_slash_at_the_end_of_a_path_does_not_make_a_save_follow_a_link() {
    let (work, kept, outside) = (scratch("slash-work"), scratch("slash-cache"), scratch("slash-outside"));
    put(&outside, "id", "the key of the person");
    fs::create_dir_all(work.join("x")).unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), work.join("x/s")).unwrap();
    let cache = DirCache { root: kept.to_path_buf() };
    let _ = cache.save(&Ok(Worker::locked()), "k", &words(&["x/s/"]), &work, 1 << 20);
    let mut folders = vec![kept.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for item in fs::read_dir(folder).unwrap().flatten() {
            let kind = item.file_type().unwrap();
            if kind.is_dir() {
                folders.push(item.path());
            } else if kind.is_file() {
                assert!(!fs::read_to_string(item.path()).unwrap().contains("the key of the person"), "{}", item.path().display());
            }
        }
    }
}

/// The save of a cache reads a folder that a program of the job may still write in.
#[cfg(unix)]
#[test]
fn a_file_that_changes_into_a_pipe_or_a_link_during_a_save_neither_holds_it_nor_leads_it_out() {
    use crate::step_read::tests::{has_the_key, while_it_changes};
    let (work, kept, outside) = (scratch("swap-work"), scratch("swap-cache"), scratch("swap-outside"));
    let at = work.to_path_buf();
    let cache = kept.to_path_buf();
    while_it_changes(&work, &outside, move |turn| {
        // drop: a save that meets the change is refused, and the next one is looked at
        let _ = DirCache { root: cache.clone() }.save(&Ok(Worker::locked()), &format!("k{turn}"), &words(&["in"]), &at, 1 << 20);
        let _ = DirCache { root: cache.clone() }.save(&Ok(Worker::locked()), &format!("f{turn}"), &words(&["in/file"]), &at, 1 << 20);
        assert!(!has_the_key(&cache), "turn {turn}");
        fs::remove_dir_all(&cache).unwrap_or_default();
    });
}

#[cfg(unix)]
#[test]
fn a_folder_is_not_kept_behind_a_link_in_the_place_where_it_goes() {
    let bed = scratch("behind-a-link");
    for folder in ["home", "job", "cache"] {
        fs::create_dir(bed.join(folder)).unwrap();
    }
    put(&bed, "job/x/deep/file", "of the job");
    for link in ["x", "X"] {
        // the second one is in the way only on a disk that takes the two names for one
        std::os::unix::fs::symlink("../home", bed.join("cache").join(link)).unwrap();
        let copied = copy_into(step_read::below(&bed.join("job"), "x").unwrap(), &bed.join("cache/x"), &mut 1000, 0, &mut |_| {});
        assert_eq!(copied.is_ok(), fs::symlink_metadata(bed.join("cache/x")).unwrap().is_dir(), "{copied:?}");
        fs::remove_file(bed.join("cache").join(link)).unwrap();
    }
    assert_eq!(fs::read_dir(bed.join("home")).unwrap().count(), 0);
}

/// Before, the first of these was a hit with 0 bytes, and the job left out the step that installs its packages.
#[test]
fn an_entry_whose_files_are_gone_is_an_error_and_puts_nothing_back() {
    let keep = scratch("damaged");
    let (work, into) = (keep.join("work"), keep.join("into"));
    put(&work, "deps/a.txt", "a");
    put(&work, "one.txt", "1");
    fs::create_dir_all(&into).unwrap();
    let cache = DirCache { root: keep.join("cache") };
    let paths = words(&["one.txt", "deps"]);
    cache.save(&Ok(Worker::locked()), "k", &paths, &work, 1 << 20).unwrap();
    let why = cache.restore(&Err("no lock here".to_string()), "k", &paths, &into).unwrap_err();
    assert!(why.contains("no lock here"), "{why}");
    assert_eq!(fs::read_dir(&into).unwrap().count(), 0, "one.txt is not there without deps");

    let data = cache.entry("k").join("data");
    fs::remove_dir_all(&data).unwrap();
    let why = cache.restore(&Ok(Worker::locked()), "k", &paths, &into).unwrap_err();
    assert!(why.contains("none of its paths"), "{why}");
    fs::write(&data, "a file in the place of the folder").unwrap();
    assert!(cache.restore(&Ok(Worker::locked()), "k", &paths, &into).is_err());
    assert_eq!(fs::read_dir(&into).unwrap().count(), 0);
}

#[test]
fn what_is_left_of_a_removed_entry_goes_with_the_next_save_and_is_never_found() {
    let (node, work) = (scratch("half-node"), scratch("half-work"));
    put(&work, "deps/a.txt", "a");
    let shelf = Shelf::of(&node, None, "r", &KeptFor::Main);
    let paths = words(&["deps"]);
    shelf.save(&Ok(Worker::locked()), "k-1", &paths, &work, 1 << 20).unwrap();
    let entry = DirCache { root: shelf.own.clone() }.entry("k-1");
    let rest = entry.with_file_name(format!("{GONE}{}", entry.file_name().unwrap().to_str().unwrap()));
    fs::rename(&entry, &rest).unwrap();
    assert_eq!(shelf.lookup("k-1", &words(&["k-"]), &paths).0, Hit::Miss);
    shelf.save(&Ok(Worker::locked()), "k-2", &paths, &work, 1 << 20).unwrap();
    assert!(!rest.exists() && shelf.lookup("k-2", &[], &paths).0 == Hit::Exact);
}

/// Example: nobody gave the run the variable LOCKFILE. The key was `deps-` for every state of the lock file, and the job got the packages of an old one.
#[test]
fn a_hash_files_with_a_pattern_that_is_not_known_stays_in_the_key() {
    let root = scratch("pattern-not-known");
    put(&root, "a", "one");
    put(&root, "b", "two");
    for inner in ["hashFiles(vars.LOCKFILE)", "hashFiles('a', vars.EXTRA)", "hashFiles('a') || hashFiles('b')", "hashFiles('a' 'b')", "hashFiles('a',)", "hashFiles()", "hashFiles('it''s')"] {
        let key = format!("deps-${{{{ {inner} }}}}");
        assert_eq!(expand_with(&key, &root), key);
    }
    let both = listing(&root).hash_files(&words(&["a", "b"])).unwrap();
    assert_eq!(expand_with("${{ hashFiles( 'a' , \"b\" ) }}", &root), both);
}

/// Example: `azci workflows` shows what the steps are and opens no file for it. The text of the key stays, so nobody takes it for a key without files.
#[test]
fn a_look_at_the_steps_works_out_no_digest() {
    let root = scratch("no-reader");
    put(&root, "Cargo.lock", "one");
    let key = "deps-${{ hashFiles('Cargo.lock') }}";
    assert_eq!(Listing::new(&root).expand(key), key);
    assert_eq!(Listing::none().expand(key), "deps-");
}

/// Example: a container of the job left `data` closed, and `hashFiles('**/Cargo.lock')` cannot say whether a file is in it. A digest without it would find
/// the cache of another state of the files.
#[cfg(unix)]
#[test]
fn a_folder_or_a_file_that_cannot_be_read_gives_no_digest() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("hash-closed");
    put(&root, "Cargo.lock", "one");
    put(&root, "web/a.lock", "two");
    put(&root, "data/Cargo.lock", "three");
    let close = |name: &str, mode: u32| fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
    let hash = |pattern: &str| listing(&root).hash_files(&words(&[pattern]));
    let (open, web) = (hash("**/Cargo.lock").unwrap(), hash("web/*.lock").unwrap());
    // SAFETY: geteuid reads the user id of this process and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return; // root reads them all
    }
    close("data", 0o000);
    let closed = hash("**/Cargo.lock");
    let beside = hash("web/*.lock");
    close("data", 0o755);
    assert!(closed.unwrap_err().contains("data"));
    assert_eq!(beside, Ok(web), "the pattern names nothing in the closed folder");
    close("data/Cargo.lock", 0o000);
    let closed = hash("**/Cargo.lock");
    close("data/Cargo.lock", 0o644);
    assert!(closed.unwrap_err().contains("data/Cargo.lock"));
    assert_eq!(hash("**/Cargo.lock"), Ok(open));
}

/// One name on Linux and on a Mac, and a folder with a file on Windows. A digest that leaves it out would be the one of other files.
#[cfg(unix)]
#[test]
fn a_file_with_a_backslash_in_its_name_gives_no_digest_and_is_named() {
    let root = scratch("hash-backslash");
    put(&root, "a.lock", "one");
    put(&root, "b\\c.lock", "two");
    let why = listing(&root).hash_files(&words(&["*.lock"])).unwrap_err();
    assert!(why.contains("hashFiles(*.lock) has no answer") && why.contains("b\\c.lock: the name has a backslash"), "{why}");
    assert_eq!(listing(&root).hash_files(&words(&["a.lock"])).unwrap().len(), 64, "no pattern names it");
}

/// The process would start, read the folder and fail once more for each part of a step that asks.
#[cfg(unix)]
#[test]
fn an_answer_is_worked_out_once_also_when_there_is_none() {
    let root = scratch("hash-once");
    put(&root, "b\\c.lock", "two");
    let digests = Digests::of(&root, &Ok(Worker::locked()));
    let asked = words(&["*.lock"]);
    assert_eq!(digests.known(&asked), None);
    let first = digests.clone().hash(&asked);
    assert!(first.is_err());
    fs::remove_file(root.join("b\\c.lock")).unwrap();
    assert_eq!((digests.known(&asked), digests.hash(&asked)), (Some(first.clone()), first), "it did not look at the files again");
    let step = Listing::new(&root).knowing(digests);
    assert!(step.no_digest_in("k-${{ hashFiles('*.lock') }}").unwrap().contains("backslash"));
    assert_eq!(listing(&root).hash_files(&asked), Ok(String::new()), "the next step looks again");
}

/// Example: the system has no lock for the process that reads the files.
#[test]
fn without_the_process_that_reads_there_is_no_digest_and_the_reason_is_told() {
    let root = scratch("hash-nobody");
    put(&root, "a.lock", "one");
    let listing = Listing::new(&root).read_by(&Err("no lock here".to_string()));
    let key = "k-${{ hashFiles('a.lock') }}";
    assert_eq!(listing.expand(key), key);
    assert_eq!(listing.no_digest_in(key).as_deref(), Some("hashFiles(a.lock) has no answer: no lock here"));
}

#[test]
fn a_file_over_the_limit_is_not_read_for_a_digest() {
    let root = scratch("hash-huge");
    fs::File::create(root.join("a.lock")).unwrap().set_len(1 << 40).unwrap();
    assert!(listing(&root).hash_files(&words(&["a.lock"])).unwrap_err().contains("more than 16.0 GiB"));
}

#[test]
fn a_pattern_reaches_the_folders_that_it_can_name() {
    for (pattern, folder) in [("**/a", "x/y"), ("*", "x"), ("web/*.lock", "web"), ("web/*.lock", "web/deep"), ("web/deep/a", "web"), ("we*/a", "web")] {
        assert!(reaches(pattern, folder), "{pattern} {folder}");
    }
    for (pattern, folder) in [("web/*.lock", "data"), ("web/*.lock", "website"), ("web/deep/a", "web/other"), ("Cargo.lock", "web")] {
        assert!(!reaches(pattern, folder), "{pattern} {folder}");
    }
}

/// The files of the person in his home, behind a link that the author of a project committed.
#[cfg(unix)]
#[test]
fn a_link_out_of_the_checkout_gives_no_digest() {
    let (root, home) = (scratch("hash-link"), scratch("hash-home"));
    put(&home, "key", "of the person");
    std::os::unix::fs::symlink(home.canonicalize().unwrap(), root.join("home")).unwrap();
    std::os::unix::fs::symlink(home.canonicalize().unwrap().join("key"), root.join("key")).unwrap();
    for pattern in ["home/key", "key", "**/key"] {
        assert_eq!(listing(&root).hash_files(&words(&[pattern])).unwrap(), "", "{pattern}");
    }
}
