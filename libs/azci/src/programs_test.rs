use std::{collections::BTreeSet, fs, path::Path};

/// Every program of the host that the source starts by its name or by its whole path, and what it does there. A program that is started by a variable
/// (the compiler, the engine, the program of a step) is read from its own configuration. A new name is a decision, so it is added here
/// with its reason.
static PROGRAMS: [(&str, &str); 33] = [
    ("/usr/bin/osascript", "shows a desktop notice on macOS"),
    ("/usr/bin/setpriv", "asks the copy of azci that makes boxes for its version, as a user who can do nothing"),
    ("/usr/sbin/sysctl", "tells whether azci is emulated on a Mac node (sysctl.proc_translated)"),
    ("bash", "runs the script of a step and of a regress case"),
    ("cmd", "runs a hook command on a Windows node"),
    ("curl", "downloads the Release and index files of an apt mirror"),
    ("firewall-cmd", "reads and changes the firewall rules of a node with firewalld"),
    ("gh", "asks GitHub with the login of the person who runs azci"),
    ("git", "reads the checkout, its commits and its branches"),
    ("icacls", "leaves a new folder to its user on Windows"),
    ("ifconfig", "lists the subnets of a Mac node"),
    ("ip", "lists the subnets of a Linux node"),
    ("launchctl", "starts and ends the service of azci on macOS"),
    ("loginctl", "reads whether the user of a Linux node stays logged in"),
    ("memory_pressure", "reads the free memory of a Mac node"),
    ("net", "asks a Windows node whether it runs with administrator rights"),
    ("netsh", "removes the firewall rules of azci on a Windows node"),
    ("nice", "starts a native job behind everything else on the machine"),
    ("node", "reads the version of the Node on the path of a Linux node"),
    ("notify-send", "shows a desktop notice on Linux"),
    ("systemd-run", "puts the box of a native job into a cgroup with its limits"),
    ("powershell", "reads and sets the firewall rules of a Windows node"),
    ("ps", "reads the memory, the times and the children of a process"),
    ("schtasks", "creates, asks for and ends the logon task of azci on Windows"),
    ("sh", "runs a hook command on a Unix node"),
    ("ssh", "starts azci on an ssh node"),
    ("ssh-keygen", "prints the fingerprint of a host key"),
    ("ssh-keyscan", "reads the host key of a machine whose fingerprint --host-key gives"),
    ("sudo", "runs a change of the firewall with the rights of an administrator"),
    ("systemctl", "starts and ends the user service of azci on Linux"),
    ("tar", "packs and unpacks the checkout and the outputs of a job"),
    ("taskkill", "ends a process tree on Windows"),
    ("ufw", "reads and changes the firewall rules of a node with ufw"),
];

/// The forms in which the source starts a program by its name: the word between the quotes after the opening is the name, and the
/// text after the closing quote starts with the second part. `ask("ps", &[..])` of the metrics and of the memory read, `ask(&["ufw", ..])`
/// of the firewall and of the lingering check, `argv(&["systemctl", ..])`, `tolerant(&["netsh", ..])` and `step(&["ufw", ..])` of the steps
/// that change a firewall, `vec!["launchctl".into(), ..]` of the service commands, `shown_by("notify-send", ..)` of a desktop notice.
/// The programs that libs/run-program starts are a `Program::file("...")` or `Program::on_path("...")` of it, also under another name.
static FORMS: [(&str, &str); 15] = [
    ("::file(\"", ""),
    ("::on_path(\"", ""),
    ("::usual(\"", ""),
    ("::named(\"", ""),
    ("Command::new(\"", ""),
    ("shown_by(\"", ""),
    ("download_with(\"", ""),
    ("ask(\"", ""),
    ("ask(&[\"", ""),
    ("argv(&[\"", ""),
    ("run_privileged(&[\"", ""),
    ("tolerant(&[\"", ""),
    ("step(&[\"", ""),
    ("vec![\"", "\".into()"),
    ("wrapped = vec![\"", ""),
];

/// The names that the source files below `folder` (test files left out) start through one of the forms of [`FORMS`].
fn started_by_name(folder: &Path, found: &mut BTreeSet<String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            started_by_name(&path, found);
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("_test.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        for (opening, second) in FORMS {
            let mut rest = text.as_str();
            while let Some(at) = rest.find(opening) {
                rest = &rest[at + opening.len()..];
                if let Some(end) = rest.find('"') {
                    if rest[end..].starts_with(second) && !rest[..end].is_empty() && rest[..end].chars().all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c)) {
                        found.insert(rest[..end].to_string());
                    }
                }
            }
        }
    }
}

#[test]
fn every_program_that_the_source_starts_by_name_has_a_row_with_its_reason() {
    let mut found = BTreeSet::new();
    started_by_name(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
    let rows: BTreeSet<String> = PROGRAMS.iter().map(|(name, _)| name.to_string()).collect();
    let missing: Vec<&String> = found.difference(&rows).collect();
    assert!(missing.is_empty(), "programs that the source starts and the table lacks: {missing:?}");
    let stale: Vec<&String> = rows.difference(&found).collect();
    assert!(stale.is_empty(), "rows whose program is missing from the source: {stale:?}");
    assert!(PROGRAMS.iter().all(|(_, reason)| reason.len() >= 10), "every row has a reason");
}
