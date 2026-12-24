use std::{io::Write, path::PathBuf, process::{Command, Stdio}};

use azul_storage::testing::TempDir;

use super::*;
use crate::{ssh::{HostKey, Output}, words::Outcome};

const KEEP: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA azlin-workspace";
const CLARA: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB";
const BEN: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgIC";

/// Runs the script in the `sh` of this computer with a home of its own.
struct LocalSh {
    home: PathBuf,
    /// What `ps` lists, as `pid ppid args` lines. Never what runs on this computer.
    processes: String,
    /// As root: `getent` names two users with homes of the test, `journalctl` says `log`, and `kill` only writes
    /// down whom it was to end.
    root: Option<String>,
}

impl SshTransport for LocalSh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        // no sudo in here, whatever this computer allows, and no list of processes: the script ends sessions
        let bin = self.home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ps"), format!("#!/bin/sh\ncase \"$1\" in -eo) cat <<'LIST'\n{}\nLIST\n;; esac\n", self.processes)).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(bin.join("ps"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let script = script.replace("SUDO='sudo -n'", if self.root.is_some() { "SUDO=env" } else { "SUDO='false'" }).replace("[ \"$(id -u)\" = 0 ]", "false");
        if let Some(log) = &self.root {
            let home = self.home.display();
            // the session of the script is the one of this shell: the log names it
            let programs = [
                ("getent", format!("printf 'u:x:1:1::{home}:/bin/sh\\ndeploy:x:2:2::{home}/deploy:/bin/sh\\n'")),
                ("journalctl", format!("cat <<LOG\n{log}\n1700000000.1 h sshd[$(cat '{home}/shell')]: Accepted publickey for u from 10.0.0.1 port 1 ssh2: ED25519 SHA256:mine\nLOG")),
                ("kill", format!("echo \"$2\" >> '{home}/ended'")),
            ];
            for (name, text) in programs {
                std::fs::write(bin.join(name), format!("#!/bin/sh\n{text}\n")).unwrap();
                #[cfg(unix)]
                std::fs::set_permissions(bin.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            }
        }
        let script = format!("echo $$ > \"$HOME/shell\"\n{script}");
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
        Bed { ssh: LocalSh { home: dir.path().into(), processes: String::new(), root: None }, dir, target, limits: Limits::default() }
    }

    fn access(&self) -> ShellAccess<'_> {
        ShellAccess { ssh: &self.ssh, target: &self.target, keep: KEEP, limits: &self.limits }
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
    assert_eq!(taken.open.unwrap().get("count"), Some("2"));
    bed.ssh.processes.clear();
    assert_eq!(bed.access().take(&[key(CLARA)]).unwrap().open, None);
}

#[test]
fn as_root_every_user_is_read_and_only_the_sessions_of_the_key_and_unnamed_ones_are_ended() {
    let mut bed = Bed::new("shell-root", &format!("{KEEP}\n"));
    std::fs::create_dir_all(bed.dir.path().join("deploy/.ssh")).unwrap();
    let deploy = bed.dir.path().join("deploy/.ssh/authorized_keys");
    std::fs::write(&deploy, format!("ssh-ed25519 {CLARA} clara\nssh-ed25519 {BEN} ben\n")).unwrap();
    let line = |pid: u32, how: &str| format!("1700000000.0 h sshd[{pid}]: Accepted {how}");
    bed.ssh.root = Some([line(900001, &format!("publickey for deploy from 10.0.0.2 port 2 ssh2: ED25519 {}", print_of(CLARA))), line(900002, &format!("publickey for deploy from 10.0.0.3 port 3 ssh2: ED25519 {}", print_of(BEN))), line(900003, "password for ben from 10.0.0.4 port 4 ssh2")].join("\n"));
    bed.ssh.processes = "900001 1 sshd: deploy [priv]\n900011 900001 sshd: deploy@pts/0\n900002 1 sshd: deploy [priv]\n900003 1 sshd: ben [priv]\n900013 900003 sshd: ben@pts/1\n900004 1 sshd: ghost [priv]".into();
    let seen = bed.access().look().unwrap();
    assert!(!seen.partial && seen.entries.iter().any(|e| e.item.label.starts_with("deploy:")), "{seen:?}");
    let taken = bed.access().take(&[key(CLARA)]).unwrap();
    assert_eq!(std::fs::read_to_string(&deploy).unwrap(), format!("ssh-ed25519 {BEN} ben\n"));
    let ended = std::fs::read_to_string(bed.dir.path().join("ended")).unwrap();
    let ended: std::collections::BTreeSet<&str> = ended.lines().collect();
    assert_eq!(ended.into_iter().collect::<Vec<_>>(), ["900001", "900004", "900011"], "Ben's key and Ben's password go on");
    assert_eq!(taken.left.len(), 1, "the list of the test never gets shorter, so the sessions count as still open");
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
