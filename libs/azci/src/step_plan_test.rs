use super::*;
use crate::{
    expr::Value,
    job_run::StepReport,
    workflow::{self, Options as ReadOptions},
};

const FLOW: &str = "name: T\non: push\njobs:\n  build:\n    runs-on: ubuntu-22.04\n    steps:\n      \
    - id: cg\n        run: azci cache step restore codegen --deps 'doc/**' api.json --outputs target/codegen\n      \
    - run: echo build\n        if: steps.cg.outputs.hit != 'true'\n      \
    - run: azci cache step save codegen\n        if: success() && steps.cg.outputs.hit != 'true'\n      \
    - run: echo done\n";

fn scratch(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-step-plan-{name}"));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn read_with(text: &str, facts: &[(String, String)]) -> Workflow {
    let mut options = ReadOptions::default();
    for (name, value) in facts {
        options.facts.set(name, Value::Text(value.clone()));
    }
    workflow::read(text, "test.yml", &options).unwrap()
}

fn plan_of(workflow: &Workflow) -> Plan {
    job_run::plan(workflow, &workflow.jobs[0], Unknown::Skip, Path::new("/there-is-none")).unwrap()
}

fn spec(name: &str) -> StepSpec {
    StepSpec { name: name.to_string(), deps: vec!["api.json".to_string()], outputs: vec!["out".to_string()], ..StepSpec::default() }
}

fn run_of(root: &Path, scope: Scope) -> Run {
    Run { root: root.to_path_buf(), scope, repo: "o/r".to_string(), busted: Vec::new() }
}

/// The cache of a test: the names in `entries` hit, and what it was asked is listed.
#[derive(Default)]
struct Listed {
    entries: Vec<String>,
    restored: Vec<(String, Scope, bool)>,
    /// For each restore: whether the output of the first restore was in the work copy when it ran.
    in_place: Vec<(String, bool)>,
    saved: Vec<String>,
    refuse_save: Option<String>,
    notes: Vec<String>,
}

impl Cache for Listed {
    fn restore(&mut self, step: &StepSpec, run: &Run, into: &Path) -> Outcome {
        self.restored.push((step.name.clone(), run.scope, run.busts(&step.name)));
        self.in_place.push((step.name.clone(), run.root.join("target/codegen/made.txt").is_file()));
        if self.entries.contains(&step.name) && !run.busts(&step.name) {
            let folder = into.join(&step.outputs[0]);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("made.txt"), "from the cache").unwrap();
            Outcome { hit: true, key: format!("key-{}", step.name), scope: run.scope, reason: "entry of the scope push".to_string() }
        } else {
            Outcome { hit: false, key: format!("key-{}", step.name), scope: run.scope, reason: "the key is new".to_string() }
        }
    }

    fn would_restore(&mut self, step: &StepSpec, run: &Run) -> (bool, String) {
        if self.entries.contains(&step.name) && !run.busts(&step.name) {
            (true, "entry of the scope push".to_string())
        } else {
            (false, "the key is new".to_string())
        }
    }

    fn save(&mut self, name: &str, _run: &Run) -> Result<String, String> {
        match &self.refuse_save {
            Some(why) => Err(why.clone()),
            None => {
                self.saved.push(name.to_string());
                Ok(format!("azci step-cache: {name}: kept 1 file"))
            }
        }
    }

    fn check_notes(&mut self, step: &StepSpec, _run: &Run) -> Vec<String> {
        self.notes.iter().map(|n| format!("{}: {n}", step.name)).collect()
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the two lines

#[test]
fn the_restore_line_gives_the_name_the_deps_the_outputs_and_the_options() {
    let line = "azci cache step restore codegen --deps 'doc/**' api.json --outputs target/codegen out.txt --bust v2 --volatile out.txt --max-mb 500";
    let Some(Ok(Line::Restore(step))) = read_line(line) else { panic!("another line") };
    assert_eq!(step.name, "codegen");
    assert_eq!(step.deps, ["doc/**", "api.json"]);
    assert_eq!(step.outputs, ["target/codegen", "out.txt"]);
    assert_eq!((step.bust.as_str(), step.volatile.as_slice(), step.max_mb), ("v2", ["out.txt".to_string()].as_slice(), Some(500)));
    // the flags may come in any order
    let Some(Ok(Line::Restore(other))) = read_line("azci cache step restore codegen --outputs out --deps api.json") else { panic!("another line") };
    assert_eq!((other.name.as_str(), other.deps.as_slice(), other.outputs.as_slice()), ("codegen", ["api.json".to_string()].as_slice(), ["out".to_string()].as_slice()));
}

#[test]
fn the_save_line_gives_the_name_of_the_restore() {
    assert_eq!(read_line("azci cache step save codegen"), Some(Ok(Line::Save("codegen".to_string()))));
    assert_eq!(read_line("azci cache step save 'codegen'"), Some(Ok(Line::Save("codegen".to_string()))));
}

#[test]
fn a_script_of_another_kind_is_left_alone_and_a_wrong_line_says_what_is_wrong() {
    for other in ["echo hi", "azci cache stats", "azci cache step list", "azci cache step", "cargo build", "azci run -- 'cargo test'"] {
        assert_eq!(read_line(other), None, "{other}");
    }
    let wrong = |script: &str| match read_line(script) {
        Some(Err(why)) => why,
        other => panic!("{script}: {other:?}"),
    };
    assert!(wrong("azci cache step restore").contains("the step name"));
    assert!(wrong("azci cache step restore a/b --deps x --outputs y").contains("the step name"));
    assert!(wrong("azci cache step restore codegen --outputs out").contains("name what the outputs depend on"));
    assert!(wrong("azci cache step restore codegen --deps api.json").contains("name what the outputs depend on"));
    assert!(wrong("azci cache step restore codegen --deps api.json --outputs /etc").contains("a path below the folder of the job"));
    assert!(wrong("azci cache step restore codegen --deps api.json --outputs ../up").contains("a path below the folder of the job"));
    assert!(wrong("azci cache step restore codegen --deps api.json --outputs out --max-mb 0").contains("a number of megabytes above 0"));
    assert!(wrong("azci cache step restore codegen --deps api.json --outputs out --max-mb").contains("takes a value"));
    assert!(wrong("azci cache step restore codegen --deps api.json --outputs out --wat").contains("reads --deps, --outputs"));
    assert!(wrong("azci cache step restore codegen --deps api.json --outputs out --bust v2 stray").contains("put it after --deps or --outputs"));
    assert!(wrong("azci cache step restore codegen --deps $X --outputs out").contains("write plain text here"));
    assert!(wrong("azci cache step save").contains("takes the name of the restore step"));
    assert!(wrong("azci cache step save a b").contains("takes the name of the restore step"));
    assert!(wrong("cd sub && azci cache step save codegen").contains("fills a step of its own"));
    assert!(wrong("FOO=1 azci cache step save codegen").contains("fills a step of its own"));
    let many = format!("azci cache step restore codegen --deps {} --outputs out", vec!["a"; MOST_PATTERNS + 1].join(" "));
    assert!(wrong(&many).contains("patterns of --deps and of --outputs"));
}

#[test]
fn the_names_of_a_step_are_short_and_plain() {
    for good in ["codegen", "azul-doc", "a_b.c", "x1"] {
        assert!(valid_name(good), "{good}");
    }
    let long = "x".repeat(MOST_NAME + 1);
    for bad in ["", "a b", "a/b", "a:b", long.as_str()] {
        assert!(!valid_name(bad), "{bad}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the plan of a job with the two lines

#[test]
fn the_two_lines_are_steps_of_the_plan_and_the_outputs_of_the_restore_decide_the_steps_after_it() {
    let first = plan_of(&read_with(FLOW, &[]));
    let restores = restores_of(&first);
    assert_eq!(restores.len(), 1);
    let (number, id, step) = restores[0];
    assert_eq!((number, id, step.name.as_str()), (1, Some("cg"), "codegen"));
    assert_eq!(step.deps, ["doc/**", "api.json"]);
    // a plan that reads an output as open leaves out the step whose condition is open
    assert!(matches!(first.steps[1].act, Act::Skip(_)), "{:?}", first.steps[1].act);

    // every restore is read as a miss for the plan that makes the packages and the tools ready
    let misses = miss_facts(&first, Scope::Pr);
    assert_eq!(misses.len(), 4);
    assert!(misses.contains(&("steps.cg.outputs.hit".to_string(), "false".to_string())));
    assert!(misses.contains(&("steps.cg.outputs.scope".to_string(), "pr".to_string())));
    let missed = plan_of(&read_with(FLOW, &misses));
    assert!(matches!(missed.steps[0].act, Act::Restore { .. }));
    assert!(matches!(&missed.steps[1].act, Act::Run { script, .. } if script == "echo build"));
    assert!(matches!(&missed.steps[2].act, Act::SaveStep { name } if name == "codegen"));
    assert!(matches!(&missed.steps[3].act, Act::Run { script, .. } if script == "echo done"));

    // a hit leaves the real step and the save out
    let hit = vec![Done {
        number: 1,
        id: Some("cg".to_string()),
        name: "codegen".to_string(),
        outcome: Outcome { hit: true, key: "k".to_string(), scope: Scope::Push, reason: "r".to_string() },
    }];
    let hit_plan = plan_of(&read_with(FLOW, &facts_of(&hit)));
    assert!(matches!(hit_plan.steps[0].act, Act::Restore { .. }));
    assert!(matches!(&hit_plan.steps[1].act, Act::Skip(why) if why == "its `if` is false"), "{:?}", hit_plan.steps[1].act);
    assert!(matches!(&hit_plan.steps[2].act, Act::Skip(_)), "{:?}", hit_plan.steps[2].act);
    assert!(matches!(&hit_plan.steps[3].act, Act::Run { .. }));
}

#[test]
fn a_line_that_is_wrong_makes_a_step_that_cannot_run_with_the_sentence() {
    let text = FLOW.replace("azci cache step save codegen", "cd sub && azci cache step save codegen");
    let plan = plan_of(&read_with(&text, &[]));
    assert!(matches!(&plan.steps[2].act, Act::NoRun(why) if why.contains("fills a step of its own")), "{:?}", plan.steps[2].act);
}

#[test]
fn the_facts_of_a_restore_are_four_values_for_each_step_that_has_an_id() {
    let done = vec![
        Done { number: 1, id: Some("cg".to_string()), name: "codegen".to_string(), outcome: Outcome { hit: true, key: "k1".to_string(), scope: Scope::Push, reason: "why".to_string() } },
        Done { number: 2, id: None, name: "other".to_string(), outcome: Outcome { hit: false, key: String::new(), scope: Scope::Pr, reason: String::new() } },
    ];
    let facts = facts_of(&done);
    assert_eq!(
        facts,
        [
            ("steps.cg.outputs.hit".to_string(), "true".to_string()),
            ("steps.cg.outputs.key".to_string(), "k1".to_string()),
            ("steps.cg.outputs.scope".to_string(), "push".to_string()),
            ("steps.cg.outputs.reason".to_string(), "why".to_string()),
        ]
    );
    assert_eq!(done[0].line(), "azci step-cache: codegen: hit (why)");
    assert_eq!(done[1].line(), "azci step-cache: other: miss: ");
}

// ---------------------------------------------------------------------------------------------------------------
// restoring, copying into the work copy and saving

#[test]
fn a_hit_puts_its_files_in_the_staging_folder_and_they_go_into_the_work_copy() {
    let root = scratch("restore");
    let (work, staging) = (root.join("work"), root.join("staging"));
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&staging).unwrap();
    let plan = plan_of(&read_with(FLOW, &[]));
    let mut cache = Listed { entries: vec!["codegen".to_string()], ..Listed::default() };
    let done = restore_all(&plan, &mut cache, &run_of(&work, Scope::Push), &staging);
    assert_eq!(done.len(), 1);
    assert!(done[0].outcome.hit);
    assert_eq!(cache.restored, [("codegen".to_string(), Scope::Push, false)]);
    assert_eq!(fs::read_to_string(work.join("target/codegen/made.txt")).unwrap(), "from the cache");
    assert!(!staging.join("codegen").exists(), "the staging folder of the step is removed");
    // a restore that missed leaves the work copy as it was
    let other = root.join("work2");
    fs::create_dir_all(&other).unwrap();
    let mut empty = Listed::default();
    let done = restore_all(&plan, &mut empty, &run_of(&other, Scope::Pr), &staging);
    assert!(!done[0].outcome.hit);
    assert_eq!(done[0].line(), "azci step-cache: codegen: miss: the key is new");
    assert!(!other.join("target").exists());
    // a staging folder that is gone is accepted
    into_work(&staging.join("gone"), &work).unwrap();
}

#[test]
fn a_restore_of_a_name_that_is_busted_misses_and_the_run_says_so() {
    let root = scratch("bust");
    let (work, staging) = (root.join("work"), root.join("staging"));
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&staging).unwrap();
    let plan = plan_of(&read_with(FLOW, &[]));
    let mut cache = Listed { entries: vec!["codegen".to_string()], ..Listed::default() };
    let mut run = run_of(&work, Scope::Push);
    run.busted = vec!["codegen".to_string()];
    let done = restore_all(&plan, &mut cache, &run, &staging);
    assert!(!done[0].outcome.hit);
    assert_eq!(cache.restored, [("codegen".to_string(), Scope::Push, true)]);
    run.busted = vec!["all".to_string()];
    assert!(run.busts("codegen") && run.busts("anything"));
    run.busted = vec!["other".to_string()];
    assert!(!run.busts("codegen"));
    assert!(!run_of(&work, Scope::Pr).busts("codegen"));
}

fn report_of(plan: &Plan) -> Report {
    Report {
        job: "build".to_string(),
        place: job_run::Place::Native,
        steps: plan
            .steps
            .iter()
            .map(|p| StepReport {
                number: p.number,
                label: p.label.clone(),
                state: StepState::Passed,
                ms: 1,
                reason: String::new(),
                guess: false,
                tail: Vec::new(),
                lane: String::new(),
            })
            .collect(),
        blockers: Vec::new(),
        needs: Vec::new(),
        unresolved: Vec::new(),
        wall_ms: 1,
        caches: Vec::new(),
    }
}

fn done_with(hit: bool) -> Vec<Done> {
    vec![Done {
        number: 1,
        id: Some("cg".to_string()),
        name: "codegen".to_string(),
        outcome: Outcome { hit, key: "k".to_string(), scope: Scope::Push, reason: "r".to_string() },
    }]
}

#[test]
fn the_outputs_are_kept_after_the_last_step_when_every_step_passed_and_the_restore_missed() {
    let root = scratch("save");
    let plan = plan_of(&read_with(FLOW, &miss_facts(&plan_of(&read_with(FLOW, &[])), Scope::Push)));
    let run = run_of(&root, Scope::Push);
    let at = |report: &Report| report.steps[2].clone();

    let (mut report, mut cache) = (report_of(&plan), Listed::default());
    save_all(&plan, &mut report, &done_with(false), &mut cache, &run);
    assert_eq!(cache.saved, ["codegen"]);
    assert_eq!((at(&report).state, at(&report).reason.as_str()), (StepState::Passed, "azci step-cache: codegen: kept 1 file"));

    // the entry is there already
    let (mut report, mut cache) = (report_of(&plan), Listed::default());
    save_all(&plan, &mut report, &done_with(true), &mut cache, &run);
    assert!(cache.saved.is_empty());
    assert_eq!(at(&report).state, StepState::Skipped);
    assert!(at(&report).reason.contains("the restore hit"), "{}", at(&report).reason);

    // a failed step, and a step that stopped the job
    for state in [StepState::Failed, StepState::NotRun] {
        let (mut report, mut cache) = (report_of(&plan), Listed::default());
        report.steps[1].state = state;
        report.steps[1].reason = "x".to_string();
        save_all(&plan, &mut report, &done_with(false), &mut cache, &run);
        assert!(cache.saved.is_empty(), "{state:?}");
        assert!(at(&report).reason.contains("kept when every step of the job passed"), "{}", at(&report).reason);
    }

    // a save of a name whose restore is missing
    let (mut report, mut cache) = (report_of(&plan), Listed::default());
    save_all(&plan, &mut report, &[], &mut cache, &run);
    assert!(cache.saved.is_empty());
    assert!(at(&report).reason.contains("the restore step of this name is missing"), "{}", at(&report).reason);

    // the cache refuses the save and says why
    let (mut report, mut cache) = (report_of(&plan), Listed { refuse_save: Some("the outputs are over 500 MB".to_string()), ..Listed::default() });
    save_all(&plan, &mut report, &done_with(false), &mut cache, &run);
    assert_eq!(at(&report).state, StepState::Skipped);
    assert_eq!(at(&report).reason, "azci step-cache: codegen: skipped: the outputs are over 500 MB");
}

#[test]
fn a_machine_with_a_closed_store_misses_every_restore_and_says_why() {
    let root = scratch("closed");
    let mut closed = Closed("closed here".to_string());
    let run = run_of(&root, Scope::Pr);
    let out = closed.restore(&spec("codegen"), &run, &root);
    assert_eq!((out.hit, out.reason.as_str(), out.scope), (false, "closed here", Scope::Pr));
    assert_eq!(closed.would_restore(&spec("codegen"), &run), (false, "closed here".to_string()));
    assert_eq!(closed.save("codegen", &run), Err("closed here".to_string()));
    assert!(closed.check_notes(&spec("codegen"), &run).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// what --dry and azci check show

#[test]
fn a_dry_run_and_a_check_say_what_each_restore_would_do_and_what_the_cache_notes() {
    let root = scratch("lines");
    let workflow = read_with(FLOW, &[]);
    let run = run_of(&root, Scope::Pr);
    let mut miss = Listed::default();
    assert_eq!(lines_for(&workflow, &root, &mut miss, &run), ["step cache: job build step 1: restore codegen: would miss: the key is new"]);
    let mut hit = Listed { entries: vec!["codegen".to_string()], notes: vec!["the output out is also named by a dep".to_string()], ..Listed::default() };
    assert_eq!(
        lines_for(&workflow, &root, &mut hit, &run),
        [
            "step cache: job build step 1: restore codegen: would hit: entry of the scope push",
            "step cache: job build step 1: codegen: the output out is also named by a dep",
        ]
    );
    let mut busted = Listed { entries: vec!["codegen".to_string()], ..Listed::default() };
    let mut run = run;
    run.busted = vec!["all".to_string()];
    assert_eq!(lines_for(&workflow, &root, &mut busted, &run), ["step cache: job build step 1: restore codegen: would miss: the key is new"]);
    // a workflow of one plain step lists an empty set
    let plain = read_with("name: T\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo hi\n", &[]);
    assert!(lines_for(&plain, &root, &mut hit, &run).is_empty());
    let plan = plan_of(&workflow);
    assert_eq!(would_lines(&plan, &mut hit, &run_of(&root, Scope::Pr)), [(1, "restore codegen: would hit: entry of the scope push".to_string())]);
}

// ---------------------------------------------------------------------------------------------------------------
// the scope, the names of --bust-cache and the refusal

#[test]
fn a_push_of_a_protected_ref_is_a_push_run_and_every_other_run_is_a_pr_run() {
    let default = DEFAULT_PROTECTED;
    assert_eq!(scope_of("push", "refs/heads/master", default), Scope::Push);
    assert_eq!(scope_of("push", "refs/heads/main", default), Scope::Push);
    assert_eq!(scope_of("push", "refs/tags/v1.2.3", default), Scope::Push);
    assert_eq!(scope_of("push", "refs/heads/feature", default), Scope::Pr);
    assert_eq!(scope_of("pull_request", "refs/heads/master", default), Scope::Pr);
    assert_eq!(scope_of("pull_request", "refs/pull/3/merge", default), Scope::Pr);
    assert_eq!(scope_of("", "", default), Scope::Pr);
    assert_eq!(scope_of("push", "refs/heads/release/9", "refs/heads/release/*"), Scope::Push);
    assert_eq!(scope_of("push", "refs/heads/master", "refs/heads/release/*"), Scope::Pr);
    assert_eq!(scope_of("push", "refs/heads/master", ""), Scope::Pr);
    assert_eq!(scope_of("push", "refs/heads/dev", " refs/heads/main , refs/heads/dev "), Scope::Push);
    assert_eq!((Scope::Push.word(), Scope::Pr.word()), ("push", "pr"));
}

#[test]
fn the_run_of_a_check_takes_the_event_and_the_ref_of_the_plan() {
    let root = scratch("run-of");
    let pr = Run::for_event(&root, Some("pull_request"), Some("refs/pull/3/merge"), vec!["a".to_string()]);
    assert_eq!((pr.scope, pr.busted.as_slice(), pr.root.as_path()), (Scope::Pr, ["a".to_string()].as_slice(), root.as_path()));
    assert_eq!(Run::for_event(&root, None, None, Vec::new()).scope, Scope::Pr);
}

#[test]
fn the_names_of_bust_cache_are_step_names_or_all() {
    assert_eq!(bust_names("codegen").unwrap(), ["codegen"]);
    assert_eq!(bust_names(" codegen , docs,").unwrap(), ["codegen", "docs"]);
    assert_eq!(bust_names("all").unwrap(), ["all"]);
    let many = vec!["x"; MOST_PATTERNS + 1].join(",");
    for bad in ["", ",", "a b", "a/b", many.as_str()] {
        assert!(bust_names(bad).unwrap_err().contains("--bust-cache"), "{bad}");
    }
    assert_eq!(bust_names(&vec!["x"; MOST_PATTERNS].join(",")).unwrap().len(), MOST_PATTERNS);
}

#[test]
fn the_two_commands_are_refused_inside_a_step_and_say_where_they_belong() {
    let inside = |v: &str| (v == IN_A_STEP).then(|| "1".to_string());
    let outside = |_: &str| None;
    let empty = |_: &str| Some(String::new());
    for verb in ["restore", "save"] {
        let said = refusal(&words(verb), &inside).unwrap();
        assert!(said.contains(&format!("azci cache step {verb} is a step of the plan")), "{said}");
        assert!(said.contains("put it on a step of its own"), "{said}");
        assert_eq!(refusal(&words(verb), &outside), None);
        assert_eq!(refusal(&words(verb), &empty), None);
    }
    assert_eq!(refusal(&words("list"), &inside), None);
    assert_eq!(refusal(&[], &inside), None);
}

#[test]
fn a_later_restore_reads_its_deps_with_the_outputs_of_the_restores_that_ran_first_in_place() {
    let root = scratch("two");
    let (work, staging) = (root.join("work"), root.join("staging"));
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&staging).unwrap();
    let text = FLOW.replace("- run: echo done", "- id: dg\n        run: azci cache step restore docs --deps api.json --outputs target/docs\n      - run: echo done");
    let plan = plan_of(&read_with(&text, &[]));
    assert_eq!(restores_of(&plan).len(), 2);
    let mut cache = Listed { entries: vec!["codegen".to_string(), "docs".to_string()], ..Listed::default() };
    let done = restore_all(&plan, &mut cache, &run_of(&work, Scope::Push), &staging);
    assert_eq!(done.iter().map(|d| (d.number, d.name.as_str(), d.outcome.hit)).collect::<Vec<_>>(), [(1, "codegen", true), (4, "docs", true)]);
    assert_eq!(cache.in_place, [("codegen".to_string(), false), ("docs".to_string(), true)]);
    assert!(work.join("target/codegen/made.txt").is_file() && work.join("target/docs/made.txt").is_file());
    let facts = facts_of(&done);
    assert!(facts.contains(&("steps.dg.outputs.hit".to_string(), "true".to_string())));
    assert_eq!(facts.len(), 8);
}
