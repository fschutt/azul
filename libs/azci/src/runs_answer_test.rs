use std::{fs, path::Path};

use super::*;
use crate::{
    ci_run,
    end::{self, Final},
    job::{Job, Spec, State, Status},
    lock_cases::{Kind, Up, Wall},
    scratch::{Held, Scratch},
};

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("runs-answer-{name}-{}-{}", std::process::id(), crate::clock::now_ns())));
    fs::create_dir_all(root.join("ci")).unwrap();
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn job(store: &Store, status: Status, log: &str) -> Job {
    let job = store.create(&Spec { command: "job tests".to_string(), ..Spec::default() }).unwrap();
    job.write_state(&State { exit: (status == Status::Failed).then_some(1), started_ms: 1_000, ended_ms: 4_000, ..State::new(status) }).unwrap();
    fs::write(job.log_path(), log).unwrap();
    job
}

/// The question goes as text, as it does over ssh.
fn asked(store: &Store, asks: Question) -> (String, u8) {
    let (value, exit) = answer(store, question(asks.text().as_bytes()).unwrap()).unwrap();
    (value.to_string(), exit)
}

#[test]
fn the_runs_come_to_the_other_machine_as_this_one_sees_them() {
    let store = store("look");
    let (_, dir) = ci_run::new_run(&store).unwrap();
    fs::write(dir.join("run.pid"), "1").unwrap();
    runs_view::note_run(&dir, "ci:push", Path::new("/src/shop"), Some("main"), &["gates", "tests"], json!({"sha": "a".repeat(40), "subject": "fix: one thing"}));
    let failed = job(&store, Status::Failed, "test a::b ... FAILED\n");
    let mut summary = end::tests::summary("ci.yml", &[("gates", Final::Passed, Vec::new()), ("tests", Final::Failed("step 2 failed".to_string()), Vec::new())]);
    summary["jobs"][1]["job"] = json!(failed.code.to_string());
    summary["missing"] = json!(["the logs did not arrive"]);
    fs::write(dir.join("run.json"), summary.to_string()).unwrap();
    let here = runs_view::runs(&store, 10);
    let (text, exit) = asked(&store, Question::Look { most: 10 });
    assert_eq!((parse_runs(&text).unwrap(), exit), (here.clone(), 0));
    assert_eq!(here[0].notes, ["the logs did not arrive"], "the notes come along");
    assert_eq!((here[0].commit.as_str(), here[0].subject.as_str(), here[0].standing), ("a".repeat(40).as_str(), "fix: one thing", Standing::Failed));
}

#[test]
fn a_red_job_names_its_failed_tests_and_how_many_more_there_are() {
    let store = store("steps");
    let log: String = (0..25).map(|n| format!("test area::case_{n} ... FAILED\n")).collect();
    let red = job(&store, Status::Failed, &log);
    let (text, exit) = asked(&store, Question::Steps { code: red.code });
    let found = parse_steps(&text).unwrap();
    assert_eq!((found.failed.len(), found.failed[0].as_str(), exit), (MOST_FAILED, "area::case_0", 0));
    assert_eq!(found.failed.len() + found.failed_more, 25);
    let green = job(&store, Status::Passed, "test area::case ... ok\n");
    let page = |job: &Job| parse_steps(&asked(&store, Question::Steps { code: job.code }).0).unwrap();
    assert_eq!(page(&green), JobSteps::default());
    let locks = Locks { kind: Kind::Native, walls: vec![(Wall::Box, Up::Stands), (Wall::Account, Up::Stands), (Wall::VirtualMachine, Up::NotOffered)] };
    locks.keep(&green.dir).unwrap();
    assert_eq!(page(&green), JobSteps { locks: Some(locks), ..JobSteps::default() });
    fs::write(green.dir.join("locks.json"), "{\"kind\":\"native\",\"walls\":[[\"moat\",\"stands\"]]}").unwrap();
    assert_eq!(page(&green), JobSteps::default(), "a lock that this azci does not know");
    assert_eq!(parse_log(&asked(&store, Question::Log { code: green.code, most: 1000 }).0).unwrap(), "test area::case ... ok\n");
}

#[test]
fn what_is_not_here_has_an_exit_of_its_own_and_other_texts_are_no_question() {
    let store = store("gone");
    let code = Code::draw(&|_| false).unwrap();
    for asks in [Question::Steps { code }, Question::Log { code, most: 10 }, Question::Stop { code }] {
        let (text, exit) = asked(&store, asks);
        assert_eq!(exit, NOT_THERE, "{asks:?}");
        assert!(parse_steps(&text).unwrap_err().contains("no run or job"), "{text}");
    }
    for text in ["", "look 10", "{\"look\":{}}", "{\"look\":{\"most\":\"many\"}}", "{\"look\":{\"most\":1,\"more\":2}}", "{\"start\":{\"code\":\"x\"}}"] {
        assert!(question(text.as_bytes()).is_err(), "{text}");
    }
    for code in ["../../etc", "$(reboot)", "-rf", "a\nb", ""] {
        assert!(question(json!({"stop": {"code": code}}).to_string().as_bytes()).is_err(), "{code:?}");
    }
    let long = format!("{}{}", " ".repeat(5000), Question::Look { most: 1 }.text());
    assert!(question(long.as_bytes()).is_err(), "no more than its part is read");
}

#[test]
fn an_answer_from_outside_is_cut_and_one_of_another_program_is_refused() {
    for other in ["", "unknown command __runs", "[]", "{}", "{\"v\":1,\"runs\":[]}", "{\"v\":2}"] {
        assert!(parse_runs(other).is_err(), "{other}");
    }
    let code = Code::draw(&|_| false).unwrap().to_string();
    let run = json!({"code": code, "title": format!("ci\u{1b}[31m{}", "x".repeat(5000)), "state": "new word", "jobs": [{"name": "a", "code": "../x", "state": "passed"}]});
    let many: Vec<Value> = std::iter::repeat_n(run, 500).collect();
    let rows = parse_runs(&json!({"v": 2, "runs": many}).to_string()).unwrap();
    assert_eq!(rows.len(), MOST_RUNS);
    assert!(rows[0].title.len() < 400 && !rows[0].title.contains('\u{1b}'));
    // a word that this azci does not know is never read as green
    assert_eq!(rows[0].standing, Standing::Lost);
    assert_eq!((rows[0].jobs[0].code.clone(), rows[0].jobs[0].standing), (None, Standing::Passed));
}
