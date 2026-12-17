use std::{collections::BTreeSet, fs, path::Path};

/// Every program of the host that the source starts by its name, and what it does there. A program that is started by a variable
/// (the compiler, the engine, the program of a step) is read from its own configuration. A new name is a decision, so it is added here
/// with its reason.
static PROGRAMS: [(&str, &str); 14] = [
    ("bash", "runs the script of a step and of a regress case"),
    ("cmd", "runs a hook command on a Windows node"),
    ("curl", "downloads the Release and index files of an apt mirror"),
    ("gh", "asks GitHub with the login of the person who runs azci"),
    ("git", "reads the checkout, its commits and its branches"),
    ("icacls", "leaves a new folder to its user on Windows"),
    ("notify-send", "shows a desktop notice on Linux"),
    ("osascript", "shows a desktop notice on macOS"),
    ("sh", "runs a hook command on a Unix node"),
    ("ssh", "starts azci on an ssh node"),
    ("ssh-keygen", "prints the fingerprint of a host key"),
    ("ssh-keyscan", "reads the host key of a machine that discover found"),
    ("tar", "packs and unpacks the checkout and the outputs of a job"),
    ("taskkill", "ends a process tree on Windows"),
];

/// The names in `Command::new("name")` of the source files below `folder`, test files left out, and the names that
/// `download_with("name", ...)` gives to `Command::new` (the download of the apt indexes starts its program through it).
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
        for opening in ["Command::new(\"", "download_with(\""] {
            let mut rest = text.as_str();
            while let Some(at) = rest.find(opening) {
                rest = &rest[at + opening.len()..];
                if let Some(end) = rest.find('"') {
                    found.insert(rest[..end].to_string());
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
