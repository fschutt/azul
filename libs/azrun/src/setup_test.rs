use std::path::{Path, PathBuf};

use super::*;
use crate::{
    client,
    testkit::{plan, rig, start, test_limits, version_dir, Rig},
};

const PASSWORD: &str = "correct-horse-\"battery\"/staple";

/// A step whose database is a folder: `site` is the site, `claim` who sets it up. It writes down each run, and what it was told.
static STEP: &str = r#"
db="$1"; read -r told; echo "$told" >> "$db/told"; ps -o args= -p $$ >> "$db/args"; env >> "$db/env"
case "$told" in
  *'"do":"check"'*) [ -e "$db/broken" ] && exit 9; [ -e "$db/foreign" ] && exit 5; [ -e "$db/site" ] && exit 0; [ -e "$db/claim" ] && exit 4; exit 3 ;;
  *'"do":"password"'*) [ -e "$db/elsewhere" ] && exit 4; echo x >> "$db/passwords"; echo "setup: the password is changed"; exit 0 ;;
esac
me=$(echo "$told" | sed 's/.*"holder":"\([0-9a-f]*\)".*/\1/')
[ -e "$db/site" ] && { echo "setup: it was there"; exit 5; }
mkdir "$db/claim" 2>/dev/null || [ "$(cat "$db/claim/by" 2>/dev/null)" = "$me" ] || exit 4
echo "$me" > "$db/claim/by"
echo x >> "$db/runs"
echo "the value is $told"
[ -e "$db/cut" ] && { rm "$db/cut"; kill -9 $$; }
[ -e "$db/slow" ] && sleep 1
touch "$db/site"
echo "setup: admin made"
"#;

fn step(rig: &Rig) -> (PathBuf, Setup) {
    let (script, db) = (rig.scratch.path().join("step.sh"), rig.scratch.path().join("db"));
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(&script, STEP).unwrap();
    let command = ["sh".to_string(), script.display().to_string(), db.display().to_string()].to_vec();
    (db, Setup { command, timeout_seconds: 20, values: vec!["title".to_string()], secrets: vec!["password".to_string()] })
}

fn begin(rig: &Rig, version: u64, setup: &Setup) -> Arc<Instance> {
    let mut plan = plan(rig, version, "memory_mb = 64", "");
    plan.run.setup = Some(setup.clone());
    start(rig, plan)
}

fn order(what: Do, id: &str, holder: &str) -> Order {
    Order {
        site: "blog.test".to_string(),
        version: 1,
        id: id.repeat(8),
        what,
        holder: holder.repeat(8),
        issued: 1_800_000_000,
        values: vec![("title".to_string(), "A blog".to_string())],
        secrets: vec![("password".to_string(), PASSWORD.to_string())],
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("not within 30 seconds: {what}");
}

fn lines(db: &Path, name: &str) -> usize {
    std::fs::read_to_string(db.join(name)).unwrap_or_default().lines().count()
}

#[test]
fn a_site_that_is_not_set_up_takes_no_request_and_starts_no_app() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    let instance = begin(&rig, 1, &setup);
    until("unset", || instance.state() == State::Unset);
    let refusal = instance.admit().map(|_| ()).unwrap_err();
    assert_eq!((refusal.status, refusal.text.as_str()), (503, "this site is not set up yet"));
    assert!(instance.port().is_none());
    until("a second look", || lines(&db, "told") >= 2);
    assert!(instance.state() == State::Unset && lines(&db, "runs") == 0, "nobody ordered it");
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

#[test]
fn an_order_sets_the_site_up_once_and_its_password_is_nowhere() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    let instance = begin(&rig, 1, &setup);
    until("unset", || instance.state() == State::Unset);
    instance.order(order(Do::Setup, "ab", "11")).unwrap();
    instance.order(order(Do::Setup, "ab", "11")).unwrap();
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    assert_eq!(lines(&db, "runs"), 1);
    let progress = instance.desk().progress();
    assert_eq!((progress.stage, progress.id.as_str(), progress.said.as_str()), (Stage::Done, "abababababababab", "admin made"));
    instance.order(order(Do::Setup, "cd", "11")).unwrap();
    assert_eq!((instance.desk().progress().stage, lines(&db, "runs")), (Stage::WasThere, 1), "a site that is there is left as it is");
    let told = std::fs::read_to_string(db.join("told")).unwrap();
    assert!(told.contains("correct-horse-"), "the step was told: {told}");
    let log = instance.logs().tail(1000).join("\n");
    assert!(log.contains("the value is") && !log.contains("correct-horse"), "{log}");
    for file in ["args", "env"] {
        assert!(!std::fs::read_to_string(db.join(file)).unwrap().contains("correct-horse"), "{file}");
    }
    assert!(!format!("{:?}", order(Do::Setup, "ab", "11")).contains("correct-horse"));
    assert!(!instance.view().to_string().contains("correct-horse"));
    instance.stop();
}

#[test]
fn two_servers_with_the_same_order_set_the_site_up_once() {
    let (one, two) = (rig(test_limits()), rig(test_limits()));
    let (db, setup) = step(&one);
    std::fs::write(db.join("slow"), "").unwrap();
    let (first, second) = (begin(&one, 1, &setup), begin(&two, 1, &setup));
    first.order(order(Do::Setup, "ab", "11")).unwrap();
    second.order(order(Do::Setup, "ab", "22")).unwrap();
    first.wait_ready(Duration::from_secs(60)).unwrap();
    second.wait_ready(Duration::from_secs(60)).unwrap();
    assert_eq!(lines(&db, "runs"), 1);
    first.stop();
    second.stop();
}

#[test]
fn a_setup_that_was_cut_off_goes_on_with_the_same_order() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("cut"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.order(order(Do::Setup, "ab", "11")).unwrap();
    until("the cut", || lines(&db, "runs") == 1);
    assert!(instance.state() != State::Ready, "half a site is closed");
    instance.wait_ready(Duration::from_secs(60)).unwrap();
    assert_eq!((lines(&db, "runs"), instance.desk().progress().stage), (2, Stage::Done));
    instance.stop();
}

#[test]
fn a_database_that_holds_something_else_or_does_not_answer_keeps_the_site_closed() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("broken"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.order(order(Do::Setup, "ab", "11")).unwrap();
    until("it waits", || instance.desk().progress().id == "abababababababab" && instance.state() == State::Unset);
    assert_eq!((instance.desk().progress().stage, lines(&db, "runs")), (Stage::Waits(For::Look), 0));
    std::fs::write(db.join("foreign"), "").unwrap();
    std::fs::remove_file(db.join("broken")).unwrap();
    until("it is refused", || instance.desk().progress().stage == Stage::Refused(Why::Foreign));
    assert_eq!((lines(&db, "runs"), instance.state()), (0, State::Unset));
    instance.stop();
}

#[test]
fn a_new_password_needs_a_running_site_and_leaves_it_running() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    let instance = begin(&rig, 1, &setup);
    until("unset", || instance.state() == State::Unset);
    assert_eq!(instance.order(order(Do::Password, "cd", "11")).unwrap_err().0, 409);
    instance.order(order(Do::Setup, "ab", "11")).unwrap();
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    instance.order(order(Do::Password, "cd", "11")).unwrap();
    instance.order(order(Do::Password, "cd", "11")).unwrap();
    until("the password", || instance.desk().progress().stage == Stage::Done && instance.desk().progress().id == "cdcdcdcdcdcdcdcd");
    assert_eq!((lines(&db, "passwords"), instance.state()), (1, State::Ready));
    instance.stop();
}

#[test]
fn a_new_password_that_another_server_is_at_is_not_refused() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("site"), "").unwrap();
    std::fs::write(db.join("elsewhere"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    instance.order(order(Do::Password, "cd", "11")).unwrap();
    until("it waits", || instance.desk().progress().stage == Stage::Waits(For::OtherServer));
    std::fs::remove_file(db.join("elsewhere")).unwrap();
    instance.order(order(Do::Password, "cd", "11")).unwrap();
    until("it is done", || instance.desk().progress().stage == Stage::Done);
    assert!(std::fs::read_to_string(db.join("told")).unwrap().contains("\"issued\":1800000000"));
    instance.stop();
}

#[test]
fn an_app_that_crashed_is_not_started_again_on_a_database_that_is_empty_now() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("site"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    std::fs::remove_file(db.join("site")).unwrap();
    let pid = instance.view()["pid"].as_u64().unwrap();
    assert!(std::process::Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap().success());
    until("closed", || instance.state() == State::Unset);
    assert!(instance.port().is_none() && instance.admit().is_err());
    std::fs::write(db.join("site"), "").unwrap();
    until("open again", || instance.state() == State::Ready);
    instance.stop();
}

#[test]
fn an_order_names_only_what_the_step_takes_and_a_refusal_shows_no_value() {
    let good = order(Do::Setup, "ab", "11");
    assert_eq!(Order::from_json(&good.to_json()).unwrap(), good);
    let setup = Setup { command: vec!["sh".to_string()], timeout_seconds: 20, values: vec!["title".to_string()], secrets: vec!["password".to_string()] };
    assert!(good.check(&setup).is_ok());
    let mut other = good.clone();
    other.values.push(("titel".to_string(), "x".to_string()));
    assert_eq!(other.check(&setup).unwrap_err(), "the setup of this version takes no \"titel\"");
    let mut large = good.clone();
    large.secrets[0].1 = "s3cret".repeat(4000);
    for text in [large.to_json(), good.to_json().replace("\"do\":\"setup\"", "\"do\":\"check\""), good.to_json().replace("blog.test", "../etc"), "{".to_string() + PASSWORD] {
        let why = Order::from_json(&text).unwrap_err();
        assert!(!why.contains("s3cret") && !why.contains("correct-horse"), "{why}");
    }
}

#[test]
fn every_stage_has_a_word_of_its_own_and_a_strange_word_is_no_good_end() {
    for (at, stage) in STAGES.iter().enumerate() {
        assert_eq!(Stage::from_word(stage.word()), *stage);
        assert!(STAGES[..at].iter().all(|other| other.word() != stage.word()), "{}", stage.word());
    }
    for word in ["", "Done", "done ", "finished", Stage::NotKnown.word()] {
        assert_eq!(Stage::from_word(word), Stage::NotKnown, "{word}");
    }
    assert!(!Stage::NotKnown.is_over() && Stage::NoAnswer(Silence::MaybeDone).is_over());
    assert_eq!([Some(SET_UP), Some(EMPTY), Some(BUSY), Some(TAKEN), Some(1), Some(139), None].map(Answer::of), [Answer::SetUp, Answer::Empty, Answer::Busy, Answer::Taken, Answer::No, Answer::No, Answer::Silent]);
}

#[test]
fn php_never_writes_the_arguments_of_a_call_into_an_error() {
    let words = words(&["php".to_string(), "-c".to_string(), "/app/azrun.ini".to_string(), "/app/setup.php".to_string()]);
    assert_eq!(words[..5], ["php", "-d", "zend.exception_ignore_args=1", "-d", "display_errors=0"]);
    assert_eq!(words.last().unwrap(), "/app/setup.php");
}

#[test]
fn the_call_over_the_socket_sets_a_site_up() {
    let running = crate::testkit::running(test_limits());
    let (db, setup) = step(&running.rig);
    let extra = format!("setup = {{ command = [\"sh\", {:?}, {:?}], timeout_seconds = 20, values = [\"title\"], secrets = [\"password\"] }}", setup.command[1], setup.command[2]);
    let dir = version_dir(&running.rig, 1, "memory_mb = 64", &extra, "");
    let body = json!({ "site": "blog.test", "version": 1, "dir": dir.display().to_string(), "mode": "live", "secrets": { "APP_SECRET": "s3cret-value" } }).to_string();
    assert_eq!(client::post_json(&running.socket, "/v1/version", &body).unwrap().status, 200);
    let state = || client::get(&running.socket, "/v1/state?site=blog.test").unwrap().json().unwrap()["sites"]["blog.test"].clone();
    until("unset", || state()["versions"][0]["state"] == "unset");
    assert!(state()["live"].is_null());
    let reply = client::post_json(&running.socket, "/v1/setup", &order(Do::Setup, "ab", "11").to_json()).unwrap();
    assert_eq!(reply.status, 200, "{}", reply.text());
    until("live", || state()["live"] == 1);
    assert_eq!((state()["versions"][0]["setup"]["state"].as_str(), lines(&db, "runs")), (Some("done"), 1));
}
