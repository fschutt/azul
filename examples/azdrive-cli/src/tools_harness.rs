//! Stand-ins for the tests of the commands: a folder as the drive, a fixed clock, a seeded random
//! source, a login in a folder of its own. Tests only.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use azlin_drop::Seeded;
use azul_storage::{Credentials, Drive, LocalDrive};
use serde_json::Value;

use crate::{
    link::DriveLink,
    testdir::TestDir,
    time::FixedClock,
    tools::{self, perm, Io, Parts},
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
        let mut parts = Parts {
            clock: Box::new(FixedClock::new(NOW)),
            opener: Box::new(LocalOpener(bucket.clone())),
            entropy: Box::new(Seeded::new(b"tools tests")),
            vars: tools::config::Vars::new(),
            host: "db1".to_string(),
        };
        parts.vars.insert("HOME".to_string(), dir.join("home").display().to_string());
        parts.vars.insert("AZDRIVE_STATE_DIR".to_string(), dir.join("state").display().to_string());
        World { dir, parts, bucket }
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
