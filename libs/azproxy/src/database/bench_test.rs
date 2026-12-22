//! Two pretended servers for the tests of the owner's side. The scripts that need root run as they are, in a real shell, on folders of the
//! test: the programs they call (`mariadb`, `mariadb-dump`, `systemd-run` and so on) are small stand-ins that keep each database as a folder
//! with its rows. The commands of azproxy run in this process on the folder of the server. The connection can be cut before or after any call.
//!
//! After every script two things are checked, whatever the test is about: no database went that a site was using, and no row went that is in
//! no backup.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;
use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};

use super::*;
use crate::{
    cli::{run as cli, Env, Input, Vars},
    home::ProxyRecord,
    keychain::Keychain,
    relay::{
        backend::TlsMode,
        store::{load_config, secret_read},
    },
    scripted::Scripted,
    store::Store,
};

pub(super) const SITE: &str = "wp.example.org";
/// 22 December 2026, 10:00 UTC.
const NOW: u64 = 1_797_933_600;

/// `mariadb`: a statement with `-e`, statements on the standard input, or the load of a dump with a file of the password.
static MARIADB: &str = r#"#!/bin/sh
D="$BED/dbs"; TEXT=''; LOAD=''; LAST=''
while [ $# -gt 0 ]; do case "$1" in -e) TEXT="$2"; shift ;; --defaults-file=*) LOAD=${1#*=} ;; esac; LAST="$1"; shift; done
[ ! -f "$BED/broken" ] || { echo 'ERROR 2002 (HY000): no connection' >&2; exit 1; }
if [ -n "$LOAD" ]; then
  grep -q '^password=.' "$LOAD" || { echo 'ERROR 1045: access denied' >&2; exit 1; }
  [ -d "$D/$LAST" ] || { echo "ERROR 1049: unknown database $LAST" >&2; exit 1; }
  cat > "$BED/loading"; grep '^ROW ' "$BED/loading" > "$D/$LAST/rows"; grep -c '^CREATE TABLE ' "$BED/loading" > "$D/$LAST/tables"
  if [ -f "$BED/load-fails" ]; then echo 'ERROR 1064: near line 3' >&2; exit 1; fi
  if sed -n '/^DELIMITER ;;$/,/^DELIMITER ;$/p' "$BED/loading" | grep -q 's_[a-z0-9_]*`*\.'; then echo 'ERROR 1142: TRIGGER command denied' >&2; exit 1; fi
  exit 0
fi
name() { printf '%s' "$1" | sed -n "s/.*SCHEMA[A-Z_]*='\([a-z0-9_]*\)'.*/\1/p"; }
if [ -n "$TEXT" ]; then
  case "$TEXT" in
    'SELECT 1') echo 1 ;;
    *cntrl*) echo 0 ;;
    *'NOT IN'*) ls "$D" | wc -l | tr -d ' ' ;;
    *'SCHEMA_NAME REGEXP'*) ls "$D" | grep -E "$(printf '%s' "$TEXT" | sed "s/.*REGEXP '\(.*\)'/\1/")" ;;
    *SCHEMATA*) if [ -d "$D/$(name "$TEXT")" ]; then echo 1; else echo 0; fi ;;
    *'SUM(DATA'*) echo 10 ;;
    *information_schema.TABLES*) cat "$D/$(name "$TEXT")/tables" 2>/dev/null || echo 0 ;;
  esac
  exit 0
fi
while read -r LINE; do
  DB=$(printf '%s' "$LINE" | sed -n 's/^[A-Z ]*`\([a-z0-9_]*\)`.*/\1/p')
  case "$LINE" in
    'CREATE DATABASE IF NOT EXISTS '*) [ -d "$D/$DB" ] || { mkdir "$D/$DB"; : > "$D/$DB/rows"; echo 0 > "$D/$DB/tables"; } ;;
    'CREATE DATABASE '*) mkdir "$D/$DB" || exit 1; : > "$D/$DB/rows"; echo 0 > "$D/$DB/tables" ;;
    'DROP DATABASE '*test*) ;;
    'DROP DATABASE '*) [ -d "$D/$DB" ] || exit 1; mkdir -p "$BED/dropped"; mv "$D/$DB" "$BED/dropped/$DB.$(ls "$BED/dropped" | wc -l | tr -d ' ')" ;;
    'ALTER USER '*) printf '%s' "$LINE" | sed "s/.*PASSWORD '\(.*\)'.*/\1/" > "$BED/hash" ;;
  esac
done
"#;
static DUMP: &str = r#"#!/bin/sh
for LAST in "$@"; do :; done
D="$BED/dbs/$LAST"
if [ ! -d "$D" ] || [ -f "$D/damaged" ]; then echo 'ERROR 1034: incorrect key file' >&2; exit 2; fi
N=0; while [ "$N" -lt "$(cat "$D/tables")" ]; do echo 'CREATE TABLE `t` ('; N=$((N + 1)); done
cat "$D/rows"
[ ! -f "$D/trigger" ] || printf 'DELIMITER ;;\nCREATE DEFINER=`%s`@`h` TRIGGER %s.t BEFORE INSERT ON `%s`.posts\nDELIMITER ;\n' "$LAST" "$LAST" "$LAST"
echo '-- Dump completed on a day'
[ "$(cat "$BED/open" 2>/dev/null)" != "$LAST" ] || echo 'ROW written after a backup' >> "$D/rows"
"#;
/// Moves the clock on. Who still has a connection ([`Bench::keeps_open`]) writes once more, and loses it.
static SLEEP: &str = r#"#!/bin/sh
echo $(($(cat "$BED/now") + 1)) > "$BED/now"
if [ "$1" -ge 2 ] && [ -f "$BED/open" ]; then echo 'ROW written before the cut' >> "$BED/dbs/$(cat "$BED/open")/rows"; rm "$BED/open"; fi
"#;
/// The clock of the server stands at `now`; `sleep` moves it on.
static DATE: &str = r#"#!/bin/sh
for A in "$@"; do [ "$A" != -d ] || exec /usr/bin/date "$@"; done
exec /usr/bin/date -d "@$(cat "$BED/now")" "$@"
"#;
static OTHERS: [(&str, &str); 10] = [
    ("df", "#!/bin/sh\necho head\necho \"- - - $(cat \"$BED/free\" 2>/dev/null || echo 90000000) - -\"\n"),
    ("runuser", "#!/bin/sh\nshift 3\nexec \"$@\"\n"),
    ("chown", "#!/bin/sh\nexit 0\n"),
    ("chgrp", "#!/bin/sh\nexit 0\n"),
    ("systemctl", "#!/bin/sh\nexit 0\n"),
    ("install", "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -d) ;; -m|-g|-o) shift ;; *) mkdir -p \"$1\" ;; esac; shift; done\n"),
    // The packages, and the unit in which a backup is read back.
    ("systemd-run", "#!/bin/sh\ncase \"$*\" in */test\\ *) gzip -dc | grep -c '^CREATE TABLE ' | sed 's/^/TABLES=/' ;; *' install '*) touch \"$BED/installed\" ;; *' remove '*) rm -f \"$BED/installed\" ;; esac\nexit 0\n"),
    ("dpkg-query", "#!/bin/sh\n[ ! -f \"$BED/installed\" ] || echo 'installed mariadb-server 1:10.11.14'\n"),
    ("apt-get", "#!/bin/sh\necho 'Inst mariadb-server (1:10.11.14 Ubuntu)'\n"),
    ("apt-cache", "#!/bin/sh\necho '  Candidate: 1:10.11.14'\n"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cut {
    /// The connection is gone before the call reaches the server.
    Before,
    /// The server did it, and the answer is lost.
    After,
}

#[derive(Default)]
struct Line {
    calls: usize,
    cut: Option<(usize, Cut)>,
    away: BTreeSet<String>,
    log: Vec<String>,
}

pub(super) struct Bench {
    dir: TempDir,
    pub(super) home: Home,
    keys: HostKey,
    line: Mutex<Line>,
}

/// A row of a database, as the tests write it.
pub(super) type Rows = BTreeSet<String>;

fn rows_in(text: &str) -> Rows {
    text.lines().filter_map(|line| line.strip_prefix("ROW ")).map(str::to_string).collect()
}

impl Bench {
    /// The servers `one` and `two` of the network `main`, both with the site and without a database.
    pub(super) fn new() -> Bench {
        let dir = TempDir::new("db-bench");
        let keys = Scripted::new(1);
        let home = crate::relay::remote::tests::home_with(&dir, &["one", "two"], &keys);
        let stubs = dir.path().join("bin");
        fs::create_dir_all(&stubs).unwrap();
        for (name, text) in OTHERS.iter().copied().chain([("mariadb", MARIADB), ("mariadb-dump", DUMP), ("date", DATE), ("sleep", SLEEP)]) {
            fs::write(stubs.join(name), text).unwrap();
            fs::set_permissions(stubs.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        for name in ["one", "two"] {
            home.save_record(&ProxyRecord { mode: Mode::System, ..home.record(name).unwrap() }).unwrap();
        }
        let bench = Bench { dir, home, keys: keys.key.clone(), line: Mutex::default() };
        ["one", "two"].iter().for_each(|name| bench.new_machine(name));
        bench
    }

    /// A machine with nothing on it but azproxy and the site: a new one, or one that was lost and is set up again under its name.
    pub(super) fn new_machine(&self, name: &str) {
        let at = self.machine(name);
        let _ = fs::remove_dir_all(&at);
        for folder in ["dbs", "mysql", "units", "etc"] {
            fs::create_dir_all(at.join(folder)).unwrap();
        }
        fs::write(at.join("now"), NOW.to_string()).unwrap();
        Store::new(at.join("root")).ensure_site(SITE).unwrap();
    }

    pub(super) fn machine(&self, name: &str) -> PathBuf {
        self.dir.path().join("machines").join(name)
    }

    pub(super) fn owner(&self) -> Owner<'_> {
        Owner { ssh: self, home: &self.home }
    }

    pub(super) fn set_up(&self, to: &Ask) -> Result<Done, Failure> {
        self.owner().set_up(to, &mut SeqRng::new(&[7; 64]), &mut |_| {})
    }

    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.line.lock().unwrap()
    }

    /// The next calls go through but the one with this number, counted from now.
    pub(super) fn cut_at(&self, cut: Option<(usize, Cut)>) {
        let mut line = self.line();
        (line.calls, line.cut) = (0, cut);
    }

    /// The calls since the last [`Bench::cut_at`].
    pub(super) fn calls(&self) -> usize {
        self.line().calls
    }

    pub(super) fn log(&self) -> Vec<String> {
        self.line().log.clone()
    }

    pub(super) fn away(&self, server: &str, is_away: bool) {
        let mut line = self.line();
        if is_away { line.away.insert(server.to_string()) } else { line.away.remove(server) };
    }

    /// The machine and the name of the database that the site of `server` uses, by its configuration. A link leads nowhere when the other
    /// server does not lend its database any more.
    pub(super) fn uses(&self, server: &str) -> Option<(String, String)> {
        let config = load_config(&self.machine(server).join("root/sites").join(SITE).join("relay")).ok()?;
        let machine = match &config.tls {
            TlsMode::Disabled => server.to_string(),
            TlsMode::Link(link) => {
                let lender = load_config(&self.machine(&link.server).join("root/sites").join(SITE).join("relay")).ok()?;
                (lender.lend && lender.tls == TlsMode::Disabled).then(|| link.server.clone())?
            }
            _ => return None,
        };
        Some((machine, config.address?.rsplit('/').next()?.to_string()))
    }

    fn db(&self, machine: &str, name: &str) -> PathBuf {
        self.machine(machine).join("dbs").join(name)
    }

    /// A visitor of `server` writes a row.
    pub(super) fn write(&self, server: &str, row: &str) {
        let (machine, name) = self.uses(server).expect("the site has a database");
        let at = self.db(&machine, &name);
        let mut file = fs::OpenOptions::new().append(true).open(at.join("rows")).unwrap();
        writeln!(file, "ROW {row}").unwrap();
        fs::write(at.join("tables"), "1\n").unwrap();
    }

    /// What a visitor of `server` reads.
    pub(super) fn read(&self, server: &str) -> Rows {
        self.uses(server).and_then(|(machine, name)| fs::read_to_string(self.db(&machine, &name).join("rows")).ok()).map(|text| rows_in(&text)).unwrap_or_default()
    }

    /// A connection to this database stays open after its server was cut off, and somebody writes over it, after each backup too.
    pub(super) fn keeps_open(&self, machine: &str, database: &str) {
        fs::write(self.machine(machine).join("open"), database).unwrap();
    }

    pub(super) fn damage(&self, server: &str) {
        let (machine, name) = self.uses(server).unwrap();
        fs::write(self.db(&machine, &name).join("damaged"), "").unwrap();
    }

    pub(super) fn databases(&self, machine: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.machine(machine).join("dbs")).unwrap().flatten().map(|entry| entry.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// The backups of a machine by name, with the rows of each.
    pub(super) fn backups(&self, machine: &str) -> BTreeMap<String, Rows> {
        let folder = self.machine(machine).join("base/backups").join(SITE);
        let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|end| end == "gz"));
        files.map(|path| (path.file_name().unwrap().to_str().unwrap().to_string(), rows_in(&String::from_utf8_lossy(&Command::new("gzip").arg("-dc").arg(&path).output().unwrap().stdout)))).collect()
    }

    /// `days` later, at the hour of the night.
    pub(super) fn later(&self, days: u64) {
        for name in ["one", "two"] {
            let clock = self.machine(name).join("now");
            let now: u64 = fs::read_to_string(&clock).unwrap().trim().parse().unwrap();
            fs::write(clock, (now + days * 86_400).to_string()).unwrap();
        }
    }

    /// The backup of the night. Returns whether it says that all went well.
    pub(super) fn night(&self, machine: &str) -> bool {
        self.later(1);
        self.shell(machine, "\"$BED/lib/backup\"\n").code == 0
    }

    fn shell(&self, name: &str, script: &str) -> Output {
        let at = self.machine(name);
        let used: Vec<(String, String)> = ["one", "two"].iter().filter_map(|server| self.uses(server)).collect();
        let before = self.dropped(name).len();
        let path = |part: &str| at.join(part).display().to_string();
        let on_this = |text: &str| {
            text.replace("/var/lib/azproxy-database", &path("base")).replace("/usr/local/lib/azproxy-database", &path("lib")).replace("/var/lib/mysql", &path("mysql")).replace("/var/lib/azproxy", &path("root")).replace("/etc/systemd/system", &path("units")).replace("/etc/mysql/mariadb.conf.d", &path("etc")).replace("/run/systemd/system", &path("units")).replace("/proc/net/tcp6", "/dev/null").replace("/proc/net/tcp", "/dev/null")
        };
        let mut child = Command::new("sh").arg("-s").env_clear().env("BED", &at).env("PATH", format!("{}:/usr/bin:/bin", self.dir.path().join("bin").display())).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(on_this(script).as_bytes()).unwrap();
        let done = child.wait_with_output().unwrap();
        // The scripts that `timer` puts there have the paths of a real server in them.
        for file in ["lib/backup", "lib/test"] {
            if let Ok(text) = fs::read_to_string(at.join(file)) {
                fs::write(at.join(file), on_this(&text)).unwrap();
            }
        }
        let saved: Rows = self.backups(name).into_values().flatten().collect();
        for (gone, rows) in self.dropped(name).into_iter().skip(before) {
            assert!(!used.contains(&(name.to_string(), gone.clone())), "{gone} on {name} was dropped, and a site was using it: {script}");
            let lost: Vec<&String> = rows.iter().filter(|row| !saved.contains(*row)).collect();
            assert!(lost.is_empty() || script.contains("WITH_BACKUPS='1'"), "{gone} on {name} was dropped with rows that are in no backup: {lost:?}");
        }
        Output { code: done.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&done.stdout).to_string(), stderr: String::from_utf8_lossy(&done.stderr).to_string(), ..Output::default() }
    }

    /// The databases that were dropped, in their order, with their rows.
    fn dropped(&self, name: &str) -> Vec<(String, Rows)> {
        let mut gone: Vec<(usize, String, Rows)> = fs::read_dir(self.machine(name).join("dropped"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| {
                let file = entry.file_name().into_string().unwrap();
                let (database, number) = file.rsplit_once('.').unwrap();
                (number.parse().unwrap(), database.to_string(), rows_in(&fs::read_to_string(entry.path().join("rows")).unwrap()))
            })
            .collect();
        gone.sort();
        gone.into_iter().map(|(_, database, rows)| (database, rows)).collect()
    }

    /// A command of azproxy on the server.
    fn azproxy(&self, name: &str, script: &str) -> Output {
        let line = script.lines().find(|line| line.starts_with("OUT=")).unwrap();
        let mut words: Vec<String> = line.split_once("\"$BIN\" ").unwrap().1.split(" --root ").next().unwrap().split(' ').map(|word| word.trim_matches('\'').to_string()).collect();
        self.line().log.push(format!("{name}: {}", words.join(" ")));
        let answer = |code: i32, out: &str, err: &str| Output { stdout: format!("AZ-RC={code}\nAZ-JSON={}\nAZ-ERR={}\n", out.trim().replace('\n', ""), err.trim().replace('\n', " ")), ..Output::default() };
        let root = self.machine(name).join("root");
        if words[..2] == ["relay", "check"] {
            let right = self.uses(name).is_some_and(|(machine, database)| {
                let config = load_config(&root.join("sites").join(SITE).join("relay")).unwrap();
                let secret = secret_read(&root.join("secrets"), SITE, &config.secret_name).map(|bytes| String::from_utf8(bytes).unwrap()).unwrap_or_default();
                self.db(&machine, &database).is_dir() && fs::read_to_string(self.machine(&machine).join("hash")).is_ok_and(|hash| hash.trim() == hash_of(&secret))
            });
            return answer(0, &serde_json::json!({ "ok": right, "engine": "mysql", "latency_ms": 1, "message": (!right).then_some("access denied") }).to_string(), "");
        }
        words.extend(["--root".to_string(), root.display().to_string()]);
        let input = script.split("<<'AZ_").nth(1).map(|text| text.lines().nth(1).unwrap().to_string());
        let env = Env { home: None, keychain: Keychain::files(), exe_dir: None, ssh_dir: None, ssh: None, host_name: None, vars: Vars::default(), resolve: None, now: NOW, stdin: input.map(|text| Input::new(move |cap| Ok(text.as_bytes()[..text.len().min(cap)].to_vec()))), allow_classical_kex: false, cloudflare_api: None };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = cli(&words, &env, &mut out, &mut err);
        answer(code, &String::from_utf8(out).unwrap(), &String::from_utf8(err).unwrap())
    }
}

impl SshTransport for Bench {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.keys.clone())
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let gone = || Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host).arg("user", &target.user));
        let cut = {
            let mut line = self.line();
            if line.away.contains(&target.user) {
                return gone();
            }
            line.calls += 1;
            line.cut.filter(|(at, _)| *at == line.calls).map(|(_, cut)| cut)
        };
        if cut == Some(Cut::Before) {
            return gone();
        }
        let output = if let Some(steps) = script.split_once("<<'AZ_STEPS'\n").map(|(_, rest)| rest.strip_suffix("AZ_STEPS\n").unwrap()) {
            self.line().log.push(format!("{}: root {}", target.user, steps.split_once(STEPS).unwrap().1.trim().replace('\n', "; ")));
            self.shell(&target.user, steps)
        } else {
            self.azproxy(&target.user, script)
        };
        if cut == Some(Cut::After) { gone() } else { Ok(output) }
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        panic!("nothing is copied")
    }
}
