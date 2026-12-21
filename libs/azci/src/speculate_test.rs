use super::*;
use crate::scratch::Scratch;

/// Lines as Wasmer 7.6.0 writes them.
fn reads(calls: &[&str]) -> Reads {
    let mut reads = Reads::default();
    for call in calls {
        let (name, rest) = call.split_once(' ').unwrap();
        reads.add(&format!(
            "2026-12-10T15:55:17.1Z TRACE ThreadId(41) {name}: wasmer_wasix::syscalls::wasi::{name}: {rest}"
        ));
    }
    reads
}

fn set(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn writes(list: &[(&str, Change)]) -> BTreeMap<String, Change> {
    list.iter().map(|(p, c)| (p.to_string(), *c)).collect()
}

#[test]
fn the_trace_says_what_was_looked_at() {
    let reads = reads(&[
        r#"path_filestat_get path="/work/missing file" fd=5"#,
        r#"path_filestat_get path="//work/sub" fd=5"#,
        r#"path_open return=Ok(Errno::success) dirfd=5 follow_symlinks=true path="/work/sub/../in.txt" ret_fd=6"#,
        r#"path_filestat_get path="q" fd=6"#,
        r#"path_filestat_get path="." fd=6"#,
        r#"path_filestat_get path="/usr/bin/ls" fd=5"#,
        r#"path_rename return=Ok(Errno::success) old_path="/work/a" new_path="/work/b""#,
        r#"proc_exec4 name=/work/tool args_len=7 name="/work/tool""#,
        r#"getcwd max_path_len=256 path="/work/elsewhere""#,
        r#"fd_readdir reading dir "/work/list" fd=6"#,
    ]);
    assert_eq!(reads.paths, set(&["a", "b", "in.txt", "missing file", "sub", "tool"]));
    assert_eq!(reads.names, set(&["q"]));
    assert_eq!(reads.listed, set(&["list"]));
    assert_eq!(reads.lines, 10);
}

#[test]
fn a_step_stands_unless_an_earlier_one_wrote_what_it_looked_at() {
    let looked = reads(&[
        r#"path_filestat_get path="/work/data.txt" fd=5"#,
        r#"path_filestat_get path="q" fd=6"#,
        r#"fd_readdir reading dir "/work/list" fd=6"#,
    ]);
    let none = writes(&[("other.txt", Change::Added), ("list/old", Change::Modified)]);
    assert_eq!(conflict(&looked, &none), None);
    for (path, change) in [
        ("data.txt", Change::Added),
        ("data.txt", Change::Modified),
        ("deep/q", Change::Modified),
        ("list/new", Change::Added),
        ("list/gone", Change::Removed),
    ] {
        let wrote = writes(&[(path, change)]);
        assert_eq!(conflict(&looked, &wrote), Some(path.to_string()), "{path} {change:?}");
    }
}

#[test]
fn applying_the_changes_gives_the_same_folder() {
    let base = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-tests")
        .join(format!("apply-{}-{}", std::process::id(), now_ms())));
    let (copy, merged) = (base.join("copy"), base.join("merged"));
    for root in [&copy, &merged] {
        fs::create_dir_all(root.join("old")).unwrap();
        fs::write(root.join("old/file"), "1").unwrap();
        fs::write(root.join("kept"), "kept").unwrap();
    }
    let before = scan(&copy);
    fs::remove_file(copy.join("old/file")).unwrap();
    fs::remove_dir(copy.join("old")).unwrap();
    fs::create_dir(copy.join("new")).unwrap();
    fs::write(copy.join("new/file"), "2").unwrap();
    fs::write(copy.join("kept"), "changed").unwrap();
    let wrote = changes(&before, &scan(&copy));
    assert_eq!(
        wrote,
        writes(&[
            ("kept", Change::Modified),
            ("new", Change::Added),
            ("new/file", Change::Added),
            ("old", Change::Removed),
            ("old/file", Change::Removed),
        ])
    );
    apply(&wrote, &copy, &merged).unwrap();
    assert_eq!(
        scan(&merged).keys().collect::<Vec<_>>(),
        ["kept", "new", "new/file"]
    );
    assert_eq!(fs::read_to_string(merged.join("kept")).unwrap(), "changed");
}

#[test]
fn the_trace_counts_calls_and_tells_what_was_opened_from_what_was_asked_about() {
    let reads = reads(&[
        r#"path_open return=Ok(Errno::success) dirfd=5 follow_symlinks=true path="/work/in.txt" ret_fd=6"#,
        r#"path_open return=Ok(Errno::success) dirfd=6 follow_symlinks=true path="rel/in.txt" ret_fd=7"#,
        r#"path_open2 return=Ok(Errno::success) dirfd=6 path="rel/two.txt" ret_fd=8"#,
        r#"path_filestat_get path="/work/stat.txt" fd=5"#,
        r#"path_readlink path="/work/link" fd=5"#,
        r#"path_filestat_get path="/usr/lib/x" fd=5"#,
        r#"clock_time_get clock_id=Monotonic precision=1 time=100"#,
        r#"clock_time_get clock_id=Realtime precision=1 time=100"#,
        r#"random_get buf_len=8"#,
    ]);
    assert_eq!(reads.calls["path_open"], 2);
    assert_eq!(reads.calls["clock_time_get"], 2);
    assert_eq!(reads.calls["random_get"], 1);
    assert_eq!(reads.opened, set(&["in.txt", "rel/in.txt", "rel/two.txt"]));
    assert_eq!(reads.stated, set(&["stat.txt", "link"]));
    assert_eq!(reads.lines, 9);
}

#[test]
fn a_cut_trace_says_so_and_a_call_with_an_odd_name_is_one_of_other() {
    let mut cut = reads(&[
        r#"path_open path="/work/in.txt""#,
        r#"Path_Open{secret=1} path="/work/other.txt""#,
    ]);
    assert!(!cut.cut);
    cut.add(TRACE_CUT);
    assert!(cut.cut);
    assert_eq!(cut.calls["path_open"], 1);
    assert_eq!(cut.calls["other"], 1);
    assert!(!cut.calls.keys().any(|name| name.contains("secret")));
}

#[test]
fn the_cap_of_a_trace_is_the_default_or_a_value_in_range_and_a_bad_one_is_not_taken() {
    assert_eq!(most_trace_bytes_for(None), MOST_TRACE_BYTES);
    assert_eq!(most_trace_bytes_for(Some("")), MOST_TRACE_BYTES);
    assert_eq!(most_trace_bytes_for(Some("200000")), 200_000);
    assert_eq!(most_trace_bytes_for(Some("12")), MOST_TRACE_BYTES, "under the least");
    assert_eq!(most_trace_bytes_for(Some("99999999999999")), MOST_TRACE_BYTES, "over the largest");
    assert_eq!(most_trace_bytes_for(Some("a lot")), MOST_TRACE_BYTES);
}

#[test]
fn a_copy_of_a_folder_keeps_the_times_of_its_files() {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-copy-times-{}", std::process::id())));
    let (from, to) = (folder.join("from"), folder.join("to"));
    fs::create_dir_all(from.join("a")).unwrap();
    fs::create_dir_all(&to).unwrap();
    fs::write(from.join("a/x"), "x").unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    fs::File::options().write(true).open(from.join("a/x")).unwrap().set_times(fs::FileTimes::new().set_modified(old)).unwrap();
    copy_tree(&from, &to).unwrap();
    assert_eq!(fs::metadata(to.join("a/x")).unwrap().modified().unwrap(), old);
}
