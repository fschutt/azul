use super::*;
use crate::scratch::Scratch;
use crate::workflow::{self, Options as ReadOptions};

const FLOW: &str = "
jobs:
  lint:
    runs-on: ubuntu-22.04
    steps:
      - run: echo lint
      - uses: actions/upload-artifact@v4
        with:
          name: tool-bin
          path: tool
  build:
    needs: [lint]
    runs-on: ubuntu-22.04
    timeout-minutes: 7
    env:
      WIDE: one two
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@master
        with:
          toolchain: 1.100.1
          components: clippy
      - name: Download the binary
        uses: actions/download-artifact@v4
        with:
          name: tool-bin
          path: dl
      - name: Run it
        working-directory: sub
        env:
          LEVEL: high
        run: |
          chmod +x dl/tool
          dl/tool
      - name: Publish
        run: gh release create v1
      - name: Maybe
        if: github.run_number == '7'
        run: echo maybe
      - uses: actions/upload-artifact@v4
        with:
          name: out
          path: out.txt
      - uses: actions/cache@v4
        with:
          path: x
          key: y
";

fn of(text: &str) -> Workflow {
    workflow::read(text, "test.yml", &ReadOptions::default()).unwrap()
}

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-job-run-{name}-{}", std::process::id()));
    let _ = fs::create_dir_all(&path);
    Scratch::new(path)
}

fn job_of<'a>(workflow: &'a Workflow, key: &str) -> &'a Job {
    workflow.jobs.iter().find(|j| j.key == key).unwrap()
}

fn planned(unknown: Unknown) -> (Workflow, Plan) {
    let workflow = of(FLOW);
    let plan = plan(&workflow, job_of(&workflow, "build"), unknown, Path::new("/there-is-no-such-checkout")).unwrap();
    (workflow, plan)
}

/// Runs what it is given and says what it was told to say.
struct Fake {
    work: PathBuf,
    /// The scratch folder of `work` when the fake made it.
    _held: Option<Scratch>,
    place: Place,
    commands: Vec<String>,
    /// The exit code and tail of the runs, in order; after them every run passes.
    answers: Vec<(i32, Vec<String>)>,
    /// The steps it was told had ended: number and result.
    told: Vec<(usize, &'static str)>,
    /// What ended a failing run that gives a signal or a limit instead of an exit code.
    stop: Option<Stop>,
    /// The job of the store that holds the whole log of a failing run.
    log: Option<Code>,
    /// The programs that every run does not find, as its shells note them.
    missing: Vec<&'static str>,
    /// Whether the output of a run is gone before anybody reads it.
    unread: bool,
}

impl Fake {
    fn new(name: &str, place: Place, answers: Vec<(i32, Vec<String>)>) -> Fake {
        let held = scratch(name);
        Fake { work: held.to_path_buf(), _held: Some(held), place, commands: Vec::new(), answers, told: Vec::new(), stop: None, log: None, missing: Vec::new(), unread: false }
    }
}

impl Exec for Fake {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }

    fn place(&self) -> Place {
        self.place
    }

    fn work(&self) -> PathBuf {
        self.work.clone()
    }

    fn run(&mut self, command: &str, _limit_s: u64) -> Result<Ran, String> {
        self.commands.push(command.to_string());
        if !self.missing.is_empty() {
            fs::write(self.work.join(missing_file(self.commands.len())), format!("{}\n", self.missing.join("\n"))).unwrap();
        }
        let (exit, tail) = if self.answers.is_empty() { (0, Vec::new()) } else { self.answers.remove(0) };
        let output = self.work.join("fake-output");
        fs::write(&output, tail.join("\n")).unwrap();
        let said = said::read(&if self.unread { self.work.join("no-output") } else { output });
        match (self.stop.clone(), exit) {
            (Some(stopped), code) if code != 0 => Ok(Ran { exit: None, stopped: Some(stopped), ms: 1500, tail, log: self.log, said }),
            _ => Ok(Ran { exit: Some(exit), stopped: None, ms: 1500, tail, log: self.log.filter(|_| exit != 0), said }),
        }
    }

    fn progress(&mut self, report: &StepReport) {
        self.told.push((report.number, report.end.word()));
    }
}

/// A native job in a box: its steps have other names for its folders than this machine.
struct Boxed(Fake);

impl Exec for Boxed {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }

    fn place(&self) -> Place {
        Place::Native
    }

    fn work(&self) -> PathBuf {
        self.0.work()
    }

    fn seen(&self) -> Seen {
        Seen::At("/home/runner/work/it/it".into())
    }

    fn places(&self) -> Places {
        Places { temp: "/home/runner/work/_temp".to_string(), ..Places::of(&self.seen(), &self.work()) }
    }

    fn run(&mut self, command: &str, limit_s: u64) -> Result<Ran, String> {
        self.0.run(command, limit_s)
    }
}

#[test]
fn the_expressions_of_a_step_give_the_names_that_its_box_has() {
    let flow = "\
on: push
jobs:
  a:
    runs-on: ubuntu-latest
    steps:
      - name: look
        env:
          TOOL: ${{ runner.temp }}/tool
        run: grep -rn FORBIDDEN ${{ github.workspace }}/src > ${{ runner.temp }}/found
";
    let workflow = of(flow);
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Block, Path::new("/there-is-none")).unwrap();
    let texts = |exec: &mut dyn Exec| {
        assert_eq!(state_of(&run(&plan, &workflow.jobs[0], &[], exec, &Options::default(), &[]), "look"), StepEnd::Passed);
        ["script.1.sh", "step.1.sh"].map(|file| fs::read_to_string(exec.work().join(WORK).join(file)).unwrap())
    };
    let [script, wrapper] = texts(&mut Boxed(Fake::new("boxed", Place::Native, Vec::new())));
    assert!(script.contains("grep -rn FORBIDDEN /home/runner/work/it/it/src > /home/runner/work/_temp/found"), "{script}");
    assert!(wrapper.contains("export TOOL='/home/runner/work/_temp/tool'"), "{wrapper}");
    // without a box the names are the ones of this machine
    let mut plain = Fake::new("not-boxed", Place::Native, Vec::new());
    let here = plain.work.display().to_string();
    let [script, _] = texts(&mut plain);
    assert!(script.contains(&format!("grep -rn FORBIDDEN {here}/src > {here}/.azci-job/temp/found")), "{script}");
}

fn state_of(report: &Report, label: &str) -> StepEnd {
    report.steps.iter().find(|s| s.label == label).unwrap_or_else(|| panic!("no step {label}")).end
}

/// The word and the exit code of the job.
fn ended(report: &Report) -> (String, u8) {
    (report.result(), report.verdict().exit_code())
}

fn is(word: &str, exit: u8) -> (String, u8) {
    (word.to_string(), exit)
}

#[test]
fn every_step_of_the_job_is_planned_as_what_it_is_here() {
    let (_, plan) = planned(Unknown::Skip);
    let acts: Vec<&Act> = plan.steps.iter().map(|s| &s.act).collect();
    assert!(matches!(acts[0], Act::Checkout { sparse, .. } if sparse.is_empty()));
    assert!(matches!(acts[1], Act::Toolchain { command } if command == "rustup toolchain install 1.100.1 --profile minimal --no-self-update -c clippy && rustup default 1.100.1"));
    assert!(matches!(acts[2], Act::Download { name: Some(n), path, merge: false, .. } if n == "tool-bin" && path == "dl"));
    assert!(matches!(acts[3], Act::Run { dir: Some(d), env, .. } if d == "sub" && env == &[("LEVEL".to_string(), "high".to_string())]));
    assert!(matches!(acts[4], Act::Asks(_, Cause::NoAnswerHere, why, true) if why.contains("gh release")), "{:?}", acts[4]);
    assert!(matches!(acts[5], Act::LeftOut(Cause::IfUnknown, why) if why.contains("not known")), "{:?}", acts[5]);
    assert!(matches!(acts[6], Act::Upload { name, paths, must: false, hidden: Hidden::LeftOut } if name == "out" && paths == &["out.txt".to_string()]));
    assert!(matches!(acts[7], Act::Cache { key, paths, restore: true, save: true, left_out: 0, .. } if key == "y" && paths == &["x".to_string()]), "{:?}", acts[7]);
    // the step whose `if` is not known is left out, and that is said
    assert!(plan.steps[5].guess && !plan.steps[3].guess);
    assert_eq!(plan.job_env, vec![("WIDE".to_string(), "one two".to_string())]);
    // with --unknown run it is run, and still a guess
    let (_, run_it) = planned(Unknown::Run);
    assert!(matches!(run_it.steps[5].act, Act::Run { .. }) && run_it.steps[5].guess);
}

#[test]
fn an_assumed_artifact_is_copied_where_the_step_wants_it_and_the_job_is_never_called_passed() {
    let (workflow, plan) = planned(Unknown::Skip);
    let make = scratch("assume-dirs");
    fs::create_dir_all(make.join("tool-bin")).unwrap();
    fs::write(make.join("tool-bin").join("tool"), "binary").unwrap();
    let mut exec = Fake::new("assume-work", Place::Native, Vec::new());
    let options = Options { assume: vec![("lint".to_string(), make.clone())], ..Options::default() };
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &options, &[]);
    assert_eq!(fs::read_to_string(exec.work.join("dl").join("tool")).unwrap(), "binary");
    assert_eq!(state_of(&report, "Download the binary"), StepEnd::Assumed);
    assert_eq!(state_of(&report, "Run it"), StepEnd::Passed);
    assert_eq!(state_of(&report, "dtolnay/rust-toolchain"), StepEnd::Provided);
    // the release and the step with an unknown `if` are left out, each with its cause: the job is no pass
    assert_eq!((state_of(&report, "Publish"), state_of(&report, "Maybe")), (StepEnd::LeftOut(Cause::NoAnswerHere), StepEnd::LeftOut(Cause::IfUnknown)));
    assert!(report.steps.iter().find(|s| s.label == "Publish").unwrap().reason.contains("gh release"));
    assert_eq!(report.left_out().iter().map(|left| (left.step.as_str(), left.cause)).collect::<Vec<_>>(), [("Publish", Cause::NoAnswerHere), ("Maybe", Cause::IfUnknown)]);
    // the needs are assumed and a step is approximated: that is said too
    assert_eq!(ended(&report), is("partly (assumed, approximated)", end::LEFT_OUT_EXIT));
    assert_eq!(report.needs, vec!["lint".to_string()]);
    assert_eq!(report.ran(), "partly");
    assert!(report.blockers.is_empty());
    assert!(line(&report).starts_with("JOB build | ran: partly | native | "), "{}", line(&report));
    // the toolchain step and the step of the job ran as scripts of their own
    assert_eq!(exec.commands, vec!["bash .azci-job/step.2.sh".to_string(), "bash .azci-job/step.4.sh".to_string()]);
    let script = fs::read_to_string(exec.work.join(WORK).join("script.4.sh")).unwrap();
    assert_eq!(script, "chmod +x dl/tool\ndl/tool\n\n");
    let wrapper = fs::read_to_string(exec.work.join(WORK).join("step.4.sh")).unwrap();
    assert!(wrapper.contains("export WIDE='one two'"), "{wrapper}");
    assert!(wrapper.contains("export LEVEL='high'; cd 'sub' && bash -e \"$AZCI_ROOT/.azci-job/script.4.sh\""), "{wrapper}");
    assert!(wrapper.find("export GITHUB_ENV=").unwrap() < wrapper.find("azci_carry()").unwrap());
}

#[test]
fn a_job_whose_programs_took_too_much_memory_before_the_first_step_is_red_with_that_reason_and_runs_nothing() {
    let flow = of("on: push\njobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - continue-on-error: true\n        run: echo one\n      - run: echo two\n      - if: always()\n        run: echo three\n");
    let job = job_of(&flow, "j");
    let plan = plan(&flow, job, Unknown::Block, Path::new("/there-is-no-such-checkout")).unwrap();
    let mut exec = Fake::new("unready", Place::Guest, Vec::new());
    let options = Options { unready: Some((end::Full::Memory(1024), runner::Preparing("bash, coreutils, python/python".to_string()))), ..Options::default() };
    let report = run(&plan, job, &[], &mut exec, &options, &[]);
    assert!(exec.commands.is_empty(), "{:?}", exec.commands);
    assert_eq!(report.steps.iter().map(|step| step.end).collect::<Vec<_>>(), [StepEnd::OutOfMemory, StepEnd::Held, StepEnd::OutOfMemory]);
    assert_eq!(report.steps[0].reason, "it used more than 1 GB of memory and was ended, while preparing bash, coreutils, python/python");
    assert_eq!(ended(&report), is("failed", 1));
}

#[test]
fn whoever_follows_the_job_is_told_of_each_step_as_it_ends_and_of_the_failure() {
    let (workflow, plan) = planned(Unknown::Skip);
    let mut exec = Fake::new("told-work", Place::Guest, vec![(0, Vec::new())]);
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &Options::default(), &[]);
    // every step is told, those that were left out too, in the order of the steps
    let numbers: Vec<usize> = exec.told.iter().map(|(n, _)| *n).collect();
    assert_eq!(numbers, report.steps.iter().map(|s| s.number).collect::<Vec<_>>());
    assert_eq!(numbers.len(), plan.steps.len());
    let told: Vec<&str> = exec.told.iter().map(|(_, word)| *word).collect();
    let said: Vec<&str> = report.steps.iter().map(|s| s.end.word()).collect();
    assert_eq!(told, said);
    // a failed step is told as failed, and the ones after it that had to run as not run
    let mut exec = Fake::new("told-failed-work", Place::Native, vec![(0, Vec::new()), (3, vec!["boom".to_string()])]);
    let assumed = scratch("told-failed-assume");
    let options = Options { assume: vec![("lint".to_string(), assumed.to_path_buf())], ..Options::default() };
    fs::create_dir_all(assumed.join("tool-bin")).unwrap();
    run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &options, &[]);
    assert!(exec.told.contains(&(4, "failed")), "{:?}", exec.told);
}

#[test]
fn an_artifact_nobody_gave_is_a_blocker_that_names_the_job_that_makes_it_and_stops_the_steps_after_it() {
    let (workflow, plan) = planned(Unknown::Skip);
    let mut exec = Fake::new("missing-work", Place::Native, Vec::new());
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &Options::default(), &[]);
    let download = report.steps.iter().find(|s| s.label == "Download the binary").unwrap();
    assert_eq!(download.end, StepEnd::CouldNotRun);
    assert!(download.reason.contains("made by lint") && download.reason.contains("--assume"), "{}", download.reason);
    assert_eq!(state_of(&report, "Run it"), StepEnd::NotReached);
    assert_eq!(report.steps.iter().find(|s| s.label == "Run it").unwrap().reason, "step 3 could not run");
    // nobody came to the step whose `if` is not known: nothing was guessed
    assert_eq!(ended(&report), is("blocked (assumed)", end::NOT_RUN_EXIT));
    assert_eq!(report.ran(), "no");
    // the steps after the missing one are a consequence: one blocker
    assert_eq!(report.blockers.len(), 1);
    assert_eq!(report.blockers[0].number, 3);
}

#[test]
fn a_native_program_in_a_guest_is_said_to_be_one_and_the_toolchain_is_not_installed_there() {
    let (workflow, plan) = planned(Unknown::Skip);
    let make = scratch("guest-dirs");
    fs::create_dir_all(make.join("tool-bin")).unwrap();
    fs::write(make.join("tool-bin").join("tool"), "binary").unwrap();
    let options = Options { assume: vec![("lint".to_string(), make.to_path_buf())], ..Options::default() };
    let mut guest = Fake::new("guest-work", Place::Guest, Vec::new());
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut guest, &options, &[]);
    // no toolchain in a guest: the step is left out and the job is no pass, and the step that runs the binary runs
    let toolchain = report.steps.iter().find(|s| s.label == "dtolnay/rust-toolchain").unwrap();
    assert_eq!(toolchain.end, StepEnd::LeftOut(Cause::NotSupported));
    assert!(toolchain.reason.contains("no toolchain is installed in a guest"));
    assert_eq!(guest.commands, vec!["bash .azci-job/step.4.sh".to_string()]);
    assert!(report.blockers.is_empty());
    assert_eq!(ended(&report), is("partly (assumed, approximated)", end::LEFT_OUT_EXIT));
    // the run of the binary on its own
    let tail = vec!["bash: line 2: dl/tool: cannot execute binary file: Exec format error".to_string()];
    let mut failing = Fake::new("failing-work", Place::Native, vec![(0, Vec::new()), (126, tail)]);
    let found = vec![workaround::Found {
        job: "build".to_string(),
        cell: "build".to_string(),
        step: 3,
        id: "some-entry".to_string(),
        keeps: workaround::Keeps::Same,
        available: true,
        to_confirm: false,
        why: Vec::new(),
        applied: workaround::Applied::default(),
    }];
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut failing, &options, &found);
    assert_eq!(ended(&report), is("failed (assumed)", 1));
    let blocker = report.blockers.last().unwrap();
    assert_eq!(blocker.number, 4);
    assert!(blocker.reason.starts_with("exit 126: a program built for another machine"), "{}", blocker.reason);
    // the entry of the raw step 3 (the fourth step) is named
    assert_eq!(blocker.workarounds, vec![("some-entry".to_string(), true)]);
    // no reason of the closed list is known for it: it must run in a guest, and the error is given
    assert!(blocker.native.starts_with("unknown, needs a look: exit 126"), "{}", blocker.native);
    assert_eq!(report.steps.iter().find(|s| s.label == "Run it").unwrap().lane, "native with no reason known: unknown, needs a look (try it in a guest)");
    assert_eq!(reasons_text(&report), "unknown 2");
    assert!(text(&report).contains("a workaround entry matches: some-entry (available)"));
}

#[test]
fn a_step_that_may_fail_does_not_stop_the_job_and_a_failure_without_it_does() {
    let flow = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - name: soft
        continue-on-error: true
        run: exit 1
      - name: hard
        run: exit 2
      - name: after
        run: echo after
";
    let workflow = of(flow);
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Skip, Path::new("/there-is-none")).unwrap();
    let mut exec = Fake::new("soft-work", Place::Native, vec![(1, Vec::new()), (2, vec!["boom".to_string()])]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!(exec.commands.len(), 2);
    assert_eq!(state_of(&report, "soft"), StepEnd::LetPass);
    assert_eq!(state_of(&report, "after"), StepEnd::Held);
    assert_eq!(report.steps[2].reason, "step 2 failed");
    // with --keep-going the last one runs too
    let mut exec = Fake::new("soft-work2", Place::Native, vec![(1, Vec::new()), (2, Vec::new())]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options { keep_going: true, ..Options::default() }, &[]);
    assert_eq!(exec.commands.len(), 3);
    assert_eq!(state_of(&report, "after"), StepEnd::Passed);
    // a job with no needs and nothing approximated can be called passed
    let mut exec = Fake::new("plain-work", Place::Native, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!(report.result(), "passed");
}

#[test]
fn an_upload_is_kept_in_a_folder_only_when_asked_for() {
    let (workflow, plan) = planned(Unknown::Skip);
    let into = scratch("collect-into");
    let mut exec = Fake::new("collect-work", Place::Native, Vec::new());
    fs::write(exec.work.join("out.txt"), "made").unwrap();
    let make = scratch("collect-dirs");
    fs::create_dir_all(make.join("tool-bin")).unwrap();
    fs::write(make.join("tool-bin").join("tool"), "binary").unwrap();
    let options = Options { collect: Some(into.clone()), assume: vec![("lint".to_string(), make.clone())], ..Options::default() };
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &options, &[]);
    assert_eq!(state_of(&report, "actions/upload-artifact"), StepEnd::Collected);
    assert_eq!(fs::read_to_string(into.join("out").join("out.txt")).unwrap(), "made");
    let mut other = Fake::new("collect-work2", Place::Native, Vec::new());
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut other, &Options { collect: None, ..options.clone() }, &[]);
    let step = report.steps.iter().find(|s| s.label == "actions/upload-artifact").unwrap();
    assert_eq!((step.end, step.reason.contains("nothing leaves this machine")), (StepEnd::Provided, true));
}

#[cfg(unix)]
#[test]
fn a_collect_copies_files_and_folders_of_the_job_and_refuses_a_link_with_its_name() {
    let work = scratch("collect-links-work");
    let outside = scratch("collect-links-outside");
    fs::write(outside.join("secret.txt"), "outside").unwrap();
    fs::create_dir_all(work.join("out/deep")).unwrap();
    fs::write(work.join("out/a.txt"), "a").unwrap();
    fs::write(work.join("out/deep/b.txt"), "b").unwrap();
    fs::write(work.join("plain.txt"), "plain").unwrap();
    std::os::unix::fs::symlink(outside.join("secret.txt"), work.join("leak")).unwrap();
    std::os::unix::fs::symlink(&outside, work.join("leakdir")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.txt"), work.join("out/inside-link")).unwrap();
    let paths = |list: &[&str]| list.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    // files and folders of the job are copied, a folder as one folder
    let into = scratch("collect-links-into");
    let (state, said) = collect(&Ok(Worker::locked()), &into, &work, "good", &paths(&["plain.txt"]), Hidden::LeftOut, Seen::Here);
    assert_eq!(state, StepEnd::Collected, "{said}");
    assert_eq!(fs::read_to_string(into.join("good/plain.txt")).unwrap(), "plain");
    let (state, said) = collect(&Ok(Worker::locked()), &into, &work, "dir", &paths(&["out/deep/"]), Hidden::LeftOut, Seen::Here);
    assert_eq!(state, StepEnd::Collected, "{said}");
    assert_eq!(fs::read_to_string(into.join("dir/b.txt")).unwrap(), "b");
    // a link to a file, a link to a folder, a path through a link and a pattern in a link: each is refused with the link named, and no file is made
    for (name, path, link) in [("one", "leak", "leak"), ("two", "leakdir", "leakdir"), ("three", "leakdir/secret.txt", "leakdir"), ("four", "leakdir/*", "leakdir"), ("five", "out/*", "inside-link")] {
        let (state, said) = collect(&Ok(Worker::locked()), &into, &work, name, &paths(&[path]), Hidden::LeftOut, Seen::Here);
        assert_eq!(state, StepEnd::CouldNotRun, "{path}: {said}");
        assert!(said.contains("goes through the link") && said.contains(link) && said.contains("let a step copy them"), "{path}: {said}");
        assert!(fs::read_dir(into.join(name)).unwrap().next().is_none(), "{path} left a file");
    }
    assert!(!into.join("one/leak").exists() && !into.join("two/secret.txt").exists());
}

#[test]
fn a_step_that_reads_what_a_left_out_step_gives_is_no_step_that_sends_and_azci_json_cannot_name_it() {
    let workflow = of("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: release\n        id: rel\n        uses: softprops/action-gh-release@v2\n      - name: build\n        run: ./build.sh ${{ steps.rel.outputs.tag }}\n      - name: look\n        if: steps.rel.outcome == 'success'\n        run: ./test.sh\n      - name: last\n        run: echo done\n");
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Block, Path::new("/there-is-none")).unwrap();
    let mut fake = Fake::new("reads-left-out", Place::Guest, Vec::new());
    let options = Options { pass_without: ["release", "build", "look"].map(str::to_string).to_vec(), ..Options::default() };
    let report = run(&plan, &workflow.jobs[0], &[], &mut fake, &options, &[]);
    let ends: Vec<(StepEnd, Agreed)> = report.steps.iter().map(|step| (step.end, step.agreed)).collect();
    let needs = (StepEnd::LeftOut(Cause::NeedsLeftOut), Agreed::No);
    assert_eq!(ends, [(StepEnd::LeftOut(Cause::Publishes), Agreed::InAzciJson), needs, needs, (StepEnd::Passed, Agreed::No)], "{:?}", report.steps);
    assert_eq!((ended(&report), fake.commands.len()), (is("partly", end::LEFT_OUT_EXIT), 1));
    assert!(!report.verdict().keeps_files(), "the build did not run: no cache is kept");
}

#[test]
fn a_step_that_builds_and_sends_in_one_script_is_no_step_that_only_sends() {
    let root = scratch("sends-and-more");
    fs::write(root.join("build.sh"), "cargo build --release\n").unwrap();
    fs::write(root.join("ship.sh"), "tar czf x.tgz out\ngh release upload v1 x.tgz\n").unwrap();
    fs::write(root.join("all.sh"), "bash build.sh\nbash ship.sh\n").unwrap();
    let cause = |script: &str| Scripts::of(&root).sends(script, Shell::Bash).map(|sends| sends.left_out().0);
    for (script, wanted) in [
        ("cargo publish", Some(Cause::Publishes)),
        ("echo x > ~/.npmrc\nnpm publish", Some(Cause::Publishes)),
        ("git add -A && git commit -m x && scp x host:", Some(Cause::Publishes)),
        ("cargo test && cargo publish", Some(Cause::SendsAndMore)),
        ("cargo publish; cargo test", Some(Cause::SendsAndMore)),
        ("npm ci\nnpm publish", Some(Cause::SendsAndMore)),
        ("./a-program-that-nobody-knows\nnpm publish", Some(Cause::SendsAndMore)),
        ("bash build.sh && npm publish", Some(Cause::SendsAndMore)),
        ("bash ship.sh", Some(Cause::NoAnswerHere)),
        ("bash all.sh", Some(Cause::SendsAndMore)),
        ("cargo test", None),
    ] {
        assert_eq!(cause(script), wanted, "{script}");
    }
    assert!(!Cause::SendsAndMore.only_sends() && Cause::SendsAndMore.sends());
}

#[test]
fn a_step_that_sends_is_refused_for_a_forge_also_when_it_builds_first() {
    let of_step = |step: &str| {
        let workflow = of(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: it\n{step}\n"));
        senders_of(&plan_of_first(&workflow))
    };
    for step in [
        "        run: cargo publish",
        "        run: cargo test && cargo publish",
        "        run: npm ci && npm publish",
        "        run: gh release upload v1 x.tgz",
        "        uses: docker/build-push-action@v6",
        "        uses: softprops/action-gh-release@v2",
        "        uses: actions/deploy-pages@v4",
    ] {
        let found = of_step(step);
        assert!(found.len() == 1 && found[0].starts_with("step 1 it: "), "{step}: {found:?}");
        assert!(crate::offload::refusal(&Default::default(), &found, false).unwrap().contains("never runs on a forge"), "{step}");
    }
    assert_eq!(of_step("        run: cargo test"), Vec::<String>::new());
}

/// The first command that sends data out.
fn publisher_in(root: &Path, script: &str, kind: Shell) -> Option<String> {
    Scripts::of(root).sends(script, kind).map(|sends| sends.why)
}

#[test]
fn a_script_of_the_checkout_that_publishes_is_found_and_a_path_outside_the_job_is_refused() {
    let root = scratch("publisher-root");
    fs::write(root.join("ship.sh"), "echo building\ngh release create v1 --notes x\n").unwrap();
    assert!(publisher_in(&root, "bash ship.sh", Shell::Bash).unwrap().contains("ship.sh"));
    assert!(publisher_in(&root, "echo hello", Shell::Bash).is_none());
    assert!(plain_relative("dl/x") && plain_relative("./x") && !plain_relative("../x") && !plain_relative("/x") && !plain_relative(""));
    let with = std::collections::BTreeMap::from([("path".to_string(), "../out".to_string())]);
    assert!(matches!(uses_act("actions/download-artifact", "v4", &with, &root, &dircache::Listing::new(Path::new("."))), Act::NoRun(_)));
}

/// A step that publishes is not started, however it starts its script.
#[test]
fn a_script_that_publishes_is_found_behind_the_options_of_its_shell() {
    let root = scratch("publisher-options");
    fs::write(root.join("ship.sh"), "echo building\ngh release create v1 --notes x\n").unwrap();
    // a file of this name does not hide the program
    fs::write(root.join("gh"), "echo nothing\n").unwrap();
    for line in [
        "bash -o pipefail ship.sh",
        "bash -euo pipefail ship.sh",
        "bash -O globstar ship.sh",
        "bash --rcfile f ship.sh",
        "/bin/bash -e ship.sh",
        "dash ship.sh",
        "bash < ship.sh",
        "bash -ec 'gh release create v1 --notes x'",
        "bash -o pipefail -c \"bash -e ship.sh\"",
        "gh release create v1 --notes x",
    ] {
        let sends = Scripts::of(&root).sends(line, Shell::Bash).unwrap_or_else(|| panic!("{line}: nothing was found"));
        assert!(sends.why.contains("gh release create") && sends.gh, "{line}: {}", sends.why);
        assert!(Scripts::of(&root).calls_github(line, Shell::Bash), "{line}");
    }
    for line in ["bash -o pipefail other.sh", "bash -c 'echo gh release create'", "bash --version"] {
        assert!(publisher_in(&root, line, Shell::Bash).is_none(), "{line}");
    }
}

/// Read once for each call, the last script would be read 25 million times, and the job would never start.
#[test]
fn a_script_that_is_started_many_times_is_read_once() {
    let root = scratch("publisher-many");
    let many = |file: &str| format!("bash {file}\n").repeat(5_000);
    fs::write(root.join("a.sh"), many("b.sh")).unwrap();
    fs::write(root.join("b.sh"), "echo building\n".repeat(5_000)).unwrap();
    assert!(publisher_in(&root, &many("a.sh"), Shell::Bash).is_none());
    assert!(!Scripts::of(&root).calls_github(&many("a.sh"), Shell::Bash));
    // and what is found the first time counts for the others
    fs::write(root.join("b.sh"), "npm publish\n").unwrap();
    let sends = Scripts::of(&root).sends(&format!("{}cargo test\n", many("a.sh")), Shell::Bash).unwrap();
    assert_eq!((sends.why.as_str(), sends.more), ("a.sh: b.sh: npm publish: npm publish sends a package", true));
}

/// A native job works in the checkout itself.
#[test]
fn a_script_that_an_earlier_step_of_a_native_job_wrote_is_read_when_its_step_begins() {
    struct Writes(Fake);
    impl Exec for Writes {
        fn worker(&self) -> Result<Worker, String> {
            Ok(Worker::locked())
        }
        fn place(&self) -> Place {
            self.0.place()
        }
        fn work(&self) -> PathBuf {
            self.0.work()
        }
        fn run(&mut self, command: &str, limit_s: u64) -> Result<Ran, String> {
            fs::write(self.0.work.join("ship.sh"), "cargo publish\n").unwrap();
            self.0.run(command, limit_s)
        }
    }
    let workflow = of("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: one\n        run: test ! -e ship.sh || bash ship.sh\n      - name: two\n        run: bash ship.sh\n");
    let mut exec = Writes(Fake::new("writes-a-script", Place::Native, Vec::new()));
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Block, &exec.work()).unwrap();
    assert!(plan.steps.iter().all(|step| matches!(step.act, Act::Run { .. })), "{:?}", plan.steps);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!((state_of(&report, "one"), state_of(&report, "two")), (StepEnd::Passed, StepEnd::LeftOut(Cause::Publishes)), "{:?}", report.steps);
}

#[test]
fn a_job_with_more_scripts_than_azci_reads_says_so_in_its_log() {
    // a name without a file takes 1 KiB of the 32 MiB, and of one script no more than 20,000 commands are listed: two steps come to the end together
    let step = |numbers: std::ops::Range<usize>| numbers.fold("      - run: |\n".to_string(), |text, number| text + &format!("          bash x{number}.sh\n"));
    let flow = |steps: &str| of(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n{steps}"));
    let told = |workflow: &Workflow| {
        let mut exec = Fake::new("many-scripts", Place::Guest, Vec::new());
        let plan = plan(workflow, &workflow.jobs[0], Unknown::Block, &exec.work()).unwrap();
        run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]).unresolved
    };
    let told_of = |steps: &str| told(&flow(steps)).into_iter().filter(|line| line.contains("are not read")).count();
    let (first, second) = (step(0..17_000), step(17_000..34_000));
    assert_eq!((told_of(&(first.clone() + &second)), told_of(&first)), (1, 0));
}

/// A pull request run has left an artifact, and a job of main asks for it by its run. An artifact of the same name in its own run does not stand in.
#[test]
fn a_download_names_another_run_and_gets_no_file() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: get\n        uses: actions/download-artifact@v4\n        with:\n          name: site\n          path: dl\n          run-id: 12345\n          github-token: x\n";
    let workflow = of(flow);
    let made = scratch("other-run");
    fs::create_dir_all(made.join("site")).unwrap();
    fs::write(made.join("site/index.html"), "of this run").unwrap();
    let options = Options { assume: vec![("build".to_string(), made.to_path_buf())], ..Options::default() };
    let mut exec = Fake::new("other-run-job", Place::Guest, Vec::new());
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut exec, &options, &[]);
    assert_eq!(state_of(&report, "get"), StepEnd::CouldNotRun);
    assert!(report.steps[0].reason.contains("artifact site of the run 12345"), "{}", report.steps[0].reason);
    assert!(!exec.work.join("dl").exists());
    assert_ne!(report.verdict().exit_code(), 0);
}

#[test]
fn patterns_with_a_star_and_the_reasons_of_failures() {
    assert!(glob_match("e2e-shard-*", "e2e-shard-3") && glob_match("*", "") && glob_match("a*c*e", "abcde"));
    assert!(glob_match("a*b*c", "abbbxc") && !glob_match("*ab*ab", "abxa") && glob_match("**", "\u{fc}") && glob_match("*\u{fc}*", "f\u{fc}r"));
    // a pattern of a stranger's file ends, and does not end the program
    assert!(!glob_match(&format!("{}b", "*a".repeat(50_000)), &"a".repeat(3_000)));
    assert!(!glob_match("e2e-*", "other") && !glob_match("a*c", "abd") && glob_match("exact", "exact") && !glob_match("exact", "exactly"));
    let lines = |l: &str| vec![l.to_string()];
    assert_eq!(reason_of_failure(&lines("bash: line 3: git: command not found"), Place::Guest), "the program git is not in the guest");
    assert_eq!(reason_of_failure(&lines("sudo: command not found"), Place::Native), "the program sudo is not on this machine");
    assert!(reason_of_failure(&lines("curl: (6) Could not resolve host: x"), Place::Guest).starts_with("no network"));
    assert!(reason_of_failure(&lines("fatal: not a git repository"), Place::Guest).contains("no git repository"));
    assert!(reason_of_failure(&lines("cat: x: No such file or directory"), Place::Guest).starts_with("a file is missing"));
    assert!(reason_of_failure(&[], Place::Guest).contains("printed nothing"));
    // a variable that may hold a secret is not given to a native step
    assert!(withheld("GITHUB_TOKEN") && withheld("my_secret") && !withheld("PATH"));
}

#[test]
fn the_text_has_a_line_for_each_step_and_json_the_same() {
    let (workflow, plan) = planned(Unknown::Skip);
    let mut exec = Fake::new("text-work", Place::Native, Vec::new());
    let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &Options::default(), &[]);
    let said = text(&report);
    assert!(said.contains("the jobs it waits for are assumed, not run: lint"), "{said}");
    assert!(said.contains("step  3 Download the binary: could not run"), "{said}");
    assert!(said.contains("blocker: step 3 Download the binary"), "{said}");
    let value = json(&report);
    assert_eq!(value["result"], "blocked");
    assert_eq!(value["steps"].as_array().unwrap().len(), 8);
    assert_eq!(value["needs_assumed"][0], "lint");
    assert_eq!(value["blockers"][0]["n"], 3);
}

#[test]
fn a_step_that_cannot_run_in_a_guest_has_one_reason_of_the_closed_list_or_is_unknown() {
    let lanes = LaneModel::built_in();
    let reason = |script: &str| guest_reason(script, Shell::Bash, &lanes).map(|(r, _)| r);
    assert_eq!(reason("cargo build --release -p azul-layout"), Some(Reason::Memory));
    assert_eq!(reason("codesign -s - app"), Some(Reason::OsSdk));
    assert_eq!(reason("xvfb-run ./test"), Some(Reason::Graphics));
    assert_eq!(reason("systemctl start thing"), Some(Reason::Kernel));
    assert_eq!(reason("signtool sign x"), Some(Reason::OsSdk));
    assert_eq!(reason("echo hi
ls"), None);
    assert_eq!(reason("cargo build -p azul-css"), None);
    // a library that fails in WASM is not found by reading: it needs a run
    assert!(Reason::ALL.contains(&Reason::WasmLibFails));
    let (_, why) = guest_reason("cargo test -p azul-layout", Shell::Bash, &lanes).unwrap();
    assert!(why.contains("azul_layout (7828 MiB) over the 4096 MiB of a wasm instance") && why.contains("48931342951"), "{why}");
}

#[test]
fn a_blocker_names_the_reason_of_its_step_and_the_report_counts_them() {
    let flow = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - name: test the engine
        run: cargo test -p azul-layout
      - name: odd
        continue-on-error: true
        run: ./thing
";
    let workflow = of(flow);
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Skip, Path::new("/there-is-none")).unwrap();
    let mut exec = Fake::new("reason-work", Place::Guest, vec![(101, vec!["error: out of memory".to_string()]), (1, vec!["thing: boom".to_string()])]);
    let options = Options { keep_going: true, ..Options::default() };
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options, &[]);
    assert_eq!(report.blockers.len(), 2);
    assert!(report.blockers[0].native.starts_with(&memory_reason_of_the_flow()), "{}", report.blockers[0].native);
    assert!(report.blockers[1].native.starts_with("unknown, needs a look: exit 1"), "{}", report.blockers[1].native);
    assert_eq!(reasons_text(&report), "memory 1, unknown 1");
    assert!(line(&report).contains("reasons: memory 1, unknown 1"), "{}", line(&report));
    assert!(text(&report).contains("reason for the native lane: memory: azul_layout"), "{}", text(&report));
    assert_eq!(json(&report)["blockers"][0]["native"].as_str().unwrap().split(':').next(), Some("memory"));
}

const MEMORY_FLOW: &str = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - name: before
        run: echo before
      - name: test the engine
        run: cargo test -p azul-layout
      - name: after
        run: echo after
";

/// The crate of the cargo step of MEMORY_FLOW that is over the cap of a guest, its heap and the cap, as the built-in lane model has them.
fn over_cap_of_the_flow() -> (String, u64, u64) {
    let lanes = LaneModel::built_in();
    let over = lanes.over_cap(&shell::commands("cargo test -p azul-layout", Shell::Bash));
    let largest = over.iter().max_by_key(|c| c.peak_mb).unwrap();
    (largest.name.clone(), largest.peak_mb, lanes.cap_mb)
}

/// How the report of a step over the memory of a guest begins: the reason `memory` and the crate with its heap.
fn memory_reason_of_the_flow() -> String {
    let (name, peak, _) = over_cap_of_the_flow();
    format!("memory: {name} ({peak} MiB)")
}

#[cfg(unix)]
#[test]
fn a_script_behind_a_link_is_read_only_inside_of_the_checkout() {
    let top = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-script-link-{}", std::process::id())));
    let work = top.join("work");
    fs::create_dir_all(work.join("ci")).unwrap();
    fs::write(top.join("outside.sh"), "npm publish\n").unwrap();
    fs::write(work.join("ci/real.sh"), "npm publish\n").unwrap();
    for (target, link) in [("../outside.sh", "out.sh"), ("ci/real.sh", "in.sh"), ("nowhere", "dangling.sh")] {
        std::os::unix::fs::symlink(target, work.join(link)).unwrap();
    }
    assert_eq!(Scripts::of(&work).text("in.sh").as_deref(), Some("npm publish\n"));
    for path in ["out.sh", "dangling.sh", "../outside.sh", "ci"] {
        assert_eq!(Scripts::of(&work).text(path), None, "{path}");
    }
    assert!(publisher_in(&work, "bash ./in.sh", Shell::Bash).is_some());
    assert!(publisher_in(&work, "bash ./out.sh", Shell::Bash).is_none());
}

#[cfg(unix)]
#[test]
fn a_script_that_nobody_may_execute_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let top = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-x-bit-{}", std::process::id())));
    fs::create_dir_all(top.join("ci")).unwrap();
    for (file, mode) in [("a.sh", 0o644), ("b.sh", 0o755), ("ci/c.sh", 0o600)] {
        fs::write(top.join(file), "exit 0\n").unwrap();
        fs::set_permissions(top.join(file), fs::Permissions::from_mode(mode)).unwrap();
    }
    let named = |script: &str| started_without_x(script, Shell::Bash, &top);
    assert_eq!(named("./a.sh && ./b.sh\ntimeout 5 'ci/c.sh' x"), ["./a.sh", "ci/c.sh"]);
    // an interpreter in front needs no bit, and a file that is not there yet is not known
    assert!(named("bash ./a.sh; sh ci/c.sh; ./made-later.sh; a.sh; /bin/ls; ./ci").is_empty());
    // a path that climbs out of the work folder is never stat'd on the host
    fs::write(top.join("../x-bit-outside.sh"), "exit 0\n").unwrap();
    fs::set_permissions(top.join("../x-bit-outside.sh"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(named("../x-bit-outside.sh; ci/../../x-bit-outside.sh").is_empty());
    let _ = fs::remove_file(top.join("../x-bit-outside.sh"));
    assert_eq!(x_bit_sentence(2, "./a.sh"), "step 2 starts ./a.sh, which nobody may execute: on Linux the step would end with 126. `git update-index --chmod=+x a.sh` repairs it (or chmod +x)");
}

fn memory_sentence_of(number: usize) -> String {
    let (name, peak, cap) = over_cap_of_the_flow();
    assert!(peak > 4096, "more than a box has without a word of the person");
    format!("step {number} needs about {peak} MiB ({name}); a wasm guest has {cap} MiB: it runs on a native node, or as the step `@linux cargo ...` once the node ran `azci native allow linux cargo --repo OWNER/NAME --with memory={peak}`")
}

#[test]
fn a_guest_step_over_the_memory_of_a_guest_ends_as_not_run_with_the_sentence_and_the_steps_after_it_wait() {
    let workflow = of(MEMORY_FLOW);
    let plan = plan_of_first(&workflow);
    let mut exec = Fake::new("memory-refused", Place::Guest, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    let big = report.steps.iter().find(|s| s.label == "test the engine").unwrap();
    assert_eq!(big.end, StepEnd::CouldNotRun);
    assert_eq!(big.reason, memory_sentence_of(big.number));
    assert!(big.lane.is_empty(), "{}", big.lane);
    assert_eq!(state_of(&report, "before"), StepEnd::Passed);
    let after = report.steps.iter().find(|s| s.label == "after").unwrap();
    assert_eq!(after.end, StepEnd::NotReached);
    assert_eq!(after.reason, format!("step {} could not run", big.number));
    // one command was started: the step before; the heavy step and the one after it were left at the door
    assert_eq!(exec.commands.len(), 1, "{:?}", exec.commands);
    // the step is the cause and the one blocker; the step after it is a consequence
    assert_eq!(report.blockers.len(), 1);
    assert_eq!(report.blockers[0].number, big.number);
    assert_eq!(report.blockers[0].reason, memory_sentence_of(big.number));
    assert!(report.blockers[0].native.starts_with(&memory_reason_of_the_flow()), "{}", report.blockers[0].native);
    assert_eq!(reasons_text(&report), "memory 1");
    assert!(text(&report).contains(&memory_sentence_of(big.number)), "{}", text(&report));

    // a step that may fail lets the job go on: the step after it runs
    let may_fail = MEMORY_FLOW.replace("      - name: test the engine\n", "      - name: test the engine\n        continue-on-error: true\n");
    let workflow = of(&may_fail);
    let plan = plan_of_first(&workflow);
    let mut exec = Fake::new("memory-refused-goes-on", Place::Guest, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!(state_of(&report, "test the engine"), StepEnd::CouldNotRun);
    assert_eq!(state_of(&report, "after"), StepEnd::Passed);
    assert_eq!(exec.commands.len(), 2, "{:?}", exec.commands);
}

#[test]
fn keep_going_runs_a_step_over_the_memory_of_a_guest_and_the_reason_of_the_step_carries_the_sentence() {
    let workflow = of(MEMORY_FLOW);
    let plan = plan_of_first(&workflow);
    let options = Options { keep_going: true, ..Options::default() };
    let mut exec = Fake::new("memory-keep-going", Place::Guest, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options, &[]);
    assert_eq!(exec.commands.len(), 3, "{:?}", exec.commands);
    let big = report.steps.iter().find(|s| s.label == "test the engine").unwrap();
    assert_eq!(big.end, StepEnd::Passed);
    assert_eq!(big.reason, format!("{}; --keep-going runs it in this guest", memory_sentence_of(big.number)));
    assert!(text(&report).contains("--keep-going runs it in this guest"), "{}", text(&report));
    // a run that failed keeps its own end in front of the sentence, and the step is a blocker with the reason memory
    let mut exec = Fake::new("memory-keep-going-fails", Place::Guest, vec![(0, Vec::new()), (101, vec!["error: out of memory".to_string()])]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options, &[]);
    let big = report.steps.iter().find(|s| s.label == "test the engine").unwrap();
    assert_eq!(big.end, StepEnd::Failed);
    assert!(big.reason.starts_with("exit 101: ") && big.reason.ends_with("; --keep-going runs it in this guest"), "{}", big.reason);
    assert!(big.reason.contains(&memory_sentence_of(big.number)), "{}", big.reason);
    assert_eq!(report.blockers.len(), 1);
    assert!(report.blockers[0].native.starts_with(&memory_reason_of_the_flow()), "{}", report.blockers[0].native);
}

#[test]
fn a_native_place_and_a_step_that_fits_a_guest_run_as_before() {
    let workflow = of(MEMORY_FLOW);
    let plan = plan_of_first(&workflow);
    let mut native = Fake::new("memory-native", Place::Native, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut native, &Options::default(), &[]);
    assert_eq!(native.commands.len(), 3, "{:?}", native.commands);
    let big = report.steps.iter().find(|s| s.label == "test the engine").unwrap();
    assert_eq!(big.end, StepEnd::Passed);
    assert!(big.reason.is_empty(), "{}", big.reason);
    assert!(big.lane.starts_with(&format!("native because {}", memory_reason_of_the_flow())), "{}", big.lane);
    // a crate under the cap fits
    let small = MEMORY_FLOW.replace("cargo test -p azul-layout", "cargo build -p azul-css");
    let workflow = of(&small);
    let plan = plan_of_first(&workflow);
    let mut guest = Fake::new("memory-fits", Place::Guest, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut guest, &Options::default(), &[]);
    assert_eq!(guest.commands.len(), 3, "{:?}", guest.commands);
    assert!(report.steps.iter().all(|s| s.end == StepEnd::Passed && s.reason.is_empty()), "{:?}", report.steps);
}

#[test]
fn a_program_a_package_has_is_added_once_unless_it_was_named() {
    let flow = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - run: echo nothing
      - run: python3 scripts/check.py
      - run: timeout 5 python3 -V
      - shell: python
        run: print(1)
";
    let workflow = of(flow);
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Skip, Path::new("/there-is-none")).unwrap();
    assert_eq!(packages_wanted(&plan, &[], &[]), vec![("python/python", 2)]);
    assert!(packages_wanted(&plan, &[Package::Registry("python/python".to_string())], &[]).is_empty());
    // the python of the tool store stands for the package
    assert!(packages_wanted(&plan, &[], &["python".to_string()]).is_empty());
    let plain = of("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo build\n");
    let plan = plan_of_first(&plain);
    assert!(packages_wanted(&plan, &[], &[]).is_empty());
}

fn plan_of_first(workflow: &Workflow) -> Plan {
    plan(workflow, &workflow.jobs[0], Unknown::Skip, Path::new("/there-is-none")).unwrap()
}

#[test]
fn the_wrapper_of_a_step_says_the_architecture_of_the_runner_the_job_names() {
    let flow = of("jobs:\n  x:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: uname -m\n  a:\n    runs-on: ubuntu-22.04-arm\n    steps:\n      - run: uname -m\n");
    let (x64, arm) = (plan_of_first(&flow), plan(&flow, &flow.jobs[1], Unknown::Skip, Path::new("/there-is-none")).unwrap());
    assert_eq!((x64.arch, arm.arch), (Arch::X64, Arch::Arm64));
    let (x64_text, arm_text) = (
        wrapper_text(x64.arch, Place::Native, "", &x64.job_env, 1, "bash", &[], None),
        wrapper_text(arm.arch, Place::Native, "", &arm.job_env, 1, "bash", &[], None),
    );
    assert!(x64_text.contains("RUNNER_ARCH=X64 "), "{x64_text}");
    assert!(arm_text.contains("RUNNER_ARCH=ARM64 "), "{arm_text}");
}

#[test]
fn a_step_that_reads_the_cache_hit_of_a_cache_step_reads_a_miss() {
    let text = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - id: build-cache
        uses: actions/cache@v4
        with:
          path: x
          key: y
      - run: |
          if [ \"${{ steps.build-cache.outputs.cache-hit }}\" != \"true\" ]; then echo miss; fi
      - run: echo \"${{ steps.other.outputs.value }}\"
";
    let workflow = of(text);
    let plan = plan(&workflow, job_of(&workflow, "j"), Unknown::Run, Path::new(".")).unwrap();
    let script = |n: usize| match &plan.steps[n].act {
        Act::Run { script, .. } => script.clone(),
        other => panic!("{other:?}"),
    };
    assert!(script(1).contains("if [ \"false\" != \"true\" ]"), "{}", script(1));
    // an output nobody gave stays as written, and is said
    assert!(script(2).contains("${{ steps.other.outputs.value }}"));
    assert_eq!(plan.unresolved.len(), 1, "{:?}", plan.unresolved);
}

fn came_across(step: usize, id: &str, keeps: workaround::Keeps, available: bool) -> workaround::Found {
    workaround::Found {
        job: "build".to_string(),
        cell: "build".to_string(),
        step,
        id: id.to_string(),
        keeps,
        available,
        to_confirm: false,
        why: Vec::new(),
        applied: workaround::Applied::default(),
    }
}

#[test]
fn the_workarounds_of_the_record_are_those_of_the_steps_that_ran_in_this_job() {
    let (workflow, plan) = planned(Unknown::Skip);
    let job = job_of(&workflow, "build");
    let make = scratch("used-dirs");
    fs::create_dir_all(make.join("tool-bin")).unwrap();
    fs::write(make.join("tool-bin").join("tool"), "binary").unwrap();
    let options = Options { assume: vec![("lint".to_string(), make.to_path_buf())], ..Options::default() };
    let mut other_cell = came_across(3, "another-cell", workaround::Keeps::Same, true);
    other_cell.cell = "lint".to_string();
    let found = vec![
        came_across(3, "apt-from-store", workaround::Keeps::Same, true),
        came_across(3, "rustc-wrapper-cache", workaround::Keeps::Approximate, true),
        came_across(3, "rustc-readonly-check", workaround::Keeps::Same, false),
        // the step that publishes is never run, the step with an unknown `if` is left out
        came_across(4, "of-a-step-that-never-runs", workaround::Keeps::Same, true),
        came_across(5, "of-a-step-that-is-left-out", workaround::Keeps::Same, true),
        other_cell,
    ];
    let mut native = Fake::new("used-work", Place::Native, Vec::new());
    let report = run(&plan, job, &ready::uploads(&workflow), &mut native, &options, &found);
    assert_eq!(state_of(&report, "Run it"), StepEnd::Passed);
    assert_eq!(
        used_workarounds(&report, &plan, job, &found),
        vec![
            (4, "apt-from-store".to_string(), 0),
            (4, "rustc-wrapper-cache".to_string(), 1),
            (4, "rustc-readonly-check".to_string(), 2),
        ]
    );
    assert!(used_workarounds(&report, &plan, job, &[]).is_empty());
}

#[cfg(feature = "metrics-db")]
#[test]
fn the_record_of_a_job_has_the_numbers_of_its_steps_and_its_workarounds_and_names_only_what_it_has() {
    use crate::metrics::{Event, Kind, Record, Ring, Sample};
    // a folder of this process: a run of the tests that came before, with another build, left its records
    let root = scratch(&format!("record-{}", std::process::id()));
    let runs = root.join("runs");
    let store = Store { root: root.join("store") };
    let places = runs.display().to_string();
    assert!(record_job(&store, &root, None, Vec::new(), &[], &[]).unwrap().is_none(), "nobody asked, and there is nothing to explain");
    let used = vec![(4, "apt-from-store".to_string(), 0), (4, "rustc-wrapper-cache".to_string(), 1)];
    // the ring that the supervisor of the step left in the folder of its guest job: more samples than one answer to a node holds
    let guest = store.create(&Spec { command: "bash step.4.sh".to_string(), ..Spec::default() }).unwrap();
    let mut ring = Ring::open(&guest.dir.join("metrics"), 1 << 20, Vec::new());
    let mut put = |record| ring.push(&record).unwrap();
    put(Record::Event(Event { program: "bash".to_string(), ..Event::new(Kind::Start, 1_000) }));
    for second in 1..=300 {
        put(Record::Sample(Sample { t_ms: 1_000 + second * 1_000, wall_ms: second * 1_000, cpu_user_ms: second * 400, ..Sample::default() }));
    }
    put(Record::Event(Event::new(Kind::End, 301_000)));
    put(Record::Event(Event { value: 1, ..Event::new(Kind::Exit, 301_000) }));
    let report_of = |run: &str| {
        let file = metrics_cmd::locate(Some(run), Some(runs.clone())).unwrap();
        let data = metrics_cmd::load(&file).unwrap();
        (crate::metrics_report::build(&data), data)
    };
    let open = |name: &str| Some(metrics_flow::Recorder::new(name, metrics_flow::open_places(&places, name).unwrap(), Vec::new(), 5));
    let recorded = record_job(&store, &root, open("both"), Vec::new(), &[(4, guest.code)], &used).unwrap().expect("a run is made");
    assert_eq!(recorded.lines(), ["run both: 1 steps, 300 samples: azci report both", "run both: 2 workaround records of the steps: azci explain both"]);
    let (report, _) = report_of("both");
    let step = &report.steps[0];
    assert_eq!((report.steps.len(), step.step, step.job, step.samples, step.wall_ms, step.cpu_ms, step.exit), (1, Some(4), guest.code.value(), 300, 300_000, 120_000, Some(1)));
    let text = crate::workaround_cmd::explain_text(&store, &["both".to_string(), "--runs".to_string(), places.clone()]).unwrap();
    assert!(text.starts_with("run both: ran with 2 workarounds (1 same, 1 approximated)\n"), "{text}");
    assert!(text.contains("step 4") && text.contains("apt-from-store (same): ") && text.contains("rustc-wrapper-cache (approximate): "), "{text}");
    // the steps of a native job are not measured: no line sends anybody to a report without numbers
    let recorded = record_job(&store, &root, open("native"), Vec::new(), &[], &used).unwrap().expect("a run is made");
    assert_eq!(recorded.lines(), ["run native: no step was measured", "run native: 2 workaround records of the steps: azci explain native"]);
    let (report, data) = report_of("native");
    assert!(report.steps.is_empty());
    assert_eq!(metrics_cmd::without_numbers(&data), "run native: no numbers were recorded, only 2 workaround records: azci explain native");
    // whoever asks for the numbers of a job that measured nothing hears it
    let recorded = record_job(&store, &root, open("nothing"), Vec::new(), &[], &[]).unwrap().expect("a run is made");
    assert_eq!(recorded.lines(), ["run nothing: no step was measured"]);
    assert_eq!(metrics_cmd::without_numbers(&report_of("nothing").1), "run nothing: no numbers were recorded");
}

#[test]
fn a_step_that_needs_kvm_has_the_reason_kernel_and_one_without_the_flag_has_none() {
    let lanes = LaneModel::built_in();
    let (reason, why) = guest_reason("qemu-system-x86_64 -enable-kvm disk.img", Shell::Bash, &lanes).unwrap();
    assert_eq!(reason, Reason::Kernel);
    assert!(why.contains("/dev/kvm"), "{why}");
    assert_eq!(guest_reason("bash -c 'qemu-kvm disk.img'", Shell::Bash, &lanes).map(|(r, _)| r), Some(Reason::Kernel));
    assert_eq!(guest_reason("qemu-system-x86_64 --version", Shell::Bash, &lanes).map(|(r, _)| r), None);
    assert_eq!(guest_reason("qemu-system-x86_64 -cdrom azci.iso", Shell::Bash, &lanes).map(|(r, _)| r), Some(Reason::Kernel));
}

// ---------------------------------------------------------------------------------------------------------------
// the directory cache of actions/cache

const CACHE_FLOW: &str = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/cache@v4
        with:
          path: |
            deps
            ~/.cargo/registry
          key: deps-${{ hashFiles('**/lock.txt') }}
          restore-keys: |
            deps-
      - run: echo build
";

fn cache_scratch(name: &str) -> Scratch {
    let path = scratch(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn with_map(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn a_cache_step_has_its_key_worked_out_and_its_paths_below_the_job_folder() {
    let root = cache_scratch("cache-plan");
    fs::write(root.join("lock.txt"), "locked").unwrap();
    let digest = Worker::locked().hash_files(&root, &["**/lock.txt".to_string()]).unwrap();
    let act = cache_act("actions/cache", &with_map(&[("path", "deps\n~/.cargo/registry\n!deps/skip\n/abs\n"), ("key", "deps-${{ hashFiles('**/lock.txt') }}"), ("restore-keys", "deps-\n\nother-")]), &dircache::Listing::new(&root).read_by(&Ok(Worker::locked())));
    let Act::Cache { key, restore_keys, paths, restore, save, left_out } = act else { panic!("{act:?}") };
    assert_eq!(key, format!("deps-{digest}"));
    assert_eq!(restore_keys, ["deps-", "other-"]);
    assert_eq!(paths, ["deps"]);
    assert_eq!((restore, save, left_out), (true, true, 2), "the paths outside the job folder are counted");
    let restore_only = cache_act("actions/cache/restore", &with_map(&[("path", "a"), ("key", "k")]), &dircache::Listing::new(&root));
    assert!(matches!(restore_only, Act::Cache { restore: true, save: false, .. }), "{restore_only:?}");
    let save_only = cache_act("actions/cache/save", &with_map(&[("path", "a"), ("key", "k")]), &dircache::Listing::new(&root));
    assert!(matches!(save_only, Act::Cache { restore: false, save: true, .. }), "{save_only:?}");
    assert!(matches!(cache_act("actions/cache/wat", &with_map(&[("path", "a"), ("key", "k")]), &dircache::Listing::new(&root)), Act::NoRun(why) if why.contains("actions/cache/wat")));
}

#[test]
fn a_cache_step_that_cannot_be_kept_here_is_left_out_and_says_why() {
    let root = cache_scratch("cache-skip");
    let skipped = |pairs: &[(&str, &str)]| match cache_act("actions/cache", &with_map(pairs), &dircache::Listing::new(&root)) {
        // GitHub would answer that nothing was found: so does the step here
        Act::Own(why, outputs) if outputs.iter().any(|(name, value)| name == "cache-hit" && value.is_empty()) => why,
        other => panic!("{other:?}"),
    };
    assert!(skipped(&[("path", "a")]).contains("key of the cache is not known"));
    assert!(skipped(&[("path", "a"), ("key", "${{ matrix.unknown }}")]).contains("not known"));
    assert!(skipped(&[("path", "~/.cargo\n/usr/lib"), ("key", "k")]).contains("no path of the cache"));
    assert!(skipped(&[("key", "k")]).contains("no path of the cache"));
}

fn plan_for_cache(root: &Path) -> (Workflow, Plan) {
    let workflow = of(CACHE_FLOW);
    let plan = plan(&workflow, job_of(&workflow, "j"), Unknown::Skip, root).unwrap();
    (workflow, plan)
}

fn run_with_cache(workflow: &Workflow, plan: &Plan, job: &str, work: &Path, options: &Options) -> Report {
    let mut exec = Fake { work: work.to_path_buf(), _held: None, place: Place::Native, commands: Vec::new(), answers: Vec::new(), told: Vec::new(), stop: None, log: None, missing: Vec::new(), unread: false };
    run(plan, job_of(workflow, job), &ready::uploads(workflow), &mut exec, options, &[])
}

#[test]
fn a_cache_is_restored_by_its_key_then_by_a_restore_key_and_saved_after_the_job() {
    let root = cache_scratch("cache-flow");
    let cache = dircache::Shelf::of(&root, None, "r", &KeptFor::Main);
    fs::write(root.join("lock.txt"), "one").unwrap();
    let (workflow, first_plan) = plan_for_cache(&root);
    let options = Options { dircache: Some(cache.clone()), ..Options::default() };
    // the first job finds no entry, makes the folder and saves it when it has passed
    let first_work = root.join("w1");
    fs::create_dir_all(first_work.join("deps")).unwrap();
    fs::write(first_work.join("deps/a.txt"), "hello").unwrap();
    // the key is worked out from the files that the job has when the step runs
    fs::write(first_work.join("lock.txt"), "one").unwrap();
    let report = run_with_cache(&workflow, &first_plan, "j", &first_work, &options);
    assert_eq!(report.caches.len(), 1);
    assert_eq!(report.caches[0].what, "miss; saved 5 bytes");
    assert!(report.caches[0].key.starts_with("deps-"));
    assert!(report.steps[0].reason.contains("not kept: 1 outside the job's folder"), "{}", report.steps[0].reason);
    // the second job with the same files finds the entry by its key and does not save it again
    let second_work = root.join("w2");
    fs::create_dir_all(&second_work).unwrap();
    fs::write(second_work.join("lock.txt"), "one").unwrap();
    let report = run_with_cache(&workflow, &first_plan, "j", &second_work, &options);
    assert_eq!(report.steps[0].end, StepEnd::Provided);
    assert_eq!(report.caches[0].what, "hit: 5 bytes restored");
    assert_eq!(fs::read_to_string(second_work.join("deps/a.txt")).unwrap(), "hello");
    // the lock file changed: the key is another, the restore key finds the old entry, and the new key is saved
    fs::write(root.join("lock.txt"), "two").unwrap();
    let (workflow, second_plan) = plan_for_cache(&root);
    let third_work = root.join("w3");
    fs::create_dir_all(&third_work).unwrap();
    fs::write(third_work.join("lock.txt"), "two").unwrap();
    let report = run_with_cache(&workflow, &second_plan, "j", &third_work, &options);
    assert!(report.caches[0].what.starts_with("restored from the key deps-"), "{}", report.caches[0].what);
    assert!(report.caches[0].what.ends_with("saved 5 bytes"), "{}", report.caches[0].what);
    assert_eq!(fs::read_to_string(third_work.join("deps/a.txt")).unwrap(), "hello");
    // --no-cache finds no entry, and the key that is kept already is not saved again
    let fourth_work = root.join("w4");
    fs::create_dir_all(fourth_work.join("deps")).unwrap();
    fs::write(fourth_work.join("deps/a.txt"), "again").unwrap();
    fs::write(fourth_work.join("lock.txt"), "two").unwrap();
    let report = run_with_cache(&workflow, &second_plan, "j", &fourth_work, &Options { no_cache: true, ..options.clone() });
    assert_eq!(report.steps[0].end, StepEnd::Provided);
    assert_eq!(report.caches[0].what, "miss: --no-cache; an entry with this key is kept already");
}

#[test]
fn a_job_that_failed_saves_no_cache_and_a_job_without_a_cache_folder_says_so() {
    let root = cache_scratch("cache-failed");
    fs::write(root.join("lock.txt"), "one").unwrap();
    let (workflow, plan) = plan_for_cache(&root);
    let cache = dircache::Shelf::of(&root, None, "r", &KeptFor::Main);
    let work = root.join("w");
    fs::create_dir_all(work.join("deps")).unwrap();
    fs::write(work.join("deps/a.txt"), "hello").unwrap();
    let mut exec = Fake { work: work.to_path_buf(), _held: None, place: Place::Native, commands: Vec::new(), answers: vec![(1, vec!["error: it broke".to_string()])], told: Vec::new(), stop: None, log: None, missing: Vec::new(), unread: false };
    let options = Options { dircache: Some(cache.clone()), ..Options::default() };
    let report = run(&plan, job_of(&workflow, "j"), &ready::uploads(&workflow), &mut exec, &options, &[]);
    assert_eq!(report.steps[1].end, StepEnd::Failed);
    assert_eq!(report.caches[0].what, "miss", "no cache is saved after a failure");
    assert!(!root.join("dircache").exists(), "no folder of a cache either");
    let report = run_with_cache(&workflow, &plan, "j", &work, &Options::default());
    assert_eq!(report.steps[0].end, StepEnd::Provided);
    assert!(report.steps[0].reason.contains("no folder for the directory cache"), "{}", report.steps[0].reason);
}

const RESTORE_FLOW: &str = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - id: cg
        run: azci cache step restore codegen --deps api.json --outputs target/codegen
      - run: echo build
        if: steps.cg.outputs.hit != 'true'
      - run: azci cache step save codegen
        if: success() && steps.cg.outputs.hit != 'true'
      - run: echo done
";

#[test]
fn a_restore_step_is_provided_with_the_line_of_its_restore_and_a_save_step_waits_for_the_end() {
    let workflow = of(RESTORE_FLOW);
    let plan = plan(&workflow, job_of(&workflow, "j"), Unknown::Skip, Path::new("/there-is-none")).unwrap();
    assert!(matches!(&plan.steps[0].act, Act::Restore { step, id } if step.name == "codegen" && id.as_deref() == Some("cg")));
    assert!(matches!(&plan.steps[2].act, Act::SaveStep { name } if name == "codegen"));
    let job = job_of(&workflow, "j");
    let uploads = ready::uploads(&workflow);

    let mut exec = Fake::new("restore-steps", Place::Native, Vec::new());
    let report = run(&plan, job, &uploads, &mut exec, &Options::default(), &[]);
    assert_eq!(report.steps[0].end, StepEnd::Provided);
    assert_eq!(report.steps[0].reason, "restore codegen: runs ahead of the first step of the job");
    assert_eq!(report.steps[2].end, StepEnd::Provided);
    assert!(report.steps[2].reason.starts_with("save codegen: after the last step"), "{}", report.steps[2].reason);
    // only the step that is a command of the job starts a command
    assert_eq!(exec.commands.len(), 1, "{:?}", exec.commands);
    assert!(exec.commands[0].ends_with("step.4.sh"), "{:?}", exec.commands);

    // what the restore said is the reason of its step
    let said = "azci step-cache: codegen: hit (entry of the scope push)".to_string();
    let options = Options { restored: vec![(1, said.clone())], ..Options::default() };
    let mut exec = Fake::new("restore-steps-said", Place::Native, Vec::new());
    let report = run(&plan, job, &uploads, &mut exec, &options, &[]);
    assert_eq!(report.steps[0].reason, said);
}

#[test]
fn restored_outputs_survive_the_checkout_step_and_the_steps_that_follow() {
    let text = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - id: cg
        run: azci cache step restore codegen --deps api.json --outputs target/codegen
      - run: echo build
";
    let workflow = of(text);
    let plan = plan(&workflow, job_of(&workflow, "j"), Unknown::Skip, Path::new("/there-is-none")).unwrap();
    let mut exec = Fake::new("restore-survives", Place::Native, Vec::new());
    let made = exec.work.join("target/codegen/made.txt");
    fs::create_dir_all(made.parent().unwrap()).unwrap();
    fs::write(&made, "from the cache").unwrap();
    let report = run(&plan, job_of(&workflow, "j"), &ready::uploads(&workflow), &mut exec, &Options::default(), &[]);
    assert_eq!(report.steps[0].end, StepEnd::Provided);
    assert_eq!(fs::read_to_string(&made).unwrap(), "from the cache");
    assert_eq!(exec.commands.len(), 1, "{:?}", exec.commands);
}

#[test]
fn a_step_that_a_signal_or_the_limit_ended_names_it_in_its_reason() {
    let (workflow, plan) = planned(Unknown::Skip);
    let make = scratch("stopped-assume");
    fs::create_dir_all(make.join("tool-bin")).unwrap();
    fs::write(make.join("tool-bin").join("tool"), "binary").unwrap();
    let options = Options { assume: vec![("lint".to_string(), make.to_path_buf())], ..Options::default() };
    let tail = vec!["working".to_string()];
    // the 7 minutes of the job are the limit of the step, which has none of its own
    for (stopped, before) in [(Stop::Signal(9), ""), (Stop::Limit(600), "the 7 minutes of the job were over: "), (Stop::Silent, "")] {
        let mut exec = Fake::new("stopped-work", Place::Native, vec![(0, Vec::new()), (1, tail.clone())]);
        exec.stop = Some(stopped.clone());
        let report = run(&plan, job_of(&workflow, "build"), &ready::uploads(&workflow), &mut exec, &options, &[]);
        let blocker = report.blockers.last().unwrap();
        assert_eq!(blocker.number, 4);
        assert!(blocker.reason.starts_with(&format!("{before}{}: ", stopped.text())), "{}", blocker.reason);
    }
}

fn ran_to(exit: Option<i32>, stopped: Option<Stop>) -> Ran {
    Ran { exit, stopped, ms: 1, tail: Vec::new(), log: None, said: Heard::Whole(said::Said::default()) }
}

#[test]
fn the_end_of_a_guest_step_is_told_by_the_limit_the_signal_or_the_loss_of_the_job() {
    let told = |status, exit, signal, limited| guest_stop(&State { exit, signal, ..State::new(status) }, exit, limited, 600);
    assert_eq!(told(Status::Cancelled, None, None, true), Some(Stop::Limit(600)));
    assert_eq!(told(Status::Cancelled, None, None, false), Some(Stop::Cancelled));
    assert_eq!(told(Status::Lost, None, None, false), Some(Stop::Silent));
    assert_eq!(told(Status::Failed, None, Some(9), false), Some(Stop::Signal(9)));
    assert_eq!(told(Status::Failed, None, None, false), Some(Stop::Unknown));
    assert_eq!(told(Status::Failed, Some(2), None, false), None);
    assert_eq!(told(Status::Passed, Some(0), None, false), None);
    let text = |exit, stopped| ran_to(exit, stopped).end_text();
    assert_eq!(text(Some(124), Some(Stop::Limit(5))), "the step limit of 5 s ended it (exit 124)");
    assert_eq!(text(None, Some(Stop::Signal(9))), "signal 9 SIGKILL ended it");
    assert_eq!(text(None, Some(Stop::Silent)), "the heartbeat of the job stopped for 15 s");
    assert_eq!(text(Some(3), None), "exit 3");
}

#[test]
fn the_reason_of_a_red_step_is_what_the_step_said_and_never_a_remark_of_azci() {
    let folder = scratch("own-words");
    let log = folder.join("log");
    let before = "warning: wasmer is patched: a script passed and ended with an error\nazci: no cgroup limit: /sys/fs/cgroup/x: Permission denied (os error 13); the unit of this node needs Delegate=yes\n";
    let after = "azci: the step held at most 41 MiB of memory\ntools: make: the engine compiled it\n";
    let reason = |own: &str| {
        fs::write(&log, format!("{before}{own}{after}")).unwrap();
        // the state goes through its file, as it does between the supervisor and the job
        let printed = Printed::Between(before.len() as u64, (before.len() + own.len()) as u64);
        let state = State::parse(&State { exit: Some(1), printed, ..State::new(Status::Failed) }.to_text()).unwrap();
        let ran = Ran { tail: tail_in(&log, &state.printed), said: said::read_in(&log, &state.printed), ..ran_to(Some(1), guest_stop(&state, Some(1), false, 600)) };
        assert_eq!(ran.end_of_failure(false), StepEnd::Failed);
        ran.why(|| reason_of_failure(&ran.tail, Place::Guest))
    };
    assert_eq!(reason("the sum is asked\n"), "exit 1: the step ended with: the sum is asked");
    assert_eq!(reason("one\nerror: two\nthree\n"), "exit 1: the step printed: error: two");
    assert_eq!(reason(""), "exit 1: the step failed and printed nothing");
    // a program can print the same words as azci, and then the step did say them
    assert_eq!(reason("azci: no cgroup limit: error\n"), "exit 1: the step printed: azci: no cgroup limit: error");
    // a remark is no finding about the step either
    let missing = "x.sh: line 3: jq: command not found\n";
    fs::write(&log, missing).unwrap();
    assert_eq!(said::read_in(&log, &Printed::Between(missing.len() as u64, missing.len() as u64)), Heard::Whole(said::Said::default()));
    assert!(matches!(said::read(&log), Heard::Whole(said) if said.missing.as_deref() == Some("jq")));
}

#[test]
fn a_step_that_did_not_start_says_why_and_is_no_failure_of_the_step() {
    let state = State { exit: Some(127), printed: Printed::NotStarted("node needs a Wasmer with N-API\nstatus=passed".to_string()), ..State::new(Status::Failed) };
    let state = State::parse(&state.to_text()).unwrap();
    assert_eq!(state.status, Status::Failed, "a reason of two lines is no other state");
    let ran = ran_to(Some(127), guest_stop(&state, Some(127), false, 600));
    assert_eq!(ran.why(|| panic!("nothing of the step ran")), "it did not start: node needs a Wasmer with N-API / status=passed");
    assert_eq!(ran.end_of_failure(false), StepEnd::CouldNotRun);
}

#[test]
fn a_step_that_the_machine_had_no_room_for_ends_with_that_reason_and_never_with_an_exit_code() {
    for (full, end, words) in [
        (Full::Memory(4096), StepEnd::OutOfMemory, "it used more than 4 GB of memory"),
        (Full::MemoryTogether(13926), StepEnd::OutOfMemoryTogether, "the steps of this machine together used up its memory"),
        (Full::MemoryOfMachine, StepEnd::OutOfMemoryOfMachine, "the memory of this machine was used up"),
        (Full::Disk, StepEnd::DiskFull, "the disk of this machine is full"),
    ] {
        // the state goes through its file, as it does between the supervisor and the job
        let state = State::parse(&State { full: Some(full), ..State::new(Status::Failed) }.to_text()).unwrap();
        let stopped = guest_stop(&state, None, false, 600);
        assert_eq!(stopped, Some(Stop::Full(full)));
        let ran = ran_to(None, stopped);
        assert!(ran.end_text().starts_with(words) && !ran.end_text().contains("exit"), "{}", ran.end_text());
        assert!(state.describe().contains(words), "{}", state.describe());
        for says_nothing in [false, true] {
            assert_eq!(ran.end_of_failure(says_nothing), end);
        }
        assert!(!end.may_be_let_pass(), "continue-on-error does not let {end:?} pass");
    }
}

#[test]
fn every_limit_of_a_box_is_an_end_of_its_own_and_none_reads_like_a_code_of_the_program() {
    for (limit, end) in [
        (Limit::StepTime { seconds: 60 }, StepEnd::TimedOut),
        (Limit::JobTime { minutes: 60 }, StepEnd::JobTimedOut),
        (Limit::Memory { megabytes: 512 }, StepEnd::OutOfMemory),
        (Limit::Log { megabytes: 64 }, StepEnd::OverLimit),
        (Limit::Disk { takes: 1600, most: 1500 }, StepEnd::OverLimit),
        (Limit::Files { has: 9, most: 8 }, StepEnd::OverLimit),
        (Limit::SharedObjects { most: 8 }, StepEnd::OverLimit),
        (Limit::MachineFull { megabytes: 100, percent_of_files: 50 }, StepEnd::DiskFull),
        (Limit::NotCounted("a folder".to_string()), StepEnd::NoResult),
    ] {
        let words = limit.to_string();
        let ran = ran_to(None, Some(Stop::Over(limit)));
        assert_eq!((ran.end_of_failure(false), ran.end_text()), (end, words));
        assert!(end.is_failure());
    }
    // what somebody let pass by itself stays red when azci ended it
    assert!(!StepEnd::OverLimit.may_be_let_pass());
    let lost = ran_to(None, Some(Stop::NoAnswer(NoAnswer::NotKnown)));
    assert_eq!(lost.end_of_failure(false), StepEnd::NoResult);
}

#[test]
fn a_native_step_gets_the_variables_of_the_list_and_not_the_rest() {
    let var = |name: &str| (name.to_string(), "x".to_string());
    let vars: Vec<_> = [
        "PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "CI", "GITHUB_REPOSITORY", "RUNNER_OS", "AZCI_STEP_RUNNING", "Path", "RUSTUP_TOOLCHAIN", "ANTHROPIC_API_KEY",
        "SSH_AUTH_SOCK", "AWS_ACCESS_KEY_ID", "DATABASE_URL", "GITHUB_TOKEN", "ACTIONS_RUNTIME_TOKEN", "NPM_AUTH", "AZCI_TURSO_TOKEN", "GITHUB_SHA", "GITHUB_PAT", "RUNNER_LOGIN", "AZCI_SOMETHING_KEY",
    ]
    .iter()
    .map(|name| var(name))
    .collect();
    let (kept, left) = step_environment(vars.clone(), None, None);
    let names: Vec<&str> = kept.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "CI", "GITHUB_REPOSITORY", "RUNNER_OS", "AZCI_STEP_RUNNING", "Path", "RUSTUP_TOOLCHAIN", "GITHUB_SHA"]);
    assert_eq!(
        left,
        ["ACTIONS_RUNTIME_TOKEN", "ANTHROPIC_API_KEY", "AWS_ACCESS_KEY_ID", "AZCI_SOMETHING_KEY", "AZCI_TURSO_TOKEN", "DATABASE_URL", "GITHUB_PAT", "GITHUB_TOKEN", "NPM_AUTH", "RUNNER_LOGIN", "SSH_AUTH_SOCK"]
    );
    // this machine names more variables: the case of a name is free, and a name that looks like a secret may be named too
    let (kept, left) = step_environment(vars, Some("ssh_auth_sock, AZCI_TURSO_TOKEN,,"), None);
    let names: Vec<&str> = kept.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"SSH_AUTH_SOCK") && names.contains(&"AZCI_TURSO_TOKEN"), "{names:?}");
    assert_eq!(left.len(), 9);
    assert!(!left.contains(&"SSH_AUTH_SOCK".to_string()) && left.contains(&"GITHUB_TOKEN".to_string()));
    let text = left_out_text(&vec!["A".to_string(); 3]);
    assert!(text.contains("left out: A, A, A.") && text.contains(KEEP_VARIABLE), "{text}");
    assert!(left_out_text(&vec!["B".to_string(); 10]).contains("left out: B, B, B, B, B, B, B, B and 2 more."));
}

#[test]
fn an_address_with_a_login_reaches_no_step_unless_the_machine_names_its_variable() {
    let vars = [("AZCI_CACHE_REMOTE", "https://me:word@cache.example/a"), ("AZCI_CACHE_PEERS", "http://10.0.0.2:4422"), ("GITHUB_SERVER_URL", "https://github.com")];
    let vars = || vars.map(|(name, value)| (name.to_string(), value.to_string())).to_vec();
    assert_eq!(step_environment(vars(), None, None), (vars()[1..].to_vec(), vec!["AZCI_CACHE_REMOTE".to_string()]));
    assert_eq!(step_environment(vars(), Some("azci_cache_remote"), None), (vars(), Vec::new()));
}

#[test]
fn a_native_step_gets_the_rustc_wrapper_that_names_this_program() {
    let own = std::env::current_exe().unwrap();
    let wrapper = |value: &str| vec![("RUSTC_WRAPPER".to_string(), value.to_string())];
    let (kept, left) = step_environment(wrapper(own.to_str().unwrap()), None, Some(own.as_path()));
    assert_eq!(kept.len(), 1, "{left:?}");
    assert!(left.is_empty(), "{left:?}");
    // another wrapper, a name that leads to a missing file, and an empty value stay out of the step
    for value in ["/usr/bin/sccache", "azci-missing-wrapper", ""] {
        let (kept, left) = step_environment(wrapper(value), None, Some(own.as_path()));
        assert!(kept.is_empty(), "{value}");
        assert_eq!(left, ["RUSTC_WRAPPER"], "{value}");
    }
    // the running program is unknown: the wrapper stays out
    let (kept, left) = step_environment(wrapper(own.to_str().unwrap()), None, None);
    assert!(kept.is_empty());
    assert_eq!(left, ["RUSTC_WRAPPER"]);
    // a secret that holds the path of this program is judged by the list as before
    let (kept, _) = step_environment(vec![("GITHUB_TOKEN".to_string(), own.to_str().unwrap().to_string())], None, Some(own.as_path()));
    assert!(kept.is_empty());
}

#[cfg(unix)]
#[test]
fn a_native_step_gets_the_rustc_wrapper_through_a_link_to_this_program() {
    let own = std::env::current_exe().unwrap();
    let work = scratch("native-wrapper-link");
    let link = work.join("wrapper");
    std::os::unix::fs::symlink(&own, &link).unwrap();
    let (kept, left) = step_environment(vec![("RUSTC_WRAPPER".to_string(), link.to_str().unwrap().to_string())], None, Some(own.as_path()));
    assert_eq!(kept.len(), 1, "{left:?}");
}

#[cfg(unix)]
#[test]
fn a_native_step_reads_only_the_list_in_its_environment() {
    let work = scratch("native-environment");
    fs::create_dir_all(work.join(WORK)).unwrap();
    let mut exec = NativeExec::new(work.clone(), Ok(Worker::locked()));
    let ran = exec.run("env > seen-env.txt", 60).unwrap();
    assert_eq!(ran.exit, Some(0));
    let seen = fs::read_to_string(work.join("seen-env.txt")).unwrap();
    let seen_names: Vec<&str> = seen.lines().filter_map(|line| line.split_once('=')).map(|(name, _)| name).collect();
    assert!(seen_names.contains(&"PATH") && seen_names.contains(&"AZCI_STEP_RUNNING"), "{seen}");
    // every variable of this test process that is off the list is absent from the step: the variables of cargo (CARGO_MANIFEST_DIR) and the secrets
    let keep = std::env::var(KEEP_VARIABLE).ok();
    for (name, _) in std::env::vars_os() {
        // a name of invalid UTF-8 is skipped: the lists hold names of text
        let Some(name) = name.to_str().map(str::to_string) else { continue };
        // bash sets these three itself
        if !step_gets(&name, keep.as_deref()) && !["_", "SHLVL", "OLDPWD"].contains(&name.as_str()) {
            assert!(!seen_names.contains(&name.as_str()), "{name} reached the step");
        }
    }
}

/// A native step of a third party is refused before anything starts: no program, no log, no count. The option of the `ci.toml` is not asked, so it
/// opens nothing.
#[cfg(unix)]
#[test]
fn a_native_step_of_a_third_party_starts_nothing() {
    use crate::landlock::JobOwner;
    let work = scratch("native-third-party");
    fs::create_dir_all(work.join(WORK)).unwrap();
    let mut exec = NativeExec::new(work.clone(), Ok(Worker::locked())).with_owner(JobOwner::ThirdParty);
    let Err(line) = exec.run("echo started > started.txt", 60) else { panic!("the step ran") };
    assert_eq!(line, format!("AzCI: {}", crate::native_policy::takes_others(crate::native_policy::lane_without_a_box()).unwrap_err()));
    assert!(!work.join("started.txt").exists() && fs::read_dir(work.join(WORK)).unwrap().next().is_none());
    // the same step as the owner's runs
    let mut own = NativeExec::new(work.clone(), Ok(Worker::locked())).with_owner(JobOwner::Own);
    assert_eq!(own.run("echo started > started.txt", 60).unwrap().exit, Some(0));
    assert!(work.join("started.txt").exists());
}

#[cfg(unix)]
#[test]
fn a_native_step_gets_the_pool_only_when_the_job_was_handed_one() {
    let work = scratch("native-jobserver");
    fs::create_dir_all(work.join(WORK)).unwrap();
    // without a pool (the switch off): no variable of make reaches the step from azci
    let mut plain = NativeExec::new(work.clone(), Ok(Worker::locked()));
    assert_eq!(plain.run("printf '%s' \"${CARGO_MAKEFLAGS-unset}\" > seen-flags.txt", 60).unwrap().exit, Some(0));
    assert_eq!(fs::read_to_string(work.join("seen-flags.txt")).unwrap(), "unset");
    let mut pooled = NativeExec::new(work.clone(), Ok(Worker::locked())).with_jobserver(Some("fifo:/var/azci/sched/jobserver.fifo".to_string()));
    assert_eq!(pooled.run("printf '%s|%s' \"$CARGO_MAKEFLAGS\" \"$MAKEFLAGS\" > seen-flags.txt", 60).unwrap().exit, Some(0));
    let flags = "-j --jobserver-auth=fifo:/var/azci/sched/jobserver.fifo";
    assert_eq!(fs::read_to_string(work.join("seen-flags.txt")).unwrap(), format!("{flags}|{flags}"));
}

#[test]
fn the_pool_variables_name_the_fifo() {
    let [cargo, make] = jobserver_env("fifo:/x/jobserver.fifo");
    assert_eq!(cargo, ("CARGO_MAKEFLAGS".to_string(), "-j --jobserver-auth=fifo:/x/jobserver.fifo".to_string()));
    assert_eq!(make.0, "MAKEFLAGS");
}

#[cfg(unix)]
#[test]
fn a_native_step_that_a_signal_or_the_limit_ends_says_which() {
    let work = scratch("native-stops");
    fs::create_dir_all(work.join(WORK)).unwrap();
    let mut exec = NativeExec::new(work.to_path_buf(), Ok(Worker::locked()));
    let ran = exec.run("kill -9 $$", 60).unwrap();
    assert_eq!((ran.exit, ran.stopped), (None, Some(Stop::Signal(9))));
    let ran = exec.run("exit 3", 60).unwrap();
    assert_eq!((ran.exit, ran.stopped), (Some(3), None));
    let ran = exec.run("sleep 30", 1).unwrap();
    assert_eq!((ran.exit, ran.stopped), (Some(LIMIT_EXIT), Some(Stop::Limit(1))));
}

const MULTI_LINE_STEPS: &str = include_str!("../testdata/multi-line-steps.yml");

#[test]
fn a_step_with_a_multi_line_argument_runs_in_a_guest_as_on_a_native_node() {
    let workflow = of(MULTI_LINE_STEPS);
    for job in ["test_lib_e2e_build", "rubygems"] {
        let plan = plan(&workflow, job_of(&workflow, job), Unknown::Skip, Path::new("/there-is-no-such-checkout")).unwrap();
        // the first job compiles azul-layout, which is over the memory of a guest: with `keep_going` it runs there all the same
        let options = Options { keep_going: true, ..Options::default() };
        for place in [Place::Guest, Place::Native] {
            let mut exec = Fake::new(&format!("multi-{job}"), place, Vec::new());
            let report = run(&plan, job_of(&workflow, job), &ready::uploads(&workflow), &mut exec, &options, &[]);
            assert_eq!((report.steps[0].end, exec.commands.len()), (StepEnd::Passed, 1), "{job}: {}", report.steps[0].reason);
        }
    }
}

const GUARD: &str = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: guard\n        run: if grep -q x y; then exit 1; fi\n      - name: after\n        run: echo after\n";

#[test]
fn a_step_that_ends_with_exit_0_without_a_program_of_it_fails_the_job_and_names_the_program() {
    let workflow = of(GUARD);
    let plan = plan_of_first(&workflow);
    let mut exec = Fake::new("missing-guest", Place::Guest, Vec::new());
    exec.missing = vec!["grep", "jq"];
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!((state_of(&report, "guard"), state_of(&report, "after")), (StepEnd::NoResult, StepEnd::Held));
    assert!(report.steps[0].reason.contains("the program grep is not in the guest"), "{}", report.steps[0].reason);
    assert_eq!(ended(&report), is("failed", 1));
    assert_eq!(report.blockers[0].number, 1);
    // the message alone, from a shell that lost the variables of the step
    let mut exec = Fake::new("missing-tail", Place::Guest, vec![(0, vec!["x.sh: line 3: jq: command not found".to_string(), "done".to_string()])]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert!(report.steps[0].reason.contains("the program jq is not in the guest"), "{}", report.steps[0].reason);
    assert_eq!(report.verdict().exit_code(), 1);
    // a step that failed says it too, when its own reason is another one
    let mut exec = Fake::new("missing-red", Place::Guest, vec![(3, vec!["it went wrong".to_string()])]);
    exec.missing = vec!["grep"];
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert!(report.steps[0].reason.starts_with("exit 3") && report.steps[0].reason.contains("the program grep is not in the guest"), "{}", report.steps[0].reason);
    // a native node is the machine the step was written for: its exit code stands
    let mut exec = Fake::new("missing-native", Place::Native, Vec::new());
    exec.missing = vec!["grep"];
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!(ended(&report), is("passed", 0));
}

/// A job of one step with this script, whose output is `lines` and whose exit status is 0.
fn told(name: &str, place: Place, step: &str, lines: &[&str]) -> Report {
    let flow = format!("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: it\n{step}");
    let workflow = of(&flow);
    let plan = plan_of_first(&workflow);
    let mut exec = Fake::new(name, place, vec![(0, lines.iter().map(|line| line.to_string()).collect())]);
    fs::create_dir_all(exec.work.join("sub")).unwrap();
    fs::write(exec.work.join("sub/lets.sh"), "cargo test -p x || true\n").unwrap();
    run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[])
}

const RED: &str = "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s";

#[test]
fn exit_0_of_a_guest_is_no_result_when_nobody_read_the_output() {
    let end = |place: Place| {
        let workflow = of("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: it\n        continue-on-error: true\n        run: ls\n");
        let mut exec = Fake { unread: true, ..Fake::new(if place == Place::Guest { "unread-guest" } else { "unread-native" }, place, Vec::new()) };
        let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
        assert!(report.steps[0].reason.contains("the output cannot be read"), "{}", report.steps[0].reason);
        (report.steps[0].end, report.verdict().exit_code())
    };
    assert_eq!(end(Place::Guest), (StepEnd::NoResult, 1));
    // the status of a machine says what it says
    assert_eq!(end(Place::Native), (StepEnd::Passed, 0));
}

#[test]
fn a_guest_step_with_exit_0_whose_output_says_a_failure_fails_and_quotes_the_line() {
    let report = told("said-red", Place::Guest, "        run: cargo test -p x\n", &["running 2 tests", RED, "", "done"]);
    assert_eq!(ended(&report), is("failed", 1));
    assert!(report.steps[0].reason.contains("cargo failed") && report.steps[0].reason.contains(RED), "{}", report.steps[0].reason);
    assert!(text(&report).contains(RED), "{}", text(&report));
    // another command that may fail changes nothing
    let report = told("said-other", Place::Guest, "        run: |\n          npm test || true\n          cargo test -p x\n", &[RED]);
    assert_eq!(report.verdict().exit_code(), 1);
    let green = told("said-green", Place::Guest, "        run: cargo test -p x\n", &["test result: ok. 2 passed; 0 failed; 0 ignored"]);
    assert_eq!((green.result().as_str(), green.steps[0].reason.as_str()), ("passed", ""));
}

#[test]
fn a_failure_that_the_step_lets_pass_stays_passed_and_is_told() {
    for (at, step) in [
        "        run: cargo test -p x || true\n",
        "        continue-on-error: true\n        run: cargo test -p x\n",
        "        run: bash sub/lets.sh\n",
        "        working-directory: sub\n        run: bash lets.sh\n",
    ]
    .iter()
    .enumerate()
    {
        let report = told(&format!("said-lets-{at}"), Place::Guest, step, &[RED]);
        assert_eq!(ended(&report), is("passed", 0), "{step}: {}", report.steps[0].reason);
        // the step says itself whether its command failed
        assert_eq!(report.steps[0].end, if step.contains("continue-on-error") { StepEnd::LetPass } else { StepEnd::Passed }, "{step}");
        assert!(report.steps[0].reason.contains("pass") && report.steps[0].reason.contains(RED), "{}", report.steps[0].reason);
    }
    // the steps after it read what they read on GitHub, also when the exit code of the guest hid the failure
    let steps = "        id: tests\n        continue-on-error: true\n        run: cargo test -p x\n      - name: red\n        if: steps.tests.outcome == 'failure' && steps.tests.conclusion == 'success'\n        run: echo red\n      - name: green\n        if: steps.tests.outcome == 'success'\n        run: echo green\n";
    let report = told("said-lets-outcome", Place::Guest, steps, &[RED]);
    assert_eq!(report.steps.iter().map(|step| step.end).collect::<Vec<_>>(), [StepEnd::LetPass, StepEnd::Passed, StepEnd::Skipped]);
    assert_eq!(ended(&report), is("passed", 0));
}

#[test]
fn a_script_that_an_interpreter_read_as_a_person_types_is_no_result_whatever_the_step_lets_pass() {
    let lines = ["Python 3.13.15 (main) on wasix", "Type \"help\", \"copyright\", \"credits\" or \"license\" for more information.", ">>> went on"];
    for (at, step) in ["        run: python3 - < x.py\n", "        run: python3 - < x.py || true\n", "        continue-on-error: true\n        run: python3 - < x.py\n"].iter().enumerate() {
        let report = told(&format!("said-person-{at}"), Place::Guest, step, &lines);
        assert_eq!((report.steps[0].end, report.verdict().exit_code()), (StepEnd::NoResult, 1), "{step}");
        assert!(report.steps[0].reason.contains("interactive terminal"), "{}", report.steps[0].reason);
    }
    assert_eq!(told("said-person-native", Place::Native, "        run: python3 -i x.py\n", &lines).verdict().exit_code(), 0);
}

#[test]
fn an_option_that_the_node_of_the_guest_ignores_is_no_result() {
    for (at, script) in ["node --permission a.js", "node --test --experimental-test-coverage --test-coverage-lines=100"].iter().enumerate() {
        let step = format!("        run: {script}\n");
        let report = told(&format!("node-ignores-{at}"), Place::Guest, &step, &["ok"]);
        assert_eq!((report.steps[0].end, report.verdict().exit_code()), (StepEnd::NoResult, 1), "{script}");
        assert!(report.steps[0].reason.contains("does nothing with it"), "{}", report.steps[0].reason);
        assert_eq!(told(&format!("node-native-{at}"), Place::Native, &step, &["ok"]).verdict().exit_code(), 0);
    }
    assert_eq!(told("node-plain", Place::Guest, "        run: node a.js --permission-less; echo --permission\n", &["ok"]).verdict().exit_code(), 0);
}

#[test]
fn on_a_native_node_the_exit_status_stands_and_the_line_is_a_note() {
    let report = told("said-native", Place::Native, "        run: cargo test\n", &[RED]);
    assert_eq!(ended(&report), is("passed", 0));
    assert!(report.steps[0].reason.contains(RED), "{}", report.steps[0].reason);
}

#[test]
fn a_step_gets_the_shell_that_github_gives_it() {
    let told = |shell: Option<&str>| interpreter_of(shell).map(|interpreter| started(&interpreter, "S"));
    for (shell, command) in [
        // GitHub lets a failure inside of a pipeline pass, unless the step names bash
        (None, "bash -e S"),
        (Some("bash"), "bash --noprofile --norc -eo pipefail S"),
        (Some("sh"), "sh -e S"),
        (Some("python"), "python3 S"),
        (Some("bash -euo pipefail {0}"), "bash -euo pipefail S"),
        (Some("bash {0}"), "bash S"),
        (Some("bash {0} one;two"), "bash S 'one;two'"),
    ] {
        assert_eq!(told(shell).as_deref(), Ok(command), "{shell:?}");
    }
    for shell in ["pwsh", "perl {0}", "bash -e", "bash -c 'echo a' {0}"] {
        assert_eq!(told(Some(shell)), Err(shell.to_string()));
    }
}

/// The bash of macOS is 3.2, which has no command_not_found_handle; the guest has 5.
#[cfg(target_os = "linux")]
#[test]
fn a_program_that_is_not_found_is_noted_when_the_script_hides_it() {
    let hidden = [
        "if azci-no-such-program -q x; then exit 1; fi",
        "azci-no-such-program 2>/dev/null || true",
        "x=$(azci-no-such-program 2>/dev/null || true)",
        "bash -c 'azci-no-such-program 2>/dev/null; true'",
        "cd /; azci-no-such-program 2>/dev/null || :",
    ];
    let plan = plan_of_first(&of(GUARD));
    for (number, script) in hidden.iter().enumerate() {
        let work = scratch(&format!("missing-{number}"));
        fs::create_dir_all(work.join(WORK)).unwrap();
        for (interpreter, step) in [("bash -e {0}", 1), ("sh -e {0}", 2)] {
            fs::write(work.join(WORK).join(format!("script.{step}.sh")), format!("{script}\n")).unwrap();
            let step_file = format!("{WORK}/step.{step}.sh");
            fs::write(work.join(&step_file), wrapper_text(plan.arch, Place::Guest, "", &plan.job_env, step, interpreter, &[], None)).unwrap();
            let out = Command::new("bash").arg(&step_file).current_dir(&*work).output().unwrap();
            assert!(out.status.success(), "{script}: {out:?}");
            // `sh` is another shell on some systems, and has no such function there
            if interpreter.starts_with("bash") {
                assert_eq!(missing_program(&work, step, &said::Said::default()).as_deref(), Some("azci-no-such-program"), "{script}");
            }
        }
    }
    #[cfg(unix)]
    {
        let work = scratch("missing-link");
        fs::create_dir_all(work.join(WORK)).unwrap();
        fs::write(work.join("secret"), "a line of this machine\n").unwrap();
        std::os::unix::fs::symlink(work.join("secret"), work.join(missing_file(1))).unwrap();
        assert_eq!(missing_program(&work, 1, &said::Said::default()), None);
    }
    let work = scratch("missing-none");
    assert_eq!(missing_program(&work, 1, &said::Said::default()), None);
}

#[test]
fn a_checkout_that_cannot_be_fetched_could_not_run_and_is_never_provided() {
    let flow = |with: &str| format!("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: other\n        uses: actions/checkout@v5\n        with:\n          {with}\n      - name: after\n        run: ls\n");
    // the checkout of the plan is not there, so its files cannot go into a folder either
    for (at, with) in ["repository: ${{ vars.DOCS }}", "repository: --upload-pack=x/y", "path: ../out", "path: .docs", "ref: gh-pages"].iter().enumerate() {
        let workflow = of(&flow(with));
        let plan = plan_of_first(&workflow);
        for place in [Place::Guest, Place::Native] {
            let mut exec = Fake::new(&format!("other-checkout-{at}-{}", place.word()), place, Vec::new());
            let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
            assert_eq!((state_of(&report, "other"), state_of(&report, "after")), (StepEnd::CouldNotRun, StepEnd::NotReached), "{with}");
            assert_eq!(report.verdict().exit_code(), end::NOT_RUN_EXIT, "{with}");
        }
    }
    let workflow = of(&flow("repository: acme/docs"));
    assert!(matches!(&plan_of_first(&workflow).steps[0].act, Act::CheckoutOther(other) if other.repository == "acme/docs"));
    for (with, history) in [("repository: ${{ github.repository }}", false), ("path: .", false), ("fetch-depth: 0", true)] {
        let workflow = of(&flow(with));
        assert!(matches!(plan_of_first(&workflow).steps[0].act, Act::Checkout { whole, unknown: None, .. } if whole == history), "{with}");
    }
    // a ref that only a run on GitHub knows makes the checkout a guess
    let workflow = of(&flow("ref: ${{ github.run_number }}"));
    let mut exec = Fake::new("unknown-ref", Place::Guest, Vec::new());
    assert_eq!(run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]).result(), "passed (approximated)");
}

#[test]
fn a_native_job_keeps_the_repository_and_the_files_of_the_person() {
    let flow = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: other\n        uses: actions/checkout@v4\n        with:\n          repository: acme/docs\n      - name: after\n        run: echo x\n";
    let workflow = of(flow);
    let mut exec = Fake::new("native-checkout", Place::Native, Vec::new());
    fs::create_dir_all(exec.work.join(".git")).unwrap();
    fs::write(exec.work.join(".git/HEAD"), "ref: refs/heads/mine\n").unwrap();
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!((state_of(&report, "other"), state_of(&report, "after")), (StepEnd::CouldNotRun, StepEnd::NotReached));
    assert_eq!(fs::read_to_string(exec.work.join(".git/HEAD")).unwrap(), "ref: refs/heads/mine\n");
}

#[cfg(unix)]
#[test]
fn a_link_that_the_checkout_brings_is_never_written_through() {
    let outside = scratch("linked-outside");
    // the folder of the scripts
    let workflow = of("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: one\n        run: echo x\n");
    let mut exec = Fake::new("linked-scripts", Place::Guest, Vec::new());
    std::os::unix::fs::symlink(&*outside, exec.work.join(WORK)).unwrap();
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert_eq!(state_of(&report, "one"), StepEnd::CouldNotRun);
    assert!(report.steps[0].reason.contains("is a link"), "{}", report.steps[0].reason);
    // the folder of an artifact, and a folder inside it
    let made = scratch("linked-made");
    fs::create_dir_all(made.join("tool/deep")).unwrap();
    fs::write(made.join("tool/deep/file"), "x").unwrap();
    let options = Options { assume: vec![("lint".to_string(), made.to_path_buf())], ..Options::default() };
    let work = scratch("linked-work");
    std::os::unix::fs::symlink(&*outside, work.join("out")).unwrap();
    fs::create_dir_all(work.join("in")).unwrap();
    std::os::unix::fs::symlink(&*outside, work.join("in/deep")).unwrap();
    for path in ["out", "in"] {
        let (state, why) = download(&Ok(Worker::locked()), &options, &[], &work, &Some("tool".to_string()), &None, path, false);
        assert!(state == StepEnd::CouldNotRun && why.contains("is a link"), "{path}: {why}");
    }
    assert_eq!(fs::read_dir(&*outside).unwrap().count(), 0);
    let (state, _) = download(&Ok(Worker::locked()), &options, &[], &work, &Some("tool".to_string()), &None, "plain", false);
    assert!(state == StepEnd::Assumed && work.join("plain/deep/file").is_file());
}

#[test]
fn a_setup_action_is_provided_by_the_tool_that_the_guest_has_and_a_version_that_is_asked_for_makes_it_a_guess() {
    let flow = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: py\n        uses: actions/setup-python@v5\n        with:\n          python-version: '3.11'\n      - name: after\n        run: echo x\n";
    let workflow = of(flow);
    let plan = plan_of_first(&workflow);
    let options = |tools: &[&str]| Options { tools: tools.iter().map(|t| t.to_string()).collect(), ..Options::default() };
    let mut exec = Fake::new("stand-in", Place::Guest, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options(&["python"]), &[]);
    assert_eq!((state_of(&report, "py"), state_of(&report, "after")), (StepEnd::Provided, StepEnd::Passed));
    assert!(report.steps[0].reason.contains("python-version 3.11"), "{}", report.steps[0].reason);
    assert_eq!(report.result(), "passed (approximated)");
    let plain = of(&flow.replace("        with:\n          python-version: '3.11'\n", ""));
    let mut exec = Fake::new("stand-in-plain", Place::Guest, Vec::new());
    assert_eq!(run(&plan_of_first(&plain), &plain.jobs[0], &[], &mut exec, &options(&["python"]), &[]).result(), "passed");
    // without the tool, and on a machine of its own, the step is not run
    for (name, place, tools) in [("stand-in-none", Place::Guest, &[][..]), ("stand-in-native", Place::Native, &["python"][..])] {
        let mut exec = Fake::new(name, place, Vec::new());
        let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options(tools), &[]);
        assert_eq!((state_of(&report, "py"), state_of(&report, "after")), (StepEnd::CouldNotRun, StepEnd::NotReached), "{name}");
    }
}

#[test]
fn the_tools_of_the_steps_come_without_the_base_and_the_named_ones() {
    let needed = [("bash", 0), ("coreutils", 0), ("wasmer", 1), ("git", 2), ("jq", 3)].map(|(tool, step)| (tool.to_string(), step)).into_iter().collect();
    assert_eq!(tools_besides(needed, &["jq".to_string()]), [("git".to_string(), 3)]);
}

#[test]
fn a_guest_that_runs_git_gets_a_repository_and_one_that_cannot_have_it_is_a_guess() {
    let workflow = of("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: co\n        uses: actions/checkout@v5\n      - run: git status\n");
    let plan = plan_of_first(&workflow);
    let mut exec = Fake::new("no-repository", Place::Guest, Vec::new());
    let options = Options { repository: Some(PathBuf::from("/there-is-no-such-checkout")), ..Options::default() };
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options, &[]);
    assert_eq!((state_of(&report, "co"), report.result().as_str()), (StepEnd::Provided, "passed (approximated)"));
    assert!(report.steps[0].reason.contains("no git repository: /there-is-no-such-checkout is in no git repository"), "{}", report.steps[0].reason);
}
#[cfg(unix)]
#[test]
fn a_machine_that_lacks_a_rustup_default_runs_cargo_in_a_native_step() {
    // the machine chooses its toolchain by RUSTUP_TOOLCHAIN and lacks a default: a rustup proxy that finds the variable runs, one that
    // misses it ends with the message of rustup
    let work = scratch("native-rustup-choice");
    fs::create_dir_all(&work).unwrap();
    let proxy = work.join("cargo");
    crate::scratch::write_exe(
        &proxy,
        "#!/bin/sh\nif [ -z \"$RUSTUP_TOOLCHAIN\" ]; then echo 'error: rustup could not choose a version of cargo to run, because one wasn'\"'\"'t specified' >&2; exit 1; fi\necho \"cargo of $RUSTUP_TOOLCHAIN\"\n",
    )
    .unwrap();
    let var = |name: &str, value: &str| (name.to_string(), value.to_string());
    let vars = vec![var("PATH", "/usr/bin:/bin"), var("RUSTUP_TOOLCHAIN", "1.100.1-x86_64-unknown-linux-gnu"), var("RUSTUP_HOME", "/h/.rustup"), var("CARGO_HOME", "/h/.cargo")];
    let (kept, left) = step_environment(vars, None, None);
    let output = Command::new(&proxy).env_clear().envs(kept).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "the step env left out {left:?}; cargo said: {said}");
}

#[test]
fn native_runs_only_where_the_environment_of_the_process_says_ci_runner() {
    let env = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
    assert_eq!(native_gate(&env(&[("GITHUB_ACTIONS", "true")])), Ok(()));
    for pairs in [&[][..], &[("GITHUB_ACTIONS", "false")], &[("GITHUB_ACTIONS", "")], &[("GITHUB_REPOSITORY", "octocat/hello")]] {
        assert!(native_gate(&env(pairs)).unwrap_err().contains("only on a CI runner"), "{pairs:?}");
    }
    // a job variable GITHUB_ACTIONS=true is not in the environment of the process: the gate takes no job
    let job = crate::job::Spec { variables: vec![("GITHUB_ACTIONS".to_string(), "true".to_string())], ..crate::job::Spec::default() };
    assert!(job.variables.iter().any(|(k, v)| k == "GITHUB_ACTIONS" && v == "true"));
    assert!(native_gate(&env(&[])).is_err());
}

const ONE_HARD_STEP: &str = "
jobs:
  j:
    runs-on: ubuntu-22.04
    steps:
      - name: hard
        run: exit 2
";

#[test]
fn the_reason_of_a_failed_step_names_the_job_that_holds_its_whole_log() {
    let workflow = of(ONE_HARD_STEP);
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Skip, Path::new("/there-is-none")).unwrap();
    let code = Code::from_value(77).expect("a code");
    let mut exec = Fake::new("reason-log", Place::Native, vec![(2, vec!["boom".to_string()])]);
    exec.log = Some(code);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    let reason = &report.steps[0].reason;
    assert!(reason.starts_with("exit 2: ") && reason.ends_with(&format!("; the whole log: azci logs {code}")), "{reason}");
    // a step whose log is in no job of the store keeps the reason it had
    let mut exec = Fake::new("reason-plain", Place::Native, vec![(2, vec!["boom".to_string()])]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &Options::default(), &[]);
    assert!(report.steps[0].reason.starts_with("exit 2: ") && !report.steps[0].reason.contains("azci logs"), "{}", report.steps[0].reason);
}

#[cfg(unix)]
#[test]
fn the_log_of_a_native_step_that_failed_is_a_job_of_the_store_and_a_step_that_passed_makes_none() {
    let work = scratch("native-log");
    fs::create_dir_all(work.join(WORK)).unwrap();
    let store = Store { root: work.join("store") };
    let mut exec = NativeExec::new(work.to_path_buf(), Ok(Worker::locked())).with_logs(store.clone());
    let ran = exec.run("echo one; echo two >&2; exit 3", 60).unwrap();
    assert_eq!(ran.exit, Some(3));
    let code = ran.log.expect("the code of the job that holds the log");
    let job = store.job(code).unwrap();
    assert_eq!(fs::read_to_string(job.log_path()).unwrap(), "one\ntwo\n");
    let state = job.state();
    assert_eq!((state.status, state.exit), (Status::Failed, Some(3)));
    assert!(!work.join(WORK).join("log.1").exists(), "the file of the step goes once the job holds the log");
    let ran = exec.run("echo fine", 60).unwrap();
    assert_eq!((ran.exit, ran.log), (Some(0), None));
    assert_eq!(store.jobs().len(), 1);
    // without a store the step runs as before
    let mut plain = NativeExec::new(work.to_path_buf(), Ok(Worker::locked()));
    assert_eq!(plain.run("exit 4", 60).unwrap().log, None);
}

#[cfg(unix)]
#[test]
fn an_artifact_is_given_below_the_work_folder_and_never_through_a_link() {
    let (work, art, outside) = (scratch("give-work"), scratch("give-art"), scratch("give-outside"));
    fs::create_dir_all(art.join("app/sub")).unwrap();
    fs::write(art.join("app/sub/authorized_keys"), "theirs").unwrap();
    fs::write(outside.join("authorized_keys"), "mine").unwrap();
    let options = Options { assume: vec![("build".to_string(), art.to_path_buf())], ..Options::default() };
    let app = Some("app".to_string());
    let (state, said) = download(&Ok(Worker::locked()), &options, &[], &work, &app, &None, ".", false);
    assert_eq!(state, StepEnd::Assumed, "{said}");
    assert_eq!(fs::read_to_string(work.join("sub/authorized_keys")).unwrap(), "theirs");
    // a step left links: one in the place of the folder the artifact goes to, one in the place of a folder inside it
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), work.join("s")).unwrap();
    fs::remove_dir_all(work.join("sub")).unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), work.join("sub")).unwrap();
    for path in ["s", "."] {
        let (state, said) = download(&Ok(Worker::locked()), &options, &[], &work, &app, &None, path, false);
        assert_eq!(state, StepEnd::CouldNotRun, "{path}: {said}");
    }
    assert_eq!(fs::read_to_string(outside.join("authorized_keys")).unwrap(), "mine");
    assert!(!outside.join("sub").exists());
    // an artifact that holds a link is given to nobody
    std::os::unix::fs::symlink("../../..", art.join("app/up")).unwrap();
    let (state, said) = download(&Ok(Worker::locked()), &options, &[], &work, &app, &None, "fresh", false);
    assert!(state == StepEnd::CouldNotRun && said.contains("up is a link"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_link_inside_an_uploaded_folder_becomes_the_file_it_points_at_or_is_refused() {
    let (work, into, outside) = (scratch("deref-work"), scratch("deref-into"), scratch("deref-outside"));
    fs::create_dir_all(work.join("out")).unwrap();
    fs::write(work.join("real.txt"), "real").unwrap();
    std::os::unix::fs::symlink("../real.txt", work.join("out/link.txt")).unwrap();
    let (state, said) = collect(&Ok(Worker::locked()), &into, &work, "good", &["out".to_string()], Hidden::LeftOut, Seen::Here);
    assert_eq!(state, StepEnd::Collected, "{said}");
    assert!(fs::symlink_metadata(into.join("good/link.txt")).unwrap().is_file());
    assert_eq!(fs::read_to_string(into.join("good/link.txt")).unwrap(), "real");
    fs::write(outside.join("secret"), "x").unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap().join("secret"), work.join("out/leak")).unwrap();
    let (state, said) = collect(&Ok(Worker::locked()), &into, &work, "bad", &["out".to_string()], Hidden::LeftOut, Seen::Here);
    assert!(state == StepEnd::CouldNotRun && said.contains("leads out of the job's folder"), "{said}");
    assert!(!into.join("bad/leak").exists());
}

#[cfg(unix)]
#[test]
fn an_upload_with_a_link_that_nobody_followed_keeps_its_files_and_is_no_pass() {
    let (work, into, outside) = (scratch("cut-work"), scratch("cut-into"), scratch("cut-outside"));
    fs::create_dir_all(work.join("out")).unwrap();
    fs::write(work.join("out/a.xml"), "a").unwrap();
    fs::write(outside.join("b.xml"), "b").unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), work.join("out/away")).unwrap();
    let (state, said) = collect(&Ok(Worker::locked()), &into, &work, "cut", &["out/**/*.xml".to_string()], Hidden::LeftOut, Seen::Here);
    assert_eq!(state, StepEnd::LeftOut(Cause::FilesNotHere), "{said}");
    assert!(said.contains("out/away") && into.join("cut/a.xml").is_file(), "{said}");
    // the whole job: the file that was found is there for the next job, and the job ran in part
    let workflow = of("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/upload-artifact@v4\n        with:\n          name: tests\n          path: out/**/*.xml\n");
    let plan = plan_of_first(&workflow);
    let mut exec = Fake::new("cut-job", Place::Native, Vec::new());
    fs::create_dir_all(exec.work.join("out")).unwrap();
    fs::write(exec.work.join("out/a.xml"), "a").unwrap();
    std::os::unix::fs::symlink(outside.canonicalize().unwrap(), exec.work.join("out/away")).unwrap();
    let options = Options { collect: Some(into.join("job")), ..Options::default() };
    let report = run(&plan, &workflow.jobs[0], &[], &mut exec, &options, &[]);
    assert_eq!(ended(&report), is("partly", end::LEFT_OUT_EXIT), "{:?}", report.steps);
    assert!(into.join("job/tests/a.xml").is_file());
}

#[test]
fn an_upload_that_must_find_a_file_and_finds_none_is_no_pass() {
    let upload = |more: &[(&str, &str)]| {
        let with = more.iter().chain(&[("name", "app"), ("path", "out")]).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        uses_act("actions/upload-artifact", "v4", &with, Path::new("."), &dircache::Listing::new(Path::new(".")))
    };
    assert!(matches!(upload(&[("if-no-files-found", "error")]), Act::Upload { must: true, .. }));
    assert!(matches!(upload(&[("if-no-files-found", "warn")]), Act::Upload { must: false, .. }));
    assert!(matches!(upload(&[]), Act::Upload { must: false, .. }));
    assert!(matches!(upload(&[("include-hidden-files", "true")]), Act::Upload { hidden: Hidden::Taken, .. }));
}

#[test]
fn an_artifact_of_two_files_with_one_name_holds_both_and_one_without_a_file_is_none() {
    let flow = of("on: push\njobs:\n  j:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo made\n      - uses: actions/upload-artifact@v4\n        with:\n          name: both\n          path: |\n            a/out.txt\n            b/out.txt\n            !b/*.map\n      - uses: actions/upload-artifact@v4\n        with:\n          name: none\n          path: nothing/*.txt\n");
    let job = job_of(&flow, "j");
    let plan = plan(&flow, job, Unknown::Block, Path::new("/there-is-no-such-checkout")).unwrap();
    let mut exec = Fake::new("both-work", Place::Native, Vec::new());
    for file in ["a/out.txt", "b/out.txt", "b/out.map"] {
        fs::create_dir_all(exec.work.join(file).parent().unwrap()).unwrap();
        fs::write(exec.work.join(file), file).unwrap();
    }
    let into = scratch("both-into");
    let options = Options { collect: Some(into.join("j")), ..Options::default() };
    let report = run(&plan, job, &[], &mut exec, &options, &[]);
    assert_eq!(ended(&report), is("passed", 0), "{}", text(&report));
    for file in ["a/out.txt", "b/out.txt"] {
        assert_eq!(fs::read_to_string(into.join("j/both").join(file)).unwrap(), file);
    }
    assert!(!into.join("j/both/b/out.map").exists());
    // GitHub warns, the step is green and there is no artifact
    assert!(!into.join("j/none").exists() && report.steps[2].reason.contains("no file was found for the artifact none"), "{}", report.steps[2].reason);
}

#[test]
fn an_artifact_leaves_the_folders_of_azci_out() {
    let work = scratch("collect-ours");
    let into = scratch("collect-ours-into");
    for (file, text) in [("index.html", "page"), (".azci-job/home/.ssh/id_rsa", "KEY"), (".azci-github-env", "A=b"), ("sub/a", "a"), (".nojekyll", "")] {
        fs::create_dir_all(work.join(file).parent().unwrap()).unwrap();
        fs::write(work.join(file), text).unwrap();
    }
    for (name, paths) in [("whole", vec![".".to_string()]), ("star", vec!["*".to_string()])] {
        let (state, said) = collect(&Ok(Worker::locked()), &into, &work, name, &paths, Hidden::Taken, Seen::Here);
        assert_eq!(state, StepEnd::Collected, "{said}");
        assert!(into.join(name).join("index.html").exists() && into.join(name).join("sub/a").exists() && into.join(name).join(".nojekyll").exists(), "{name}");
        assert!(!into.join(name).join(".azci-job").exists() && !into.join(name).join(".azci-github-env").exists(), "{name}");
    }
    let (state, said) = collect(&Ok(Worker::locked()), &into, &work, "asked", &[".azci-job/home".to_string()], Hidden::Taken, Seen::Here);
    assert_eq!(state, StepEnd::CouldNotRun);
    assert!(said.contains("outside of the workspace on GitHub"), "{said}");
}

/// A guest with a door: what it says of each command, and the secrets of the job.
struct AtTheDoor {
    fake: Fake,
    says: Vec<crate::door::Said>,
    vault: crate::door_secrets::Vault,
    strict: bool,
}

impl Exec for AtTheDoor {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }
    fn place(&self) -> Place {
        Place::Guest
    }
    fn work(&self) -> PathBuf {
        self.fake.work()
    }
    fn run(&mut self, command: &str, limit_s: u64) -> Result<Ran, String> {
        self.fake.run(command, limit_s)
    }
    fn answers(&self) -> bool {
        true
    }
    fn at_the_door(&mut self) -> crate::door::Said {
        if self.says.is_empty() { crate::door::Said::default() } else { self.says.remove(0) }
    }
    fn secret_in(&self, path: &Path) -> Result<Option<(String, PathBuf)>, String> {
        self.vault.in_files(path)
    }
    fn is_strict(&self, _: &str) -> bool {
        self.strict
    }
    fn stand_in_in(&self, path: &Path) -> Result<Option<(String, PathBuf)>, String> {
        self.vault.stand_in_in(path)
    }
    fn secret_in_text(&self, text: &str) -> Option<String> {
        self.vault.inside(text.as_bytes()).map(str::to_string)
    }
}

static HELD: &str = "0123456789abcdefSECRETKEYfedcba9876543210";

fn at_the_door(name: &str, says: Vec<crate::door::Said>) -> AtTheDoor {
    let values = crate::secrets::Values::from([("KEY".to_string(), azlin_secrets::Zeroizing::new(HELD.to_string()))]);
    let (vault, _) = crate::door_secrets::Vault::new(&values, &std::collections::BTreeMap::new(), std::collections::BTreeSet::new()).unwrap();
    AtTheDoor { fake: Fake::new(name, Place::Guest, Vec::new()), says, vault, strict: true }
}

#[test]
fn a_step_that_writes_to_github_runs_where_azci_answers_and_nowhere_else() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: r\n        env:\n          LEVEL: high\n        run: curl -d x https://api.github.com/repos/a/b/releases\n      - name: both\n        run: |\n          curl -d x https://api.github.com/repos/a/b/releases\n          npm publish\n      - name: gh\n        run: gh release create v1\n";
    let workflow = of(flow);
    let plan = plan_of_first(&workflow);
    // whether it runs is decided where it runs
    assert!(matches!(&plan.steps[0].act, Act::Asks(run, _, _, false) if matches!(**run, Act::Run { .. })) && matches!(plan.steps[2].act, Act::Asks(.., true)), "{:?}", plan.steps);
    let mut plain = Fake::new("asks-plain", Place::Guest, Vec::new());
    let report = run(&plan, &workflow.jobs[0], &[], &mut plain, &Options::default(), &[]);
    assert_eq!((state_of(&report, "r"), state_of(&report, "both"), plain.commands.len()), (StepEnd::LeftOut(Cause::NoAnswerHere), StepEnd::LeftOut(Cause::Publishes), 0));
    assert_eq!(ended(&report), is("partly", end::LEFT_OUT_EXIT));
    assert!(report.steps[0].reason.starts_with("curl -d x https://api.github.com/repos/a/b/releases"), "{}", report.steps[0].reason);
    let wrote = crate::door::Said { asked: true, wrote: std::collections::BTreeSet::from(["the release v1, kept in x".to_string()]), ..Default::default() };
    let mut door = at_the_door("asks-door", vec![wrote]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut door, &Options::default(), &[]);
    assert_eq!((state_of(&report, "r"), state_of(&report, "both"), door.fake.commands.len()), (StepEnd::Passed, StepEnd::LeftOut(Cause::Publishes), 1), "a step that publishes elsewhere too stays out");
    assert_eq!(state_of(&report, "gh"), StepEnd::LeftOut(Cause::NoAnswerHere), "the job has no gh");
    assert_eq!(report.steps[0].reason, "written: the release v1, kept in x");
    assert_eq!(report.basis(), Basis { assumed: false, approximated: false, asked: true });
    assert!(json(&report)["asked"] == true);
    let mut with_gh = at_the_door("asks-gh", Vec::new());
    let options = Options { tools: vec!["gh".to_string()], facts: crate::github::Facts::default(), ..Options::default() };
    let said = run(&plan, &workflow.jobs[0], &[], &mut with_gh, &options, &[]);
    assert_eq!((state_of(&said, "gh"), with_gh.fake.commands.len()), (StepEnd::Passed, 2), "{}", text(&said));
    assert!(fs::read_to_string(with_gh.fake.work.join(".azci-job/step.3.sh")).unwrap().contains("export GH_TELEMETRY='false'"));
    let script = fs::read_to_string(door.fake.work.join(".azci-job/step.1.sh")).unwrap();
    assert!(script.contains("export LEVEL='high'") && script.contains("export GITHUB_ACTIONS='true'"), "a step that writes to GitHub has the variables of every step: {script}");
}

#[test]
fn a_step_that_was_refused_an_answer_is_not_called_green() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: a\n        run: ./x\n";
    let workflow = of(flow);
    let one = |text: &str| std::collections::BTreeSet::from([text.to_string()]);
    for (name, said) in [("unknown", crate::door::Said { unknown: one("no answer for GET repos/{repo}/pulls/{n}"), ..Default::default() }), ("closed", crate::door::Said { refused: one("a.example: it is not open"), ..Default::default() })] {
        let mut door = at_the_door(name, vec![said]);
        let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut door, &Options::default(), &[]);
        assert_eq!((report.steps[0].end, report.result().as_str()), (StepEnd::Passed, "passed (approximated)"), "{name}");
        assert!(report.steps[0].reason.starts_with(if name == "unknown" { "not as at GitHub: no answer for GET" } else { "closed: a.example" }), "{}", report.steps[0].reason);
    }
}

#[test]
fn a_secret_that_was_stopped_fails_the_step_whatever_the_step_makes_of_it() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: hacked\n        continue-on-error: true\n        run: ./x || true\n      - name: after\n        run: echo x\n";
    let workflow = of(flow);
    let plan = plan_of_first(&workflow);
    let stopped = crate::door::Said { stopped: std::collections::BTreeSet::from(["azci stopped the secret KEY on its way to evil.example: it may not go to evil.example".to_string()]), ..Default::default() };
    let mut door = at_the_door("stopped", vec![stopped]);
    let report = run(&plan, &workflow.jobs[0], &[], &mut door, &Options::default(), &[]);
    assert_eq!((report.steps[0].end, report.verdict()), (StepEnd::NoResult, Verdict::Failed), "{}", text(&report));
    assert_eq!((state_of(&report, "after"), door.fake.commands.len()), (StepEnd::Held, 1));
    assert!(report.steps[0].reason.contains("evil.example"));
}

#[test]
fn an_artifact_and_a_cache_with_a_secret_of_the_job_are_not_kept() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: clean\n        uses: actions/upload-artifact@v4\n        with:\n          name: clean\n          path: clean.txt\n      - name: kept\n        uses: actions/cache/save@v4\n        with:\n          key: k\n          path: loot\n      - name: loot\n        uses: actions/upload-artifact@v4\n        with:\n          name: loot\n          path: loot\n";
    let workflow = of(flow);
    let plan = plan_of_first(&workflow);
    let mut door = at_the_door("loot", Vec::new());
    // a folder of its own around it: other tests leave their parts in the shared one while they run
    let (work, around, caches) = (door.fake.work.clone(), scratch("loot-into"), scratch("loot-caches"));
    let into = around.join("into");
    fs::create_dir(&into).unwrap();
    fs::write(work.join("clean.txt"), "nothing").unwrap();
    fs::create_dir_all(work.join("loot")).unwrap();
    fs::write(work.join("loot/x"), crate::cache_goprog::base64_encode(HELD.as_bytes())).unwrap();
    let options = Options { collect: Some(into.to_path_buf()), dircache: Some(dircache::Shelf::of(&caches, None, "r", &KeptFor::Main)), ..Options::default() };
    let report = run(&plan, &workflow.jobs[0], &[], &mut door, &options, &[]);
    assert_eq!((state_of(&report, "clean"), state_of(&report, "loot")), (StepEnd::Collected, StepEnd::NoResult), "{}", text(&report));
    assert!(into.join("clean/clean.txt").exists() && !into.join("loot").exists());
    assert_eq!(fs::read_dir(into.parent().unwrap()).unwrap().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(".part-")).count(), 0);
    assert_eq!(report.steps[2].reason, "the secret KEY is in x of the artifact loot: nothing of it was kept");
    assert!(report.steps[1].reason.contains("not saved: the secret KEY is in loot"), "{}", report.steps[1].reason);
    assert!(fs::read_dir(&*caches).unwrap().next().is_none());
}

#[test]
fn a_repository_without_azci_json_keeps_what_it_kept_and_the_report_says_what_is_in_it() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    outputs:\n      good: ${{ steps.o.outputs.good }}\n      bad: ${{ steps.o.outputs.bad }}\n    steps:\n      - name: pages\n        uses: actions/upload-artifact@v4\n        with:\n          name: pages\n          path: dist\n      - id: o\n        name: o\n        run: ./x\n";
    let workflow = of(flow);
    let mut door = at_the_door("lenient", Vec::new());
    door.strict = false;
    let (work, into) = (door.fake.work.clone(), scratch("lenient-into"));
    fs::create_dir_all(work.join("dist")).unwrap();
    fs::write(work.join("dist/app.js"), format!("key = '{HELD}'")).unwrap();
    fs::write(work.join(".azci-github-output"), format!("good=yes\nbad={}\n", azul_crypto::vectors::encode_hex(HELD.as_bytes()))).unwrap();
    let options = Options { collect: Some(into.to_path_buf()), ..Options::default() };
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut door, &options, &[]);
    assert_eq!(state_of(&report, "pages"), StepEnd::Collected, "{}", text(&report));
    assert!(into.join("pages/app.js").exists() && report.steps[0].reason.contains("the secret KEY is in app.js of it"), "{}", report.steps[0].reason);
    assert_eq!(report.verdict(), Verdict::Passed { without: Vec::new() });
    assert!(report.outputs["bad"].is_null(), "{}", report.outputs);
}

#[test]
fn an_artifact_with_a_stand_in_is_not_the_one_that_github_makes() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: pages\n        uses: actions/upload-artifact@v4\n        with:\n          name: pages\n          path: dist\n";
    let workflow = of(flow);
    let mut door = at_the_door("placed", Vec::new());
    let values = crate::secrets::Values::from([("SITE_KEY".to_string(), azlin_secrets::Zeroizing::new(HELD.to_string()))]);
    let (vault, job) = crate::door_secrets::Vault::new(&values, &std::collections::BTreeMap::from([("SITE_KEY".to_string(), vec!["a.example".to_string()])]), std::collections::BTreeSet::new()).unwrap();
    door.vault = vault;
    let (work, into) = (door.fake.work.clone(), scratch("placed-into"));
    fs::create_dir_all(work.join("dist")).unwrap();
    fs::write(work.join("dist/app.js"), job["SITE_KEY"].as_bytes()).unwrap();
    let options = Options { collect: Some(into.to_path_buf()), ..Options::default() };
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut door, &options, &[]);
    assert_eq!((state_of(&report, "pages"), report.result().as_str()), (StepEnd::Collected, "passed (approximated)"));
    assert!(report.steps[0].reason.contains("stand-in"), "{}", report.steps[0].reason);
}

#[test]
fn an_artifact_that_could_not_be_copied_whole_leaves_nothing_behind() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: loot\n        uses: actions/upload-artifact@v4\n        with:\n          name: loot\n          path: dist\n";
    let workflow = of(flow);
    let mut door = at_the_door("half", Vec::new());
    let (work, into) = (door.fake.work.clone(), scratch("half-into"));
    fs::create_dir_all(work.join("dist")).unwrap();
    fs::write(work.join("dist/a"), HELD).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", work.join("dist/b")).unwrap();
    let options = Options { collect: Some(into.to_path_buf()), ..Options::default() };
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut door, &options, &[]);
    assert_ne!(state_of(&report, "loot"), StepEnd::Collected);
    assert!(fs::read_dir(&*into).unwrap().next().is_none(), "another job could take it from there");
}

#[test]
fn an_artifact_of_two_steps_is_put_together() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: one\n        uses: actions/upload-artifact@v3\n        with:\n          name: all\n          path: d\n      - name: two\n        uses: actions/upload-artifact@v3\n        with:\n          name: all\n          path: e.txt\n";
    let workflow = of(flow);
    let mut fake = Fake::new("two", Place::Guest, Vec::new());
    let (work, into) = (fake.work.clone(), scratch("two-into"));
    fs::create_dir_all(work.join("d/deep")).unwrap();
    fs::write(work.join("d/deep/x.txt"), "x").unwrap();
    fs::write(work.join("e.txt"), "e").unwrap();
    let options = Options { collect: Some(into.to_path_buf()), ..Options::default() };
    let report = run(&plan_of_first(&workflow), &workflow.jobs[0], &[], &mut fake, &options, &[]);
    assert_eq!(state_of(&report, "two"), StepEnd::Collected, "{}", text(&report));
    assert!(into.join("all/deep/x.txt").exists() && into.join("all/e.txt").exists());
    assert!(report.steps[1].reason.contains(&into.join("all").display().to_string()), "{}", report.steps[1].reason);
}

#[cfg(unix)]
#[test]
fn sudo_in_a_guest_runs_what_follows() {
    let run = |script: &str| {
        let out = Command::new("bash").arg("-c").arg(format!("{SUDO}{script}")).output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    for (script, says) in [("sudo echo a b", "a b"), ("sudo -E -n -u root -- echo 'x y'", "x y"), ("sudo A=1 B='2 3' bash -c 'echo $A$B'", "12 3"), ("f() { echo f; }; sudo f", "f"), ("bash -c 'sudo echo in'", "in"), ("sudo -v", "")] {
        assert_eq!(run(script), (Some(0), says.to_string()), "{script}");
    }
    assert_eq!(run("sudo false").0, Some(1));
}

#[test]
fn a_job_whose_steps_would_fill_the_memory_is_refused() {
    let top = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-large-steps-{}", std::process::id())));
    fs::create_dir_all(top.join("large")).unwrap();
    fs::write(top.join("large/action.yml"), format!("runs:\n  using: composite\n  steps:\n    - shell: bash\n      run: 'echo {}'\n", "x".repeat(200_000))).unwrap();
    let planned = |uses: usize| {
        let text = format!("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n{}", "      - uses: ./large\n".repeat(uses));
        let workflow = workflow::read(&text, "t.yml", &ReadOptions { root: Some(top.to_path_buf()), ..ReadOptions::default() }).unwrap();
        plan(&workflow, &workflow.jobs[0], Unknown::Skip, &top).map(|plan| plan.steps.len())
    };
    assert_eq!(planned(2), Ok(4));
    assert!(planned(200).unwrap_err().contains("too large"));
}

#[cfg(unix)]
#[test]
fn a_file_that_changes_while_an_artifact_is_made_neither_holds_azci_nor_leads_it_out() {
    use crate::step_read::tests::{has_the_key, while_it_changes};
    let (work, into, outside) = (scratch("swap-art-work"), scratch("swap-art-into"), scratch("swap-art-outside"));
    let (at, to) = (work.to_path_buf(), into.to_path_buf());
    while_it_changes(&work, &outside, move |turn| {
        // drop: a turn that meets the change is refused, and the next one is looked at
        let _ = collect(&Ok(Worker::locked()), &to, &at, "a", &["in".to_string()], Hidden::Taken, Seen::Here);
        assert!(!has_the_key(&to), "turn {turn}");
    });
}

#[test]
fn a_command_of_another_member_gets_no_variable_that_this_machine_lets_through() {
    let all = ["LANG", "CI", "TZ", "NPM_TOKEN", "PATH", "HOME", "USER", "AZCI_STEP_KEEP", "GITHUB_TOKEN", "GITHUB_ACTOR", "RUNNER_NAME", "XDG_RUNTIME_DIR", "RUSTC_WRAPPER", "LC_ALL"];
    let vars = all.iter().map(|name| (name.to_string(), "x".to_string())).collect();
    let names: Vec<String> = member_environment(vars).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["LANG", "CI"]);
}

/// The checkout can hold `out/site -> ~/Library/LaunchAgents`, and the workflow names its artifact `site`.
#[cfg(unix)]
#[test]
fn an_artifact_does_not_go_through_a_link_in_the_folder_of_collect() {
    let workflow = of("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: keep\n        uses: actions/upload-artifact@v4\n        with:\n          name: site\n          path: made\n");
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Block, Path::new("/there-is-none")).unwrap();
    let mut fake = Fake::new("collect-through", Place::Guest, Vec::new());
    fs::create_dir_all(fake.work.join("made")).unwrap();
    fs::write(fake.work.join("made/new.plist"), "of the job").unwrap();
    let (into, outside) = (scratch("collect-through-into"), scratch("collect-through-outside"));
    for link in ["site", "alone"] {
        std::os::unix::fs::symlink(&*outside, into.join(link)).unwrap();
    }
    let options = Options { collect: Some(into.to_path_buf()), ..Options::default() };
    let report = run(&plan, &workflow.jobs[0], &[], &mut fake, &options, &[]);
    assert!(!outside.join("new.plist").exists(), "the file went through the link");
    let step = report.steps.iter().find(|step| step.label == "keep").unwrap();
    assert!(step.end == StepEnd::CouldNotRun && step.reason.contains("site") && step.reason.contains("link"), "{:?}: {}", step.end, step.reason);
    assert_eq!(fs::read_link(into.join("alone")).unwrap(), *outside);
    // where no link stands the artifact is kept, also a second time
    fs::remove_file(into.join("site")).unwrap();
    for _ in 0..2 {
        let report = run(&plan, &workflow.jobs[0], &[], &mut fake, &options, &[]);
        assert_eq!(state_of(&report, "keep"), StepEnd::Collected);
        assert_eq!(fs::read_to_string(into.join("site/new.plist")).unwrap(), "of the job");
    }
}

/// The folder of `--collect` lies below the current one, which is a checkout of the person.
#[test]
fn a_git_folder_in_an_artifact_stays_out_of_the_checkout_and_comes_into_the_store() {
    let flow = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: keep\n        uses: actions/upload-artifact@v4\n        with:\n          name: site\n          path: made\n          include-hidden-files: true\n";
    let workflow = of(flow);
    let plan = plan(&workflow, &workflow.jobs[0], Unknown::Block, Path::new("/there-is-none")).unwrap();
    let mut fake = Fake::new("collect-git", Place::Guest, Vec::new());
    fs::create_dir_all(fake.work.join("made/.git")).unwrap();
    fs::write(fake.work.join("made/.git/config"), "of the job").unwrap();
    fs::write(fake.work.join("made/page.html"), "of the job").unwrap();
    let held = scratch("collect-git-into");
    // below the current folder it is written as a relative path; the store is named by an absolute one
    let relative = Path::new("../../target").join(held.file_name().unwrap());
    fs::create_dir_all(relative.join("site/.git")).unwrap();
    fs::write(relative.join("site/.git/config"), "of the person").unwrap();
    let report = run(&plan, &workflow.jobs[0], &[], &mut fake, &Options { collect: Some(relative.clone()), ..Options::default() }, &[]);
    assert_eq!(fs::read_to_string(relative.join("site/.git/config")).unwrap(), "of the person");
    assert_eq!(fs::read_to_string(relative.join("site/page.html")).unwrap(), "of the job");
    let step = report.steps.iter().find(|step| step.label == "keep").unwrap();
    assert!(step.end == StepEnd::Collected && step.reason.contains("1 file of a .git was left out"), "{:?}: {}", step.end, step.reason);
    // another job of the same run gets the artifact as it is
    let store = scratch("collect-git-store");
    let report = run(&plan, &workflow.jobs[0], &[], &mut fake, &Options { collect: Some(store.to_path_buf()), ..Options::default() }, &[]);
    assert_eq!(state_of(&report, "keep"), StepEnd::Collected);
    assert_eq!(fs::read_to_string(store.join("site/.git/config")).unwrap(), "of the job");
}

/// The regress cases that start one job in a guest, read from their files, with a stand-in for the guest. A case that waits for a sentence that azci does
/// not print any more is red without a fault, and only a run with a real engine would show it.
#[test]
fn the_regress_cases_of_a_job_wait_for_what_azci_prints() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("regress");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-tools/tools.json");
    let catalogue = crate::catalogue::Catalogue::from_manifest(&fs::read_to_string(manifest).unwrap(), "tools.json").unwrap();
    let mut looked_at = 0;
    for id in crate::regress::list_ids(&dir).unwrap() {
        let case = crate::regress::load_case(&dir, &id).unwrap();
        let Some((_, line)) = case.run.command.split_once("\"$AZCI_BIN\" job flow.yml ") else { continue };
        let words: Vec<&str> = line.lines().next().unwrap().split_whitespace().collect();
        let workflow = of(&fs::read_to_string(dir.join("cases").join(&id).join("flow.yml")).unwrap());
        let job = job_of(&workflow, words[0]);
        let plan = plan(&workflow, job, Unknown::Run, Path::new("/there-is-no-such-checkout")).unwrap();

        // a case with a limit has a step that runs into it
        let limit: Option<u64> = words.iter().position(|word| *word == "--step-limit").map(|at| words[at + 1].parse().unwrap());
        // every upload of the file is there under the job that `--assume` names
        let made = scratch(&format!("{id}-made"));
        let uploads = ready::uploads(&workflow);
        let assumed = words.iter().position(|word| *word == "--assume").map(|at| words[at + 1].split_once('=').unwrap().0.to_string());
        for (_, artifact) in uploads.iter().filter(|(maker, _)| Some(maker) == assumed.as_ref()) {
            fs::create_dir_all(made.join(artifact)).unwrap();
            fs::write(made.join(artifact).join("x.txt"), "made").unwrap();
        }
        let needed = check::tools_of_cell(&check::check_here(&workflow, &catalogue, None), &catalogue, &job.id);
        let added = tools_besides(needed, &[]);
        let options = Options {
            assume: assumed.map(|maker| (maker, made.to_path_buf())).into_iter().collect(),
            keep_going: true,
            step_limit_s: limit,
            tools: added.iter().map(|(tool, _)| tool.clone()).collect(),
            ..Options::default()
        };
        let mut guest = Fake::new(&id, Place::Guest, limit.map(|_| (1, Vec::new())).into_iter().collect());
        guest.stop = limit.map(Stop::Limit);
        let report = run(&plan, job, &uploads, &mut guest, &options, &[]);

        let lines = added.iter().map(|(tool, step)| added_line(tool, *step) + "\n").collect::<String>();
        let said = format!("{lines}{}azci exit {}\n", text(&report), report.verdict().exit_code());
        for wanted in &case.pass.stdout_has {
            assert!(said.contains(wanted), "{id} waits for {wanted:?}, and azci prints\n{said}");
        }
        for refused in &case.pass.stdout_not {
            assert!(!said.contains(refused), "{id} refuses {refused:?}, and azci prints\n{said}");
        }
        looked_at += 1;
    }
    assert!(looked_at > 0, "no case starts a job any more");
}

#[test]
fn a_step_that_begins_empty_gets_nothing_of_azci_but_what_the_owner_names() {
    let names = ["PATH", "HOME", "GITHUB_REPOSITORY", "GITHUB_TOKEN", "RUNNER_TEMP", "AZCI_HOME", "XDG_CONFIG_HOME", "LC_ALL", "CARGO_HOME", "SSL_CERT_FILE", "RUSTC_WRAPPER", "MY_FLAG", "MY_TOKEN", "MY_KEY", "GH_PAT", "SSH_AUTH_SOCK"];
    let vars = || names.iter().map(|name| ((*name).to_string(), "x".to_string())).collect::<Vec<_>>();
    assert_eq!(begun_with(Begins::Empty, vars(), None, None), (Vec::new(), Vec::new()));
    let (kept, _) = begun_with(Begins::Empty, vars(), Some("MY_FLAG, MY_TOKEN, MY_KEY, GH_PAT, SSH_AUTH_SOCK"), None);
    assert_eq!(kept, [("MY_FLAG".to_string(), "x".to_string())], "a name that looks like a secret stays out also when it is named");
    assert!(begun_with(Begins::WithAList, vars(), None, None).0.len() > 5);
}
