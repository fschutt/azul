use super::*;
use crate::mesh::net::{
    keys::{Identity, Owner},
    scratch,
};

fn store_at(dir: &Path) -> Store {
    Store { root: dir.join("store") }
}

fn exe() -> PathBuf {
    PathBuf::from("/home/me/.local/bin/azci")
}

fn unit(store: &Store) -> Unit {
    unit_of(&exe(), store, Path::new("/home/me/.azlin/ci"))
}

fn env<'a>(manager: Manager, dir: &'a Path, store: &'a Store, home: &'a Home) -> Env<'a> {
    Env { manager, user_home: dir, store, home, user: Some("me") }
}

fn found_network(home: &Home) {
    let (owner, identity) = (Owner::generate().unwrap(), Identity::generate().unwrap());
    let _ = members::found(home, &owner, &identity, "pc", "home").unwrap();
}

#[test]
fn the_unit_runs_the_hidden_word_in_the_folder_of_the_jobs_with_both_folders() {
    let store = Store { root: PathBuf::from("/home/me/.local/share/azci") };
    let unit = unit(&store);
    assert_eq!(unit.name, "azci-listener");
    assert_eq!(unit.program, exe());
    assert_eq!(unit.args, ["__serve"]);
    assert_eq!(unit.folder, store.root);
    assert_eq!(unit.env, [("AZCI_HOME".to_string(), "/home/me/.local/share/azci".to_string()), ("AZCI_NODE_HOME".to_string(), "/home/me/.azlin/ci".to_string())]);
    let text = service::unit_text(Manager::Systemd, &unit);
    assert!(text.contains("ExecStart=/home/me/.local/bin/azci __serve\n") && text.contains("Restart=on-failure"), "{text}");
    assert!(text.contains("KillMode=process\n"), "the jobs it started go on when it is restarted: {text}");
}

#[test]
fn the_line_names_what_the_port_and_how_to_remove_it() {
    let unit = unit(&Store { root: PathBuf::from("/s") });
    assert_eq!(
        installed_line(Manager::Systemd, &unit, 7477),
        "installed the systemd user unit azci-listener: this machine takes jobs from the machines of its network on UDP port 7477; remove it with: azci uninstall"
    );
    let mac = installed_line(Manager::Launchd, &unit, 4000);
    assert!(mac.starts_with("installed the launchd agent azci-listener:") && mac.contains("on UDP port 4000, and starts when you log in; remove it with: azci uninstall"), "{mac}");
    assert!(installed_line(Manager::Schtasks, &unit, 1).contains("scheduled task azci-listener"));
    for manager in [Manager::Systemd, Manager::Launchd, Manager::Schtasks] {
        let line = installed_line(manager, &unit, 7477);
        assert_eq!(line.lines().count(), 1, "one line: {line}");
        for banned in ["untested", "not run"] {
            assert!(!line.contains(banned), "{line}");
        }
    }
}

#[test]
fn the_file_of_the_listener_says_the_port_and_goes_stale() {
    let beat = Beat { port: 7477, pid: 42, at: 1000, lets_in: LetsIn::Members };
    assert_eq!(Beat::parse(&beat.to_text()), Some(beat.clone()));
    let closed = Beat { lets_in: LetsIn::Nobody("this is the list of another network".to_string()), ..beat.clone() };
    assert_eq!(Beat::parse(&closed.to_text()), Some(closed.clone()));
    let long = Beat { lets_in: LetsIn::Nobody(format!("one\ntwo {}", "x".repeat(5000))), ..beat.clone() }.to_text();
    assert!(long.len() < MOST_BEAT_BYTES && long.lines().count() == 4, "{long}");
    assert!(beat.fresh(1000) && beat.fresh(1000 + FRESH_S) && !beat.fresh(1000 + FRESH_S + 1));
    assert!(beat.fresh(1000 - FRESH_S) && !beat.fresh(1000 - FRESH_S - 1), "a clock that went back is not trusted far");
    for bad in ["", "port=1\npid=2\n", "port=x\npid=1\nat=2\n", "garbage", "port=70000\npid=1\nat=1\n"] {
        assert_eq!(Beat::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn running_is_read_from_the_file_of_the_mesh_folder() {
    let keep1 = scratch("listener-beat");
    let home = Home::at(keep1.to_path_buf());
    assert_eq!(running_port(&home, now_s()), None);
    write_beat(&home, 7480, &LetsIn::Members).unwrap();
    assert_eq!(running_port(&home, now_s()), Some(7480));
    assert_eq!(running_port(&home, now_s() + 10 * FRESH_S), None, "a listener that stopped renewing is not running");
    clear_beat(&home);
    assert_eq!(running_port(&home, now_s()), None);
    std::fs::write(home.listening_file(), "x".repeat(10_000)).unwrap();
    assert_eq!(running_port(&home, now_s()), None, "a file over the cap is not read");
}

#[test]
fn install_writes_the_unit_starts_it_and_lets_the_user_linger() {
    let dir = scratch("listener-install");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    let unit = unit(&store);
    let mut seen: Vec<String> = Vec::new();
    let mut run = |words: &[String]| {
        seen.push(words.join(" "));
        Ok(())
    };
    let mut ask = |_: &[String]| Ok("Linger=no\n".to_string());
    let done = install(&env(Manager::Systemd, &dir, &store, &home), &unit, &mut run, &mut ask).unwrap();
    assert_eq!(done.port, settings::LISTENER_PORT);
    assert!(done.file.as_ref().unwrap().is_file());
    assert!(std::fs::read_to_string(done.file.as_ref().unwrap()).unwrap().contains("ExecStart=/home/me/.local/bin/azci __serve"));
    assert!(seen.iter().any(|c| c.contains("enable --now azci-listener.service")), "{seen:?}");
    assert!(seen.iter().any(|c| c == "loginctl enable-linger me"), "{seen:?}");
    assert!(done.line.ends_with("; ran loginctl enable-linger me, so the service starts at boot, before a login (undo: loginctl disable-linger me)"), "{}", done.line);
    assert_eq!(done.next.len(), 1, "{:?}", done.next);
    assert!(done.next[0].contains("azci network create") && done.next[0].contains("azci join"), "{:?}", done.next);
    assert!(store.root.is_dir(), "the working folder of the unit exists");
}

#[test]
fn a_linger_that_the_system_refuses_stays_a_next_line() {
    let dir = scratch("listener-linger-refused");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    found_network(&home);
    let mut run = |words: &[String]| if words[0] == "loginctl" { Err("interactive authentication is required".to_string()) } else { Ok(()) };
    let mut ask = |_: &[String]| Ok("Linger=no\n".to_string());
    let done = install(&env(Manager::Systemd, &dir, &store, &home), &unit(&store), &mut run, &mut ask).unwrap();
    assert!(!done.line.contains("linger"), "{}", done.line);
    assert_eq!(done.next, ["Next: loginctl enable-linger me   (the service then starts at boot, before a login; undo: loginctl disable-linger me)"]);
}

#[test]
fn a_machine_in_a_network_with_lingering_gets_no_next_line() {
    let dir = scratch("listener-network");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    found_network(&home);
    assert!(has_network(&home));
    let mut run = |_: &[String]| Ok(());
    let mut ask = |_: &[String]| Ok("Linger=yes\n".to_string());
    let done = install(&env(Manager::Systemd, &dir, &store, &home), &unit(&store), &mut run, &mut ask).unwrap();
    assert!(done.next.is_empty(), "{:?}", done.next);
    // a question that cannot be answered gives no news about lingering
    let mut no_answer = |_: &[String]| Err("no loginctl".to_string());
    assert!(install(&env(Manager::Systemd, &dir, &store, &home), &unit(&store), &mut run, &mut no_answer).unwrap().next.is_empty());
}

#[test]
fn the_port_of_the_settings_is_the_port_of_the_line() {
    let dir = scratch("listener-port");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    settings::set(&store, "mesh", "port", "4000").unwrap();
    let mut run = |_: &[String]| Ok(());
    let mut ask = |_: &[String]| Err("none".to_string());
    let done = install(&env(Manager::Launchd, &dir, &store, &home), &unit(&store), &mut run, &mut ask).unwrap();
    assert_eq!(done.port, 4000);
    assert!(done.line.contains("UDP port 4000"), "{}", done.line);
    assert_eq!(done.next.len(), 1, "launchd has no lingering: {:?}", done.next);
    let json: serde_json::Value = serde_json::from_str(&done.json(Manager::Launchd, &unit(&store))).unwrap();
    assert_eq!((json["v"].as_u64(), json["kind"].as_str(), json["port"].as_u64(), json["remove"].as_str()), (Some(1), Some("listener"), Some(4000), Some("azci uninstall")));
}

#[test]
fn a_command_that_fails_ends_the_install_with_what_it_said() {
    let dir = scratch("listener-fail");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    let mut run = |words: &[String]| if words.contains(&"enable".to_string()) { Err("Failed to connect to bus".to_string()) } else { Ok(()) };
    let mut ask = |_: &[String]| Err("none".to_string());
    let why = install(&env(Manager::Systemd, &dir, &store, &home), &unit(&store), &mut run, &mut ask).unwrap_err();
    assert!(why.contains("Failed to connect to bus"), "{why}");
}

#[test]
fn remove_takes_the_unit_and_the_file_of_the_listener_away() {
    let dir = scratch("listener-remove");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    let unit = unit(&store);
    let mut run = |_: &[String]| Ok(());
    let mut ask = |_: &[String]| Err("none".to_string());
    let done = install(&env(Manager::Systemd, &dir, &store, &home), &unit, &mut run, &mut ask).unwrap();
    write_beat(&home, 7477, &LetsIn::Members).unwrap();
    let line = remove(&env(Manager::Systemd, &dir, &store, &home), &unit, &mut run, &mut ask).unwrap();
    assert!(line.starts_with("removed the systemd user unit azci-listener;"), "{line}");
    assert!(!done.file.unwrap().exists() && !home.listening_file().exists());
    // a second remove finds no unit and says so; it runs no command
    let mut never = |words: &[String]| -> Result<(), String> { panic!("ran {words:?}") };
    let again = remove(&env(Manager::Systemd, &dir, &store, &home), &unit, &mut never, &mut ask).unwrap();
    assert_eq!(again, "no listener service is installed on this machine");
}

#[test]
fn the_program_of_a_unit_is_the_file_the_caller_names() {
    let installed = exe();
    let replaced = PathBuf::from("/home/me/.local/bin/azci.prev");
    assert_eq!(program_of(Some(&installed), Ok(replaced.clone())).unwrap(), installed);
    assert_eq!(program_of(None, Ok(replaced.clone())).unwrap(), replaced);
    let broken = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
    assert_eq!(program_of(None, Err(broken)).unwrap_err(), "no such file");
    let broken = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
    assert_eq!(program_of(Some(&installed), Err(broken)).unwrap(), installed);
}

#[test]
fn a_restart_after_update_writes_the_unit_with_the_installed_file() {
    let dir = scratch("listener-restart");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    let mut run = |_: &[String]| Ok(());
    let mut ask = |_: &[String]| Err("none".to_string());
    let env = env(Manager::Systemd, &dir, &store, &home);
    let node_dir = Path::new("/home/me/.azlin/ci");
    // a machine whose unit file is missing has nothing to start again
    let installed = unit_of(&exe(), &store, node_dir);
    assert_eq!(restart_unit(&env, &installed, None, &mut run, &mut ask).unwrap(), None);
    // the listener of the old program runs from azci.prev
    let old = unit_of(Path::new("/home/me/.local/bin/azci.prev"), &store, node_dir);
    let file = install(&env, &old, &mut run, &mut ask).unwrap().file.unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("ExecStart=/home/me/.local/bin/azci.prev __serve\n"));
    // the restart that follows the update names the installed file
    let program = program_of(Some(&exe()), Ok(PathBuf::from("/home/me/.local/bin/azci.prev"))).unwrap();
    let line = restart_unit(&env, &unit_of(&program, &store, node_dir), None, &mut run, &mut ask).unwrap().unwrap();
    assert!(line.starts_with("the listener was started again on UDP port "), "{line}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("ExecStart=/home/me/.local/bin/azci __serve\n") && !text.contains("azci.prev"), "{text}");
}

#[test]
fn the_status_line_says_installed_running_waiting_or_not_installed() {
    let dir = scratch("listener-state");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    let unit = unit(&store);
    let mut ask = |_: &[String]| Err("none".to_string());
    let mut run = |_: &[String]| Ok(());
    let e = env(Manager::Systemd, &dir, &store, &home);

    let before = state(&e, &unit, &mut ask, now_s());
    assert_eq!(before, State { installed: false, running: None, lets_in: LetsIn::Members, waiting: false, port: 7477 });
    assert_eq!(status_line(Manager::Systemd, &unit, &before), "listener: not installed; `azci network create NAME` or `azci join NAME` makes this machine take the jobs of its network");

    install(&e, &unit, &mut run, &mut ask).unwrap();
    let waiting = state(&e, &unit, &mut ask, now_s());
    assert!(waiting.installed && waiting.waiting && waiting.running.is_none());
    assert_eq!(
        status_line(Manager::Systemd, &unit, &waiting),
        "listener: installed (systemd user unit azci-listener), waiting for a network: azci network create, or azci join; it then serves on UDP port 7477"
    );

    found_network(&home);
    let down = state(&e, &unit, &mut ask, now_s());
    assert!(down.installed && !down.waiting && down.running.is_none());
    assert!(status_line(Manager::Systemd, &unit, &down).contains("but not running"), "{}", status_line(Manager::Systemd, &unit, &down));

    write_beat(&home, 7477, &LetsIn::Members).unwrap();
    let up = state(&e, &unit, &mut ask, now_s());
    assert_eq!(up.running, Some(7477));
    assert_eq!(
        status_line(Manager::Systemd, &unit, &up),
        "listener: running on UDP port 7477 (systemd user unit azci-listener); remove it with: azci uninstall"
    );
}

#[test]
fn a_scheduled_task_is_installed_when_the_query_finds_it() {
    let dir = scratch("listener-task");
    let (store, home) = (store_at(&dir), Home::at(dir.join("mesh")));
    let unit = unit(&store);
    let e = env(Manager::Schtasks, &dir, &store, &home);
    let mut found = |words: &[String]| if words[..2] == ["schtasks", "/Query"] { Ok(String::new()) } else { Err("no".to_string()) };
    assert!(state(&e, &unit, &mut found, now_s()).installed);
    let mut missing = |_: &[String]| Err("ERROR: The system cannot find the file specified.".to_string());
    assert!(!state(&e, &unit, &mut missing, now_s()).installed);
}
