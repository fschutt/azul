//! `azctl test gui [--azul <dir>] [--only <suite>]` (§16.2, D53): the azul apps' own end-to-end suites
//! against the running environment. They live next to the apps (azul's `scripts/`), drive the apps
//! headless through their debug server and talk to the token server and the block the way a user's
//! machine does:
//!
//! - `token`: `azlin_token_conformance.py`, the token server's API as the apps use it;
//! - `azcloud`: `azcloud_e2e.py`, signup, files, the sync of a folder and of the `.azlin` tree between
//!   two devices, S3 over iroh (through the environment's relay when its nodes are VMs);
//! - `azmail`: `azmail_e2e.py --phase azlin --azlin-stack local`, AzMail's Azlin account on a drive.
//!
//! The azul checkout is `--azul`, else `$AZUL_DIR`, else `../azul` next to this repository; its apps
//! and `examples/azcloud-api` must be built (each script says what it is missing). The suites read the
//! environment's addresses from the variables set here, never from the user's `~/.azlin`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::Suite;

pub struct GuiOpts {
    pub azul: Option<String>,
    pub only: Vec<String>,
    pub token_url: String,
    /// The relay the nodes home on (`dev up` with `AZLIN_DEV_IROH_RELAY`), as this machine reaches it.
    pub relay: Option<String>,
    pub dev_state: PathBuf,
}

/// The suites, in order: name, script, arguments.
const SUITES: &[(&str, &str, &[&str])] = &[
    ("token", "azlin_token_conformance.py", &[]),
    ("azcloud", "azcloud_e2e.py", &[]),
    (
        "azmail",
        "azmail_e2e.py",
        &["--phase", "azlin", "--azlin-stack", "local"],
    ),
];

/// The azul checkout: `explicit`, else `$AZUL_DIR`, else `../azul` next to this repository (one
/// holding `scripts/azcloud_e2e.py`); `azctl dev open-azdrive` finds it the same way.
pub fn azul_dir(explicit: Option<&str>) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = match explicit {
        Some(d) => vec![PathBuf::from(d)],
        None => crate::ctx::var_os("AZUL_DIR")
            .map(PathBuf::from)
            .into_iter()
            .chain(super::super::dev::workspace_root().map(|r| r.join("..").join("azul")))
            .collect(),
    };
    candidates
        .into_iter()
        .find(|d| d.join("scripts").join("azcloud_e2e.py").exists())
}

pub async fn run(o: GuiOpts) -> Suite {
    let mut suite = Suite::new("gui");
    let Some(azul) = azul_dir(o.azul.as_deref()) else {
        suite
            .run_text("azul checkout", || async {
                Err(
                    "no azul checkout with scripts/azcloud_e2e.py: pass --azul or set AZUL_DIR"
                        .to_string(),
                )
            })
            .await;
        return suite;
    };
    // a misspelled `--only` ran nothing and passed (TESTREVIEW27 an_only_that_matches_nothing_fails)
    for name in o
        .only
        .iter()
        .filter(|x| !SUITES.iter().any(|(n, _, _)| *n == x.as_str()))
    {
        suite.add(
            &format!("--only {name}"),
            Instant::now(),
            Err("no such GUI suite".into()),
        );
    }
    for (name, script, args) in SUITES {
        if !o.only.is_empty() && !o.only.iter().any(|x| x == name) {
            continue;
        }
        let started = Instant::now();
        let r = run_one(&o, &azul, script, args);
        suite.add(name, started, r);
    }
    suite
}

fn run_one(o: &GuiOpts, azul: &Path, script: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = crate::ctx::command("python3");
    cmd.arg(azul.join("scripts").join(script))
        .args(args)
        .current_dir(azul)
        // the environment's addresses, and nothing of the user's own config
        .env("AZLIN_TOKEN_URL", &o.token_url)
        .env("AZLIN_DEV_STATE", &o.dev_state)
        .env("AZLIN_CONFIG", "off");
    if script == "azlin_token_conformance.py" {
        cmd.args(["--token-url", &o.token_url]);
    }
    if let Some(relay) = &o.relay {
        cmd.env("AZMEET_RELAY", relay);
    }
    // the apps link the dylib the azul checkout built, not whatever an older install left
    if crate::ctx::var_os("DYLD_LIBRARY_PATH").is_none() {
        cmd.env("DYLD_LIBRARY_PATH", azul.join("target").join("azul-lib"));
    }
    let out = cmd.output().map_err(|e| format!("python3 {script}: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let verdict = |pred: &dyn Fn(&str) -> bool| {
        text.lines()
            .rev()
            .find(|l| pred(l))
            .map(|l| super::truncate(l.trim(), 300))
    };
    if out.status.success() {
        Ok(verdict(&|l| l.contains("PASS")).unwrap_or_else(|| "exit 0".to_string()))
    } else {
        Err(format!(
            "exit {}: {}",
            out.status,
            verdict(&|l| l.contains("FAIL") || l.contains("rror"))
                .unwrap_or_else(|| super::truncate(text.trim(), 300))
        ))
    }
}
