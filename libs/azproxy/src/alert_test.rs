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

#[test]
fn the_unit_sees_the_processes_and_writes_its_own_folder_only() {
    let system = unit_text("/var/lib/azproxy", &Instance::new(None).unwrap());
    assert!(system.contains("ExecStart=/usr/local/bin/azproxy alert serve --root /var/lib/azproxy\n"), "{system}");
    assert!(system.contains("User=azproxy\n") && system.contains("ReadWritePaths=/var/lib/azproxy\n") && !system.contains("ProtectProc") && !system.contains("PrivateTmp"), "{system}");
    let user = unit_text("%h/.local/share/azproxy", &Instance::new(None).unwrap().in_mode(Mode::User));
    assert!(user.contains("ExecStart=%h/.local/bin/azproxy alert serve --root %h/") && !user.contains("User=") && user.contains("WantedBy=default.target"), "{user}");
}

#[cfg(all(feature = "server", target_os = "linux"))]
#[test]
fn the_dns_hook_of_a_website_is_known_below_the_proxy_only() {
    use azlin_watch::watch::{Connects, Depth, Host, Service};

    let dir = azul_storage::testing::TempDir::new("azproxy-alert-hook");
    let store = Store::new(dir.path());
    let host = here::Azproxy { store: store.clone() };
    let service = |program: &'static str| Service { program, word: "serve", starts: &[], depth: Depth::All, connects: Connects::NotLimited };
    let words = "/bin/sh /opt/hook.sh present example.org abc";
    assert!(!host.is_named(&service("azproxy"), words), "no website has a hook");
    // the settings are read when a program is judged, so a hook that was named while the watch runs is known too
    let site = store.ensure_site("example.org").unwrap();
    crate::acme_dns::Config::hook(&crate::acme::CommandHook::new("/opt/hook.sh"), 30).unwrap().save(&site).unwrap();
    assert!(host.is_named(&service("azproxy"), words));
    assert!(!host.is_named(&service("azrun"), words) && !host.is_named(&service("azproxy"), "/bin/sh /opt/other.sh present example.org abc"));
}
