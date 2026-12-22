use std::io::Write as _;

use azul_storage::testing::TempDir;

use crate::{
    cli::{run as cli, Env, Vars},
    keychain::Keychain,
    store::Store,
};

fn go(dir: &TempDir, line: &str) -> (i32, String, String) {
    let words: Vec<String> = line.split_whitespace().map(|word| word.replace("ROOT", &dir.path().join("r").display().to_string())).collect();
    let env = Env { home: Some(dir.path().join("home")), keychain: Keychain::files(), exe_dir: None, ssh_dir: None, #[cfg(feature = "install")] ssh: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, cloudflare_api: None };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli(&words, &env, &mut out, &mut err);
    let _ = err.flush();
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn a_server_answers_for_a_site_and_refuses_what_is_none() {
    let dir = TempDir::new("db-cmd");
    let store = Store::new(dir.path().join("r"));
    store.ensure_site("wp.example.org").unwrap();
    let (code, out, err) = go(&dir, "database here --site wp.example.org --root ROOT --json");
    assert_eq!(code, 0, "{err}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["site"], true);
    assert_ne!(go(&dir, "database here --site ../x --root ROOT").0, 0);
    let copies = store.root().join("copies/wp.example.org");
    std::fs::create_dir_all(&copies).unwrap();
    assert_eq!(go(&dir, "database forget --site wp.example.org --root ROOT --json").0, 0);
    assert!(!copies.exists());
    assert_ne!(go(&dir, "database here --site wp.example.org").0, 0);
}

#[cfg(feature = "install")]
#[test]
fn nothing_is_removed_without_the_code_and_the_code_is_for_this_removal() {
    let dir = TempDir::new("db-cmd");
    let line = "database remove --site wp.example.org --proxy vps1";
    if !crate::database::CHANGES_ROWS {
        for line in [line, "database update --proxy vps1", "database restore --site wp.example.org --proxy vps1 --from 2026-12-22T023000Z.sql.gz"] {
            let (code, _, err) = go(&dir, line);
            assert!(code == azdrive_cli::tools::exit::REFUSED && err.contains("comes with the next version"), "{line}: {err}");
        }
        return;
    }
    let (code, _, err) = go(&dir, line);
    assert_eq!(code, azdrive_cli::tools::exit::REFUSED);
    assert!(err.contains("with all its rows") && err.contains("NOT its backups") && err.contains("copies on the others"), "{err}");
    let shown = err.split("--confirm ").nth(1).unwrap().trim().to_string();
    let (_, _, other) = go(&dir, &format!("{line} --with-backups --confirm {shown}"));
    assert!(other.contains("--confirm") && other.contains("and its backups, also the copies"), "the code of the smaller removal is none for the larger one: {other}");
    let (_, _, broken) = go(&dir, &format!("{line} --without-last-backup --confirm {shown}"));
    assert!(broken.contains("--confirm") && broken.contains("since the last backup is lost"), "{broken}");
    // With the right code it goes on, to a server that this computer does not know.
    let (_, _, unknown) = go(&dir, &format!("{line} --confirm {shown}"));
    assert!(!unknown.contains("--confirm"), "{unknown}");
}
