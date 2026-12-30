use std::process::Command;

use super::*;
use crate::scratch::{Held, Scratch};
use crate::clock::now_ms;

fn scratch(name: &str) -> Scratch {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("remote-{name}-{}-{}", std::process::id(), now_ms()));
    fs::create_dir_all(&root).unwrap();
    Scratch::new(root)
}

fn job_in(name: &str) -> Held<Job> {
    let root = scratch(name);
    let job = Store { root: root.to_path_buf() }.create(&Spec { command: "echo hi".to_string(), ..Spec::default() }).unwrap();
    Held::new(job, root)
}

#[test]
fn a_record_keeps_its_words_on_one_line_each() {
    let record = Record { node: "box".to_string(), next: Some("other".to_string()), job: Some("abc-defg-hij".to_string()), log_from: 71, out: Some("dist/out dir".to_string()), note: "box does not answer\nand more".to_string(), late: Some(Late::Stopped { at_ms: 7 }) };
    let text = record.to_text();
    assert_eq!(text.lines().count(), 7, "{text}");
    let back = Record::parse(&text).unwrap();
    assert_eq!((back.node.as_str(), back.next.as_deref(), back.job.as_deref(), back.out.as_deref()), ("box", Some("other"), Some("abc-defg-hij"), Some("dist/out dir")));
    assert_eq!((back.note.as_str(), back.late, back.log_from), ("box does not answer and more", record.late, 71));
    // the files of the job go into this folder, so its name stays as it is
    let folder = "dist/Bilder\u{a0}2026/\u{1f469}\u{200d}\u{1f4bb}";
    let kept = Record { node: "box".to_string(), out: Some(folder.to_string()), ..Record::default() };
    assert_eq!(Record::parse(&kept.to_text()).unwrap().out.as_deref(), Some(folder));
    // a job that was not started on the box has no code, and the record needs no other word
    let bare = Record::parse("node=box\n").unwrap();
    assert_eq!((bare.job, bare.out, bare.note.as_str()), (None, None, ""));
    assert_eq!(Record::parse("job=abc\n"), None, "a record names its node");
    assert_eq!(Record::parse("node=box\njob=\nother=1\n").unwrap().job, None);
}

/// What a box says of a job that had ended here without it: the words come back as they were written, and an unknown one is not taken for a pass.
#[test]
fn what_a_box_says_too_late_is_kept_and_an_unknown_word_is_not_known() {
    let all = [
        Late::Ended { status: Status::Passed, exit: Some(0), at_ms: 5 },
        Late::Ended { status: Status::Cancelled, exit: None, at_ms: 5 },
        Late::Stopped { at_ms: 5 },
        Late::NotKnown { at_ms: 5 },
    ];
    for late in all {
        let back = Record::parse(&Record { node: "box".to_string(), late: Some(late), ..Record::default() }.to_text()).unwrap();
        assert_eq!(back.late, Some(late));
        assert!(late.line("box").starts_with("late: box answered again at 1970-01-01T00:00:00Z: ") && late.line("box").ends_with("stays as it is"), "{}", late.line("box"));
    }
    assert_eq!(Late::parse("ended 5 great 0"), Some(Late::NotKnown { at_ms: 5 }));
    assert_eq!(Late::parse("came-back 5"), Some(Late::NotKnown { at_ms: 5 }));
}

#[test]
fn a_record_is_written_whole_and_read_back_with_the_node_of_the_job() {
    let job = job_in("write");
    assert_eq!(node_of(&job), None, "a job of this machine has no record");
    write(&job, &Record { node: "box".to_string(), ..Record::default() }).unwrap();
    assert_eq!(node_of(&job).as_deref(), Some("box"));
    write(&job, &Record { node: "box".to_string(), job: Some("x-1".to_string()), ..Record::default() }).unwrap();
    assert_eq!(read(&job).unwrap().job.as_deref(), Some("x-1"));
    let files: Vec<String> = fs::read_dir(&job.dir).unwrap().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.starts_with("remote")).collect();
    assert_eq!(files, vec!["remote".to_string()], "no half-written part is left: {files:?}");
}

#[test]
fn the_files_that_were_sent_are_listed_in_the_job_folder() {
    let job = job_in("sent");
    assert!(sent(&job).is_empty());
    fs::write(job.dir.join("sent"), "a.txt\0dir/b c.txt\0").unwrap();
    assert_eq!(sent(&job), vec!["a.txt".to_string(), "dir/b c.txt".to_string()]);
}

#[test]
fn a_job_for_a_member_is_a_copy_of_the_checkout_with_its_list_and_its_record() {
    let checkout = scratch("checkout");
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&checkout).args(args).status().unwrap().success(), "git {args:?}");
    git(&["init", "--quiet"]);
    fs::create_dir_all(checkout.join("src")).unwrap();
    fs::write(checkout.join("a.txt"), "one").unwrap();
    fs::write(checkout.join("src/b.txt"), "two").unwrap();
    fs::write(checkout.join("untracked.txt"), "three").unwrap();
    git(&["add", "a.txt", "src/b.txt"]);
    let kept = scratch("prepare");
    let store = Store { root: kept.to_path_buf() };
    let out = scratch("prepare-out");
    let job = prepare(&store, Goes { node: "box", next: Some("other") }, &Spec { command: "make".to_string(), ..Spec::default() }, Some(&out), &checkout).unwrap();
    assert_eq!(fs::read_to_string(job.work().join("src/b.txt")).unwrap(), "two");
    assert!(!job.work().join("untracked.txt").exists(), "the files git knows, as for any job");
    assert_eq!(sent(&job), vec!["a.txt".to_string(), "src/b.txt".to_string()]);
    let record = read(&job).unwrap();
    assert_eq!((record.node.as_str(), record.next.as_deref(), record.job, record.out), ("box", Some("other"), None, Some(out.display().to_string())));
    assert_eq!(job.state().status, Status::Preparing);
}

#[test]
fn only_a_job_whose_follower_ended_with_no_answer_needs_a_new_one() {
    let job = job_in("needs");
    let stale = || fs::write(job.dir.join("alive"), (now_ms() - 60_000).to_string()).unwrap();
    // a job of this machine
    stale();
    assert!(!needs_follower(&job));
    // no code on the box yet: there is nothing to ask for
    write(&job, &Record { node: "box".to_string(), ..Record::default() }).unwrap();
    job.write_state(&State::new(Status::Preparing)).unwrap();
    assert!(!needs_follower(&job));
    write(&job, &Record { node: "box".to_string(), job: Some("job-0".to_string()), ..Record::default() }).unwrap();
    // a follower that is there
    job.write_state(&State::new(Status::Running)).unwrap();
    job.beat();
    assert!(!needs_follower(&job));
    // a follower that is gone: the job reads as lost, and has no end written
    stale();
    assert_eq!(job.state().status, Status::Lost);
    assert!(needs_follower(&job));
    // an end that was written is the end, also when it is `lost` (the box said so)
    job.write_state(&State::new(Status::Lost)).unwrap();
    assert!(!needs_follower(&job));
    job.write_state(&State::new(Status::Failed)).unwrap();
    assert!(!needs_follower(&job));
}
