use std::fs;

use super::*;
use crate::{azci_json::tests::build, scratch::Scratch};

fn line<'a>(verdict: Verdict, secrets: &'a [String]) -> Line<'a> {
    Line { step: 2, label: "send\nit", host: "a.example", method: "GET", path: "/x", status: 200, secrets, verdict, why: if verdict == Verdict::Refused { crate::door::NOT_OPEN } else { "" } }
}

#[test]
fn a_line_says_who_went_where_and_old_days_are_forgotten() {
    let store = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-log-{}", std::process::id())));
    let folder = folder(&store);
    fs::create_dir_all(&folder).unwrap();
    // 14 November 2023; the oldest day that is kept is 90 days before it, 16 August
    let now = 1_700_000_000_000;
    fs::write(folder.join("2023-08-15.jsonl"), "{}\n").unwrap();
    fs::write(folder.join("2023-08-16.jsonl"), "{}\n").unwrap();
    fs::write(folder.join("notes.txt"), "mine").unwrap();
    let log = Log::open_at(&store, json!({"repository": "github.com/acme/site", "job": "build"}), now).unwrap();
    assert!(!folder.join("2023-08-15.jsonl").exists() && folder.join("2023-08-16.jsonl").exists() && folder.join("notes.txt").exists());
    let secrets = ["NPM_TOKEN".to_string()];
    log.write_at(&line(Verdict::Sent, &secrets), now).unwrap();
    log.write_at(&line(Verdict::Stopped, &[]), now).unwrap();
    let text = fs::read_to_string(folder.join("2023-11-14.jsonl")).unwrap();
    let lines: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!((&lines[0]["repository"], &lines[0]["job"], &lines[0]["label"], &lines[0]["secrets"], &lines[0]["verdict"]), (&json!("github.com/acme/site"), &json!("build"), &json!("send?it"), &json!(["NPM_TOKEN"]), &json!("sent")));
    assert_eq!(lines[1]["verdict"], "stopped");
}

#[test]
fn a_job_does_not_fill_the_disk_and_does_not_hide_a_secret_behind_many_requests() {
    let store = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-log-many-{}", std::process::id())));
    let log = Log::open(&store, json!({})).unwrap();
    let size = || fs::read_dir(folder(&store)).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum::<u64>();
    log.write(&line(Verdict::Sent, &[])).unwrap();
    *log.written.lock().unwrap() = MOST_BAD_LINES;
    let before = size();
    log.write(&line(Verdict::Sent, &[])).unwrap();
    log.write(&line(Verdict::Refused, &[])).unwrap();
    assert_eq!(size(), before);
    let secrets = ["NPM_TOKEN".to_string()];
    log.write(&line(Verdict::Sent, &secrets)).unwrap();
    assert!(size() > before);
    *log.written.lock().unwrap() = 10 * MOST_BAD_LINES;
    assert!(log.write(&line(Verdict::Sent, &secrets)).is_err());
}

#[test]
fn the_end_of_a_run_names_the_hosts_that_its_doors_refused() {
    let store = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-log-refused-{}", std::process::id())));
    let began = crate::clock::now_ms();
    for run in ["aaa-bbbb-ccc", "ddd-eeee-fff"] {
        let log = Log::open(&store, json!({"run": run, "job": "build", "entry": build().entry()})).unwrap();
        for verdict in [Verdict::Refused, Verdict::Refused, Verdict::Sent] {
            log.write(&line(verdict, &[])).unwrap();
        }
    }
    let found = refused(&store, "aaa-bbbb-ccc", began);
    assert_eq!(found.len(), 1);
    let one = found.first().unwrap();
    assert!(one.told().starts_with(&format!("closed: {} for build, step {}", one.host, one.step)) && one.told().ends_with(&format!("It opens with \"{}\" in azci.json at network.jobs, \"ci.yml\", \"build\"", one.host)), "{}", one.told());
    assert!(refused(&store, "xxx-xxxx-xxx", began).is_empty());
}
