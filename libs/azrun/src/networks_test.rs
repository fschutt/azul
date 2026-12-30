use std::{fs, path::Path, sync::Arc, time::Duration};

use super::*;
use crate::{
    client,
    network::HEADER,
    plan::Mode,
    testkit::{announce, live, network, plan_full, rig, running, test_limits, Rig},
    works::Kind,
};

fn networks(rig: &Rig) -> Arc<Networks> {
    Networks::new(rig.ctx.in_the_home(rig.ctx.home.clone()), SdtMode::Author)
}

fn until(what: &str, mut is: impl FnMut() -> bool) {
    for _ in 0..600 {
        if is() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

/// Starts version `version` of `blog.test` in `network` and waits until it is live.
fn starts(networks: &Networks, rig: &Rig, network: &Network, version: u64) {
    let runner = networks.of(network).unwrap();
    runner.add(plan_full(rig, version, Mode::Live, "memory_mb = 64", "", "")).unwrap();
    until("the version to be live", || runner.lookup("blog.test", None).is_ok());
}

/// Asks until the copy is no longer being made.
fn brought(networks: &Arc<Networks>, to: &Network, from: &Network) -> Brings {
    let mut last = Brings::Copying;
    until("the copy", || {
        last = networks.bring(to, from, "blog.test").unwrap();
        last != Brings::Copying
    });
    last
}

fn folder(rig: &Rig, network: &Network, name: &str) -> PathBuf {
    rig.ctx.home.join(FOLDER).join(network.as_str()).join("mounts/blog.test").join(name)
}

fn write(at: &Path, text: &str) {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

#[test]
fn the_same_host_in_two_networks_has_two_apps_with_folders_of_their_own() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    starts(&networks, &rig, &old, 1);
    starts(&networks, &rig, &new, 1);
    let of = |network: &Network| networks.of(network).unwrap().lookup("blog.test", None).unwrap();
    let (first, second) = (of(&old), of(&new));
    assert!(!Arc::ptr_eq(&first, &second));
    let hosts = |instance: &crate::instance::Instance| instance.mounts().iter().map(|path| path.host.clone()).filter(|path| path.starts_with(&rig.ctx.home)).collect::<Vec<_>>();
    assert!(!hosts(&first).is_empty() && hosts(&first).iter().all(|path| path.starts_with(rig.ctx.home.join(FOLDER).join(old.as_str()))), "{:?}", hosts(&first));
    assert!(hosts(&second).iter().all(|path| path.starts_with(rig.ctx.home.join(FOLDER).join(new.as_str()))), "{:?}", hosts(&second));
    assert!(first.run_dir() != second.run_dir());
    networks.of(&new).unwrap().stop_version("blog.test", 1).unwrap();
    assert!(second.wait_ended(Duration::from_secs(20)));
    assert!(of(&old).is_running(), "an order in one network does nothing in the other");
    networks.shutdown();
    assert!(!first.is_running());
    assert_eq!(networks.of(&network(3)).err().unwrap().status, 503, "nothing starts any more");
}

#[test]
fn the_most_versions_of_the_runner_are_counted_over_all_networks() {
    let rig = rig(Limits { instances: 2, ..test_limits() });
    let networks = networks(&rig);
    starts(&networks, &rig, &network(1), 1);
    starts(&networks, &rig, &network(2), 1);
    let error = networks.of(&network(3)).unwrap().add(plan_full(&rig, 1, Mode::Live, "memory_mb = 64", "", "")).unwrap_err();
    assert!(error.status == 429 && error.text.contains("runs 2 versions"), "{error:?}");
    networks.shutdown();
}

#[test]
fn what_waits_to_be_deleted_goes_in_a_network_that_nobody_names_any_more_too() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let left = rig.ctx.home.join(FOLDER).join(network(7).as_str());
    fs::create_dir_all(left.join("gone/1/uploads")).unwrap();
    fs::write(left.join("gone/1/uploads/a.png"), "picture").unwrap();
    fs::create_dir_all(left.join("mounts/blog.test")).unwrap();
    networks.empty_the_others();
    assert_eq!(fs::read_dir(left.join("gone")).unwrap().count(), 0);
    assert!(left.join("mounts/blog.test").exists() && !networks.knows(&network(7)), "nothing else goes, and no runner begins");
    networks.shutdown();
}

#[test]
fn a_call_or_a_visitor_that_names_no_network_is_refused() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let ask = |target: &str, headers: &[(&str, &str)]| client::call(&running.socket, "GET", target, headers, b"", Duration::from_secs(10)).unwrap();
    for target in ["/v1/logs?site=blog.test", "/v1/state?site=blog.test", "/v1/files?site=blog.test&folder=db"] {
        assert_eq!(ask(target, &[]).status, 400, "{target}");
        for name in ["", "..", "0123.1", "../../mounts"] {
            assert_eq!(ask(target, &[(HEADER, name)]).status, 400, "{target} {name:?}");
        }
    }
    let visitor = ask("/pid", &[("X-Azrun-Site", "blog.test")]);
    assert_eq!((visitor.status, visitor.header(crate::forward::REFUSAL_HEADER)), (400, Some("not-known")), "{}", visitor.text());
    assert_eq!(ask("/pid", &[("X-Azrun-Site", "blog.test"), (HEADER, running.network.as_str())]).status, 200);
    // The site is in the other network only.
    assert_eq!(ask("/v1/state?site=blog.test", &[(HEADER, network(9).as_str())]).status, 404);
    let all = ask("/v1/state", &[]).json().unwrap();
    assert_eq!(all["networks"][running.network.as_str()]["sites"]["blog.test"]["live"], 1, "{all}");
    assert_eq!(all["networks"][network(9).as_str()]["sites"], serde_json::json!({}));
}

#[test]
fn the_uploads_come_over_and_the_old_ones_stay_as_they_are() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    starts(&networks, &rig, &old, 4);
    write(&folder(&rig, &old, "db").join("2026/a.png"), "picture");
    write(&folder(&rig, &old, "cache@v4").join("made"), "of version 4");
    // The new version has made its empty folder already.
    fs::create_dir_all(folder(&rig, &new, "db").join("2026")).unwrap();
    let app = networks.of(&old).unwrap().lookup("blog.test", None).unwrap();
    assert_eq!(networks.bring(&new, &old, "blog.test").unwrap(), Brings::Copying);
    assert_eq!(brought(&networks, &new, &old), Brings::Done { files: 1 });
    assert!(!app.is_running(), "a database is copied when nobody writes to it");
    assert_eq!(fs::read_to_string(folder(&rig, &new, "db").join("2026/a.png")).unwrap(), "picture");
    assert!(!folder(&rig, &new, "cache@v4").exists(), "the folder of one version belongs to no other one");
    assert_eq!(fs::read_to_string(folder(&rig, &old, "db").join("2026/a.png")).unwrap(), "picture");
    let error = networks.of(&old).unwrap().add(plan_full(&rig, 5, Mode::Live, "memory_mb = 64", "", "")).unwrap_err();
    assert_eq!(error.status, 409, "nobody writes to the old files any more: {}", error.text);
    // What the new app writes from now on is not written over, whoever asks, also at the next start of the runner.
    write(&folder(&rig, &new, "db").join("2026/a.png"), "a newer picture");
    networks.shutdown();
    let next = Networks::new(rig.ctx.in_the_home(rig.ctx.home.clone()), SdtMode::Author);
    assert_eq!(next.bring(&new, &old, "blog.test").unwrap(), Brings::Done { files: 1 });
    assert_eq!(fs::read_to_string(folder(&rig, &new, "db").join("2026/a.png")).unwrap(), "a newer picture");
    next.shutdown();
}

/// RED when the files are copied while a job still writes to them: the copy of a database would have a part of a change. RED as well when one begins afterwards.
#[test]
fn the_copy_waits_for_the_last_byte_of_a_job_and_no_job_begins_after_it() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    starts(&networks, &rig, &old, 1);
    let app = networks.of(&old).unwrap().lookup("blog.test", None).unwrap();
    let database = folder(&rig, &old, "db").join("site.db");
    write(&database, "half of a change");
    let job = app.site.works.begin("backup", Kind::MayBeCut).unwrap();
    assert_eq!(networks.bring(&new, &old, "blog.test").unwrap(), Brings::Copying);
    until("the word to the job", || job.is_to_end());
    assert!(app.wait_ended(Duration::from_secs(20)));
    assert!(!folder(&rig, &new, "db").exists());
    write(&database, "the whole change");
    drop(job);
    assert_eq!(brought(&networks, &new, &old), Brings::Done { files: 1 });
    assert_eq!(fs::read_to_string(folder(&rig, &new, "db").join("site.db")).unwrap(), "the whole change");
    assert!(app.site.works.begin("backup", Kind::MayBeCut).is_none(), "its rows would be in the old network only");
    networks.shutdown();
}

/// RED when a job that changes the tables is cut, or when the site is without its app because of a copy that was not made.
#[test]
fn nothing_is_stopped_for_a_copy_while_a_job_must_run_through() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    starts(&networks, &rig, &old, 1);
    write(&folder(&rig, &old, "db").join("a.png"), "picture");
    let app = networks.of(&old).unwrap().lookup("blog.test", None).unwrap();
    let job = app.site.works.begin("tables", Kind::RunsThrough).unwrap();
    let said = brought(&networks, &new, &old);
    assert!(matches!(&said, Brings::Failed { why } if why.contains("tables works on its files")), "{said:?}");
    assert!(app.is_running() && networks.of(&old).unwrap().lookup("blog.test", None).is_ok() && !job.is_to_end());
    drop(job);
    assert_eq!(brought(&networks, &new, &old), Brings::Done { files: 1 }, "the next call tries again");
    networks.shutdown();
}

/// RED when the folders are put under an app that runs in the new network: the owner said meanwhile that the site begins without them.
#[test]
fn no_files_come_to_a_site_that_runs_already_and_none_starts_while_they_come() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    starts(&networks, &rig, &old, 1);
    write(&folder(&rig, &old, "db").join("a.png"), "old");
    starts(&networks, &rig, &new, 1);
    let said = brought(&networks, &new, &old);
    assert!(matches!(&said, Brings::Failed { why } if why.contains("runs in this network")), "{said:?}");
    assert!(networks.of(&old).unwrap().lookup("blog.test", None).is_ok(), "the old app was not stopped for it");
    assert!(!folder(&rig, &new, "db").join("a.png").exists());
    let third = networks.of(&network(3)).unwrap();
    assert!(third.keeps_out("blog.test"));
    assert_eq!(third.add(plan_full(&rig, 1, Mode::Live, "memory_mb = 64", "", "")).unwrap_err().status, 409);
    third.stays("blog.test");
    starts(&networks, &rig, &network(3), 1);
    assert!(!third.keeps_out("blog.test"));
    networks.shutdown();
}

#[test]
fn a_site_with_files_of_its_own_keeps_them_and_the_old_app_goes_on() {
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    starts(&networks, &rig, &old, 1);
    write(&folder(&rig, &old, "db").join("a.png"), "old");
    write(&folder(&rig, &new, "db").join("b.png"), "new");
    let said = networks.bring(&new, &old, "blog.test").unwrap();
    assert!(matches!(&said, Brings::Refused { why } if why.contains("files of its own")), "{said:?}");
    assert!(networks.of(&old).unwrap().lookup("blog.test", None).is_ok());
    assert!(!folder(&rig, &new, "db").join("a.png").exists());
    networks.shutdown();
}

#[test]
fn a_copy_that_fails_leaves_nothing_behind_says_so_once_and_lets_the_old_app_start_again() {
    use std::os::unix::fs::PermissionsExt;
    let rig = rig(test_limits());
    let networks = networks(&rig);
    let (old, new) = (network(1), network(2));
    let hidden = folder(&rig, &old, "db").join("hidden");
    write(&hidden.join("a.png"), "old");
    fs::set_permissions(&hidden, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&hidden).is_ok() {
        // Root reads everything, so nothing fails here.
        return;
    }
    let said = brought(&networks, &new, &old);
    assert!(matches!(&said, Brings::Failed { why } if why.contains("cannot be read")), "{said:?}");
    assert!(!folder(&rig, &new, "").exists());
    fs::set_permissions(&hidden, fs::Permissions::from_mode(0o750)).unwrap();
    starts(&networks, &rig, &old, 1);
    assert_eq!(networks.bring(&new, &old, "blog.test").unwrap(), Brings::Copying, "the next call tries again");
    assert_eq!(brought(&networks, &new, &old), Brings::Done { files: 1 });
    networks.shutdown();
}

#[test]
fn the_call_over_the_socket_brings_the_files_and_names_what_is_wrong_with_it() {
    let running = running(test_limits());
    announce(&running, 1, "candidate", "memory_mb = 64");
    let link = |name: Network| crate::bridge::Link::new(running.socket.clone(), name);
    let wait = Duration::from_secs(10);
    let mut said = Brings::Copying;
    until("the copy", || {
        said = link(network(5)).bring("blog.test", &running.network, wait).unwrap();
        said != Brings::Copying
    });
    assert_eq!(said, Brings::Done { files: 0 }, "a site without files has come over, too");
    assert!(link(network(5)).bring("blog.test", &network(5), wait).unwrap_err().contains("are in"));
    assert!(link(network(5)).bring("../x", &running.network, wait).unwrap_err().contains("host name"));
}
