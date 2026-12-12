use super::*;

fn facts(codes: &[(usize, i32)], tests: Option<(u64, u64, u64)>, artifacts: &[(&str, &[&str])]) -> JobFacts {
    JobFacts {
        exit_codes: codes.iter().copied().collect(),
        tests: tests.map(|(passed, failed, skipped)| TestCounts { passed, failed, skipped }),
        artifacts: artifacts.iter().map(|(n, f)| (n.to_string(), f.iter().map(|s| s.to_string()).collect())).collect(),
        footprint: None,
    }
}

#[test]
fn two_sides_that_agree_have_no_difference() {
    let a = facts(&[(0, 0), (1, 0)], Some((10, 0, 1)), &[("dist", &["a.zip", "b.zip"])]);
    assert!(diff(&a, &a.clone()).is_empty());
}

#[test]
fn an_exit_code_a_test_count_and_a_file_each_show() {
    let github = facts(&[(0, 0), (1, 0), (2, 0)], Some((10, 0, 1)), &[("dist", &["a.zip", "b.zip"]), ("docs", &["x.html"])]);
    let azci = facts(&[(0, 0), (1, 1)], Some((9, 1, 1)), &[("dist", &["a.zip", "c.zip"]), ("extra", &["y"])]);
    let diffs = diff(&github, &azci);
    assert!(diffs.contains(&Diff::ExitCode { step: 1, github: Some(0), azci: Some(1) }));
    assert!(diffs.contains(&Diff::ExitCode { step: 2, github: Some(0), azci: None }), "a step that did not run on one side");
    assert!(diffs.contains(&Diff::Tests { github: TestCounts { passed: 10, failed: 0, skipped: 1 }, azci: TestCounts { passed: 9, failed: 1, skipped: 1 } }));
    assert!(diffs.contains(&Diff::ArtifactFile { artifact: "dist".to_string(), file: "b.zip".to_string(), on: Side::GitHub }));
    assert!(diffs.contains(&Diff::ArtifactFile { artifact: "dist".to_string(), file: "c.zip".to_string(), on: Side::AzCI }));
    assert!(diffs.contains(&Diff::ArtifactMissing { artifact: "docs".to_string(), on: Side::GitHub }));
    assert!(diffs.contains(&Diff::ArtifactMissing { artifact: "extra".to_string(), on: Side::AzCI }));
    assert_eq!(diffs.len(), 7);
}

#[test]
fn the_footprint_is_kept_and_is_no_difference() {
    let mut github = facts(&[(0, 0)], None, &[]);
    let mut azci = github.clone();
    github.footprint = Some(Footprint { wall_s: 100.0, cpu_s: 300.0, rss_peak_kb: 1000, disk_bytes: 5 });
    azci.footprint = Some(Footprint { wall_s: 150.0, cpu_s: 310.0, rss_peak_kb: 2000, disk_bytes: 5 });
    let job = JobCompare::new("build", github, azci, Vec::new());
    assert!(job.agrees());
    let value = Compare { commit: "abc".into(), workflow: "rust.yml".into(), github_run: "1".into(), azci_run: "r2".into(), jobs: vec![job] }.json();
    assert_eq!(value["jobs"][0]["github"]["footprint"]["wall_s"], 100.0);
    assert_eq!(value["jobs"][0]["azci"]["footprint"]["rss_peak_kb"], 2000);
}

#[test]
fn a_difference_points_at_the_workarounds_of_its_step() {
    let github = facts(&[(0, 0), (1, 0)], Some((10, 0, 0)), &[]);
    let azci = facts(&[(0, 0), (1, 1)], Some((9, 0, 0)), &[]);
    let used = vec![(0, "apt-from-store".to_string(), "same".to_string()), (1, "rustc-wrapper-cache".to_string(), "same".to_string()), (1, "x-approx".to_string(), "approximate".to_string())];
    let job = JobCompare::new("lint", github, azci, used);
    assert!(!job.agrees());
    let exit = job.diffs.iter().find(|d| d.step() == Some(1)).unwrap();
    assert_eq!(job.blame(exit), ["rustc-wrapper-cache", "x-approx"]);
    let tests = job.diffs.iter().find(|d| matches!(d, Diff::Tests { .. })).unwrap();
    assert_eq!(job.blame(tests), ["apt-from-store", "rustc-wrapper-cache", "x-approx"], "a difference of the job blames all of them");
}

#[test]
fn the_record_is_json_with_a_format_and_a_text() {
    let ok = JobCompare::new("a", facts(&[(0, 0)], None, &[]), facts(&[(0, 0)], None, &[]), Vec::new());
    let bad = JobCompare::new("b", facts(&[(0, 0)], None, &[]), facts(&[(0, 2)], None, &[]), vec![(0, "w".to_string(), "same".to_string())]);
    let record = Compare { commit: "abc".into(), workflow: "rust.yml".into(), github_run: "48315972528".into(), azci_run: "r1".into(), jobs: vec![ok, bad] };
    let value = record.json();
    assert_eq!(Compare::format_of(&value), Ok(FORMAT));
    assert_eq!(value["agree"], false);
    assert_eq!(value["jobs"][1]["diffs"][0]["kind"], "exit_code");
    assert_eq!(value["jobs"][1]["diffs"][0]["blame"][0], "w");
    let text = record.text();
    assert!(text.contains("1 of 2 jobs agree"), "{text}");
    assert!(text.contains("step 1: exit code github 0, azci 2 (workarounds: w)"), "{text}");
    assert!(Compare::format_of(&json!({"format": 9})).is_err() && Compare::format_of(&json!({})).is_err());
}
