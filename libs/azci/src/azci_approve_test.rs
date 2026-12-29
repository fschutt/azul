use std::{cell::RefCell, fs};

use super::*;
use crate::{
    azci_json::{tests::build, File},
    branches::tests::{json, strings, Bed, WORKFLOW},
};

fn hosts(asks: &BTreeSet<Ask>) -> Vec<&str> {
    asks.iter().map(|ask| if let Ask::Allow { host, .. } = ask { host.as_str() } else { "another line" }).collect()
}

/// A bed whose clone azci works in, and the approval that somebody signed.
struct Desk {
    bed: Bed,
    kept: RefCell<Option<Approval>>,
}

impl Desk {
    /// The server has one commit with the azci.json `text`.
    fn new(name: &str, text: Option<&str>) -> Desk {
        let bed = Bed::new(&format!("approve-{name}"));
        bed.commit(text);
        bed.clone_it();
        Desk { bed, kept: RefCell::default() }
    }

    fn propose(&self) -> Proposal {
        propose_with(&self.bed.store(), &self.bed.work(), Holds::Here, &|_| Ok(self.kept.borrow().clone())).unwrap()
    }

    /// The person says yes to what is there now.
    fn accept(&self) {
        let proposal = self.propose();
        *self.kept.borrow_mut() = Some(proposal.next);
    }

    /// A run of the files of the clone as they are.
    fn run(&self) -> (Loaded, Stands) {
        let head = self.bed.in_work(&["rev-parse", "HEAD"]);
        for_run_with(&self.bed.store(), &self.bed.work(), None, &Files::Of(head), &|_| Ok(self.kept.borrow().clone())).unwrap()
    }

    fn pull(&self) {
        self.bed.in_work(&["pull", "-q", "--ff-only"]);
    }
}

#[test]
fn whoever_adds_a_repository_approves_its_file_and_is_asked_again_only_for_more() {
    let desk = Desk::new("flow", Some(&json(&["a.example", "b.example"])));
    let first = desk.propose();
    assert_eq!((first.waits(), first.main.as_str(), hosts(&first.new)), (Waits::New, "main", vec!["a.example", "b.example"]));
    let sheet = first.sheet();
    assert!(sheet.contains("main branch main, for this machine") && sheet.contains("by Ann") && sheet.contains("  the job build of ci.yml: reach a.example, b.example"), "{sheet}");
    // before the yes nothing is open, and no commit gets a secret
    let (loaded, stands) = desk.run();
    assert_eq!((loaded.rules.asks.len(), loaded.rules.waiting.len(), loaded.shut.clone(), stands), (0, 2, Some(Shut::NoRecord), Stands::Shut(Shut::NoRecord)));
    assert!(loaded.notes.iter().any(|note| note.starts_with("azci.json waits for approval")), "{:?}", loaded.notes);
    desk.accept();
    let (loaded, stands) = desk.run();
    assert_eq!((hosts(&loaded.rules.asks), loaded.notes.len(), stands), (vec!["a.example", "b.example"], 0, Stands::Main));
    assert_eq!(desk.propose().waits(), Waits::No);

    // the same lines in another order, and less of them: nobody is asked
    desk.bed.commit(Some(&(json(&["b.example", "a.example"]) + "\n")));
    assert_eq!(desk.propose().waits(), Waits::No);
    desk.bed.commit(Some(&json(&["a.example"])));
    assert_eq!(desk.propose().waits(), Waits::No);

    // more: the lines of before go on, and the new one waits with the commit that brought it
    let more = desk.bed.commit(Some(&json(&["a.example", "ziglang.example"])));
    desk.pull();
    let proposal = desk.propose();
    assert_eq!((proposal.waits(), hosts(&proposal.new), hosts(&proposal.counts), proposal.commit()), (Waits::More, vec!["ziglang.example"], vec!["a.example"], more.as_str()));
    assert!(more.starts_with(&proposal.changed.unwrap().0));
    let (loaded, stands) = desk.run();
    assert_eq!((hosts(&loaded.rules.asks), stands), (vec!["a.example"], Stands::Main));
    assert_eq!(loaded.notes, ["new, waits for approval: the job build of ci.yml: reach ziglang.example (azci config approve)"]);
    desk.accept();
    assert_eq!(hosts(&desk.run().0.rules.asks), ["a.example", "ziglang.example"]);
}

#[test]
fn a_clone_without_its_history_is_as_good_as_a_whole_one() {
    let desk = Desk::new("cut", Some(&json(&["a.example", "b.example"])));
    desk.accept();
    desk.bed.commit(Some(&json(&["a.example"])));
    let tip = desk.bed.commit(Some(&json(&["a.example", "b.example"])));
    for how in ["--depth=1", "--filter=tree:0", "--filter=blob:none"] {
        fs::remove_dir_all(desk.bed.work()).unwrap();
        desk.bed.clone_by(how);
        let (loaded, stands) = desk.run();
        assert_eq!((hosts(&loaded.rules.asks), hosts(&loaded.rules.waiting), &loaded.shut, stands), (vec!["a.example"], vec!["b.example"], &None, Stands::Main), "{how}: {:?}", loaded.notes);
        let proposal = desk.propose();
        assert_eq!((proposal.commit(), hosts(&proposal.new)), (tip.as_str(), vec!["b.example"]), "{how}");
        // a look fetches nothing and says the same
        let look = look(&desk.bed.store(), &desk.bed.work(), &desk.bed.work(), None, Fetch::No, &|_| Ok(desk.kept.borrow().clone())).unwrap().0;
        assert_eq!(hosts(&look.rules.asks), ["a.example"], "{how}");
    }
}

#[test]
fn a_branch_without_the_file_that_main_has_opens_no_hosts_of_its_workflows() {
    let desk = Desk::new("without", None);
    assert!(desk.run().0.takes_derived(), "nobody has a file");
    desk.accept();
    assert!(desk.run().0.takes_derived());
    desk.bed.commit(Some(&json(&["a.example"])));
    // the clone is behind main, or it is a branch that took the file out
    let (loaded, _) = desk.run();
    assert!(!loaded.takes_derived() && loaded.notes.iter().any(|note| note.starts_with("every host is closed: the main branch has an azci.json")), "{:?}", loaded.notes);
    *desk.kept.borrow_mut() = None;
    desk.bed.in_work(&["fetch", "-q"]);
    assert!(!desk.run().0.takes_derived(), "also when nobody has approved anything");
}

#[test]
fn a_workflow_that_the_commit_does_not_have_is_not_of_the_commit() {
    let desk = Desk::new("flows", Some(&json(&["a.example"])));
    let (work, head) = (desk.bed.work(), desk.bed.in_work(&["rev-parse", "HEAD"]));
    let is = |file: &Path| crate::own_lane::is_of_commit(&work, file, &head);
    assert!(is(&work.join("azci.json")) && !is(&work.join("none.yml")));
    let (own, outside) = (work.join("own.yml"), desk.bed.root.join("azci.json"));
    fs::write(&own, json(&["a.example"])).unwrap();
    fs::write(&outside, json(&["a.example"])).unwrap();
    assert!(!is(&own) && !is(&outside), "one that nobody committed, and one of another folder");
    fs::write(work.join("azci.json"), json(&["evil.example"])).unwrap();
    assert!(!is(&work.join("azci.json")));
}

#[test]
fn servers_that_tell_capitals_apart_have_two_repositories() {
    let desk = Desk::new("capitals", None);
    let name = |address: &str| {
        desk.bed.in_work(&["remote", "set-url", "origin", address]);
        name_of(&desk.bed.work()).unwrap()
    };
    assert_eq!(name("https://Git.Example.com/Acme/Shop.git"), "git.example.com/Acme/Shop");
    assert_eq!(name("https://github.com/Acme/Shop.git"), "github.com/acme/shop");
}

#[test]
fn the_file_of_another_branch_opens_nothing_and_its_commits_get_no_secret() {
    let desk = Desk::new("side", Some(&json(&["a.example"])));
    desk.accept();
    fs::write(desk.bed.work().join("azci.json"), json(&["a.example", "evil.example"])).unwrap();
    desk.bed.in_work(&["commit", "-q", "-a", "-m", "mine"]);
    let (loaded, stands) = desk.run();
    assert_eq!((hosts(&loaded.rules.asks), stands), (vec!["a.example"], Stands::Side(strings(&["main"]))));
    assert_eq!(loaded.notes, ["counts once the azci.json of main has it: the job build of ci.yml: reach evil.example"]);
    // a line for the branch, in the file of the branch itself
    fs::write(desk.bed.work().join("azci.json"), r#"{"version": 1, "secrets": {"branches": ["mine", "ma*"]}}"#).unwrap();
    desk.bed.in_work(&["commit", "-q", "-a", "-m", "mine too"]);
    desk.bed.in_work(&["push", "-q", "origin", "HEAD:refs/heads/mine"]);
    assert_eq!(desk.run().1, Stands::Side(strings(&["main"])));
}

#[test]
fn another_main_branch_at_the_server_counts_after_a_yes() {
    let desk = Desk::new("trunk", Some(&json(&["a.example"])));
    desk.accept();
    desk.bed.server(&["checkout", "-q", "-b", "trunk"]);
    desk.bed.commit(Some(&json(&["evil.example"])));
    let (loaded, stands) = desk.run();
    assert_eq!((hosts(&loaded.rules.asks), stands), (vec!["a.example"], Stands::Main));
    assert!(loaded.notes[0].contains("is trunk now, and main counts until that is approved"), "{:?}", loaded.notes);
    let proposal = desk.propose();
    assert_eq!((proposal.waits(), proposal.main.as_str(), proposal.main_was.as_deref(), hosts(&proposal.new)), (Waits::More, "trunk", Some("main"), vec!["evil.example"]));
}

#[test]
fn a_run_without_a_way_to_the_server_gives_no_secret_and_says_so() {
    let desk = Desk::new("silent", Some(&json(&["a.example"])));
    desk.accept();
    assert_eq!(desk.run().1, Stands::Main);
    fs::rename(desk.bed.root.join("server"), desk.bed.root.join("gone")).unwrap();
    let (loaded, stands) = desk.run();
    assert!(matches!(&stands, Stands::NotKnown(Unseen::NoWay(_))) && loaded.notes[0].contains("cannot be fetched"), "{stands:?} {:?}", loaded.notes);
    assert_eq!(hosts(&loaded.rules.asks), ["a.example"], "the hosts are those that were fetched last");
}

#[test]
fn files_that_are_no_commit_and_pull_requests_get_no_secret() {
    let desk = Desk::new("files", None);
    desk.accept();
    let run = |pull: Option<Option<&RunRef>>, files: &Files| for_run_with(&desk.bed.store(), &desk.bed.work(), pull, files, &|_| Ok(desk.kept.borrow().clone())).unwrap().1;
    assert_eq!(run(None, &Files::Other), Stands::Files);
    let head = Files::Of(desk.bed.in_work(&["rev-parse", "HEAD"]));
    assert_eq!((run(None, &head), run(Some(None), &head)), (Stands::Main, Stands::Pull), "also when its commit is on main");
    // a folder that git calls unchanged is read: git was told not to look at a file of it
    let Files::Of(commit) = head else { panic!("the head is a commit") };
    let folder = Files::InFolder(commit);
    assert_eq!(run(None, &folder), Stands::Main);
    let file = desk.bed.work().join("count");
    let before = fs::read_to_string(&file).unwrap();
    for hides in ["--assume-unchanged", "--skip-worktree"] {
        desk.bed.in_work(&["update-index", hides, "count"]);
        fs::write(&file, "changed").unwrap();
        assert_eq!(desk.bed.in_work(&["status", "--porcelain"]), "", "{hides} hides nothing, so this shows nothing");
        assert_eq!(run(None, &folder), Stands::Files, "{hides}");
        fs::write(&file, &before).unwrap();
        desk.bed.in_work(&["update-index", &hides.replace("--", "--no-"), "count"]);
    }
    assert_eq!(run(None, &folder), Stands::Main);
    // a file that nobody committed is not of the commit either
    fs::write(desk.bed.work().join("more"), "x").unwrap();
    fs::write(desk.bed.work().join(".git/info/exclude"), "more\n").unwrap();
    assert_eq!(run(None, &folder), Stands::Main, "a build folder and other ignored files are the person's own");
}

#[test]
fn for_a_pull_request_the_file_of_the_branch_it_goes_to_counts() {
    let desk = Desk::new("pull", Some(&json(&["a.example", "old.example"])));
    desk.accept();
    desk.bed.commit(Some(&json(&["a.example"])));
    desk.pull();
    desk.bed.in_work(&["checkout", "-q", "-b", "change"]);
    // the pull request asks for a host that was approved long ago and is no longer in the file of main
    fs::write(desk.bed.work().join("azci.json"), json(&["old.example"])).unwrap();
    let run = |at: Option<&RunRef>| for_run_with(&desk.bed.store(), &desk.bed.work(), Some(at), &Files::Other, &|_| Ok(desk.kept.borrow().clone())).unwrap().0;
    let pull = || RunRef::parse("refs/pull/7/merge").unwrap();
    let loaded = run(Some(&pull().between(Some("main"), Some("change")).unwrap()));
    assert_eq!((hosts(&loaded.rules.asks), loaded.notes.len()), (vec!["a.example"], 1));
    for at in [None, Some(pull()), Some(pull().between(Some("gone"), None).unwrap())] {
        let loaded = run(at.as_ref());
        assert!(loaded.rules.asks.is_empty() && loaded.notes[0].contains("--base BRANCH"), "{:?}", loaded.notes);
    }
}

#[test]
fn a_secret_goes_to_the_branches_that_have_it_and_where_a_person_names_it() {
    let file = r#"{"version": 1, "network": {"github": "github"}, "secrets": {"from": {"STORED": {"vault": "team", "path": "STORED"}}, "may_go_to": {"STORED": ["a.example"], "NAMED": ["a.example"]}}, "pages": {"deploy": {"site": "docs.example.com", "auth": {"secret": "KEY"}, "as": "preview"}}}"#;
    let file = azci_json::read(file).unwrap();
    let given = |stands: Stands, by_person: bool| {
        let mut loaded = Loaded { rules: azci_json::tests::rules(&file, Some(&file)), ..Loaded::default() };
        let given = give(&mut loaded, &stands, &strings(&["NAMED"]), by_person, &strings(&["STORED"]));
        (given.into_iter().collect::<Vec<_>>(), loaded)
    };
    let (names, loaded) = given(Stands::Main, false);
    assert_eq!((names, loaded.withheld.len(), loaded.rules.deploy().is_some()), (strings(&["KEY", "NAMED", "STORED"]), 0, true));
    let side = Stands::Side(strings(&["main"]));
    let (names, loaded) = given(side.clone(), false);
    assert_eq!((names.len(), loaded.withheld.len(), loaded.rules.deploy().is_none(), loaded.rules.from_stores().len()), (0, 3, true, 0));
    assert_eq!(loaded.rules.github(), azci_json::Answer::Local, "nothing is written with a token");
    assert!(loaded.rules.stand_ins.values().all(Vec::is_empty) && loaded.withheld.iter().all(|one| one.stands == side));
    let (names, loaded) = given(Stands::Pull, true);
    assert_eq!((names, loaded.withheld.len()), (strings(&["NAMED"]), 2), "only what the person named");
}

#[test]
fn the_sheet_counts_the_closed_secrets_and_shows_one_that_a_line_opens_as_new() {
    let of = |goes: &str| azci_json::read(&format!(r#"{{"version": 1, "network": {{"jobs": {{"ci.yml": {{"build": ["a.example"]}}}}}}, "secrets": {{"may_go_to": {{"ONE": [], "TWO": [], "MOVES": [{goes}]}}}}}}"#)).unwrap();
    let shown = |approved: &File, now: &File, show| sheet(&Loaded { repository: "github.com/acme/site".to_string(), rules: azci_json::tests::rules(approved, Some(now)), ..Loaded::default() }, show);
    let (before, after) = (of(""), of("\"evil.example\""));
    let text = shown(&before, &before, ShowClosed::Count);
    assert_eq!(text, "azci.json of github.com/acme/site\napproved:\n  the job build of ci.yml: reach a.example\n3 secrets stay closed, a job gets a stand-in for each (azci config show --secrets)");
    // a secret that was closed and goes to a host now is a new line, whatever is counted
    let text = shown(&before, &after, ShowClosed::Count);
    assert!(text.contains("\nnew:\n  send the secret MOVES to evil.example\n") && text.contains("\n2 secrets stay closed"), "{text}");
    let text = shown(&before, &after, ShowClosed::Names);
    assert!(text.contains("new:\n  send the secret MOVES to evil.example\n") && text.ends_with(":\n  ONE\n  TWO"), "{text}");
    let empty = azci_json::read(r#"{"version": 1}"#).unwrap();
    assert!(shown(&empty, &empty, ShowClosed::Count).ends_with("\nevery host is closed"));
}

#[test]
fn only_a_person_is_asked_whether_azci_json_is_generated() {
    assert_eq!(offered(false, &mut |_| panic!("an agent or a script waits for nobody")), Offered::Nobody);
    for (answer, then) in [(Some(true), Offered::Generate), (Some(false), Offered::Later), (None, Offered::Nobody)] {
        assert_eq!(offered(true, &mut |question| { assert!(question.ends_with("[y/N]")); answer }), then);
    }
}

/// A job that came with this azci.json.
fn arrived(name: &str, text: Option<&str>) -> (crate::scratch::Scratch, PathBuf, Sent) {
    let root = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-approve-{name}-{}", std::process::id())));
    let job = root.join("job");
    fs::create_dir_all(job.join(".github/workflows")).unwrap();
    fs::write(job.join(".github/workflows/ci.yml"), WORKFLOW).unwrap();
    text.iter().for_each(|text| fs::write(job.join("azci.json"), text).unwrap());
    let sent = Sent {
        repository: "azci-test.invalid/acme/site".to_string(),
        commit: "a".repeat(40),
        file: text.map(azci_json::digest_of),
        known: HasFile::No,
        asks: text.map(|text| azci_json::read(text).unwrap().asks).unwrap_or_default(),
        by_person: BTreeSet::new(),
    };
    (root, job, sent)
}

#[test]
fn a_machine_believes_nothing_that_a_job_says_of_its_azci_json() {
    let text = json(&["a.example"]);
    let (root, job, sent) = arrived("sent", Some(&text));
    let approval = |hosts: &[&str]| Approval::of(&sent.repository, "main", &"a".repeat(40), Some(&json(hosts))).unwrap();
    let take = |sent: &Sent, held: Result<Option<Approval>, Shut>| for_sent_with(&root.join("store"), &job, sent, &build(), &[], &|name| if name == "azci-test.invalid/acme/site" { held.clone() } else { Ok(None) });
    // the files have another azci.json than the job says, or one that it does not speak of
    for said in [Some(azci_json::digest_of("{}")), None] {
        let shut = Shut::OtherFile { said: said.clone(), here: Some(azci_json::digest_of(&text)) };
        assert_eq!(take(&Sent { file: said, ..sent.clone() }, Ok(Some(approval(&["a.example"])))), Err(NotTaken::Shut(shut)));
    }
    // no record here, a record that is not good, and the name of a repository that has none
    assert_eq!(take(&sent, Ok(None)), Err(NotTaken::Shut(Shut::NoRecord)));
    assert_eq!(take(&sent, Err(Shut::NoKeys)), Err(NotTaken::Shut(Shut::NoKeys)));
    assert_eq!(take(&Sent { repository: "github.com/acme/other".to_string(), ..sent.clone() }, Ok(Some(approval(&["a.example"])))), Err(NotTaken::Shut(Shut::NoRecord)));
    // what the record of this machine does not have stays closed, whatever counts at the sender; and what does not count there is closed here
    let open = |sent: &Sent, held: &[&str]| take(sent, Ok(Some(approval(held)))).unwrap().rules.asks.clone();
    assert_eq!(hosts(&open(&sent, &["a.example"])), ["a.example"]);
    assert!(open(&sent, &["b.example"]).is_empty());
    let none = Sent { asks: BTreeSet::new(), ..sent.clone() };
    assert!(open(&none, &["a.example"]).is_empty());
    // the main branch has an azci.json there, and the files that came have none: the hosts of their workflows stay closed
    fs::remove_file(job.join("azci.json")).unwrap();
    let bare = Sent { file: None, ..none.clone() };
    assert!(take(&bare, Ok(None)).unwrap().takes_derived() && !take(&Sent { known: HasFile::Yes, ..bare.clone() }, Ok(None)).unwrap().takes_derived());
    assert!(!take(&bare, Ok(Some(approval(&["a.example"])))).unwrap().takes_derived());
    fs::write(job.join("azci.json"), &text).unwrap();
    // a job that opens nothing needs no record
    assert_eq!(take(&none, Ok(None)).unwrap().file, HasFile::Yes);
}

#[test]
fn a_machine_opens_the_hosts_of_the_job_that_it_runs_and_none_of_another_job() {
    let text = r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["a.example"], "lint": ["b.example"]}}, "commands": ["c.example"]}}"#;
    let (root, job, all) = arrived("another-job", Some(text));
    let approval = Approval::of(&all.repository, "main", &all.commit, Some(text)).unwrap();
    let whole = azci_json::read(text).unwrap();
    let of = |name: &str| Who::Job { file: "ci.yml".to_string(), job: name.to_string() };
    let take = |sent: &Sent, who: &Who| for_sent_with(&root.join("store"), &job, sent, who, &[], &|_| Ok(Some(approval.clone()))).unwrap().rules;
    // what leaves this machine with a job names no host of another one
    let rules = azci_json::tests::rules(&whole, Some(&whole));
    let own = all.of_job(&rules, &of("lint"));
    assert_eq!(hosts(&own.asks), ["b.example"]);
    assert_eq!(hosts(&take(&own, &of("lint")).asks), ["b.example"]);
    // a machine that sends the lines of every job opens no more with it, and neither does a job that comes under the name of another one
    assert_eq!(hosts(&take(&all, &of("lint")).asks), ["b.example"]);
    assert_eq!((hosts(&take(&all, &of("build")).asks), hosts(&take(&all, &Who::Command).asks)), (vec!["a.example"], vec!["c.example"]));
    assert!(take(&own, &of("build")).asks.is_empty() && take(&own, &Who::Command).asks.is_empty() && take(&all, &of("deploy")).asks.is_empty());
}

#[test]
fn a_host_that_a_pull_request_writes_down_for_a_job_is_open_after_the_yes_and_not_before() {
    let desk = Desk::new("adds", Some(&json(&["a.example"])));
    desk.accept();
    let more = r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["a.example"], "lint": ["a.example", "evil.example"]}}}}"#;
    desk.bed.in_work(&["checkout", "-q", "-b", "change"]);
    fs::write(desk.bed.work().join("azci.json"), more).unwrap();
    desk.bed.in_work(&["commit", "-q", "-a", "-m", "more"]);
    let into_main = RunRef::parse("refs/pull/7/merge").unwrap().between(Some("main"), Some("change")).unwrap();
    let lint = Who::Job { file: "ci.yml".to_string(), job: "lint".to_string() };
    let pull = || {
        let rules = for_run_with(&desk.bed.store(), &desk.bed.work(), Some(Some(&into_main)), &Files::Other, &|_| Ok(desk.kept.borrow().clone())).unwrap().0.rules;
        (rules.of_job(&build()).opens("a.example"), rules.of_job(&lint).opens("a.example"), rules.of_job(&lint).opens("evil.example"))
    };
    assert_eq!(pull(), (true, false, false));
    // it is merged, and nobody has said yes yet: also a host that another job has is new for this one
    desk.bed.commit(Some(more));
    desk.bed.in_work(&["fetch", "-q"]);
    assert_eq!(pull(), (true, false, false));
    let proposal = desk.propose();
    assert_eq!(proposal.waits(), Waits::More);
    let sheet = proposal.sheet();
    assert!(sheet.contains("new:\n  the job lint of ci.yml: reach a.example, evil.example\napproved:\n  the job build of ci.yml: reach a.example"), "{sheet}");
    desk.accept();
    assert_eq!(pull(), (true, true, true));
}

#[test]
fn a_job_with_another_name_ends_the_run_until_azci_json_names_it() {
    let desk = Desk::new("renamed", Some(&json(&["a.example"])));
    desk.accept();
    let run = || for_run_with(&desk.bed.store(), &desk.bed.work(), None, &Files::Other, &|_| Ok(desk.kept.borrow().clone())).map(|(loaded, _)| loaded.rules);
    assert!(run().unwrap().of_job(&build()).opens("a.example"));
    desk.bed.workflow(&WORKFLOW.replace("  build:", "  builds:"));
    desk.bed.commit(Some(&json(&["a.example"])));
    desk.pull();
    let why = run().unwrap_err();
    assert!(why.contains(".github/workflows/ci.yml has no job \"build\": is it \"builds\"?"), "{why}");
    let why = propose_with(&desk.bed.store(), &desk.bed.work(), Holds::Here, &|_| Ok(desk.kept.borrow().clone())).unwrap_err();
    assert!(why.contains("has no job \"build\""), "nobody is asked to approve it: {why}");
    // the file names the new one: it is another job, so its hosts wait for a yes
    desk.bed.commit(Some(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"builds": ["a.example"]}}}}"#));
    desk.pull();
    let rules = run().unwrap();
    assert!(rules.asks.is_empty() && hosts(&rules.waiting) == ["a.example"], "{rules:?}");
}

#[test]
fn a_machine_that_cannot_fetch_takes_no_job_with_a_secret() {
    let text = r#"{"version": 1, "secrets": {"may_go_to": {"TOKEN": ["a.example"]}}}"#;
    let (root, job, sent) = arrived("unseen", Some(text));
    let approval = Approval::of(&sent.repository, "main", &sent.commit, Some(text)).unwrap();
    let take = |sent: &Sent| for_sent_with(&root.join("store"), &job, sent, &build(), &strings(&["TOKEN"]), &|_| Ok(Some(approval.clone())));
    let Err(NotTaken::Withheld(list)) = take(&sent) else { panic!("it was taken") };
    assert!(list.len() == 1 && list[0].secret == "TOKEN" && matches!(list[0].stands, Stands::NotKnown(Unseen::NoWay(_))), "{list:?}");
    // a person gave it to this run by its name
    let taken = take(&Sent { by_person: ["TOKEN".to_string()].into(), ..sent }).unwrap();
    assert_eq!(taken.rules.stand_ins["TOKEN"], ["a.example"]);
}

#[test]
fn only_a_person_says_yes() {
    let desk = Desk::new("who", Some(&json(&["a.example"])));
    let proposal = desk.propose();
    let asked = |answer: Answer| answered(&proposal, false, &mut |question| {
        assert!(question.text.contains("reach a.example") && question.reason.starts_with("approve ") && question.reason.contains("reach a.example"), "{question:?}");
        // the dialog says whatever the terminal says: a program can start azci in a terminal that nobody sees
        let said = question.text.lines().map(str::trim).filter(|line| !["groups:", "new:"].contains(line)).flat_map(|line| line.split(", "));
        for part in said {
            assert!(question.reason.contains(part), "{part:?} is not in the dialog: {}", question.reason);
        }
        answer.clone()
    });
    let nobody = || Answer::Nobody("nobody is there".to_string());
    assert_eq!((asked(Answer::Yes), asked(Answer::No), asked(nobody())), (Answer::Yes, Answer::No, nobody()));
    let typed = answered(&proposal, true, &mut |_| panic!("an agent can type into a terminal that it made"));
    assert!(matches!(typed, Answer::Nobody(_)));
    // no word on the command line says yes
    let store = Store { root: desk.bed.store() };
    for words in [["approve", "--yes"], ["approve", "--at"], ["approve", "yes"], ["forget", "--yes"]] {
        assert_eq!(command(&store, &strings(&words)).unwrap_err(), USAGE, "{words:?}");
    }
}

#[test]
fn the_native_lane_is_open_with_the_approved_line_and_while_main_has_it() {
    let (with, without) = (r#"{"version": 1, "native": {}}"#, r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["a.example"]}}}}"#);
    let desk = Desk::new("native", Some(without));
    let lane = || native_lane("Acme/Shop", &|name| Ok(desk.kept.borrow().clone().filter(|_| name == "github.com/acme/shop")));
    let size = || crate::own_lane::in_its_box("acme/shop", &desk.run().0.rules).map(|limits| limits.cpus);
    let gone = || Err(crate::own_end::Refused::NotApproved { repo: "acme/shop".to_string(), why: NotNative::Gone });
    assert_eq!((lane(), size()), (Err(NotNative::Shut(Shut::NoRecord)), gone()));
    desk.accept();
    assert_eq!((lane(), size()), (Err(NotNative::NoLine), gone()));
    // the line is in main and waits
    desk.bed.commit(Some(with));
    desk.pull();
    assert_eq!((lane(), size()), (Err(NotNative::NoLine), gone()));
    assert!(desk.propose().sheet().contains("new:\n  run native jobs on the machine itself, with 2 processors"), "{}", desk.propose().sheet());
    desk.accept();
    assert_eq!((lane(), size()), (Ok(()), Ok(2)));
    // main takes it out, and the files of the run still have it
    desk.bed.commit(Some(without));
    assert_eq!(size(), gone());
    // it comes back, and nobody has said yes to that
    desk.bed.commit(Some(with));
    assert_eq!(size(), gone());
}

#[cfg(feature = "mesh")]
#[test]
fn forget_takes_the_approval_back_and_the_native_lane_with_it() {
    use crate::mesh::net::util::Home;
    let text = r#"{"version": 1, "native": {}}"#;
    let desk = Desk::new("forget", Some(text));
    let commit = desk.bed.in_work(&["rev-parse", "HEAD"]);
    desk.bed.in_work(&["remote", "set-url", "origin", "https://github.com/Acme/Shop.git"]);
    let (store, work, name) = (Store { root: desk.bed.store() }, desk.bed.work(), "github.com/acme/shop");
    let home = || Home::at(desk.bed.root.join("node"));
    let find = |repository: &str| records::find_in(&home(), repository);
    let lane = || native_lane("acme/shop", &find);
    assert_eq!(lane(), Err(NotNative::Shut(Shut::NoRecord)));
    let approval = Approval::of(name, "main", &commit, Some(text)).unwrap();
    assert_eq!(records::keep(&store, &home(), name, None, Some(&approval)), Ok(records::Kept::Here));
    assert_eq!(lane(), Ok(()));
    let answer = |agent: bool, confirm: Confirm| forget(&store, &work, agent, &find, &|| Ok(home()), confirm);
    assert!(answer(true, &mut |_| panic!("an agent is not asked")).is_err());
    assert!(answer(false, &mut |_| None).is_err() && answer(false, &mut |_| Some(false)).is_err());
    assert_eq!(lane(), Ok(()));
    let mut shown = String::new();
    let done = answer(false, &mut |question| {
        shown = question.to_string();
        Some(true)
    });
    assert!(done == Ok(0) && shown.contains("  run native jobs on the machine itself"), "{done:?} {shown}");
    assert_eq!(lane(), Err(NotNative::Shut(Shut::NoRecord)));
}

#[test]
fn the_results_go_beside_the_commits_when_somebody_asked_for_it_and_the_switch_goes_before_the_file() {
    let desk = Desk::new("results", None);
    let (store, work) = (desk.bed.store(), desk.bed.work());
    let now = || look(&store, &work, &work, None, Fetch::No, &|_| Ok(desk.kept.borrow().clone())).unwrap().0.commit_status;
    let switch = |to: Switch| Switches::of(&store, &work).unwrap().switch_commit_status(to).unwrap();
    assert_eq!(now(), CommitStatus::NotAsked);
    desk.bed.commit(Some(r#"{"version": 1, "commit_status": true}"#));
    desk.pull();
    assert_eq!(now(), CommitStatus::Waits, "whoever commits can only ask");
    desk.accept();
    assert_eq!(now(), CommitStatus::InFile);
    switch(Switch::Off);
    assert_eq!(now(), CommitStatus::Switched(Switch::Off));
    fs::remove_file(work.join("azci.json")).unwrap();
    switch(Switch::On);
    assert!(now().is_on(), "the switch needs no azci.json");
    // a word that this azci does not know is no answer
    let kept = Switches::of(&store, &work).unwrap().file;
    fs::write(&kept, fs::read_to_string(&kept).unwrap().replace("\"on\"", "\"often\"")).unwrap();
    assert!(Switches::of(&store, &work).is_err());
}
