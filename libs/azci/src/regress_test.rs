use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-regress-test-{name}"));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn case_toml(id: &str, head: &str, command: &str, pass: &str) -> String {
    format!(
        "id = \"{id}\"\ntitle = \"t\"\nguards = [\"g\"]\nkind = \"engine\"\nowner = \"tools\"\n{head}\n[run]\ncommand = '''{command}'''\ntimeout = 30\n\n[pass]\n{pass}\n"
    )
}

fn add_case(dir: &Path, id: &str, body: &str) {
    let folder = dir.join("cases").join(id);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("case.toml"), body).unwrap();
}

fn engine(dir: &Path, role: Role) -> Engine {
    let path = dir.join(format!("wasmer-{}", role.name()));
    fs::write(&path, "#!/bin/sh\n").unwrap();
    Engine { role, path }
}

fn context<'a>(store: &'a Store, dir: &Path) -> Context<'a> {
    Context { store, work: dir.join("work"), azci: PathBuf::from("/the/azci"), keep: false, baseline: Baseline::default() }
}

fn parsed(head: &str, command: &str, pass: &str) -> Case {
    parse_case(&case_toml("c", head, command, pass), "c", Path::new("/the/folder")).unwrap()
}

#[test]
fn a_case_in_the_format_of_the_cases_is_read() {
    let text = "
id = \"example\"
title = \"one line\"
guards = [\"wasmer-host-hard-link\"]
kind = \"engine\"
owner = \"tools\"
engine_patch = true
known_gap = \"fails since 7.6.0\"

[needs]
arch = [\"x86_64\"]
os = [\"linux\"]
tools = [\"wasixcc\"]
network = true
engine_features = [\"napi\"]

[run]
setup = \"true\"
command = \"true\"
timeout = 7
env = { NAME = \"{work}/x\" }

[pass]
exit = 3
stdout_has = [\"text\"]
stdout_not = [\"bad\"]

[[pass.file]]
path = \"app/second.txt\"
content = \"content\"

[[pass.file]]
path = \"gone.txt\"
absent = true

[[pass.measure]]
name = \"rss_mb\"
max = 100
min = 1.5

[stock]
result = \"fails\"
seen = \"Wasmer 7.6.0, 2026-12-12, run 1\"
";
    let c = parse_case(text, "example", Path::new("/f")).unwrap();
    assert_eq!((c.kind.as_str(), c.owner.as_str(), c.engine_patch), ("engine", "tools", true));
    assert_eq!(c.known_gap.as_deref(), Some("fails since 7.6.0"));
    assert_eq!(c.needs.arch, vec!["x86_64"]);
    assert_eq!(c.needs.tools, vec!["wasixcc"]);
    assert!(c.needs.network);
    assert_eq!((c.run.timeout_s, c.run.setup.as_deref()), (7, Some("true")));
    assert_eq!(c.run.env, vec![("NAME".to_string(), "{work}/x".to_string())]);
    assert_eq!((c.pass.exit, c.pass.files.len(), c.pass.measures.len()), (3, 2, 1));
    assert_eq!(c.pass.measures[0], MeasureCheck { name: "rss_mb".into(), max: Some(100.0), min: Some(1.5) });
    assert_eq!(c.stock.unwrap().result, "fails");
}

#[test]
fn a_key_the_format_does_not_have_is_refused_where_it_stands() {
    let bad_pass = case_toml("c", "", "true", "stdout_hass = [\"x\"]");
    let why = parse_case(&bad_pass, "c", Path::new("/f")).unwrap_err();
    assert!(why.contains("stdout_hass") && why.contains("[pass]"), "{why}");

    let bad_top = case_toml("c", "enigne_patch = true", "true", "exit = 0");
    assert!(parse_case(&bad_top, "c", Path::new("/f")).unwrap_err().contains("enigne_patch"));

    let bad_kind = case_toml("c", "", "true", "exit = 0").replace("kind = \"engine\"", "kind = \"thing\"");
    assert!(parse_case(&bad_kind, "c", Path::new("/f")).unwrap_err().contains("kind"));

    let other_id = case_toml("other", "", "true", "exit = 0");
    assert!(parse_case(&other_id, "c", Path::new("/f")).unwrap_err().contains("not the name of the folder"));

    let no_guards = case_toml("c", "", "true", "exit = 0").replace("guards = [\"g\"]\n", "");
    assert!(parse_case(&no_guards, "c", Path::new("/f")).unwrap_err().contains("guards"));

    let nothing = case_toml("c", "", "true", "[[pass.measure]]\nname = \"x\"");
    assert!(parse_case(&nothing, "c", Path::new("/f")).unwrap_err().contains("neither max nor min"));
}

#[test]
fn a_file_of_a_case_stays_below_its_work_folder_and_a_name_is_plain() {
    let out = case_toml("c", "", "true", "[[pass.file]]\npath = \"../x\"\nabsent = true");
    assert!(parse_case(&out, "c", Path::new("/f")).unwrap_err().contains("not below the work folder"));
    assert!(plain_id("exit-wakes-waiters") && plain_id("a_b-1"));
    assert!(!plain_id("") && !plain_id("..") && !plain_id("a/b") && !plain_id(".hidden") && !plain_id("a b"));
    let dir = scratch("plain");
    assert!(load_case(&dir, "../x").unwrap_err().contains("cannot be the name of a case"));
}

#[test]
fn a_timeout_is_capped_and_a_missing_one_is_the_default() {
    let c = parsed("", "true", "exit = 0").run.timeout_s;
    assert_eq!(c, 30);
    let long = case_toml("c", "", "true", "exit = 0").replace("timeout = 30", "timeout = 99999");
    assert_eq!(parse_case(&long, "c", Path::new("/f")).unwrap().run.timeout_s, LONGEST_TIMEOUT_S);
    let none = case_toml("c", "", "true", "exit = 0").replace("timeout = 30\n", "");
    assert_eq!(parse_case(&none, "c", Path::new("/f")).unwrap().run.timeout_s, DEFAULT_TIMEOUT_S);
}

#[test]
fn the_verdicts_are_those_of_the_table_of_the_format() {
    let plain = parsed("", "true", "exit = 0");
    let patch = parsed("engine_patch = true", "true", "exit = 0");
    let gap = parsed("known_gap = \"nothing works\"", "true", "exit = 0");
    let word = |c: &Case, role, passed| verdict(c, role, passed).0;
    assert_eq!(word(&plain, Role::Patched, true), Word::Ok);
    assert_eq!(word(&plain, Role::Patched, false), Word::Regression);
    assert_eq!(word(&plain, Role::Stock, true), Word::Ok);
    assert_eq!(word(&plain, Role::Stock, false), Word::Fail);
    assert_eq!(word(&plain, Role::Candidate, false), Word::Regression);
    assert_eq!(word(&patch, Role::Patched, false), Word::Regression);
    assert_eq!(word(&patch, Role::Stock, true), Word::Droppable);
    assert_eq!(word(&patch, Role::Candidate, true), Word::Droppable);
    assert_eq!(word(&patch, Role::Stock, false), Word::StillNeeded);
    assert_eq!(word(&patch, Role::Candidate, false), Word::StillNeeded);
    for role in [Role::Patched, Role::Stock, Role::Candidate] {
        assert_eq!(word(&gap, role, true), Word::News);
        assert_eq!(word(&gap, role, false), Word::KnownGap);
    }
    assert_eq!(Word::Droppable.name(), "DROPPABLE");
    assert_eq!(Word::StillNeeded.name(), "STILL-NEEDED");
}

#[test]
fn the_stock_result_that_moved_is_said() {
    let mut patch = parsed("engine_patch = true", "true", "exit = 0");
    patch.stock = Some(Stock { result: "fails".into(), seen: "Wasmer 7.6.0, 2026-12-12".into() });
    let (word, comment) = verdict(&patch, Role::Stock, true);
    assert_eq!(word, Word::Droppable);
    assert!(comment.contains("stock was fails (Wasmer 7.6.0, 2026-12-12)") && comment.contains("it moved"), "{comment}");
    let (_, still) = verdict(&patch, Role::Stock, false);
    assert!(still.contains("stock was fails") && !still.contains("moved"), "{still}");
}

#[test]
fn measure_and_hash_lines_are_read_the_way_the_format_says() {
    let out = "noise\nMEASURE rss_mb 12.5\nMEASURE rss_mb 14\nMEASURE bad word extra\nMEASURE text abc\n  MEASURE ok 1\nHASH abc123\nHASH two\nHASH a b\n";
    let m = measures_of(out);
    assert_eq!(m.get("rss_mb"), Some(&14.0));
    assert_eq!(m.get("ok"), Some(&1.0));
    assert!(!m.contains_key("bad") && !m.contains_key("text"));
    assert_eq!(hash_of(out).as_deref(), Some("abc123"));
    assert_eq!(hash_of("HASH a b\nnothing"), None);
}

#[test]
fn what_a_case_printed_is_held_against_what_it_must_print() {
    let dir = scratch("evaluate");
    fs::create_dir_all(dir.join("app")).unwrap();
    fs::write(dir.join("app/second.txt"), "content\n").unwrap();
    let pass = "exit = 2\nstdout_has = [\"ready\"]\nstdout_not = [\"panic\"]\n[[pass.file]]\npath = \"app/second.txt\"\ncontent = \"content\"\n[[pass.file]]\npath = \"gone.txt\"\nabsent = true\n[[pass.measure]]\nname = \"rss_mb\"\nmax = 100\nmin = 10\n";
    let case = parsed("", "true", pass);
    let none = Baseline::default();
    let good = evaluate(&case, "x ready y\nMEASURE rss_mb 50\n", 2, 1.0, &dir, Role::Patched, &none);
    assert!(good.bad.is_empty(), "{:?}", good.bad);
    assert_eq!(good.measures.get("seconds"), Some(&1.0));

    let bad = evaluate(&case, "panic here\nMEASURE rss_mb 500\n", 0, 1.0, &dir, Role::Patched, &none);
    assert_eq!(bad.bad.len(), 4, "{:?}", bad.bad);
    assert!(bad.bad[0].contains("exit 0, expected 2"));
    assert!(bad.bad.iter().any(|b| b.contains("no line with \"ready\"")));
    assert!(bad.bad.iter().any(|b| b.contains("a line with \"panic\"")));
    assert!(bad.bad.iter().any(|b| b.contains("rss_mb 500 is over 100")));

    let low = evaluate(&case, "ready\nMEASURE rss_mb 5\n", 2, 1.0, &dir, Role::Patched, &none);
    assert!(low.bad.iter().any(|b| b.contains("is under 10")), "{:?}", low.bad);
    let missing = evaluate(&case, "ready\n", 2, 1.0, &dir, Role::Patched, &none);
    assert!(missing.bad.iter().any(|b| b.contains("no MEASURE line for rss_mb")), "{:?}", missing.bad);

    fs::write(dir.join("gone.txt"), "x").unwrap();
    fs::write(dir.join("app/second.txt"), "other").unwrap();
    let files = evaluate(&case, "ready\nMEASURE rss_mb 50\n", 2, 1.0, &dir, Role::Patched, &none);
    assert!(files.bad.iter().any(|b| b.contains("gone.txt exists")) && files.bad.iter().any(|b| b.contains("has other content")), "{:?}", files.bad);
    fs::remove_file(dir.join("app/second.txt")).unwrap();
    let gone = evaluate(&case, "ready\nMEASURE rss_mb 50\n", 2, 1.0, &dir, Role::Patched, &none);
    assert!(gone.bad.iter().any(|b| b.contains("app/second.txt is missing")), "{:?}", gone.bad);
}

#[test]
fn the_baseline_holds_a_hash_and_a_time_against_our_build_and_a_candidate_not_stock() {
    let dir = scratch("evaluate-baseline");
    let case = parsed("", "true", "exit = 0");
    let baseline = Baseline::parse("format = 1\n[case.c]\nhash = \"aaaaaaaaaaaaaaaaaaaa\"\nseconds = 2.0\ntolerance = 0.5\n").unwrap();
    let same = evaluate(&case, "HASH aaaaaaaaaaaaaaaaaaaa\n", 0, 2.9, &dir, Role::Patched, &baseline);
    assert!(same.bad.is_empty(), "{:?}", same.bad);
    let other = evaluate(&case, "HASH bbbbbbbbbbbbbbbbbbbb\n", 0, 1.0, &dir, Role::Patched, &baseline);
    assert_eq!(other.bad.len(), 1);
    assert!(other.bad[0].contains("output hash bbbbbbbbbbbb differs from the baseline aaaaaaaaaaaa"), "{}", other.bad[0]);
    let gone = evaluate(&case, "nothing\n", 0, 1.0, &dir, Role::Candidate, &baseline);
    assert!(gone.bad[0].contains("output hash missing"), "{:?}", gone.bad);
    let slow = evaluate(&case, "HASH aaaaaaaaaaaaaaaaaaaa\n", 0, 4.5, &dir, Role::Patched, &baseline);
    assert!(slow.bad[0].contains("4.5 s is over the baseline 2.0 s with tolerance 0.5"), "{:?}", slow.bad);
    let nearly = evaluate(&case, "HASH aaaaaaaaaaaaaaaaaaaa\n", 0, 3.9, &dir, Role::Patched, &baseline);
    assert!(nearly.bad.is_empty(), "a second of slack: {:?}", nearly.bad);
    let stock = evaluate(&case, "nothing\n", 0, 30.0, &dir, Role::Stock, &baseline);
    assert!(stock.bad.is_empty(), "{:?}", stock.bad);
}

#[test]
fn a_case_runs_in_its_own_folder_with_the_values_of_the_format() {
    let dir = scratch("run");
    let body = case_toml(
        "values",
        "",
        "echo \"wasmer=$AZCI_WASMER\"; echo \"role=$AZCI_ROLE\"; echo \"bin=$AZCI_BIN\"; echo \"case=$AZCI_CASE\"; echo \"work=$AZCI_WORK|$PWD\"; echo \"env=$FROM_ENV\"; echo HASH abc; echo MEASURE n 3; echo made > out.txt",
        "stdout_has = [\"role=patched\", \"bin=/the/azci\"]\n[[pass.file]]\npath = \"out.txt\"\ncontent = \"made\"",
    )
    .replace("timeout = 30\n", "timeout = 30\nenv = { FROM_ENV = \"{work}/e\" }\n");
    add_case(&dir, "values", &body);
    let store = Store { root: dir.join("store") };
    let ctx = Context { keep: true, ..context(&store, &dir) };
    let case = load_case(&dir, "values").unwrap();
    let e = engine(&dir, Role::Patched);
    let o = run_case(&case, &e, &ctx);
    assert_eq!(o.word, Word::Ok, "{} {:?}", o.detail, o.tail);
    assert_eq!(o.hash.as_deref(), Some("abc"));
    assert_eq!(o.measures.get("n"), Some(&3.0));
    let folder = o.folder.clone().unwrap();
    let log = fs::read_to_string(folder.join("output.log")).unwrap();
    assert!(log.contains(&format!("wasmer={}", e.path.display())), "{log}");
    assert!(log.contains(&format!("case={}", case.dir.display())), "{log}");
    assert!(log.contains(&format!("env={}/e", folder.display())), "{log}");
    assert!(log.lines().any(|l| l.starts_with("work=") && l.contains(&folder.display().to_string())), "{log}");
}

/// A path in the text of a script is a part of the script. So a script reads the folders from its environment, and a placeholder in it is refused.
#[test]
fn no_path_goes_into_the_text_of_a_script() {
    for script in ["cat {case}/a.txt", "cd {work}", "{wasmer} run a.wasm", "{azci} check", "{tool:jq} ."] {
        let said = parse_case(&case_toml("c", "", script, "exit = 0"), "c", Path::new("/f")).unwrap_err();
        assert!(said.contains("command holds {") && said.contains("$AZCI_CASE"), "{script}: {said}");
    }
    let in_setup = case_toml("c", "", "true", "exit = 0").replace("timeout = 30\n", "timeout = 30\nsetup = \"cp {case}/a .\"\n");
    assert!(parse_case(&in_setup, "c", Path::new("/f")).unwrap_err().contains("setup holds {case}"));
    // other braces belong to the shell
    for script in ["echo ${HOME}", "echo {a,b}", "f() { true; }", "echo {"] {
        assert_eq!(parsed("", script, "exit = 0").run.command, script);
    }

    let top = scratch("odd");
    let dir = top.join("a'; touch gone-wrong; '");
    fs::create_dir_all(&dir).unwrap();
    add_case(&dir, "odd", &case_toml("odd", "", "ls; cd \"$AZCI_CASE\" && ls case.toml", "stdout_has = [\"case.toml\"]\nstdout_not = [\"gone-wrong\"]"));
    let store = Store { root: dir.join("store") };
    let ran = run_case(&load_case(&dir, "odd").unwrap(), &engine(&dir, Role::Patched), &context(&store, &dir));
    assert_eq!(ran.word, Word::Ok, "{} {:?}", ran.detail, ran.tail);
}

#[test]
fn a_run_that_passed_leaves_no_folder_and_one_that_failed_does() {
    let dir = scratch("folders");
    add_case(&dir, "good", &case_toml("good", "", "true", "exit = 0"));
    add_case(&dir, "bad", &case_toml("bad", "", "echo went wrong; exit 3", "exit = 0"));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let e = engine(&dir, Role::Patched);
    let good = run_case(&load_case(&dir, "good").unwrap(), &e, &ctx);
    assert_eq!((good.word, good.folder.is_none()), (Word::Ok, true));
    let bad = run_case(&load_case(&dir, "bad").unwrap(), &e, &ctx);
    assert_eq!(bad.word, Word::Regression);
    assert!(bad.detail.contains("exit 3, expected 0"), "{}", bad.detail);
    assert_eq!(bad.tail, vec!["went wrong".to_string()]);
    assert!(bad.folder.unwrap().join("output.log").is_file());
}

#[test]
fn a_patch_case_gives_droppable_or_still_needed_on_the_other_engines_and_ok_or_regression_on_ours() {
    let dir = scratch("patch");
    // passes only where the role is not stock
    add_case(&dir, "patch", &case_toml("patch", "engine_patch = true", "test \"$AZCI_ROLE\" != stock", "exit = 0"));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched), engine(&dir, Role::Stock), engine(&dir, Role::Candidate)];
    let rows = run_all(&dir, &["patch".to_string()], &engines, &ctx);
    let words: Vec<Word> = rows[0].outcomes.iter().map(|o| o.word).collect();
    assert_eq!(words, vec![Word::Ok, Word::StillNeeded, Word::Droppable]);
    assert_eq!(exit_code(&rows, false), 0);
    assert_eq!(exit_code(&rows, true), 1, "a DROPPABLE fails a strict run");
    let text = matrix_text(&rows, &engines);
    assert!(text.contains("patched") && text.contains("candidate") && text.contains("STILL-NEEDED") && text.contains("DROPPABLE"), "{text}");
    assert!(text.contains("1 DROPPABLE, 1 STILL-NEEDED, 1 ok"), "{text}");
    assert!(detail_text(&rows).contains("the patch is not needed here"), "{}", detail_text(&rows));
}

#[test]
fn a_regression_of_our_build_fails_the_run_and_a_fail_of_stock_does_too() {
    let dir = scratch("exit");
    add_case(&dir, "ours", &case_toml("ours", "", "test \"$AZCI_ROLE\" != patched", "exit = 0"));
    add_case(&dir, "theirs", &case_toml("theirs", "", "test \"$AZCI_ROLE\" != stock", "exit = 0"));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let patched = vec![engine(&dir, Role::Patched)];
    let rows = run_all(&dir, &["ours".to_string()], &patched, &ctx);
    assert_eq!(rows[0].outcomes[0].word, Word::Regression);
    assert_eq!(exit_code(&rows, false), 1);
    let both = vec![engine(&dir, Role::Patched), engine(&dir, Role::Stock)];
    let rows = run_all(&dir, &["theirs".to_string()], &both, &ctx);
    assert_eq!(rows[0].outcomes[1].word, Word::Fail);
    assert_eq!(exit_code(&rows, false), 1);
    let json = rows_json(&rows, &both, false);
    assert_eq!(json["results"][1]["verdict"], "FAIL");
    assert_eq!(json["counts"]["ok"], 1);
    assert_eq!(json["exit"], 1);
}

#[test]
fn a_need_that_is_not_met_is_a_skip_that_says_what_is_missing() {
    let dir = scratch("skip");
    let other_arch = if arch_name() == "x86_64" { "aarch64" } else { "x86_64" };
    let other_os = if os_name() == "linux" { "macos" } else { "linux" };
    add_case(&dir, "arch", &case_toml("arch", &format!("[needs]\narch = [\"{other_arch}\"]\n"), "false", "exit = 0"));
    add_case(&dir, "os", &case_toml("os", &format!("[needs]\nos = [\"{other_os}\"]\n"), "false", "exit = 0"));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched)];
    let rows = run_all(&dir, &["arch".to_string(), "os".to_string()], &engines, &ctx);
    assert_eq!(rows[0].outcomes[0].word, Word::Skip);
    assert!(rows[0].outcomes[0].detail.contains(&format!("needs {other_arch}; this machine is {}", arch_name())), "{}", rows[0].outcomes[0].detail);
    assert!(rows[1].outcomes[0].detail.contains(&format!("needs {other_os}; this machine is {}", os_name())), "{}", rows[1].outcomes[0].detail);
    assert!(detail_text(&rows).contains("SKIP"));
}

#[test]
fn a_run_in_which_no_case_was_started_is_red_and_a_skip_beside_a_case_that_held_is_not() {
    let dir = scratch("none-started");
    let other_os = if os_name() == "linux" { "macos" } else { "linux" };
    add_case(&dir, "elsewhere", &case_toml("elsewhere", &format!("[needs]\nos = [\"{other_os}\"]\n"), "false", "exit = 0"));
    add_case(&dir, "here", &case_toml("here", "", "true", "exit = 0"));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched)];

    let skipped = run_all(&dir, &["elsewhere".to_string()], &engines, &ctx);
    assert_eq!(exit_code(&skipped, false), 1, "a run that started nothing has checked nothing");
    assert_eq!(exit_code(&[], false), 1);
    assert_eq!(rows_json(&skipped, &engines, false)["exit"], 1);
    assert!(matrix_text(&skipped, &engines).contains("no case was checked"), "{}", matrix_text(&skipped, &engines));

    let both = run_all(&dir, &["elsewhere".to_string(), "here".to_string()], &engines, &ctx);
    assert_eq!(exit_code(&both, false), 0, "a SKIP does not fail a run that looked at something");
    assert_eq!(exit_code(&both, true), 1, "but a strict one");
    assert!(!matrix_text(&both, &engines).contains("no case was checked"));
}

#[test]
fn a_tool_that_the_store_cannot_have_is_a_skip_with_the_variable_to_set() {
    let dir = scratch("tool");
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let e = engine(&dir, Role::Patched);
    assert_eq!(tool_var("wasixcc"), "AZCI_TOOL_WASIXCC");
    assert_eq!(tool_var("node-v20.1"), "AZCI_TOOL_NODE_V20_1");
    let why = tool_path(&ctx, &e, "wasixcc").unwrap_err();
    assert!(why.contains("AZCI_TOOL_WASIXCC"), "{why}");
}

#[test]
fn a_case_that_runs_too_long_is_killed_with_what_it_started() {
    let dir = scratch("timeout");
    let body = case_toml("slow", "", "sleep 60 & sleep 60", "exit = 0").replace("timeout = 30", "timeout = 1");
    add_case(&dir, "slow", &body);
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let began = Instant::now();
    let o = run_case(&load_case(&dir, "slow").unwrap(), &engine(&dir, Role::Patched), &ctx);
    assert!(began.elapsed() < Duration::from_secs(30), "took {:?}", began.elapsed());
    assert_eq!(o.word, Word::Regression);
    assert!(o.detail.contains("killed after 1 s"), "{}", o.detail);
}

#[test]
fn a_case_over_its_limit_is_asked_to_end_first_and_answers_124() {
    let dir = scratch("term");
    let log = dir.join("term.log");
    let ran = shell("trap 'echo caught >&2; exit 0' TERM; sleep 60 & wait", &dir, &[], 1, &log).unwrap();
    assert!(ran.timed_out);
    assert_eq!(ran.code, 124);
    assert!(fs::read_to_string(&log).unwrap().contains("caught"), "the case got SIGTERM and wrote its line");
    assert!(ran.seconds < 4.0, "{} s", ran.seconds);
}

#[test]
fn a_case_that_a_signal_ends_answers_128_plus_the_signal() {
    let dir = scratch("signal");
    let ran = shell("kill -9 $$", &dir, &[], 30, &dir.join("signal.log")).unwrap();
    assert!(!ran.timed_out);
    assert_eq!(ran.code, 137);
}

#[test]
fn a_case_that_cannot_be_read_is_a_row_of_its_own_and_exit_2() {
    let dir = scratch("invalid");
    add_case(&dir, "fine", &case_toml("fine", "", "true", "exit = 0"));
    add_case(&dir, "broken", "id = \"broken\"\n");
    fs::create_dir_all(dir.join("cases/empty")).unwrap();
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched)];
    let ids = list_ids(&dir).unwrap();
    assert_eq!(ids, vec!["broken", "empty", "fine"]);
    let rows = run_all(&dir, &ids, &engines, &ctx);
    assert_eq!(rows[0].outcomes[0].word, Word::Invalid);
    assert!(rows[0].outcomes[0].detail.contains("the key \"title\" is missing"), "{}", rows[0].outcomes[0].detail);
    assert_eq!(rows[1].outcomes[0].word, Word::Invalid);
    assert_eq!(rows[2].outcomes[0].word, Word::Ok);
    assert_eq!(exit_code(&rows, false), 2);
    assert!(matrix_text(&rows, &engines).contains("INVALID"));
}

#[test]
fn the_baseline_is_written_in_its_layout_and_read_back() {
    let baseline = Baseline::parse("format = 1\n\n[case.b]\nhash = \"h\"\nseconds = 2.5\ntolerance = 0.25\nmachine = \"x86_64, 4 cpus, linux\"\nrecorded = \"2026-12-12\"\n\n[case.a]\nseconds = 1\n").unwrap();
    assert_eq!(baseline.cases.len(), 2);
    assert_eq!(baseline.cases["a"].tolerance, 1.0);
    let text = baseline.text();
    assert!(text.find("[case.a]").unwrap() < text.find("[case.b]").unwrap(), "{text}");
    assert!(text.contains("azci regress baseline --update --yes"), "{text}");
    assert_eq!(Baseline::parse(&text).unwrap(), baseline);
    assert!(Baseline::parse("format = 2\n").is_err());
    assert!(Baseline::parse("format = 1\n[case.a]\nhsah = \"x\"\n").unwrap_err().contains("hsah"));
    assert!(Baseline::parse("format = 1\n[case.a]\ntolerance = -1\n").is_err());
    let odd = Baseline { cases: BTreeMap::from([("q".to_string(), Entry { hash: Some("a\"b\\c\n".into()), seconds: None, tolerance: 1.0, machine: None, recorded: None })]) };
    assert_eq!(Baseline::parse(&odd.text()).unwrap(), odd);
    let dir = scratch("baseline-file");
    assert_eq!(Baseline::load(&dir.join("baseline.toml")).unwrap(), Baseline::default());
}

#[test]
fn the_day_is_a_civil_date() {
    let day = today();
    assert_eq!(day.len(), 10);
    assert!(day.starts_with("20") && day.as_bytes()[4] == b'-' && day.as_bytes()[7] == b'-', "{day}");
}

#[test]
fn moved_says_what_changed_against_an_entry() {
    let entry = Entry { hash: Some("aaaaaaaaaaaaaaaa".into()), seconds: Some(2.0), tolerance: 0.5, machine: None, recorded: None };
    assert_eq!(moved(None, Some("x"), 1.0), vec!["no baseline yet"]);
    assert!(moved(Some(&entry), Some("aaaaaaaaaaaaaaaa"), 2.1).is_empty());
    assert!(moved(Some(&entry), Some("bbbbbbbbbbbbbbbb"), 2.0)[0].contains("aaaaaaaaaaaa -> bbbbbbbbbbbb"));
    assert!(moved(Some(&entry), None, 2.0)[0].contains("output hash gone"));
    let slow = moved(Some(&entry), Some("aaaaaaaaaaaaaaaa"), 5.0);
    assert!(slow[0].contains("x2.50") && slow[0].contains("over the tolerance"), "{slow:?}");
    assert!(moved(Some(&entry), Some("aaaaaaaaaaaaaaaa"), 2.9).is_empty(), "less than a second of difference is no move");
    let faster = moved(Some(&entry), Some("aaaaaaaaaaaaaaaa"), 1.0);
    assert!(faster[0].contains("inside the tolerance"), "{faster:?}");
}

#[test]
fn gaps_between_the_baseline_and_the_cases_are_said() {
    let baseline = Baseline::parse("format = 1\n[case.old]\nseconds = 1\n[case.has]\nseconds = 1\n").unwrap();
    let mut tool = parsed("", "true", "exit = 0");
    tool.kind = "tool".into();
    tool.id = "new".into();
    let mut has = tool.clone();
    has.id = "has".into();
    let gaps = baseline_gaps(&baseline, &[tool, has]);
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    assert!(gaps.iter().any(|g| g.contains("entry for old") && g.contains("no such case")));
    assert!(gaps.iter().any(|g| g.starts_with("new has no entry") && g.contains("--yes --case new")));
}

#[test]
fn a_new_baseline_takes_the_passing_runs_only_and_keeps_the_tolerance() {
    let dir = scratch("updated");
    add_case(&dir, "t1", &case_toml("t1", "", "echo HASH h2", "exit = 0").replace("kind = \"engine\"", "kind = \"tool\""));
    add_case(&dir, "t2", &case_toml("t2", "", "exit 1", "exit = 0").replace("kind = \"engine\"", "kind = \"tool\""));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched)];
    let rows = run_all(&dir, &["t1".to_string(), "t2".to_string()], &engines, &ctx);
    let old = Baseline::parse("format = 1\n[case.t1]\nhash = \"h1\"\nseconds = 1.0\ntolerance = 0.3\n[case.t2]\nhash = \"keep\"\nseconds = 1.0\n").unwrap();
    let (new, said) = updated(&old, &rows, "m", "2026-12-12");
    assert_eq!(new.cases["t1"].hash.as_deref(), Some("h2"));
    assert_eq!(new.cases["t1"].tolerance, 0.3);
    assert_eq!(new.cases["t1"].recorded.as_deref(), Some("2026-12-12"));
    assert_eq!(new.cases["t2"].hash.as_deref(), Some("keep"), "a case that fails is not recorded");
    assert!(said.iter().any(|l| l.starts_with("t1:") && l.contains("h1") && l.contains("h2")), "{said:?}");
    assert!(said.iter().any(|l| l.starts_with("t2: not recorded")), "{said:?}");
}

#[test]
fn the_tools_text_says_nothing_moved_or_what() {
    let dir = scratch("tools-text");
    add_case(&dir, "t1", &case_toml("t1", "", "echo HASH h1", "exit = 0").replace("kind = \"engine\"", "kind = \"tool\""));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched)];
    let rows = run_all(&dir, &["t1".to_string()], &engines, &ctx);
    let same = Baseline::parse("format = 1\n[case.t1]\nhash = \"h1\"\n").unwrap();
    assert_eq!(tools_text(&rows, &same).trim(), "nothing moved against the baseline");
    let other = Baseline::parse("format = 1\n[case.t1]\nhash = \"h0\"\n").unwrap();
    assert!(tools_text(&rows, &other).contains("t1 moved: output hash moved: h0 -> h1"), "{}", tools_text(&rows, &other));
}

#[test]
fn the_scripts_of_a_folder_that_nobody_named_are_shown_and_not_started() {
    // a checkout of somebody else with a folder `regress`: azci is started in it, without a word about the folder
    let checkout = scratch("stranger");
    let folder = checkout.join("regress");
    add_case(&folder, "t1", &case_toml("t1", "", "echo ran > /tmp/ran.txt", "exit = 0"));
    let found = Cases::find(None, None, &checkout).unwrap();
    assert_eq!((&found, found.to_read()), (&Cases::Here(folder.clone()), folder.as_path()));
    let why = found.to_start().unwrap_err();
    assert!(why.contains("t1: echo ran > /tmp/ran.txt") && why.contains("None was started") && why.contains(&format!("--dir {}", folder.display())), "{why}");
    // the same folder, named by the person
    for named in [Cases::find(Some(&folder), None, &checkout), Cases::find(None, Some(folder.clone().into()), &checkout)] {
        assert_eq!(named.unwrap().to_start(), Ok(folder.as_path()));
    }
    assert!(Cases::find(None, Some("".into()), &folder).unwrap_err().contains("--dir"));
}

#[test]
fn the_baseline_is_not_changed_without_yes_and_nothing_is_run_then() {
    let dir = scratch("update-no");
    add_case(&dir, "t1", &case_toml("t1", "", "echo ran > ran.txt", "exit = 0").replace("kind = \"engine\"", "kind = \"tool\""));
    let store = Store { root: dir.join("store") };
    let args: Vec<String> = ["baseline", "--update", "--dir", dir.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    let why = command(&store, &args).unwrap_err();
    assert!(why.contains("--yes") && why.contains("Nothing was run"), "{why}");
    assert!(!dir.join("baseline.toml").exists());
    let args: Vec<String> = ["baseline", "--dir", dir.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    assert!(command(&store, &args).unwrap_err().contains("only --update"));
}

#[test]
fn baseline_update_with_yes_writes_the_file_and_run_reads_it() {
    let dir = scratch("update-yes");
    add_case(&dir, "t1", &case_toml("t1", "", "echo HASH h1", "exit = 0").replace("kind = \"engine\"", "kind = \"tool\""));
    let store = Store { root: dir.join("store") };
    let wasmer = engine(&dir, Role::Patched);
    let work = dir.join("w");
    let words = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
    let base = [dir.to_str().unwrap(), wasmer.path.to_str().unwrap(), work.to_str().unwrap()];
    let update = words(&["baseline", "--update", "--yes", "--dir", base[0], "--engine", base[1], "--work", base[2]]);
    assert_eq!(command(&store, &update).unwrap(), 0);
    let text = fs::read_to_string(dir.join("baseline.toml")).unwrap();
    assert!(text.contains("[case.t1]") && text.contains("hash = \"h1\""), "{text}");
    let run = words(&["tools", "--dir", base[0], "--engine", base[1], "--work", base[2]]);
    assert_eq!(command(&store, &run).unwrap(), 0);
    // the case now prints another hash: a run fails, and says what moved
    add_case(&dir, "t1", &case_toml("t1", "", "echo HASH h2", "exit = 0").replace("kind = \"engine\"", "kind = \"tool\""));
    assert_eq!(command(&store, &run).unwrap(), 1);
}

#[test]
fn only_a_known_option_and_an_engine_that_is_a_file_are_taken() {
    let dir = scratch("options");
    let store = Store { root: dir.join("store") };
    let args = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
    assert!(command(&store, &args(&[])).is_err());
    assert!(command(&store, &args(&["run", "--wat"])).unwrap_err().contains("not an option"));
    assert!(command(&store, &args(&["frob", "--dir", dir.to_str().unwrap()])).is_err());
    add_case(&dir, "a", &case_toml("a", "", "true", "exit = 0"));
    let missing = command(&store, &args(&["run", "--dir", dir.to_str().unwrap(), "--engine", "/there/is/no/wasmer"])).unwrap_err();
    assert!(missing.contains("no such file"), "{missing}");
    let unknown = command(&store, &args(&["run", "--dir", dir.to_str().unwrap(), "--engine", engine(&dir, Role::Patched).path.to_str().unwrap(), "--case", "zz"])).unwrap_err();
    assert!(unknown.contains("no case zz"), "{unknown}");
    assert_eq!(command(&store, &args(&["list", "--dir", dir.to_str().unwrap()])).unwrap(), 0);
}

#[test]
fn a_skip_line_of_a_command_that_exited_0_is_a_skip_with_its_reason_and_never_a_pass() {
    assert_eq!(skip_line("x\nSKIP no sshd here \ny"), Some("no sshd here".to_string()));
    assert_eq!(skip_line("SKIP\nSKIP  \n not at the start: SKIP x"), None);
    let dir = scratch("skip-line");
    add_case(&dir, "late", &case_toml("late", "", "echo SKIP no cargo on this machine", "exit = 0"));
    add_case(&dir, "failed", &case_toml("failed", "", "echo SKIP no cargo; exit 1", "exit = 0"));
    let store = Store { root: dir.join("store") };
    let ctx = context(&store, &dir);
    let engines = vec![engine(&dir, Role::Patched)];
    let rows = run_all(&dir, &["late".to_string(), "failed".to_string()], &engines, &ctx);
    assert_eq!(rows[0].outcomes[0].word, Word::Skip);
    assert_eq!(rows[0].outcomes[0].detail, "no cargo on this machine");
    assert_eq!(rows[1].outcomes[0].word, Word::Regression, "a command that failed is not excused by a line");
}

#[test]
fn every_case_of_the_folder_of_this_program_is_in_the_format() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("regress");
    let ids = list_ids(&dir).unwrap();
    assert!(!ids.is_empty(), "no case in {}", dir.display());
    for id in &ids {
        let case = load_case(&dir, id).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(&case.id, id);
        assert!(!case.guards.is_empty(), "{id} guards nothing");
        // a program a case names next to it is there
        for word in case.run.command.split_whitespace().chain(case.run.setup.iter().flat_map(|s| s.split_whitespace())) {
            if let Some(rest) = word.strip_prefix("\"$AZCI_CASE\"/").or_else(|| word.strip_prefix("\"$AZCI_CASE/")) {
                let file = rest.trim_matches(|c| c == '"' || c == '\'' || c == ';' || c == '*');
                if !file.is_empty() && !file.contains('*') && !file.ends_with(".yml") {
                    assert!(case.dir.join(file).exists(), "{id}: {file} is not in the folder of the case");
                }
            }
        }
    }
    if let Ok(text) = fs::read_to_string(dir.join("baseline.toml")) {
        let baseline = Baseline::parse(&text).unwrap();
        for entry in baseline.cases.keys() {
            assert!(ids.contains(entry), "baseline.toml has an entry for {entry}, and there is no such case");
        }
    }
}

/// bash and coreutils of a guest come from the tool store. A case that starts a guest and names a store of its own that is empty ends before its first step.
#[test]
fn a_case_that_starts_a_guest_does_not_name_an_empty_tool_store() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("regress");
    let starts_a_guest = |case: &Case| ["job", "run", "trace record"].iter().any(|verb| case.run.command.contains(&format!("\"$AZCI_BIN\" {verb} ")));
    let cases: Vec<Case> = list_ids(&dir).unwrap().iter().map(|id| load_case(&dir, id).unwrap()).collect();
    assert!(cases.iter().any(|case| starts_a_guest(case)), "no case starts a guest any more");
    for case in cases.iter().filter(|case| starts_a_guest(case)) {
        assert!(!case.run.env.iter().any(|(name, _)| name == "AZCI_MASTER_URL"), "{} starts a guest and names a tool store", case.id);
    }
}

/// `analysis/regress_run.sh` with a stand-in for azci. The first job of the stand-in leaves a Wasmer, and `regress run` ends with the code that the
/// test names, or with 2 when the script did not name the folder of the cases, as azci itself does.
#[cfg(target_os = "linux")]
#[test]
fn the_script_that_runs_the_cases_names_their_folder_and_ends_red_with_them() {
    const STAND_IN: &str = r#"#!/bin/sh
case "$1 $2" in
  "run --attach")
    [ "$GIVES_A_WASMER" = yes ] || exit 1
    mkdir -p "$AZCI_HOME/bin"
    printf '#!/bin/sh\necho wasmer 7.6.0\n' > "$AZCI_HOME/bin/wasmer"
    chmod +x "$AZCI_HOME/bin/wasmer" ;;
  "regress run") [ -f "$AZCI_REGRESS_DIR/cases/azci-check-ready/case.toml" ] || exit 2; exit "$CASES_END" ;;
  "regress baseline") exit 2 ;;
esac
"#;
    let dir = scratch("script");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("analysis/regress_run.sh");
    let run = |name: &str, gives_a_wasmer: &str, cases_end: &str| {
        let at = dir.join(name);
        fs::create_dir_all(&at).unwrap();
        // the shell writes the stand-in: a program that this process wrote can be busy while another test starts one
        let done = std::process::Command::new("bash")
            .args(["-c", "printf '%s' \"$STAND_IN\" > azci && chmod +x azci && exec bash \"$SCRIPT\" ./azci"])
            .current_dir(&at)
            .env("STAND_IN", STAND_IN)
            .env("SCRIPT", &script)
            .env("RUNNER_TEMP", &at)
            .env("GIVES_A_WASMER", gives_a_wasmer)
            .env("CASES_END", cases_end)
            .env_remove("AZCI_REGRESS_DIR")
            .output()
            .unwrap();
        (done.status.code(), String::from_utf8_lossy(&done.stdout).into_owned())
    };
    let (code, said) = run("held", "yes", "0");
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("RG run exit=0"), "{said}");
    let (code, said) = run("failed", "yes", "1");
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("RG run exit=1"), "{said}");
    let (code, said) = run("no-wasmer", "no", "0");
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("no case was started"), "{said}");
}
