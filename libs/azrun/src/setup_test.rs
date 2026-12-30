use std::path::{Path, PathBuf};

use super::*;
use crate::{
    client,
    jobs::Schedule,
    testkit::{plan, rig, start, test_limits, version_dir, Rig},
};

const PASSWORD: &str = "correct-horse-\"battery\"/staple";

/// A step whose database is a folder: `site` is the site, `claim` who sets it up. It writes down each run, and what it was told.
static STEP: &str = r#"
db="$1"; read -r told; echo "$told" >> "$db/told"; ps -o args= -p $$ >> "$db/args"; env >> "$db/env"
case "$told" in
  *'"do":"check"'*) [ -e "$db/stuck" ] && exec sleep 600; [ -e "$db/broken" ] && exit 9; [ -e "$db/foreign" ] && exit 5; [ -e "$db/site" ] && exit 0; [ -e "$db/claim" ] && exit 4; exit 3 ;;
  *'"do":"password"'*) [ -e "$db/elsewhere" ] && exit 4; echo x >> "$db/passwords"; echo "setup: the password is changed"; exit 0 ;;
esac
me=$(echo "$told" | sed 's/.*"holder":"\([0-9a-f]*\)".*/\1/'); id=$(echo "$told" | sed 's/.*"id":"\([0-9a-f]*\)".*/\1/')
[ -e "$db/mute" ] && { echo "setup: the database is off"; exit 1; }
[ -e "$db/site" ] && { [ "$(cat "$db/site")" = "$id" ] && exit 0; echo "setup: it was there"; exit 5; }
mkdir "$db/claim" 2>/dev/null || [ "$(cat "$db/claim/by" 2>/dev/null)" = "$me" ] || exit 4
echo "$me" > "$db/claim/by"
echo x >> "$db/runs"
echo "the value is $told"
[ -e "$db/cut" ] && { rm "$db/cut"; kill -9 $$; }
[ -e "$db/slow" ] && sleep 1
echo "$id" > "$db/site"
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
    let refusal = instance.enter().map(|_| ()).unwrap_err();
    assert_eq!((refusal.status, refusal.text.as_str()), (503, "this site is not set up yet"));
    assert!(instance.port().is_none());
    until("a second look", || lines(&db, "told") >= 2);
    assert!(instance.state() == State::Unset && lines(&db, "runs") == 0, "nobody ordered it");
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(10)));
}

/// A look changes nothing, so the copy of the folders to another network does not wait for it. This one would take the 20 seconds that a step has.
#[test]
fn a_look_whether_the_site_is_set_up_ends_when_the_folders_are_copied() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("stuck"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    until("a look", || lines(&db, "env") > 0);
    let began = Instant::now();
    assert_eq!(instance.site.works.close(), Ok(()));
    until("the look is over", || instance.site.works.wait_ended(Duration::ZERO));
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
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
    until("the answer", || instance.desk().progress().stage == Stage::WasThere);
    assert_eq!((instance.desk().progress().id.as_str(), lines(&db, "runs"), instance.state()), ("cdcdcdcdcdcdcdcd", 1, State::Ready), "a site that is there is left as it is");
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
    until("both did it", || [&first, &second].iter().all(|one| one.desk().progress().stage == Stage::Done));
    assert_eq!(lines(&db, "runs"), 1);
    first.stop();
    second.stop();
}

/// A server that is there already gets the order that another one has carried out: the password of it is the one of the site.
#[test]
fn an_order_to_a_site_that_answers_is_judged_by_the_database_and_not_by_the_app() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("site"), "abababababababab\n").unwrap();
    std::fs::write(db.join("mute"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    let stage = || instance.desk().progress().stage;
    instance.order(order(Do::Setup, "ab", "22")).unwrap();
    until("nobody can say", || stage() == Stage::Waits(For::Look));
    std::fs::remove_file(db.join("mute")).unwrap();
    instance.order(order(Do::Setup, "ab", "22")).unwrap();
    until("it was this order", || stage() == Stage::Done);
    instance.order(order(Do::Setup, "cd", "22")).unwrap();
    until("another one was not", || stage() == Stage::WasThere);
    assert_eq!((lines(&db, "runs"), instance.state()), (0, State::Ready));
    instance.stop();
}

#[test]
fn a_version_that_stops_in_the_middle_leaves_the_order_to_the_next_one() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("slow"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.order(order(Do::Setup, "ab", "11")).unwrap();
    until("it runs", || lines(&db, "runs") == 1);
    instance.stop();
    assert!(instance.wait_ended(Duration::from_secs(20)));
    assert_eq!(instance.desk().progress().stage, Stage::Waits(For::Version));
    std::fs::remove_file(db.join("slow")).unwrap();
    let next = begin(&rig, 2, &setup);
    next.order(order(Do::Setup, "ab", "11")).unwrap();
    next.wait_ready(Duration::from_secs(60)).unwrap();
    until("it is done", || next.desk().progress().stage == Stage::Done);
    next.stop();
}

#[test]
fn an_order_that_came_while_the_app_started_does_not_stay_with_its_secrets() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    std::fs::write(db.join("site"), "").unwrap();
    let instance = begin(&rig, 1, &setup);
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    instance.desk().put(order(Do::Setup, "ab", "11"), true);
    instance.take_what_is_left();
    until("the answer", || instance.desk().progress().stage == Stage::WasThere);
    assert!(instance.desk().take().is_none() && !instance.desk().has_new_order());
    instance.stop();
}

/// Each try is a start of the engine beside the app of a site that is live.
#[test]
fn an_order_that_has_to_wait_is_tried_less_and_less_often() {
    let desk = Desk::default();
    let pauses: Vec<u64> = (0..8).map(|_| desk.pause_beside("ab").as_secs()).collect();
    assert_eq!(pauses, [5, 10, 20, 40, 80, 160, 320, 320]);
    assert_eq!(desk.pause_beside("cd").as_secs(), 5, "another order begins anew");
    // The pause of the first one ends while the second is there.
    desk.say(Stage::Done, "cd", "");
    desk.say_the_end(Stage::Waits(For::Look), "ab", "");
    assert_eq!((desk.progress().stage, desk.progress().id.as_str()), (Stage::Done, "cd"));
    desk.say_the_end(Stage::Waits(For::Look), "cd", "");
    assert_eq!(desk.progress().stage, Stage::Waits(For::Look));
}

#[test]
fn no_job_of_the_clock_runs_while_the_site_is_closed() {
    let rig = rig(test_limits());
    let (db, setup) = step(&rig);
    let mut plan = plan(&rig, 1, "memory_mb = 64", "");
    let command = ["sh", "-c", "echo x >> \"$1/backups\"", "sh", &db.display().to_string()].map(str::to_string).to_vec();
    plan.run.jobs = vec![Job { name: "backup".to_string(), command, when: When::Every(1), timeout_seconds: 20 }];
    plan.run.setup = Some(setup);
    let instance = start(&rig, plan);
    until("unset", || instance.state() == State::Unset);
    let schedule = Schedule::start(&instance, Duration::from_secs(1), None);
    until("its time has come", || instance.view()["jobs"][0]["last"] == "not-started");
    assert!(!db.join("backups").exists());
    std::fs::write(db.join("site"), "").unwrap();
    until("the site is there", || lines(&db, "backups") > 0);
    schedule.stop();
    instance.stop();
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
    assert!(azul_testroom::signal(u32::try_from(pid).unwrap(), 9));
    until("closed", || instance.state() == State::Unset);
    assert!(instance.port().is_none() && instance.enter().is_err());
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
    assert_eq!(client::post_json(&running.socket, &running.network, "/v1/version", &body).unwrap().status, 200);
    let state = || client::get(&running.socket, &running.network, "/v1/state?site=blog.test").unwrap().json().unwrap()["sites"]["blog.test"].clone();
    until("unset", || state()["versions"][0]["state"] == "unset");
    assert!(state()["live"].is_null());
    let reply = client::post_json(&running.socket, &running.network, "/v1/setup", &order(Do::Setup, "ab", "11").to_json()).unwrap();
    assert_eq!(reply.status, 200, "{}", reply.text());
    until("live", || state()["live"] == 1);
    assert_eq!((state()["versions"][0]["setup"]["state"].as_str(), lines(&db, "runs")), (Some("done"), 1));
}

#[test]
fn a_step_that_ends_with_no_code_of_its_own_did_not_do_it_and_one_that_was_ended_is_silent() {
    assert_eq!([Some(SET_UP), Some(EMPTY), Some(BUSY), Some(TAKEN), Some(1), Some(139), Some(UNSURE), None].map(Answer::of), [Answer::SetUp, Answer::Empty, Answer::Busy, Answer::Taken, Answer::No, Answer::No, Answer::Silent, Answer::Silent]);
}
