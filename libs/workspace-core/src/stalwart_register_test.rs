use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::{config_plan, drift_word, script_for_mode, Mode, Release, Spec, StepId},
};

fn spec() -> Spec {
    Spec::new("example.org", Release::default(), &Limits::default()).unwrap()
}

fn script(mode: Mode) -> String {
    script_for_mode(StepId::Configure, &spec(), "x86_64-unknown-linux-musl", mode).unwrap().script
}

#[test]
fn a_new_server_is_set_up_with_the_address_closed() {
    assert!(!config_plan(&spec(), true).contains("allowedEndpoints"), "the plan is applied without a question, the rule is not");
    let read = plan_line();
    assert_eq!((read["object"].as_str(), read["@type"].as_str()), (Some("Http"), Some("update")));
    let rule = &read["value"]["allowedEndpoints"];
    assert_eq!((rule["match"]["0"]["if"].as_str(), rule["match"]["0"]["then"].as_str(), rule["else"].as_str()), (Some(RULE), Some("404"), Some("200")));
}

#[test]
fn a_look_says_it_and_changes_nothing_and_an_apply_closes_it() {
    let look = script(Mode::Check);
    assert!(look.contains("AZ-DRIFT=register:open"));
    // the text of the look and of the apply is the same script: a look ends before the first change
    let done = &look[..look.find("REPAIRED=0").unwrap()];
    assert!(look.contains("MODE=check\n") && done.trim_end().ends_with("fi"), "{done}");
    assert!(!done.contains("cli apply") && !done.contains("cli create"), "{done}");
    let apply = script(Mode::Apply);
    let done = &apply[..apply.find("with-certificate.ndjson").unwrap()];
    assert!(done.contains("cli apply --file") && done.contains("Action/ReloadSettings"), "{done}");
    assert_eq!(drift_word("register:open").key, "azworkspace-drift-register");
}

/// A server for the scripts: the stored rule is in a file, the rule that counts in another one, which the reload writes.
#[cfg(unix)]
struct Bed(azul_storage::testing::TempDir);

#[cfg(unix)]
impl Bed {
    fn new(stored: &str) -> Bed {
        let bed = Bed(azul_storage::testing::TempDir::new("register"));
        std::fs::write(bed.0.path().join("stored"), stored).unwrap();
        std::fs::write(bed.0.path().join("counts"), stored).unwrap();
        bed
    }

    /// Runs `part`; with `broken` the reload fails. Returns the exit code and everything that was said.
    fn run(&self, part: &str, broken: bool) -> (i32, String) {
        let at = self.0.path().display();
        let text = format!(
            r#"set -eu
TMP='{at}'; DRIFT=0; REPAIRED=0
cli() {{
  case "$1 $2" in
    'get Http') cat '{at}/stored' ;;
    'apply --file') printf '{{"allowedEndpoints": %s, "id": "singleton"}}' "$(sed 's/.*"allowedEndpoints"://; s/}}}}$//' "$3")" > '{at}/stored' ;;
    'update Http') printf '%s' "$4" > '{at}/stored' ;;
    'create Action/ReloadSettings') {reload} ;;
    *) echo "not expected: $*" >&2; return 9 ;;
  esac
}}
{part}
echo "REPAIRED=$REPAIRED"
"#,
            reload = if broken { "return 1".to_string() } else { format!("cp '{at}/stored' '{at}/counts'") },
        );
        let out = std::process::Command::new("sh").arg("-c").arg(text).output().unwrap();
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn holds(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.path().join(file)).unwrap()
    }

    fn open(&self) -> bool {
        self.run(&look(), false).1.contains("AZ-DRIFT=register:open")
    }
}

/// The answers of a real 1.3.2 (2026-12-21).
#[cfg(unix)]
const NO_RULE: &str = r#"{"allowedEndpoints":{"match":{},"else":"200"},"id":"singleton"}"#;
#[cfg(unix)]
const OUR_RULE: &str = r#"{"allowedEndpoints":{"match":{"0":{"if":"starts_with(path, '/auth/register')","then":"404"}},"else":"200"},"id":"singleton"}"#;
#[cfg(unix)]
const OWN_RULE: &str = r#"{"allowedEndpoints":{"match":{"0":{"if":"starts_with(path, '/admin')","then":"403"}},"else":"200"},"id":"singleton"}"#;

#[cfg(unix)]
#[test]
fn only_a_server_without_any_rule_is_open() {
    assert!(Bed::new(NO_RULE).open());
    assert!(!Bed::new(OUR_RULE).open());
    assert!(!Bed::new(OWN_RULE).open(), "a rule of the owner stays");
    assert!(!Bed::new("").open(), "a server that does not answer is no finding");
}

#[cfg(unix)]
#[test]
fn a_repair_closes_the_address_and_leaves_a_rule_of_the_owner() {
    let bed = Bed::new(NO_RULE);
    let (code, said) = bed.run(&repair(), false);
    assert!(code == 0 && said.contains("REPAIRED=1"), "{said}");
    assert!(bed.holds("counts").contains("/auth/register") && !bed.open());
    let bed = Bed::new(OWN_RULE);
    assert_eq!(bed.run(&repair(), true).0, 0, "nothing is loaded for a rule that is not ours");
    assert_eq!(bed.holds("stored"), OWN_RULE);
}

#[cfg(unix)]
#[test]
fn a_reload_that_fails_is_never_taken_for_done() {
    let bed = Bed::new(NO_RULE);
    let (code, said) = bed.run(&repair(), true);
    assert!(code == 1 && !said.contains("REPAIRED="), "{said}");
    assert!(bed.open(), "the next look still says it");
    assert!(bed.run(&repair(), false).1.contains("REPAIRED=1") && bed.holds("counts").contains("/auth/register"));
    // the connection broke between the rule and the reload: the next press loads it
    let bed = Bed::new(NO_RULE);
    std::fs::write(bed.0.path().join("stored"), OUR_RULE).unwrap();
    assert_eq!(bed.run(&repair(), false).0, 0);
    assert_eq!(bed.holds("counts"), OUR_RULE);
}

#[cfg(unix)]
#[test]
fn a_set_up_of_a_server_that_is_down_leaves_a_rule_of_the_owner() {
    let bed = Bed::new(OWN_RULE);
    assert_eq!((bed.run(&first(), false).0, bed.holds("stored")), (0, OWN_RULE.to_string()));
    let bed = Bed::new(NO_RULE);
    assert_eq!(bed.run(&first(), false).0, 0);
    assert!(bed.holds("stored").contains("/auth/register"));
    assert_eq!(Bed::new("").run(&first(), false).0, 1, "no answer is no yes");
    // and the script of the set-up asks that way, after its plan
    let apply = script(Mode::Apply);
    let plan = apply.find("cli apply --file \"$PLAN\"\n").unwrap();
    assert!(apply[plan..].contains("register.ndjson") && !apply[..plan].contains("register.ndjson"));
}
