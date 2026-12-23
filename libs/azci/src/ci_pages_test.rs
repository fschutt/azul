use std::{cell::RefCell, fs, path::PathBuf};

use super::*;
use crate::{
    ci_handover::{Beside, SiteFile, Unfit},
    scratch::Scratch,
    workflow::{self, Options},
};

const FLOW: &str = "jobs:
  site:
    runs-on: ubuntu-22.04
    steps:
      - run: make site
      - uses: actions/upload-pages-artifact@v3
        with:
          path: public
  deploy:
    needs: site
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/deploy-pages@v4
  later:
    needs: site
    if: github.actor == 'me'
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/deploy-pages@v4
        with:
          artifact_name: docs
";

fn entry(id: &str, needs: &[&str], pages: Option<Deploy>) -> Entry {
    let fate = if pages.is_some() { Fate::Skip("step 1 publishes, and a run here never publishes: x".to_string()) } else { Fate::Run };
    Entry {
        file: PathBuf::from("w.yml"),
        key: id.to_string(),
        cell: id.to_string(),
        stays: None,
        id: id.to_string(),
        needs: needs.iter().map(ToString::to_string).collect(),
        always: false,
        fate,
        tools: Vec::new(),
        tool_marks: Vec::new(),
        caches: Vec::new(),
        cacheable: true,
        reads: crate::ci_cache::Reads::Whole,
        print: None,
        secrets: Vec::new(),
        pages,
    }
}

#[test]
fn a_job_with_deploy_pages_is_a_deploy_and_an_unknown_condition_is_not_wanted() {
    let flow = workflow::read(FLOW, "w.yml", &Options::default()).unwrap();
    let of = |key: &str| deploy_of(&flow, flow.jobs.iter().find(|j| j.key == key).unwrap());
    assert_eq!(of("site"), None);
    assert_eq!(of("deploy"), Some(Deploy { artifact: "github-pages".to_string(), uploaded: Uploaded::At("public".to_string()), wanted: true }));
    assert_eq!(of("later"), Some(Deploy { artifact: "docs".to_string(), uploaded: Uploaded::NotKnown, wanted: false }));
}

#[test]
fn a_target_is_a_network_and_a_host() {
    assert_eq!(Target::parse("home", None).unwrap(), Target { network: "home".to_string(), site: None, percent: None });
    assert_eq!(Target::parse("home/www.example.org", Some(5)).unwrap().arguments(Path::new("/d")), ["deploy", "/d", "--network", "home", "--site", "www.example.org", "--percent", "5"]);
    for bad in ["", "/x", "home/", "--root", "a b", "home/--root"] {
        assert!(Target::parse(bad, None).is_err(), "{bad:?}");
    }
}

/// The job `id` deploys pages of a repository without an `azproxy.json`.
fn without_a_file(id: &str) -> Files {
    Files::from([(id.to_string(), Ok(SiteFile::None { beside: Beside::Nothing }))])
}

/// A run of `site` and `deploy`: `site` ended as `end`, and made the artifacts `made`.
fn publish_with(name: &str, end: Final, made: &[&str], wanted: bool, answer: Result<&str, &str>) -> (Done, Vec<Vec<String>>) {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pages-{name}-{}", std::process::id())));
    for artifact in made {
        fs::create_dir_all(dir.join("art/site").join(artifact)).unwrap();
    }
    let entries = [entry("site", &[], None), entry("deploy", &["site"], Some(Deploy { artifact: "github-pages".to_string(), uploaded: Uploaded::NotKnown, wanted }))];
    let art = (!made.is_empty()).then(|| dir.join("art/site"));
    let mut done = [Done { art, ..Done::without_running(end) }, Done::without_running(Final::Skipped("publishes".to_string()))];
    let calls = RefCell::new(Vec::new());
    publish(&dir, &entries, &without_a_file("deploy"), &mut done, "home", &|folder| {
        calls.borrow_mut().push(Target::parse("home", None).unwrap().arguments(folder));
        answer.map(str::to_string).map_err(str::to_string)
    });
    (done[1].clone(), calls.into_inner())
}

#[test]
fn the_pages_are_deployed_once_when_what_they_need_passed() {
    let (done, calls) = publish_with("good", Final::Passed, &["github-pages"], true, Ok("version 4 is on 2 servers"));
    assert_eq!((done.end, done.note.as_str()), (Final::Passed, "version 4 is on 2 servers"));
    assert_eq!(calls.len(), 1);
    assert!(calls[0][1].ends_with("pages/deploy"), "{calls:?}");
}

#[test]
fn a_deploy_that_did_not_happen_is_a_failure() {
    let failed = || Final::Failed("exit 1".to_string());
    for (name, end, made, wanted, answer, word, called) in [
        ("needfailed", failed(), &["github-pages"][..], true, Ok(""), "which failed", 0),
        ("unknownif", Final::Passed, &["github-pages"][..], false, Ok(""), "not known", 0),
        ("noartifact", Final::Passed, &["other"][..], true, Ok(""), "no job of the run made", 0),
        ("refused", Final::Passed, &["github-pages"][..], true, Err("no such network"), "no such network", 1),
    ] {
        let (done, calls) = publish_with(name, end, made, wanted, answer);
        assert!(matches!(&done.end, Final::Failed(why) if why.contains(word)), "{name}: {:?}", done.end);
        assert_eq!(calls.len(), called, "{name}");
    }
}

#[test]
fn the_file_of_the_commit_goes_with_the_pages_and_one_of_a_job_stops_the_deploy() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pages-file-{}", std::process::id())));
    let made = dir.join("art/site/github-pages");
    fs::create_dir_all(&made).unwrap();
    fs::write(made.join("index.html"), "page").unwrap();
    let entries = [entry("site", &[], None), entry("deploy", &["site"], Some(Deploy { artifact: "github-pages".to_string(), uploaded: Uploaded::At("dist".to_string()), wanted: true }))];
    let run = |files: Files| {
        let mut done = [Done { art: Some(dir.join("art/site")), ..Done::without_running(Final::Passed) }, Done::without_running(Final::Skipped("publishes".to_string()))];
        let seen = RefCell::new(Vec::new());
        publish(&dir, &entries, &files, &mut done, "home", &|folder| {
            seen.borrow_mut().push((fs::read_to_string(folder.join("azproxy.json")).ok(), folder.join("dist/index.html").is_file()));
            Ok("version 4".to_string())
        });
        (done[1].end.clone(), done[1].note.clone(), seen.into_inner())
    };
    let of = |file: Result<SiteFile, Unfit>| Files::from([("deploy".to_string(), file)]);
    let ours = SiteFile::There { text: "ours".to_string(), root: "dist".to_string() };
    assert_eq!(run(of(Ok(ours))), (Final::Passed, "version 4".to_string(), vec![(Some("ours".to_string()), true)]));
    let (end, note, _) = run(of(Ok(SiteFile::None { beside: Beside::Files(vec!["web/azproxy.json".to_string()]) })));
    assert!(end == Final::Passed && note.starts_with("version 4; ") && note.contains("web/azproxy.json"), "{note}");
    // nobody looked, the file does not fit, or a job made one: nothing is deployed
    fs::write(made.join("azproxy.json"), "theirs").unwrap();
    for files in [Files::new(), of(Err(Unfit::NotCommitted { file: "azproxy.json".to_string() })), without_a_file("deploy")] {
        let (end, _, seen) = run(files);
        assert!(matches!(&end, Final::Failed(why) if why.contains("azproxy.json")) && seen.is_empty(), "{end:?}");
    }
}

#[test]
fn what_azproxy_says_beside_a_good_deploy_is_kept() {
    let errors = "azproxy: line 3 of _redirects has no equal here\nsomething else\nazproxy: a note\n";
    assert_eq!(with_notes("version 4".to_string(), errors), "version 4; line 3 of _redirects has no equal here; a note");
    assert_eq!(with_notes(String::new(), ""), "");
    let many = "azproxy: x\n".repeat(MOST_NOTES + 2);
    assert!(with_notes("ok".to_string(), &many).ends_with("; and 2 more notes"));
}

#[test]
fn a_run_without_a_deploy_says_so_before_it_starts() {
    assert!(check(&[entry("site", &[], None)]).unwrap_err().contains("no job of this run deploys pages"));
}

#[test]
fn a_workflow_cannot_name_a_folder_of_this_machine_as_its_pages() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pages-outside-{}", std::process::id())));
    fs::create_dir_all(dir.join("art/site/ok")).unwrap();
    fs::create_dir_all(dir.join("private")).unwrap();
    for artifact in ["../../private".to_string(), dir.join("private").display().to_string(), "..".to_string(), String::new()] {
        let entries = [entry("site", &[], None), entry("deploy", &["site"], Some(Deploy { artifact: artifact.clone(), uploaded: Uploaded::NotKnown, wanted: true }))];
        let mut done = [Done { art: Some(dir.join("art/site")), ..Done::without_running(Final::Passed) }, Done::without_running(Final::Skipped("publishes".to_string()))];
        publish(&dir, &entries, &without_a_file("deploy"), &mut done, "home", &|folder| panic!("deployed {folder:?}"));
        assert!(matches!(&done[1].end, Final::Failed(why) if why.contains("no name of an artifact")), "{artifact:?}: {:?}", done[1].end);
    }
}

#[test]
fn a_site_takes_the_pages_with_its_key_and_says_what_it_did() {
    let site = |how: How| Site { host: "docs.example.org".to_string(), how, commit: Some("1f2e".to_string()) };
    assert_eq!(site(How::Preview).arguments(Path::new("/d")), ["deploy", "/d", "--site", "docs.example.org", "--key-stdin", "--json", "--commit", "1f2e", "--preview"]);
    assert!(!site(How::Live).arguments(Path::new("/d")).iter().any(|word| word == "--preview" || word == "--ask"));
    let good = |how: How, did: &str| site(how).said(true, &format!("{{\"site\":\"docs.example.org\",\"did\":\"{did}\",\"version\":14,\"link\":\"https://docs.example.org/x\",\"until\":1798000000,\"servers\":[]}}\n"), "");
    assert_eq!(good(How::Preview, "preview").unwrap(), "version 14 of docs.example.org is a preview: https://docs.example.org/x, until 2026-12-23T04:26:40Z");
    assert_eq!((good(How::Ask, "waits").unwrap(), good(How::Live, "live").unwrap()), ("version 14 of docs.example.org waits for your yes".to_string(), "version 14 of docs.example.org is live".to_string()));
    // a version that is live although a preview was asked for, and the other way round, is no success
    assert!(good(How::Preview, "live").is_err() && good(How::Live, "waits").is_err() && good(How::Live, "").is_err());
    assert_eq!(site(How::Live).said(false, "{\"site\":\"x\",\"error\":\"deploy-may-not\",\"message\":\"the key makes previews only\"}", "").unwrap_err(), "the key makes previews only");
    assert_eq!(site(How::Live).said(true, "", "boom\n").unwrap_err(), "azproxy deploy: boom");
}

#[test]
fn a_job_that_makes_the_pages_and_deploys_them_runs_and_is_deployed_after_it() {
    let flow = workflow::read("jobs:\n  all:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/upload-pages-artifact@v3\n      - uses: actions/deploy-pages@v4\n", "w.yml", &Options::default()).unwrap();
    assert!(uploads(&flow.jobs[0]) && is_own_deploy(&flow.jobs[0], 1) && !is_own_deploy(&flow.jobs[0], 0));
    let two = workflow::read(FLOW, "w.yml", &Options::default()).unwrap();
    assert!(!is_own_deploy(two.jobs.iter().find(|job| job.key == "deploy").unwrap(), 0));
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pages-one-{}", std::process::id())));
    fs::create_dir_all(dir.join("art/all/github-pages")).unwrap();
    let entries = [Entry { fate: Fate::Run, ..entry("all", &[], deploy_of(&flow, &flow.jobs[0])) }];
    let run = |end: Final, answer: Result<&str, &str>| {
        let mut done = [Done { art: Some(dir.join("art/all")), note: "approximated".to_string(), ..Done::without_running(end) }];
        let calls = RefCell::new(0);
        publish(&dir, &entries, &without_a_file("all"), &mut done, "a.example", &|_| {
            *calls.borrow_mut() += 1;
            answer.map(str::to_string).map_err(str::to_string)
        });
        (done[0].end.clone(), done[0].note.clone(), calls.into_inner())
    };
    assert_eq!(run(Final::Passed, Ok("version 2 is a preview")), (Final::Passed, "approximated; version 2 is a preview".to_string(), 1));
    assert!(matches!(run(Final::Passed, Err("no")), (Final::Failed(why), _, 1) if why.contains("not deployed: no")));
    assert_eq!(run(Final::Failed("exit 1".to_string()), Ok("")).2, 0);
}
