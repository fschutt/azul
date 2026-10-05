//! `azctl test gui [--account canary] [--azdrive <path>] [--tests <dir>]` (§16.2, D53): AzDrive headless
//! through azul's `AZ_E2E` JSON runner against the running cluster. For each test file a fresh drive is
//! created through the token server (a canary drive when asked), the drive's credentials are handed to
//! the app in `AZLIN_E2E_DRIVE_JSON`, and the exit code of the run is the verdict. The test files
//! themselves live next to AzDrive in `../azul` (one per flow); `tests/gui/` here holds a sample.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::{json, Value};

use super::Suite;

pub struct GuiOpts {
    pub azdrive: Option<String>,
    pub tests: Option<String>,
    pub canary: bool,
    pub token_url: String,
    pub endpoint: String,
}

fn find_azdrive(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        let p = PathBuf::from(p);
        return p.exists().then_some(p);
    }
    for c in [
        "../azul/target/release/azdrive",
        "../azul/target/debug/azdrive",
        "../../azul/target/release/azdrive",
        "../../azul/target/debug/azdrive",
    ] {
        let p = super::super::build::iso_dir().ok()?.join(c);
        if p.exists() {
            return Some(p);
        }
    }
    std::env::var("AZDRIVE")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.exists())
}

fn find_tests(explicit: Option<&str>) -> Vec<PathBuf> {
    let dirs: Vec<PathBuf> = match explicit {
        Some(d) => vec![PathBuf::from(d)],
        None => {
            let iso = super::super::build::iso_dir().unwrap_or_else(|_| PathBuf::from("."));
            vec![iso.join("../azul/apps/azdrive/e2e"), iso.join("tests/gui")]
        }
    };
    let mut out = Vec::new();
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            let mut files: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
                .collect();
            files.sort();
            out.extend(files);
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

async fn signup(http: &reqwest::Client, token_url: &str, canary: bool) -> Result<Value, String> {
    let r = http
        .post(format!("{token_url}/v1/drives"))
        .json(&json!({"tier": "100GB", "name": "AZ_E2E", "canary": canary}))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let st = r.status().as_u16();
    let v: Value = r.json().await.map_err(|e| e.to_string())?;
    if st != 200 && st != 201 {
        return Err(format!("signup {st}: {v}"));
    }
    Ok(v)
}

pub async fn run(o: GuiOpts) -> Suite {
    let mut suite = Suite::new(if o.canary { "gui/canary" } else { "gui/normal" });
    let tests = find_tests(o.tests.as_deref());
    let azdrive = find_azdrive(o.azdrive.as_deref());
    if tests.is_empty() {
        suite
            .run("AZ_E2E test files", || async {
                Err("no *.json tests found (../azul/apps/azdrive/e2e or --tests)".to_string())
            })
            .await;
        return suite;
    }
    let Some(azdrive) = azdrive else {
        suite
            .run("AzDrive binary", || async {
                Err("no AzDrive binary: build ../azul or pass --azdrive".to_string())
            })
            .await;
        return suite;
    };
    let http = super::http_client();
    for t in tests {
        let name = t
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let started = Instant::now();
        let r = run_one(&http, &o, &azdrive, &t).await;
        suite.add(&name, started, r);
    }
    suite
}

async fn run_one(
    http: &reqwest::Client,
    o: &GuiOpts,
    azdrive: &Path,
    test: &Path,
) -> Result<String, String> {
    let v = signup(http, &o.token_url, o.canary).await?;
    let spec: Value = serde_json::from_slice(&std::fs::read(test).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", test.display()))?;
    let drive_json = json!({
        "drive": v["drive"],
        "credentials": v["credentials"],
        "drive_token": v["drive_token"],
        "failover": v["failover"],
        "nodes": v["nodes"],
        "token_url": o.token_url,
        "endpoint": o.endpoint,
        "canary": o.canary,
    });
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let drive_file = tmp.path().join("drive.json");
    std::fs::write(
        &drive_file,
        serde_json::to_vec_pretty(&drive_json).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    let out = Command::new(azdrive)
        .env("AZ_E2E", test)
        .env("AZLIN_E2E_DRIVE_JSON", &drive_file)
        .env("AZLIN_TOKEN_SERVER", &o.token_url)
        .env("AZLIN_E2E_HOME", tmp.path())
        .env("HOME", tmp.path())
        .output()
        .map_err(|e| format!("run AzDrive: {e}"))?;
    let steps = spec
        .get("steps")
        .and_then(|s| s.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    if out.status.success() {
        Ok(format!(
            "{steps} steps ok (drive {})",
            v["drive"]["id"].as_str().unwrap_or("")
        ))
    } else {
        let tail: String = String::from_utf8_lossy(&out.stderr)
            .lines()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        Err(format!(
            "exit {}: {}",
            out.status,
            super::truncate(&tail, 300)
        ))
    }
}
