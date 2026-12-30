//! Stand-ins for the tests of the commands: a folder as the drive, a fixed clock, a seeded random
//! source, a login in a folder of its own. Tests only.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use azlin_drop::Seeded;
use azlin_run_program::End;
use azul_storage::{Credentials, Drive, LocalDrive};
use serde_json::Value;

use crate::{
    link::DriveLink,
    testdir::TestDir,
    time::FixedClock,
    tools::{
        self,
        backup_report::Pinger,
        perm,
        platform::{Account, Os, Platform, RootIs},
        proc::{Captured, ExitInfo, Feeding, ProcSpec, Runner, Running},
        started::StartsFor,
        Io, Parts,
    },
    upload::{Handle, Opener},
};

/// 2026-12-09 10:00:00 UTC.
pub const NOW: u64 = 1_796_810_400;

/// A folder as a drive.
pub struct LocalHandle(LocalDrive);

impl Handle for LocalHandle {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }
}

/// Runs `sql` in the SQLite file `path`, which is made when it is new.
pub fn sqlite_file(path: &Path, sql: &str) {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).unwrap();
    }
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(sql).unwrap();
    db.close().unwrap();
}

/// A SQLite file with a table `t` of many pages, one of which is overwritten: a damaged database.
pub fn damaged_sqlite_file(path: &Path) {
    sqlite_file(
        path,
        "CREATE TABLE t(a); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000) INSERT INTO t SELECT 'row ' || i FROM n;",
    );
    let mut bytes = fs::read(path).unwrap();
    assert!(bytes.len() > 5 * 4096, "{} bytes", bytes.len());
    bytes[3 * 4096..4 * 4096].fill(0xff);
    fs::write(path, bytes).unwrap();
}

/// The first column of what `sql` finds in a SQLite file, as text.
pub fn in_sqlite_file(path: &Path, sql: &str) -> Vec<String> {
    let db = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    let mut ask = db.prepare(sql).unwrap();
    let mut rows = ask.query([]).unwrap();
    let mut found = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        found.push(match row.get::<_, rusqlite::types::Value>(0).unwrap() {
            rusqlite::types::Value::Null => "NULL".to_string(),
            rusqlite::types::Value::Integer(n) => n.to_string(),
            rusqlite::types::Value::Real(n) => format!("{n:?}"),
            rusqlite::types::Value::Text(text) => text,
            rusqlite::types::Value::Blob(bytes) => format!("{bytes:?}"),
        });
    }
    found
}

/// Opens the same folder for every link.
pub struct LocalOpener(pub PathBuf);

impl Opener for LocalOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Ok(Box::new(LocalHandle(LocalDrive::new(self.0.clone()))))
    }
}

/// An opener that refuses with this code.
pub struct FailingOpener(pub &'static str);

impl Opener for FailingOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Err(self.0.to_string())
    }
}

/// Runs when a pretend program is started, with what it was started with.
pub type Effect = Arc<dyn Fn(&ProcSpec) + Send + Sync>;
/// The exit status of a start, from its arguments.
pub type CodeWhen = Arc<dyn Fn(&ProcSpec) -> i32 + Send + Sync>;

/// What a start prints, from its arguments.
pub type StdoutWhen = Arc<dyn Fn(&ProcSpec) -> Option<Vec<u8>> + Send + Sync>;

/// What a pretend program does when it is started.
#[derive(Clone, Default)]
pub struct Program {
    /// What it prints on standard output.
    pub stdout: Vec<u8>,
    pub code: i32,
    pub stderr: String,
    /// What `--version` prints.
    pub version: String,
    /// Runs when the program is started, with what it was started with: a tool that writes a file.
    pub effect: Option<Effect>,
    /// What it prints for a start, when it depends on the arguments; `None` prints `stdout`.
    pub stdout_when: Option<StdoutWhen>,
    /// The exit status for a start, when it depends on the arguments (`crontab -l` and `crontab FILE`).
    pub code_when: Option<CodeWhen>,
}

/// The programs a test has, by name, and every start that was made.
#[derive(Clone, Default)]
pub struct FakeRunner {
    pub table: Arc<Mutex<BTreeMap<String, Program>>>,
    pub calls: Arc<Mutex<Vec<ProcSpec>>>,
    /// What each started program was fed on its standard input, in the order of the starts.
    pub fed: Arc<Mutex<Vec<(ProcSpec, Bytes)>>>,
    /// The `PATH` that the run was told to keep to.
    pub kept_to: Arc<Mutex<Option<String>>>,
}

/// Bytes that a pretend program was given, shared with the test.
pub type Bytes = Arc<Mutex<Vec<u8>>>;

/// The standard input of a pretend program: it keeps what it is given.
struct FedSink(Bytes);

impl io::Write for FedSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FakeFeeding {
    sink: Option<Bytes>,
    exit: ExitInfo,
}

impl Feeding for FakeFeeding {
    fn take_stdin(&mut self) -> Box<dyn io::Write + Send> {
        match self.sink.take() {
            Some(sink) => Box::new(FedSink(sink)),
            None => Box::new(io::sink()),
        }
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        Ok(self.exit.clone())
    }
}

struct FakeRunning {
    out: Option<Cursor<Vec<u8>>>,
    exit: ExitInfo,
}

impl Running for FakeRunning {
    fn take_stdout(&mut self) -> Box<dyn Read + Send> {
        Box::new(self.out.take().unwrap_or_default())
    }

    fn wait(&mut self) -> io::Result<ExitInfo> {
        Ok(self.exit.clone())
    }
}

impl Program {
    fn code_for(&self, spec: &ProcSpec) -> i32 {
        self.code_when.as_ref().map_or(self.code, |f| f(spec))
    }
}

impl FakeRunner {
    fn program(&self, spec: &ProcSpec) -> io::Result<Program> {
        self.calls.lock().unwrap().push(spec.clone());
        self.table
            .lock()
            .unwrap()
            .get(&spec.program)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such program"))
    }
}

impl Runner for FakeRunner {
    fn start(&self, spec: &ProcSpec) -> io::Result<Box<dyn Running>> {
        let program = self.program(spec)?;
        if let Some(effect) = &program.effect {
            effect(spec);
        }
        let code = program.code_for(spec);
        Ok(Box::new(FakeRunning {
            out: Some(Cursor::new(program.stdout)),
            exit: ExitInfo {
                end: End::Code(code),
                stderr_tail: program.stderr,
            },
        }))
    }

    fn start_feeding(&self, spec: &ProcSpec) -> io::Result<Box<dyn Feeding>> {
        let program = self.program(spec)?;
        if let Some(effect) = &program.effect {
            effect(spec);
        }
        let code = program.code_for(spec);
        let sink: Bytes = Arc::default();
        self.fed.lock().unwrap().push((spec.clone(), Arc::clone(&sink)));
        Ok(Box::new(FakeFeeding {
            sink: Some(sink),
            exit: ExitInfo {
                end: End::Code(code),
                stderr_tail: program.stderr,
            },
        }))
    }

    fn capture(&self, spec: &ProcSpec) -> io::Result<Captured> {
        let mut program = self.program(spec)?;
        if let Some(text) = program.stdout_when.as_ref().and_then(|f| f(spec)) {
            program.stdout = text;
        }
        if spec.args == ["--version"] {
            return Ok(Captured {
                exit: ExitInfo {
                    end: End::Code(0),
                    stderr_tail: String::new(),
                },
                stdout: program.version.into_bytes(),
                cut: false,
            });
        }
        if let Some(effect) = &program.effect {
            effect(spec);
        }
        let code = program.code_for(spec);
        Ok(Captured {
            exit: ExitInfo {
                end: End::Code(code),
                stderr_tail: program.stderr,
            },
            cut: program.stdout.len() > tools::proc::CAPTURE_MAX,
            stdout: program.stdout.into_iter().take(tools::proc::CAPTURE_MAX).collect(),
        })
    }

    fn work(&self, spec: &ProcSpec) -> io::Result<Captured> {
        self.capture(spec)
    }

    fn find(&self, program: &str) -> Option<PathBuf> {
        self.table.lock().unwrap().contains_key(program).then(|| PathBuf::from(format!("/usr/bin/{program}")))
    }

    fn keep_to(&mut self, path: &str) {
        *self.kept_to.lock().unwrap() = Some(path.to_string());
    }
}

/// Every ping that was sent: the URL and the body. `fail` makes every ping fail.
#[derive(Clone, Default)]
pub struct FakePinger {
    pub sent: Arc<Mutex<Vec<(String, String)>>>,
    pub fail: Arc<Mutex<bool>>,
}

impl Pinger for FakePinger {
    fn ping(&self, url: &str, body: &str) -> Result<(), String> {
        self.sent.lock().unwrap().push((url.to_string(), body.to_string()));
        if *self.fail.lock().unwrap() {
            return Err(format!("could not reach {url}"));
        }
        Ok(())
    }
}

/// What a run printed and returned.
pub struct Out {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Out {
    /// Standard output as text.
    pub fn out(&self) -> String {
        String::from_utf8_lossy(&self.stdout).to_string()
    }

    /// The first line of standard output as JSON.
    ///
    /// # Panics
    ///
    /// When it is not JSON.
    pub fn json(&self) -> Value {
        let text = self.out();
        let line = text.lines().next().unwrap_or("");
        serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON: {line:?}: {e}"))
    }

    /// Every line of standard output as JSON.
    ///
    /// # Panics
    ///
    /// When a line is not JSON.
    pub fn json_lines(&self) -> Vec<Value> {
        self.out()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON: {line:?}: {e}")))
            .collect()
    }
}

/// A folder for one test with a drive, a home and (with [`World::new`]) a login in it.
pub struct World {
    pub dir: TestDir,
    pub parts: Parts,
    pub bucket: PathBuf,
    pub runner: FakeRunner,
    pub pinger: FakePinger,
    pub clock: FixedClock,
    /// The ports of this computer that answer.
    pub ports: Arc<Mutex<Vec<u16>>>,
}

/// A network where the ports of the list answer.
struct FakeNet(Arc<Mutex<Vec<u16>>>);

impl tools::net::Net for FakeNet {
    fn tcp_open(&self, _host: &str, port: u16, _timeout: std::time::Duration) -> bool {
        self.0.lock().unwrap().contains(&port)
    }
}

impl World {
    /// A computer with no login.
    ///
    /// # Panics
    ///
    /// When the test folder cannot be made.
    pub fn bare(name: &str) -> World {
        let dir = TestDir::new(name);
        let bucket = dir.join("bucket");
        fs::create_dir_all(&bucket).unwrap();
        fs::create_dir_all(dir.join("home")).unwrap();
        let runner = FakeRunner::default();
        let pinger = FakePinger::default();
        let ports: Arc<Mutex<Vec<u16>>> = Arc::default();
        let clock = FixedClock::new(NOW);
        let mut parts = Parts {
            clock: Box::new(clock.clone()),
            opener: Box::new(LocalOpener(bucket.clone())),
            entropy: Box::new(Seeded::new(b"tools tests")),
            runner: Box::new(runner.clone()),
            pinger: Box::new(pinger.clone()),
            net: Box::new(FakeNet(Arc::clone(&ports))),
            platform: Platform {
                os: Os::Linux,
                root: RootIs::owner_of(&dir.join("home")),
                account: Account::User(1000),
                root_dir: dir.join("root"),
                exe: PathBuf::from("/usr/local/bin/azdrive"),
            },
            starts_for: StartsFor::Person,
            vars: tools::config::Vars::new(),
            host: "db1".to_string(),
        };
        parts.vars.insert("HOME".to_string(), dir.join("home").display().to_string());
        parts.vars.insert("AZDRIVE_STATE_DIR".to_string(), dir.join("state").display().to_string());
        World {
            dir,
            parts,
            bucket,
            runner,
            pinger,
            clock,
            ports,
        }
    }

    /// A computer with a login: the link file and the credentials file it names.
    ///
    /// # Panics
    ///
    /// When the files cannot be written.
    pub fn new(name: &str) -> World {
        let mut world = World::bare(name);
        let creds = world.path("creds.json");
        let text = format!(
            "{{\"access_key_id\":\"AKIATEST\",\"secret_access_key\":\"not-a-real-secret\",\"expire\":{}}}",
            NOW + 30 * 86_400
        );
        perm::write_file(&creds, text.as_bytes(), 0o600, true).unwrap();
        let link = world.path("link.json");
        let text = format!(
            "{{\"version\":1,\"drive\":\"test drive\",\"endpoint\":\"https://s3.example.test\",\"bucket\":\"bucket\",\"credentials_file\":{}}}",
            serde_json::to_string(&creds.display().to_string()).unwrap()
        );
        perm::write_file(&link, text.as_bytes(), 0o644, true).unwrap();
        world.parts.vars.insert("AZDRIVE_LINK".to_string(), link.display().to_string());
        world
    }

    /// A path in the test folder.
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Writes a file in the test folder and returns its path.
    ///
    /// # Panics
    ///
    /// When it cannot be written.
    pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        perm::write_file(&path, bytes, 0o644, true).unwrap();
        path
    }

    /// Teaches the pretend runner a program.
    pub fn program(&self, name: &str, program: Program) {
        self.runner.table.lock().unwrap().insert(name.to_string(), program);
    }

    /// The starts of the pretend runner so far, without the version probes.
    pub fn starts(&self) -> Vec<ProcSpec> {
        self.runner.calls.lock().unwrap().iter().filter(|s| s.args != ["--version"]).cloned().collect()
    }

    /// The programs that were fed on their standard input, with what they were fed.
    pub fn fed(&self) -> Vec<(ProcSpec, Vec<u8>)> {
        self.runner.fed.lock().unwrap().iter().map(|(spec, sink)| (spec.clone(), sink.lock().unwrap().clone())).collect()
    }

    /// The pings sent so far.
    pub fn pings(&self) -> Vec<(String, String)> {
        self.pinger.sent.lock().unwrap().clone()
    }

    /// Sets an environment variable of the run.
    pub fn set(&mut self, name: &str, value: &str) {
        self.parts.vars.insert(name.to_string(), value.to_string());
    }

    /// Runs the arguments with this standard input.
    pub fn run(&mut self, args: &[&str], stdin: &[u8]) -> Out {
        let mut input = stdin;
        self.run_with(args, &mut input)
    }

    /// Runs the arguments with this reader as standard input.
    pub fn run_with(&mut self, args: &[&str], input: &mut dyn Read) -> Out {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        let mut stdout: Vec<u8> = Vec::new();
        let mut stderr: Vec<u8> = Vec::new();
        let code = {
            let mut io = Io {
                stdin: input,
                stdout: &mut stdout,
                stderr: &mut stderr,
            };
            tools::run(&args, &mut self.parts, &mut io)
        };
        Out {
            code,
            stdout,
            stderr: String::from_utf8_lossy(&stderr).to_string(),
        }
    }

    /// Puts the login and the public key into the folder of the system, on the disk where the user of the test is root, and points the
    /// run at them. A job of root takes them from nowhere else.
    ///
    /// # Panics
    ///
    /// When the files cannot be copied.
    #[cfg(unix)]
    pub fn login_of_root(&mut self) {
        let folder = self.path("root/etc/azdrive");
        std::fs::create_dir_all(&folder).unwrap();
        for (variable, file) in [("AZDRIVE_LINK", "link.json"), ("AZDRIVE_RECIPIENT", "recipient.pub")] {
            let (from, to) = (PathBuf::from(&self.parts.vars[variable]), folder.join(file));
            if from != to {
                std::fs::copy(&from, &to).unwrap();
                self.set(variable, &to.display().to_string());
            }
        }
    }

    /// Makes a key pair with `azdrive keygen` in the test folder and points the run at it.
    ///
    /// # Panics
    ///
    /// When keygen fails.
    pub fn keygen(&mut self, name: &str) -> (PathBuf, PathBuf) {
        let dir = self.dir.join("keys");
        let out = self.run(&["keygen", name, "--dir", &dir.display().to_string()], b"");
        assert_eq!(out.code, 0, "{}", out.stderr);
        let secret = dir.join(format!("{name}.key"));
        let public = dir.join(format!("{name}.pub"));
        self.set("AZDRIVE_RECIPIENT", &public.display().to_string());
        self.set("AZDRIVE_SECRET_FILE", &secret.display().to_string());
        (secret, public)
    }
}

/// The mode bits of a file (Unix); 0o600 elsewhere, where the tests do not look at modes.
pub fn mode_of(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).map(|m| m.permissions().mode() & 0o777).unwrap_or(0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0o600
    }
}
