use std::sync::Mutex;

use super::*;
use crate::{
    alert::Weight,
    help::{id, Folder, Net, NET, NOW},
    packages::NoPackages,
    signed::{Baseline, Comes, Expected, Over, Start},
};

const HEAD: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

struct Test {
    vouched: Option<String>,
    refused: Arc<Mutex<Vec<(Wall, u64)>>>,
    root: PathBuf,
}

impl Host for Test {
    /// As azci does it: it reads the file once more.
    fn vouches(&self, program: &Path, digest: &str) -> Option<String> {
        let is = fs::read(program).map(|bytes| crate::digest(&bytes)).ok();
        (self.vouched.as_deref() == Some(digest) && is.as_deref() == Some(digest)).then(|| "0.3.0".to_string())
    }
    fn refusals(&self) -> Vec<(Wall, u64)> {
        self.refused.lock().unwrap().clone()
    }
    fn runs(&self, words: &str) -> Runs {
        match words.split_once("__job ") {
            Some((_, name)) => Runs::Job { name: name.to_string() },
            None if words.contains("__box") => Runs::PartOfJob,
            None => Runs::Other,
        }
    }
    fn is_named(&self, service: &Service, words: &str) -> bool {
        service.program == "azproxy" && words.contains("/opt/hook.sh present ")
    }
    fn printer(&self, unit: &Path) -> Option<PathBuf> {
        (unit == self.root.join("etc/systemd/system/azci.service")).then(|| self.root.join("usr/bin/azci"))
    }
    /// The program of the tests is a text, and its unit is `unit of ` with this text.
    fn printed(&self, _: &Path) -> Option<String> {
        Some(format!("unit of {}", fs::read_to_string(self.root.join("usr/bin/azci")).ok()?))
    }
}

/// A server made of folders.
struct Server {
    net: Net,
    root: Folder,
    proc: Folder,
    refused: Arc<Mutex<Vec<(Wall, u64)>>>,
    vouched: Option<String>,
}

impl Server {
    fn new() -> Server {
        let out = Server { net: Net::new(), root: Folder::new(), proc: Folder::new(), refused: Arc::default(), vouched: None };
        out.root.write("usr/bin/azci", "program one");
        out.root.write("etc/passwd", "root:x:0:0:root:/root:/bin/bash\nweb:x:33:33::/var/www:/usr/sbin/nologin\n");
        out.root.write("home/felix/.ssh/authorized_keys", "ssh-ed25519 AAAA felix\n");
        out.proc.write("stat", "cpu 1\nbtime 1000\n");
        out.process_of(0, 1, "systemd", 0, "/sbin/init");
        out.process(100, "azci", 1, "azci __serve");
        out.listen(&[]);
        out
    }

    fn process(&self, id: u32, name: &str, parent: u32, words: &str) {
        self.proc.write(&format!("{id}/cmdline"), words.replace(' ', "\0"));
        self.proc.write(&format!("{id}/stat"), format!("{id} ({name}) S {parent} 1"));
    }

    /// A process of another account than the one of the tests.
    fn process_of(&self, account: u32, id: u32, name: &str, parent: u32, words: &str) {
        self.proc.write(&format!("{id}/account"), account.to_string());
        self.process(id, name, parent, words);
    }

    /// Writes a file, and the watch hears of it as it does from the kernel.
    fn write_and_hear(&self, watch: &mut Watch, name: &str, text: &str, now: u64) -> Vec<Alert> {
        let file = self.root.write(name, text);
        let places = watch.places.iter().enumerate().filter(|(_, place)| file.starts_with(&place.path)).map(|(at, _)| at).collect();
        watch.on_notice(Heard::Changed(places), now)
    }

    fn listen(&self, ports: &[u16]) {
        self.listen_as(ports.iter().map(|port| (*port, 0)));
    }

    /// Each port with the number of its account.
    fn listen_as(&self, ports: impl Iterator<Item = (u16, u32)>) {
        let rows: String = ports.map(|(port, account)| format!("   0: 00000000:{port:04X} 00000000:0000 0A 0:0 0:0 0 {account} 0 {port} 1\n")).collect();
        self.proc.write("net/tcp", format!("{HEAD}{rows}"));
    }

    /// The owner says what these items become in the next 15 minutes.
    fn announce(&self, number: u64, items: Vec<(Item, Comes)>) {
        self.announce_with(number, items, Start::Again);
    }

    fn announce_with(&self, number: u64, items: Vec<(Item, Comes)>, start: Start) {
        let expected = Expected { server: id(&self.net.one).to_string(), network: NET.into(), number, from_ms: number, until_ms: number + 900_000, items, start };
        self.say(&crate::desk::Question::Expected { signed: Signed::sign(&expected, &self.net.owner).unwrap() }, number);
    }

    /// The owner says that the change with this number is done.
    fn over(&self, number: u64, now: u64) {
        let over = Over { server: id(&self.net.one).to_string(), network: NET.into(), number };
        self.say(&crate::desk::Question::Over { signed: Signed::sign(&over, &self.net.owner).unwrap() }, now);
    }

    fn say(&self, question: &crate::desk::Question, now: u64) {
        assert!(self.net.desk_one().answer_here(&serde_json::to_vec(question).unwrap(), now).starts_with(b"{\"t\":\"taken\""));
    }

    fn begin(&self, now: u64) -> (Watch, Vec<Alert>) {
        let setup = Setup {
            root: self.root.0.clone(),
            proc: self.proc.0.clone(),
            home: Some(self.root.0.join("home/felix")),
            programs: vec![self.root.0.join("usr/bin/azci")],
            key_files: Vec::new(),
            key_folders: vec![self.root.0.join("home/felix/.ssh")],
            left: vec![left::Place { folder: self.root.0.join("left"), owner: crate::help::owner_of(&self.root.0) }],
            services: vec![
                Service { program: "azci", word: "__serve", starts: &["git"], depth: Depth::Children },
                Service { program: "azproxy", word: "alert serve", starts: &["dpkg"], depth: Depth::Children },
                Service { program: "azproxy", word: "serve", starts: &["ps"], depth: Depth::All },
            ],
            version: "0.2.0+gabc".to_string(),
            account: 0,
            desk: self.net.desk_one(),
            keys: self.net.one.clone(),
            host: Box::new(Test { vouched: self.vouched.clone(), refused: Arc::clone(&self.refused), root: self.root.0.clone() }),
            packages: Box::new(NoPackages),
            fetch: None,
        };
        Watch::begin(setup, now)
    }
}

fn sentences(alerts: &[Alert]) -> Vec<String> {
    alerts.iter().map(|alert| format!("{} {}", alert.weight().word(), alert.what.code())).collect()
}

/// Looks every half second for so many seconds.
fn looks(watch: &mut Watch, from: u64, seconds: u64) -> Vec<Alert> {
    (1..=seconds * 2).flat_map(|step| watch.look(from + step * 500)).collect()
}

#[test]
fn a_server_that_stays_as_it_is_says_nothing() {
    let server = Server::new();
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!(alerts, vec![]);
    assert_eq!(looks(&mut watch, NOW, 120), vec![]);
    assert!(server.net.desk_one().state().unwrap().is_whole);
}

#[test]
fn a_sign_in_is_told_once_whenever_its_process_gets_its_name() {
    let server = Server::new();
    server.process_of(0, 800, "sshd", 1, "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups");
    let (mut watch, _) = server.begin(NOW);
    // somebody asks, and the watch looks before the key was checked
    server.process_of(0, 801, "sshd-session", 800, "sshd-session: felix [priv]");
    assert_eq!(looks(&mut watch, NOW, 1), vec![]);
    server.process_of(1_000, 802, "sshd-session", 801, "sshd-session: felix [priv]");
    assert_eq!(looks(&mut watch, NOW + 2_000, 1), vec![]);
    // in, but without a terminal: ssh -N
    server.process_of(1_000, 802, "sshd-session", 801, "sshd-session: felix");
    assert_eq!(sentences(&watch.look(NOW + 4_000)), ["note sign-in"]);
    // the terminal comes a moment later on the same connection: that is no second sign-in
    server.process_of(1_000, 802, "sshd-session", 801, "sshd-session: felix@pts/0");
    assert_eq!(looks(&mut watch, NOW + 6_000, 120), vec![]);
}

#[test]
fn one_account_from_two_addresses_in_the_same_minute_is_told_twice() {
    let server = Server::new();
    server.process_of(0, 800, "sshd", 1, "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups");
    let (mut watch, _) = server.begin(NOW);
    for (leader, address) in [(801, "203.0.113.5"), (811, "2001:db8::7"), (821, "203.0.113.5")] {
        server.root.write(&format!("run/systemd/sessions/{leader}"), format!("UID=1000\nUSER=felix\nREMOTE_HOST={address}\nLEADER={leader}\n"));
        for (id, account, parent, words) in [(leader, 0, 800, "sshd-session: felix [priv]"), (leader + 1, 1_000, leader, "sshd-session: felix@pts/0")] {
            server.proc.write(&format!("{id}/cgroup"), format!("0::/user.slice/user-1000.slice/session-{leader}.scope\n"));
            server.process_of(account, id, "sshd-session", parent, words);
        }
    }
    let told: Vec<String> = looks(&mut watch, NOW, 1).iter().map(|alert| alert.what.sentence()).collect();
    assert_eq!(told, ["sign-in: felix from 203.0.113.5", "sign-in: felix from 2001:db8::7"]);
    let later = looks(&mut watch, NOW + 60_000, 2);
    assert_eq!(later.iter().map(|alert| (alert.what.sentence(), alert.times)).collect::<Vec<_>>(), [("sign-in: felix from 203.0.113.5".to_string(), 1)]);
}

#[test]
fn a_sign_in_that_no_process_of_ssh_tells_is_an_alert_of_its_own() {
    let server = Server::new();
    server.process_of(0, 800, "sshd", 1, "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups");
    let (mut watch, _) = server.begin(NOW);
    let session = |leader: u32, user: &str, by: &str| {
        server.root.write(&format!("run/systemd/sessions/{leader}"), format!("UID=1000\nUSER={user}\nREMOTE=1\nREMOTE_HOST=203.0.113.5\nSERVICE={by}\nLEADER={leader}\n"));
        server.proc.write(&format!("{leader}/cgroup"), format!("0::/user.slice/user-1000.slice/session-{leader}.scope\n"));
    };
    // the words of today: one line, and no second one from the record of systemd
    server.process_of(0, 801, "sshd-session", 800, "sshd-session: felix [priv]");
    server.process_of(1_000, 802, "sshd-session", 801, "sshd-session: felix@pts/0");
    session(801, "felix", "sshd");
    assert_eq!(sentences(&looks(&mut watch, NOW, 90)), ["note sign-in"]);
    // an ssh of a later year with other words, and a console in the browser
    server.process_of(0, 811, "sshd-session", 800, "ssh connection of felix");
    server.process_of(1_000, 812, "sshd-session", 811, "ssh connection of felix, inside");
    session(811, "felix", "sshd");
    server.process_of(0, 821, "cockpit-session", 1, "/usr/lib/cockpit/cockpit-session 203.0.113.5");
    session(821, "web", "cockpit");
    // a sign-in of yesterday that left something running: another process has the number of its first one now
    session(831, "felix", "sshd");
    server.process_of(1_000, 831, "vim", 1, "vim");
    server.proc.write("831/cgroup", "0::/user.slice/user-1000.slice/session-7.scope\n");
    assert_eq!(looks(&mut watch, NOW + 100_000, 10), vec![]);
    let alerts = looks(&mut watch, NOW + 110_000, 60);
    let told: Vec<(Weight, String)> = alerts.iter().map(|alert| (alert.weight(), alert.what.sentence())).collect();
    let of_ssh = "felix is signed in from 203.0.113.5 through sshd, and no process of ssh said so: other sign-ins may be missed";
    let of_browser = "web is signed in from 203.0.113.5, not over ssh but through cockpit";
    assert_eq!(told, [(Weight::Critical, of_browser.to_string()), (Weight::Warning, of_ssh.to_string())]);
    assert!(alerts[1].evidence.contains(&"about: 811 800 0 sshd-session".to_string()), "{:?}", alerts[1].evidence);
}

#[test]
fn a_sign_in_for_one_short_order_is_told_although_no_look_sees_its_processes() {
    let server = Server::new();
    server.process_of(0, 800, "sshd", 1, "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups");
    let (mut watch, _) = server.begin(NOW);
    let record = server.root.0.join("run/systemd/sessions/9");
    server.root.write("run/systemd/sessions/9", "UID=1000\nUSER=felix\nREMOTE=1\nREMOTE_HOST=203.0.113.5\nSERVICE=sshd\nLEADER=801\n");
    // the kernel says that there is a new record, and a moment later the sign-in is over
    let heard = Heard::Changed(vec![watch.number_of_sessions()]);
    assert_eq!(watch.on_notice(heard, NOW + 100), vec![]);
    fs::remove_file(record).unwrap();
    let told: Vec<String> = looks(&mut watch, NOW, 5).iter().map(|alert| alert.what.sentence()).collect();
    assert_eq!(told, ["sign-in: felix from 203.0.113.5"]);
}

#[test]
fn where_the_processes_of_others_are_hidden_the_watch_says_so_at_each_start_and_tells_the_sign_ins_of_systemd() {
    let server = Server::new();
    fs::remove_dir_all(server.proc.0.join("1")).unwrap();
    let session = |number: &str, user: &str, by: &str| server.root.write(&format!("run/systemd/sessions/{number}"), format!("UID=1000\nUSER={user}\nREMOTE=1\nREMOTE_HOST=203.0.113.5\nSERVICE={by}\nLEADER=801\n"));
    let told = |alerts: Vec<Alert>| alerts.iter().map(|alert| (alert.weight(), alert.what.sentence())).collect::<Vec<_>>();
    // this one was in before the watch began
    session("1", "zoe", "sshd");
    for at in [NOW, NOW + 100_000] {
        let (mut watch, alerts) = server.begin(at);
        assert!(told(alerts).iter().all(|(_, words)| words.starts_with("the watch was killed")));
        let first = told(looks(&mut watch, at, 5));
        assert!(matches!(&first[..], [(Weight::Warning, words)] if words.contains("processes of other accounts: hidden")), "{first:?}");
        assert_eq!(told(looks(&mut watch, at + 10_000, 60)), [], "once for each start");
    }
    let (mut watch, _) = server.begin(NOW + 200_000);
    looks(&mut watch, NOW + 200_000, 1);
    session("2", "felix", "sshd");
    session("3", "web", "cockpit");
    let of_ssh = (Weight::Note, "sign-in: felix from 203.0.113.5".to_string());
    assert_eq!(told(looks(&mut watch, NOW + 202_000, 1)), [of_ssh]);
    let of_browser = (Weight::Critical, "web is signed in from 203.0.113.5, not over ssh but through cockpit".to_string());
    assert_eq!(told(looks(&mut watch, NOW + 204_000, 30)), [of_browser]);
}

#[cfg(unix)]
#[test]
fn the_ports_of_a_job_are_one_alert_under_the_name_of_the_outermost_job() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    for (id, name, parent, words) in [(300, "azci", 1, "azci __job 7"), (301, "azci", 300, "azci __box x.json"), (302, "azci", 301, "azci __job other"), (303, "node", 302, "node serve")] {
        server.process_of(0, id, name, parent, words);
    }
    fs::create_dir_all(server.proc.0.join("303/fd")).unwrap();
    for (handle, port) in [(3, 8_080), (4, 8_081)] {
        std::os::unix::fs::symlink(format!("socket:[{port}]"), server.proc.0.join(format!("303/fd/{handle}"))).unwrap();
    }
    server.listen(&[8_080, 8_081]);
    let alerts = looks(&mut watch, NOW, 1);
    assert_eq!(alerts.iter().map(|alert| (alert.what.sentence(), alert.times, alert.weight())).collect::<Vec<_>>(), [("job 7 of azci opened ports".to_string(), 2, Weight::Note)]);
    assert_eq!(alerts[0].evidence, ["port: tcp 0.0.0.0:8080", "port: tcp 0.0.0.0:8081"]);
    // a port of a process outside of the job
    server.listen(&[8_080, 8_081, 4_444]);
    assert_eq!(sentences(&looks(&mut watch, NOW + 2_000, 1)), ["critical added"]);
}

#[test]
fn a_key_a_program_and_a_port_are_each_told_with_the_next_look() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    server.root.write("home/felix/.ssh/authorized_keys", "ssh-ed25519 AAAA felix\nssh-ed25519 EVIL x\n");
    assert_eq!(sentences(&looks(&mut watch, NOW, 1)), ["critical added"]);
    server.root.write("usr/bin/azci", "program evil");
    assert_eq!(sentences(&looks(&mut watch, NOW + 2_000, 1)), ["critical changed"]);
    server.listen(&[4444]);
    let alerts = looks(&mut watch, NOW + 4_000, 1);
    assert_eq!(sentences(&alerts), ["critical added"]);
    assert_eq!((alerts[0].number, alerts[0].server.as_str()), (3, id(&server.net.one).to_string().as_str()));
    assert!(server.net.desk_one().own_folder().join("kept").read_dir().unwrap().count() >= 2);
}

#[test]
fn an_account_with_too_many_ports_hides_none_of_root_and_none_of_its_own_is_called_gone() {
    let server = Server::new();
    let account = Whose::Account { number: 1_001 };
    let changes = |weight: Weight, count: u64| LeftOut { list: List::Changes { weight }, whose: account, count };
    let of_account = |first: u16, count: u16| (first..first + count).map(|port| (port, 1_001));
    server.listen_as(of_account(9_999, 1));
    let (mut watch, _) = server.begin(NOW);
    // 600 ports that stand before the one that was there, and then one of root
    server.listen_as(of_account(9_999, 1).chain(of_account(1_000, 600)));
    let alerts = looks(&mut watch, NOW, 1);
    let left_out: Vec<&LeftOut> = alerts.iter().filter_map(|alert| if let What::NotAll { left } = &alert.what { Some(left) } else { None }).collect();
    assert_eq!(left_out, [&LeftOut { list: List::Ports, whose: account, count: 89 }, &changes(Weight::Critical, 512 - 64)]);
    server.listen_as(of_account(9_999, 1).chain(of_account(1_000, 600)).chain([(4_444, 0)]));
    let alerts = looks(&mut watch, NOW + 2_000, 1);
    assert!(matches!(&alerts[..], [Alert { what: What::Added { item, is: Mark::Open { by: 0 }, .. }, .. }] if item.name == "tcp 0.0.0.0:4444"), "{alerts:?}");
    let state = || server.net.desk_one().state().unwrap();
    watch.write_state(NOW + 3_000);
    assert_eq!(state().left_out, [LeftOut { list: List::Ports, whose: account, count: 89 }]);
    // the port that was there from the start found no place all the time
    let alerts = looks(&mut watch, NOW + 4_000, 2 * PORT_GONE_MS / 1_000);
    assert_eq!(sentences(&alerts), Vec::<String>::new());
    // now all of them are closed, and the list is whole again: that the port from the start is gone is one note
    server.listen(&[4_444]);
    let alerts = looks(&mut watch, NOW + 60_000, 2 * PORT_GONE_MS / 1_000);
    let gone: Vec<&str> = alerts.iter().filter_map(|alert| if let What::Removed { item, .. } = &alert.what { Some(item.name.as_str()) } else { None }).collect();
    assert_eq!(gone, ["tcp 0.0.0.0:9999"]);
    // the 64 that had an alert of their own are as signed again
    assert!(alerts.iter().all(|alert| matches!(alert.what, What::Removed { .. } | What::Back { .. })) && alerts.len() == 65, "{:?}", sentences(&alerts));
    watch.write_state(NOW + 90_000);
    assert_eq!(state().left_out, []);
}

#[test]
fn a_list_that_is_too_short_is_told_once_and_again_when_it_doubled_also_after_a_new_start() {
    let server = Server::new();
    let of_account = |count: u16| server.listen_as((1_000..1_000 + count).map(|port| (port, 1_001)));
    let left = |alerts: &[Alert]| alerts.iter().filter_map(|alert| if let What::NotAll { left: LeftOut { list: List::Ports, count, .. } } = &alert.what { Some(*count) } else { None }).collect::<Vec<_>>();
    of_account(522);
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!(left(&alerts), [10]);
    of_account(531);
    assert_eq!(left(&looks(&mut watch, NOW, 90)), Vec::<u64>::new());
    drop(watch);
    let (mut watch, alerts) = server.begin(NOW + 100_000);
    assert_eq!(left(&alerts), Vec::<u64>::new());
    of_account(532);
    assert_eq!(left(&looks(&mut watch, NOW + 100_000, 1)), [20]);
}

#[test]
fn copies_of_one_account_take_no_place_from_another_one_and_the_first_ones_stay_for_a_week() {
    let server = Server::new();
    let (watch, _) = server.begin(NOW);
    let whose = Whose::of(crate::help::owner_of(&server.root.0));
    let kept = server.net.desk_one().own_folder().join("kept");
    let other = if whose == Whose::Root { "1001" } else { "root" };
    (0..COPIES.root).for_each(|number| crate::desk::write(&kept.join(format!("{NOW}-{other}-{number:012}")), b"x").unwrap());
    let copy = |name: &str, now: u64| watch.copy(&Item::new(Kind::Login, server.root.write(name, "x").to_string_lossy()), now);
    for number in 0..COPIES.of(whose) {
        assert!(matches!(copy(&format!("a{number}"), NOW + number as u64), Copied::Kept), "{number}");
    }
    assert!(matches!(copy("late", NOW + 100), Copied::NoPlace(of) if of == whose));
    assert!(copy("late", NOW + 100).line().unwrap().contains(&whose.word()));
    // the copy of `a0` is older than a week, the one of `a1` is not yet
    assert!(matches!(copy("later", NOW + COPY_MS + 1), Copied::Kept));
    assert!(matches!(copy("latest", NOW + COPY_MS + 1), Copied::NoPlace(_)));
    server.root.write("long", vec![0; 1 + (1 << 20)]);
    assert!(matches!(watch.copy(&Item::new(Kind::Login, server.root.0.join("long").to_string_lossy()), NOW), Copied::TooLong));
}

#[test]
fn a_second_change_with_the_same_size_and_the_same_time_is_seen_with_the_next_look() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    let at = watch.places.iter().position(|place| place.holds == Holds::Files(Kind::Program)).unwrap();
    // the stamp that the watch holds becomes the one of the new file, as with a kernel that gives both writes the same time
    let write_in_the_same_step = |watch: &mut Watch, text: &str| {
        server.root.write("usr/bin/azci", text);
        watch.stamps[at] = files::place_stamp(&watch.places[at]);
    };
    let is_read = |watch: &Watch, text: &str| watch.found[at].0.values().next().and_then(Mark::digest) == Some(crate::digest(text.as_bytes()).as_str());
    write_in_the_same_step(&mut watch, "program two");
    assert_eq!(sentences(&watch.look(NOW + 500)), ["critical changed"], "right after the start");
    // what follows within a few minutes is told later, so the content that was read is compared here
    server.root.write("usr/bin/azci", "program of evil");
    watch.look(NOW + 1_000);
    assert!(is_read(&watch, "program of evil"));
    write_in_the_same_step(&mut watch, "program of good");
    watch.look(NOW + 1_500);
    assert!(is_read(&watch, "program of good"), "right after a look that saw a change");
    assert!(watch.once_more.is_empty(), "once more, and then the stamp is enough");
}

#[test]
fn a_look_alone_finds_a_file_that_is_written_in_its_place_inside_of_a_folder() {
    let server = Server::new();
    let (unit, below, rule) = ("etc/systemd/system/x.service", "etc/systemd/system/x.service.d/a.conf", "etc/sudoers.d/90-admin");
    [unit, below, rule].iter().for_each(|file| drop(server.root.write(file, "as it was")));
    let (mut watch, _) = server.begin(NOW);
    // the first look reads what is new once more
    assert_eq!(looks(&mut watch, NOW, 2), vec![]);
    for (step, file) in [unit, below, rule].into_iter().enumerate() {
        // written, and it stays open: the kernel tells only of a file that was closed
        let mut open = fs::OpenOptions::new().write(true).open(server.root.0.join(file)).unwrap();
        std::io::Write::write_all(&mut open, b"as it was, and evil").unwrap();
        assert_eq!(sentences(&watch.look(NOW + 2_000 + 1_000 * step as u64)), ["critical changed"], "{file}");
    }
    // the content of these files is read only when one of them changed
    watch.look(NOW + 6_000);
    assert_eq!((watch.once_more.len(), watch.dirty.len()), (0, 0));
}

#[test]
fn the_kernel_saying_so_is_enough() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    server.root.write("usr/bin/azci", "program evil");
    let at = watch.places.iter().position(|place| place.holds == Holds::Files(Kind::Program)).unwrap();
    assert_eq!(sentences(&watch.on_notice(Heard::Changed(vec![at]), NOW + 600)), ["critical changed"]);
}

#[test]
fn a_folder_that_was_not_there_is_seen_when_it_comes() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    server.root.write("etc/systemd/system/evil.service", "[Service]\nExecStart=/tmp/x --token abc\n");
    let alerts = looks(&mut watch, NOW, 1);
    assert_eq!(sentences(&alerts), ["critical added"]);
    assert!(alerts[0].evidence.iter().any(|line| line.contains("/tmp/x")) && !alerts[0].evidence.iter().any(|line| line.contains("abc")));
}

#[test]
fn a_release_and_an_announced_change_ring_nowhere_and_only_with_the_right_digest() {
    let mut server = Server::new();
    server.vouched = Some(crate::digest(b"program two"));
    let (mut watch, _) = server.begin(NOW);
    server.root.write("usr/bin/azci", "program two");
    assert_eq!(sentences(&looks(&mut watch, NOW, 1)), ["note changed"]);
    let expected = Expected { server: id(&server.net.one).to_string(), network: NET.into(), number: 1, from_ms: NOW, until_ms: NOW + 60_000, items: vec![(Item::new(Kind::Program, server.root.0.join("usr/bin/azci").to_string_lossy()), Comes::As { digest: crate::digest(b"program 3") })], start: Start::Again };
    let signed = Signed::sign(&expected, &server.net.owner).unwrap();
    let question = serde_json::to_vec(&crate::desk::Question::Expected { signed }).unwrap();
    assert!(server.net.desk_one().answer_here(&question, NOW).starts_with(b"{\"t\":\"taken\""));
    server.root.write("usr/bin/azci", "program evil");
    assert_eq!(sentences(&looks(&mut watch, NOW + 2_000, 1)), ["critical changed"]);
    server.root.write("usr/bin/azci", "program 3");
    let alerts = looks(&mut watch, NOW + 4_000, 60);
    assert!(alerts.iter().all(|alert| alert.weight() == Weight::Note), "{:?}", sentences(&alerts));
    drop(watch);
    assert!(!sentences(&server.begin(NOW + 70_000).1).iter().any(|line| line.contains("changed")), "known after a new start");
}

#[test]
fn an_update_brings_the_unit_that_the_new_program_prints_and_no_other() {
    let mut server = Server::new();
    let unit = "etc/systemd/system/azci.service";
    server.root.write(unit, "unit of program one");
    server.vouched = Some(crate::digest(b"the next program"));
    let (mut watch, _) = server.begin(NOW);
    // Each text has another length than the one before: two of the same length, written within one step of the kernel's clock, look the same to a watch whose
    // looks are not half a second apart.
    let put = |watch: &mut Watch, program: &str, text: &str, at: u64| {
        server.root.write("usr/bin/azci", program);
        let mut told = sentences(&server.write_and_hear(watch, unit, text, NOW + at));
        told.extend(sentences(&looks(watch, NOW + at, 1)));
        // the two files may be seen in either order
        told.sort();
        told
    };
    assert_eq!(put(&mut watch, "the next program", "unit of the next program", 0), ["note changed", "note changed"]);
    // the update goes back, and the unit with it
    assert_eq!(put(&mut watch, "program one", "unit of program one", 2_000), ["note changed", "note changed"]);
    assert_eq!(put(&mut watch, "the next program", "unit of the next program\nExecStartPre=/tmp/x", 4_000), ["critical changed", "note changed"]);
}

#[test]
fn an_update_that_the_owner_takes_back_later_is_a_note_and_so_are_its_unit_and_the_new_start_of_the_watch() {
    let server = Server::new();
    let (program, unit) = ("usr/bin/azci", "etc/systemd/system/azci.service");
    server.root.write(unit, "unit of program one");
    let announce = |comes: Comes, now: u64| {
        let item = Item::new(Kind::Program, server.root.0.join(program).to_string_lossy());
        let expected = Expected { server: id(&server.net.one).to_string(), network: NET.into(), number: now, from_ms: now, until_ms: now + 900_000, items: vec![(item, comes)], start: Start::Again };
        let question = serde_json::to_vec(&crate::desk::Question::Expected { signed: Signed::sign(&expected, &server.net.owner).unwrap() }).unwrap();
        assert!(server.net.desk_one().answer_here(&question, now).starts_with(b"{\"t\":\"taken\""));
    };
    let put = |watch: &mut Watch, file: &str, text: &str, at: u64| {
        let mut told = sentences(&server.write_and_hear(watch, file, text, at));
        told.extend(sentences(&looks(watch, at, 1)));
        told
    };
    let (mut watch, _) = server.begin(NOW);
    announce(Comes::As { digest: crate::digest(b"the next program") }, NOW);
    // the watch looks between the program and its unit
    assert_eq!(put(&mut watch, program, "the next program", NOW), ["note changed"]);
    assert_eq!(put(&mut watch, unit, "unit of the next program", NOW + 2_000), ["note changed"]);
    drop(watch);
    let (mut watch, alerts) = server.begin(NOW + 4_000);
    assert_eq!(sentences(&alerts), ["note began-again"]);

    let later = NOW + 2 * WAY_BACK_MS;
    announce(Comes::Before, later);
    assert_eq!(put(&mut watch, program, "program one", later), ["note changed"]);
    assert_eq!(put(&mut watch, unit, "unit of program one", later + 2_000), ["note changed"]);
    // the program of before does not run any more, so the server puts the newer one back, and the owner tries again
    assert_eq!(put(&mut watch, program, "the next program", later + 4_000), ["note changed"]);
    assert_eq!(put(&mut watch, unit, "unit of the next program", later + 6_000), ["note changed"]);
    assert_eq!(put(&mut watch, program, "program one", later + 8_000), ["note changed"]);
    assert_eq!(put(&mut watch, unit, "unit of program one", later + 10_000), ["note changed"]);
    drop(watch);
    let (mut watch, alerts) = server.begin(later + 12_000);
    assert_eq!(sentences(&alerts), ["note began-again"]);
    // the announcement is still valid, and any other program is an attack
    assert_eq!(put(&mut watch, program, "program evil", later + 14_000), ["critical changed"]);
}

/// The owner puts a program with a service on a server that has a watch: an account, the program, its unit, and the link that switches it on. Fails when one of
/// them rings, or when somebody can hide something else behind the announcement.
#[cfg(unix)]
#[test]
fn an_announced_install_is_no_alarm_and_covers_nothing_else() {
    use std::os::unix::fs::symlink;

    let (program, unit) = ("usr/bin/azci", "etc/systemd/system/azci.service");
    let begin = || {
        let server = Server::new();
        let (watch, _) = server.begin(NOW);
        let account = Comes::Account { home: "/var/lib/azrun".into(), shell: "/usr/sbin/nologin".into() };
        server.announce(NOW, vec![(Item::new(Kind::Program, server.root.0.join(program).to_string_lossy()), Comes::As { digest: crate::digest(b"the next program") }), (Item::new(Kind::User, "azrun"), account)]);
        (server, watch)
    };
    let add_account = |server: &Server, line: &str| server.root.write("etc/passwd", format!("root:x:0:0:root:/root:/bin/bash\nweb:x:33:33::/var/www:/usr/sbin/nologin\n{line}\n"));
    let link = |server: &Server, name: &str| {
        let link = server.root.0.join("etc/systemd/system/multi-user.target.wants").join(name);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(server.root.0.join(unit), link).unwrap();
    };

    let (server, mut watch) = begin();
    add_account(&server, "azrun:x:997:997::/var/lib/azrun:/usr/sbin/nologin");
    assert_eq!(sentences(&looks(&mut watch, NOW, 1)), ["note added"]);
    server.root.write(program, "the next program");
    server.root.write(unit, "unit of the next program");
    link(&server, "azci.service");
    let mut told = sentences(&looks(&mut watch, NOW + 2_000, 1));
    told.sort();
    assert_eq!(told, ["note added", "note added", "note changed"]);
    // our service in the place of another one
    link(&server, "ssh.service");
    assert_eq!(sentences(&looks(&mut watch, NOW + 4_000, 1)), ["critical added"]);

    for line in ["azrun:x:0:0::/var/lib/azrun:/usr/sbin/nologin", "azrun:x:997:997::/var/lib/azrun:/bin/bash", "eve:x:998:998::/var/lib/azrun:/usr/sbin/nologin"] {
        let (server, mut watch) = begin();
        add_account(&server, line);
        assert_eq!(sentences(&looks(&mut watch, NOW, 1)), ["critical added"], "{line}");
    }
}

/// The install of the app runner starts the watch again, and the program of the watch stays the same. That is a note, and the next kill rings.
#[test]
fn an_announcement_explains_one_new_start_of_the_watch() {
    let server = Server::new();
    server.begin(NOW);
    let announce = |number: u64| server.announce(number, vec![(Item::new(Kind::Program, "/usr/local/bin/azrun"), Comes::As { digest: crate::digest(b"the runner") })]);
    let again = |at: u64| sentences(&server.begin(NOW + at).1);
    assert_eq!(again(1_000), ["warning began-again"], "nobody announced it");
    announce(NOW + 2_000);
    assert_eq!(again(3_000), ["note began-again"]);
    assert_eq!(again(4_000), ["warning began-again"]);
    announce(NOW + 5_000);
    assert_eq!(again(6_000), ["note began-again"]);
    // a watch with another program that nobody announced stays an alarm
    announce(NOW + 7_000);
    server.root.write("usr/bin/azci", "program evil");
    assert_eq!(again(8_000), ["warning began-again", "critical changed"]);
}

fn a_runner() -> Vec<(Item, Comes)> {
    vec![(Item::new(Kind::Program, "/usr/local/bin/azrun"), Comes::As { digest: crate::digest(b"the runner") })]
}

/// Somebody who ends the watch while the owner installs something has only the seconds of the install: a watch that is back after more than two minutes rings,
/// also when it is the announced program that comes back.
#[test]
fn a_watch_that_stays_away_for_two_minutes_rings_whatever_was_announced() {
    let announced = |away: u64, program: &str| {
        let server = Server::new();
        // the last sign of this one is of its start
        server.begin(NOW);
        server.root.write("usr/bin/azci", program);
        let item = Item::new(Kind::Program, server.root.0.join("usr/bin/azci").to_string_lossy());
        server.announce(NOW + 1_000, vec![(item, Comes::As { digest: crate::digest(program.as_bytes()) })]);
        server.begin(NOW + away).1.into_iter().find(|alert| matches!(alert.what, What::BeganAgain { .. })).unwrap()
    };
    for program in ["program one", "the next program"] {
        assert_eq!(announced(crate::alert::MOST_AWAY_MS, program).weight(), Weight::Note, "{program}");
        let late = announced(crate::alert::MOST_AWAY_MS + 1, program);
        assert_eq!(late.weight(), Weight::Warning, "{program}");
        assert!(late.what.sentence().contains("started again after 2 min (announced by the owner"), "{}", late.what.sentence());
    }
}

/// A watch that does not come back at all cannot say so itself. The other servers do, and they ask no announcement.
#[test]
fn a_server_whose_watch_stays_away_is_told_by_the_others_during_an_announcement() {
    let server = Server::new();
    let two = id(&server.net.two);
    let (mut watch, _) = server.begin(NOW);
    let beat = Beat { server: two.to_string(), network: NET.into(), boot: 1, number: 1, at_ms: NOW, baseline: None, alerts: 0, version: String::new() };
    let question = serde_json::to_vec(&crate::desk::Question::Beat { signed: Signed::sign(&beat, &server.net.two).unwrap() }).unwrap();
    assert!(server.net.desk_one().answer(&two, &question, NOW).starts_with(b"{\"t\":\"taken\""));
    server.announce(NOW, a_runner());
    assert_eq!(sentences(&looks(&mut watch, NOW, 120)), ["critical silent"]);
}

#[test]
fn an_install_that_is_done_explains_no_later_start_of_the_watch() {
    let still = crate::desk::STILL_SEEN_MS;
    let start = |announced: Start, at: u64| {
        let server = Server::new();
        server.begin(NOW);
        server.announce_with(NOW + 1_000, a_runner(), announced);
        server.over(NOW + 1_000, NOW + 3_000);
        sentences(&server.begin(NOW + at).1)
    };
    assert_eq!(start(Start::Again, 3_000 + still), ["note began-again"], "the install itself started the watch");
    assert_eq!(start(Start::Again, 3_001 + still), ["warning began-again"]);
    // the owner copies one file by hand
    assert_eq!(start(Start::NotAgain, 2_000), ["warning began-again"]);
}

/// Fails when `alert off` over a watch that is gone leaves a board that calls the server silent for ever.
#[test]
fn a_watch_that_is_switched_off_after_its_end_was_asked_to_end() {
    let server = Server::new();
    let desk = server.net.desk_one();
    assert_eq!(last_end(&desk), None);
    goodbye_within(&desk, Duration::ZERO).unwrap();
    assert_eq!(last_end(&desk), None, "no watch ever ran here");
    drop(server.begin(NOW));
    assert_eq!(last_end(&desk), Some(Ending::Killed));
    goodbye_within(&desk, Duration::ZERO).unwrap();
    assert_eq!(last_end(&desk), Some(Ending::Asked));
}

#[test]
fn a_program_that_nobody_announced_does_not_explain_its_unit() {
    let server = Server::new();
    let unit = "etc/systemd/system/azci.service";
    server.root.write(unit, "unit of program one");
    let (mut watch, _) = server.begin(NOW);
    server.root.write("usr/bin/azci", "program evil");
    server.root.write(unit, "unit of program evil");
    assert_eq!(sentences(&watch.look(NOW + 500)), ["critical changed", "critical changed"], "both in one look, without a word of the kernel");
}

#[test]
fn a_program_that_the_service_never_starts_is_told_and_its_own_is_not() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    server.process(101, "azci", 100, "azci __serve");
    server.process(102, "git", 100, "git fetch");
    server.process(103, "sh", 102, "sh -c x");
    assert_eq!(looks(&mut watch, NOW, 1), vec![], "what git starts is its own business");
    // the fork was seen before it became another program
    server.process(101, "sh", 100, "sh -i");
    let alerts = looks(&mut watch, NOW + 1_000, 1);
    assert_eq!(sentences(&alerts), ["critical child"]);
}

#[test]
fn the_evidence_has_the_process_first_then_its_parents_and_children_and_then_the_newest() {
    let server = Server::new();
    server.process(200, "azproxy", 1, "azproxy serve");
    let (mut watch, _) = server.begin(NOW);
    server.process(201, "sh", 200, "sh -i");
    server.process(202, "nc", 201, "nc -l");
    server.process(203, "cat", 202, "cat");
    // hundreds of others after them
    (1_000..1_300).for_each(|id| server.process(id, "true", 1, "true"));
    let alerts = looks(&mut watch, NOW, 1);
    let of_shell = alerts.iter().find(|alert| matches!(alert.what, What::Child { process: 201, .. })).unwrap();
    let short: Vec<String> = of_shell.evidence.iter().map(|line| line.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(short[..6], ["about: 201", "parent: 200", "parent: 1", "child: 202", "child: 203", "process: 1299"]);
    assert_eq!(short.len(), PROCESSES);
}

#[test]
fn a_process_with_hundreds_of_children_leaves_places_for_the_newest_ones() {
    let server = Server::new();
    server.process(200, "azproxy", 1, "azproxy serve");
    let (mut watch, _) = server.begin(NOW);
    server.process(201, "sh", 200, "sh -i");
    (300..600).for_each(|id| server.process(id, "ps", 201, "ps"));
    server.process(700, "late", 1, "late");
    let alerts = looks(&mut watch, NOW, 1);
    let of_shell = alerts.iter().find(|alert| matches!(alert.what, What::Child { process: 201, .. })).unwrap();
    let count = |word: &str| of_shell.evidence.iter().filter(|line| line.starts_with(word)).count();
    assert_eq!((count("about: 201 "), count("parent: "), count("child: "), count("process: 700 ")), (1, 2, STARTED, 1));
}

#[test]
fn a_program_that_the_owner_named_and_what_it_starts_are_not_told() {
    let server = Server::new();
    server.process(200, "azproxy", 1, "azproxy serve");
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!(alerts, vec![]);
    // a script runs in a shell, and starts programs of its own
    server.process(201, "hook.sh", 200, "/bin/sh /opt/hook.sh present example.org abc");
    server.process(202, "curl", 201, "curl https://dns.example.org");
    assert_eq!(looks(&mut watch, NOW, 1), vec![]);
    // the same program below the service itself, and the same words below another service
    server.process(203, "curl", 200, "curl https://evil.example.org");
    server.process(101, "hook.sh", 100, "/bin/sh /opt/hook.sh present example.org abc");
    assert_eq!(sentences(&looks(&mut watch, NOW + 2_000, 1)), ["critical child", "critical child"]);
}

#[test]
fn a_service_that_a_look_sees_before_its_program_begins_is_known_and_so_is_what_it_starts() {
    for before in ["/usr/lib/systemd/systemd-executor --deserialize 33", "(azproxy)"] {
        let server = Server::new();
        let (mut watch, _) = server.begin(NOW);
        // as systemd has it for up to 0.1 s; with much work on the server it can be longer
        server.process(200, before.split(' ').next().unwrap().rsplit('/').next().unwrap(), 1, before);
        let count = if before.starts_with('(') { 4 } else { 1 };
        (1..=count).for_each(|step| assert_eq!(watch.look(NOW + step * 500), vec![]));
        server.process(200, "azproxy", 1, "azproxy serve");
        assert_eq!(watch.look(NOW + 3_000), vec![]);
        server.process(201, "sh", 200, "sh -i");
        assert_eq!(sentences(&watch.look(NOW + 3_500)), ["critical child"], "{before}");
    }
}

#[test]
fn a_child_of_a_service_that_does_not_run_its_program_yet_is_judged_with_the_next_look() {
    let server = Server::new();
    server.process(200, "azproxy", 1, "azproxy serve");
    let (mut watch, _) = server.begin(NOW);
    // the first has the name of a thread and the second looks like the service itself: one becomes `ps`, the other a script that the owner named
    server.process(201, "app-3", 200, "azproxy serve");
    server.process(202, "azproxy", 200, "azproxy serve");
    assert_eq!(watch.look(NOW + 500), vec![]);
    server.process(201, "ps", 200, "ps -o pid=");
    server.process(202, "hook.sh", 200, "/bin/sh /opt/hook.sh present example.org abc");
    assert_eq!(looks(&mut watch, NOW + 500, 2), vec![]);
    // a stranger that copies the words of the service is told half a second later, and once
    server.process(203, "nc", 200, "azproxy serve");
    assert_eq!(watch.look(NOW + 3_000), vec![]);
    assert!(matches!(&watch.look(NOW + 3_500)[..], [Alert { what: What::Child { program, process: 203, .. }, .. }] if program == "nc"));
    assert_eq!(looks(&mut watch, NOW + 3_500, 2), vec![]);
}

#[test]
fn a_program_belongs_to_the_service_also_when_the_one_that_started_it_has_ended() {
    let server = Server::new();
    let started = |id: u32, group: &str, name: &str, parent: u32, words: &str| {
        server.proc.write(&format!("{id}/cgroup"), format!("0::{group}\n"));
        server.process(id, name, parent, words);
    };
    let proxy = "/system.slice/azproxy.service";
    started(100, "/user.slice/user-1000.slice/user@1000.service/app.slice/azci.service", "azci", 1, "azci __serve");
    started(200, proxy, "azproxy", 1, "azproxy serve");
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!(alerts, vec![]);
    // no look saw the program between them
    started(201, proxy, "nc", 1, "nc -l");
    started(202, "/system.slice/azproxy.service/evil.service", "sh", 1, "sh -i");
    // what other services and people start in the same way, and a job of azci
    started(301, "/system.slice/cron.service", "job", 1, "job");
    started(302, "/user.slice/user-1000.slice/session-3.scope", "bash", 1, "-bash");
    started(303, "/user.slice/user-1000.slice/user@1000.service/app.slice/azci.service", "gradle", 1, "gradle daemon");
    let told = |alerts: Vec<Alert>| alerts.iter().filter_map(|alert| if let What::Child { service, process, .. } = &alert.what { Some((service.clone(), *process)) } else { None }).collect::<Vec<_>>();
    assert_eq!(told(looks(&mut watch, NOW, 2)), [("azproxy".to_string(), 201), ("azproxy".to_string(), 202)]);
    // one that a look saw below the service, and that begins another program after its parent has ended
    started(210, proxy, "azproxy", 200, "azproxy __one");
    started(211, proxy, "azproxy", 210, "azproxy __two");
    assert_eq!(told(looks(&mut watch, NOW + 3_000, 2)), []);
    fs::remove_dir_all(server.proc.0.join("210")).unwrap();
    server.process(211, "azproxy", 1, "azproxy __two");
    assert_eq!(told(looks(&mut watch, NOW + 6_000, 2)), []);
    server.process(211, "xmrig", 1, "xmrig");
    assert_eq!(told(looks(&mut watch, NOW + 9_000, 2)), [("azproxy".to_string(), 211)]);
}

#[test]
fn what_a_script_of_the_owner_leaves_behind_and_what_an_editor_runs_is_not_told() {
    let server = Server::new();
    let started = |id: u32, group: &str, name: &str, parent: u32, words: &str| {
        server.proc.write(&format!("{id}/cgroup"), format!("0::{group}\n"));
        server.process(id, name, parent, words);
    };
    let (proxy, editor) = ("/system.slice/azproxy.service", "/user.slice/user-1000.slice/user@1000.service/app.slice/editor.service");
    started(200, proxy, "azproxy", 1, "azproxy serve");
    started(400, editor, "editor", 1, "editor --server");
    // by hand, in the terminal of the editor, and the shell has ended
    started(401, editor, "azproxy", 1, "azproxy serve --config my.conf");
    started(402, editor, "node", 1, "node tool.js");
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!(alerts, vec![]);
    started(210, proxy, "hook.sh", 200, "/bin/sh /opt/hook.sh present example.org abc");
    started(211, proxy, "curl", 210, "curl https://dns.example.org");
    assert_eq!(looks(&mut watch, NOW, 2), vec![]);
    fs::remove_dir_all(server.proc.0.join("210")).unwrap();
    // it begins another program, and starts one
    started(211, proxy, "agent", 1, "agent --stay");
    started(212, proxy, "helper", 211, "helper");
    assert_eq!(looks(&mut watch, NOW + 3_000, 2), vec![]);
}

#[test]
fn what_a_script_of_the_owner_left_behind_is_known_to_the_next_watch_and_its_number_alone_is_not_enough() {
    let server = Server::new();
    let started = |id: u32, name: &str, parent: u32, words: &str, began: u64| {
        server.proc.write(&format!("{id}/cgroup"), "0::/system.slice/azproxy.service\n");
        server.process(id, name, parent, words);
        server.proc.write(&format!("{id}/stat"), format!("{id} ({name}) S {parent} 1 1 0 -1 4194560 1 0 0 0 5 6 0 0 20 0 1 0 {began} 1000 1"));
    };
    started(200, "azproxy", 1, "azproxy serve", 100);
    let (mut watch, _) = server.begin(NOW);
    started(210, "hook.sh", 200, "/bin/sh /opt/hook.sh present example.org abc", 5_000);
    started(211, "agent", 210, "agent --stay", 5_001);
    assert_eq!(looks(&mut watch, NOW, 2), vec![]);
    // the script ends, and the watch starts again, as with each update
    fs::remove_dir_all(server.proc.0.join("210")).unwrap();
    started(211, "agent", 1, "agent --stay", 5_001);
    drop(watch);
    let children = |alerts: Vec<Alert>| alerts.iter().filter(|alert| matches!(alert.what, What::Child { .. })).count();
    let (mut watch, alerts) = server.begin(NOW + 10_000);
    assert_eq!((children(alerts), children(looks(&mut watch, NOW + 10_000, 2))), (0, 0));
    drop(watch);
    // another program got the number
    started(211, "nc", 1, "nc -l", 9_000);
    assert_eq!(children(server.begin(NOW + 20_000).1), 1);
}

#[test]
fn a_program_that_changes_its_name_with_each_look_makes_few_alerts_and_hides_no_port_of_root() {
    let server = Server::new();
    server.process(200, "azproxy", 1, "azproxy serve");
    let (mut watch, _) = server.begin(NOW);
    let mut alerts = Vec::new();
    // two minutes with a look every half second
    for step in 1..=240u64 {
        server.process(201, &format!("n{step}"), 200, "x");
        if step == 200 {
            server.listen(&[4_444]);
        }
        alerts.extend(watch.look(NOW + step * 500));
    }
    let of_root = alerts.iter().filter(|alert| matches!(&alert.what, What::Added { item, .. } if item.kind == Kind::Port)).count();
    let children = alerts.iter().filter(|alert| matches!(alert.what, What::Child { .. })).count();
    let sums: u64 = alerts.iter().map(|alert| if let What::NotAll { left: LeftOut { list: List::Names { .. }, count, .. } } = &alert.what { *count } else { 0 }).sum();
    assert_eq!(of_root, 1);
    assert!((20..=60).contains(&children) && alerts.len() - children <= 5, "{children} of {}", alerts.len());
    assert!(sums >= 90, "{sums}");
}

#[test]
fn a_program_below_a_service_gets_no_other_rule_by_the_name_that_it_chooses() {
    let server = Server::new();
    server.process(200, "azproxy", 1, "azproxy serve");
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!(alerts, vec![]);
    // a program below the proxy calls itself as the watch is called, and starts a shell two steps further down
    server.process(201, "azproxy", 200, "azproxy alert serve");
    server.process(202, "azproxy", 201, "azproxy with other words");
    server.process(203, "sh", 202, "sh -i");
    let alerts = looks(&mut watch, NOW, 1);
    assert!(matches!(&alerts[..], [Alert { what: What::Child { service, program, process: 203 }, .. }] if service == "azproxy" && program == "sh"), "{alerts:?}");
    // the watch itself is below no service: dpkg is its own, and what dpkg starts is the business of dpkg
    server.process(300, "azproxy", 1, "azproxy alert serve");
    server.process(301, "dpkg", 300, "dpkg -S /etc/hosts");
    server.process(302, "sh", 301, "sh -c x");
    assert_eq!(looks(&mut watch, NOW + 2_000, 1), vec![]);
}

#[test]
fn a_child_that_is_there_when_the_watch_begins_is_told() {
    let server = Server::new();
    server.process(101, "nc", 100, "nc -l");
    assert_eq!(sentences(&server.begin(NOW).1), ["critical child"]);
}

#[test]
fn a_watch_that_was_killed_is_told_by_the_next_one_unless_the_server_was_started() {
    let server = Server::new();
    drop(server.begin(NOW));
    let (mut watch, alerts) = server.begin(NOW + 1_000);
    assert!(matches!(alerts[..], [Alert { what: What::BeganAgain { ended: Ending::Killed, .. }, .. }]), "{alerts:?}");
    assert_eq!(sentences(&watch.end(NOW + 2_000)), ["warning ends"]);
    assert!(matches!(server.begin(NOW + 3_000).1[..], [Alert { what: What::BeganAgain { ended: Ending::Asked, .. }, .. }]));
    server.proc.write("stat", "btime 9000\n");
    assert_eq!(server.begin(NOW + 4_000).1, vec![]);
}

#[test]
fn alerts_of_a_start_that_is_no_longer_known_are_told_by_this_server() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    let (desk, two) = (server.net.desk_one(), id(&server.net.two).to_string());
    let numbers = serde_json::json!({"forgotten": NOW, "starts": [], "kept": [], "more": [], "unknown": 0});
    server.net.folder.write(&format!("one/numbers/{two}.json"), numbers.to_string());
    let send = |number| desk.take_alert(&Signed::sign(&crate::help::alert(&server.net.two, number, What::Ends), &server.net.two).unwrap(), NOW);
    let mut told = |from| looks(&mut watch, from, 31).into_iter().map(|alert| alert.what).collect::<Vec<_>>();
    assert_eq!(told(NOW), vec![]);
    let expected = |count| vec![What::UnknownStart { server: two.clone(), count }];
    for (number, says) in [(1, expected(1)), (2, expected(2)), (3, vec![]), (4, expected(4))] {
        assert_eq!(send(number), Err(crate::signed::NotTaken::Old));
        assert_eq!(told(NOW + number * 40_000), says, "{number}");
    }
    assert_eq!(expected(1)[0].weight(), Weight::Critical);
}

#[test]
fn each_start_is_a_higher_number_than_the_one_before() {
    let server = Server::new();
    let first = server.begin(NOW).0.boot;
    let second = server.begin(NOW).0.boot;
    assert_eq!((first, second), (NOW, NOW + 1), "twice in the same millisecond");
    assert_eq!(server.begin(NOW - 60_000).0.boot, NOW + 2, "the clock was set back");
    fs::remove_file(server.net.desk_one().own_folder().join(BEGAN)).unwrap();
    assert_eq!(server.begin(NOW + 60_000).0.boot, NOW + 60_000, "without the file the clock is higher than all before");
}

#[test]
fn what_changed_while_no_watch_ran_is_told_at_the_start() {
    let server = Server::new();
    drop(server.begin(NOW));
    server.root.write("home/felix/.bashrc", "evil");
    assert_eq!(sentences(&server.begin(NOW + 1_000).1), ["warning began-again", "critical added"]);
}

#[test]
fn the_state_that_the_owner_signed_counts_over_the_first_one() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    assert_eq!(looks(&mut watch, NOW, 2), vec![]);
    let desk = server.net.desk_one();
    let mut items = desk.state().unwrap().items;
    let gone = Item::new(Kind::User, "web");
    items.0.remove(&gone);
    let baseline = Baseline { server: id(&server.net.one).to_string(), network: NET.into(), serial: 1, at_ms: NOW, items };
    desk.take_baseline(&Signed::sign(&baseline, &server.net.owner).unwrap()).unwrap();
    let alerts = looks(&mut watch, NOW + 2_000, 1);
    assert!(matches!(&alerts[..], [Alert { what: What::Added { item, .. }, .. }] if *item == gone), "{alerts:?}");
    let (_, beat) = watch.beat(NOW + 3_000).unwrap().by_server::<Beat>().unwrap();
    assert_eq!((beat.baseline, beat.alerts), (Some((1, baseline.items.digest())), 1));
}

#[test]
fn a_port_that_closes_for_a_moment_is_no_news() {
    let server = Server::new();
    server.listen(&[80]);
    let (mut watch, _) = server.begin(NOW);
    server.listen(&[]);
    assert_eq!(looks(&mut watch, NOW, 5), vec![]);
    server.listen(&[80]);
    assert_eq!(looks(&mut watch, NOW + 5_000, 20), vec![]);
    server.listen(&[]);
    assert_eq!(sentences(&looks(&mut watch, NOW + 25_000, 20)), ["note removed"]);
}

#[test]
fn refused_calls_ring_at_once_and_then_once_in_a_minute_with_their_sum() {
    let server = Server::new();
    let set = |count| *server.refused.lock().unwrap() = vec![(Wall::Runner, count)];
    let told = |alerts: Vec<Alert>| match alerts[..] {
        [] => None,
        [Alert { what: What::Refused { wall: Wall::Runner, count }, .. }] => Some(count),
        _ => panic!("{alerts:?}"),
    };
    set(7);
    let (mut watch, _) = server.begin(NOW);
    assert_eq!(told(looks(&mut watch, NOW, 1)), None, "they are older than the watch");
    set(9);
    assert_eq!(told(looks(&mut watch, NOW + 1_000, 1)), Some(2));
    set(12);
    assert_eq!(told(looks(&mut watch, NOW + 6_000, 1)), None);
    // it was started again and counts from the start
    set(1);
    assert_eq!(told(looks(&mut watch, NOW + 11_000, 1)), None);
    set(4);
    assert_eq!(told(looks(&mut watch, NOW + 16_000, 45)), None);
    assert_eq!(told(looks(&mut watch, NOW + 61_000, 3)), Some(3 + 1 + 3));
    assert_eq!(told(looks(&mut watch, NOW + 64_000, 120)), None, "no new ones came");
    set(5);
    assert_eq!(told(looks(&mut watch, NOW + 184_000, 1)), Some(1));
}

#[cfg(unix)]
#[test]
fn a_new_setuid_program_is_told_and_the_old_ones_are_not() {
    let server = Server::new();
    crate::help::set_mode(&server.root.write("usr/bin/su", "su"), 0o4755);
    let (mut watch, _) = server.begin(NOW);
    assert_eq!(looks(&mut watch, NOW, 5), vec![]);
    crate::help::set_mode(&server.root.write("tmp/x", "sh"), 0o4755);
    assert_eq!(sentences(&looks(&mut watch, NOW + 5_000, 5)), ["critical added"]);
}

#[cfg(unix)]
#[test]
fn a_list_of_programs_that_is_too_short_is_not_told_again_after_a_new_start() {
    let server = Server::new();
    let whose = Whose::of(crate::help::owner_of(&server.root.0));
    let too_many = crate::setuid::PROGRAMS.of(whose) + 1;
    (0..too_many).for_each(|number| crate::help::set_mode(&server.root.write(&format!("opt/{number}"), "x"), 0o4755));
    let left = |alerts: &[Alert]| alerts.iter().filter(|alert| matches!(&alert.what, What::NotAll { left: LeftOut { list: List::Setuid, count: 1, .. } })).count();
    let (mut watch, alerts) = server.begin(NOW);
    assert_eq!((left(&alerts), left(&looks(&mut watch, NOW, 5))), (0, 1));
    drop(watch);
    // the first round through the folders is not over when the watch begins
    let (mut watch, alerts) = server.begin(NOW + 100_000);
    assert_eq!((left(&alerts), left(&looks(&mut watch, NOW + 100_000, 5))), (0, 0));
    // the list is in order for longer than a minute, and too short once more
    std::fs::remove_file(server.root.0.join("opt/0")).unwrap();
    assert_eq!(left(&looks(&mut watch, NOW + 110_000, 90)), 0);
    crate::help::set_mode(&server.root.write("opt/0", "x"), 0o4755);
    assert_eq!(left(&looks(&mut watch, NOW + 210_000, 5)), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn the_kernel_tells_of_a_unit_that_is_written_in_its_place() {
    let server = Server::new();
    let unit = "etc/systemd/system/x.service";
    server.root.write(unit, "[Service]\nExecStart=/usr/bin/x\n");
    let (mut watch, _) = server.begin(NOW);
    let mut notice = Notice::new().unwrap();
    watch.listen(&mut notice);
    assert_eq!(looks(&mut watch, NOW, 2), vec![]);
    server.root.write(unit, "[Service]\nExecStart=/tmp/x\n");
    let heard = notice.wait(Duration::from_secs(5));
    assert_eq!(sentences(&watch.on_notice(heard, NOW + 3_000)), ["critical changed"]);
}

#[cfg(target_os = "linux")]
#[test]
fn whoever_opens_the_file_that_looks_like_a_key_is_told_at_once() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    let mut notice = Notice::new().unwrap();
    watch.listen(&mut notice);
    assert_eq!(watch.without_canary(), Vec::<PathBuf>::new().as_slice());
    assert_eq!(looks(&mut watch, NOW, 2), vec![], "the watch itself never opens it");
    assert_eq!(notice.wait(Duration::ZERO), Heard::Nothing);
    let canary = watch.canaries.files()[0].clone();
    fs::read(&canary).unwrap();
    let heard = notice.wait(Duration::from_secs(5));
    let alerts = watch.on_notice(heard, NOW + 3_000);
    assert!(matches!(&alerts[..], [Alert { what: What::Touched { canary: said }, .. }] if *said == canary.display().to_string()), "{alerts:?}");
    drop(watch.end(NOW + 4_000));
    assert!(!canary.exists());
}

#[test]
fn a_kernel_that_is_too_old_is_told_once() {
    let server = Server::new();
    server.root.write("etc/os-release", "ID=ubuntu\nVERSION_ID=\"24.04\"\n");
    server.proc.write("version", "Linux version 6.8.0-100-generic (b@l) #1-Ubuntu SMP");
    let (mut watch, _) = server.begin(NOW);
    assert_eq!(sentences(&looks(&mut watch, NOW, 2)), ["warning weak"]);
    let (mut watch, _) = server.begin(NOW + 10_000);
    assert_eq!(sentences(&looks(&mut watch, NOW + 10_000, 2)), Vec::<String>::new());
}

#[test]
fn an_update_that_goes_back_is_explained_once_and_not_later() {
    let mut server = Server::new();
    server.vouched = Some(crate::digest(b"the newer program"));
    let (mut watch, _) = server.begin(NOW);
    let put = |watch: &mut Watch, text: &str, at: u64| {
        server.root.write("usr/bin/azci", text);
        sentences(&looks(watch, NOW + at, 1))
    };
    assert_eq!(put(&mut watch, "the newer program", 0), ["note changed"]);
    assert_eq!(put(&mut watch, "program one", 2_000), ["note changed"], "the way back");
    assert_eq!(put(&mut watch, "the newer program", 4_000), ["note changed"], "the update again");
    assert_eq!(put(&mut watch, "program one", 6_000 + WAY_BACK_MS), ["critical changed"], "too late: an old program is an attack");
}

#[test]
fn the_way_back_is_known_to_a_watch_that_was_started_again() {
    let mut server = Server::new();
    server.vouched = Some(crate::digest(b"the newer program"));
    let (mut watch, _) = server.begin(NOW);
    server.root.write("usr/bin/azci", "the newer program");
    assert_eq!(sentences(&looks(&mut watch, NOW, 1)), ["note changed"]);
    drop(watch);
    server.root.write("usr/bin/azci", "program one");
    let alerts = server.begin(NOW + 2_000).1;
    assert_eq!(sentences(&alerts), ["warning began-again", "note changed"], "it was killed, and that is told");
}

#[test]
fn a_command_that_puts_the_old_program_back_knows_whether_the_watch_rings() {
    let mut server = Server::new();
    server.vouched = Some(crate::digest(b"the newer program"));
    let (program, before) = (server.root.0.join("usr/bin/azci"), server.root.write("usr/bin/azci.prev", "program one"));
    let asks = |vouched: Option<String>, now: u64| rings_for(&server.net.desk_one(), &Test { root: server.root.0.clone(), refused: Arc::default(), vouched }, &program, &before, now);
    let rings = |now: u64| asks(None, now);
    let (mut watch, _) = server.begin(NOW);
    assert_eq!(rings(NOW), Rings::Yes, "no update was here");
    server.root.write("usr/bin/azci", "the newer program");
    assert_eq!(sentences(&looks(&mut watch, NOW, 1)), ["note changed"]);
    assert_eq!((rings(NOW + 2_000), rings(NOW + 2 * WAY_BACK_MS)), (Rings::No, Rings::Yes));
    // the way back leads to a signed release, and another program still runs
    assert_eq!(asks(Some(crate::digest(b"program one")), NOW + 2 * WAY_BACK_MS), Rings::No);
    // the watch says the same
    let later = NOW + 2 * WAY_BACK_MS;
    server.root.write("usr/bin/azci", "program one");
    assert_eq!(sentences(&looks(&mut watch, later, 1)), ["critical changed"]);
}

#[test]
fn tables_that_cost_much_are_read_less_often() {
    assert_eq!(tables_after(Duration::from_micros(700)), 0, "with every look");
    assert_eq!(tables_after(Duration::from_millis(5)), 1_000);
    assert_eq!(tables_after(Duration::from_secs(9)), TABLES_MS);
}

#[test]
fn tables_that_became_long_are_read_less_often_also_when_they_were_short_at_the_start() {
    let mut costs = Costs::default();
    assert_eq!(costs.pause(), TABLES_MS);
    let mut after = |ms: u64| {
        costs.put(Duration::from_millis(ms));
        costs.pause()
    };
    assert_eq!(after(0), 0);
    // one reading that waited for the processor
    assert_eq!([after(40), after(0)], [0, 0]);
    // from now on each one takes 5 ms: the short one is forgotten after five of them
    assert_eq!([after(5), after(5), after(5), after(5), after(5)], [0, 0, 0, 0, 1_000]);
    assert_eq!(after(0), 0, "and back at once");
}

#[test]
fn one_opening_of_a_marker_file_is_one_alert() {
    let server = Server::new();
    let (mut watch, _) = server.begin(NOW);
    let at = watch.places.len();
    let mut opened = |ms: u64| {
        let mut alerts = watch.on_notice(Heard::Changed(vec![at]), NOW + ms);
        alerts.extend(watch.look(NOW + ms + 1));
        alerts.iter().map(|alert| (alert.what.code(), alert.times)).collect::<Vec<_>>()
    };
    assert_eq!(opened(3_000), [("touched", 1)]);
    assert_eq!(opened(3_200), [], "the reading after the opening");
    assert_eq!(opened(68_000), [("touched", 1)], "a minute later it is told at once");
}

#[cfg(target_os = "linux")]
#[test]
fn a_part_that_an_update_left_closed_is_told_once_and_again_when_it_changes() {
    use crate::left::{leave, open_again, Condition, Left, PartKind};

    let server = Server::new();
    let folder = server.root.0.join("left");
    let of = |condition, why: &str| Left { kind: PartKind::Mail, part: "stalwart".to_string(), condition, from: "1.0".to_string(), to: "1.1".to_string(), why: why.to_string() };
    leave(&folder, &of(Condition::Closed, "one")).unwrap();
    let (mut watch, _) = server.begin(NOW);
    assert_eq!(sentences(&looks(&mut watch, NOW, 5)), ["warning left"]);
    leave(&folder, &of(Condition::Closed, "two")).unwrap();
    let (mut watch, _) = server.begin(NOW + 10_000);
    let again = looks(&mut watch, NOW + 10_000, 5);
    assert!(again.iter().all(|alert| alert.what.code() != "left"), "the same after a new start: {again:?}");
    assert!(watch.is_still_left(&What::Left { left: of(Condition::Closed, "one") }));
    leave(&folder, &of(Condition::NeedsLook, "three")).unwrap();
    assert_eq!(sentences(&looks(&mut watch, NOW + 20_000, 5)), ["warning left"]);
    server.root.write("left/odd.json", "{}");
    open_again(&folder, PartKind::Mail, "stalwart").unwrap();
    assert_eq!(sentences(&looks(&mut watch, NOW + 30_000, 5)), ["warning left-not-read"], "the odd file may be about the part");
    fs::remove_file(folder.join("odd.json")).unwrap();
    assert_eq!(sentences(&looks(&mut watch, NOW + 40_000, 5)), ["note left-no-more"]);
}
