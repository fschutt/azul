//! What the tests of the actions share: a server of repositories in a folder, and a guest that is a bash of this machine.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value as Json;

use crate::{
    action_fetch::{GitHub, Shelf},
    action_js::{Grant, GUEST_ROOT},
    end::StepEnd,
    export::Unknown,
    job_run::{plan, run_with, Exec, Options, Place, Ran, Report, StepReport},
    said,
    scratch::Scratch,
    workflow,
};

pub fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-actions-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path.canonicalize().unwrap())
}

pub fn run_git(folder: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn write(folder: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let file = folder.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
}

pub fn commit(repository: &Path, files: &[(&str, &str)]) -> String {
    write(repository, files);
    run_git(repository, &["add", "-A"]);
    run_git(repository, &["commit", "-q", "--allow-empty", "-m", "x"]);
    run_git(repository, &["rev-parse", "HEAD"])
}

/// A server below `root` that has the repository `name` with these files, and the commit of them.
pub fn serve(root: &Path, name: &str, files: &[(&str, &str)]) -> (GitHub, String) {
    let repository = root.join("server").join(name);
    if !repository.join(".git").exists() {
        fs::create_dir_all(&repository).unwrap();
        run_git(&repository, &["init", "-q"]);
    }
    let commit = commit(&repository, files);
    (GitHub { server: format!("file://{}", root.join("server").display()) }, commit)
}

/// What the program of a JavaScript action does in a test: it gets the folder of the job and the values of the call, and says how it ended.
pub type Program = fn(&Path, &Json) -> i32;

/// A guest that is a bash of this machine in the folder of the job. A JavaScript action is a function of the test.
pub struct Bed {
    pub root: Scratch,
    pub secrets: BTreeMap<String, String>,
    given: BTreeSet<String>,
    grant: Grant,
    programs: Vec<(&'static str, Program)>,
    /// The values of every JavaScript action that ran, with the secrets by their names.
    pub calls: Vec<Json>,
    /// The hosts that each of them could reach.
    pub hosts: Vec<Vec<String>>,
    /// The variables that came over the standard input of each step, and how many values were blanked in its log only.
    pub blank: Vec<usize>,
    pub handed: Vec<Vec<String>>,
}

impl Bed {
    pub fn new(name: &str) -> Bed {
        let root = scratch(name);
        fs::create_dir_all(root.join("work")).unwrap();
        Bed { root, secrets: BTreeMap::new(), given: BTreeSet::new(), grant: Grant::default(), programs: Vec::new(), calls: Vec::new(), hosts: Vec::new(), handed: Vec::new(), blank: Vec::new() }
    }

    /// The function that stands for the program whose path ends in `file`.
    pub fn program(mut self, file: &'static str, program: Program) -> Bed {
        self.programs.push((file, program));
        self
    }

    pub fn secret(mut self, name: &str, value: &str) -> Bed {
        self.secrets.insert(name.to_string(), value.to_string());
        self
    }

    /// Runs the only job of a workflow with the actions of `source`.
    pub fn run(&mut self, flow: &str, source: &GitHub) -> Report {
        self.run_as(flow, source, Unknown::Block, Options::default())
    }

    pub fn run_as(&mut self, flow: &str, source: &GitHub, unknown: Unknown, mut options: Options) -> Report {
        let root = self.root.join("work");
        let mut flow = workflow::read(flow, "t.yml", &workflow::Options { root: Some(root.clone()), ..workflow::Options::default() }).unwrap();
        options.secret_names = self.secrets.keys().cloned().collect();
        crate::ci_secrets::mark(&mut flow, &options.secret_names);
        let job = flow.jobs.last().unwrap().clone();
        let plan = plan(&flow, &job, unknown, &root).unwrap();
        let shelf = Shelf { root: self.root.join("shelf"), source, record: None, names_hold: None };
        run_with(&plan, &job, &[], self, &options, &[], Some(&shelf))
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.root.join("log")).unwrap_or_default()
    }

    fn values(&self) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = self.secrets.iter().filter(|(name, _)| self.given.contains(*name)).map(|(name, value)| (name.clone(), value.clone())).collect();
        out.extend(self.grant.values.iter().map(|(name, value)| (name.clone(), value.to_string())));
        out
    }
}

impl Exec for Bed {
    fn place(&self) -> Place {
        Place::Guest
    }

    fn worker(&self) -> Result<crate::file_worker::Worker, String> {
        Ok(crate::file_worker::Worker::locked())
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn give(&mut self, names: &BTreeSet<String>) -> Result<(), String> {
        self.given.clone_from(names);
        Ok(())
    }

    fn grant(&mut self, grant: Grant) {
        self.grant = grant;
    }

    fn known(&self) -> Vec<(String, azlin_secrets::Zeroizing<String>)> {
        self.secrets.iter().map(|(name, value)| (name.clone(), azlin_secrets::Zeroizing::new(value.clone()))).collect()
    }

    fn log_of_last(&self) -> Option<PathBuf> {
        Some(self.root.join("log"))
    }

    fn run(&mut self, command: &str, _limit_s: u64) -> Result<Ran, String> {
        let work = self.work();
        let values = self.values();
        self.handed.push(values.keys().cloned().collect());
        self.blank.push(self.grant.blank.len());
        let log = self.root.join("log");
        let exit = if let Some(file) = command.strip_prefix("@js ") {
            let call: Json = serde_json::from_str(&fs::read_to_string(work.join(file)).unwrap()).unwrap();
            let main = call["main"].as_str().unwrap().to_string();
            assert!(work.join(main.strip_prefix(&format!("{GUEST_ROOT}/")).unwrap()).is_file(), "{main}");
            fs::write(&log, "").unwrap();
            self.hosts.push(self.grant.hosts.clone());
            self.calls.push(call.clone());
            let program = self.programs.iter().find(|(end, _)| main.ends_with(end)).unwrap_or_else(|| panic!("no program {main}")).1;
            program(&work, &call)
        } else {
            let out = Command::new("bash")
                .args(["-c", command])
                .current_dir(&work)
                .env_clear()
                .env("PATH", std::env::var("PATH").unwrap())
                .envs(&values)
                .output()
                .unwrap();
            fs::write(&log, [out.stdout, out.stderr].concat()).unwrap();
            out.status.code().unwrap_or(99)
        };
        let text = fs::read_to_string(&log).unwrap_or_default();
        let tail = text.lines().map(str::to_string).collect();
        Ok(Ran { exit: Some(exit), stopped: None, ms: 1, tail, log: None, said: said::read(&log) })
    }
}

/// The value of a variable of a call.
pub fn env_of<'a>(call: &'a Json, name: &str) -> &'a str {
    call["env"][name].as_str().unwrap_or_else(|| panic!("no {name} in {}", call["env"]))
}

/// Adds a line to a file that a variable of the call names.
pub fn append(work: &Path, call: &Json, variable: &str, line: &str) {
    let file = work.join(env_of(call, variable).strip_prefix(&format!("{GUEST_ROOT}/")).unwrap());
    let before = fs::read_to_string(&file).unwrap_or_default();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, format!("{before}{line}\n")).unwrap();
}

pub fn step<'a>(report: &'a Report, label: &str) -> &'a StepReport {
    report.steps.iter().find(|step| step.label == label).unwrap_or_else(|| panic!("no step {label:?} in {:?}", report.steps.iter().map(|step| &step.label).collect::<Vec<_>>()))
}

pub fn states(report: &Report) -> Vec<(&str, StepEnd)> {
    report.steps.iter().map(|step| (step.label.as_str(), step.end)).collect()
}
