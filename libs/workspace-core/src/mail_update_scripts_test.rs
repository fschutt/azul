//! The scripts of the update in a real `sh`: every folder of the server is in a folder of the test, `systemctl` is a stand-in that writes down what it was
//! told, and `cp` and `mv` can break off as they do when a computer is switched off. The computer that runs the test stays as it is, and nothing needs root.

use super::*;
use crate::stalwart_plan::{sh_quote, values};
use azul_storage::testing::TempDir;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

const OLD: &str = "v1.3.2-v2.0.1";
const NEW: &str = "v1.4.0-v2.0.1";
const RUN: &str = "1700000000000-42";

/// The number of the user `stalwart` on the server of the test, and of somebody else.
const STALWART: u32 = 998;
const SOMEBODY: u32 = 1000;
/// `127.0.0.1:8080` and port 22 on every address, as `/proc/net/tcp` writes them.
const ADMIN: &str = "0100007F:1F90";
const SSH: &str = "00000000:0016";
/// Every IPv6 address.
const ALL6: &str = "00000000000000000000000000000000";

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
        let bed = Bed { dir: TempDir::new("mail-update-scripts") };
        for folder in ["bin", "opt/releases", "backups", "lib/data", "etc/tls", "unit"] {
            fs::create_dir_all(bed.at(folder)).unwrap();
        }
        for release in [OLD, NEW] {
            fs::create_dir_all(bed.at("opt/releases").join(release)).unwrap();
            program(&bed.at("opt/releases").join(release).join("stalwart"), "#!/bin/sh\n");
            let folder = bed.at("opt/releases").join(release);
            assert!(Command::new("sh").args(["-c", "sha256sum stalwart > SHA256SUMS"]).current_dir(folder).status().unwrap().success());
        }
        for name in ["a", "b", "c"] {
            fs::write(bed.at("lib/data").join(name), "old").unwrap();
        }
        fs::write(bed.at("etc/config.json"), format!("{{\"@type\":\"RocksDb\",\"path\":\"{}\"}}", bed.at("lib/data").display())).unwrap();
        fs::write(bed.at("unit/stalwart.service"), "[Unit]\n").unwrap();
        bed.link(OLD);
        bed.service("active");
        bed.listen(&[(SSH, 0), (ADMIN, STALWART)]);
        program(&bed.at("bin/id"), &format!("#!/bin/sh\nif [ \"$2\" = stalwart ]; then echo {STALWART}; else exec /usr/bin/id \"$@\"; fi\n"));
        program(&bed.at("bin/sudo"), "#!/bin/sh\n[ \"$1\" = -n ] && shift\nexec \"$@\"\n");
        let at = bed.at("").display().to_string();
        let at = at.trim_end_matches('/');
        // a start is written down with the program and the mail the server finds
        program(
            &bed.at("bin/systemctl"),
            &format!("#!/bin/sh\ncase \"$1\" in\n  is-active) cat '{at}/service' ;;\n  stop) echo inactive > '{at}/service' ;;\n  start|restart) echo active > '{at}/service'; L=$(readlink '{at}/opt/bin'); echo \"$1 ${{L##*/}} $(cat '{at}'/lib/data/* 2>/dev/null | tr -d '\\n')\" >> '{at}/starts' ;;\n  show) cat '{at}/pid' 2>/dev/null || echo 0 ;;\nesac\n"),
        );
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

    /// What the kernel says about the sockets that wait for connections: the address with the port, and the number of the user.
    fn listen(&self, sockets: &[(&str, u32)]) {
        let table = |is_v6: bool| {
            let head = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n".to_string();
            let mine = sockets.iter().filter(|(at, _)| (at.len() > 13) == is_v6);
            mine.fold(head, |text, (at, user)| format!("{text}   0: {at} 00000000:0000 0A 00000000:00000000 00:00000000 00000000  {user}        0 11097 1 00000000695cf427 100 0 0 10 0\n"))
        };
        fs::write(self.at("tcp"), table(false)).unwrap();
        fs::write(self.at("tcp6"), table(true)).unwrap();
    }

    fn service(&self, state: &str) {
        fs::write(self.at("service"), format!("{state}\n")).unwrap();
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
        let mut script = script.replace("/etc/systemd/system/", &format!("{}/", self.at("unit").display())).replace("/run/systemd/system.control/", &format!("{}/", self.at("live").display()));
        for (from, to) in [("/proc/net/tcp", "tcp"), ("/var/backups/azlin", "backups"), ("/var/lib/stalwart", "lib"), ("/etc/stalwart", "etc"), ("/opt/stalwart", "opt")] {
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

    /// The update up to the copy: the server is stopped, closed and copied.
    fn copied() -> Bed {
        let bed = Bed::new();
        bed.ok(&script(CLOSE, &[]));
        bed.ok(&keep());
        bed
    }

    /// The new version runs, and it changed the data.
    fn updated() -> Bed {
        let bed = Bed::copied();
        bed.ok(&put_in());
        fs::write(bed.at("lib/data/a"), "new").unwrap();
        fs::write(bed.at("etc/new"), "a setting of the new version").unwrap();
        bed
    }

    /// The copy with what the new version left behind.
    fn failed(&self) -> PathBuf {
        self.at("backups").join(format!("failed-{NEW}-{RUN}"))
    }

    fn hold(&self) -> bool {
        self.at("unit/stalwart.service.d/azlin-hold.conf").exists()
    }

    fn door(&self, script: &str) -> String {
        values(&self.ok(script), "AZ-DOOR", 200).into_iter().next_back().unwrap_or_default().to_string()
    }

    /// One address, on which the server answers as long as the process that runs has no rule. A process gets the rule of the files when it starts, and
    /// `set-property` changes it while it runs, unless this systemd cannot (`stiff`). With `leaks` the rule holds nobody out.
    fn has_doors(&self) {
        let at = self.at("").display().to_string();
        let at = at.trim_end_matches('/');
        program(&self.at("bin/ip"), "#!/bin/sh\necho '2: eth0    inet 203.0.113.7/24 scope global eth0'\n");
        // port 25 over IPv6 and IPv4, 465 over IPv4, the administration for this computer alone, and azproxy on 443
        self.listen(&[(SSH, 0), (ADMIN, STALWART), ("00000000000000000000000001000000:1F90", STALWART), (&format!("{ALL6}:0019"), STALWART), ("00000000:01D1", STALWART), (&format!("{ALL6}:01BB"), SOMEBODY)]);
        let systemctl = fs::read_to_string(self.at("bin/systemctl")).unwrap();
        let rules = format!(
            "set-property) [ -e '{at}/stiff' ] && exit 1; mkdir -p '{at}/live/stalwart.service.d'; for f in Deny Allow; do echo x > \"{at}/live/stalwart.service.d/50-IPAddress$f.conf\"; done; rm -f '{at}/ruled' ;;\n  start|restart) if [ -e '{at}/unit/stalwart.service.d/azlin-hold.conf' ]; then : > '{at}/ruled'; else rm -f '{at}/ruled'; fi;"
        );
        program(&self.at("bin/systemctl"), &systemctl.replace("start|restart)", &rules));
        program(&self.at("bin/curl"), &format!("#!/bin/sh\n[ \"$(cat '{at}/service')\" = active ] || {{ printf 000; exit 7; }}\ncase \"$*\" in\n  *time_connect*203.0.113.7:443*) printf 0.001 ;;\n  *time_connect*203.0.113.7*) if [ -e '{at}/ruled' ] && [ ! -e '{at}/leaks' ]; then printf 0.000000; exit 7; else printf 0.001; fi ;;\n  *time_connect*) printf 0.001 ;;\n  *) printf 200 ;;\nesac\n"));
    }
}

fn keep() -> String {
    script(KEEP, &[("FROM", &sh_quote(OLD))])
}

fn put_in() -> String {
    script(PUT_IN, &[("FROM", &sh_quote(OLD)), ("TO", &sh_quote(NEW))])
}

fn put_back() -> String {
    way_back(PUT_BACK, &sh_quote(OLD), &sh_quote(NEW), &sh_quote(RUN))
}

fn may_go_back() -> String {
    way_back(MAY_GO_BACK, &sh_quote(OLD), &sh_quote(NEW), &sh_quote(RUN))
}

fn start() -> String {
    script(START, &[("READY_SECONDS", "3")])
}

/// The value of one line of the look before an update.
fn look(bed: &Bed, key: &str) -> String {
    values(&bed.ok(&script(LOOK, &[])), key, 200).first().map(|value| value.trim().to_string()).unwrap_or_else(|| panic!("{key}"))
}

#[test]
fn a_copy_is_whole_and_only_made_of_a_server_that_is_stopped() {
    let bed = Bed::new();
    let ran = bed.run(&keep());
    assert!(ran.code == 25 && ran.said.contains("AZ-ERROR=not-held") && !bed.at("backups").join(OLD).exists(), "{}", ran.said);
    let bed = Bed::copied();
    let copy = bed.at("backups").join(OLD);
    assert_eq!(fs::read_dir(copy.join("var-lib-stalwart/data")).unwrap().count(), 3);
    assert!(copy.join("files").exists() && copy.join("stalwart.service").exists() && copy.join("etc-stalwart/config.json").exists());
    // the copy of an earlier update of the same version moves aside
    let said = bed.ok(&keep());
    assert!(said.contains(&format!("AZ-COPY={}", copy.display())), "{said}");
    assert_eq!(fs::read_dir(bed.at("backups")).unwrap().count(), 2);
}

#[test]
fn a_copy_that_could_not_be_finished_leaves_the_room_it_took() {
    let bed = Bed::new();
    bed.ok(&script(CLOSE, &[]));
    // the disk is full in the middle of the copy
    program(&bed.at("bin/cp"), "#!/bin/sh\nfor T; do :; done; mkdir -p \"$T\"; echo half > \"$T/a\"; echo 'No space left on device' >&2; exit 1\n");
    let ran = bed.run(&keep());
    assert!(ran.code == 33 && ran.said.contains("AZ-ERROR=copy"), "{}", ran.said);
    assert_eq!(fs::read_dir(bed.at("backups")).unwrap().count(), 0);
}

#[test]
fn data_in_another_place_is_not_copied_and_the_look_says_so() {
    let bed = Bed::new();
    assert_eq!(look(&bed, "PLACE"), "");
    // the mail was moved to a bigger disk
    fs::rename(bed.at("lib/data"), bed.at("bigger")).unwrap();
    symlink(bed.at("bigger"), bed.at("lib/data")).unwrap();
    assert_eq!(look(&bed, "PLACE"), bed.at("lib/data").display().to_string());
    bed.service("inactive");
    let ran = bed.run(&keep());
    assert!(ran.code == 38 && ran.said.contains("AZ-ERROR=place:") && !bed.at("backups").join(OLD).exists(), "{}", ran.said);
    // the settings name another place
    let bed = Bed::new();
    fs::write(bed.at("etc/config.json"), r#"{"@type":"PostgreSql","host":"db.example"}"#).unwrap();
    assert_eq!(look(&bed, "PLACE"), bed.at("etc/config.json").display().to_string());
}

#[test]
fn a_size_that_could_not_be_asked_is_an_empty_line_and_no_zero() {
    let bed = Bed::new();
    assert!(look(&bed, "DATA_KB").parse::<u64>().is_ok() && look(&bed, "FREE_COPIES_KB").parse::<u64>().is_ok());
    for name in ["du", "df"] {
        program(&bed.at("bin").join(name), "#!/bin/sh\nexit 1\n");
    }
    assert_eq!([look(&bed, "DATA_KB"), look(&bed, "FREE_COPIES_KB")], ["", ""]);
}

#[test]
fn the_new_version_is_put_in_only_with_a_copy_and_as_it_was_fetched() {
    let bed = Bed::new();
    let ran = bed.run(&put_in());
    assert!(ran.code == 25 && ran.said.contains("AZ-ERROR=not-held"), "{}", ran.said);
    bed.service("inactive");
    let ran = bed.run(&put_in());
    assert!(ran.code == 35 && ran.said.contains("AZ-ERROR=no-copy:"), "{}", ran.said);
    let bed = Bed::copied();
    program(&bed.at("opt/releases").join(NEW).join("stalwart"), "#!/bin/sh\n# another one\n");
    let ran = bed.run(&put_in());
    assert!(ran.code == 26 && ran.said.contains("AZ-ERROR=new-program"), "{}", ran.said);
    assert_eq!((bed.linked(), bed.starts().len()), (OLD.to_string(), 0));
}

#[test]
fn the_new_version_starts_for_this_computer_only() {
    let bed = Bed::copied();
    // the stand-in writes down whether the unit keeps everybody else out at the moment of the start
    let systemctl = fs::read_to_string(bed.at("bin/systemctl")).unwrap();
    let noted = format!("start|restart) grep -rhs IPAddress '{}' >> '{}';", bed.at("unit").display(), bed.at("held").display());
    program(&bed.at("bin/systemctl"), &systemctl.replace("start|restart)", &noted));
    bed.ok(&put_in());
    assert_eq!((bed.linked(), bed.starts()), (NEW.to_string(), vec![format!("start {NEW} oldoldold")]));
    assert_eq!(fs::read_to_string(bed.at("held")).unwrap(), "IPAddressDeny=any\nIPAddressAllow=localhost\n");
}

#[test]
fn going_back_puts_the_copy_in_place_and_keeps_the_data_of_the_failed_try() {
    let bed = Bed::updated();
    bed.ok(&may_go_back());
    bed.ok(&put_back());
    assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old".to_string()));
    assert_eq!(fs::read_to_string(bed.failed().join("var-lib-stalwart/data/a")).unwrap(), "new");
    assert!(bed.failed().join("etc-stalwart/new").exists() && !bed.at("etc/new").exists() && bed.hold());
    assert_eq!(bed.starts().len(), 1, "it is started by a step of its own");
    bed.ok(&start());
    assert_eq!(bed.starts().last().unwrap(), &format!("start {OLD} oldoldold"));
}

#[test]
fn a_way_back_that_breaks_off_anywhere_is_finished_by_the_next_one() {
    let before = ["cp 1", "cp 2", "cp 3", "mv 1", "mv 2", "mv 3", "mv 4", "mv 5", "mv 6"].map(str::to_string);
    let after = before.clone().map(|call| format!("after {call}"));
    for broken in before.iter().chain(&after) {
        let bed = Bed::updated();
        for name in ["n-cp", "n-mv"] {
            let _none = fs::remove_file(bed.at(name));
        }
        fs::write(bed.at("breaks"), broken).unwrap();
        let first = bed.run(&put_back());
        assert_ne!(first.code, 0, "{broken} breaks the first run: {}", first.said);
        // the computer starts again: whatever program is linked starts on the data that is there
        if bed.at("opt/bin/stalwart").exists() {
            let found = (bed.linked(), bed.mail());
            assert!(found == (OLD.to_string(), "a=old b=old c=old".to_string()) || found == (NEW.to_string(), "a=new b=old c=old".to_string()), "{broken}: {found:?}");
        }
        bed.ok(&put_back());
        assert_eq!((bed.linked(), bed.mail()), (OLD.to_string(), "a=old b=old c=old".to_string()), "{broken}");
        assert_eq!(fs::read_to_string(bed.failed().join("var-lib-stalwart/data/a")).unwrap(), "new", "{broken}: the data of the failed try is kept");
        assert!(bed.failed().join("etc-stalwart/new").exists() && !bed.at("etc/new").exists(), "{broken}");
        assert!(!bed.at("lib.azlin-partial").exists() && !bed.at("etc.azlin-partial").exists(), "{broken}");
        assert!(!bed.at(&format!("lib.failed-{RUN}")).exists(), "{broken}");
        // its end was lost as well: it changes nothing more
        bed.ok(&put_back());
        assert_eq!(bed.mail(), "a=old b=old c=old", "{broken}");
        assert_eq!(fs::read_to_string(bed.failed().join("var-lib-stalwart/data/a")).unwrap(), "new", "{broken}");
    }
}

#[test]
fn a_new_version_that_never_wrote_leaves_nothing_to_put_back() {
    let bed = Bed::copied();
    bed.ok(&put_in());
    let _none = fs::remove_file(bed.at("n-mv"));
    bed.ok(&put_back());
    assert_eq!((bed.linked(), bed.mail(), bed.failed().exists(), bed.at("n-mv").exists()), (OLD.to_string(), "a=old b=old c=old".to_string(), false, false));
}

#[test]
fn a_way_back_that_cannot_work_is_told_while_the_new_version_goes_on() {
    let untouched = |bed: &Bed, code: i32, says: &str| {
        for script in [may_go_back(), put_back()] {
            let ran = bed.run(&script);
            assert!(ran.code == code && ran.said.contains(says), "{says}: {} {}", ran.code, ran.said);
            assert_eq!((bed.linked(), bed.mail(), bed.failed().exists()), (NEW.to_string(), "a=new b=old c=old".to_string(), false), "{says}");
            if script.contains("may-go-back") {
                assert_eq!(fs::read_to_string(bed.at("service")).unwrap(), "active\n", "{says}: the question stops nobody's mail");
            }
        }
    };
    let bed = Bed::updated();
    fs::write(bed.at("full"), "").unwrap();
    untouched(&bed, 39, "AZ-ERROR=no-room:");
    let bed = Bed::updated();
    program(&bed.at("bin/df"), "#!/bin/sh\nexit 1\n");
    untouched(&bed, 39, "AZ-ERROR=room-not-known");
    let bed = Bed::updated();
    fs::rename(bed.at("backups").join(OLD).join("var-lib-stalwart"), bed.at("elsewhere")).unwrap();
    untouched(&bed, 35, "AZ-ERROR=no-copy:");
    // the link is there, not the mail
    symlink(bed.at("lib"), bed.at("backups").join(OLD).join("var-lib-stalwart")).unwrap();
    untouched(&bed, 35, "AZ-ERROR=no-copy:");
    // a disk was mounted on the folder of the mail: it cannot be renamed
    let bed = Bed::updated();
    fs::write(bed.at("mounted"), bed.at("lib").display().to_string()).unwrap();
    untouched(&bed, 38, "AZ-ERROR=place:");
    let bed = Bed::updated();
    fs::rename(bed.at("opt/releases").join(OLD), bed.at("gone")).unwrap();
    untouched(&bed, 32, "AZ-ERROR=no-old-program");
}

#[test]
fn an_answer_nobody_understands_is_not_a_server_that_is_stopped() {
    let bed = Bed::new();
    // systemd does not say how the service is
    program(&bed.at("bin/systemctl"), "#!/bin/sh\n[ \"$1\" = is-active ] && echo unknown\nexit 0\n");
    program(&bed.at("bin/sleep"), "#!/bin/sh\n");
    let ran = bed.run(&script(CLOSE, &[]));
    assert!(ran.code == 31 && ran.said.contains("AZ-ERROR=not-known"), "{}", ran.said);
    let ran = bed.run(&keep());
    assert!(ran.code != 0 && !bed.at("backups").join(OLD).exists(), "no copy of data that may be written to: {}", ran.said);
    assert_eq!(bed.door(&script(DOOR, &[])), "unknown:service");
}

#[test]
fn the_server_is_closed_from_its_stop_to_its_opening() {
    let bed = Bed::new();
    bed.has_doors();
    assert_eq!(bed.door(&script(DOOR, &[])), "open:203.0.113.7:25");
    assert_eq!(bed.door(&script(CLOSE, &[])), "stopped");
    bed.ok(&keep());
    bed.ok(&put_in());
    // azproxy answers on port 443 of this computer: that is not the mail server
    assert_eq!(bed.door(&script(DOOR, &[])), "shut");
    let before = bed.starts();
    assert_eq!(bed.door(&script(OPEN, &[])), "open:203.0.113.7:25");
    assert!(!bed.hold() && !bed.at("live/stalwart.service.d").exists(), "the next start is an ordinary one");
    assert_eq!(bed.starts(), before, "the server that was tested goes on");
}

#[test]
fn a_rule_that_stays_is_lifted_by_a_new_start() {
    let bed = Bed::new();
    bed.has_doors();
    fs::write(bed.at("stiff"), "").unwrap();
    bed.ok(&script(CLOSE, &[]));
    bed.ok(&keep());
    bed.ok(&put_in());
    let before = bed.starts().len();
    assert_eq!(bed.door(&script(OPEN, &[])), "open:203.0.113.7:25");
    assert!(bed.starts().len() == before + 1 && !bed.at("ruled").exists());
}

#[test]
fn a_door_is_shut_only_when_the_question_itself_works() {
    let closed = || {
        let bed = Bed::new();
        bed.has_doors();
        bed.ok(&script(CLOSE, &[]));
        bed.ok(&keep());
        bed.ok(&put_in());
        bed
    };
    let door = |bed: &Bed| bed.door(&script(DOOR, &[]));
    let bed = closed();
    assert_eq!(door(&bed), "shut");
    fs::write(bed.at("leaks"), "").unwrap();
    assert_eq!(door(&bed), "open:203.0.113.7:25");
    // a program that is missing or says nothing
    for (name, says) in [("ip", "unknown:addresses"), ("id", "unknown:ports"), ("curl", "unknown:silent")] {
        let bed = closed();
        program(&bed.at("bin").join(name), "#!/bin/sh\nexit 127\n");
        assert_eq!(door(&bed), says);
    }
}

#[test]
fn others_are_asked_over_both_kinds_of_address() {
    let bed = Bed::new();
    bed.has_doors();
    program(&bed.at("bin/ip"), "#!/bin/sh\necho '2: eth0    inet 203.0.113.7/24 scope global eth0'\necho '2: eth0    inet6 2001:db8::7/64 scope global'\n");
    program(&bed.at("bin/curl"), "#!/bin/sh\ncase \"$*\" in\n  *time_connect*2001*:465*) printf 0.000000; exit 7 ;;\n  *time_connect*) printf 0.001 ;;\n  *smtps:*) exit 60 ;;\nesac\n");
    let said = bed.ok(&script(OUTSIDE, &[("MAIL_HOST", "'mail.example.org'")]));
    assert_eq!(values(&said, "AZ-PORT", 40), ["25 4 yes", "25 6 yes", "465 4 yes", "465 6 no"]);
    assert_eq!(values(&said, "AZ-CERT", 6), ["60", "0", "0"]);
}

#[test]
fn a_start_waits_until_the_server_is_ready_and_not_for_one_that_ended() {
    let bed = Bed::copied();
    bed.ok(&start());
    assert_eq!(bed.starts(), [format!("start {OLD} oldoldold")]);
    // it ends at once
    let systemctl = fs::read_to_string(bed.at("bin/systemctl")).unwrap();
    program(&bed.at("bin/systemctl"), &systemctl.replace("echo active >", "echo failed >"));
    bed.service("inactive");
    let ran = bed.run(&start());
    assert!(ran.code == 42 && ran.said.contains("AZ-ERROR=not-ready:failed"), "{}", ran.said);
    // it runs and is not ready
    bed.service("active");
    program(&bed.at("bin/systemctl"), &systemctl);
    program(&bed.at("bin/curl"), "#!/bin/sh\nprintf 503\n");
    let ran = bed.run(&start());
    assert!(ran.code == 42 && ran.said.contains("AZ-ERROR=not-ready:active"), "{}", ran.said);
}

#[test]
fn a_program_of_somebody_else_on_the_port_of_the_administration_is_not_the_mail_server() {
    let bed = Bed::new();
    program(&bed.at("bin/sleep"), "#!/bin/sh\n");
    let who = |sockets: &[(&str, u32)]| {
        bed.listen(sockets);
        values(&bed.ok(&script(ADMINISTRATION, &[])), "AZ-ADMINISTRATION", 20).join(" ")
    };
    let all6 = format!("{ALL6}:1F90");
    let mapped = "0000000000000000FFFF00000100007F:1F90";
    assert_eq!(who(&[(SSH, 0), (ADMIN, STALWART)]), "own");
    assert_eq!(who(&[(SSH, 0), (ADMIN, SOMEBODY)]), "other");
    assert_eq!(who(&[(SSH, 0), (mapped, SOMEBODY)]), "other");
    // the recovery mode listens on every address
    assert_eq!([who(&[(SSH, 0), (&all6, STALWART)]), who(&[(SSH, 0), (&all6, SOMEBODY)])], ["own", "other"]);
    // what goes to 127.0.0.1 gets to the listener with exactly this address
    assert_eq!(who(&[(SSH, 0), (ADMIN, STALWART), (&all6, SOMEBODY)]), "own");
    assert_eq!(who(&[(SSH, 0), (ADMIN, SOMEBODY), (&all6, STALWART)]), "other");
    assert_eq!([who(&[(SSH, 0)]), who(&[])], ["nobody", "unknown"]);
    // the port answers 200, and it is not the mail server: nobody waits for the rest
    bed.listen(&[(SSH, 0), (ADMIN, SOMEBODY)]);
    let ran = bed.run(&start());
    assert!(ran.code == 42 && ran.said.contains("AZ-ERROR=not-ready:active"), "{}", ran.said);
}

#[test]
fn what_a_script_writes_is_read_by_root_alone() {
    for text in [LOOK, ADMINISTRATION, SIZE, CLOSE, DOOR, KEEP, PUT_IN, PUT_BACK, MAY_GO_BACK, START, OPEN, OUTSIDE, END].map(|text| way_back(text, "OLD", "NEW", "RUN")) {
        assert_eq!(text.lines().nth(1), Some("umask 077"), "{text}");
    }
    // the account that signs in lets others read its new files
    let bed = Bed::new();
    for text in [script(CLOSE, &[]), keep(), put_in(), script(END, &[("FROM", &sh_quote(OLD)), ("RESULT", "'done'")])] {
        bed.ok(&format!("umask 022\n{text}"));
    }
    let mode = |path: &str| fs::metadata(bed.at(path)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("backups"), 0o700);
    for file in ["files", "bin-target"] {
        assert_eq!(mode(&format!("backups/{OLD}/{file}")), 0o600, "{file}");
    }
    assert_eq!(mode("backups/updates.log"), 0o600);
    // systemd shows the settings of a service to everybody
    assert_eq!([mode("unit/stalwart.service.d"), mode("unit/stalwart.service.d/azlin-hold.conf")], [0o755, 0o644]);
}

#[test]
fn the_look_says_whether_the_system_can_keep_others_out() {
    let bed = Bed::new();
    program(&bed.at("bin/ip"), "#!/bin/sh\necho '2: eth0    inet 203.0.113.7/24 scope global eth0'\necho '2: eth0    inet6 2001:db8::7/64 scope global'\n");
    program(&bed.at("bin/curl"), "#!/bin/sh\nif [ -n \"$RULED\" ]; then printf 0.000000; exit 7; fi\nprintf 0.001\n");
    // the rule holds
    program(&bed.at("bin/systemd-run"), "#!/bin/sh\nwhile [ \"$1\" != curl ]; do shift; done\nRULED=1 exec \"$@\"\n");
    assert_eq!(look(&bed, "HOLD"), "yes");
    // it changes nothing for one of the two addresses
    program(&bed.at("bin/systemd-run"), "#!/bin/sh\nwhile [ \"$1\" != curl ]; do shift; done\ncase \"$*\" in *2001*) ;; *) RULED=1; export RULED ;; esac\nexec \"$@\"\n");
    assert_eq!(look(&bed, "HOLD"), "no");
    // the system knows no such rule: a program that did not run is not one that was held
    program(&bed.at("bin/systemd-run"), "#!/bin/sh\necho 'Unknown assignment' >&2\nexit 1\n");
    assert_eq!(look(&bed, "HOLD"), "no");
    // no address to try it on
    program(&bed.at("bin/ip"), "#!/bin/sh\n");
    assert_eq!(look(&bed, "HOLD"), "no");
}

#[test]
fn the_scripts_delete_only_what_they_made() {
    let all = [LOOK, ADMINISTRATION, SIZE, CLOSE, DOOR, KEEP, PUT_IN, PUT_BACK, MAY_GO_BACK, START, OPEN, OUTSIDE, END].map(|text| way_back(text, "OLD", "NEW", "RUN"));
    let mut deleted: Vec<String> = all.iter().flat_map(|text| text.lines()).filter(|line| line.contains("rm -")).map(|line| line.trim().to_string()).collect();
    deleted.sort();
    deleted.dedup();
    assert_eq!(
        deleted,
        [
            "$SUDO rm -f /etc/systemd/system/stalwart.service.d/azlin-hold.conf",
            "$SUDO rm -f /run/systemd/system.control/stalwart.service.d/50-IPAddressDeny.conf /run/systemd/system.control/stalwart.service.d/50-IPAddressAllow.conf",
            "$SUDO rm -rf \"$2.azlin-partial\"",
            "$SUDO rm -rf \"$B.partial\"",
            "$SUDO rm -rf \"$B.partial\" /etc/stalwart.azlin-partial /var/lib/stalwart.azlin-partial",
            "$SUDO rm -rf /var/backups/azlin/OLD.partial",
        ]
    );
    for text in &all {
        assert!(!text.contains("@@") || text.contains("@@MAIL_HOST@@") || text.contains("@@READY_SECONDS@@") || text.contains("@@RESULT@@"), "a place that nobody filled: {text}");
    }
}
