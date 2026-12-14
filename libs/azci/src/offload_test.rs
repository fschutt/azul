use super::*;
use crate::{
    forge::{Limits, Outcome, State},
    workflow::{self, Options as ReadOptions},
};
use std::{
    cell::RefCell,
    time::{SystemTime, UNIX_EPOCH},
};

const FLOW: &str = "
jobs:
  plain:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: cargo test
  secret:
    runs-on: ubuntu-22.04
    env:
      TOKEN: ${{ secrets.DEPLOY_TOKEN }}
    steps:
      - run: echo ${{ secrets.OTHER }}
      - uses: some/action@v1
        with:
          key: ${{ secrets.THIRD }}
  many:
    runs-on: [self-hosted, linux]
    steps:
      - run: echo
  matrix:
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-22.04, macos-15]
    steps:
      - run: echo
";

fn of(text: &str) -> Workflow {
    workflow::read(text, "test.yml", &ReadOptions::default()).unwrap()
}

fn job_of<'a>(workflow: &'a Workflow, id: &str) -> &'a Job {
    workflow.jobs.iter().find(|j| j.id == id).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-offload-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn the_secrets_of_a_job_are_the_ones_its_env_its_scripts_and_its_inputs_name() {
    let workflow = of(FLOW);
    assert!(secrets_named(&workflow, job_of(&workflow, "plain")).is_empty());
    let names: Vec<String> = secrets_named(&workflow, job_of(&workflow, "secret")).into_iter().collect();
    assert_eq!(names, vec!["DEPLOY_TOKEN".to_string(), "OTHER".to_string(), "THIRD".to_string()]);
}

#[test]
fn a_job_runs_on_one_label_or_it_is_not_offloaded() {
    let workflow = of(FLOW);
    assert_eq!(runner_of(job_of(&workflow, "plain")), Ok("ubuntu-22.04".to_string()));
    assert!(runner_of(job_of(&workflow, "many")).unwrap_err().contains("not one runner"));
    // a cell of a matrix has its label put in
    let cell = workflow.jobs.iter().find(|j| j.key == "matrix" && j.matrix.iter().any(|(_, v)| v == "macos-15")).unwrap();
    assert_eq!(runner_of(cell), Ok("macos-15".to_string()));
}

#[test]
fn each_rule_that_keeps_a_job_back_says_which() {
    let none = BTreeSet::new();
    assert_eq!(refusal(&none, &[], false), None);
    let secrets: BTreeSet<String> = ["A".to_string(), "B".to_string()].into();
    let why = refusal(&secrets, &[], false).unwrap();
    assert!(why.contains("secret A and 1 more") && why.contains("no secret goes to a forge"), "{why}");
    let why = refusal(&none, &["step 3 Publish: gh release".to_string()], false).unwrap();
    assert!(why.contains("step 3 Publish") && why.contains("publishes"), "{why}");
    assert!(refusal(&none, &[], true).unwrap().contains("calls another workflow"));
    // the secret is named first when several rules hold
    assert!(refusal(&secrets, &["step 1".to_string()], true).unwrap().contains("secret A"));
}

#[test]
fn the_branch_of_a_job_has_a_plain_name_with_the_second() {
    assert_eq!(ref_name("no_std_check", 1_700_000_000), "ci-wip/azci-forge-no_std_check-1700000000");
    assert_eq!(ref_name("Apps / linux (1/4)", 5), "ci-wip/azci-forge-Apps___linux__1_4_-5");
    assert_eq!(ref_name("--", 5), "ci-wip/azci-forge-job-5");
    assert!(ref_name(&"x".repeat(200), 5).len() < 80);
}

#[test]
fn a_branch_of_a_day_ago_is_stale_and_a_branch_of_somebody_else_is_not() {
    let now = 1_000_000;
    let refs: Vec<String> = [
        "ci-wip/azci-forge-old-100",
        "ci-wip/azci-forge-new-999999",
        "ci-wip/azci-forge-edge-913600",
        "ci-wip/azci-forge-notasecond",
        "ci-wip/azci-forge-x-1y",
        "ci-wip/other-100",
        "master",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(stale(&refs, now), vec!["ci-wip/azci-forge-old-100".to_string()]);
    // exactly a day old is not yet stale: 913600 + 86400 = 1000000
    assert!(!stale(&refs, now).contains(&"ci-wip/azci-forge-edge-913600".to_string()));
    assert!(stale(&refs, now + 1).contains(&"ci-wip/azci-forge-edge-913600".to_string()));
}

#[test]
fn the_command_of_the_runner_builds_azci_and_runs_the_job_natively_with_its_options() {
    let forward = vec!["--cell".to_string(), "macos-15".to_string(), "--keep-going".to_string()];
    let command = runner_command(".github/workflows/rust.yml", "no_std check", &forward, &["build".to_string(), "Apps / x".to_string()]);
    assert!(command.starts_with("set -e; AZCI_COMMIT=$(git rev-parse HEAD) cargo build --profile e2e-dll -p azlin-azci --no-default-features --features metrics-db; "), "{command}");
    assert!(command.contains("export AZCI_HOME=\"$RUNNER_TEMP/azci-home\""), "{command}");
    assert!(
        command.ends_with(
            "target/e2e-dll/azci job '.github/workflows/rust.yml' 'no_std check' '--cell' 'macos-15' '--keep-going' --native \
             --assume 'build=azci-forge/assume/build' --assume 'Apps / x=azci-forge/assume/Apps___x' \
             --collect azci-forge-out/collect --json-to azci-forge-out/result.json"
        ),
        "{command}"
    );
    // the command is one line of an input of the workflow
    assert!(!command.contains('\n'));
}

#[test]
fn the_files_of_an_assumed_job_go_into_the_branch_under_its_name() {
    let dir = scratch("gather");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("a.txt"), "aaa").unwrap();
    fs::write(dir.join("sub/b.sh"), "#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.join("sub/b.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let extras = gather(&[("build".to_string(), dir.clone())], MOST_EXTRA_BYTES).unwrap();
    let paths: Vec<&str> = extras.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, vec!["azci-forge/assume/build/a.txt", "azci-forge/assume/build/sub/b.sh"]);
    assert_eq!(extras[0].bytes, b"aaa");
    #[cfg(unix)]
    assert_eq!((extras[0].exec, extras[1].exec), (false, true));
    let why = gather(&[("build".to_string(), dir.clone())], 3).unwrap_err();
    assert!(why.contains("more than") && why.contains("does not take them"), "{why}");
    assert_eq!(gather(&[], 0), Ok(Vec::new()));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_assumed_files_is_refused_not_followed() {
    let dir = scratch("gather-link");
    fs::write(dir.join("a.txt"), "aaa").unwrap();
    std::os::unix::fs::symlink(dir.join("a.txt"), dir.join("link")).unwrap();
    assert!(gather(&[("build".to_string(), dir)], MOST_EXTRA_BYTES).unwrap_err().contains("a link is not copied"));
}

#[test]
fn the_remote_of_the_checkout_is_the_one_whose_address_is_the_repository() {
    let listing = "origin\thttps://github.com/fschutt/azul.git (fetch)\norigin\thttps://github.com/fschutt/azul.git (push)\n\
                   fork\tgit@github.com:other/azul.git (fetch)\nmirror\thttps://github.com/xfschutt/azul (fetch)\n";
    assert_eq!(remote_of(listing, "fschutt/azul"), Some("origin".to_string()));
    assert_eq!(remote_of(listing, "other/azul"), Some("fork".to_string()));
    assert_eq!(remote_of(listing, "x/y"), None);
    assert_eq!(remote_of("", "fschutt/azul"), None);
}

// ---------------------------------------------------------------------------------------------------------------
// the whole job, with a forge and a repository that are made up

struct FakeForge {
    refs: Vec<String>,
    passed: bool,
    dispatch_error: Option<String>,
    uploads: bool,
    requests: RefCell<Vec<Request>>,
    deleted: RefCell<Vec<Target>>,
    fetched: RefCell<Vec<PathBuf>>,
}

impl FakeForge {
    fn new(passed: bool) -> FakeForge {
        FakeForge {
            refs: Vec::new(),
            passed,
            dispatch_error: None,
            uploads: true,
            requests: RefCell::new(Vec::new()),
            deleted: RefCell::new(Vec::new()),
            fetched: RefCell::new(Vec::new()),
        }
    }
}

impl Forge for FakeForge {
    fn dispatch(&self, request: &Request) -> Result<Handle, String> {
        self.requests.borrow_mut().push(request.clone());
        match &self.dispatch_error {
            Some(why) => Err(why.clone()),
            None => Ok(Handle { id: 77, url: "https://github.com/fschutt/azul/actions/runs/77".to_string() }),
        }
    }

    fn state(&self, _: &Handle) -> Result<State, String> {
        Ok(State::Done("success".to_string()))
    }

    fn wait(&self, _: &Handle) -> Result<Outcome, String> {
        Ok(Outcome { passed: self.passed, conclusion: if self.passed { "success" } else { "failure" }.to_string(), seconds: 42 })
    }

    fn log(&self, _: &Handle, _: usize) -> Result<String, String> {
        Ok("the last lines".to_string())
    }

    fn fetch(&self, _: &Handle, dir: &Path) -> Result<(), String> {
        self.fetched.borrow_mut().push(dir.to_path_buf());
        if self.uploads {
            let out = dir.join("remote-Linux").join(OUT_DIR);
            fs::create_dir_all(out.join("collect/tool-bin")).map_err(|e| e.to_string())?;
            fs::write(out.join("collect/tool-bin/tool"), "binary").map_err(|e| e.to_string())?;
            fs::write(out.join("result.json"), "{\"result\":\"passed\"}").map_err(|e| e.to_string())?;
        } else {
            fs::create_dir_all(dir.join("remote-Linux")).map_err(|e| e.to_string())?;
            fs::write(dir.join("remote-Linux/remote.log"), "log").map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn delete(&self, target: &Target) -> Result<(), String> {
        self.deleted.borrow_mut().push(target.clone());
        Ok(())
    }

    fn refs(&self, _: &str) -> Result<Vec<String>, String> {
        Ok(self.refs.clone())
    }

    fn limits(&self) -> Limits {
        Limits { calls_per_hour: 1000, parallel: 4 }
    }
}

#[derive(Default)]
struct FakeRepo {
    push_error: Option<String>,
    commits: RefCell<Vec<(Vec<String>, String)>>,
    pushed: RefCell<Vec<(String, String)>>,
}

impl Repo for FakeRepo {
    fn commit(&self, extras: &[Extra], message: &str) -> Result<String, String> {
        self.commits.borrow_mut().push((extras.iter().map(|e| e.path.clone()).collect(), message.to_string()));
        Ok("c0ffee".to_string())
    }

    fn push(&self, commit: &str, branch: &str) -> Result<(), String> {
        self.pushed.borrow_mut().push((commit.to_string(), branch.to_string()));
        match &self.push_error {
            Some(why) => Err(why.clone()),
            None => Ok(()),
        }
    }
}

const NOW: u64 = 1_000_000;

#[test]
fn a_job_that_passed_comes_back_with_its_files_and_its_report_and_the_branch_is_gone() {
    let dir = scratch("passed");
    let (collect, json_to) = (dir.join("collected"), dir.join("result.json"));
    let forge = FakeForge::new(true);
    let repo = FakeRepo::default();
    let forward = vec!["--unknown".to_string(), "run".to_string()];
    let offer = Offer {
        root: dir.clone(),
        file: ".github/workflows/rust.yml",
        job: "no_std_check",
        runner: "ubuntu-22.04".to_string(),
        forward: &forward,
        assume: &[],
        collect: Some(collect.as_path()),
        json_to: Some(json_to.as_path()),
    };
    assert_eq!(run(&forge, &repo, &offer, &[], &dir.join("runs"), NOW), Ok(0));
    let branch = "ci-wip/azci-forge-no_std_check-1000000";
    assert_eq!(repo.pushed.borrow().as_slice(), &[("c0ffee".to_string(), branch.to_string())]);
    let requests = forge.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].reference.as_str(), requests[0].runner.as_str()), (branch, "ubuntu-22.04"));
    assert_eq!(requests[0].artifacts, "azci-forge-out/**");
    assert!(requests[0].command.contains("job '.github/workflows/rust.yml' 'no_std_check' '--unknown' 'run' --native"), "{}", requests[0].command);
    assert_eq!(forge.deleted.borrow().as_slice(), &[Target::Ref(branch.to_string())]);
    assert_eq!(forge.fetched.borrow().as_slice(), &[dir.join("runs/77")]);
    assert_eq!(fs::read_to_string(collect.join("tool-bin/tool")).unwrap(), "binary");
    assert_eq!(fs::read_to_string(&json_to).unwrap(), "{\"result\":\"passed\"}");
}

#[test]
fn a_job_that_failed_is_exit_1_with_its_files_and_the_branch_is_gone_too() {
    let dir = scratch("failed");
    let collect = dir.join("collected");
    let forge = FakeForge::new(false);
    let repo = FakeRepo::default();
    let offer = Offer {
        root: dir.clone(),
        file: "f.yml",
        job: "j",
        runner: "ubuntu-22.04".to_string(),
        forward: &[],
        assume: &[],
        collect: Some(collect.as_path()),
        json_to: None,
    };
    assert_eq!(run(&forge, &repo, &offer, &[], &dir.join("runs"), NOW), Ok(1));
    assert!(collect.join("tool-bin/tool").is_file());
    assert_eq!(forge.deleted.borrow().len(), 1);
}

#[test]
fn a_dispatch_that_fails_still_deletes_the_branch_it_pushed() {
    let dir = scratch("dispatch-fails");
    let mut forge = FakeForge::new(true);
    forge.dispatch_error = Some("GitHub answered 422".to_string());
    let repo = FakeRepo::default();
    let offer = Offer { root: dir.clone(), file: "f.yml", job: "j", runner: "ubuntu-22.04".to_string(), forward: &[], assume: &[], collect: None, json_to: None };
    assert_eq!(run(&forge, &repo, &offer, &[], &dir.join("runs"), NOW), Err("GitHub answered 422".to_string()));
    assert_eq!(forge.deleted.borrow().as_slice(), &[Target::Ref("ci-wip/azci-forge-j-1000000".to_string())]);
    assert!(forge.fetched.borrow().is_empty());
}

#[test]
fn a_push_that_fails_dispatches_nothing_and_deletes_no_branch_of_its_own() {
    let dir = scratch("push-fails");
    let forge = FakeForge::new(true);
    let repo = FakeRepo { push_error: Some("git push: rejected".to_string()), ..FakeRepo::default() };
    let offer = Offer { root: dir.clone(), file: "f.yml", job: "j", runner: "ubuntu-22.04".to_string(), forward: &[], assume: &[], collect: None, json_to: None };
    assert!(run(&forge, &repo, &offer, &[], &dir.join("runs"), NOW).unwrap_err().contains("rejected"));
    assert!(forge.requests.borrow().is_empty());
    assert!(forge.deleted.borrow().is_empty());
}

#[test]
fn the_branches_an_earlier_run_left_are_deleted_when_they_are_a_day_old_and_ours() {
    let dir = scratch("stale");
    let mut forge = FakeForge::new(true);
    forge.refs = vec!["ci-wip/azci-forge-old-100".to_string(), "ci-wip/azci-forge-new-999999".to_string(), "ci-wip/other-1".to_string()];
    let repo = FakeRepo::default();
    let offer = Offer { root: dir.clone(), file: "f.yml", job: "j", runner: "ubuntu-22.04".to_string(), forward: &[], assume: &[], collect: None, json_to: None };
    assert_eq!(run(&forge, &repo, &offer, &[], &dir.join("runs"), NOW), Ok(0));
    assert_eq!(
        forge.deleted.borrow().as_slice(),
        &[Target::Ref("ci-wip/azci-forge-old-100".to_string()), Target::Ref("ci-wip/azci-forge-j-1000000".to_string())]
    );
}

#[test]
fn the_files_asked_for_that_did_not_come_back_are_an_error_that_names_the_run() {
    let dir = scratch("no-upload");
    let mut forge = FakeForge::new(false);
    forge.uploads = false;
    let repo = FakeRepo::default();
    let collect = dir.join("collected");
    let offer = Offer {
        root: dir.clone(),
        file: "f.yml",
        job: "j",
        runner: "ubuntu-22.04".to_string(),
        forward: &[],
        assume: &[],
        collect: Some(collect.as_path()),
        json_to: None,
    };
    let why = run(&forge, &repo, &offer, &[], &dir.join("runs"), NOW).unwrap_err();
    assert!(why.contains("uploaded no azci-forge-out") && why.contains("runs/77"), "{why}");
    assert_eq!(forge.deleted.borrow().len(), 1, "the branch is deleted all the same");
    // and without files asked for, a job that wrote none is only its exit code
    let offer = Offer { root: dir.clone(), file: "f.yml", job: "j", runner: "ubuntu-22.04".to_string(), forward: &[], assume: &[], collect: None, json_to: None };
    assert_eq!(run(&forge, &FakeRepo::default(), &offer, &[], &dir.join("runs2"), NOW), Ok(1));
}

#[test]
fn the_files_of_the_assumed_jobs_are_what_the_commit_is_given() {
    let dir = scratch("extras");
    let forge = FakeForge::new(true);
    let repo = FakeRepo::default();
    let assumed = scratch("extras-files");
    fs::write(assumed.join("one.txt"), "1").unwrap();
    let assume = vec![("build".to_string(), assumed)];
    let offer = Offer { root: dir.clone(), file: "f.yml", job: "j", runner: "ubuntu-22.04".to_string(), forward: &[], assume: &assume, collect: None, json_to: None };
    let extras = gather(&assume, MOST_EXTRA_BYTES).unwrap();
    assert_eq!(run(&forge, &repo, &offer, &extras, &dir.join("runs"), NOW), Ok(0));
    let commits = repo.commits.borrow();
    assert_eq!(commits[0].0, vec!["azci-forge/assume/build/one.txt".to_string()]);
    assert_eq!(commits[0].1, "AzCI: job j of f.yml");
    assert!(forge.requests.borrow()[0].command.contains("--assume 'build=azci-forge/assume/build'"));
}
