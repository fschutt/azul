use super::*;
use crate::scratch::Scratch;

/// A folder name under the target folder of the crate, which no test creates for the machine test.
fn scratch(name: &str) -> Scratch {
    Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-bench-{name}")))
}

fn prices() -> Prices {
    Prices::parse(BUILT_IN_PRICES).expect("the prices that come with AzCI")
}

fn job(name: &str, platform: &str, seconds: f64) -> E2eJob {
    E2eJob { name: name.to_string(), platform: platform.to_string(), runner: None, seconds }
}

fn run_of(jobs: Vec<E2eJob>, wall_seconds: f64) -> E2e {
    E2e { file: "run.json".to_string(), name: "e2e".to_string(), wall_seconds, jobs }
}

#[test]
fn the_model_of_the_processor_is_read() {
    let text = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD EPYC 9V45 96-Core Processor\n";
    assert_eq!(cpu_model(text).as_deref(), Some("AMD EPYC 9V45 96-Core Processor"));
    assert_eq!(cpu_model("processor : 0\n"), None);
    assert_eq!(cpu_model("model name :   \n"), None);
}

#[test]
fn cores_are_counted_once_for_their_threads() {
    let text = "processor : 0\nphysical id : 0\ncore id : 0\n\nprocessor : 1\nphysical id : 0\ncore id : 0\n\n\
                processor : 2\nphysical id : 0\ncore id : 1\n\nprocessor : 3\nphysical id : 1\ncore id : 0\n";
    assert_eq!(physical_cores(text), Some(3));
    assert_eq!(physical_cores("processor : 0\n"), None);
}

#[test]
fn the_median_is_the_middle_number() {
    let odd = Stats::of(&[3.0, 1.0, 2.0, 10.0, 7.0]).unwrap();
    assert_eq!((odd.median, odd.min, odd.max), (3.0, 1.0, 10.0));
    assert_eq!(odd.values, vec![3.0, 1.0, 2.0, 10.0, 7.0], "the numbers keep the order of the runs");
    let even = Stats::of(&[4.0, 1.0, 3.0, 2.0]).unwrap();
    assert_eq!(even.median, 2.5);
    let one = Stats::of(&[5.0]).unwrap();
    assert_eq!((one.median, one.min, one.max), (5.0, 5.0, 5.0));
}

#[test]
fn numbers_that_are_not_numbers_are_left_out() {
    let stats = Stats::of(&[1.0, f64::NAN, 3.0, f64::INFINITY]).unwrap();
    assert_eq!(stats.values, vec![1.0, 3.0]);
    assert_eq!(stats.median, 2.0);
    assert_eq!(Stats::of(&[]), None);
    assert_eq!(Stats::of(&[f64::NAN]), None);
}

#[test]
fn a_stat_becomes_json_with_its_runs() {
    let value = Stats::of(&[2.0, 1.0, 3.0]).unwrap().to_json("wall", "s");
    assert_eq!(value["name"], "wall");
    assert_eq!(value["unit"], "s");
    assert_eq!(value["runs"], 3);
    assert_eq!(value["median"], 2.0);
    assert_eq!(value["min"], 1.0);
    assert_eq!(value["max"], 3.0);
    assert_eq!(value["values"].as_array().map(Vec::len), Some(3));
}

#[test]
fn runs_are_capped_with_a_note() {
    assert_eq!(capped_runs(5).unwrap(), (5, None));
    assert_eq!(capped_runs(MOST_RUNS).unwrap(), (MOST_RUNS, None));
    let (runs, note) = capped_runs(100_000).unwrap();
    assert_eq!(runs, MOST_RUNS);
    assert!(note.unwrap().contains("capped"));
    assert!(capped_runs(0).is_err());
}

#[test]
fn a_result_file_says_where_it_ran() {
    let machine = json!({"cpu_model": "x", "cores_logical": 4});
    let stats = Stats::of(&[1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
    let value = result_file("time", "build", "r1", "abc", 1_000_000_000_000, machine, vec![stats.to_json("wall", "s")], vec![]);
    assert_eq!(value["format"], FORMAT);
    assert_eq!(value["suite"], "time");
    assert_eq!(value["run_id"], "r1");
    assert_eq!(value["commit"], "abc");
    assert_eq!(value["at"], "2001-09-09T01:46:40Z");
    assert_eq!(value["machine"]["cores_logical"], 4);
    assert_eq!(value["results"][0]["median"], 3.0);
    assert_eq!(value["results"][0]["runs"], 5);
}

#[test]
fn the_machine_is_described() {
    let kept = scratch("no-store-here");
    let store = crate::job::Store { root: kept.to_path_buf() };
    let value = machine(&store, "wasmer:cranelift");
    for key in ["cpu_model", "cores_logical", "cores_physical", "ram_mb", "kernel", "os", "arch", "wasmer", "engine"] {
        assert!(!value[key].is_null(), "{key}");
    }
    assert_eq!(value["engine"], "wasmer:cranelift");
    assert!(value["cores_logical"].as_u64().unwrap() >= 1);
    let wasmer = value["wasmer"].as_str().unwrap();
    assert!(wasmer.contains("7.") || wasmer.contains("AZCI_WASMER") || wasmer.contains("no Wasmer"), "{wasmer}");
}

#[test]
fn the_prices_that_come_with_azci_all_have_a_source_and_a_date() {
    let prices = prices();
    assert_eq!(prices.hours_per_month, 730.0);
    assert!(prices.servers.len() >= 8);
    for server in prices.servers.values() {
        assert!(server.source.starts_with("https://"), "{}", server.name);
        assert!(server.date.starts_with("2026-12-"), "{}", server.name);
        assert!(!server.currency.is_empty());
    }
    assert!(prices.github_source.starts_with("https://"));
    assert_eq!(prices.github_per_minute["linux_2core"], 0.006);
    assert_eq!(prices.github_per_minute["macos_standard"], 0.062);
    assert_eq!(prices.github_per_minute["linux_x64_64core"], 0.162);
    assert_eq!(prices.servers["AX102-1"].per_month, 257.30);
    assert_eq!(prices.servers["CCX43"].per_hour, 0.4423);
    assert_eq!(prices.servers["CAX41"].per_hour, 0.0657);
    assert!(!prices.plans.is_empty());
    assert!(!prices.break_even.is_empty());
}

#[test]
fn a_price_without_a_source_is_refused() {
    let text = BUILT_IN_PRICES.replacen("\"source\": \"https://www.hetzner.com/dedicated-rootserver/ax102/\",", "", 1);
    assert_ne!(text, BUILT_IN_PRICES);
    let why = Prices::parse(&text).unwrap_err();
    assert!(why.contains("AX102-1") && why.contains("source"), "{why}");
}

#[test]
fn prices_in_another_format_are_refused() {
    let text = BUILT_IN_PRICES.replacen("\"format\": 1", "\"format\": 2", 1);
    assert!(Prices::parse(&text).unwrap_err().contains("format"));
    assert!(Prices::parse("[]").is_err());
    assert!(Prices::parse("not json").is_err());
}

#[test]
fn a_plan_with_an_unknown_server_is_refused() {
    let text = BUILT_IN_PRICES.replacen("\"server\": \"CAX41\", \"servers\": 8", "\"server\": \"CAX99\", \"servers\": 8", 1);
    let why = Prices::parse(&text).unwrap_err();
    assert!(why.contains("CAX99"), "{why}");
}

#[test]
fn a_monthly_server_costs_its_month_over_730_hours() {
    let prices = prices();
    let ax102 = &prices.servers["AX102-1"];
    let per_hour = prices.per_hour_of(ax102);
    assert!((per_hour - 0.352).abs() < 0.001, "{per_hour}");
    assert_eq!(prices.per_hour_of(&prices.servers["CCX43"]), 0.4423);
}

#[test]
fn the_monthly_server_breaks_even_at_forty_percent() {
    let prices = prices();
    let pair = BreakEven { monthly: "AX102-1".to_string(), hourly: "CCX43".to_string() };
    let (monthly, equal, share) = break_even(&prices, &pair).unwrap();
    assert!((monthly - 0.352).abs() < 0.001, "{monthly}");
    // two CCX43 have the 32 threads of the AX102
    assert!((equal - 0.8846).abs() < 1e-9, "{equal}");
    assert!((share - 0.3985).abs() < 0.002, "{share}");
}

#[test]
fn the_break_even_needs_threads_and_the_right_kinds() {
    let prices = prices();
    let rented = BreakEven { monthly: "MAC-MINI-M4-RENTED".to_string(), hourly: "CCX43".to_string() };
    assert_eq!(break_even(&prices, &rented), None, "no thread count: no number");
    let unknown = BreakEven { monthly: "NOPE".to_string(), hourly: "CCX43".to_string() };
    assert_eq!(break_even(&prices, &unknown), None);
}

#[test]
fn a_pair_of_the_wrong_kinds_is_refused() {
    let text = BUILT_IN_PRICES.replacen("{ \"monthly\": \"AX102-1\", \"hourly\": \"CCX43\" }", "{ \"monthly\": \"CCX43\", \"hourly\": \"AX102-1\" }", 1);
    assert_ne!(text, BUILT_IN_PRICES);
    assert!(Prices::parse(&text).unwrap_err().contains("break_even"));
}

#[test]
fn jobs_are_billed_in_whole_minutes() {
    let run = run_of(vec![job("a", "linux", 61.0), job("b", "linux", 59.0), job("c", "linux", 60.0), job("d", "macos", 100.0), job("e", "windows", 1.0)], 100.0);
    assert_eq!(run.billed_minutes(), 2 + 1 + 1 + 2 + 1);
    assert!((run.job_minutes() - 281.0 / 60.0).abs() < 1e-9);
    let (lines, unpriced) = github_list(&prices(), &run);
    assert!(unpriced.is_empty());
    let by = |name: &str| lines.iter().find(|l| l.runner == name).cloned().unwrap();
    let linux = by("linux_2core");
    assert_eq!((linux.jobs, linux.billed_minutes), (3, 4));
    assert!((linux.cost - 0.024).abs() < 1e-9);
    let mac = by("macos_standard");
    assert_eq!((mac.jobs, mac.billed_minutes), (1, 2));
    assert!((mac.cost - 0.124).abs() < 1e-9);
    assert_eq!(by("windows_2core").billed_minutes, 1);
}

#[test]
fn a_job_names_its_runner_or_gets_the_one_of_its_platform() {
    let mut big = job("big", "linux", 600.0);
    big.runner = Some("linux_x64_16core".to_string());
    let mut odd = job("odd", "linux", 60.0);
    odd.runner = Some("linux_x64_999core".to_string());
    let (lines, unpriced) = github_list(&prices(), &run_of(vec![big, odd, job("plain", "plan9", 60.0)], 600.0));
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].runner, "linux_x64_16core");
    assert!((lines[0].cost - 10.0 * 0.042).abs() < 1e-9);
    assert_eq!(unpriced.len(), 2, "a runner without a price is not guessed: {unpriced:?}");
}

#[test]
fn hourly_servers_are_billed_in_whole_hours() {
    let prices = prices();
    let plan = Plan { name: "8xCAX41".to_string(), server: "CAX41".to_string(), servers: 8 };
    let (cost, hours, currency) = plan_cost(&prices, &plan, 0.2).unwrap();
    assert_eq!((hours, currency.as_str()), (1.0, "EUR"));
    assert!((cost - 8.0 * 0.0657).abs() < 1e-9, "{cost}");
    let (cost, hours, _) = plan_cost(&prices, &plan, 1.5).unwrap();
    assert_eq!(hours, 2.0);
    assert!((cost - 16.0 * 0.0657).abs() < 1e-9);
    let (_, hours, _) = plan_cost(&prices, &plan, 0.0).unwrap();
    assert_eq!(hours, 1.0, "an hour is the least that is billed");
}

#[test]
fn a_monthly_server_is_billed_for_its_share_of_the_month() {
    let prices = prices();
    let plan = Plan { name: "1xAX102-1".to_string(), server: "AX102-1".to_string(), servers: 1 };
    let (cost, hours, currency) = plan_cost(&prices, &plan, 0.5).unwrap();
    assert_eq!((hours, currency.as_str()), (0.5, "EUR"));
    assert!((cost - 0.5 * 257.30 / 730.0).abs() < 1e-9);
    assert_eq!(plan_cost(&prices, &Plan { name: "x".into(), server: "NOPE".into(), servers: 1 }, 1.0), None);
}

#[test]
fn the_planning_examples_come_out() {
    let prices = prices();
    let caxs = Plan { name: "8xCAX41".to_string(), server: "CAX41".to_string(), servers: 8 };
    let ccxs = Plan { name: "4xCCX43".to_string(), server: "CCX43".to_string(), servers: 4 };
    assert!((plan_cost(&prices, &caxs, 1.0).unwrap().0 - 0.5256).abs() < 1e-9);
    assert!((plan_cost(&prices, &ccxs, 1.0).unwrap().0 - 1.7692).abs() < 1e-9);
}

#[test]
fn a_result_of_the_suite_e2e_is_read() {
    let text = r#"{"format":1,"name":"rust.yml","wall_seconds":3660,"jobs":[
        {"name":"lib-linux","platform":"linux","seconds":995},
        {"name":"lib-macos-arm64","platform":"macos","seconds":1467,"runner":"macos_standard"}]}"#;
    let run = E2e::parse("run.json", text).unwrap();
    assert_eq!(run.name, "rust.yml");
    assert_eq!(run.wall_seconds, 3660.0);
    assert_eq!(run.jobs.len(), 2);
    assert_eq!(run.jobs[1].runner.as_deref(), Some("macos_standard"));
    assert_eq!(run.billed_minutes(), 17 + 25);
}

#[test]
fn without_a_wall_time_the_longest_job_is_the_wall_time() {
    let run = E2e::parse("run.json", r#"{"jobs":[{"name":"a","seconds":10},{"name":"b","seconds":30}]}"#).unwrap();
    assert_eq!(run.wall_seconds, 30.0);
    assert_eq!(run.jobs[0].platform, "linux");
}

#[test]
fn a_result_that_is_not_one_is_refused() {
    for text in [
        "{}",
        "[]",
        r#"{"format":2,"jobs":[]}"#,
        r#"{"jobs":[{"name":"a"}]}"#,
        r#"{"jobs":[{"seconds":1}]}"#,
        r#"{"jobs":[{"name":"a","seconds":-1}]}"#,
        "nonsense",
    ] {
        assert!(E2e::parse("run.json", text).is_err(), "{text}");
    }
}

#[test]
fn the_cost_report_has_the_numbers() {
    let prices = prices();
    let run = run_of(vec![job("a", "linux", 3000.0), job("b", "macos", 600.0)], 3200.0);
    let (text, value) = cost_report(&prices, &[run], None, None).unwrap();
    // 50 min of Linux at 0.006, 10 min of macOS at 0.062
    assert!((value["runs"][0]["github_list"]["total"].as_f64().unwrap() - (0.3 + 0.62)).abs() < 1e-9, "{text}");
    assert_eq!(value["runs"][0]["job_minutes"], 60.0);
    // 920 / 60 job-minutes x 1000
    let per_thousand = value["runs"][0]["github_list"]["per_1000_job_minutes"].as_f64().unwrap();
    assert!((per_thousand - 0.92 / 0.06).abs() < 1e-6, "{per_thousand}");
    assert!(text.contains("per 1000 job-minutes"), "{text}");
    assert!(text.contains("39.8 percent"), "{text}");
    assert_eq!(value["runs"][0]["plans"].as_array().map(Vec::len), Some(prices.plans.len()));
    assert!(value["sources"].as_array().unwrap().iter().all(|s| s["source"].as_str().is_some_and(|u| u.starts_with("https://"))));
    // currencies stay what they are
    let plans = value["runs"][0]["plans"].as_array().unwrap();
    assert!(plans.iter().all(|p| p["currency"] == "EUR"));
    assert_eq!(value["runs"][0]["github_list"]["currency"], "USD");
}

#[test]
fn one_plan_can_be_asked_for_with_its_hours() {
    let prices = prices();
    let run = run_of(vec![job("a", "linux", 600.0)], 600.0);
    let (_, value) = cost_report(&prices, &[run], Some("4xCCX43"), Some(2.5)).unwrap();
    let plans = value["runs"][0]["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0]["hours_billed"], 3.0);
    assert!((plans[0]["cost"].as_f64().unwrap() - 4.0 * 3.0 * 0.4423).abs() < 1e-9);
}

#[test]
fn an_unknown_plan_is_an_error_that_lists_the_known_ones() {
    let why = cost_report(&prices(), &[], Some("nope"), None).unwrap_err();
    assert!(why.contains("nope") && why.contains("8xCAX41"), "{why}");
}

#[test]
fn without_a_result_only_the_break_even_is_printed() {
    let (text, value) = cost_report(&prices(), &[], None, None).unwrap();
    assert!(text.starts_with("Monthly server against hourly servers"), "{text}");
    assert!(text.contains("AX102-1") && text.contains("CCX43"));
    assert_eq!(value["runs"].as_array().map(Vec::len), Some(0));
    assert!(value["break_even"].as_array().is_some_and(|b| !b.is_empty()));
}

#[test]
fn files_are_read_up_to_a_limit() {
    let dir = scratch(&format!("files-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let small = dir.join("small.json");
    fs::write(&small, "{}").unwrap();
    assert_eq!(read_limited(small.to_str().unwrap()).unwrap(), "{}");
    let large = dir.join("large.json");
    fs::write(&large, vec![b' '; LARGEST_FILE as usize + 1]).unwrap();
    assert!(read_limited(large.to_str().unwrap()).unwrap_err().contains("more than"));
    assert!(read_limited(dir.join("none.json").to_str().unwrap()).is_err());
    let _ = fs::remove_file(&small);
    let _ = fs::remove_file(&large);
    let _ = fs::remove_dir(&dir);
}

#[cfg(unix)]
#[test]
fn a_result_that_has_no_place_to_go_is_refused_before_the_first_run() {
    let at = Scratch::for_test("bench-out");
    fs::write(at.join("taken"), "a file of the person").unwrap();
    let ran = at.join("ran");
    for out in [at.to_path_buf(), at.join("taken/result.json")] {
        let words: Vec<String> = ["time", "--runs", "1", "--out", out.to_str().unwrap(), "--", "touch", ran.to_str().unwrap()].map(str::to_string).to_vec();
        let why = command(&crate::job::Store { root: at.join("store") }, &words).unwrap_err();
        assert!(why.starts_with("--out "), "{why}");
        assert!(!ran.exists(), "the command ran for a result that nobody gets");
    }
}
