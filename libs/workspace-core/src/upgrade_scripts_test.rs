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
const NEW: &str = "v1.4.0-v2.0.1";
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
        for folder in ["bin", "opt/releases", "backups", "lib/data", "etc/tls", "unit", "run"] {
            fs::create_dir_all(bed.at(folder)).unwrap();
        }
        for release in [OLD, NEW] {
            fs::create_dir_all(bed.at("opt/releases").join(release)).unwrap();
            program(&bed.at("opt/releases").join(release).join("stalwart"), "#!/bin/sh\n");
        }
        for name in ["a", "b", "c"] {
            fs::write(bed.at("lib/data").join(name), "old").unwrap();
        }
        fs::write(bed.at("etc/config.json"), format!("{{\"@type\":\"RocksDb\",\"path\":\"{}\"}}", bed.at("lib/data").display())).unwrap();
        fs::write(bed.at("unit/stalwart.service"), "[Unit]\n").unwrap();
        bed.link(OLD);
        bed.service("active");
        program(&bed.at("bin/sudo"), "#!/bin/sh\n[ \"$1\" = -n ] && shift\nexec \"$@\"\n");
        let at = bed.at("").display().to_string();
        let at = at.trim_end_matches('/');
        // a start is written down with the program and the mail the server finds. With the file `fires` the time of what the server is to do
        // later comes while a script asks for the process of the service; until that has ended, its unit cannot be made again
        program(
            &bed.at("bin/systemctl"),
            &format!("#!/bin/sh\ncase \"$*\" in stop*azlin-upgrade-open.service*) if [ -e '{at}/late-runs' ]; then kill \"$(cat '{at}/late-runs')\"; rm '{at}/late-runs'; fi; exit 0 ;; *azlin-upgrade-open*) exit 0 ;; set-property*) echo \"$*\" >> '{at}/lifted'; exit 0 ;; esac\ncase \"$1\" in\n  is-active) cat '{at}/service' ;;\n  stop) echo inactive > '{at}/service' ;;\n  start|restart) echo active > '{at}/service'; L=$(readlink '{at}/opt/bin'); echo \"$1 ${{L##*/}} $(cat '{at}'/lib/data/* 2>/dev/null | tr -d '\\n')\" >> '{at}/starts' ;;\n  show) if [ -e '{at}/fires' ]; then rm '{at}/fires'; sh -c \"$(cat '{at}/late')\" >/dev/null 2>&1 8>&- & echo $! > '{at}/late-runs'; sleep 0.5; fi; cat '{at}/pid' 2>/dev/null || echo 0 ;;\nesac\n"),
        );
        // what the server is to do by itself later is written down
        program(&bed.at("bin/systemd-run"), &format!("#!/bin/sh\ncase \"$*\" in *--on-active=*) if [ -e '{at}/late-runs' ]; then echo 'Unit azlin-upgrade-open.service was already loaded' >&2; exit 1; fi; for L; do :; done; printf '%s' \"$L\" > '{at}/late' ;; esac\n"));
        // a disk without room, when the file `full` is there
        program(&bed.at("bin/df"), &format!("#!/bin/sh\nif [ -e '{at}/full' ]; then echo head; echo 'disk 1000 990 10 99% /'; else exec /bin/df \"$@\"; fi\n"));
        // a disk of its own for the folder that `mounted` names
        program(&bed.at("bin/stat"), &format!("#!/bin/sh\nif [ \"$1 $2\" = '-c %d' ] && [ \"$3\" = \"$(cat '{at}/mounted' 2>/dev/null)\" ]; then echo 99; else exec /usr/bin/stat \"$@\"; fi\n"));
        // the server answers while it runs
        program(&bed.at("bin/curl"), &format!("#!/bin/sh\nif [ \"$(cat '{at}/service')\" = active ]; then printf 200; else printf 000; exit 7; fi\n"));
        // `breaks` names the call that breaks off: `cp 2` is the second copy, after its first file; `after mv 2` ends when that is done
        for name in ["cp", "mv"] {
            program(
                &bed.at("bin").join(name),
                &format!("#!/bin/sh\nN=$(($(cat '{at}/n-{name}' 2>/dev/null || echo 0) + 1)); echo $N > '{at}/n-{name}'\nif [ \"$(cat '{at}/breaks' 2>/dev/null)\" = \"{name} $N\" ]; then\n  rm -f '{at}/breaks'\n  if [ {name} = cp ]; then for T; do :; done; mkdir -p \"$T/data\"; echo half > \"$T/data/a\"; fi\n  kill -9 $PPID; exit 1\nfi\nif [ \"$(cat '{at}/breaks' 2>/dev/null)\" = \"after {name} $N\" ]; then\n  rm -f '{at}/breaks'; /bin/{name} \"$@\"; kill -9 $PPID; exit 1\nfi\nexec /bin/{name} \"$@\"\n"),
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

    fn backup_line(&self) -> String {
        format!("BACKUP={}\n", self.at("backups").join(OLD).display())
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
        let mut script = script.replace("/etc/systemd/system/", &format!("{}/", self.at("unit").display())).replace("/run/azlin-upgrade", &self.at("lock").display().to_string()).replace("/run/systemd/system/stalwart.service.d", &self.at("run").display().to_string());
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
        bed.ok(&Upgrade::script(STOP, &[("BASELINE_AGAIN", "")]));
        bed.ok(&backup());
        bed
    }
}

fn backup() -> String {
    Upgrade::script(BACKUP, &[("FROM", &sh_quote(OLD))])
}

fn rollback(restore: &str) -> String {
    Upgrade::script(ROLLBACK, &[("FROM", &sh_quote(OLD)), ("TO", &sh_quote(NEW)), ("RESTORE", restore), ("ASKED", "person")])
}

fn rollback_by_the_app() -> String {
    Upgrade::script(ROLLBACK, &[("FROM", &sh_quote(OLD)), ("TO", &sh_quote(NEW)), ("RESTORE", "1"), ("ASKED", "app")])
}

/// The guard, asked once.
fn may_replace(bed: &Bed) -> bool {
    bed.run(&format!("{PRELUDE}VER=v1.4.0\nCLI_VER=v2.0.1\n{}may_replace\n", Upgrade::script(MAY_REPLACE, &[]))).code == 0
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
    assert!(bed.at("backups").join(OLD).join("files").exists(), "the list of the files is kept with the copy");
}

#[test]
fn the_look_says_when_something_was_written_since_the_copy() {
    let bed = Bed::copied();
    let look = Upgrade::script(PREFLIGHT, &[]);
    let pre = parse_preflight(&bed.ok(&look), &Limits::default()).unwrap();
    assert_eq!((pre.running, pre.newer), (false, false));
    let newer = |bed: &Bed| parse_preflight(&bed.ok(&look), &Limits::default()).unwrap().newer;
    fs::write(bed.at("lib/data/d"), "new mail").unwrap();
    assert!(newer(&bed));
    // the clock went back in the meantime: the file is older than the copy, and still it is new
    assert!(Command::new("touch").arg("-d").arg("2020-01-01").arg(bed.at("lib/data/d")).status().unwrap().success());
    assert!(newer(&bed));
    // a file that came and went: something wrote there
    fs::remove_file(bed.at("lib/data/d")).unwrap();
    assert!(newer(&bed));
    // somebody deleted the copy to make room
    let bed = Bed::copied();
    assert!(!newer(&bed));
    fs::remove_dir_all(bed.at("backups").join(OLD)).unwrap();
    assert!(newer(&bed));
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
        bed.marker(stage, &bed.backup_line());
        assert!(!may_replace(&bed), "{stage}");
    }
    bed.marker("backed-up", &format!("{}ROLLBACK=1\n", bed.backup_line()));
    assert!(!may_replace(&bed), "the user goes back");
    bed.marker("backed-up", "");
    assert!(!may_replace(&bed), "no copy");
    bed.marker("backed-up", &bed.backup_line());
    assert!(may_replace(&bed));
    fs::write(bed.at("backups/upgrade.state"), bed.marker_text().replace(&format!("TO={NEW}"), "TO=v1.5.0-v2.0.1")).unwrap();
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

/// A mail that the new version takes while it is tested is gone with the way back. So nobody reaches it then, and a server that nobody comes
/// back to does not stay closed.
#[test]
fn nobody_reaches_the_new_version_until_it_was_tested_or_the_app_stayed_away() {
    let begun = || {
        let bed = Bed::copied();
        bed.link(NEW);
        bed.marker("replaced", &bed.backup_line());
        bed.ok(&Upgrade::script(START, &[]));
        assert_eq!(fs::read_to_string(bed.at("run/azlin-hold.conf")).unwrap(), "[Service]\nIPAddressDeny=any\nIPAddressAllow=localhost\n");
        assert!(!bed.at("lifted").exists());
        bed
    };
    // tested and bad: the app goes back, and the old version is open for everybody
    let bed = begun();
    bed.ok(&rollback_by_the_app());
    assert_eq!((bed.linked(), bed.mail(), bed.at("run/azlin-hold.conf").exists()), (OLD.to_string(), "a=old b=old c=old".to_string(), false));
    // tested and good
    let bed = begun();
    bed.ok(&Upgrade::script(OPEN, &[("RESULT", "'x'")]));
    assert!(!bed.at("run/azlin-hold.conf").exists() && fs::read_to_string(bed.at("lifted")).unwrap().contains("IPAddressDeny= IPAddressAllow="));
    // the app went away: the server opens by itself, and a mail comes in
    let bed = begun();
    let late = fs::read_to_string(bed.at("late")).unwrap();
    bed.ok(&late);
    assert!(!bed.at("run/azlin-hold.conf").exists() && bed.at("lifted").exists() && bed.at("backups/upgrade.state").exists());
    fs::write(bed.at("lib/data/d"), "later").unwrap();
    let ran = bed.run(&rollback_by_the_app());
    assert_eq!((ran.code, bed.linked(), bed.mail()), (40, NEW.to_string(), "a=old b=old c=old d=later".to_string()), "{}", ran.said);
    bed.ok(&late);
    // a person may go back, and the mail is in the folder of the failed try
    bed.ok(&rollback("1"));
    assert_eq!(fs::read_to_string(bed.at("backups").join(format!("failed-{NEW}-{STARTED}/var-lib-stalwart/data/d"))).unwrap(), "later");
}

/// The server opens by itself while a script of the upgrade works: a way back has seen that nobody else reached the new version, and a mail that
/// comes in after that is lost with it.
#[test]
fn the_server_does_not_open_by_itself_while_a_script_of_the_upgrade_works() {
    let begun = || {
        let bed = Bed::copied();
        bed.link(NEW);
        bed.marker("replaced", &bed.backup_line());
        bed.ok(&Upgrade::script(START, &[]));
        bed
    };
    let is_held = |bed: &Bed| bed.at("run/azlin-hold.conf").exists();
    // the time comes while another script has the lock, here one that works until its file is away
    let bed = begun();
    let mut other = bed.command(&Upgrade::script("@@PRELUDE@@@@LOCK@@: > @@LOCK_FOLDER@@/works\nwhile [ -e @@LOCK_FOLDER@@/works ]; do sleep 0.1; done\n", &[])).spawn().unwrap();
    for _ in 0..100 {
        if bed.at("lock/works").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(bed.at("lock/works").exists(), "the other script did not begin");
    let mut late = bed.command(&fs::read_to_string(bed.at("late")).unwrap()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(is_held(&bed) && !bed.at("lifted").exists() && late.try_wait().unwrap().is_none(), "it waits");
    fs::remove_file(bed.at("lock/works")).unwrap();
    assert!(other.wait().unwrap().success() && late.wait().unwrap().success());
    assert!(!is_held(&bed) && bed.at("lifted").exists());
    // the time of the first start comes while "Continue" starts the new version again: the one of the second start counts
    let bed = begun();
    fs::write(bed.at("fires"), "").unwrap();
    bed.ok(&Upgrade::script(START, &[]));
    assert!(!bed.at("fires").exists());
    std::thread::sleep(Duration::from_millis(500));
    assert!(is_held(&bed) && !bed.at("lifted").exists());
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
    let before = ["cp 1", "cp 2", "cp 3", "mv 1", "mv 2", "mv 3", "mv 4", "mv 5", "mv 6"].map(str::to_string);
    let after = before.clone().map(|call| format!("after {call}"));
    for broken in before.iter().chain(&after) {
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
        // the answer of the second press was lost as well, and mail came in: a third press puts nothing back over it
        fs::write(bed.at("lib/data/d"), "later").unwrap();
        bed.ok(&rollback("0"));
        assert_eq!(bed.mail(), "a=old b=old c=old d=later", "{broken}");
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
fn a_script_waits_for_another_one_and_changes_nothing_when_it_cannot_begin() {
    let bed = Bed::copied();
    let before = bed.marker_text();
    // another script holds the lock
    fs::create_dir_all(bed.at("lock")).unwrap();
    let mut other = Command::new("flock").arg("-F").arg(bed.at("lock/lock")).args(["sleep", "30"]).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let ran = bed.run(&rollback("0").replace("-w 60 ", "-w 1 "));
    assert!(ran.code == 34 && ran.said.contains("AZ-ERROR=busy"), "{}", ran.said);
    other.kill().unwrap();
    other.wait().unwrap();
    // whoever can open the file of the lock can hold it, so its folder is closed, also one that was open before
    fs::set_permissions(bed.at("lock"), fs::Permissions::from_mode(0o755)).unwrap();
    bed.run(&rollback("0").replace("/var/backups/azlin", "/no-such-folder"));
    assert_eq!(fs::metadata(bed.at("lock")).unwrap().permissions().mode() & 0o777, 0o700);
    // the lock cannot be made: an error at once, not a wait without an end
    let ran = bed.run(&rollback("0").replace("/run/azlin-upgrade", "/proc/azlin-upgrade"));
    assert!(ran.code == 36 && ran.said.contains("AZ-ERROR=lock"), "{}", ran.said);
    // the way back is over: a second press that waited has nothing to do
    assert_eq!((bed.marker_text(), bed.starts().len()), (before.clone(), 0));
    fs::remove_file(bed.at("backups/upgrade.state")).unwrap();
    let ran = bed.run(&rollback("1"));
    assert!(ran.code == 37 && ran.said.contains("AZ-ERROR=no-marker") && bed.starts().is_empty(), "{}", ran.said);
    // the lock goes with its script
    fs::write(bed.at("backups/upgrade.state"), before).unwrap();
    bed.ok(&rollback("0").replace("-w 60 ", "-w 1 "));
    bed.ok(&rollback("0").replace("-w 60 ", "-w 1 "));
}

#[test]
fn a_way_back_that_cannot_work_is_refused_before_anything_is_touched() {
    let ready = || {
        let bed = Bed::copied();
        bed.link(NEW);
        bed.marker("started", &bed.backup_line());
        fs::write(bed.at("lib/data/a"), "new").unwrap();
        bed.service("active");
        bed
    };
    let untouched = |bed: &Bed, what: &str| {
        assert_eq!((bed.linked(), bed.mail(), fs::read_to_string(bed.at("service")).unwrap()), (NEW.to_string(), "a=new b=old c=old".to_string(), "active\n".to_string()), "{what}");
        assert!(!bed.marker_text().contains("ROLLBACK=1") && !bed.marker_text().contains("RESTORE="), "{what}: \"Continue\" still works");
    };
    let bed = ready();
    fs::write(bed.at("full"), "").unwrap();
    let ran = bed.run(&rollback("1"));
    assert!(ran.code == 39 && ran.said.contains("AZ-ERROR=no-room:"), "{}", ran.said);
    untouched(&bed, "no room");
    let bed = ready();
    fs::rename(bed.at("backups").join(OLD).join("var-lib-stalwart"), bed.at("elsewhere")).unwrap();
    let ran = bed.run(&rollback("1"));
    assert!(ran.code == 35 && ran.said.contains("AZ-ERROR=no-copy:"), "{}", ran.said);
    untouched(&bed, "no copy");
    // what an older app copied from a server whose data is behind a link: the link, not the mail
    symlink(bed.at("lib"), bed.at("backups").join(OLD).join("var-lib-stalwart")).unwrap();
    assert_eq!(bed.run(&rollback("1")).code, 35);
    untouched(&bed, "a copy that is a link");
    // a disk was mounted on the folder of the mail: it cannot be renamed
    let bed = ready();
    fs::write(bed.at("mounted"), bed.at("lib").display().to_string()).unwrap();
    let ran = bed.run(&rollback("1"));
    assert!(ran.code == 38 && ran.said.contains("AZ-ERROR=place:"), "{}", ran.said);
    untouched(&bed, "a disk of its own");
    let bed = ready();
    fs::rename(bed.at("opt/releases").join(OLD), bed.at("gone")).unwrap();
    assert!(bed.run(&rollback("0")).said.contains("AZ-ERROR=no-old-program"));
    untouched(&bed, "no old program");
}

#[test]
fn a_step_forward_stops_when_another_computer_went_back() {
    let steps = || [("stop", Upgrade::script(STOP, &[("BASELINE_AGAIN", "")])), ("backup", backup()), ("start", Upgrade::script(START, &[]))];
    for (step, script) in steps() {
        // the way back ended: the marker is gone and the old server runs
        let bed = Bed::new();
        let ran = bed.run(&script);
        assert!(ran.code == 37 && ran.said.contains("AZ-ERROR=no-marker"), "{step}: {}", ran.said);
        // it was begun and is looked at right now
        bed.marker("backed-up", "ROLLBACK=1\n");
        let before = bed.marker_text();
        let ran = bed.run(&script);
        assert!(ran.code == 37 && ran.said.contains("AZ-ERROR=meanwhile"), "{step}: {}", ran.said);
        assert_eq!((bed.marker_text(), fs::read_to_string(bed.at("service")).unwrap()), (before, "active\n".to_string()), "{step} left the old server alone");
        assert!(bed.starts().is_empty() && !bed.at("backups").join(OLD).exists(), "{step}");
    }
}

#[test]
fn a_second_computer_neither_stops_the_new_server_nor_copies_its_data() {
    let hold = || Upgrade::script(HOLD, &[("FROM", &sh_quote(OLD)), ("TO", &sh_quote(NEW)), ("BASELINE", "'{}'")]);
    let bed = Bed::copied();
    let copy = fs::read_to_string(bed.at("backups").join(OLD).join("bin-target")).unwrap();
    // the first computer went on: the new server runs and changes the data
    bed.link(NEW);
    bed.marker("started", &bed.backup_line());
    bed.service("active");
    for (step, script) in [("stop", Upgrade::script(STOP, &[("BASELINE_AGAIN", "")])), ("backup", backup()), ("hold", hold())] {
        let ran = bed.run(&script);
        assert!(ran.code == 37 && ran.said.contains("AZ-ERROR=meanwhile"), "{step}: {}", ran.said);
        assert_eq!(fs::read_to_string(bed.at("service")).unwrap(), "active\n", "{step}");
        assert_eq!(fs::read_to_string(bed.at("backups").join(OLD).join("bin-target")).unwrap(), copy, "{step}: the good copy stays where it is");
    }
    // it ended: a late first step does not begin an upgrade of the new server
    fs::remove_file(bed.at("backups/upgrade.state")).unwrap();
    assert_eq!(bed.run(&hold()).code, 37);
    assert!(!bed.at("backups/upgrade.state").exists());
    // and on the old release it begins one
    let bed = Bed::new();
    bed.ok(&hold());
    assert!(bed.marker_text().contains("STAGE=held"));
}

#[test]
fn a_copy_that_could_not_be_finished_leaves_the_room_it_took() {
    let bed = Bed::new();
    bed.marker("held", "");
    bed.ok(&Upgrade::script(STOP, &[("BASELINE_AGAIN", "")]));
    // the disk is full in the middle of the copy
    program(&bed.at("bin/cp"), "#!/bin/sh\nfor T; do :; done; mkdir -p \"$T\"; echo half > \"$T/a\"; echo 'No space left on device' >&2; exit 1\n");
    let ran = bed.run(&backup());
    assert!(ran.code == 33 && ran.said.contains("AZ-ERROR=backup-count"), "{}", ran.said);
    assert!(!bed.at("backups").join(format!("{OLD}.partial")).exists());
    // one an older app or a cut connection left behind goes with the way back, and the old server runs again
    fs::create_dir_all(bed.at("backups").join(format!("{OLD}.partial"))).unwrap();
    bed.ok(&rollback("0"));
    assert!(!bed.at("backups").join(format!("{OLD}.partial")).exists());
    assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old".to_string()));
    assert_eq!(bed.starts(), [format!("start {OLD} oldoldold")]);
}

#[test]
fn a_copy_that_was_deleted_after_it_was_put_back_is_not_missed() {
    let bed = Bed::copied();
    bed.link(NEW);
    bed.marker("started", &bed.backup_line());
    bed.ok(&rollback("1"));
    // the answer was lost; the user sees the old server run and makes room
    fs::remove_dir_all(bed.at("backups").join(OLD)).unwrap();
    fs::write(bed.at("lib/data/d"), "later").unwrap();
    bed.ok(&rollback("1"));
    assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old d=later".to_string()));
}

#[test]
fn the_baseline_is_written_again_in_one_step_whatever_is_in_it() {
    let bed = Bed::new();
    bed.marker("held", "");
    let odd = Baseline { version: "1|2&3\\4\"'5".to_string(), domains: vec!["example.org".to_string()], ..Baseline::default() };
    let line = baseline_again(&serde_json::to_string(&odd).unwrap());
    assert_eq!(line.lines().count(), 1, "nothing can break off in between: {line}");
    bed.ok(&Upgrade::script(STOP, &[("BASELINE_AGAIN", &line)]));
    let text = bed.marker_text();
    assert_eq!(text.lines().filter(|l| l.starts_with("BASELINE=")).count(), 1, "{text}");
    let shown: String = text.lines().map(|l| format!("M_{l}\n")).collect();
    let marker = parse_marker(&shown, &Limits::default()).unwrap().unwrap();
    assert_eq!((marker.baseline, marker.stage), (odd, Stage::Stopped));
}

#[test]
fn data_in_another_place_is_not_copied_and_the_look_says_so() {
    let place = |bed: &Bed| parse_preflight(&bed.ok(&Upgrade::script(PREFLIGHT, &[])), &Limits::default()).unwrap().place;
    let bed = Bed::new();
    assert_eq!(place(&bed), None);
    // the mail was moved to a bigger disk
    fs::rename(bed.at("lib/data"), bed.at("bigger")).unwrap();
    symlink(bed.at("bigger"), bed.at("lib/data")).unwrap();
    assert_eq!(place(&bed), Some(bed.at("lib/data").display().to_string()));
    bed.marker("stopped", "");
    bed.service("inactive");
    let ran = bed.run(&backup());
    assert!(ran.code == 38 && ran.said.contains("AZ-ERROR=place:") && !bed.at("backups").join(OLD).exists(), "{}", ran.said);
    // the configuration names another place
    let bed = Bed::new();
    fs::write(bed.at("etc/config.json"), r#"{"@type":"PostgreSql","host":"db.example"}"#).unwrap();
    assert_eq!(place(&bed), Some(bed.at("etc/config.json").display().to_string()));
}

#[test]
fn a_way_back_that_an_older_app_left_half_done_is_finished() {
    // the older app moved the data of the failed try first, then copied into place, and broke off there
    let bed = Bed::copied();
    let kept = bed.at("backups").join(format!("failed-{NEW}-{STARTED}"));
    fs::create_dir_all(kept.join("var-lib-stalwart/data")).unwrap();
    fs::write(kept.join("var-lib-stalwart/data/a"), "new").unwrap();
    fs::write(kept.join(".moved"), "").unwrap();
    for name in ["b", "c"] {
        fs::remove_file(bed.at("lib/data").join(name)).unwrap();
    }
    bed.marker("started", &format!("{}ROLLBACK=1\n", bed.backup_line()));
    bed.ok(&rollback("1"));
    assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old".to_string()));
    assert_eq!(fs::read_to_string(kept.join("var-lib-stalwart/data/a")).unwrap(), "new", "the data of the failed try is still there");
}

#[test]
fn a_way_back_that_an_older_app_had_finished_is_not_done_again() {
    // the older app called its way back failed, although the old server ran: the marker stayed, and mail came in for days
    let bed = Bed::copied();
    let kept = bed.at("backups").join(format!("failed-{NEW}-{STARTED}"));
    fs::create_dir_all(kept.join("var-lib-stalwart/data")).unwrap();
    fs::write(kept.join(".moved"), "").unwrap();
    bed.service("active");
    fs::write(bed.at("lib/data/d"), "later").unwrap();
    bed.marker("started", &format!("{}ROLLBACK=1\n", bed.backup_line()));
    for press in 1..=2 {
        bed.ok(&rollback("1"));
        assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old d=later".to_string()), "press {press}");
    }
}
