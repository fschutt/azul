use super::*;

fn step(n: usize, seconds: u64, read: &[&str], wrote: &[(&str, Change)]) -> StepTrace {
    let mut step = StepTrace { n, command: format!("step {n}"), passed: true, wall_ms: seconds * 1000, ..StepTrace::default() };
    step.reads.lines = 10;
    step.reads.paths = read.iter().map(|p| p.to_string()).collect();
    step.writes = wrote.iter().map(|(p, c)| (p.to_string(), *c)).collect();
    step
}

fn rules(slots: usize, ahead: usize, strict_time: bool) -> Rules {
    Rules { slots, ahead, random_over: strict_time.then_some(0) }
}

#[test]
fn steps_that_look_at_nothing_the_others_wrote_run_together() {
    let steps = vec![step(1, 10, &["a"], &[("x", Change::Added)]), step(2, 10, &["b"], &[("y", Change::Added)]), step(3, 10, &["c"], &[])];
    let plan = replay(&steps, rules(3, 3, false));
    assert_eq!((plan.serial_ms, plan.wall_ms), (30_000, 10_000));
    assert_eq!((plan.once(), plan.again(), plan.alone()), (3, 0, 0));
    assert_eq!(plan.gained_ms(), 20_000);
}

#[test]
fn a_step_that_looked_at_what_an_earlier_one_wrote_runs_again_after_it() {
    let steps = vec![step(1, 10, &[], &[("tool", Change::Added)]), step(2, 6, &["tool"], &[]), step(3, 4, &["other"], &[])];
    let plan = replay(&steps, rules(3, 3, false));
    // step 2 ran early from 0 to 6 and is run again from 10 to 16; step 3 stood and is committed after step 2
    assert_eq!(plan.placed[1].how, How::Again { path: "tool".to_string(), by: 1 });
    assert_eq!((plan.placed[1].start_ms, plan.placed[1].commit_ms), (10_000, 16_000));
    assert_eq!(plan.placed[2].how, How::Once);
    assert_eq!(plan.placed[2].commit_ms, 16_000);
    assert_eq!(plan.wall_ms, 16_000);
    assert_eq!(plan.serial_ms, 20_000);
    assert_eq!(plan.again(), 1);
}

#[test]
fn the_slots_and_the_window_limit_how_many_run_together() {
    let steps: Vec<StepTrace> = (1..=4).map(|n| step(n, 10, &[], &[])).collect();
    assert_eq!(replay(&steps, rules(2, 4, false)).wall_ms, 20_000);
    assert_eq!(replay(&steps, rules(4, 4, false)).wall_ms, 10_000);
    // one step ahead: each starts when the one before is committed
    assert_eq!(replay(&steps, rules(4, 1, false)).wall_ms, 40_000);
    assert_eq!(replay(&steps, rules(4, 2, false)).wall_ms, 20_000);
}

#[test]
fn a_step_that_asks_for_the_time_is_run_alone_when_the_rule_says_so() {
    let mut timed = step(2, 10, &[], &[]);
    timed.reads.calls.insert("clock_time_get".to_string(), 3);
    let steps = vec![step(1, 10, &[], &[]), timed, step(3, 10, &[], &[])];
    let free = replay(&steps, rules(3, 3, false));
    assert_eq!(free.wall_ms, 10_000);
    let strict = replay(&steps, rules(3, 3, true));
    assert_eq!(strict.placed[1].how, How::Alone);
    // step 2 starts when step 1 is committed (10), step 3 stood at 10 and waits for step 2 (20)
    assert_eq!((strict.placed[1].start_ms, strict.placed[1].commit_ms), (10_000, 20_000));
    assert_eq!(strict.wall_ms, 20_000);
    assert_eq!((strict.alone(), strict.once()), (1, 2));
}

#[test]
fn a_record_is_written_and_read_back() {
    let mut first = step(1, 3, &["in.txt"], &[("out.txt", Change::Added), ("old.txt", Change::Removed)]);
    first.reads.names.insert("rel/in".to_string());
    first.reads.listed.insert("dir".to_string());
    first.reads.opened.insert("in.txt".to_string());
    first.reads.stated.insert("rel/in".to_string());
    first.reads.calls.insert("clock_time_get".to_string(), 7);
    first.plain_ms = Some(2500);
    first.trace_bytes = 1234;
    let text = serde_json::to_string(&record_json(&[first, step(2, 1, &[], &[])])).unwrap();
    let back = read_record(&text).unwrap();
    assert_eq!(back.len(), 2);
    let one = &back[0];
    assert_eq!((one.n, one.wall_ms, one.plain_ms, one.trace_bytes), (1, 3000, Some(2500), 1234));
    assert_eq!(one.reads.paths.len(), 1);
    assert_eq!(one.reads.names.iter().next().unwrap(), "rel/in");
    assert_eq!(one.reads.listed.iter().next().unwrap(), "dir");
    assert_eq!(one.reads.opened.len() + one.reads.stated.len(), 2);
    assert_eq!(one.calls("clock_time_get"), 7);
    assert!(one.reads_time_or_random());
    assert_eq!(one.writes.get("old.txt"), Some(&Change::Removed));
    assert_eq!(back[1].plain_ms, None);
    // another format is refused
    let wrong = text.replace("\"format\":1", "\"format\":9");
    assert!(read_record(&wrong).unwrap_err().contains("format"));
    assert!(read_record("[]").is_err());
}

#[test]
fn the_text_names_the_step_that_made_a_step_run_again() {
    let steps = vec![step(1, 10, &[], &[("tool", Change::Added)]), step(2, 6, &["tool"], &[])];
    let text = replay_text(&steps, &default_configs(steps.len()));
    assert!(text.contains("again: step 1 wrote tool"), "{text}");
    assert!(text.contains("2 steps, 16.0 s serial") || text.contains("2 steps, 16 s serial"), "{text}");
    let value = replay_json(&steps, &default_configs(2));
    assert_eq!(value["configs"][0]["again"], 1);
    assert_eq!(value["configs"][0]["steps"][1]["by"], 1);
}

#[test]
fn paths_that_look_like_secrets_are_found_and_source_files_that_talk_about_them_are_not() {
    for secret in [
        ".env",
        "app/.env.local",
        "home/.ssh/id_ed25519",
        "x/server.pem",
        "deploy/token.txt",
        "credentials.json",
        "config/secrets.toml",
        "a/api_key",
        "data/.aws/config",
        "ci/access_token",
        "x/.NPMRC",
    ] {
        assert!(looks_secret(secret), "{secret}");
    }
    for fine in ["src/secrets.rs", "src/token.rs", "Cargo.toml", "src/keyboard.rs", "target/debug/azci", "docs/passwords.md", "a/b.txt", ""] {
        assert!(!looks_secret(fine), "{fine}");
    }
}

#[test]
fn a_command_is_kept_as_its_program_and_its_file_and_no_other_word() {
    assert_eq!(label_of("bash docs_lock.3.sh"), "bash docs_lock.3.sh");
    assert_eq!(label_of("TOKEN=abc bash run.sh --flag value"), "bash run.sh");
    assert_eq!(label_of("curl -H 'Authorization: x' https://h"), "curl");
    assert_eq!(label_of("python3 -c 'print(1)'"), "python3");
    assert_eq!(label_of("echo $SECRET"), "echo");
    assert_eq!(label_of("bash id_rsa"), "step");
    assert_eq!(label_of(""), "step");
}

#[test]
fn the_record_holds_no_secret_name_no_word_of_the_command_and_says_how_many_it_left_out() {
    let mut one = step(1, 3, &["in.txt", ".env", "home/.ssh/id_rsa"], &[("out.txt", Change::Added), ("deploy/token.txt", Change::Added)]);
    one.command = "TOKEN=hunter2 bash build.sh --password hunter2".to_string();
    one.reads.opened.insert(".env".to_string());
    one.reads.names.insert("secrets/key.pem".to_string());
    let text = serde_json::to_string(&record_json(&[one])).unwrap();
    for word in ["hunter2", ".env", "id_rsa", "token.txt", "key.pem", "password"] {
        assert!(!text.contains(word), "{word} is in {text}");
    }
    assert!(text.contains("in.txt") && text.contains("out.txt") && text.contains("bash build.sh"));
    let back = &read_record(&text).unwrap()[0];
    assert_eq!((back.hidden_reads, back.hidden_writes), (3, 1));
    let said = replay_text(std::slice::from_ref(back), &default_configs(1));
    assert!(said.contains("4 paths that look like secrets are only counted"), "{said}");
}

#[test]
fn a_step_with_a_cut_trace_is_not_used_and_runs_alone() {
    let mut cut = step(2, 10, &["tool"], &[]);
    cut.cut = true;
    let steps = vec![step(1, 10, &[], &[]), cut, step(3, 10, &[], &[])];
    let plan = replay(&steps, rules(3, 3, false));
    assert_eq!(plan.placed[1].how, How::NoTrace);
    assert_eq!((plan.placed[1].start_ms, plan.placed[1].commit_ms), (10_000, 20_000));
    assert_eq!((plan.no_trace(), plan.once()), (1, 2));
    assert_eq!(plan.wall_ms, 20_000);
    // it is in the record, and the text says it
    let back = read_record(&serde_json::to_string(&record_json(&steps)).unwrap()).unwrap();
    assert!(back[1].cut && back[1].blind() && !back[0].blind());
    let text = replay_text(&back, &default_configs(3));
    assert!(text.contains("1 with a cut or missing trace"), "{text}");
    assert!(text.contains("alone: its trace is cut or missing"), "{text}");
    // a step with no trace line at all is the same
    let mut none = step(1, 5, &[], &[]);
    none.reads.lines = 0;
    assert!(none.blind());
}

#[test]
fn the_cost_of_the_trace_is_told_when_every_step_ran_both_ways() {
    let mut a = step(1, 10, &[], &[]);
    a.plain_ms = Some(8000);
    let mut b = step(2, 10, &[], &[]);
    assert_eq!(overhead(&[a.clone(), b.clone()]), None);
    b.plain_ms = Some(12_000);
    assert_eq!(overhead(&[a.clone(), b.clone()]), Some((20_000, 20_000)));
    a.trace_bytes = 5;
    let text = replay_text(&[a, b], &default_configs(2));
    assert!(text.contains("the trace costs:") && text.contains("+0.0 percent") && text.contains("5 bytes of trace"), "{text}");
}

#[test]
fn the_paths_of_a_cache_can_be_ignored_and_the_reruns_they_made_go_away() {
    let steps = vec![step(1, 10, &[], &[("scripts/__pycache__", Change::Added)]), step(2, 6, &["scripts/__pycache__"], &[])];
    assert_eq!(replay(&steps, rules(2, 2, false)).again(), 1);
    let (clean, dropped) = without(&steps, &["__pycache__".to_string()]);
    assert_eq!(dropped, 2);
    assert_eq!(replay(&clean, rules(2, 2, false)).again(), 0);
    assert_eq!(replay(&clean, rules(2, 2, false)).wall_ms, 10_000);
    // an empty word ignores nothing
    assert_eq!(without(&steps, &[String::new()]).1, 0);
}

#[test]
fn a_few_random_values_do_not_make_a_step_run_alone_when_the_rule_allows_them() {
    let mut seeded = step(2, 10, &[], &[]);
    seeded.reads.calls.insert("random_get".to_string(), 4);
    let steps = vec![step(1, 10, &[], &[]), seeded];
    let with = |over| replay(&steps, Rules { slots: 2, ahead: 2, random_over: over });
    assert_eq!(with(None).alone(), 0);
    assert_eq!(with(Some(0)).alone(), 1);
    assert_eq!(with(Some(8)).alone(), 0);
    assert_eq!(with(Some(0)).wall_ms, 20_000);
    assert_eq!(with(Some(8)).wall_ms, 10_000);
}

#[test]
fn steps_read_from_their_scripts_run_again_when_one_writes_what_another_reads_and_an_unknown_command_runs_alone() {
    let lines: Vec<String> = ["mkdir -p out && echo x > out/a.txt", "cat out/a.txt", "cat other.txt", "mytool a.txt"].iter().map(|s| s.to_string()).collect();
    let steps = static_steps(&lines, Path::new("/there-is-no-such-folder"), &[4000, 3000, 2000]);
    // the seconds come by place, and a step without an earlier time counts one second
    assert_eq!(steps.iter().map(|s| s.wall_ms).collect::<Vec<_>>(), vec![4000, 3000, 2000, 1000]);
    let plan = replay(&steps, rules(4, 4, false));
    assert_eq!(plan.placed[0].how, How::Once);
    assert_eq!(plan.placed[1].how, How::Again { path: "out/a.txt".to_string(), by: 1 });
    assert_eq!(plan.placed[2].how, How::Once);
    assert_eq!(plan.placed[3].how, How::NoTrace);
}

#[test]
fn the_reading_of_the_scripts_is_set_against_the_trace() {
    let read = vec![step(1, 10, &[], &[("x", Change::Added)]), step(2, 5, &["x"], &[]), step(3, 5, &["y"], &[])];
    let mut traced = read.clone();
    traced[2] = step(3, 5, &["x"], &[]);
    assert_eq!(compare_again(&read, &traced, rules(3, 3, false)), (vec![2], vec![], vec![3]));
    assert_eq!(compare_again(&traced, &read, rules(3, 3, false)), (vec![2], vec![3], vec![]));
}

#[test]
fn the_seconds_of_a_job_report_go_to_the_lines_by_the_number_in_the_name_of_the_script() {
    let report = json!({ "steps": [ { "n": 2, "ms": 500 }, { "n": 4, "ms": 90000 }, { "n": 7, "ms": 3 } ] });
    let lines: Vec<String> = ["bash x/job.2.sh", "bash x/job.4.sh", "bash x/other.9.sh", "echo no number"].iter().map(|s| s.to_string()).collect();
    assert_eq!(times_from_report(&lines, &report), vec![500, 90_000, 1000, 1000]);
}

#[test]
fn a_record_that_has_no_place_to_go_is_refused_before_the_first_step() {
    let at = crate::scratch::Scratch::for_test("trace-out");
    fs::write(at.join("steps.txt"), "echo hi\n").unwrap();
    fs::write(at.join("taken"), "a file of the person").unwrap();
    let store = Store { root: at.join("store") };
    let words: Vec<String> = ["record", at.join("steps.txt").to_str().unwrap(), "--out", at.join("taken").to_str().unwrap()].map(str::to_string).to_vec();
    let why = command(&store, &words).unwrap_err();
    assert!(why.starts_with("--out ") && why.contains("taken"), "{why}");
    assert!(!store.root.exists(), "no Wasmer was asked for and no job was made");
    assert_eq!(fs::read_to_string(at.join("taken")).unwrap(), "a file of the person");
}
