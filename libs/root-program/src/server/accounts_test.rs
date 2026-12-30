use std::{fs, os::unix::fs::PermissionsExt as _, rc::Rc};

use azlin_known::Why;
use azlin_orders::{
    frame::{self, Undo},
    server::NoTimer,
    testing::HOSTILE,
    Ended,
};

use super::{
    bed::{claras_list, claras_number, login, print, Bed, Unit, APP, BEN, BENS_NUMBER, CLARA, OURS},
    *,
};
use crate::{
    accounts::{By, Connection, Key},
    SignIn, UndoNo,
};

const FILE: &str = "/home/clara/.ssh/authorized_keys";

/// Out of all key files, and nobody leaves. What ends when somebody does is in `accounts/sessions_test.rs`.
fn keys(keys: &[&str]) -> Order {
    Order::TakeKeys { keys: keys.iter().map(|key| print(key)).collect(), keep: print(APP), ends: SessionsOf::TheseKeys }
}

fn looked(bed: &Bed) -> Accounts {
    match bed.done(Order::Look) {
        Done::Accounts(accounts) => accounts,
        other => panic!("{other:?}"),
    }
}

fn took(bed: &Bed, order: Order) -> TookKeys {
    match bed.done(order) {
        Done::TookKeys(took) => took,
        other => panic!("{other:?}"),
    }
}

fn of_clara() -> Connection {
    Connection { process: 4800, session: "first/session-4800.scope".into(), login: "clara".into(), by: By::Key(print(CLARA)) }
}

#[test]
fn a_look_lists_the_keys_and_the_open_connections() {
    let bed = Bed::new("accounts-look");
    bed.owned.bed.put("/root/.ssh/authorized_keys", &format!("ssh-ed25519 {APP} azlin-workspace\nfrom=\"10.0.0.1\",command=\"date -u\" ssh-ed25519 {BEN} ben at \u{1b}home\nssh-ed25519 AAAA nobody\n"));
    let found = looked(&bed);
    let of = |key: &str, about: &str| Key::Is { print: print(key), about: about.into() };
    let unreadable = Key::Unreadable { line: "ssh-ed25519 AAAA nobody".into() };
    assert_eq!(
        found.accounts,
        [
            Account {
                login: login("root"),
                whose: Whose::Ours { runs: Seen::Known(BTreeSet::new()) },
                keys: vec![of(APP, "ssh-ed25519 azlin-workspace"), of(BEN, "ssh-ed25519 ben at  home"), unreadable],
                more_keys: 0,
                taken: BTreeSet::new(),
                unread: vec![]
            },
            Account {
                login: login("clara"),
                whose: Whose::Other { runs: Seen::Known(BTreeSet::new()) },
                keys: vec![of(CLARA, "ssh-ed25519 clara@laptop")],
                more_keys: 0,
                taken: BTreeSet::new(),
                unread: vec![]
            },
        ]
    );
    assert_eq!((found.sign_in, found.other_ways), (Seen::Known(SignIn::KeyOnly), Seen::Known(BTreeSet::new())));
    // the connection of the order is not in the list
    assert_eq!((found.connections, found.old), (Seen::Known(vec![of_clara()]), Seen::Known(vec![])));
}

#[test]
fn a_look_says_what_it_could_not_read() {
    let bed = Bed::new("accounts-look-unread");
    bed.folder("/home/ben", 0o775);
    bed.folder("/home/ben/.ssh", 0o700);
    *bed.server.sshd.borrow_mut() = "authorizedkeyscommand /usr/bin/keys %u\ntrustedusercakeys /etc/ssh/ca.pub\nauthorizedprincipalscommand none\n".to_string();
    bed.owned.bed.put("/etc/ssh/sshd_config", "Match user anna\nMatch all\nMatch User anna Address 10.0.0.0/8\n");
    let found = looked(&bed);
    let ben = found.accounts.iter().find(|account| account.login == login("ben")).unwrap();
    assert_eq!((ben.keys.len(), &ben.unread), (0, &vec!["/home/ben/.ssh/authorized_keys".into()]));
    let ways = [OtherWay::Command("/usr/bin/keys %u".into()), OtherWay::Authority("/etc/ssh/ca.pub".into()), OtherWay::Match("Match User anna Address 10.0.0.0/8".into())];
    assert_eq!(found.other_ways, Seen::Known(BTreeSet::from(ways)));
    // a file that is named by itself is read, also through a link as on Fedora, and one that is not there is passed over as sshd does it
    bed.owned.bed.put("/etc/ssh/sshd_config", "Include /etc/ssh/Policy.config more.conf /etc/ssh/gone.conf\n");
    bed.owned.bed.put("/etc/ssh/policy.txt", "Match Address 10.0.0.0/8\n");
    bed.owned.bed.put("/etc/ssh/more.conf", "Include /etc/ssh/more.conf\nMatch Host x\n");
    std::os::unix::fs::symlink("/etc/ssh/policy.txt", bed.at("/etc/ssh/Policy.config")).unwrap();
    let matches = ["Match Address 10.0.0.0/8", "Match Host x"].map(|line| OtherWay::Match(line.into()));
    let Seen::Known(found) = looked(&bed).other_ways else { panic!("every file can be read") };
    assert!(matches.iter().all(|line| found.contains(line)), "{found:?}");
    // which files a pattern names is not worked out here
    bed.owned.bed.put("/etc/ssh/sshd_config", "Include /srv/*.conf\n");
    assert_eq!(looked(&bed).other_ways, Seen::NotKnown);
}

/// An account can fill its key file with any lines. It hides neither its own key by that nor the other accounts.
#[test]
fn a_file_with_very_many_lines_hides_nothing() {
    let bed = Bed::new("accounts-many-lines");
    bed.claras(FILE, &format!("{}ssh-ed25519 {CLARA} clara\n", "nonsense\n".repeat(5000)));
    let found = looked(&bed);
    let clara = found.accounts.iter().find(|account| account.login == login("clara")).unwrap();
    assert_eq!((clara.keys.len(), clara.more_keys), (KEYS_MOST, 5001 - KEYS_MOST));
    assert_eq!(took(&bed, keys(&[CLARA])).still, []);
    assert_eq!(bed.text(FILE), "nonsense\n".repeat(5000));
    // more than a file of this kind ever has: it is not read, and that is said
    bed.claras(FILE, &"n".repeat((4 << 20) + 1));
    assert_eq!(took(&bed, keys(&[CLARA])).still, [Still { login: login("clara"), file: FILE.into(), why: StillWhy::NotRead }]);
}

#[test]
fn a_key_goes_with_its_connections_and_the_rest_stays() {
    let bed = Bed::new("accounts-take");
    let rest = format!("# hers\r\n\nssh-ed25519 {BEN} ben\nno key\n");
    bed.claras(FILE, &format!("{rest}command=\"a \\\" b\" ssh-ed25519 {CLARA} clara\nssh-ed25519\t{CLARA}"));
    bed.connection(4900, claras_number(), "clara", Some(BEN));
    assert_eq!(took(&bed, keys(&[CLARA])), TookKeys { still: vec![], open: Seen::Known(vec![]) });
    assert_eq!(bed.text(FILE), rest);
    assert_eq!(fs::metadata(bed.at(FILE)).unwrap().permissions().mode() & 0o777, 0o600);
    // of two connections of the same account only the one of this key ended, with both processes of sshd
    let is_there = |process: u32| bed.has(&format!("/proc/{process}"));
    assert_eq!([OURS, 4800, 4801, 4900, 4901].map(is_there), [true, false, false, true, true]);
    // once more: it is gone already, and that is no error
    assert_eq!(took(&bed, keys(&[CLARA])), TookKeys { still: vec![], open: Seen::Known(vec![]) });
}

fn let_in(key: &str) -> Order {
    Order::LetIn { key: KeyLine::try_from(format!("ssh-ed25519 {key}")).unwrap(), like: print(APP) }
}

#[test]
fn a_new_key_opens_what_the_key_of_the_app_opens() {
    let bed = Bed::new("accounts-let-in");
    let ours = "/root/.ssh/authorized_keys";
    // the app signs in as root and at clara's account
    bed.claras(FILE, &format!("ssh-ed25519 {CLARA} clara\nno-pty ssh-ed25519 {APP} azlin-workspace\n"));
    let there = format!("ssh-ed25519 {APP} azlin-workspace\nssh-ed25519 {BEN} azlin-workspace\n");
    // once more changes nothing
    for _ in 0..2 {
        assert_eq!(bed.done(let_in(BEN)), Done::LetIn { not: vec![] });
        assert_eq!(bed.text(ours), there);
        assert_eq!(bed.text(FILE), format!("ssh-ed25519 {CLARA} clara\nno-pty ssh-ed25519 {APP} azlin-workspace\nno-pty ssh-ed25519 {BEN} azlin-workspace\n"));
    }
    // then the old one goes, and the new one stays
    let old_out = Order::TakeKeys { keys: BTreeSet::from([print(APP)]), keep: print(BEN), ends: SessionsOf::TheseKeys };
    assert_eq!(took(&bed, old_out).still, []);
    assert_eq!(bed.text(ours), format!("ssh-ed25519 {BEN} azlin-workspace\n"));
}

#[test]
fn a_key_is_let_in_only_beside_the_key_of_the_app() {
    let bed = Bed::new("accounts-let-in-not");
    let before = bed.text(FILE);
    // clara's file has the key of the app, and the app signs in as root
    bed.claras(FILE, &format!("ssh-ed25519 {APP} azlin-workspace\n"));
    bed.owned.bed.put("/root/.ssh/authorized_keys", &format!("ssh-ed25519 {BEN} ben\n"));
    assert_eq!(bed.no(let_in(CLARA)), No::NotKept);
    assert_eq!(bed.text(FILE), format!("ssh-ed25519 {APP} azlin-workspace\n"));
    bed.claras(FILE, &before);
    assert_eq!(bed.no(let_in(&BEN[..40])), No::NoKey);
}

#[test]
fn the_server_says_which_key_opened_the_connection_of_an_order() {
    let bed = Bed::new("accounts-own-connection");
    assert_eq!(bed.done(Order::OwnConnection), Done::OwnConnection(By::Key(print(APP))));
    // a line of an older process with the same number does not count
    bed.server.journal.borrow_mut().clear();
    bed.wrote(OURS, 3_000, &format!("Accepted publickey for root from 192.0.2.7 port 50412 ssh2: ED25519 {}", print(BEN).as_str()));
    assert_eq!(bed.done(Order::OwnConnection), Done::OwnConnection(By::NotKnown));
    bed.wrote(OURS, 6_000, "Accepted password for root from 192.0.2.7 port 50412 ssh2");
    assert_eq!(bed.done(Order::OwnConnection), Done::OwnConnection(By::NoKey));
    bed.server.fails.borrow_mut().insert("journalctl");
    assert_eq!(bed.done(Order::OwnConnection), Done::OwnConnection(By::NotKnown));
}

fn opens(key: &str, opens: Opens) -> Order {
    Order::KeyOpens { key: print(key), opens }
}

const ONLY: &str = "restrict,command=\"/usr/local/bin/azlin-root order\"";
const ROOTS: &str = "/root/.ssh/authorized_keys";

#[test]
fn a_key_that_opens_only_orders_needs_the_yes_of_a_new_connection() {
    let bed = Bed::new("accounts-only-orders");
    let before = format!("# ours\nssh-ed25519 {APP} azlin-workspace\nssh-ed25519 {BEN} ben\n");
    let after = format!("# ours\n{ONLY} ssh-ed25519 {APP} azlin-workspace\nssh-ed25519 {BEN} ben\n");
    bed.owned.bed.put(ROOTS, &before);
    assert_eq!(bed.done(opens(APP, Opens::OnlyOrders)), Done::KeyOpens(Opens::OnlyOrders));
    assert_eq!(bed.text(ROOTS), after);
    // nobody says yes
    bed.owned.bed.later(Duration::from_secs(301));
    assert!(matches!(bed.owned.timer(), Ok(Undo::CameBack { .. })));
    assert_eq!(bed.text(ROOTS), before);

    assert_eq!(bed.done(opens(APP, Opens::OnlyOrders)), Done::KeyOpens(Opens::OnlyOrders));
    let of = bed.owned.now();
    bed.owned.bed.later(Duration::from_secs(1));
    assert_eq!(bed.owned.frame(frame::Order::Keep { of }), Ended::Done(frame::Done::Kept));
    bed.owned.bed.later(Duration::from_secs(301));
    assert_eq!(bed.owned.timer(), Ok(Undo::Quiet));
    assert_eq!(bed.text(ROOTS), after);
    // once more changes nothing, and nothing waits for a yes
    assert_eq!(bed.done(opens(APP, Opens::OnlyOrders)), Done::KeyOpens(Opens::OnlyOrders));
    assert_eq!(bed.owned.look().undo, Undo::Quiet);
    // a new key opens no more than the old one
    bed.done(let_in(CLARA));
    assert!(bed.text(ROOTS).contains(&format!("\n{ONLY} ssh-ed25519 {CLARA} azlin-workspace\n")));

    for key in [APP, CLARA] {
        assert_eq!(bed.done(opens(key, Opens::Shell)), Done::KeyOpens(Opens::Shell));
    }
    assert_eq!(bed.text(ROOTS), before.replace(&format!("{APP} azlin-workspace\n"), &format!("{APP} azlin-workspace\nssh-ed25519 {CLARA} azlin-workspace\n")));
}

#[test]
fn what_a_key_opens_stays_when_the_server_could_not_take_it_back() {
    let bed = Bed::new("accounts-only-orders-not");
    let refused = |key: &str, no: No| {
        let before = bed.text(ROOTS);
        assert_eq!(bed.no(opens(key, Opens::OnlyOrders)), no);
        assert_eq!(bed.text(ROOTS), before);
    };
    refused(BEN, No::NotKept);
    bed.owned.bed.machine.timer.set(Err(NoTimer::NoSystemd));
    refused(APP, No::Undo(UndoNo::NoTimer));
    bed.owned.bed.machine.timer.set(Ok(()));
    // somebody wrote options for this key, and they would be lost
    bed.owned.bed.put(ROOTS, &format!("from=\"192.0.2.7\" ssh-ed25519 {APP} azlin-workspace\n"));
    refused(APP, No::OtherOptions);
    // the app signs in at an account that can change its own key file
    bed.claras(FILE, &format!("ssh-ed25519 {APP} azlin-workspace\n"));
    bed.owned.bed.machine.came_by.set(Read::Known(CameBy { process: 4800, user: claras_number() }));
    refused(APP, No::NotAsRoot);
}

#[test]
fn the_app_never_shuts_itself_out() {
    let bed = Bed::new("accounts-own-key");
    let before = [bed.text(FILE), bed.text("/root/.ssh/authorized_keys")];
    assert_eq!(bed.no(keys(&[CLARA, APP])), No::WouldTakeOwn);
    // both keys in one line, wherever they stand in it
    bed.owned.bed.put("/root/.ssh/authorized_keys", &format!("ssh-ed25519 {APP} azlin-workspace {CLARA}\n"));
    assert_eq!(bed.no(keys(&[CLARA])), No::WouldTakeOwn);
    // the key of the app lets it in at clara's account, and it signs in as root
    bed.owned.bed.put("/root/.ssh/authorized_keys", "ssh-ed25519 AAAA nobody\n");
    bed.claras(FILE, &format!("{}ssh-ed25519 {APP} azlin-workspace\n", before[0]));
    assert_eq!(bed.no(keys(&[CLARA])), No::NotKept);
    // nobody knows who signed in
    bed.owned.bed.put("/root/.ssh/authorized_keys", &before[1]);
    bed.owned.bed.machine.came_by.set(Read::NotKnown(Why::NoAnswer));
    assert_eq!(bed.no(keys(&[CLARA])), No::OwnLogin);
    assert!(bed.text(FILE).starts_with(&before[0]));
    assert_eq!((bed.called("End"), bed.called("Kill")), (0, 0));
}

#[test]
fn a_key_that_a_program_writes_back_is_named() {
    let bed = Bed::new("accounts-comes-back");
    let (at, text) = (bed.at(FILE), bed.text(FILE));
    *bed.server.meanwhile.borrow_mut() = Some(Box::new(move || fs::write(&at, &text).unwrap()));
    assert_eq!(took(&bed, keys(&[CLARA])).still, [Still { login: login("clara"), file: FILE.into(), why: StillWhy::CameBack }]);
}

#[test]
fn a_connection_that_nobody_can_match_to_a_key_is_named_and_stays() {
    let bed = Bed::new("accounts-unknown-connection");
    bed.connection(4900, BENS_NUMBER, "ben", None);
    // the line is from another process that had this number before
    bed.wrote(4900, 3_000, &format!("Accepted publickey for ben from 192.0.2.7 port 1 ssh2: ED25519 {}", print(CLARA).as_str()));
    // somebody who has not signed in yet
    bed.process(5000, "sshd-session", 700, 0, "sshd-session: root [priv]", "/system.slice/ssh.service");
    bed.process(5001, "sshd-session", 5000, 104, "sshd-session: root [net]", "/system.slice/ssh.service");
    bed.server.stubborn.borrow_mut().extend([4800, 4801]);
    let ben = Connection { process: 4900, session: "first/session-4900.scope".into(), login: "ben".into(), by: By::NotKnown };
    let open = took(&bed, keys(&[CLARA])).open;
    let Seen::Known(mut open) = open else { panic!("not known") };
    open.sort_by_key(|connection| connection.process);
    assert_eq!(open, [of_clara(), ben]);
    assert!(bed.has("/proc/4900") && bed.called("Kill 4800") == 1);

    // without the line about our own connection the journal has gaps, and nobody knows which
    bed.server.journal.borrow_mut().retain(|line| !line.contains(&format!("\"{OURS}\"")));
    bed.server.stubborn.borrow_mut().clear();
    assert_eq!(took(&bed, keys(&[CLARA])).open, Seen::NotKnown);
    assert!(bed.has("/proc/4800"));
}

/// The bed of [`Bed::new`], and clara has a website with a timer, a crontab, a job for later, and a program that she started.
fn with_everything(name: &str) -> Bed {
    let bed = Bed::new(name);
    let clara: &'static str = "clara";
    bed.server.units.borrow_mut().extend([
        ("site.service", Unit { user: clara, file: "enabled", active: "active", started_by: "" }),
        ("copy.service", Unit { user: clara, file: "static", active: "inactive", started_by: "copy.timer" }),
        ("copy.timer", Unit { user: "", file: "enabled", active: "active", started_by: "" }),
        ("user@1.service", Unit { user: clara, file: "static", active: "active", started_by: "" }),
        ("web.service", Unit { user: "www-data", file: "enabled", active: "active", started_by: "" }),
    ]);
    bed.claras("/var/spool/cron/crontabs/clara", "@daily true\n");
    bed.folder("/var/spool/cron/atjobs", 0o1770);
    bed.claras("/var/spool/cron/atjobs/a00001", "later\n");
    bed.owned.bed.put("/var/lib/systemd/linger/clara", "");
    bed.place().make_folder(Path::new("/etc/cron.d"), 0o755).unwrap();
    bed.owned.bed.put("/etc/cron.d/site", "PATH=/bin\n# m h dom mon dow user\n*/5 * * * * clara /srv/run\n");
    bed.owned.bed.put("/etc/cron.d/other", "*/5 * * * * root echo clara\n@reboot ben /srv/run\n");
    let number = claras_number();
    bed.process(6000, "site", 1, number, "/srv/site", "/system.slice/site.service");
    bed.process(6001, "node", 1, number, "node", "/user.slice/user-1.slice/session-9.scope");
    bed.process(6002, "chat", 1, number, "chat", &format!("/user.slice/user-{number}.slice/user@{number}.service/app.slice/chat.service"));
    bed.process(6003, "systemd", 1, number, "systemd --user", &format!("/user.slice/user-{number}.slice/user@{number}.service/init.scope"));
    bed
}

fn end(name: &str) -> Order {
    Order::End { account: login(name) }
}

fn stays(bed: &Bed, order: Order) -> Vec<Runs> {
    match bed.done(order) {
        Done::Ended { stays: Seen::Known(runs), stopped: _ } | Done::Back { stays_away: runs } => runs.into_iter().collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_look_names_what_would_stop() {
    let bed = with_everything("accounts-runs");
    let clara = looked(&bed).accounts.into_iter().find(|account| account.login == login("clara")).unwrap();
    let runs = [
        Runs::Unit("site.service".into()),
        Runs::Unit("copy.service".into()),
        Runs::Unit("copy.timer".into()),
        Runs::OwnUnit("chat.service".into()),
        Runs::Lingers,
        Runs::Job("/var/spool/cron/crontabs/clara".into()),
        Runs::Job("/var/spool/cron/atjobs/a00001".into()),
        Runs::JobOfRoot("/etc/cron.d/site".into()),
        Runs::Program("node".into()),
    ];
    assert_eq!(clara.whose, Whose::Other { runs: Seen::Known(BTreeSet::from(runs)) });
    // without an answer of systemd it can be the account of a service
    bed.server.fails.borrow_mut().insert("systemctl show");
    let clara = looked(&bed).accounts.into_iter().find(|account| account.login == login("clara")).unwrap();
    assert_eq!(clara.whose, Whose::Other { runs: Seen::NotKnown });
}

/// Root starts by itself what everybody could have put there who was signed in as root.
#[test]
fn a_look_names_what_was_set_up_in_the_account_of_the_app() {
    let bed = Bed::new("accounts-runs-ours");
    bed.claras("/var/spool/cron/crontabs/root", "@hourly /root/run\n");
    bed.owned.bed.put("/var/lib/systemd/linger/root", "");
    bed.process(6000, "run", 1, 0, "run", "/user.slice/user-0.slice/user@0.service/app.slice/run.service");
    // what the server itself runs as root is not in this list
    bed.process(6001, "cron", 1, 0, "cron", "/system.slice/cron.service");
    let root = looked(&bed).accounts.into_iter().find(|account| account.login == login("root")).unwrap();
    let runs = [Runs::OwnUnit("run.service".into()), Runs::Lingers, Runs::Job("/var/spool/cron/crontabs/root".into())];
    assert_eq!(root.whose, Whose::Ours { runs: Seen::Known(BTreeSet::from(runs)) });
}

/// The person who ends an account sees before which websites go with it.
#[test]
fn a_look_names_the_websites_of_an_account() {
    let bed = Bed::new("accounts-websites");
    let runs = || match looked(&bed).accounts.into_iter().find(|account| account.login == login("clara")).unwrap().whose {
        Whose::Other { runs: Seen::Known(runs) } => runs.into_iter().collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    for folder in ["/home/clara/.local", "/home/clara/.local/share", "/home/clara/.local/share/azproxy", "/home/clara/.local/share/azproxy/sites"] {
        bed.folder(folder, 0o755);
    }
    bed.folder("/home/clara/.local/share/azproxy/sites/example.org", 0o755);
    // the folder is there, and azproxy does not run
    assert_eq!(runs(), []);
    let number = claras_number();
    bed.process(6000, "azproxy", 1, number, "azproxy serve", &format!("/user.slice/user-{number}.slice/user@{number}.service/app.slice/azproxy.service"));
    let service = Runs::OwnUnit("azproxy.service".into());
    assert_eq!(runs(), [service.clone(), Runs::Website("example.org".into())]);
    // a second one, which root has set up. A folder of another program beside it is not looked into
    for folder in ["/var/lib/azproxy-two", "/var/lib/azproxy-two/sites", "/var/lib/azproxy-two/sites/shop.example", "/var/lib/other/sites/no.example"] {
        bed.folder(folder, 0o755);
    }
    assert_eq!(runs(), [service.clone(), Runs::Website("example.org".into()), Runs::Website("shop.example".into())]);
    // it runs, and its folder is somewhere else
    for folder in ["/home/clara/.local/share/azproxy", "/var/lib/azproxy-two"] {
        fs::remove_dir_all(bed.at(folder)).unwrap();
    }
    assert_eq!(runs(), [service, Runs::WebsitesNotRead]);
}

#[test]
fn an_account_ends_whole_and_comes_back_whole() {
    let bed = with_everything("accounts-end");
    // only a person changes a file of root
    let of_root = Runs::JobOfRoot("/etc/cron.d/site".into());
    assert_eq!(stays(&bed, end("clara")), [of_root.clone()]);
    let states = |names: [&str; 4]| names.map(|name| (bed.server.units.borrow()[name].file, bed.server.units.borrow()[name].active));
    let names = ["site.service", "copy.service", "copy.timer", "web.service"];
    assert_eq!(states(names), [("disabled", "inactive"), ("static", "inactive"), ("disabled", "inactive"), ("enabled", "active")]);
    let files = ["/var/spool/cron/crontabs/clara", "/var/spool/cron/atjobs/a00001", "/var/lib/systemd/linger/clara", "/proc/6000", "/proc/6001", "/proc/4801"];
    assert_eq!(files.map(|file| bed.has(file)), [false; 6]);
    assert!(bed.has(&format!("/proc/{OURS}")) && bed.has(FILE));

    // a second end does not forget what the first one stopped
    let stopped = BTreeSet::from([
        Runs::Unit("site.service".into()),
        Runs::Unit("copy.timer".into()),
        Runs::Lingers,
        Runs::Job("/var/spool/cron/crontabs/clara".into()),
        Runs::Job("/var/spool/cron/atjobs/a00001".into()),
    ]);
    assert_eq!(bed.done(end("clara")), Done::Ended { stays: Seen::Known(BTreeSet::from([of_root])), stopped: Seen::Known(stopped) });
    // she has a new crontab, and it stays
    bed.claras(files[0], "new\n");
    let back = || stays(&bed, Order::BringBack { account: login("clara") });
    assert_eq!(back(), [Runs::Job(files[0].into())]);
    assert_eq!(states(names), [("enabled", "active"), ("static", "inactive"), ("enabled", "active"), ("enabled", "active")]);
    assert_eq!((bed.text(files[0]), bed.text(files[1]), bed.has(files[2])), ("new\n".into(), "later\n".into(), true));
    // the old one is not lost
    fs::remove_file(bed.at(files[0])).unwrap();
    assert_eq!(back(), []);
    assert_eq!(bed.text(files[0]), "@daily true\n");
    assert_eq!(bed.no(Order::BringBack { account: login("clara") }), No::NothingStopped);
}

#[test]
fn what_does_not_end_is_named() {
    let bed = with_everything("accounts-end-stays");
    bed.server.stubborn.borrow_mut().insert(6001);
    bed.server.fails.borrow_mut().insert("systemctl disable --quiet -- site.service");
    assert_eq!(stays(&bed, end("clara")), [Runs::Unit("site.service".into()), Runs::JobOfRoot("/etc/cron.d/site".into()), Runs::Program("node".into())]);
    // afterwards nobody can look any more
    let server = Rc::clone(&bed.server);
    *bed.server.meanwhile.borrow_mut() = Some(Box::new(move || _ = server.fails.borrow_mut().insert("systemctl show")));
    assert!(matches!(bed.done(end("clara")), Done::Ended { stays: Seen::NotKnown, stopped: Seen::Known(_) }));
}

#[test]
fn an_end_that_is_refused_changes_nothing() {
    let bed = with_everything("accounts-end-refused");
    let is_as_before = || {
        let changed = ["systemctl disable", "systemctl stop", "End", "Kill"].map(|call| bed.called(call));
        changed == [0; 4] && bed.has("/var/spool/cron/crontabs/clara") && bed.has("/var/lib/systemd/linger/clara")
    };
    assert_eq!(bed.no(end("root")), No::Ours);
    bed.owned.bed.machine.came_by.set(Read::Known(CameBy { process: OURS, user: claras_number() }));
    assert_eq!(bed.no(end("clara")), No::Ours);
    bed.owned.bed.machine.came_by.set(Read::NotThere);
    assert_eq!(bed.no(end("clara")), No::OwnLogin);
    bed.owned.bed.machine.came_by.set(Read::Known(CameBy { process: OURS, user: 0 }));
    assert!(is_as_before());

    bed.server.fails.borrow_mut().insert("systemctl list-unit-files");
    assert_eq!(bed.no(end("clara")), No::Runs);
    bed.server.fails.borrow_mut().clear();
    // a person changed the list of what is stopped
    let list = claras_list("clara");
    bed.place().make_folder(Path::new("/var/lib/azlin-root/ended"), 0o700).unwrap();
    for text in [r#"{"login":"anna","units":[],"lingers":"no","files":[]}"#, "{}"] {
        bed.owned.bed.put(&list, text);
        assert_eq!(bed.no(end("clara")), No::NotRecorded);
        assert_eq!(bed.text(&list), text);
    }
    assert!(is_as_before());
}

/// A name is compared with the names of the server. It is never a part of a command.
#[test]
fn a_name_that_a_shell_would_run_is_an_account_that_is_not_there() {
    let bed = Bed::new("accounts-hostile");
    for name in HOSTILE.iter().filter_map(|name| Login::try_from((*name).to_string()).ok()) {
        assert_eq!(bed.no(Order::End { account: name.clone() }), No::NoAccount);
        assert_eq!(bed.no(Order::EndSessions { account: name.clone(), which: Which::Every }), No::NoAccount);
        assert_eq!(*bed.server.calls.borrow(), ["getent passwd"]);
        assert_eq!(bed.no(Order::BringBack { account: name }), No::NoAccount);
        assert_eq!(*bed.server.calls.borrow(), ["getent passwd"]);
    }
}
