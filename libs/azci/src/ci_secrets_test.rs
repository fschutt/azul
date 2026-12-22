use super::*;
use crate::workflow::{self, Options};

const FLOW: &str = "jobs:
  deploy:
    runs-on: ubuntu-22.04
    env:
      TOKEN: ${{ secrets.DEPLOY }}
    steps:
      - run: ./send
        env:
          HEADER: 'Bearer ${{ secrets.API }}'
  paste:
    runs-on: ubuntu-22.04
    steps:
      - run: curl -H ${{ secrets.API }}
        env:
          API: ${{ secrets.API }}
  either:
    runs-on: ubuntu-22.04
    steps:
      - run: ls
        env:
          KEY: ${{ secrets.API || 'none' }}
";

fn flow() -> Workflow {
    workflow::read(FLOW, "w.yml", &Options::default()).unwrap()
}

fn job<'a>(flow: &'a Workflow, key: &str) -> &'a Job {
    flow.jobs.iter().find(|j| j.key == key).unwrap()
}

#[test]
fn a_job_reads_the_secrets_of_its_env_and_a_pasted_one_is_not_served() {
    let flow = flow();
    assert_eq!(read_by(job(&flow, "deploy")).into_iter().collect::<Vec<_>>(), ["API", "DEPLOY"]);
    assert!(read_by(job(&flow, "paste")).is_empty(), "the script pastes it into a file");
    assert!(read_by(job(&flow, "either")).is_empty(), "an expression that is more than the name is not filled");
}

#[test]
fn a_marked_secret_becomes_a_variable_of_the_shell_and_never_its_value() {
    let mut flow = flow();
    mark(&mut flow, &["API".to_string()]);
    let step = &job(&flow, "deploy").steps[0];
    let word = shell_value(&step.env_open["HEADER"]);
    assert_eq!(word, format!("{}\"${{API}}\"", quote("Bearer ")));
    assert!(job(&flow, "deploy").env_open["TOKEN"].contains("${{"), "a secret that was not given stays open");
    assert_eq!(shell_value("a b"), quote("a b"));
    assert_eq!(shell_value(""), quote(""));
}

#[cfg(unix)]
#[test]
fn the_shell_fills_the_value_whatever_is_in_it() {
    let secret = "a'b\"c $HOME `id` \\ end";
    let word = shell_value(&format!("x{OPEN}API{CLOSE}y"));
    let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {word}")).env("API", secret).output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("x{secret}y"));
}

#[test]
fn a_step_gets_the_secrets_its_env_reads_and_no_other() {
    let mut flow = flow();
    mark(&mut flow, &["API".to_string(), "DEPLOY".to_string()]);
    let values = &job(&flow, "deploy").steps[0].env_open;
    let names = marked_in(values.values().map(String::as_str));
    assert_eq!(names.iter().collect::<Vec<_>>(), ["API"]);
    let pack = b"API\0one\0DEPLOY\0two\0";
    assert_eq!(&only(pack, &names).unwrap()[..], b"API\0one\0");
    assert!(only(pack, &BTreeSet::new()).unwrap().is_empty());
    assert_eq!(marked_in(["plain", "a\u{1}X\u{2}b\u{1}Y\u{2}"].into_iter()).len(), 2);
}
