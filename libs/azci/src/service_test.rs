use super::*;
use crate::scratch::Scratch;

fn unit() -> Unit {
    Unit {
        name: "azci-watch-origin-push".to_string(),
        program: PathBuf::from("/home/me/.local/bin/azci"),
        args: vec!["__ci-watch".to_string(), "ci:push".to_string(), "--remote".to_string(), "origin".to_string()],
        folder: PathBuf::from("/home/me/my repo"),
        env: vec![("AZCI_HOME".to_string(), "/home/me/azci home".to_string())],
        about: "azci ci watch origin ci:push".to_string(),
    }
}

fn home(name: &str) -> Scratch {
    let home = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-service-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    Scratch::new(home)
}

#[test]
fn a_systemd_unit_runs_the_program_in_the_folder_and_keeps_it_running() {
    let text = unit_text(Manager::Systemd, &unit());
    assert!(text.contains("Description=azci ci watch origin ci:push\n"), "{text}");
    assert!(text.contains("WorkingDirectory=/home/me/my repo\n"), "systemd refuses a path in quotes: {text}");
    assert!(text.contains("ExecStart=/home/me/.local/bin/azci __ci-watch ci:push --remote origin\n"), "{text}");
    assert!(text.contains("Environment=\"AZCI_HOME=/home/me/azci home\"\n"), "{text}");
    assert!(text.contains("Restart=on-failure") && text.contains("WantedBy=default.target"), "{text}");
    let (before, service) = text.split_once("[Service]").unwrap();
    assert!(before.contains("\nStartLimitIntervalSec=0\n") && service.contains("\nRestartSec=1\n"), "one that ends often comes back all the same: {text}");
}

#[test]
fn a_service_gets_no_new_rights_and_makes_no_namespace_unless_it_makes_boxes() {
    let mut u = unit();
    let text = unit_text(Manager::Systemd, &u);
    for line in ["NoNewPrivileges=yes", "SystemCallArchitectures=native", "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK", "RestrictNamespaces=yes"] {
        assert!(text.split_once("[Service]\n").unwrap().1.lines().any(|there| there == line), "{line}: {text}");
    }
    u.args.push("--native".to_string());
    let text = unit_text(Manager::Systemd, &u);
    assert!(text.contains("\nNoNewPrivileges=yes\n") && !text.contains("RestrictNamespaces"), "{text}");
}

#[test]
fn what_keeps_running_is_told_by_its_first_words() {
    let keeps = |words: &[&str]| crate::keeps_running(words.first().map(std::ffi::OsStr::new), words.get(1).map(std::ffi::OsStr::new));
    // the first word of the unit above, and of every other service of AzCI
    assert!(keeps(&[unit().args[0].as_str()]) && keeps(&["__serve"]) && keeps(&["mesh", "serve"]));
    assert!(!keeps(&[]) && !keeps(&["mesh"]) && !keeps(&["mesh", "status"]) && !keeps(&["run", "serve"]) && !keeps(&["__ci-job"]));
}

#[test]
fn a_percent_and_a_dollar_in_a_path_cannot_be_read_as_systemd_words() {
    let mut u = unit();
    u.folder = PathBuf::from("/srv/100%/a$b");
    u.args.push("50%$x".to_string());
    u.env.push(("A".to_string(), "50%Z$y".to_string()));
    let text = unit_text(Manager::Systemd, &u);
    assert!(text.contains("WorkingDirectory=/srv/100%%/a$b\n"), "{text}");
    // a dollar begins a variable in the command only
    assert!(text.contains(" \"50%%$$x\"\n") && text.contains("Environment=\"A=50%%Z$y\"\n"), "{text}");
}

#[test]
fn a_launchd_agent_has_a_label_the_arguments_and_keep_alive() {
    let text = unit_text(Manager::Launchd, &unit());
    assert!(text.contains("<key>Label</key><string>io.azlin.azci-watch-origin-push</string>"), "{text}");
    assert!(text.contains("    <string>/home/me/.local/bin/azci</string>\n    <string>__ci-watch</string>\n    <string>ci:push</string>"), "{text}");
    assert!(text.contains("<key>WorkingDirectory</key><string>/home/me/my repo</string>"), "{text}");
    assert!(text.contains("<key>AZCI_HOME</key><string>/home/me/azci home</string>"), "{text}");
    assert!(text.contains("<key>KeepAlive</key><true/>") && text.contains("<key>RunAtLoad</key><true/>"), "{text}");
}

#[test]
fn xml_in_a_path_is_escaped() {
    let mut u = unit();
    u.folder = PathBuf::from("/a&b/<c>");
    assert!(unit_text(Manager::Launchd, &u).contains("<string>/a&amp;b/&lt;c&gt;</string>"));
}

/// The folder of a repository, a branch and a variable are values: `cmd.exe` read `&` and `%NAME%` in them.
#[test]
fn a_scheduled_task_has_no_shell_and_its_values_stay_as_they_are() {
    let home = home("task");
    let mut u = unit();
    u.folder = home.join("a & echo HOSTILE & %PATH%");
    u.args.push("x\" & echo HOSTILE".to_string());
    u.env.push(("A".to_string(), "1\" && echo HOSTILE".to_string()));
    let mut seen: Vec<Vec<String>> = Vec::new();
    let mut run = |words: &[String]| {
        seen.push(words.to_vec());
        Ok(())
    };
    let file = install(Manager::Schtasks, &home, &u, &mut run).unwrap().unwrap();
    assert_eq!(seen[0].last(), Some(&format!("\"/home/me/.local/bin/azci\" __task \"{}\"", file.display())), "the line of the task holds two paths and our own word");

    let task = of_the_task(&[file.display().to_string()]).unwrap();
    assert_eq!(task, Task { folder: u.folder.display().to_string(), env: u.env.clone(), args: u.args.clone() });
    assert!(of_the_task(&[]).is_err());
}

/// An azci that was moved away since: the task says which file is missing, and does not end without a word.
#[test]
fn a_scheduled_task_whose_program_is_gone_says_so() {
    let home = home("gone");
    let task = Task { folder: home.display().to_string(), env: vec![("A".to_string(), "1".to_string())], args: vec!["__serve".to_string()] };
    let program = std::path::absolute(home.join("azci-that-is-gone")).unwrap();
    let why = start_of(program, task).run().unwrap_err().to_string();
    assert!(why.contains("azci-that-is-gone"), "{why}");
}

#[test]
fn each_manager_has_its_own_file_or_none() {
    let h = Path::new("/home/me");
    assert_eq!(unit_path(Manager::Systemd, h, &unit()), Some(PathBuf::from("/home/me/.config/systemd/user/azci-watch-origin-push.service")));
    assert_eq!(unit_path(Manager::Launchd, h, &unit()), Some(PathBuf::from("/home/me/Library/LaunchAgents/io.azlin.azci-watch-origin-push.plist")));
    assert_eq!(unit_path(Manager::Schtasks, h, &unit()), Some(PathBuf::from("/home/me/AppData/Local/azci/tasks/azci-watch-origin-push.json")));
}

#[test]
fn the_commands_start_and_stop_the_service_by_its_manager() {
    let u = unit();
    let systemd = install_commands(Manager::Systemd, &u, None, 501);
    assert_eq!(systemd[0], ["systemctl", "--user", "daemon-reload"]);
    assert_eq!(systemd[1], ["systemctl", "--user", "enable", "--now", "azci-watch-origin-push.service"]);
    let file = PathBuf::from("/h/a.plist");
    let launchd = install_commands(Manager::Launchd, &u, Some(&file), 501);
    assert_eq!(launchd[1], ["launchctl", "bootstrap", "gui/501", "/h/a.plist"]);
    let tasks = install_commands(Manager::Schtasks, &u, None, 0);
    assert_eq!(tasks[0][..8], ["schtasks", "/Create", "/F", "/SC", "ONLOGON", "/TN", "azci-watch-origin-push", "/TR"]);
    assert_eq!(tasks[1], ["schtasks", "/Run", "/TN", "azci-watch-origin-push"]);
    assert_eq!(remove_commands(Manager::Systemd, &u, None, 0)[0][2], "disable");
    assert_eq!(remove_commands(Manager::Launchd, &u, Some(&file), 501)[0], ["launchctl", "bootout", "gui/501", "/h/a.plist"]);
    assert_eq!(remove_commands(Manager::Schtasks, &u, None, 0)[1], ["schtasks", "/Delete", "/F", "/TN", "azci-watch-origin-push"]);
}

#[test]
fn install_writes_the_file_and_runs_the_commands_in_order() {
    let home = home("install");
    let mut seen: Vec<String> = Vec::new();
    let mut run = |words: &[String]| {
        seen.push(words.join(" "));
        Ok(())
    };
    let file = install(Manager::Systemd, &home, &unit(), &mut run).unwrap().unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().contains("ExecStart="));
    assert_eq!(seen.len(), 3);
    assert!(seen[0].ends_with("daemon-reload") && seen[1].contains("enable --now") && seen[2].contains("restart"), "{seen:?}");
}

#[test]
fn a_command_that_fails_ends_the_install_and_says_what_it_said() {
    let home = home("fail");
    let mut run = |words: &[String]| if words.contains(&"enable".to_string()) { Err("Failed to connect to bus".to_string()) } else { Ok(()) };
    let why = install(Manager::Systemd, &home, &unit(), &mut run).unwrap_err();
    assert!(why.contains("systemctl --user enable --now azci-watch-origin-push.service") && why.contains("Failed to connect to bus"), "{why}");
}

#[test]
fn the_first_launchctl_command_may_fail_because_the_agent_is_not_there_yet() {
    let home = home("launchd");
    let mut seen = 0;
    let mut run = |words: &[String]| {
        seen += 1;
        if words[1] == "bootout" { Err("no such service".to_string()) } else { Ok(()) }
    };
    install(Manager::Launchd, &home, &unit(), &mut run).unwrap();
    assert_eq!(seen, 2);
}

#[test]
fn remove_stops_the_service_and_deletes_the_file_and_a_service_that_was_not_running_is_no_error() {
    let home = home("remove");
    let mut ok = |_: &[String]| Ok(());
    let file = install(Manager::Systemd, &home, &unit(), &mut ok).unwrap().unwrap();
    assert!(file.is_file());
    let mut not_running = |_: &[String]| Err("not loaded".to_string());
    remove(Manager::Systemd, &home, &unit(), &mut not_running).unwrap();
    assert!(!file.exists());
    // again, with no file
    remove(Manager::Systemd, &home, &unit(), &mut not_running).unwrap();
    // a scheduled task that cannot be deleted is an error
    let why = remove(Manager::Schtasks, &home, &unit(), &mut not_running).unwrap_err();
    assert!(why.contains("/Delete"), "{why}");
}

#[test]
fn names_are_made_safe() {
    assert_eq!(clean_name("origin ci:push"), "origin-ci-push");
    assert_eq!(clean_name("--x--"), "x");
    assert_eq!(clean_name(&"a".repeat(60)), "a".repeat(60));
    let (one, other) = (clean_name(&format!("{}push", "a".repeat(100))), clean_name(&format!("{}whole", "a".repeat(100))));
    assert!(one.len() == 60 && other.len() == 60 && one != other, "{one} {other}");
}

#[cfg(unix)]
#[test]
fn a_command_that_fails_says_its_first_line() {
    let why = run_for_real(&["/bin/sh".to_string(), "-c".to_string(), "echo oops first >&2; echo second >&2; exit 3".to_string()]).unwrap_err();
    assert_eq!(why, "oops first");
    let why = run_for_real(&["/bin/sh".to_string(), "-c".to_string(), "exit 4".to_string()]).unwrap_err();
    assert_eq!(why, "exit 4");
    assert!(run_for_real(&["/bin/true".to_string()]).is_ok() || run_for_real(&["/usr/bin/true".to_string()]).is_ok());
    assert!(run_for_real(&["/nonexistent/program".to_string()]).unwrap_err().contains("/nonexistent/program"));
}
