//! The scripts of the upgrade in a real `sh`: every folder of the server is in a folder of the test, `systemctl` is a stand-in that
//! writes down what it was told, and `cp` and `mv` can break off as they do when a computer is switched off. Nothing of the computer
//! that runs the test is changed, and nothing needs root.

use super::*;
use azul_storage::testing::TempDir;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

const OLD: &str = "v1.2.4-v2.0.1";
const NEW: &str = "v1.3.2-v2.0.1";
const STARTED: &str = "1700000000";

struct Bed {
    dir: TempDir,
}

struct Ran {
    code: i32,
    said: String,
}

fn program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Bed {
    /// A server that runs the old release with three files of mail, and the new release in its folder.
    fn new() -> Bed {
        let bed = Bed { dir: TempDir::new("upgrade-scripts") };
        for folder in ["bin", "opt/releases", "backups", "lib/data", "etc/tls", "unit"] {
            fs::create_dir_all(bed.at(folder)).unwrap();
        }
        for release in [OLD, NEW] {
            fs::create_dir_all(bed.at("opt/releases").join(release)).unwrap();
            program(&bed.at("opt/releases").join(release).join("stalwart"), "#!/bin/sh\n");
        }
        for name in ["a", "b", "c"] {
            fs::write(bed.at("lib/data").join(name), "old").unwrap();
        }
        fs::write(bed.at("etc/config.json"), "{}").unwrap();
        fs::write(bed.at("unit/stalwart.service"), "[Unit]\n").unwrap();
        bed.link(OLD);
        bed.service("active");
        program(&bed.at("bin/sudo"), "#!/bin/sh\n[ \"$1\" = -n ] && shift\nexec \"$@\"\n");
        let at = bed.at("").display().to_string();
        let at = at.trim_end_matches('/');
        // a start is written down with the program and the mail the server finds
        program(
            &bed.at("bin/systemctl"),
            &format!("#!/bin/sh\ncase \"$1\" in\n  is-active) cat '{at}/service' ;;\n  stop) echo inactive > '{at}/service' ;;\n  start|restart) echo active > '{at}/service'; L=$(readlink '{at}/opt/bin'); echo \"$1 ${{L##*/}} $(cat '{at}'/lib/data/* 2>/dev/null | tr -d '\\n')\" >> '{at}/starts' ;;\n  show) cat '{at}/pid' 2>/dev/null || echo 0 ;;\nesac\n"),
        );
        // `breaks` names the call that breaks off: `cp 2` is the second copy, after its first file
        for name in ["cp", "mv"] {
            program(
                &bed.at("bin").join(name),
                &format!("#!/bin/sh\nN=$(($(cat '{at}/n-{name}' 2>/dev/null || echo 0) + 1)); echo $N > '{at}/n-{name}'\nif [ \"$(cat '{at}/breaks' 2>/dev/null)\" = \"{name} $N\" ]; then\n  rm -f '{at}/breaks'\n  if [ {name} = cp ]; then for T; do :; done; mkdir -p \"$T/data\"; echo half > \"$T/data/a\"; fi\n  kill -9 $PPID; exit 1\nfi\nexec /bin/{name} \"$@\"\n"),
            );
        }
        bed
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn link(&self, release: &str) {
        let _gone = fs::remove_file(self.at("opt/bin"));
        symlink(self.at("opt/releases").join(release), self.at("opt/bin")).unwrap();
    }

    fn linked(&self) -> String {
        fs::read_link(self.at("opt/bin")).unwrap().file_name().unwrap().to_string_lossy().into_owned()
    }

    fn service(&self, state: &str) {
        fs::write(self.at("service"), format!("{state}\n")).unwrap();
    }

    fn marker(&self, stage: &str, more: &str) {
        fs::write(self.at("backups/upgrade.state"), format!("AZ-UPGRADE=in-progress\nFROM={OLD}\nTO={NEW}\nSTAGE={stage}\nHELD=none\nSTARTED={STARTED}\nBASELINE={}\n{more}", serde_json::to_string(&Baseline::default()).unwrap())).unwrap();
    }

    fn marker_text(&self) -> String {
        fs::read_to_string(self.at("backups/upgrade.state")).unwrap()
    }

    /// The mail in the live folder: the files and what is in them.
    fn mail(&self) -> String {
        let mut names: Vec<PathBuf> = fs::read_dir(self.at("lib/data")).map(|d| d.map(|e| e.unwrap().path()).collect()).unwrap_or_default();
        names.sort();
        names.iter().map(|p| format!("{}={} ", p.file_name().unwrap().to_string_lossy(), fs::read_to_string(p).unwrap().trim())).collect::<String>().trim_end().to_string()
    }

    /// The starts of the server: how, which program, and the mail it found.
    fn starts(&self) -> Vec<String> {
        fs::read_to_string(self.at("starts")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    fn command(&self, script: &str) -> Command {
        let mut script = script.replace("/etc/systemd/system/", &format!("{}/", self.at("unit").display()));
        for (from, to) in [("/var/backups/azlin", "backups"), ("/var/lib/stalwart", "lib"), ("/etc/stalwart", "etc"), ("/opt/stalwart", "opt")] {
            script = script.replace(from, &self.at(to).display().to_string());
        }
        let mut command = Command::new("sh");
        command.arg("-c").arg(script).env("PATH", format!("{}:{}", self.at("bin").display(), std::env::var("PATH").unwrap_or_default()));
        command
    }

    fn run(&self, script: &str) -> Ran {
        let out = self.command(script).output().unwrap();
        Ran { code: out.status.code().unwrap_or(-1), said: format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)) }
    }

    fn ok(&self, script: &str) -> String {
        let ran = self.run(script);
        assert_eq!(ran.code, 0, "{}", ran.said);
        ran.said
    }

    /// The upgrade up to the copy: the server is stopped, its data copied, the marker says so.
    fn copied() -> Bed {
        let bed = Bed::new();
        bed.marker("held", "");
        bed.ok(&Upgrade::script(STOP, &[]));
        bed.ok(&backup());
        bed
    }
}

fn backup() -> String {
    Upgrade::script(BACKUP, &[("FROM", &sh_quote(OLD))])
}

fn rollback(restore: &str) -> String {
    Upgrade::script(ROLLBACK, &[("FROM", &sh_quote(OLD)), ("TO", &sh_quote(NEW)), ("RESTORE", restore)])
}

/// The guard, asked once.
fn may_replace(bed: &Bed) -> bool {
    bed.run(&format!("{PRELUDE}VER=v1.3.2\nCLI_VER=v2.0.1\n{}may_replace\n", Upgrade::script(MAY_REPLACE, &[]))).code == 0
}

#[test]
fn a_copy_is_whole_and_only_made_of_a_server_that_is_stopped() {
    let bed = Bed::new();
    bed.marker("stopped", "");
    let ran = bed.run(&backup());
    assert!(ran.code == 25 && ran.said.contains("AZ-ERROR=not-held") && !bed.at("backups").join(OLD).exists(), "{}", ran.said);
    let bed = Bed::copied();
    assert_eq!(fs::read_dir(bed.at("backups").join(OLD).join("var-lib-stalwart/data")).unwrap().count(), 3);
    assert!(bed.marker_text().contains("STAGE=backed-up") && bed.marker_text().contains("BACKUP="));
    assert!(!bed.at("backups/upgrade.lock").exists(), "the lock is gone with its script");
}

#[test]
fn the_look_says_when_something_was_written_since_the_copy() {
    let bed = Bed::copied();
    let look = Upgrade::script(PREFLIGHT, &[]);
    let pre = parse_preflight(&bed.ok(&look), &Limits::default()).unwrap();
    assert_eq!((pre.running, pre.newer), (false, false));
    std::thread::sleep(Duration::from_millis(20));
    fs::write(bed.at("lib/data/d"), "new mail").unwrap();
    assert!(parse_preflight(&bed.ok(&look), &Limits::default()).unwrap().newer);
    bed.service("activating");
    assert!(parse_preflight(&bed.ok(&look), &Limits::default()).unwrap().running);
}

#[test]
fn the_guard_says_yes_only_while_the_copy_counts() {
    let bed = Bed::copied();
    assert!(may_replace(&bed));
    for state in ["active", "activating", "deactivating", "reloading", "maintenance", ""] {
        bed.service(state);
        assert!(!may_replace(&bed), "{state:?}");
    }
    bed.service("failed");
    assert!(may_replace(&bed));
    for stage in ["held", "stopped", "replaced", "started"] {
        bed.marker(stage, "");
        assert!(!may_replace(&bed), "{stage}");
    }
    bed.marker("backed-up", "ROLLBACK=1\n");
    assert!(!may_replace(&bed), "the user goes back");
    bed.marker("backed-up", "");
    fs::write(bed.at("backups/upgrade.state"), bed.marker_text().replace(&format!("TO={NEW}"), "TO=v1.4.0-v2.0.1")).unwrap();
    assert!(!may_replace(&bed), "another upgrade");
    fs::remove_file(bed.at("backups/upgrade.state")).unwrap();
    assert!(!may_replace(&bed), "no upgrade");
}

#[test]
fn a_start_leaves_the_new_program_alone_and_replaces_any_other() {
    let bed = Bed::copied();
    bed.link(NEW);
    bed.ok(&Upgrade::script(START, &[]));
    assert_eq!(bed.starts(), [format!("restart {NEW} oldoldold")]);
    assert!(bed.marker_text().contains("STAGE=started"));
    // the process of the service is this test: not the program of the link
    fs::write(bed.at("pid"), std::process::id().to_string()).unwrap();
    assert!(bed.ok(&Upgrade::script(START, &[])).contains("AZ-STATE=changed"));
    // and now it is
    fs::remove_file(bed.at("opt/releases").join(NEW).join("stalwart")).unwrap();
    symlink(std::env::current_exe().unwrap(), bed.at("opt/releases").join(NEW).join("stalwart")).unwrap();
    assert!(bed.ok(&Upgrade::script(START, &[])).contains("AZ-STATE=unchanged"));
    assert_eq!(bed.starts().len(), 2);
}

#[test]
fn going_back_puts_the_copy_in_place_and_keeps_the_data_of_the_failed_try() {
    let bed = Bed::copied();
    bed.link(NEW);
    bed.marker("started", &format!("BACKUP={}\n", bed.at("backups").join(OLD).display()));
    fs::write(bed.at("lib/data/a"), "new").unwrap();
    let said = bed.ok(&rollback("1"));
    let kept = bed.at("backups").join(format!("failed-{NEW}-{STARTED}"));
    assert!(said.contains(&format!("KEPT={}", kept.display())), "{said}");
    assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old".to_string()));
    assert_eq!(fs::read_to_string(kept.join("var-lib-stalwart/data/a")).unwrap(), "new");
    assert!(kept.join("etc-stalwart/config.json").exists());
    assert_eq!(bed.starts(), [format!("start {OLD} oldoldold")]);
    // a second run (the answer was lost) changes nothing: the mail that came in meanwhile stays
    fs::write(bed.at("lib/data/d"), "later").unwrap();
    bed.ok(&rollback("1"));
    assert_eq!(bed.mail(), "a=old b=old c=old d=later");
}

#[test]
fn a_way_back_that_breaks_off_anywhere_is_finished_by_the_next_press() {
    // the marker does not say that the new server ran, but its program is in place, and it changed the data
    for broken in ["cp 1", "cp 2", "cp 3", "mv 1", "mv 2", "mv 3", "mv 4", "mv 5", "mv 6"] {
        let bed = Bed::copied();
        bed.link(NEW);
        bed.marker("backed-up", &format!("BACKUP={}\n", bed.at("backups").join(OLD).display()));
        fs::write(bed.at("lib/data/a"), "new").unwrap();
        for name in ["n-cp", "n-mv"] {
            let _none = fs::remove_file(bed.at(name));
        }
        fs::write(bed.at("breaks"), broken).unwrap();
        let first = bed.run(&rollback("0"));
        assert_ne!(first.code, 0, "{broken} breaks the first run: {}", first.said);
        // the computer starts again: whatever program is linked starts on the data that is there
        if bed.at("opt/bin/stalwart").exists() {
            let found = (bed.linked(), bed.mail());
            assert!(found == (OLD.to_string(), "a=old b=old c=old".to_string()) || found == (NEW.to_string(), "a=new b=old c=old".to_string()), "{broken}: {found:?}");
        }
        bed.ok(&rollback("0"));
        assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old".to_string()), "{broken}");
        assert_eq!(bed.starts().last().unwrap(), &format!("start {OLD} oldoldold"), "{broken}");
        assert_eq!(fs::read_to_string(bed.at("backups").join(format!("failed-{NEW}-{STARTED}/var-lib-stalwart/data/a"))).unwrap(), "new", "{broken}: the data of the failed try is kept");
        assert!(!bed.at("lib.azlin-partial").exists() && !bed.at("etc.azlin-partial").exists(), "{broken}");
    }
}

#[test]
fn going_back_without_the_new_program_leaves_the_data() {
    let bed = Bed::copied();
    fs::write(bed.at("lib/data/d"), "mail since the copy").unwrap();
    let said = bed.ok(&rollback("0"));
    assert!(!said.contains("KEPT="), "{said}");
    assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old d=mail since the copy".to_string()));
    assert!(bed.marker_text().contains("RESTORE=0"));
}

#[test]
fn going_back_without_a_copy_or_without_the_old_program_changes_nothing() {
    let bed = Bed::copied();
    bed.link(NEW);
    fs::rename(bed.at("backups").join(OLD).join("var-lib-stalwart"), bed.at("elsewhere")).unwrap();
    bed.service("active");
    let ran = bed.run(&rollback("1"));
    assert!(ran.code == 35 && ran.said.contains("AZ-ERROR=no-copy:"), "{}", ran.said);
    assert_eq!((bed.linked(), bed.mail(), fs::read_to_string(bed.at("service")).unwrap()), (NEW.to_string(), "a=old b=old c=old".to_string(), "active\n".to_string()));
    fs::rename(bed.at("opt/releases").join(OLD), bed.at("gone")).unwrap();
    assert!(bed.run(&rollback("0")).said.contains("AZ-ERROR=no-old-program"));
}

#[test]
fn a_script_waits_for_another_one_and_takes_the_lock_of_a_dead_one_over() {
    let bed = Bed::copied();
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let lock = |by: &str| {
        fs::create_dir_all(bed.at("backups/upgrade.lock")).unwrap();
        fs::write(bed.at("backups/upgrade.lock/by"), by).unwrap();
    };
    let short = |script: String| script.replace("-ge 60 ]", "-ge 2 ]");
    // this test runs: the lock is held
    lock(&format!("{} {}", std::process::id(), boot.trim()));
    let ran = bed.run(&short(rollback("0")));
    assert!(ran.code == 34 && ran.said.contains("AZ-ERROR=busy") && bed.starts().is_empty(), "{}", ran.said);
    assert!(!bed.marker_text().contains("ROLLBACK=1"));
    // the same number from before a restart of the computer, and a process that is gone
    for by in [format!("{} another-boot", std::process::id()), format!("999999999 {}", boot.trim()), String::new()] {
        lock(&by);
        bed.ok(&short(rollback("0")));
        assert!(!bed.at("backups/upgrade.lock").exists(), "{by}");
    }
}
