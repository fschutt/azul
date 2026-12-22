use std::fs;

use super::*;
use crate::scratch::Scratch;

fn line<'a>(verdict: Verdict, secrets: &'a [String]) -> Line<'a> {
    Line { step: 2, label: "send\nit", host: "a.example", method: "GET", path: "/x", status: 200, secrets, verdict }
}

#[test]
fn a_line_says_who_went_where_and_old_days_are_forgotten() {
    let store = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-log-{}", std::process::id())));
    let folder = folder(&store);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("2020-01-01.jsonl"), "{}\n").unwrap();
    fs::write(folder.join("notes.txt"), "mine").unwrap();
    let log = Log::open(&store, json!({"repository": "github.com/acme/site", "job": "build"})).unwrap();
    assert!(!folder.join("2020-01-01.jsonl").exists() && folder.join("notes.txt").exists());
    let secrets = ["NPM_TOKEN".to_string()];
    log.write(&line(Verdict::Sent, &secrets)).unwrap();
    log.write(&line(Verdict::Stopped, &[])).unwrap();
    let text = fs::read_to_string(folder.join(file_of(day_of(crate::clock::now_ms())))).unwrap();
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
