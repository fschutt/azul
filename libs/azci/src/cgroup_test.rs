//! The limits of a native step in cgroup v2: the folder, the three files, the text of the log, the end. The cgroups of the tests are
//! folders of the build, with the files that a real cgroup shows made by the tests.
#![cfg(unix)]

use super::*;
use crate::scratch::{Held, Scratch};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-cgroup-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

const OWN: &str = "/system.slice/azci-node.service";

/// A node with these controllers handed down by the cgroup of azci, 16 GiB of memory and 8 cores.
fn node(name: &str, controllers: &str) -> Held<Source> {
    let mount = folder(name);
    let base = mount.join(OWN.trim_start_matches('/'));
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join("cgroup.subtree_control"), controllers).unwrap();
    let own = mount.join("proc-self-cgroup");
    fs::write(&own, format!("1:name=systemd:/x\n0::{OWN}\n")).unwrap();
    Held::new(Source { mount: mount.to_path_buf(), own, memory_mb: 16384, cores: 8 }, mount)
}

fn base_of(source: &Source) -> PathBuf {
    source.mount.join(OWN.trim_start_matches('/'))
}

fn read(dir: &Path, file: &str) -> String {
    fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{}: {e}", dir.join(file).display()))
}

#[test]
fn the_cgroup_of_azci_is_the_path_of_the_line_of_cgroup_v2() {
    assert_eq!(own_path("12:cpu:/x\n0::/user.slice/a.service\n").unwrap(), "/user.slice/a.service");
    assert_eq!(own_path("0::/gone.service (deleted)\n").unwrap(), "/gone.service");
    assert_eq!(own_path("0::/\n").unwrap(), "/");
    let why = own_path("12:cpu:/x\n1:name=systemd:/y\n").unwrap_err();
    assert!(why.contains("0::"), "{why}");
}

#[test]
fn the_limits_of_a_node_are_three_quarters_of_its_memory_and_all_its_cores_but_one() {
    assert_eq!(Limits::of_node(16384, 8), Limits { memory_mb: 12288, pids: 4096, cpu_percent: 700 });
    // a small node keeps the floor of a step, and at most the memory the node holds
    assert_eq!(Limits::of_node(512, 2).memory_mb, 384);
    assert_eq!(Limits::of_node(300, 2).memory_mb, 256);
    assert_eq!(Limits::of_node(100, 2).memory_mb, 100);
    // a node that fails to tell its memory leaves the memory of the step unlimited
    assert_eq!(Limits::of_node(0, 4).memory_mb, 0);
    // the text of cpu.max: the quota in microseconds of a period, and `max` where the step may take every core
    assert_eq!(Limits::of_node(16384, 8).cpu_text(8), "700000 100000");
    assert_eq!(Limits::of_node(16384, 1).cpu_text(1), "max 100000");
    assert_eq!(Limits::of_node(16384, 0).cpu_percent, 100);
}

#[test]
fn a_step_gets_a_folder_with_its_three_limits_and_enters_it_before_its_program_runs() {
    let source = node("three", "cpu memory pids\n");
    let group = make(&source, "abc-defg-hij").unwrap();
    assert_eq!(group.dir, base_of(&source).join("azci-step-abc-defg-hij"));
    assert_eq!(read(&group.dir, "memory.max"), (12288u64 << 20).to_string());
    assert_eq!(read(&group.dir, "pids.max"), "4096");
    assert_eq!(read(&group.dir, "cpu.max"), "700000 100000");
    assert!(group.lost.is_empty(), "{:?}", group.lost);
    assert_eq!(group.lines(), [format!("azci: cgroup limits of the step: memory.max 12288 MiB, pids.max 4096, cpu.max 700 percent ({})", group.dir.display())]);
    // the program of the command writes its own number into the file of the folder before it starts
    let mut command = Command::new("true");
    group.enter(&mut command).unwrap();
    assert!(command.status().unwrap().success());
    assert_eq!(read(&group.dir, "cgroup.procs"), "0");
}

#[test]
fn a_controller_that_the_cgroup_keeps_is_handed_down_and_the_folder_of_an_earlier_start_is_used_again() {
    let source = node("handed", "memory pids\n");
    // the earlier start with the same code left its folder
    fs::create_dir_all(base_of(&source).join("azci-step-again")).unwrap();
    let group = make(&source, "again").unwrap();
    assert_eq!(read(&base_of(&source), "cgroup.subtree_control"), "+cpu");
    assert!(group.lost.is_empty(), "{:?}", group.lost);
    assert_eq!(read(&group.dir, "cpu.max"), "700000 100000");
}

#[test]
fn a_limit_that_fails_to_write_is_named_with_its_reason_and_the_others_are_set() {
    let source = node("partly", "cpu memory pids\n");
    // a folder in place of the file: the write fails for every account
    fs::create_dir_all(base_of(&source).join("azci-step-partly/memory.max")).unwrap();
    let group = make(&source, "partly").unwrap();
    assert_eq!(group.set, ["pids.max 4096", "cpu.max 700 percent"]);
    assert_eq!(group.lost.len(), 1, "{:?}", group.lost);
    assert!(group.lost[0].starts_with("memory.max: "), "{:?}", group.lost);
    let lines = group.lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("pids.max 4096, cpu.max 700 percent"), "{lines:?}");
    assert!(lines[1].starts_with("azci: no cgroup limit: memory.max: "), "{lines:?}");
    // a node that fails to tell its memory says so, and sets the rest
    let mut unknown = node("unknown-memory", "cpu memory pids\n");
    unknown.memory_mb = 0;
    let group = make(&unknown, "x").unwrap();
    assert_eq!(group.lost, ["memory: the memory of this node is unknown"]);
    assert!(!group.dir.join("memory.max").exists());
}

#[test]
fn the_diagnostic_names_the_reason_for_each_way_that_leaves_every_limit_unset() {
    // the file of the cgroups of the process is missing, or lacks the line of cgroup v2, or leads to a folder that is missing
    let mut source = node("reasons", "cpu memory pids\n");
    let own = source.own.clone();
    source.own = source.mount.join("missing-file");
    let why = make(&source, "x").unwrap_err();
    assert!(why.contains("missing-file"), "{why}");
    source.own = own.clone();
    fs::write(&own, "1:name=systemd:/x\n").unwrap();
    assert!(make(&source, "x").unwrap_err().contains("0::"));
    fs::write(&own, "0::/elsewhere.service\n").unwrap();
    let why = make(&source, "x").unwrap_err();
    assert!(why.contains("elsewhere.service is not a folder") && why.contains("is not mounted"), "{why}");
    // a cgroup with an empty list of controllers that refuses a write: every controller is named, and the folder of the step is removed again
    let closed = node("closed", "");
    let control = base_of(&closed).join("cgroup.subtree_control");
    fs::remove_file(&control).unwrap();
    fs::create_dir(&control).unwrap();
    let why = make(&closed, "closed").unwrap_err();
    for controller in ["memory", "pids", "cpu"] {
        assert!(why.contains(&format!("{controller}: ")) && why.contains("does not hand it to its children"), "{why}");
    }
    assert!(!base_of(&closed).join("azci-step-closed").exists());
    // the folder above holds the files that the tree made and keeps them as they are
    assert!(!base_of(&closed).parent().unwrap().join("cgroup.subtree_control").exists());
    // a file stands where the folder of the step goes
    let sealed = node("sealed", "cpu memory pids\n");
    let base = base_of(&sealed);
    fs::write(base.join("azci-step-sealed"), "a file stands where the folder goes").unwrap();
    let why = make(&sealed, "sealed").unwrap_err();
    assert!(why.contains("azci-step-sealed") && why.contains("Delegate=yes"), "{why}");
}

#[test]
fn the_name_of_the_folder_holds_the_letters_digits_and_dashes_of_the_code_only() {
    assert_eq!(clean("abc-defg_hij"), "abc-defg_hij");
    assert_eq!(clean("../../etc/x y"), "etcxy");
    assert_eq!(clean(&"a".repeat(200)).len(), MOST_NAME);
    let source = node("name", "cpu memory pids\n");
    let group = make(&source, "../escape").unwrap();
    assert_eq!(group.dir, base_of(&source).join("azci-step-escape"));
}

#[test]
fn the_end_of_a_step_tells_what_the_kernel_did_and_asks_the_kernel_to_end_what_is_left() {
    let source = node("end", "cpu memory pids\n");
    let group = make(&source, "end").unwrap();
    let dir = group.dir.clone();
    fs::write(dir.join("memory.events"), "low 0\nhigh 0\nmax 4\noom 2\noom_kill 2\n").unwrap();
    fs::write(dir.join("memory.peak"), "3221225472\n").unwrap();
    // the folder of a fake cgroup keeps its files, so it stays, and the line says why
    let notes = group.end();
    assert_eq!(notes[0], "azci: the kernel ended 2 process(es) of the step at its memory limit");
    assert_eq!(notes[1], "azci: the step held at most 3072 MiB of memory");
    assert!(notes[2].starts_with(&format!("azci: the folder {} stays: ", dir.display())), "{notes:?}");
    assert_eq!(read(&dir, "cgroup.kill"), "1");
}

#[test]
fn the_folder_of_a_step_is_removed_when_it_is_empty_and_the_reason_is_told_when_it_stays() {
    let empty = folder("remove-empty");
    remove(&empty).unwrap();
    assert!(!empty.exists());
    let full = folder("remove-full");
    fs::write(full.join("file"), "x").unwrap();
    let why = remove(&full).unwrap_err();
    assert!(full.join("file").exists(), "{why}");
}

#[test]
fn a_unit_with_a_subgroup_for_azci_gives_the_folders_of_the_steps_the_cgroup_above_it() {
    let mount = folder("above");
    let above = mount.join("azci.service");
    let leaf = above.join("azci");
    fs::create_dir_all(&leaf).unwrap();
    fs::write(above.join("cgroup.subtree_control"), "cpu memory pids\n").unwrap();
    // azci runs in the subgroup: its processes are there, and a request for controllers is refused (a folder stands in place of the file)
    fs::create_dir(leaf.join("cgroup.subtree_control")).unwrap();
    let own = mount.join("proc-self-cgroup");
    fs::write(&own, "0::/azci.service/azci\n").unwrap();
    let source = Source { mount: mount.clone(), own, memory_mb: 16384, cores: 8 };
    let group = make(&source, "above").unwrap();
    assert_eq!(group.dir, above.join("azci-step-above"));
    assert!(group.lost.is_empty(), "{:?}", group.lost);
    assert_eq!(read(&group.dir, "pids.max"), "4096");
    assert_eq!(look(&source).unwrap(), format!("{} hands down cpu memory pids and takes folders from this user", above.display()));
    // the cgroup above refuses too: the folders go to the cgroup of azci, and the diagnostic names what it lacks
    fs::remove_file(above.join("cgroup.subtree_control")).unwrap();
    fs::create_dir(above.join("cgroup.subtree_control")).unwrap();
    let why = make(&source, "refused").unwrap_err();
    assert!(why.contains(&leaf.display().to_string()) && why.contains("does not hand it to its children"), "{why}");
    assert!(!above.join("azci-step-refused").exists());
    // a cgroup directly below the mount is the top of the tree: the cgroup above it is the mount itself, and the folders stay with the cgroup of azci
    let own = mount.join("proc-root");
    fs::write(&own, "0::/azci.service\n").unwrap();
    let source = Source { mount: mount.clone(), own, memory_mb: 16384, cores: 8 };
    assert!(make(&source, "mount").unwrap_err().contains("does not hand it to its children"));
}
