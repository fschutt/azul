//! The report of a run, from made-up samples and events.

use super::*;

const BASE: u64 = 1_700_000_000_000;

fn sample(t: u64, cpu_ms: u64, rss_kb: u64) -> Sample {
    Sample {
        t_ms: BASE + t,
        wall_ms: t,
        cpu_user_ms: cpu_ms,
        rss_kb,
        rss_peak_kb: rss_kb,
        threads: 8,
        procs: 1,
        rd_bytes: t * 10,
        ..Sample::default()
    }
}

fn event(node: &str, job: u64, step: usize, n: u64, kind: Kind, t: i64, value: i64, program: &str) -> EventRow {
    EventRow {
        node: node.to_string(),
        job,
        step: Some(step),
        n,
        event: Event { t_ms: (BASE as i64 + t) as u64, kind, value, program: program.to_string() },
    }
}

/// Seconds 0 to 20 busy, 20 to 40 at one percent, 40 to 60 busy.
fn job_with_a_pause(data: &mut RunData, node: &str, job: u64, step: usize) {
    for i in 0..=60u64 {
        let cpu = match i {
            0..=20 => i * 1000,
            21..=40 => 20_000 + (i - 20) * 10,
            _ => 20_200 + (i - 40) * 1000,
        };
        data.samples.push(SampleRow { node: node.to_string(), job, step: Some(step), n: i + 1, sample: sample(i * 1000, cpu, 100_000 + i * 5000) });
    }
    data.events.push(event(node, job, step, 1, Kind::Start, 0, 0, "cargo"));
    data.events.push(event(node, job, step, 2, Kind::End, 60_000, 0, ""));
    data.events.push(event(node, job, step, 3, Kind::Exit, 60_000, 0, ""));
}

fn run() -> RunData {
    let mut data = RunData { run: "test-run".to_string(), ..RunData::default() };
    job_with_a_pause(&mut data, "n1", 7, 3);
    // what the machine that started the run knows of step 3: handed in, taken by n1, the tool sent
    data.events.push(event("-", 0, 3, 1, Kind::Queued, -3000, 0, ""));
    data.events.push(event("n1", 0, 3, 2, Kind::Chosen, -2500, 0, ""));
    data.events.push(event("n1", 0, 3, 3, Kind::ToolStart, -2400, 0, ""));
    data.events.push(event("n1", 0, 3, 4, Kind::ToolEnd, -400, 0, ""));
    // a lookup that took 18 s, the end of it at second 38
    data.events.push(event("n1", 7, 3, 4, Kind::CacheMiss, 38_000, 18_000, ""));
    // another step on another node, busy all the time
    for i in 0..=30u64 {
        data.samples.push(SampleRow { node: "n2".to_string(), job: 2, step: Some(1), n: i + 1, sample: sample(1000 + i * 1000, i * 1500, 50_000) });
    }
    data.events.push(event("n2", 2, 1, 1, Kind::Start, 1000, 0, "node"));
    data.events.push(event("n2", 2, 1, 2, Kind::End, 31_000, 0, ""));
    data
}

fn step_of<'a>(report: &'a Report, job: u64) -> &'a StepSummary {
    report.steps.iter().find(|s| s.job == job).unwrap()
}

#[test]
fn a_step_has_its_times_its_cpu_its_memory_and_its_waits() {
    let report = build(&run());
    assert_eq!(report.steps.len(), 2);
    let a = step_of(&report, 7);
    assert_eq!((a.node.as_str(), a.step, a.program.as_str()), ("n1", Some(3), "cargo"));
    assert_eq!((a.start_ms, a.end_ms, a.wall_ms), (BASE, BASE + 60_000, 60_000));
    assert_eq!(a.exit, Some(0));
    assert_eq!(a.cpu_ms, 40_200);
    // 40.2 s of CPU in 60 s
    assert!((a.cpu_pct.mean - 67.0).abs() < 0.1, "{}", a.cpu_pct.mean);
    assert!((a.cpu_pct.max - 100.0).abs() < 0.01 && (a.cpu_pct.min - 1.0).abs() < 0.01, "{:?}", a.cpu_pct);
    assert_eq!(a.rss_peak_kb, 400_000);
    assert_eq!(a.rss_kb.min, 100_000.0);
    assert_eq!((a.threads_max, a.procs_max, a.samples), (8, 1, 61));
    assert_eq!(a.queued_ms, Some(BASE - 3000));
    assert_eq!(a.wait(Class::Queue), 500);
    assert_eq!(a.wait(Class::Tool), 2000);
    assert_eq!(a.wait(Class::Cache), 18_000);
    assert_eq!(a.wait(Class::Needs), 0);
    // the pause is explained by the lookup, so it is no idle time
    assert_eq!(a.wait(Class::Idle), 0);
    let b = step_of(&report, 2);
    assert_eq!((b.node.as_str(), b.program.as_str(), b.wall_ms), ("n2", "node", 30_000));
    assert!((b.cpu_pct.mean - 150.0).abs() < 0.1, "{}", b.cpu_pct.mean);
    assert_eq!(b.wait(Class::Queue), 0);
    // the steps are in the order they began
    assert_eq!(report.steps[0].job, 7);
}

#[test]
fn a_pause_is_a_stretch_with_the_class_of_the_wait_that_covers_it() {
    let report = build(&run());
    assert_eq!(report.stretches.len(), 1);
    let stretch = &report.stretches[0];
    assert_eq!((stretch.node.as_str(), stretch.job, stretch.ms()), ("n1", 7, 20_000));
    assert_eq!((stretch.from_ms, stretch.to_ms), (BASE + 20_000, BASE + 40_000));
    assert!((stretch.cpu_pct - 1.0).abs() < 0.01);
    assert_eq!(stretch.class, Class::Cache);
}

#[test]
fn a_pause_that_nothing_explains_is_idle_time() {
    let mut data = RunData { run: "r".to_string(), ..RunData::default() };
    job_with_a_pause(&mut data, "n1", 7, 1);
    let report = build(&data);
    assert_eq!(report.stretches[0].class, Class::Idle);
    assert_eq!(step_of(&report, 7).wait(Class::Idle), 20_000);
}

#[test]
fn a_pause_of_ten_seconds_or_less_is_not_a_stretch() {
    let mut data = RunData { run: "r".to_string(), ..RunData::default() };
    for i in 0..=30u64 {
        // busy but for seconds 10 to 20
        let cpu = if i <= 10 { i * 1000 } else if i <= 20 { 10_000 + (i - 10) * 10 } else { 10_100 + (i - 20) * 1000 };
        data.samples.push(SampleRow { node: "n".to_string(), job: 1, step: None, n: i + 1, sample: sample(i * 1000, cpu, 1000) });
    }
    let report = build(&data);
    assert!(report.stretches.is_empty(), "{:?}", report.stretches);
    // a step without a place in the file of steps has none
    assert_eq!(report.steps[0].step, None);
}

#[test]
fn a_step_that_has_events_and_no_samples_is_still_there() {
    let data = RunData {
        run: "r".to_string(),
        samples: Vec::new(),
        events: vec![event("n", 4, 2, 1, Kind::Start, 0, 0, "make"), event("n", 4, 2, 2, Kind::End, 5000, 0, ""), event("n", 4, 2, 3, Kind::Exit, 5000, 2, "")],
    };
    let report = build(&data);
    let step = &report.steps[0];
    assert_eq!((step.wall_ms, step.exit, step.cpu_ms, step.samples), (5000, Some(2), 0, 0));
    assert_eq!(build(&RunData::default()).steps.len(), 0);
}

#[test]
fn the_text_names_the_steps_and_where_the_run_was_stuck() {
    let text = text(&build(&run()));
    assert!(text.starts_with("run test-run: 2 steps on 2 nodes"), "{text}");
    assert!(text.contains("cargo") && text.contains("n2"), "{text}");
    assert!(text.contains(&format!("20.0 s on n1, job {} (cargo), at +23.0 s", crate::job::label_of(7))), "{text}");
    assert!(text.contains("cache"), "{text}");
    assert!(text.contains("the sampler used"), "{text}");
}

#[test]
fn the_json_has_the_steps_the_stretches_and_the_waits() {
    let value = json(&build(&run()));
    assert_eq!(value["format"], 1);
    assert_eq!(value["steps"].as_array().unwrap().len(), 2);
    assert_eq!(value["steps"][0]["wait_ms"]["queue"], 500);
    assert_eq!(value["steps"][0]["exit"], 0);
    assert_eq!(value["stretches"][0]["class"], "cache");
    assert_eq!(value["waits_ms"]["tool"], 2000);
    assert_eq!(value["steps"][1]["wasm_kb_max"], Value::Null);
}

#[test]
fn the_html_is_one_small_file_that_loads_nothing() {
    let data = run();
    let page = html(&build(&data), &data);
    assert!(page.starts_with("<!doctype html>") && page.contains("<svg") && page.contains("</html>"));
    assert!(page.contains(&format!("step 3 job {} cargo", crate::job::label_of(7))), "{page}");
    for outside in ["<script", "src=", "href=", "url(", "@import", "http://www.w3.org/2000/svg\" width"] {
        // the one address in the page is the name of the picture's format
        if outside.starts_with("http") {
            assert_eq!(page.matches("http").count(), 1);
        } else {
            assert!(!page.contains(outside), "{outside}");
        }
    }
    assert!(page.len() < 40_000, "{} bytes", page.len());
}

#[test]
fn the_html_stays_small_for_many_steps_and_many_samples() {
    let mut data = RunData { run: "big".to_string(), ..RunData::default() };
    for job in 1..=40u64 {
        for i in 0..=3600u64 {
            data.samples.push(SampleRow { node: format!("n{}", job % 4), job, step: Some(job as usize), n: i + 1, sample: sample(i * 1000, i * 900 + (i % 7) * 40, 100_000 + (i % 50) * 100) });
        }
    }
    let report = build(&data);
    let page = html(&report, &data);
    assert_eq!(report.steps.len(), 40);
    // 40 steps with 3600 samples each: 144,000 samples, but at most 150 points in each area of a lane
    assert!(page.len() < 600_000, "{} bytes", page.len());
}

#[test]
fn text_in_a_page_cannot_make_markup() {
    let mut data = run();
    data.events[0].event.program = "<b>x</b>".to_string();
    data.samples[0].node = "n1".to_string();
    let report = build(&data);
    let page = html(&report, &data);
    assert!(!page.contains("<b>x</b>"));
}

#[test]
fn the_peak_of_a_step_is_told_in_mebibytes_and_gibibytes() {
    assert_eq!(memory(512 * 1024), "512 MiB");
    assert_eq!(memory(1_572_864), "1.5 GiB");
}
