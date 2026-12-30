use std::{io::Write, path::PathBuf, process::{Command, Stdio}};

use azul_storage::testing::TempDir;

use super::*;
use crate::{access::model::{AccountUse, Names, Sessions}, ssh::{HostKey, Output}, words::Outcome};

const KEEP: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA azlin-workspace";
const CLARA: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB";
const BEN: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgIC";

/// Runs the script in the `sh` of this computer with a home of its own.
struct LocalSh {
    home: PathBuf,
    /// The sshd processes in `/proc`, as `pid ppid command line` lines. Never what runs on this computer.
    processes: String,
    /// As root: `getent` names two users with homes of the test, `journalctl` says `log`, and `kill` only writes
    /// down whom it was to end.
    root: Option<String>,
    /// As root: the process ids of the user `deploy`.
    programs: Vec<u32>,
    list: ProcessList,
    /// Whether those programs exit when they get a signal.
    ending: Ending,
    /// What a program of `deploy` does to the key file while the script runs.
    meddles: Meddles,
    settings: Settings,
}

/// How `sshd -T` answers.
enum Settings {
    KeysOnly,
    Fail,
}

/// What the script finds in `/proc`.
enum ProcessList {
    Whole,
    /// The folder is empty, as in a container without `/proc`.
    Missing,
    /// The processes are listed, but the command line of sshd cannot be read.
    NoCommandLines,
}

enum Ending {
    Ends,
    Stays,
}

enum Meddles {
    Never,
    /// It replaces each new file with a link to the key file of root.
    PutsLinks,
    /// It restores the old key file a few seconds after the change.
    WritesBack,
}

fn program(path: &std::path::Path, text: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

impl LocalSh {
    /// Stand-ins for the programs of a server on which the script is root. The folder `root` stands for the home folder of root. `as-root`
    /// renames it to `root` while its command runs, and `setpriv` renames it to `root.closed` while its command runs. A command that runs as
    /// a user therefore cannot open it, just as on a real server.
    fn root_programs(&self, log: &str) {
        let (home, bin) = (self.home.display(), self.home.join("bin"));
        std::fs::create_dir_all(self.home.join("root.closed/.ssh")).unwrap();
        program(&bin.join("as-root"), &format!("if [ -d '{home}/root.closed' ]; then mv '{home}/root.closed' '{home}/root'; \"$@\"; C=$?; mv '{home}/root' '{home}/root.closed'; exit $C; fi\nexec \"$@\""));
        program(
            &bin.join("setpriv"),
            &format!(
                "if [ \"$1\" = --help ]; then echo ' --reuid <uid>'; exit 0; fi\necho \"$2\" >> '{home}/became'\nwhile [ \"$1\" != -- ]; do shift; done; shift\n\
                 mv '{home}/root' '{home}/root.closed'; \"$@\"; C=$?; mv '{home}/root.closed' '{home}/root'; exit $C"
            ),
        );
        program(&bin.join("id"), "case \"$1\" in -un) echo u ;; -u | -g) echo 1000 ;; esac");
        program(&bin.join("getent"), &format!("cat '{home}/people' 2>/dev/null || printf 'u:x:1000:1000::{home}:/bin/sh\\ndeploy:x:2:2::{home}/deploy:/bin/sh\\n'"));
        // the log contains the session of the script, which is this shell. The file `forged` holds what an account wrote with `logger -t sshd`:
        // the journal leaves it out when only entries of root are asked for
        program(&bin.join("journalctl"), &format!("case \"$*\" in '-b '*'_COMM=sshd _UID=0 + _COMM=sshd-session _UID=0') F= ;; *) F='{home}/forged' ;; esac\ncat <<LOG\n{log}\n1700000000.1 h sshd[$(cat '{home}/shell')]: Accepted publickey for u from 10.0.0.1 port 1 ssh2: ED25519 SHA256:mine\nLOG\nif [ -n \"$F\" ]; then cat \"$F\" 2>/dev/null; fi\nexit 0"));
        let gone = match self.ending {
            Ending::Ends => "/bin/rm -r \"$D\"".to_string(),
            Ending::Stays => String::new(),
        };
        program(
            &bin.join("kill"),
            &format!("shift\nfor P; do\n  echo \"$P\" >> '{home}/ended'; D='{home}/proc/'$P\n  if grep -q '^Uid:.2' \"$D/status\" 2>/dev/null; then cp '{home}/deploy/.ssh/authorized_keys' '{home}/when-ended'; {gone}\n  fi\ndone"),
        );
        program(
            &bin.join("systemctl"),
            &format!(
                "if [ -e '{home}/no-systemctl' ]; then exit 127; fi\ncase \"$1\" in\nshow) printf 'User=\\nId=ssh.service\\n\\nUser=2\\nId=user@2.service\\n\\n'; if [ -e '{home}/services' ]; then cat '{home}/services'; fi ;;\n\
                 is-enabled) if [ -e '{home}/no-enabled' ]; then exit 124; fi; if grep -qx \"$2\" '{home}/enabled' 2>/dev/null; then echo enabled; else echo disabled; fi ;;\n\
                 is-active) if [ -e '{home}/no-state' ]; then exit 1; fi; if grep -qx \"$2\" '{home}/active' 2>/dev/null; then echo active; else echo inactive; fi ;;\n\
                 disable) if [ -e '{home}/no-disable' ]; then exit 1; fi; grep -vx \"$2\" '{home}/enabled' > '{home}/enabled.new'; cat '{home}/enabled.new' > '{home}/enabled' ;;\n\
                 stop) shift; echo \"$@\" >> '{home}/stopped'; : > '{home}/active' ;;\nesac"
            ),
        );
        program(&bin.join("loginctl"), &format!("if [ -e '{home}/no-disable' ]; then exit 1; fi; if [ \"$1\" = disable-linger ]; then /bin/rm -f \"{home}/linger/$2\"; fi"));
        // note() asks whether the folders above azlin-ended belong to root. In the test they belong to the user who runs it
        program(&bin.join("stat"), &format!("case \"$*\" in *'{home}/deploy'* | *'{home}/.ssh'* | *'{home}/root'*) exec /usr/bin/stat \"$@\" ;; *'%u %A'*) echo '0 drwxr-xr-x' ;; *) exec /usr/bin/stat \"$@\" ;; esac"));
        if let Meddles::WritesBack = self.meddles {
            std::fs::copy(self.home.join("deploy/.ssh/authorized_keys"), self.home.join("as-it-was")).unwrap();
            program(&bin.join("sleep"), &format!("if [ \"$1\" = 5 ] && [ -d '{home}/proc/900021' ]; then cp '{home}/as-it-was' '{home}/deploy/.ssh/authorized_keys'; fi"));
        }
        if let Meddles::PutsLinks = self.meddles {
            let link = format!("ln -sf '{home}/root/.ssh/authorized_keys'");
            program(&bin.join("rm"), &format!("/bin/rm \"$@\"; C=$?\nfor F; do case \"$F\" in '{home}/deploy/'*.azlin-*) {link} \"$F\" ;; esac; done\nexit $C"));
            program(&bin.join("mktemp"), &format!("N=$(/usr/bin/mktemp \"$@\") || exit 1\ncase \"$N\" in '{home}/deploy/'*) {link} \"$N\" ;; esac\necho \"$N\""));
        }
    }
}

impl LocalSh {
    /// Writes the folder that stands for `/proc`. The script adds itself to it when the file `listed` is there.
    fn fill_proc(&self) {
        let proc = self.home.join("proc");
        let _ = std::fs::remove_dir_all(&proc);
        std::fs::create_dir_all(&proc).unwrap();
        if let ProcessList::Missing = self.list {
            return;
        }
        std::fs::write(proc.join("listed"), "").unwrap();
        let add = |pid: &str, up: &str, uid: u32, name: &str, line: &str, group: &str| {
            let dir = proc.join(pid);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("status"), format!("Name:\t{name}\nState:\tS (sleeping)\nPid:\t{pid}\nPPid:\t{up}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n")).unwrap();
            if !matches!(self.list, ProcessList::NoCommandLines) {
                std::fs::write(dir.join("cmdline"), format!("{line}\0\0")).unwrap();
            }
            std::fs::write(dir.join("cgroup"), format!("0::{group}\n")).unwrap();
        };
        for line in self.processes.lines() {
            let mut words = line.splitn(3, ' ');
            let (Some(pid), Some(up), Some(line)) = (words.next(), words.next(), words.next()) else { panic!("{line}") };
            add(pid, up, 0, "sshd", line, "/system.slice/ssh.service");
        }
        for pid in &self.programs {
            add(&pid.to_string(), "1", 2, "azproxy", "azproxy", "/user.slice/user-2.slice/user@2.service/app.slice/azproxy.service");
        }
    }
}

impl SshTransport for LocalSh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        // no sudo in here, whatever this computer allows, and no list of processes: the script ends sessions
        let bin = self.home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let home = self.home.display();
        // the scripts read /proc, and never ps
        program(&bin.join("ps"), "exit 127");
        self.fill_proc();
        match self.settings {
            Settings::KeysOnly => program(&bin.join("sshd"), "echo 'authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2'\necho 'passwordauthentication no'"),
            Settings::Fail => program(&bin.join("sshd"), "echo 'passwordauthentication no'; exit 1"),
        }
        program(&bin.join("sleep"), "exit 0");
        // macOS has no `timeout`
        program(&bin.join("timeout"), "if [ \"$1\" = -k ]; then shift 2; fi\nshift\nexec \"$@\"");
        let sudo = match &self.root {
            Some(log) => {
                self.root_programs(log);
                format!("SUDO='{}'", bin.join("as-root").display())
            }
            None => "SUDO='false'".to_string(),
        };
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let script = script.replace("SUDO='sudo -n'", &sudo).replace("[ \"$(id -u)\" = 0 ]", "false");
        // the folders of the system that the script changes are folders of the test
        let script = script
            .replace("/proc/", &format!("{home}/proc/"))
            .replace("; kill -\"$S\"", &format!("; '{home}/bin/kill' -\"$S\""))
            .replace("/var/spool/", &format!("{home}/spool/"))
            .replace("/var/lib/systemd/linger/", &format!("{home}/linger/"))
            .replace("/var/lib/azlin-ended", &format!("{home}/azlin-ended"))
            .replace("/var/log/auth.log", &format!("{home}/forged"))
            .replace("/etc/ssh/", &format!("{home}/etc-ssh/"))
            .replace("/etc/crontab /etc/cron.d", &format!("{home}/crontab {home}/cron.d"));
        let script = format!("echo $$ > \"$HOME/shell\"\nmkdir -p \"$HOME/proc\"\nif [ -e \"$HOME/proc/listed\" ]; then\n  mkdir \"$HOME/proc/$$\"\n  printf 'Name:\\tsh\\nState:\\tS (sleeping)\\nPid:\\t%s\\nPPid:\\t1\\nUid:\\t1000\\t1000\\t1000\\t1000\\n' $$ > \"$HOME/proc/$$/status\"\n  echo '0::/' > \"$HOME/proc/$$/cgroup\"\nfi\n{script}");
        let mut child = Command::new("sh").arg("-s").env("HOME", &self.home).env("PATH", path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), truncated: false, ..Output::default() })
    }
}

struct Bed {
    dir: TempDir,
    ssh: LocalSh,
    target: Target,
    limits: Limits,
}

impl Bed {
    fn new(name: &str, lines: &str) -> Bed {
        let dir = TempDir::new(name);
        std::fs::create_dir_all(dir.path().join(".ssh")).unwrap();
        std::fs::write(dir.path().join(".ssh/authorized_keys"), lines).unwrap();
        let target = Target { host: "h".into(), port: 22, user: "u".into(), key_path: PathBuf::new(), known_hosts: PathBuf::new() };
        Bed { ssh: LocalSh { home: dir.path().into(), processes: String::new(), root: None, programs: Vec::new(), ending: Ending::Ends, list: ProcessList::Whole, meddles: Meddles::Never, settings: Settings::KeysOnly }, dir, target, limits: Limits::default() }
    }

    fn access(&self) -> ShellAccess<'_> {
        ShellAccess { ssh: &self.ssh, target: &self.target, keep: KEEP, limits: &self.limits }
    }

    /// A server on which the script is root. `lines` is the key file of the user `deploy`.
    fn as_root(name: &str, lines: &str) -> Bed {
        let mut bed = Bed::new(name, &format!("{KEEP}\n"));
        bed.ssh.root = Some(String::new());
        std::fs::create_dir_all(bed.dir.path().join("deploy/.ssh")).unwrap();
        std::fs::create_dir_all(bed.dir.path().join("root.closed/.ssh")).unwrap();
        std::fs::write(bed.deploy(), lines).unwrap();
        std::fs::write(bed.of_root(), format!("ssh-ed25519 {BEN} root\nssh-ed25519 {CLARA} root\n")).unwrap();
        bed
    }

    fn deploy(&self) -> PathBuf {
        self.dir.path().join("deploy/.ssh/authorized_keys")
    }

    fn of_root(&self) -> PathBuf {
        self.dir.path().join("root.closed/.ssh/authorized_keys")
    }

    fn noted(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }

    fn file(&self) -> String {
        std::fs::read_to_string(self.dir.path().join(".ssh/authorized_keys")).unwrap()
    }
}

fn print_of(blob: &str) -> String {
    fingerprint(&STANDARD.decode(blob).unwrap())
}

fn key(blob: &str) -> Ref {
    Ref::new(RefKind::SshKey, print_of(blob), "")
}

#[test]
fn every_line_is_listed_and_the_key_of_this_computer_is_not() {
    let hidden = format!("environment=\"X=1 ssh-ed25519 AAAA\" ssh-ed25519 {CLARA} clara@laptop");
    let bed = Bed::new("shell-look", &format!("# a note\n\n{KEEP}\n{hidden}\nssh-ed25519 {BEN} ben\nsomething odd here\n"));
    let seen = bed.access().look().unwrap();
    let ids: Vec<&str> = seen.entries.iter().map(|e| e.item.id.as_str()).collect();
    assert_eq!(ids[..2], [print_of(CLARA), print_of(BEN)]);
    assert!(ids[2].starts_with("line-") && ids.len() == 3, "a line that cannot be read is shown: {ids:?}");
    assert!(seen.entries[0].item.label.contains("clara@laptop"));
}

#[test]
fn a_key_of_two_accounts_names_both_also_when_its_line_is_long() {
    let line = format!("ssh-ed25519 {CLARA} {}\n", "c".repeat(60));
    let bed = Bed::as_root("shell-two", &line);
    std::fs::write(bed.dir.path().join(".ssh/authorized_keys"), format!("{KEEP}\n{line}")).unwrap();
    let seen = bed.access().look().unwrap();
    let entry = seen.entries.iter().find(|entry| entry.item.id == print_of(CLARA)).unwrap();
    assert!(entry.item.label.starts_with("deploy, u: ssh-ed25519 ccc"), "{entry:?}");
}

#[test]
fn a_key_goes_and_the_rest_of_the_file_stays_as_it_was() {
    let rest = format!("# a note\n{KEEP}\nrestrict,command=\"backup\" ssh-ed25519 {BEN} ben");
    let bed = Bed::new("shell-take", &format!("{rest}\nssh-ed25519 {CLARA} one\nfrom=\"10.0.0.1\" ssh-ed25519 {CLARA} two\n"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bed.dir.path().join(".ssh/authorized_keys"), std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![key(CLARA)], vec![]));
    assert_eq!(bed.file(), format!("{rest}\n"));
    assert!(!bed.dir.path().join(".ssh/authorized_keys.azlin-new").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(bed.dir.path().join(".ssh/authorized_keys")).unwrap().permissions().mode() & 0o777, 0o640);
    }
    // once more is the same
    assert_eq!(bed.access().take(&[key(CLARA)]).unwrap().gone, [key(CLARA)]);
}

#[test]
fn the_key_of_this_computer_is_never_taken_and_without_it_nothing_is_changed() {
    let bed = Bed::new("shell-keep", &format!("{KEEP}\nssh-ed25519 {CLARA}\n"));
    let own = Ref::new(RefKind::SshKey, crate::ssh_keys::fingerprint_of_line(KEEP).unwrap(), "");
    assert_eq!(bed.access().take(&[key(CLARA), own]).unwrap_err().why.key, "azworkspace-access-shell-own");
    let without = Bed::new("shell-keep-none", &format!("ssh-ed25519 {CLARA}\n"));
    let refused = without.access().take(&[key(CLARA)]).unwrap_err();
    assert_eq!((refused.why.key.as_str(), refused.again), ("azworkspace-access-shell-keep", false));
    assert_eq!(without.file(), format!("ssh-ed25519 {CLARA}\n"));
}

#[test]
fn a_line_that_cannot_be_read_stays_open() {
    let bed = Bed::new("shell-odd", &format!("{KEEP}\nodd line\n"));
    let item = bed.access().look().unwrap().entries[0].item.clone();
    let taken = bed.access().take(&[item.clone()]).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![], vec![item]));
}

#[test]
fn half_a_list_proves_nothing() {
    struct Half;
    impl SshTransport for Half {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }
        fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
            Ok(Output { code: 0, stdout: format!("AZ-SCOPE=own\nAZ-USER=u\nAZ-LINE={KEEP}\n"), stderr: String::new(), truncated: false, ..Output::default() })
        }
    }
    let bed = Bed::new("shell-half", "");
    let access = ShellAccess { ssh: &Half, ..bed.access() };
    assert!(access.look().is_err());
}

#[test]
fn a_session_the_log_does_not_name_is_left_alone_and_keeps_the_step_open() {
    let me = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim().to_string();
    let mut bed = Bed::new("shell-unknown", &format!("{KEEP}\nssh-ed25519 {CLARA}\n"));
    // the script would end 999999991 if it took it for a session of the key; the third is somebody else's login
    bed.ssh.processes = format!("999999991 1 sshd: {me} [priv]\n999999992 999999991 sshd: {me}@pts/0\n999999993 1 sshd: someone-else@pts/1\n1 0 sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups");
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!((taken.gone.len(), taken.left.len()), (1, 0), "the key itself is gone: {taken:?}");
    assert_eq!(taken.open.unwrap().get("count"), Some("1"), "two processes are one session");
    bed.ssh.processes.clear();
    assert_eq!(bed.access().take(&[key(CLARA)]).unwrap().open, None);
}

#[test]
fn as_root_every_user_is_read_and_only_the_sessions_of_the_key_are_ended() {
    let mut bed = Bed::as_root("shell-root", &format!("ssh-ed25519 {CLARA} clara\nssh-ed25519 {BEN} ben\n"));
    let deploy = bed.deploy();
    let line = |pid: u32, how: &str| format!("1700000000.0 h sshd[{pid}]: Accepted {how}");
    bed.ssh.root = Some([line(900001, &format!("publickey for deploy from 10.0.0.2 port 2 ssh2: ED25519 {}", print_of(CLARA))), line(900002, &format!("publickey for deploy from 10.0.0.3 port 3 ssh2: ED25519 {}", print_of(BEN))), line(900003, "password for ben from 10.0.0.4 port 4 ssh2")].join("\n"));
    bed.ssh.processes = "900001 1 sshd: deploy [priv]\n900011 900001 sshd: deploy@pts/0\n900002 1 sshd: deploy [priv]\n900003 1 sshd: ben [priv]\n900013 900003 sshd: ben@pts/1\n900004 1 sshd: ghost [priv]".into();
    let seen = bed.access().look().unwrap();
    assert!(!seen.partial && seen.entries.iter().any(|e| e.item.label.starts_with("deploy:")), "{seen:?}");
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!(std::fs::read_to_string(&deploy).unwrap(), format!("ssh-ed25519 {BEN} ben\n"));
    let ended = std::fs::read_to_string(bed.dir.path().join("ended")).unwrap();
    let ended: std::collections::BTreeSet<&str> = ended.lines().collect();
    assert_eq!(ended.into_iter().collect::<Vec<_>>(), ["900001", "900011"], "Ben's key and Ben's password go on");
    let open = taken.open.as_ref().unwrap();
    assert_eq!((open.get("count"), open.get("names")), (Some("1"), Some("ghost (900004)")), "whose key nobody can tell is named, and not ended");
    let Sessions::Of(sessions) = seen.sessions else { panic!("the log names the session of the script") };
    assert_eq!(sessions.iter().filter(|key| **key == print_of(CLARA)).count(), 1, "and said before: {sessions:?}");
    assert_eq!(taken.left.len(), 1, "the list of the test never gets shorter, so the sessions count as still open");
}

/// Clara's session is 900001 and Ben's is 900002. The lines that somebody else wrote say it the other way round.
#[test]
#[cfg(unix)]
fn a_line_that_an_account_wrote_itself_decides_about_no_session() {
    let mut bed = Bed::as_root("shell-forged", &format!("ssh-ed25519 {CLARA} clara\nssh-ed25519 {BEN} ben\n"));
    let line = |pid: u32, print: &str| format!("1700000000.0 h sshd[{pid}]: Accepted publickey for deploy from 10.0.0.2 port 2 ssh2: ED25519 {print}");
    let (clara, ben) = (print_of(CLARA), print_of(BEN));
    put(&bed, "forged", &format!("{}\n{}\n", line(900_001, &ben), line(900_002, &clara)));
    // sshd itself wrote the third line, with a user name that somebody made up for it. The last session has a fingerprint of another kind
    let made_up = format!("1700000000.0 h sshd[900099]: Invalid user x sshd[900002]: Accepted publickey for y ssh2: Z {clara} from 10.0.0.9 port 9");
    let md5 = line(900_003, "MD5:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff");
    bed.ssh.root = Some([line(900_001, &clara), line(900_002, &ben), made_up, md5].join("\n"));
    bed.ssh.processes = "900001 1 sshd: deploy [priv]\n900002 1 sshd: deploy [priv]\n900003 1 sshd: deploy@pts/7".into();
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    let ended = bed.noted("ended");
    assert_eq!(ended.lines().collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>(), ["900001"]);
    assert_eq!(taken.open.unwrap().get("names"), Some("deploy@pts/7 (900003)"), "whose key the journal does not name");
}

#[test]
#[cfg(unix)]
fn an_account_whose_name_does_not_fit_into_a_command_is_reported_and_keeps_its_things() {
    let bed = with_everything("shell-odd-names");
    let home = bed.dir.path().display().to_string();
    for name in ["CORP\\nina", "a'b", "a b", "a/../b", "..", ".x", "-n"] {
        put(&bed, "people", &format!("u:x:1000:1000::{home}:/bin/sh\n{name}:x:2:2::{home}/deploy:/bin/sh\n"));
        let seen = bed.access().look().unwrap();
        let account = seen.accounts.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("{name}: {seen:?}"));
        assert_eq!((account.usage, &account.stops), (AccountUse::Shared, &Stops::default()), "{name}: what stops with it is not known");
        let refused = bed.access().take(&[key(CLARA), Ref::new(RefKind::ServerAccount, name, "")]).unwrap_err();
        assert_eq!((refused.why.key.as_str(), refused.again), ("azworkspace-model-unknown", false), "{name}");
        // the script refuses by itself too
        let output = bed.ssh.run(&bed.target, &take_script(&[CLARA.to_string()], &[], &[name.to_string()], KEEP.split(' ').nth(1).unwrap()), Duration::from_secs(60)).unwrap();
        assert!(output.code == 0 && output.stdout.lines().any(|l| l == format!("AZ-PROGRAMS={name}")), "{name}: {output:?}");
        assert!(std::fs::read_to_string(bed.deploy()).unwrap().contains(CLARA), "{name}");
        assert_eq!((bed.noted("enabled").as_str(), bed.noted("stopped").as_str(), bed.noted("ended").as_str()), ("site.timer\n", "", ""), "{name}");
        assert!(!bed.dir.path().join("azlin-ended").exists(), "{name}");
    }
}

#[test]
fn a_server_that_reads_one_login_only_says_so() {
    let bed = Bed::new("shell-partial", &format!("{KEEP}\n"));
    assert!(bed.access().look().unwrap().partial);
}

#[test]
fn nothing_to_take_is_only_true_of_a_server_that_answers() {
    struct Dead;
    impl SshTransport for Dead {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }
        fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
            Err(Words::new("azworkspace-ssh-unreachable"))
        }
    }
    let bed = Bed::new("shell-dead", "");
    let access = ShellAccess { ssh: &Dead, ..bed.access() };
    assert!(access.take(&[]).unwrap_err().again);
}

#[test]
#[cfg(unix)]
fn a_link_that_a_program_of_the_user_puts_in_leads_nowhere() {
    let lines = format!("ssh-ed25519 {CLARA} clara\n");
    let mut bed = Bed::as_root("shell-planted", &lines);
    bed.ssh.meddles = Meddles::PutsLinks;
    let before = std::fs::read_to_string(bed.of_root()).unwrap();
    let taken = bed.access().take(&[key(CLARA)]);
    assert_eq!(std::fs::read_to_string(bed.of_root()).unwrap(), before, "the file of root is as it was");
    assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), lines);
    let taken = taken.unwrap();
    assert_eq!((taken.gone, taken.left), (vec![], vec![key(CLARA)]), "the key is still there, and it says so");
}

#[test]
#[cfg(unix)]
fn a_key_file_that_is_a_link_is_followed_as_its_user_only() {
    let bed = Bed::as_root("shell-linked", "");
    std::fs::remove_file(bed.deploy()).unwrap();
    std::os::unix::fs::symlink(bed.dir.path().join("root/.ssh/authorized_keys"), bed.deploy()).unwrap();
    let before = std::fs::read_to_string(bed.of_root()).unwrap();
    let seen = bed.access().look().unwrap();
    assert!(seen.entries.is_empty(), "nothing of the file of root is shown: {seen:?}");
    assert!(seen.cut && seen.outside.iter().any(|o| o.starts_with("deploy: ")), "and the look says what it could not read: {seen:?}");
    let open = bed.access().take(&[key(CLARA)]).unwrap_err();
    assert_eq!((open.why.key.as_str(), open.again), ("azworkspace-access-shell-unread", true));
    assert_eq!(std::fs::read_to_string(bed.of_root()).unwrap(), before);
}

#[test]
#[cfg(unix)]
fn when_everything_ends_it_ends_before_the_file_changes() {
    let mut bed = Bed::as_root("shell-programs", &format!("ssh-ed25519 {CLARA} clara\nssh-ed25519 {BEN} ben\n"));
    bed.ssh.programs = vec![900_021, 900_022];
    std::fs::write(bed.dir.path().join("services"), "User=deploy\nId=site.service\n\n").unwrap();
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![key(CLARA), everything()], vec![]));
    assert_eq!(bed.noted("stopped"), "site.service user@2.service\n");
    assert_eq!(bed.noted("ended"), "900021\n900022\n");
    assert!(bed.noted("when-ended").contains(CLARA), "the file was not touched before");
    assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), format!("ssh-ed25519 {BEN} ben\n"));
    assert!(bed.noted("became").lines().any(|user| user == "deploy"));
}

#[test]
#[cfg(unix)]
fn a_user_whose_programs_do_not_end_is_named_and_the_step_stays_open() {
    let lines = format!("ssh-ed25519 {CLARA} clara\n");
    let mut bed = Bed::as_root("shell-stays", &lines);
    bed.ssh.programs = vec![900_021];
    bed.ssh.ending = Ending::Stays;
    let open = bed.access().take(&[key(CLARA), everything()]).unwrap_err();
    assert_eq!((open.why.key.as_str(), open.why.get("names"), open.again), ("azworkspace-access-shell-programs", Some("deploy"), true));
    assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), lines, "the next try finds the key and ends them then");
}

#[test]
#[cfg(unix)]
fn the_key_of_this_computer_in_the_file_of_somebody_else_does_not_count() {
    let lines = format!("{KEEP}\nssh-ed25519 {CLARA} clara\n");
    let bed = Bed::as_root("shell-keep-elsewhere", &lines);
    std::fs::write(bed.dir.path().join(".ssh/authorized_keys"), "").unwrap();
    assert_eq!(bed.access().take(&[key(CLARA)]).unwrap_err().why.key, "azworkspace-access-shell-keep");
    assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), lines);
}

#[test]
fn a_server_that_cannot_take_the_rights_of_a_user_is_left_as_it_is() {
    struct NoSwitch;
    impl SshTransport for NoSwitch {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }
        fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
            Ok(Output { code: 6, stdout: "AZ-KEY=no-switch\n".into(), stderr: String::new(), truncated: false, ..Output::default() })
        }
    }
    let bed = Bed::new("shell-no-switch", "");
    let access = ShellAccess { ssh: &NoSwitch, ..bed.access() };
    let refused = access.look().unwrap_err();
    assert_eq!((refused.why.key.as_str(), refused.again), ("azworkspace-access-shell-switch", false));
}

#[test]
fn a_server_whose_settings_cannot_be_read_is_not_said_to_take_keys_only() {
    let mut bed = Bed::new("shell-settings", &format!("{KEEP}\nssh-ed25519 {CLARA}\n"));
    assert_eq!(bed.access().look().unwrap().passwords, Passwords::KeysOnly);
    bed.ssh.settings = Settings::Fail;
    assert_eq!(bed.access().look().unwrap().passwords, Passwords::NotKnown);
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!(taken.gone, vec![key(CLARA)]);
    assert_eq!(taken.open.unwrap().key, "azworkspace-access-shell-settings", "sshd may read another file");
}

#[test]
#[cfg(unix)]
fn a_match_block_is_named_and_a_folder_that_cannot_be_searched_is_not_a_folder_without_one() {
    let bed = Bed::new("shell-match", &format!("{KEEP}\n"));
    put(&bed, "etc-ssh/sshd_config", "PasswordAuthentication no\n");
    put(&bed, "etc-ssh/sshd_config.d/50-guests.conf", "Match User guest\n  PasswordAuthentication yes\n");
    let seen = bed.access().look().unwrap();
    assert_eq!(seen.passwords, Passwords::KeysOnly);
    assert_eq!(seen.outside.iter().filter(|way| way.starts_with("Match: ")).count(), 1, "{:?}", seen.outside);
    // a stand-in for grep that ends as grep does after an error
    let bin = bed.dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    program(&bin.join("grep"), "case \"$*\" in *match*) exit 2 ;; esac\nexec /usr/bin/grep \"$@\"");
    assert_eq!(bed.access().look().unwrap().passwords, Passwords::NotKnown);
}

fn everything() -> Ref {
    Ref::new(RefKind::ServerAccount, "deploy", "")
}

#[test]
#[cfg(unix)]
fn the_services_of_an_account_go_on_when_a_key_goes() {
    let mut bed = Bed::as_root("shell-shared", &format!("ssh-ed25519 {CLARA} clara\nssh-ed25519 {BEN} ben\n"));
    bed.ssh.programs = vec![900_021];
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!((taken.gone, taken.left, taken.back), (vec![key(CLARA)], vec![], vec![]));
    assert_eq!((bed.noted("ended"), bed.noted("stopped")), (String::new(), String::new()));
    assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), format!("ssh-ed25519 {BEN} ben\n"));
}

#[test]
#[cfg(unix)]
fn a_look_says_which_account_is_one_persons() {
    let (one, two) = (format!("ssh-ed25519 {CLARA} clara\n"), format!("ssh-ed25519 {CLARA} clara\nssh-ed25519 {BEN} ben\n"));
    let of = |lines: &str, programs: Vec<u32>, services: &str| {
        let mut bed = Bed::as_root("shell-accounts", lines);
        bed.ssh.programs = programs;
        std::fs::write(bed.dir.path().join("services"), services).unwrap();
        let seen = bed.access().look().unwrap();
        assert!(seen.accounts.iter().any(|a| a.name == "u" && a.usage == AccountUse::Ours && a.everything().is_none()), "{seen:?}");
        seen.accounts.into_iter().find(|a| a.name == "deploy").unwrap().usage
    };
    assert_eq!(of(&one, vec![], ""), AccountUse::OnePerson);
    assert_eq!(of(&two, vec![], ""), AccountUse::Shared, "two keys");
    assert_eq!(of(&one, vec![900_021], ""), AccountUse::Shared, "a program that no session holds");
    assert_eq!(of(&one, vec![], "User=deploy\nId=site.service\n\n"), AccountUse::Shared, "a service");
}

#[test]
#[cfg(unix)]
fn a_key_that_is_written_back_is_no_success_until_everything_ends() {
    let lines = format!("ssh-ed25519 {CLARA} clara\n");
    let mut bed = Bed::as_root("shell-back", &lines);
    bed.ssh.programs = vec![900_021];
    bed.ssh.meddles = Meddles::WritesBack;
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!((taken.gone, taken.back.iter().map(|a| a.name.as_str()).collect::<Vec<_>>()), (vec![], vec!["deploy"]));
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((taken.gone, taken.back), (vec![key(CLARA), everything()], vec![]));
    assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), "");
}

#[test]
#[cfg(unix)]
fn a_server_without_ps_is_read_all_the_same() {
    // the stand-in for ps fails in every test. This one also looks at the text, for the programs that come with ps
    for script in [look_script(), take_script(&[], &[], &[], "k")] {
        let text: String = script.lines().filter(|line| !line.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))) {
            assert!(!["ps", "pkill", "pgrep", "killall", "pidof"].contains(&word), "{word}");
        }
    }
    let mut bed = Bed::as_root("shell-no-ps", &format!("ssh-ed25519 {CLARA} clara\n"));
    bed.ssh.programs = vec![900_021];
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((taken.gone, taken.left, taken.open), (vec![key(CLARA), everything()], vec![], None));
    assert_eq!(bed.noted("ended"), "900021\n");
}

#[test]
#[cfg(unix)]
fn sessions_that_cannot_be_read_are_not_ended_sessions() {
    for list in [ProcessList::Missing, ProcessList::NoCommandLines] {
        let mut bed = Bed::as_root("shell-no-list", &format!("ssh-ed25519 {CLARA} clara\n"));
        bed.ssh.list = list;
        bed.ssh.root = Some(format!("1700000000.0 h sshd[900001]: Accepted publickey for deploy from 10.0.0.2 port 2 ssh2: ED25519 {}", print_of(CLARA)));
        bed.ssh.processes = "900001 1 sshd: deploy [priv]\n900011 900001 sshd: deploy@pts/0".into();
        assert_eq!(bed.access().look().unwrap().sessions, Sessions::NotKnown);
        let taken = bed.access().take(&[key(CLARA)]).unwrap();
        assert_eq!((taken.gone, taken.left), (vec![], vec![key(CLARA)]), "the login may still be open");
        assert_eq!(taken.open.unwrap().key, "azworkspace-access-open-sessions-unread");
        assert_eq!(std::fs::read_to_string(bed.deploy()).unwrap(), "", "the key is out of the file");
    }
}

#[test]
#[cfg(unix)]
fn an_account_whose_programs_cannot_be_read_does_not_count_as_ended() {
    let mut bed = Bed::as_root("shell-no-programs", &format!("ssh-ed25519 {CLARA} clara\n"));
    bed.ssh.list = ProcessList::Missing;
    let refused = bed.access().take(&[key(CLARA), everything()]).unwrap_err();
    assert_eq!((refused.why.key.as_str(), refused.why.get("names"), refused.again), ("azworkspace-access-shell-programs", Some("deploy"), true));
}

#[test]
#[cfg(unix)]
fn services_that_cannot_be_listed_keep_the_step_open() {
    let mut bed = Bed::as_root("shell-no-systemctl", &format!("ssh-ed25519 {CLARA} clara\n"));
    bed.ssh.programs = vec![900_021];
    put(&bed, "no-systemctl", "");
    let stops = bed.access().look().unwrap().accounts.into_iter().find(|a| a.name == "deploy").unwrap().stops;
    assert_eq!(stops.services, Names::NotKnown);
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((taken.gone, taken.open.unwrap().key.as_str()), (vec![key(CLARA)], "azworkspace-access-open-remains-unread"));
    assert_eq!(bed.noted("ended"), "900021\n", "what can be ended is ended");
}

#[test]
#[cfg(unix)]
fn a_service_without_an_answer_does_not_count_as_stopped() {
    // systemctl does not say whether the service runs, or not whether it starts with the server
    for silent in ["no-state", "no-enabled"] {
        let mut bed = with_everything("shell-no-state");
        put(&bed, silent, "");
        let refused = bed.access().take(&[key(CLARA), everything()]).unwrap_err();
        assert_eq!((refused.why.key.as_str(), refused.again), ("azworkspace-access-shell-programs", true), "{silent}");
        assert!(std::fs::read_to_string(bed.deploy()).unwrap().contains(CLARA), "the next try starts from the same state");
        assert_eq!(bed.noted("enabled"), "site.timer\n", "and with the same services");
        std::fs::remove_file(bed.dir.path().join(silent)).unwrap();
        bed.ssh.programs.clear();
        assert_eq!(bed.access().take(&[key(CLARA), everything()]).unwrap().open, None);
    }
}

#[test]
#[cfg(unix)]
fn a_service_that_cannot_be_disabled_is_named() {
    let bed = with_everything("shell-no-disable");
    put(&bed, "no-disable", "");
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![key(CLARA)], vec![]), "the account does not count as ended");
    let open = taken.open.unwrap();
    assert_eq!(open.key, "azworkspace-access-open-remains");
    for name in ["site.timer", "linger"] {
        assert!(open.get("names").unwrap().contains(name), "{name}: {open:?}");
    }
}

fn put(bed: &Bed, name: &str, text: &str) -> PathBuf {
    let path = bed.dir.path().join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// A server on which `deploy` has a service with a timer, lingering, a crontab, and runs azproxy with one website.
#[cfg(unix)]
fn with_everything(name: &str) -> Bed {
    let mut bed = Bed::as_root(name, &format!("ssh-ed25519 {CLARA} clara\n"));
    bed.ssh.programs = vec![900_021];
    put(&bed, "services", "User=deploy\nId=site.service\nTriggeredBy=site.timer\n\n");
    put(&bed, "enabled", "site.timer\n");
    put(&bed, "active", "site.timer\nsite.service\n");
    put(&bed, "linger/deploy", "");
    put(&bed, "spool/cron/crontabs/deploy", "* * * * * true\n");
    put(&bed, "deploy/.local/share/azproxy/sites/example.org/x", "");
    bed
}

#[test]
#[cfg(unix)]
fn a_look_names_what_stops_with_an_account() {
    let bed = with_everything("shell-stops");
    put(&bed, "cron.d/site", "# a note deploy\n* * * * * deploy true\n");
    put(&bed, "cron.d/other", "* * * * * root echo deploy\n");
    let seen = bed.access().look().unwrap();
    let stops = &seen.accounts.iter().find(|a| a.name == "deploy").unwrap().stops;
    let of = |names: &[&str]| Names::Of(names.iter().map(|n| (*n).to_string()).collect());
    assert_eq!(stops.services, of(&["site.service", "site.timer", "azproxy.service"]));
    assert_eq!(stops.sites, of(&["example.org"]));
    let Names::Of(jobs) = &stops.jobs else { panic!("{stops:?}") };
    assert!(jobs.len() == 1 && jobs[0].ends_with("spool/cron/crontabs/deploy"), "{jobs:?}");
    let Names::Of(jobs) = &stops.root_jobs else { panic!("{stops:?}") };
    assert!(jobs.len() == 1 && jobs[0].ends_with("cron.d/site"), "{jobs:?}");
    // azproxy still runs, and its folder is somewhere else
    std::fs::rename(bed.dir.path().join("deploy/.local/share/azproxy"), bed.dir.path().join("deploy/elsewhere")).unwrap();
    let seen = bed.access().look().unwrap();
    assert_eq!(seen.accounts.iter().find(|a| a.name == "deploy").unwrap().stops.sites, Names::NotKnown);
}

#[test]
fn a_list_without_its_last_line_is_not_known() {
    struct NoLists;
    impl SshTransport for NoLists {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }
        fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
            let stdout = format!("AZ-SCOPE=all\nAZ-USER=deploy\nAZ-LINE=ssh-ed25519 {CLARA}\nAZ-USE=quiet\nAZ-SERVICE=site.service\nAZ-STOPS=jobs\nAZ-END=1\n");
            Ok(Output { code: 0, stdout, stderr: String::new(), truncated: false, ..Output::default() })
        }
    }
    let bed = Bed::new("shell-no-lists", "");
    let access = ShellAccess { ssh: &NoLists, ..bed.access() };
    let seen = access.look().unwrap();
    let stops = &seen.accounts[0].stops;
    assert_eq!((&stops.services, &stops.jobs, &stops.sites), (&Names::NotKnown, &Names::Of(vec![]), &Names::NotKnown));
}

#[test]
#[cfg(unix)]
fn an_ended_account_does_not_start_again_after_a_restart() {
    let bed = with_everything("shell-restart");
    let crontab = bed.dir.path().join("spool/cron/crontabs/deploy");
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((&taken.gone, &taken.left, &taken.open), (&vec![key(CLARA), everything()], &vec![], &None));
    assert!(!bed.dir.path().join("linger/deploy").exists() && !crontab.exists());
    assert_eq!((bed.noted("enabled"), bed.noted("active")), (String::new(), String::new()));
    let [Aside::Folder(folder)] = &taken.kept[..] else { panic!("{taken:?}") };
    assert!(folder.ends_with("azlin-ended/deploy"));
    let back = bed.noted("azlin-ended/deploy/back.sh");
    for command in ["systemctl enable --now 'site.timer'", "systemctl start 'site.service'", "loginctl enable-linger 'deploy'"] {
        assert!(back.lines().any(|line| line == command), "{command}: {back}");
    }
    // the commands bring the crontab back, and run once
    let bin = format!("{}:/usr/bin:/bin", bed.dir.path().join("bin").display());
    assert!(Command::new("sh").arg(bed.dir.path().join("azlin-ended/deploy/back.sh")).env("PATH", bin).status().unwrap().success());
    assert_eq!(std::fs::read_to_string(&crontab).unwrap(), "* * * * * true\n");
    assert!(!bed.dir.path().join("azlin-ended/deploy/back.sh").exists());
}

#[test]
#[cfg(unix)]
fn what_can_still_start_is_named_and_the_account_does_not_count_as_ended() {
    let bed = with_everything("shell-remains");
    put(&bed, "cron.d/site", "@daily deploy true\n");
    let taken = bed.access().take(&[key(CLARA), everything()]).unwrap();
    assert_eq!((taken.gone, taken.left), (vec![key(CLARA)], vec![]));
    let open = taken.open.unwrap();
    assert_eq!(open.key, "azworkspace-access-open-remains");
    assert!(open.get("names").unwrap().contains("cron.d/site"), "{open:?}");
}

#[test]
#[cfg(unix)]
fn root_and_our_own_login_are_refused_before_anything_changes() {
    let bed = Bed::as_root("shell-ours", &format!("ssh-ed25519 {CLARA} clara\n"));
    let own = Ref::new(RefKind::ServerAccount, "u", "");
    let refused = bed.access().take(&[key(CLARA), own]).unwrap_err();
    assert_eq!((refused.why.key.as_str(), refused.again), ("azworkspace-access-shell-ours", false));
    assert!(std::fs::read_to_string(bed.deploy()).unwrap().contains(CLARA));
    // the script refuses by itself too
    let output = bed.ssh.run(&bed.target, &take_script(&[CLARA.to_string()], &[], &["u".to_string()], KEEP.split(' ').nth(1).unwrap()), Duration::from_secs(60)).unwrap();
    assert!(output.code == 4 && output.stdout.lines().any(|l| l == "AZ-KEY=ours"), "{output:?}");
    assert!(std::fs::read_to_string(bed.deploy()).unwrap().contains(CLARA));
}

/// Lists every command that the two scripts run as root. A new one has to be added here on purpose. Files of users go through
/// `crate::as_user` instead.
#[test]
fn root_itself_touches_no_file_of_a_user() {
    let known = ["true ", "getent passwd", "sh -c 'PATH=", "sh -c 'for F in /etc/ssh/sshd_config /etc/ssh/sshd_config.d; ", "journalctl ", "sh -c \"$SEND\" sh \"$ROUND\" $BELOW \"$P\" ", "systemctl show ", "systemctl stop ", "systemctl list-unit-files ", "systemctl is-enabled ", "systemctl is-active ", "systemctl disable ", "loginctl disable-linger ", "sh -c 'grep -H \"\" /proc/[0-9]*/cgroup'", "sh -c 'tr \"\\0\" \" \" < \"/proc/$1/cmdline\"'", "sh -c '[ -e \"/var/lib/systemd/linger/$1\" ]", "sh -c 'for F in \"/var/spool/cron/", "sh -c 'for F in /etc/crontab /etc/cron.d; ", "sh -c 'set -eu\numask 077\nmkdir -p -- \"$1\"", "mv -- \"$JOB\" \"$TO\" ", "test -e \"$ENDED/$U/back.sh\" "];
    for script in [look_script(), take_script(&[], &[], &[], "k")] {
        let own = script.replacen(PRELUDE, "", 1).replacen(AS_USER, "", 1);
        assert!(own.len() + PRELUDE.len() + AS_USER.len() == script.len());
        for step in own.split("$SUDO ").skip(1).chain(own.split("limited ").skip(1)) {
            assert!(known.iter().any(|k| step.starts_with(k)), "a new step as root: {}", step.lines().next().unwrap_or_default());
        }
        // programs that can wait for something else only run with the time limit. `note` writes some of these names into back.sh
        let lines = own.lines().filter(|line| !line.trim_start().starts_with('#') && !line.contains("note \"$1\" \""));
        for line in lines {
            for name in ["systemctl ", "loginctl ", "journalctl ", "getent "] {
                assert_eq!(line.matches(name).count(), line.matches(&format!("limited {name}")).count(), "without a time limit: {line}");
            }
        }
    }
}

/// Runs the real scripts on this server. AZ_PROOF_KEEP is a line of root's own key file. AZ_PROOF_TAKE is the public key to remove; without
/// it the test only lists the accounts and sessions. AZ_PROOF_ALL is the account whose programs are all ended, for example `clara`.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "changes the key files of the server it runs on, and has to be root")]
fn on_this_server_as_root() {
    struct Here;
    impl SshTransport for Here {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }
        fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
            let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), truncated: false, ..Output::default() })
        }
    }
    let given = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let bed = Bed::new("shell-here", "");
    let keep = given("AZ_PROOF_KEEP").expect("AZ_PROOF_KEEP");
    let access = ShellAccess { ssh: &Here, target: &bed.target, keep: &keep, limits: &bed.limits };
    let Some(blob) = given("AZ_PROOF_TAKE") else {
        let seen = access.look().unwrap();
        for account in &seen.accounts {
            println!("PROOF account {} {:?} {}", account.name, account.usage, account.keys.len());
            println!("PROOF stops {} {:?}", account.name, account.stops);
        }
        match &seen.sessions {
            Sessions::Of(open) => open.iter().for_each(|key| println!("PROOF session {key}")),
            Sessions::NotKnown => println!("PROOF sessions not known"),
        }
        println!("PROOF looked {} unread {:?}", seen.entries.len(), seen.outside);
        return;
    };
    let mut items = vec![key(&blob)];
    items.extend(given("AZ_PROOF_ALL").map(|name| Ref::new(RefKind::ServerAccount, name, "")));
    match access.take(&items) {
        Ok(taken) => {
            let back: Vec<&str> = taken.back.iter().map(|a| a.name.as_str()).collect();
            println!("PROOF taken gone {} left {} back {back:?} kept {:?} open {:?}", taken.gone.len(), taken.left.len(), taken.kept, taken.open);
        }
        Err(off) => println!("PROOF refused {} {:?}", off.why.key, off.why.get("names")),
    }
}
