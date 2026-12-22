//! The services are built against one revision of the shared contract (azul's
//! `examples/azlin-contract`, a sibling checkout): `iso/AZUL_CONTRACT` names its contract version
//! and the digest of its golden fixtures, so a sibling checkout at another revision fails here
//! instead of in a client's hands. It also names the azul commit (pushed to github.com/fschutt/azul)
//! that CI checks out as the sibling, since a runner has no checkout of its own.
//!
//! The file is a pin (ARCH27 RF12, iso/docs/TESTING.md "Pins"): `rf12_pin_azul_contract` writes
//! it under `UPDATE_PINS=1` from the contract this build compiled, never by hand.

use std::path::{Path, PathBuf};

/// `iso/AZUL_CONTRACT`: the contract version, the fixtures digest and the azul commit.
fn pin() -> (u32, String, Option<String>) {
    let path = pin_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} cannot be read: {e}", path.display()));
    let mut contract = None;
    let mut fixtures = None;
    let mut commit = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("AZUL_CONTRACT: {line:?} is not `key = value`"));
        match key.trim() {
            "contract" => contract = value.trim().parse::<u32>().ok(),
            "fixtures" => fixtures = Some(value.trim().to_string()),
            "commit" => commit = Some(value.trim().to_string()),
            other => panic!("AZUL_CONTRACT: unknown key {other:?}"),
        }
    }
    (
        contract.expect("AZUL_CONTRACT names `contract = <n>`"),
        fixtures.expect("AZUL_CONTRACT names `fixtures = <digest>`"),
        commit,
    )
}

/// The contract crate's directory in the azul checkout.
const CONTRACT_DIR: &str = "examples/azlin-contract";

/// `iso/AZUL_CONTRACT`'s path.
fn pin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../AZUL_CONTRACT")
}

/// The sibling azul checkout this build compiled the contract from (iso/Cargo.toml's `../../azul`).
fn sibling() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../azul")
}

/// `git -C <dir> <args>`: its output, trimmed, or what git said.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("git {args:?}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Why `commit` of the azul checkout `azul` is no pin for this build (C05), or `None` when it is
/// one: it is a commit there; its contract crate is the checkout's, the one this build compiled
/// (nothing changed or added since); and it is pushed - a remote branch holds it, or the checkout
/// is CI's fetch of it by its SHA (shallow, at it), which only a pushed commit survives.
fn unfit(azul: &Path, commit: &str) -> Option<String> {
    let name = azul.display();
    let spec = format!("{commit}^{{commit}}");
    if let Err(e) = git(azul, &["cat-file", "-e", spec.as_str()]) {
        return Some(format!("{commit} is no commit of {name} ({e})"));
    }
    if git(azul, &["diff", "--quiet", commit, "--", CONTRACT_DIR]).is_err() {
        return Some(format!(
            "{commit}'s {CONTRACT_DIR} is not the one in {name} (this build compiled that one)"
        ));
    }
    match git(
        azul,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            CONTRACT_DIR,
        ],
    ) {
        Ok(added) if added.is_empty() => {}
        Ok(added) => {
            return Some(format!(
                "{name}'s {CONTRACT_DIR} has files no commit holds: {added}"
            ))
        }
        Err(e) => return Some(e),
    }
    let remote = git(azul, &["branch", "-r", "--contains", commit]).unwrap_or_default();
    let fetched_by_ci = git(azul, &["rev-parse", "--is-shallow-repository"]).as_deref()
        == Ok("true")
        && git(azul, &["rev-parse", "HEAD"]).as_deref() == Ok(commit);
    if remote.is_empty() && !fetched_by_ci {
        return Some(format!(
            "{commit} is on no remote branch of {name}: not pushed, so CI cannot fetch it"
        ));
    }
    None
}

/// The azul commit AZUL_CONTRACT names, as the code computes it: the pinned one while it fits
/// ([`unfit`]); else the checkout's HEAD or its upstream branch, the first that fits. Neither
/// fitting is an error that says why each did not.
fn fitting_commit(azul: &Path, pinned: Option<&str>) -> Result<String, String> {
    let mut why = Vec::new();
    for c in pinned.into_iter().chain(["HEAD", "@{upstream}"]) {
        let spec = format!("{c}^{{commit}}");
        let full = match git(azul, &["rev-parse", "--verify", spec.as_str()]) {
            Ok(full) => full,
            Err(e) => {
                why.push(format!("{c}: {e}"));
                continue;
            }
        };
        match unfit(azul, &full) {
            None => return Ok(full),
            Some(w) => why.push(format!("{c}: {w}")),
        }
    }
    Err(format!(
        "no azul commit holds the contract this build compiled and is pushed; commit and push it in \
         the azul repository (the azul session's), then regenerate: {}\n{}",
        crate::pins::REGENERATE,
        why.join("\n")
    ))
}

/// AZUL_CONTRACT's text with `contract`, `fixtures` and `commit` set: every other line as it is.
fn with_pins(text: &str, contract: u32, fixtures: &str, commit: &str) -> String {
    let mut out: String = text
        .lines()
        .map(|line| match line.split_once('=').map(|(k, _)| k.trim()) {
            Some("contract") if !line.starts_with('#') => format!("contract = {contract}"),
            Some("fixtures") if !line.starts_with('#') => format!("fixtures = {fixtures}"),
            Some("commit") if !line.starts_with('#') => format!("commit = {commit}"),
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

/// The pin (ARCH27 RF12, C05): AZUL_CONTRACT names the contract version and the fixtures digest of
/// the contract this build compiled, and an azul commit that holds that contract and is pushed.
/// Computed here, written here under `UPDATE_PINS=1`.
#[test]
fn rf12_pin_azul_contract() {
    let path = pin_path();
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} cannot be read: {e}", path.display()));
    let (_, _, pinned) = pin();
    let commit = fitting_commit(&sibling(), pinned.as_deref()).unwrap_or_else(|e| panic!("{e}"));
    let want = with_pins(
        &text,
        azlin_contract::CONTRACT_VERSION,
        &azlin_contract::fixtures_digest(),
        &commit,
    );
    crate::pins::file(&path, &want);
}

/// C05: an azul commit that is not pushed, or does not hold the contract the build compiled, is no
/// pin; the generator then takes a pushed one that does, and only that. A scratch repository with
/// the contract's directory stands in for azul.
#[test]
fn rf12_c05_an_unpushed_or_other_contract_commit_is_no_pin() {
    // a scratch directory of this run (no tempfile in this crate), removed at the end
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        Scratch(std::env::temp_dir().join(format!("azlin-c05-{}-{nanos}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let azul = dir.0.as_path();
    let identity: &[&str] = &[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "-c",
        "commit.gpgsign=false",
    ];
    let run = |args: &[&str]| git(azul, &[identity, args].concat()).unwrap();
    run(&["init", "-q"]);
    let lib = azul.join(CONTRACT_DIR).join("src/lib.rs");
    std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
    std::fs::write(&lib, "pub const CONTRACT_VERSION: u32 = 3;\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "contract 3"]);
    let first = run(&["rev-parse", "HEAD"]);
    let why = unfit(azul, &first).expect("an unpushed commit is no pin");
    assert!(why.contains("not pushed"), "{why}");
    assert!(unfit(azul, &"0".repeat(40)).is_some(), "no such commit");
    // pushed: a remote branch holds it
    run(&["update-ref", "refs/remotes/origin/main", first.as_str()]);
    assert_eq!(
        unfit(azul, &first),
        None,
        "pushed and the checkout's contract"
    );
    assert_eq!(
        fitting_commit(azul, Some(first.as_str())),
        Ok(first.clone())
    );
    // the checkout's contract moves on: the pin no longer holds it
    std::fs::write(&lib, "pub const CONTRACT_VERSION: u32 = 4;\n").unwrap();
    let why = unfit(azul, &first).expect("another contract");
    assert!(why.contains("is not the one in"), "{why}");
    // committed, not pushed: nothing fits yet
    run(&["commit", "-q", "-am", "contract 4"]);
    let second = run(&["rev-parse", "HEAD"]);
    let err = fitting_commit(azul, Some(first.as_str())).unwrap_err();
    assert!(
        err.contains("UPDATE_PINS=1") && err.contains("not pushed"),
        "{err}"
    );
    // pushed: the generator takes it
    run(&["update-ref", "refs/remotes/origin/main", second.as_str()]);
    assert_eq!(
        fitting_commit(azul, Some(first.as_str())),
        Ok(second.clone())
    );
    // a file the commit lacks is not in the pin either
    std::fs::write(azul.join(CONTRACT_DIR).join("src/new.rs"), "\n").unwrap();
    let why = unfit(azul, &second).expect("an untracked file of the contract");
    assert!(why.contains("no commit holds"), "{why}");
}

#[test]
fn rf12_the_contract_pin_rewrites_only_its_three_lines() {
    let text = "# a comment = with an equals sign\ncontract = 2\nfixtures = fnv1a64:00\n# commit = in a comment\ncommit = aaaa\n";
    assert_eq!(
        with_pins(text, 3, "fnv1a64:11", "bbbb"),
        "# a comment = with an equals sign\ncontract = 3\nfixtures = fnv1a64:11\n# commit = in a comment\ncommit = bbbb\n"
    );
}

#[test]
fn the_proto_codes_are_the_contracts() {
    // azlin-proto re-exports the contract's enum: one set of codes for the nodes, the token
    // server and the apps.
    let code: crate::AzlinError = azlin_contract::AzlinError::QuotaExceeded;
    assert_eq!(code.as_str(), "quota_exceeded");
    assert_eq!(
        crate::errors::AzlinError::parse("map_stale"),
        Some(crate::AzlinError::MapStale)
    );
}

#[test]
fn the_payment_crates_are_azuls_public_ones() {
    // The methods registry and the payment sandbox are public azul crates: the services build
    // them from the sibling checkout, so no private copy can drift from what other apps use.
    let iso = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = std::fs::read_to_string(iso.join("Cargo.toml")).expect("iso/Cargo.toml");
    for name in ["azul-pay-methods", "azul-pay-sandbox"] {
        assert!(
            !iso.join("crates").join(name).exists(),
            "iso/crates/{name} is a private copy of azul's crate"
        );
        let dep = format!("{name} = {{ path = \"../../azul/examples/{name}\" }}");
        assert!(
            manifest.contains(&dep),
            "iso/Cargo.toml does not take {name} from azul: want `{dep}`"
        );
    }
}

#[test]
fn ci_checks_out_the_azul_commit_azul_contract_names() {
    // A runner has no sibling checkout: the workflows fetch this commit of github.com/fschutt/azul
    // as ../azul (.github/actions/azul-sibling), so it has to be a full SHA they can fetch.
    let (_, _, commit) = pin();
    let commit = commit.expect("AZUL_CONTRACT names `commit = <the azul commit CI checks out>`");
    assert!(
        commit.len() == 40
            && commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "AZUL_CONTRACT: commit {commit:?} is not a full lowercase SHA-1"
    );
    // the action reads the line with this pattern
    let text = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../AZUL_CONTRACT"),
    )
    .expect("AZUL_CONTRACT");
    assert!(
        text.lines().any(|l| l == format!("commit = {commit}")),
        "AZUL_CONTRACT: write the line as `commit = <sha>`, the form the workflows read"
    );
}
