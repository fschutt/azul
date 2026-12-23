use super::*;
use crate::{action_bed::scratch, end::StepEnd, expr::condition, expr::Tri, workflow};
use serde_json::json;

fn words(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn job() -> Job {
    workflow::read("on: push\njobs:\n  build:\n    runs-on: ubuntu-24.04-arm\n    strategy:\n      matrix:\n        n: [3]\n    steps: []\n", "t.yml", &workflow::Options::default()).unwrap().jobs.remove(0)
}

#[test]
fn the_job_knows_where_it_runs() {
    let mut facts = Facts::default();
    facts.set("sha", "a".repeat(40));
    facts.set("ref", "refs/heads/main".to_string());
    let context = of_job(&job(), &facts, &Places::of(&Seen::At("/work".into()), Path::new("/on/this/machine")), &words(&["GITHUB_TOKEN", "KEY"]));
    let text = |name: &str| context.get(name).text();
    assert_eq!(text("github.job").as_deref(), Some("build"));
    assert_eq!(text("github.workspace").as_deref(), Some("/work"));
    assert_eq!(text("runner.arch").as_deref(), Some("ARM64"));
    assert_eq!(text("runner.temp").as_deref(), Some("/work/.azci-job/temp"));
    assert_eq!(text("matrix.n").as_deref(), Some("3"));
    assert_eq!(text("github.token"), Some(secret_mark("GITHUB_TOKEN")));
    assert_eq!(text("secrets.KEY"), Some(secret_mark("KEY")));
    // a push has no pull request; who pushed is not known
    assert_eq!(text("github.event.pull_request.number").as_deref(), Some(""));
    assert_eq!(text("github.head_ref").as_deref(), Some(""));
    for name in ["github.actor", "github.run_number", "secrets.OTHER", "vars.X", "github.event.commits", "needs.a.result", "strategy.job-total"] {
        assert!(context.get(name).is_unknown(), "{name}");
    }
    let without = of_job(&job(), &facts, &Places::of(&Seen::At("/work".into()), Path::new("/on/this/machine")), &[]);
    assert!(without.get("github.token").is_unknown());
}

#[test]
fn the_jobs_before_give_their_result_and_their_outputs() {
    let mut context = Context::new();
    let report = |end: StepEnd, outputs: Json| {
        let mut report = crate::end::tests::report(&[("s", end, "")]);
        report["outputs"] = outputs;
        Some(report)
    };
    // the output `left` hangs on a step that azci left out
    let mut plan = report(StepEnd::LeftOut(Cause::Publishes), json!({"list": "[1]", "none": ""}));
    plan.as_mut().unwrap()["outputs_open"] = json!(["left"]);
    put_needs(
        &mut context,
        &[
            ("plan".to_string(), report(StepEnd::Passed, json!({"list": "[1]", "none": ""}))),
            ("cells (a, 1)".to_string(), report(StepEnd::Passed, json!({"same": "x", "other": "1", "one": ""}))),
            ("cells (b, 2)".to_string(), report(StepEnd::Failed, json!({"same": "x", "other": "2", "one": "y"}))),
            ("silent".to_string(), None),
            ("ship".to_string(), plan),
            ("bent".to_string(), Some(json!({"result": "passed", "outputs": {}}))),
        ],
    );
    let is = |source: &str| condition(source, &context);
    assert_eq!(is("needs.plan.result == 'success' && fromJSON(needs.plan.outputs.list)[0] == 1"), Tri::True);
    assert_eq!(is("needs.plan.outputs.nothing == ''"), Tri::True);
    assert_eq!(is("needs.cells.result == 'failure' && needs.cells.outputs.same == 'x' && needs.cells.outputs.one == 'y'"), Tri::True);
    assert_eq!(is("needs.cells.outputs.other == '1'"), Tri::Unknown);
    assert_eq!(is("needs.silent.result == 'success'"), Tri::Unknown);
    // a job that azci did not do whole has no result that somebody could read here, and a report that nobody can read has none either
    assert_eq!(is("needs.ship.result == 'success'"), Tri::Unknown);
    assert_eq!(is("needs.ship.outputs.list == '[1]' && needs.ship.outputs.none == ''"), Tri::True);
    assert_eq!(is("needs.ship.outputs.left == ''"), Tri::Unknown);
    assert_eq!(is("needs.bent.result == 'success'"), Tri::Unknown);
}

#[test]
fn the_report_of_a_job_is_beside_the_folder_of_its_artifacts() {
    let run = scratch("needs");
    std::fs::create_dir_all(run.join("art/plan-1")).unwrap();
    std::fs::write(run.join("plan-1.json"), r#"{"result": "passed"}"#).unwrap();
    assert_eq!(report_beside(&run.join("art/plan-1")).unwrap()["result"], "passed");
    assert_eq!(report_beside(&run.join("art/other")), None);
    // a folder that a person gave is no run
    std::fs::create_dir_all(run.join("given/plan-1")).unwrap();
    assert_eq!(report_beside(&run.join("given/plan-1")), None);
}

#[test]
fn a_name_without_a_value_is_told_with_what_could_give_it() {
    assert_eq!(missing_text("its script", &words(&["vars.A"])), "its script reads vars.A, which is not known here: it has a value only in a run on GitHub, or in a run that was given it");
    assert!(missing_text("x", &words(&["vars.A", "vars.B"])).contains("vars.A, vars.B, which are not known"));
    assert_eq!(missing_text("its input token", &words(&["github.token"])), "its input token needs the secret GITHUB_TOKEN, which the job was not given (--secret GITHUB_TOKEN)");
}

#[test]
fn a_secret_is_put_into_a_script_in_the_memory_of_its_shell() {
    let script = format!("printf '%s' \"{}\"\necho \"& 'done'\"", secret_mark("KEY"));
    assert!(pasted("echo plain", "bash -e").is_none());
    let (text, variables) = pasted(&script, "bash -eo pipefail").unwrap();
    assert_eq!(variables, [("KEY".to_string(), secret_mark("KEY"))]);
    assert!(!text.contains(expr::SECRET_OPEN));
    let run = |program: &str, text: &str| {
        let out = std::process::Command::new(program).args(["-c", text]).env("KEY", "a&b\\1").output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(run("bash", &text), "a&b\\1& 'done'\n");
    let (text, _) = pasted(&format!("print('{}', '\u{fc}')", secret_mark("KEY")), "python3").unwrap();
    assert!(text.contains("os.environ['KEY']") && text.starts_with("import os\n"), "{text}");
}

#[test]
fn a_step_that_azci_did_itself_leaves_its_outputs_open() {
    let mut context = Context::new();
    let ids = words(&["done", "own", "shipped", "later"]);
    let mut past = BTreeMap::new();
    past.insert("done".to_string(), Past { outputs: vec![("a".to_string(), "1".to_string())], complete: true, outcome: Some(Outcome::Failure), conclusion: Some(Outcome::Success), left: None });
    past.insert("own".to_string(), Past { outputs: Vec::new(), complete: false, outcome: Some(Outcome::Success), conclusion: Some(Outcome::Success), left: None });
    past.insert("shipped".to_string(), Past { outputs: Vec::new(), complete: false, outcome: None, conclusion: None, left: Some(Cause::Publishes) });
    put_steps(&mut context, &ids, &past);
    let is = |source: &str| condition(source, &context);
    assert_eq!(is("steps.done.outputs.a == 1 && steps.done.outputs.b == '' && steps.done.outcome == 'failure'"), Tri::True);
    assert_eq!(is("steps.own.outputs.x == ''"), Tri::Unknown);
    assert_eq!(is("steps.own.conclusion == 'success' && steps.later.outputs.x == ''"), Tri::True);
    // a step that azci left out neither passed nor failed nor was it skipped
    for word in ["success", "failure", "skipped"] {
        assert_eq!(is(&format!("steps.shipped.outcome == '{word}'")), Tri::Unknown);
        assert_eq!(is(&format!("steps.shipped.conclusion == '{word}'")), Tri::Unknown);
    }
}
