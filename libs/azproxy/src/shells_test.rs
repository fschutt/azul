//! The scripts of the owner's commands, run by a real shell on a tree of a test, as the user of the test (no `sudo`, no `runuser`: the
//! user of the test is the user of the service). What a script does inside the folder of the proxy is what is looked at: it goes through
//! `AS`, and a folder of the proxy that is a link stops it before anything is written.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;
use azworkspace_core::ssh::Output;

use crate::{
    certs::remote_cert::cert_script,
    acme_owner::{off_script, script, Plan, Step},
    connect::{remote_connect::connect_script, Bundle},
    issue::remote_issue::apply_script,
    place::{Place, Source},
    push::remote_push::accept_script,
    remote::{privilege_line, script_failure, FILE_FUNCTIONS},
    unit::Instance,
};

/// What a script said and how it ended.
pub struct Ran {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

/// `sh -s` with `script` on the standard input.
pub fn run(script: &str) -> Ran {
    let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    Ran { status: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).to_string(), stderr: String::from_utf8_lossy(&out.stderr).to_string() }
}

/// The script as it runs on the computer of a test: `SUDO` and `AS` are empty (the user of the test is the user of the service),
/// the folder of the proxy is `root` and the program of the proxy is `bin`.
pub fn as_this_user(script: &str, user: &str, root: &Path, bin: &Path) -> String {
    let line = privilege_line(user);
    assert!(script.contains(&line), "the script has the lines that set SUDO and AS:\n{script}");
    let text = script.replacen(&line, "SUDO=''\nAS=''\n", 1);
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            if line.starts_with("ROOT=") {
                format!("ROOT={}", root.display())
            } else if line.starts_with("BIN=") {
                format!("BIN={}", bin.display())
            } else {
                line.to_string()
            }
        })
        .collect();
    format!("{}\n", lines.join("\n"))
}

/// A tree of a test: the folder of the proxy with its `sites`, a program that is there, and a folder outside the tree.
struct Tree {
    _dir: TempDir,
    root: PathBuf,
    /// The folder of the network that `now` names.
    room: PathBuf,
    bin: PathBuf,
    outside: PathBuf,
}

fn tree() -> Tree {
    let dir = TempDir::new("azproxy-shells");
    let root = dir.path().join("proxy");
    let outside = dir.path().join("outside");
    let name = format!("networks/{}.2", "3f".repeat(16));
    let room = root.join(&name);
    fs::create_dir_all(room.join("sites")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    symlink(&name, root.join("now")).unwrap();
    let bin = dir.path().join("azproxy");
    fs::write(&bin, "#!/bin/sh\necho \"state  serving\"\necho \"note  version 1 is live\"\nexit 0\n").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    Tree { _dir: dir, root, room, bin, outside }
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    names
}

fn rng() -> SeqRng {
    SeqRng::new(&[0xab; 64])
}

fn folder_bundle() -> Bundle {
    Bundle { place: Place { source: Source::Folder("/srv/drive".into()), object: "a.sdt".to_string(), publisher: None }, drive_json: None, drive: None }
}

/// The four scripts of the commands that write inside the folder of the proxy, for the site `pages.test`.
fn scripts(tree: &Tree) -> Vec<(&'static str, String)> {
    let user = Instance::default().user();
    let stage = tree.root.parent().unwrap().join("stage-1");
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("push.sdt"), b"a file").unwrap();
    let instance = Instance::default();
    vec![
        ("connect", as_this_user(&connect_script(&folder_bundle(), Some("pages.test"), &instance, &mut rng()).unwrap(), &user, &tree.root, &tree.bin)),
        ("cert", as_this_user(&cert_script(b"-----BEGIN CERTIFICATE-----\n", "ab", Some("pages.test"), &instance, &mut rng()).unwrap(), &user, &tree.root, &tree.bin)),
        ("push", as_this_user(&accept_script(&stage.display().to_string(), &instance, Some("pages.test"), &[], crate::push::Put::AsSet).unwrap(), &user, &tree.root, &tree.bin)),
        ("records", as_this_user(&apply_script("azproxy-records 1\n{}\nsig 00\n", &instance, false, &mut rng()).unwrap(), &user, &tree.root, &tree.bin)),
    ]
}

#[test]
fn a_site_folder_that_is_a_link_stops_every_script_before_it_writes_anything() {
    for name in ["connect", "cert", "push", "records"] {
        let tree = tree();
        let all = scripts(&tree);
        let script = &all.iter().find(|(have, _)| *have == name).unwrap().1;
        if name == "records" {
            symlink(&tree.outside, tree.root.join("control")).unwrap();
        } else {
            symlink(&tree.outside, tree.room.join("sites").join("pages.test")).unwrap();
        }
        let ran = run(script);
        assert_eq!(ran.status, 46, "{name}: {}", ran.stderr);
        assert!(ran.stderr.contains("AZ-ERROR=link") && ran.stderr.contains("AZ-LINK="), "{name}: {}", ran.stderr);
        assert!(entries(&tree.outside).is_empty(), "{name}: nothing was written through the link: {:?}", entries(&tree.outside));
        let failure = script_failure(&Output { code: ran.status, stderr: ran.stderr.clone(), ..Output::default() }, name);
        assert_eq!(failure.code, "link", "{name}");
        assert!(failure.message.contains("is a link") && failure.message.contains(if name == "records" { "/control" } else { "/sites/pages.test" }), "{name}: {}", failure.message);
    }
}

#[test]
fn the_folder_of_the_proxy_and_its_sites_folder_that_are_links_stop_the_scripts_too() {
    for which in ["root", "sites"] {
        let tree = tree();
        if which == "root" {
            let real = tree.root.parent().unwrap().join("real");
            fs::rename(&tree.root, &real).unwrap();
            symlink(&real, &tree.root).unwrap();
        } else {
            fs::remove_dir(tree.room.join("sites")).unwrap();
            symlink(&tree.outside, tree.room.join("sites")).unwrap();
        }
        for (name, script) in scripts(&tree) {
            if which == "sites" && name == "records" {
                continue;
            }
            let ran = run(&script);
            assert_eq!(ran.status, 46, "{which} {name}: {}", ran.stderr);
            assert!(ran.stderr.contains("AZ-ERROR=link"), "{which} {name}: {}", ran.stderr);
            assert!(entries(&tree.outside).is_empty(), "{which} {name}: {:?}", entries(&tree.outside));
        }
    }
}

#[test]
fn without_a_link_the_script_writes_the_files_of_the_site_in_its_folder_whole() {
    let tree = tree();
    let ran = run(&as_this_user(&connect_script(&folder_bundle(), Some("pages.test"), &Instance::default(), &mut rng()).unwrap(), &Instance::default().user(), &tree.root, &tree.bin).replace("$SUDO systemctl restart azproxy.service\n", ""));
    let site = tree.room.join("sites").join("pages.test");
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert!(ran.stdout.contains("AZ-STATUS=serving\n") && ran.stdout.contains("AZ-SITE=pages.test\n"), "{}", ran.stdout);
    assert_eq!(fs::read_to_string(site.join("place.txt")).unwrap(), "azproxy-place 1\nfolder /srv/drive\nobject a.sdt\nfollow latest\n");
    assert_eq!(fs::metadata(site.join("place.txt")).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(&site).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(site.join("state")).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(entries(&site), ["place.txt", "state"], "no half-written file is left");
    assert!(entries(&tree.outside).is_empty());
}

#[test]
fn every_step_that_names_a_path_in_the_folder_of_the_proxy_goes_through_as() {
    let tree = tree();
    let log = tree.root.parent().unwrap().join("as.log");
    let fake = tree.root.parent().unwrap().join("fake-as");
    fs::write(&fake, format!("#!/bin/sh\necho \"$1\" >> '{}'\nexec \"$@\"\n", log.display())).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let ran = run(&format!(
        "set -eu\nSUDO=''\nAS='{}'\nROOT={}\n{FILE_FUNCTIONS}az_dir \"$ROOT/a\" \"$ROOT/a/b\"\necho one | az_put 0600 \"$ROOT/a/b/file\"\necho two | az_put 0600 \"$ROOT/a/b/file\"\naz_rm \"$ROOT/a/b/file\" \"$ROOT/a/none\"\n",
        fake.display(),
        tree.root.display()
    ));
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    let seen: Vec<String> = fs::read_to_string(&log).unwrap().lines().map(str::to_string).collect();
    assert_eq!(seen, ["sh", "sh", "sh", "rm"], "the folders, the two files and the removal each went through AS");
    assert_eq!(entries(&tree.root.join("a").join("b")), Vec::<String>::new(), "the file is gone and no half-written file is left");
}

#[test]
fn a_folder_that_lets_the_runner_through_stays_open_and_a_new_one_is_closed() {
    let tree = tree();
    let (site, new) = (tree.room.join("sites").join("a.test"), tree.room.join("sites").join("a.test").join("incoming"));
    fs::create_dir_all(&site).unwrap();
    for folder in [site.parent().unwrap(), &site] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o710)).unwrap();
    }
    let ran = run(&format!("set -eu\nSUDO=''\nAS=''\nROOM={}\n{FILE_FUNCTIONS}az_dir \"$ROOM/sites\" \"$ROOM/sites/a.test\" \"$ROOM/sites/a.test/incoming\"\n", tree.room.display()));
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    let mode = |folder: &Path| fs::metadata(folder).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(site.parent().unwrap()), mode(&site), mode(&new)), (0o710, 0o710, 0o700), "an app that runs reads its files through the first two");
}

#[test]
fn a_file_that_is_put_again_is_replaced_whole_and_keeps_its_mode() {
    let tree = tree();
    let ran = run(&format!(
        "set -eu\nSUDO=''\nAS=''\nROOT={}\n{FILE_FUNCTIONS}az_dir \"$ROOT/x\"\necho first | az_put 0640 \"$ROOT/x/f\"\necho second | az_put 0600 \"$ROOT/x/f\"\n",
        tree.root.display()
    ));
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    let file = tree.root.join("x").join("f");
    assert_eq!(fs::read_to_string(&file).unwrap(), "second\n");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(entries(&tree.root.join("x")), ["f"]);
}

/// The lines of a script that name a path of the folder of the proxy (`$ROOT`) and start with `$SUDO` and a command that writes.
fn writes_as_root(script: &str) -> Vec<String> {
    script
        .lines()
        .filter(|line| (line.contains("$ROOT") || line.contains("$ROOM")) && ["$SUDO install", "$SUDO mv", "$SUDO rm", "$SUDO chown", "$SUDO cp", "$SUDO tee", "$SUDO mkdir", "$SUDO sed -i"].iter().any(|start| line.trim_start().starts_with(start)))
        .map(str::to_string)
        .collect()
}

#[test]
fn no_script_that_writes_in_the_folder_of_the_proxy_does_it_as_root() {
    let tree = tree();
    for (name, script) in scripts(&tree) {
        assert!(writes_as_root(&script).is_empty(), "{name}: {:?}", writes_as_root(&script));
        assert!(script.contains("az_put") || script.contains("az_dir"), "{name}: the folder of the proxy is written through the functions");
    }
    assert_eq!(writes_as_root("$SUDO install -m 0600 a \"$ROOT/x\"\n"), ["$SUDO install -m 0600 a \"$ROOT/x\""], "the check finds what it looks for");
}

/// The steps of `cert HOST --acme` on a server whose program says `order` (`AZ-ACME-ORDER`; nothing is an older program).
fn acme_step(tree: &Tree, plan: &Plan, step: Step, order: &str) -> Ran {
    fs::write(&tree.bin, format!("#!/bin/sh\ncase \"$1\" in acme-check) printf 'AZ-ACME-THUMBPRINT=abc\\nAZ-ACME-HTTPS=on\\nAZ-ACME-REDIRECT=80\\n{order}' ;; status) echo 'certificate   serving, 5 days left' ;; esac\n")).unwrap();
    let text = script(plan, &Instance::default(), step, &mut rng()).unwrap();
    run(&as_this_user(&text, &Instance::default().user(), &tree.root, &tree.bin))
}

fn acme_plan(token: Option<&str>, names: &[&str]) -> Plan {
    let account = azul_crypto::compat::Es256Key::from_secret(&[7u8; 32]).unwrap();
    let dns = token.map(|token| crate::acme_dns::Config::cloudflare(token.as_bytes().to_vec(), 0).unwrap());
    let way = if token.is_some() { crate::acme_site::Way::Dns } else { crate::acme_site::Way::Http };
    let settings = crate::acme_site::Settings { directory: "https://ca.test/d".to_string(), contact: None, terms: None, way, names: names.iter().map(|name| (*name).to_string()).collect() };
    Plan { dns, ..Plan::new("pages.test", "main", settings, &account, false, 2).unwrap() }
}

#[test]
fn the_settings_leave_a_request_for_the_renewer_when_the_server_does_not_have_what_is_asked_for() {
    const NO: &str = "AZ-ACME-ORDER=no\\n";
    let tree = tree();
    let site = tree.room.join("sites/pages.test");
    let state = || fs::write(site.join("state/acme.txt"), "a failed try").unwrap();
    let there = |name: &str| site.join(name).exists();
    // A site that is not there yet, and an older program that does not compare: the settings differ from none.
    let ran = acme_step(&tree, &acme_plan(None, &[]), Step::Arm, "");
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert!(there("state/acme-now") && there("state/acme-hold") && there("acme.txt"));
    fs::remove_file(site.join("state/acme-now")).unwrap();
    // The same again: nothing is asked for, and what the tries found stays.
    state();
    for order in ["", NO] {
        assert_eq!(acme_step(&tree, &acme_plan(None, &[]), Step::Arm, order).status, 0);
        assert!(!there("state/acme-now") && there("state/acme.txt"), "{order:?}");
    }
    // The server says that the certificate is not the one: the wait of a limit stays, a changed request takes it away.
    assert_eq!(acme_step(&tree, &acme_plan(None, &[]), Step::Arm, "AZ-ACME-ORDER=again\\n").status, 0);
    assert!(there("state/acme-now") && there("state/acme.txt"));
    fs::remove_file(site.join("state/acme-now")).unwrap();
    assert_eq!(acme_step(&tree, &acme_plan(None, &["b.test"]), Step::Arm, "AZ-ACME-ORDER=changed\\n").status, 0);
    assert!(there("state/acme-now") && !there("state/acme.txt"));
    // A server that takes the certificate of another one never asks, and forgets a request that it had taken itself.
    fs::write(site.join("state/acme-open"), "").unwrap();
    let taking = acme_plan(None, &["c.test"]).taking_from("web2").unwrap();
    assert_eq!(acme_step(&tree, &taking, Step::Arm, "AZ-ACME-ORDER=changed\\n").status, 0);
    assert!(!there("state/acme-now") && !there("state/acme-open") && there("acme-orderer"));
    // A token that the server does not have yet is a change, the same one is none; the check does not see it.
    for (token, asks) in [("tok-1", true), ("tok-1", false), ("tok-2", true)] {
        let _ = fs::remove_file(site.join("state/acme-now"));
        state();
        let ran = acme_step(&tree, &acme_plan(Some(token), &[]), Step::Arm, NO);
        assert_eq!((ran.status, there("state/acme-now"), there("state/acme.txt")), (0, asks, !asks), "{token}: {}", ran.stderr);
        assert!(fs::read_to_string(site.join("acme-dns.txt")).unwrap().contains(&format!("token {token}\n")));
        assert!(!ran.stdout.contains("tok-") && !ran.stderr.contains("tok-"));
    }
    // Another number of seconds to wait for the record is written, and it is no other token.
    fs::remove_file(site.join("state/acme-now")).unwrap();
    let mut slower = acme_plan(Some("tok-2"), &[]);
    slower.dns.as_mut().unwrap().wait = 300;
    assert_eq!(acme_step(&tree, &slower, Step::Arm, NO).status, 0);
    assert!(!there("state/acme-now") && fs::read_to_string(site.join("acme-dns.txt")).unwrap().contains("wait 300\n"));
}

#[test]
fn the_wait_for_the_report_begins_when_there_is_a_request_also_beside_a_certificate_that_serves() {
    let tree = tree();
    let site = tree.room.join("sites/pages.test");
    for folder in ["state", "tls"] {
        fs::create_dir_all(site.join(folder)).unwrap();
    }
    fs::write(site.join("tls/bundle.pem"), "x").unwrap();
    fs::write(site.join("acme-account"), "account-main-ca.test\n").unwrap();
    let go = |order: &str| {
        let start = std::time::Instant::now();
        let ran = acme_step(&tree, &acme_plan(None, &[]), Step::Go, order);
        assert_eq!(ran.status, 0, "{}", ran.stderr);
        (crate::acme_owner::Reported::read(&ran.stdout), start.elapsed().as_secs())
    };
    let (reported, seconds) = go("AZ-ACME-ORDER=no\\n");
    assert!(reported.good() && seconds < 2, "nothing was asked for: {reported:?} after {seconds} s");
    fs::write(site.join("state/acme-now"), "").unwrap();
    let (reported, seconds) = go("AZ-ACME-ORDER=again\\n");
    assert!(!reported.good() && seconds >= 4, "the renewer did not come to it, and that is not good: {reported:?} after {seconds} s");
    assert!(reported.words("web1").contains("did not come in the time that was waited"), "{}", reported.words("web1"));
    // The proxy has taken the request and works on it: the same.
    fs::rename(site.join("state/acme-now"), site.join("state/acme-open")).unwrap();
    let (reported, seconds) = go("AZ-ACME-ORDER=again\\n");
    assert!(!reported.good() && reported.tried == Some(false) && seconds >= 4, "{reported:?} after {seconds} s");
    // An order that ran when the command came fulfils it: the request goes away while the script waits.
    let open = site.join("state/acme-open");
    let ends = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1200));
        fs::remove_file(open).unwrap();
    });
    let start = std::time::Instant::now();
    let ran = acme_step(&tree, &Plan { wait_seconds: 40, ..acme_plan(None, &[]) }, Step::Go, "AZ-ACME-ORDER=no\\n");
    ends.join().unwrap();
    let reported = crate::acme_owner::Reported::read(&ran.stdout);
    assert!(reported.good() && reported.tried == Some(true) && start.elapsed().as_secs() < 20, "{reported:?} after {} s of 40", start.elapsed().as_secs());
    // A program of an earlier version takes the request away before it asks: that is no sign that it is done, only a try is.
    fs::write(site.join("state/acme-now"), "").unwrap();
    let now = site.join("state/acme-now");
    let takes = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        fs::remove_file(now).unwrap();
    });
    let (reported, seconds) = go("");
    takes.join().unwrap();
    assert!(reported.done.is_none() && reported.tried == Some(false) && seconds >= 4, "{reported:?} after {seconds} s");
    fs::write(site.join("state/acme-now"), "").unwrap();
    // A limit that is still on is reported at once; one that is over is not, because the renewer asks again now.
    let far = "outcome limit\ntried 5\nissued 0\nfailures 0\nsince 0\nnext 9999999999\n";
    fs::write(site.join("state/acme.txt"), far).unwrap();
    let (reported, seconds) = go("AZ-ACME-ORDER=again\\n");
    assert!(!reported.good() && reported.outcome == "limit" && seconds < 5, "{reported:?} after {seconds} s");
    for other in [far.replace("9999999999", "7"), far.replace("limit", "failed")] {
        fs::write(site.join("state/acme.txt"), other).unwrap();
        assert!(go("AZ-ACME-ORDER=again\\n").1 >= 4);
    }
}

#[test]
fn what_a_server_has_is_read_as_it_is_and_nothing_is_written() {
    let tree = tree();
    let ran = acme_step(&tree, &acme_plan(None, &[]), Step::Look, "");
    assert_eq!((ran.status, ran.stdout.as_str()), (0, "AZ-SETTINGS-BEGIN\nAZ-SETTINGS-END\nAZ-DNS-WAIT=\nAZ-SITE=pages.test\n"), "{}", ran.stderr);
    assert!(entries(&tree.room.join("sites")).is_empty());
    fs::create_dir_all(tree.room.join("sites/pages.test")).unwrap();
    fs::write(tree.room.join("sites/pages.test/acme.txt"), "azproxy-acme 1\n").unwrap();
    assert!(acme_step(&tree, &acme_plan(None, &[]), Step::Look, "").stdout.starts_with("AZ-SETTINGS-BEGIN\nazproxy-acme 1\nAZ-SETTINGS-END\n"));
    fs::write(tree.room.join("sites/pages.test/acme-dns.txt"), "azproxy-acme-dns 1\nwait 300\nprovider cloudflare\ntoken tok-1\n").unwrap();
    let ran = acme_step(&tree, &acme_plan(None, &[]), Step::Look, "");
    assert!(ran.stdout.contains("\nAZ-DNS-WAIT=300\n") && !ran.stdout.contains("tok-1"), "{}", ran.stdout);
    // A login whose steps as the user of the proxy do not work is a failure, and not a server without settings.
    let look = script(&acme_plan(None, &[]), &Instance::default(), Step::Look, &mut rng()).unwrap();
    let ran = run(&as_this_user(&look, &Instance::default().user(), &tree.root, &tree.bin).replacen("AS=''\n", "AS=false\n", 1));
    assert!(ran.status != 0 && !ran.stdout.contains("AZ-SETTINGS-END"), "{} {}", ran.status, ran.stdout);
    // Settings that are there and cannot be read (here a folder of that name) are a failure and not a site without settings.
    fs::remove_file(tree.room.join("sites/pages.test/acme.txt")).unwrap();
    fs::create_dir(tree.room.join("sites/pages.test/acme.txt")).unwrap();
    assert_ne!(acme_step(&tree, &acme_plan(None, &[]), Step::Look, "").status, 0);
}

/// The place of a container that an address leads to names a file, and the server goes on reading it after a move to another network. RED when the place leads
/// through `now`: the folder of the next network has no such file.
#[test]
fn the_place_of_a_link_names_the_file_in_the_folder_of_the_network() {
    let tree = tree();
    let place = tree.root.parent().unwrap().join("place");
    fs::write(&place, "azproxy-place 1\nlink /var/lib/azproxy/now/sites/pages.test/drive.json\nname a.sdt\n").unwrap();
    let ran = run(&format!("set -eu\nSUDO=''\nAS=''\nROOT={}\nSITE=pages.test\nTMP={}\n{}{}cat \"$TMP/place\"\naz_stays\nrm \"$ROOT/now\"\naz_stays\n", tree.root.display(), place.parent().unwrap().display(), crate::remote::ROOM, crate::connect::remote_connect::ROOM_IN_PLACE));
    assert_eq!(ran.stdout, format!("azproxy-place 1\nlink {}/sites/pages.test/drive.json\nname a.sdt\n", tree.room.display()));
    assert_eq!(ran.status, 52, "a server that was moved meanwhile: {}", ran.stderr);
}

#[test]
fn the_list_that_a_server_holds_is_read_whole_and_none_is_said_too() {
    let tree = tree();
    let ask = |root: &Path| run(&as_this_user(&crate::fleet::list_script(&Instance::default()), &Instance::default().user(), root, &tree.bin));
    let lines = |ran: Ran| (ran.status, ran.stdout.lines().filter(|line| !line.is_empty()).map(str::to_string).collect::<Vec<_>>());
    assert_eq!(lines(ask(&tree.root)), (0, vec!["LIST_READ=yes".to_string()]));
    fs::create_dir_all(tree.room.join("network")).unwrap();
    // The end of the file is no end of a line: a damaged one is read as well.
    for text in ["azlin-servers 2\nnetwork main\nsig 00\n", "azlin-servers 2\nnetwork main\nsig 00"] {
        fs::write(tree.room.join("network/main.txt"), text).unwrap();
        fs::write(tree.room.join("network/other.txt"), "another network\n").unwrap();
        assert_eq!(lines(ask(&tree.root)), (0, ["LISTED=--main.txt", "LISTED=azlin-servers 2", "LISTED=network main", "LISTED=sig 00", "LISTED=--other.txt", "LISTED=another network", "LIST_READ=yes"].map(str::to_string).to_vec()));
    }
    assert_eq!(ask(&tree.outside.join("nothing")).status, 40);
}

#[test]
fn acme_off_takes_the_token_and_every_request_away_and_leaves_the_certificate() {
    let tree = tree();
    let site = tree.room.join("sites/pages.test");
    for folder in ["state", "tls"] {
        fs::create_dir_all(site.join(folder)).unwrap();
    }
    let gone = ["acme.txt", "acme-dns.txt", "acme-account", "acme-orderer", "state/acme-now", "state/acme-open", "state/acme-hold", "state/acme.txt"];
    let kept = ["tls/bundle.pem", "tls/from", "state/other"];
    for name in gone.iter().chain(&kept) {
        fs::write(site.join(name), "x").unwrap();
    }
    fs::write(&tree.bin, "#!/bin/sh\necho 'certificate   serving, 5 days left'\n").unwrap();
    let off = || run(&as_this_user(&off_script("pages.test", &Instance::default()).unwrap(), &Instance::default().user(), &tree.root, &tree.bin));
    let ran = off();
    assert_eq!((ran.status, ran.stdout.as_str()), (0, "AZ-ACME-WAS=yes\nAZ-ACME-CERT=serving, 5 days left\nAZ-SITE=pages.test\nAZ-STATE=changed\n"), "{}", ran.stderr);
    assert_eq!(gone.iter().filter(|name| site.join(name).exists()).collect::<Vec<_>>(), Vec::<&&str>::new());
    assert!(kept.iter().all(|name| site.join(name).exists()));
    // A token that is there without the settings goes too.
    fs::write(site.join("acme-dns.txt"), "x").unwrap();
    assert!(off().stdout.starts_with("AZ-ACME-WAS=no\n") && !site.join("acme-dns.txt").exists());
}

#[test]
fn a_certificate_that_a_person_sends_is_the_sites_own_and_ends_what_the_old_tries_found() {
    let tree = tree();
    let site = tree.room.join("sites/pages.test");
    for folder in ["state", "tls"] {
        fs::create_dir_all(site.join(folder)).unwrap();
    }
    let waiting = ["tls/from", "state/acme.txt", "state/acme-now", "state/acme-open"];
    for name in waiting {
        fs::write(site.join(name), "x").unwrap();
    }
    let script = scripts(&tree).into_iter().find(|(name, _)| *name == "cert").unwrap().1;
    // The program of the test says `state serving` and never the short name of the certificate: one look is enough here.
    let ran = run(&script.replace("$(seq 1 45)", "1"));
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert!(site.join("tls/bundle.pem").exists() && waiting.iter().all(|name| !site.join(name).exists()));
    assert!(!ran.stdout.contains("AZ-ACME=yes"));
    // On a site that is kept by ACME: said, and a file that is its own issuer is refused before anything is written.
    fs::write(site.join("acme.txt"), "x").unwrap();
    assert!(run(&script.replace("$(seq 1 45)", "1")).stdout.contains("AZ-ACME=yes\n"));
    fs::write(&tree.bin, "#!/bin/sh\necho AZ-CERT-SELF=yes\n").unwrap();
    fs::write(site.join("tls/bundle.pem"), "the one before").unwrap();
    let ran = run(&script);
    assert!(ran.status == 48 && ran.stderr.contains("AZ-ERROR=on-acme"), "{} {}", ran.status, ran.stderr);
    assert_eq!(fs::read_to_string(site.join("tls/bundle.pem")).unwrap(), "the one before");
}
