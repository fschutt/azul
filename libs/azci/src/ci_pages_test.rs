use std::{cell::RefCell, fs, path::PathBuf};

use super::*;
use crate::{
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
    let of = |key: &str| deploy_of(flow.jobs.iter().find(|j| j.key == key).unwrap());
    assert_eq!(of("site"), None);
    assert_eq!(of("deploy"), Some(Deploy { artifact: "github-pages".to_string(), wanted: true }));
    assert_eq!(of("later"), Some(Deploy { artifact: "docs".to_string(), wanted: false }));
}

#[test]
fn a_target_is_a_network_and_a_host() {
    assert_eq!(Target::parse("home", None).unwrap(), Target { network: "home".to_string(), site: None, percent: None });
    assert_eq!(Target::parse("home/www.example.org", Some(5)).unwrap().arguments(Path::new("/d")), ["deploy", "/d", "--network", "home", "--site", "www.example.org", "--percent", "5"]);
    for bad in ["", "/x", "home/", "--root", "a b", "home/--root"] {
        assert!(Target::parse(bad, None).is_err(), "{bad:?}");
    }
}

/// A run of `site` and `deploy`: `site` ended as `end`, and made the artifacts `made`.
fn publish_with(name: &str, end: Final, made: &[&str], wanted: bool, answer: Result<&str, &str>) -> (Done, Vec<Vec<String>>) {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pages-{name}-{}", std::process::id())));
    for artifact in made {
        fs::create_dir_all(dir.join("art/site").join(artifact)).unwrap();
    }
    let entries = [entry("site", &[], None), entry("deploy", &["site"], Some(Deploy { artifact: "github-pages".to_string(), wanted }))];
    let art = (!made.is_empty()).then(|| dir.join("art/site"));
    let mut done = [Done { art, ..Done::without_running(end) }, Done::without_running(Final::Skipped("publishes".to_string()))];
    let calls = RefCell::new(Vec::new());
    publish(&dir, &entries, &mut done, &Target::parse("home", None).unwrap(), &|args| {
        calls.borrow_mut().push(args.to_vec());
        answer.map(str::to_string).map_err(str::to_string)
    });
    (done[1].clone(), calls.into_inner())
}

#[test]
fn the_pages_are_deployed_once_when_what_they_need_passed() {
    let (done, calls) = publish_with("good", Final::Passed, &["github-pages"], true, Ok("version 4 is on 2 servers"));
    assert_eq!((done.end, done.note.as_str()), (Final::Passed, "version 4 is on 2 servers"));
    assert_eq!(calls.len(), 1);
    assert!(calls[0][1].ends_with("art/site/github-pages"), "{calls:?}");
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
fn a_run_without_a_deploy_says_so_before_it_starts() {
    assert!(check(&[entry("site", &[], None)]).unwrap_err().contains("no job of this run deploys pages"));
}

#[test]
fn a_workflow_cannot_name_a_folder_of_this_machine_as_its_pages() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pages-outside-{}", std::process::id())));
    fs::create_dir_all(dir.join("art/site/ok")).unwrap();
    fs::create_dir_all(dir.join("private")).unwrap();
    for artifact in ["../../private".to_string(), dir.join("private").display().to_string(), "..".to_string(), String::new()] {
        let entries = [entry("site", &[], None), entry("deploy", &["site"], Some(Deploy { artifact: artifact.clone(), wanted: true }))];
        let mut done = [Done { art: Some(dir.join("art/site")), ..Done::without_running(Final::Passed) }, Done::without_running(Final::Skipped("publishes".to_string()))];
        publish(&dir, &entries, &mut done, &Target::parse("home", None).unwrap(), &|args| panic!("deployed {args:?}"));
        assert!(matches!(&done[1].end, Final::Failed(why) if why.contains("no name of an artifact")), "{artifact:?}: {:?}", done[1].end);
    }
}
