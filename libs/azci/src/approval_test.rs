use super::*;
use crate::{
    azci_json::tests::{build, rules},
    branches::tests::{json, Bed},
};

fn approved(bed: &Bed, commit: &str) -> Approval {
    Approval::of("github.com/acme/site", "main", commit, bed.branches().text_at(commit).unwrap().as_deref()).unwrap()
}

fn file(hosts: &[&str]) -> File {
    azci_json::read(&json(hosts)).unwrap()
}

fn hosts(asks: &BTreeSet<Ask>) -> Vec<&str> {
    asks.iter().map(|ask| if let Ask::Allow { host, .. } = ask { host.as_str() } else { "another line" }).collect()
}

#[test]
fn what_main_closed_counts_at_once_and_what_it_opens_waits() {
    let bed = Bed::new("count");
    let first = bed.commit(Some(&json(&["a.example", "b.example"])));
    bed.clone_it();
    let approval = approved(&bed, &first);
    let count = |file: &File| count(Ok(Some(&approval)), Some(&bed.fetched(&[])), Some(file));
    assert_eq!(hosts(&count(&file(&["a.example", "b.example"])).met.counts), ["a.example", "b.example"]);
    bed.commit(Some(&json(&["a.example"])));
    // also a run at an older commit, whose file still has the line
    let older = count(&file(&["a.example", "b.example"]));
    assert_eq!((hosts(&older.met.counts), hosts(&older.met.waiting), older.new_on_main.len()), (vec!["a.example"], vec!["b.example"], 0));
    // the line comes back with a third one: both are a question
    bed.commit(Some(&json(&["a.example", "b.example", "c.example"])));
    let more = count(&file(&["a.example", "b.example", "c.example"]));
    assert_eq!((hosts(&more.met.counts), hosts(&more.new_on_main)), (vec!["a.example"], vec!["b.example", "c.example"]));
    // the file of another branch opens nothing that main does not have, and closes what it leaves out
    let elsewhere = count(&file(&["evil.example"]));
    assert_eq!((elsewhere.met.counts.len(), hosts(&elsewhere.met.waiting)), (0, vec!["evil.example"]));
}

#[test]
fn a_file_that_cannot_be_read_opens_nothing_and_hides_no_change() {
    let bed = Bed::new("hides");
    let first = bed.commit(Some(&json(&["a.example", "b.example"])));
    bed.clone_it();
    let approval = approved(&bed, &first);
    let asked = file(&["a.example", "b.example"]);
    let count = || hosts(&count(Ok(Some(&approval)), Some(&bed.fetched(&[])), Some(&asked)).met.counts).len();
    bed.commit(Some("{"));
    assert_eq!(count(), 2);
    bed.commit(Some(&json(&["a.example"])));
    bed.commit(Some(&json(&["a.example", "b.example"])));
    assert_eq!(count(), 1, "b was closed in between");
}

#[test]
fn after_a_force_push_over_the_approved_commit_nothing_counts() {
    let bed = Bed::new("forced");
    let base = bed.commit(None);
    let first = bed.commit(Some(&json(&["a.example"])));
    bed.clone_it();
    let approval = approved(&bed, &first);
    bed.server(&["reset", "-q", "--hard", &base]);
    let asked = file(&["a.example"]);
    let counted = count(Ok(Some(&approval)), Some(&bed.fetched(&[])), Some(&asked));
    assert_eq!(counted.shut, Some(Shut::Rewritten { main: "main".to_string(), commit: first }));
    assert_eq!((counted.met.counts.len(), counted.met.waiting), (0, asked.asks));
}

#[test]
fn a_force_push_does_not_take_a_closing_back_that_was_seen() {
    let bed = Bed::new("unclosed");
    let first = bed.commit(Some(&json(&["a.example", "b.example"])));
    bed.clone_it();
    let approval = approved(&bed, &first);
    let asked = file(&["a.example", "b.example"]);
    let counts = |approval: &Approval| {
        let counted = count(Ok(Some(approval)), Some(&bed.fetched(&[])), Some(&asked));
        (hosts(&counted.met.counts).len(), hosts(&counted.new_on_main).len(), counted.on_main)
    };
    bed.commit(Some(&json(&["a.example"])));
    assert_eq!(counts(&approval), (1, 0, HasFile::Yes));
    // the commit that closed b is gone, and one more has the file of before
    bed.server(&["reset", "-q", "--hard", &first]);
    bed.commit(Some(&(json(&["a.example", "b.example"]) + "\n")));
    assert_eq!(counts(&approval), (1, 1, HasFile::Yes));
    assert_eq!(counts(&approval), (1, 1, HasFile::Yes), "and the next time");
    // the owner said yes after that
    assert_eq!(counts(&Approval { at: approval.at + 3600, ..approval.clone() }), (2, 0, HasFile::Yes));
}

#[test]
fn without_an_approval_every_line_waits() {
    let asked = file(&["a.example"]);
    for (approval, shut) in [(Ok(None), Shut::NoRecord), (Err(Shut::NoKeys), Shut::NoKeys), (Err(Shut::Record { fault: Fault::Gone { seen: 3 } }), Shut::Record { fault: Fault::Gone { seen: 3 } })] {
        let counted = count(approval, None, Some(&asked));
        assert_eq!((counted.met.counts.len(), &counted.met.waiting, counted.shut), (0, &asked.asks, Some(shut)));
    }
    assert!(count(Ok(None), None, None).met.waiting.is_empty());
}

#[test]
fn a_secret_that_main_closed_once_stays_closed() {
    let bed = Bed::new("closed-secret");
    let first = bed.commit(None);
    bed.clone_it();
    let approval = approved(&bed, &first);
    bed.commit(Some(r#"{"version": 1, "secrets": {"may_go_to": {"TOKEN": []}}}"#));
    bed.commit(None);
    let counted = count(Ok(Some(&approval)), Some(&bed.fetched(&[])), None);
    assert_eq!(Rules::of(None, counted.met, &counted.once).stand_ins.into_keys().collect::<Vec<_>>(), ["TOKEN"]);
}

#[test]
fn an_approval_names_a_repository_a_branch_a_commit_and_a_file() {
    let good = Approval::of("github.com/acme/site", "main", &"a".repeat(40), Some(&json(&["a.example"]))).unwrap();
    assert!(good.check().is_ok() && good.file == Some(azci_json::digest_of(&json(&["a.example"]))));
    assert!(Approval::of("github.com/acme/site", "main", &"a".repeat(40), Some("{")).is_err(), "a file that cannot be read is approved by nobody");
    for bad in [
        Approval { repository: String::new(), ..good.clone() },
        Approval { repository: "a\nb".to_string(), ..good.clone() },
        Approval { main: "a b".to_string(), ..good.clone() },
        Approval { commit: "main".to_string(), ..good.clone() },
        Approval { file: Some("sha256:00".to_string()), ..good.clone() },
        Approval { asks: (0..=MOST_LINES).map(|n| Ask::Branch(format!("b{n}"))).collect(), ..good.clone() },
    ] {
        assert!(bad.check().is_err(), "{}", bad.repository);
    }
}

#[test]
fn a_job_gets_the_rules_of_the_run_and_guesses_none() {
    let one = file(&["a.example"]);
    let loaded = Loaded {
        file: HasFile::Yes,
        rules: rules(&one, Some(&one)),
        repository: "github.com/acme/site".to_string(),
        known: HasFile::Yes,
        shut: Some(Shut::Record { fault: Fault::Older { version: 1, seen: 2 } }),
        hosts: Hosts::Read,
        withheld: vec![Withheld { secret: "TOKEN".to_string(), stands: Stands::Side(vec!["main".to_string()]) }],
        notes: vec!["two\nlines".to_string()],
        ..Loaded::default()
    }
    .of_job(&build());
    let secrets = b"TOKEN\0with\nlines\0";
    let handed = loaded.with_secrets(secrets).unwrap();
    let (rules, rest) = Loaded::read(&handed).unwrap();
    assert!(rules == loaded && rest.as_slice() == secrets);
    assert_eq!(loaded.withheld[0].to_string(), "no secret TOKEN: the commit is not on main");
    for bad in [&b""[..], b"TOKEN\0x\0", b"\n", b"{}\n", &handed[..handed.len() / 2]] {
        assert!(Loaded::<JobRules>::read(bad).is_err());
    }
}

#[test]
fn the_hosts_of_the_workflows_are_open_only_where_no_azci_json_was_ever_approved() {
    let loaded = |file, known, shut| Loaded { file, known, shut, ..Loaded::<Rules>::default() }.takes_derived();
    assert!(loaded(HasFile::No, HasFile::No, None) && loaded(HasFile::No, HasFile::No, Some(Shut::NoRecord)));
    // a job that takes the file away does not get another set of hosts for it
    assert!(!loaded(HasFile::No, HasFile::Yes, None) && !loaded(HasFile::Yes, HasFile::No, Some(Shut::NoRecord)));
    for shut in [Shut::Record { fault: Fault::Gone { seen: 1 } }, Shut::OtherFile { said: None, here: None }, Shut::Rewritten { main: "main".to_string(), commit: "a".repeat(40) }, Shut::NotRead { said: "no such commit".to_string() }] {
        assert!(!loaded(HasFile::No, HasFile::No, Some(shut)));
    }
}
