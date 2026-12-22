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
fn a_job_reads_the_secrets_that_its_texts_name() {
    let flow = flow();
    assert_eq!(read_by(job(&flow, "deploy")).into_iter().collect::<Vec<_>>(), ["API", "DEPLOY"]);
    assert_eq!(read_by(job(&flow, "paste")).into_iter().collect::<Vec<_>>(), ["API"]);
    assert_eq!(read_by(job(&flow, "either")).into_iter().collect::<Vec<_>>(), ["API"]);
    let more = workflow::read(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/checkout@v4\n        with:\n          token: ${{ secrets.PAT }}\n  b:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: acme/thing@v1\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: gh x ${{ github.token }}\n",
        "w.yml",
        &Options::default(),
    )
    .unwrap();
    let of = |key: &str| read_by(job(&more, key)).into_iter().collect::<Vec<_>>();
    assert_eq!((of("a"), of("b"), of("c")), (vec!["PAT".to_string()], vec!["GITHUB_TOKEN".to_string()], vec!["GITHUB_TOKEN".to_string()]));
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

#[test]
fn a_mark_with_something_else_than_a_name_is_text_of_the_shell() {
    let value = "fix \u{1}x}\"; echo INJECTED; : \"${x\u{2} end";
    assert_eq!(shell_value(value), "'fix ''x}\"; echo INJECTED; : \"${x'' end'");
    assert!(marked_in([value, "\u{1}\u{2}", "\u{1}9A\u{2}"].into_iter()).is_empty());
    assert_eq!(marked_in(["\u{1}KEY\u{2}"].into_iter()).into_iter().collect::<Vec<_>>(), ["KEY"]);
    assert_eq!(foreign("a\u{1}KEY\u{2}"), "a\u{fffd}KEY\u{fffd}");
}
