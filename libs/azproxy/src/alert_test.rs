use super::*;
use crate::unit::{Instance, Mode};

fn parsed(words: &str) -> Parsed {
    let command = crate::help::COMMANDS.iter().find(|command| command.name == "alert").unwrap();
    crate::args::parse(command, &words.split(' ').map(String::from).collect::<Vec<_>>()).unwrap()
}

#[test]
fn the_words_go_on_as_they_were_typed() {
    assert_eq!(words_of(&parsed("approve web1 --state 0123 --network main --json")), ["approve", "web1", "--state", "0123"]);
    assert_eq!(words_of(&parsed("seen --all --proxy a")), ["seen", "--all"]);
    assert_eq!(words_of(&parsed("expect web1 --file ./x --program /y --minutes 5 --network main")), ["expect", "web1", "--program", "/y", "--file", "./x", "--minutes", "5"]);
}

/// The owner approved how a server is, in the network `main`. The network was deleted and founded again, and the server is in the new one. Fails when the words
/// of before count there: whoever kept them could send them to the server and make the watch silent about what he changed.
#[test]
fn what_the_owner_approved_in_a_network_of_the_same_name_from_before_does_not_count() {
    use azlin_watch::signed::{Baseline, NotTaken, Signed};
    use crate::fixtures::{give_list, in_network, link_of, member_of, server_at};

    let dir = azul_storage::testing::TempDir::new("azproxy-alert-network");
    drop(rooms::Base::new(dir.path()).begin(&mut azul_crypto::rng::OsRng).unwrap());
    let owner = crate::records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap().1;
    let old = in_network("main", 9, &owner, &[("a", &server_at(dir.path()))]);
    let store = server_at(dir.path());
    let desk = desk_of(&store, Some(&old), &link_of(&store)).unwrap();
    let approved = |network: &str| Signed::sign(&Baseline { server: link_of(&store).to_string(), network: network.to_string(), serial: 5, at_ms: 1, items: Default::default() }, &owner).unwrap();
    desk.take_baseline(&approved(desk.network())).unwrap();
    assert!(desk.baseline(desk.own()).is_some() && desk.members().is_ok());

    crate::peers::takes::tests::leaves(&store, &owner);
    let alone = server_at(dir.path());
    let new = ServerList { origin: [7; 16], serial: 1, members: vec![member_of("a", &alone, "203.0.113.1")], ..old.clone() };
    give_list(&new, &owner, &[&alone]);
    let store = server_at(dir.path());
    let now = desk_of(&store, Some(&new), &link_of(&store)).unwrap();
    assert!(now.baseline(now.own()).is_none(), "the desk of the new network is empty");
    assert_eq!(now.take_baseline(&approved(desk.network())).unwrap_err(), NotTaken::OtherNetwork);
    assert!(desk.members().is_err(), "the desk of before has nobody who may say something");
    now.take_baseline(&approved(now.network())).unwrap();
}

#[test]
fn the_unit_sees_the_processes_and_writes_its_own_folder_only() {
    let system = unit_text("/var/lib/azproxy", &Instance::new(None).unwrap());
    assert!(system.contains("ExecStart=/usr/local/bin/azproxy alert serve --root /var/lib/azproxy\n"), "{system}");
    assert!(system.contains("User=azproxy\n") && system.contains("ReadWritePaths=/var/lib/azproxy\n") && !system.contains("ProtectProc") && !system.contains("PrivateTmp"), "{system}");
    let user = unit_text("%h/.local/share/azproxy", &Instance::new(None).unwrap().in_mode(Mode::User));
    assert!(user.contains("ExecStart=%h/.local/bin/azproxy alert serve --root %h/") && !user.contains("User=") && user.contains("WantedBy=default.target"), "{user}");
}

#[test]
fn the_program_prints_the_unit_that_alert_on_writes() {
    let print = |root: &str| {
        let mut out = Vec::new();
        print_unit(&parsed(&format!("unit --root {root}")), Some(Path::new("/home/ada")), &mut out).map(|()| String::from_utf8(out).unwrap())
    };
    assert_eq!(print("/var/lib/azproxy-shop").unwrap(), unit_text("/var/lib/azproxy-shop", &Instance::new(Some("shop")).unwrap()));
    let of_user = Instance::new(None).unwrap().in_mode(Mode::User);
    assert_eq!(print("/home/ada/.local/share/azproxy").unwrap(), unit_text("%h/.local/share/azproxy", &of_user));
    #[cfg(feature = "install")]
    assert!(from_afar::script_of(&of_user, Switch::On).contains(&print("/home/ada/.local/share/azproxy").unwrap()));
    assert_eq!(print("/srv/trial").unwrap_err().exit, 64, "a folder that no install makes");
}

#[cfg(all(feature = "server", target_os = "linux"))]
#[test]
fn the_dns_hook_of_a_website_is_known_below_the_proxy_only() {
    use azlin_watch::watch::{Depth, Host, Service};

    let dir = azul_storage::testing::TempDir::new("azproxy-alert-hook");
    let store = Store::new(dir.path());
    let host = here::Azproxy { store: store.clone(), units: Vec::new(), refused: Arc::default() };
    let service = |program: &'static str| Service { program, word: "serve", starts: &[], depth: Depth::All };
    let words = "/bin/sh /opt/hook.sh present example.org abc";
    assert!(!host.is_named(&service("azproxy"), words), "no website has a hook");
    // the settings are read when a program is judged, so a hook that was named while the watch runs is known too
    let site = store.ensure_site("example.org").unwrap();
    crate::acme_dns::Config::hook(&crate::acme::CommandHook::new("/opt/hook.sh"), 30).unwrap().save(&site).unwrap();
    assert!(host.is_named(&service("azproxy"), words));
    assert!(!host.is_named(&service("azrun"), words) && !host.is_named(&service("azproxy"), "/bin/sh /opt/other.sh present example.org abc"));
}

/// Two proxies on one server have two watches, and each sees the programs that the other one starts.
#[cfg(all(feature = "server", target_os = "linux"))]
#[test]
fn the_watch_and_the_proxy_have_rules_of_their_own() {
    let rule = |words: &str| here::SERVICES.iter().find(|service| service.is("azproxy", words)).map(|service| service.starts);
    let unit = unit_text("/var/lib/azproxy-shop", &Instance::new(Some("shop")).unwrap());
    let watch = unit.lines().find_map(|line| line.strip_prefix("ExecStart=")).unwrap();
    assert_eq!(rule(watch), Some(&["dpkg", "dpkg-query", "apt-get", "azrun"][..]), "{watch}");
    assert_eq!(rule("/usr/local/bin/azproxy serve --config /etc/azproxy/azproxy.conf --root /var/lib/azproxy"), Some(&["ps"][..]));
    assert_eq!(rule("azproxy alert on --ssh web1"), None, "a command of a person");
}

/// The state of the runner as it answers on `/v1/state` (azrun runner.rs), with the counts of the walls only.
#[cfg(all(feature = "server", target_os = "linux"))]
#[test]
fn the_refusals_of_the_runner_are_added_up_and_none_is_told_twice() {
    use azlin_watch::{alert::Wall, watch::Host};

    let of_runner = |began_ms: u64, functions: u64, sites: &[(&str, u64)]| {
        let sites: serde_json::Map<String, serde_json::Value> = sites.iter().map(|(name, all)| ((*name).to_string(), json!({ "live": 1, "refused": { "all": all, "kinds": [] } }))).collect();
        json!({ "program": "azrun", "began_ms": began_ms, "functions_refused": { "all": functions, "kinds": [] }, "sites": sites })
    };
    // the watch began at 100
    let state = |functions, sites: &[(&str, u64)]| of_runner(50, functions, sites);
    let new_host = || here::Azproxy { store: Store::new("/var/lib/azproxy"), units: Vec::new(), refused: Arc::new(std::sync::Mutex::new(here::Refused::since(100))) };
    let host = new_host();
    let after = |state: Option<serde_json::Value>| {
        host.refused.lock().unwrap().hear(state.as_ref());
        host.refusals()
    };
    assert!(host.refusals().is_empty(), "nobody has answered yet");
    assert_eq!(after(Some(state(0, &[("shop", 2)]))), [(Wall::Runner, 0)], "2 are older than the watch");
    assert_eq!(after(Some(state(1, &[("shop", 5), ("blog", 1)]))), [(Wall::Runner, 5)], "1 of a function, 3 of the shop, 1 of the blog");
    assert_eq!(after(None), [(Wall::Runner, 5)], "a runner that does not answer leaves the sum as it is");
    assert_eq!(after(Some(state(1, &[("blog", 1)]))), [(Wall::Runner, 5)], "the shop was taken off the server");
    assert_eq!(after(Some(state(0, &[("blog", 1)]))), [(Wall::Runner, 5)]);
    assert_eq!(after(Some(of_runner(200, 0, &[("blog", 0)]))), [(Wall::Runner, 5)], "the runner started again");
    assert_eq!(after(Some(of_runner(200, 0, &[("blog", 2)]))), [(Wall::Runner, 7)]);
    assert_eq!(after(Some(of_runner(300, 0, &[("blog", 2)]))), [(Wall::Runner, 9)], "and again: it has the same count, and all of them are new");
    assert_eq!(after(Some(json!({ "program": "azrun", "sites": { "blog": { "live": 1 } } }))), [(Wall::Runner, 9)], "a runner that does not count");

    // the first question gets no answer: the runner says whether it was there before the watch
    for (began_ms, count) in [(50, 0), (150, 2)] {
        let late = new_host();
        late.refused.lock().unwrap().hear(None);
        late.refused.lock().unwrap().hear(Some(&of_runner(began_ms, 0, &[("shop", 2)])));
        assert_eq!(late.refusals(), [(Wall::Runner, count)], "{began_ms}");
    }
}

/// systemd starts the watch again a second after its goodbye, so the stop follows at once.
#[cfg(feature = "install")]
#[test]
fn the_watch_is_stopped_right_behind_its_goodbye() {
    let text = from_afar::script_of(&Instance::new(Some("shop")).unwrap(), Switch::Off);
    let lines: Vec<&str> = text.lines().skip_while(|line| !line.contains("alert-azproxy-shop.service\" ]; then")).skip(1).collect();
    assert_eq!(lines[0], "$SUDO systemctl disable alert-azproxy-shop.service");
    assert!(lines[1].starts_with("$AS \"/usr/local/bin/azproxy\" alert stop --root '/var/lib/azproxy-shop'"), "{text}");
    assert_eq!(lines[2], "$SUDO systemctl stop alert-azproxy-shop.service");
    let unit = "/etc/systemd/system/alert-azproxy-shop.service";
    assert_eq!(lines[3], format!("$SUDO rm -f -- \"{unit}\" \"{unit}.prev\""), "what an update kept goes too");
}

/// The program of the test prints the words that it is started with.
#[cfg(all(feature = "server", target_os = "linux"))]
#[test]
fn the_units_of_a_proxy_and_its_runner_are_printed_as_an_update_does_it() {
    use std::path::Path;

    use azlin_watch::watch::Host;

    let echo = Path::new("/bin/echo");
    let host = |root: &str, runner| here::Azproxy { store: Store::new(root), units: here::units_of(Path::new(root), Some(Path::new("/home/ada")), echo, runner), refused: Arc::default() };
    let shop = host("/var/lib/azproxy-shop", Some(echo));
    let (of_proxy, of_runner) = (Path::new("/etc/systemd/system/azproxy-shop.service"), Path::new("/etc/systemd/system/azrun-shop.service"));
    assert_eq!((shop.printer(of_proxy).as_deref(), shop.printer(of_runner).as_deref()), (Some(echo), Some(echo)));
    assert_eq!(shop.printed(of_proxy).unwrap(), "print-unit --root /var/lib/azproxy-shop --instance shop\n");
    assert_eq!(shop.printed(of_runner).unwrap(), "print-unit --instance shop --engine /usr/local/lib/azrun/wasmer\n");
    assert_eq!(shop.printed(Path::new("/etc/systemd/system/alert-azproxy-shop.service")).unwrap(), "alert unit --root /var/lib/azproxy-shop\n");
    assert_eq!(shop.printer(Path::new("/etc/systemd/system/azproxy.service")), None, "another proxy");
    let of_user = host("/home/ada/.local/share/azproxy", None);
    assert_eq!(of_user.printed(Path::new("/home/ada/.config/systemd/user/azproxy.service")).unwrap(), "print-unit --root /home/ada/.local/share/azproxy --mode user\n");
    assert_eq!(host("/srv/trial", Some(echo)).units.len(), 0, "a folder that no install makes");
}
