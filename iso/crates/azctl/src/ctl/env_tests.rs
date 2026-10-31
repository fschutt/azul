//! [`super::Env`] and the live refusal; the gate that keeps environment names out of decisions.

use std::path::{Path, PathBuf};

use super::{live_refusal, var, Env, DEV, LIVE, LIVE_REFUSED, LIVE_SECRET_PREFIX, TRIAL};

#[test]
fn k10_env_a_name_is_its_kind_and_any_other_name_is_a_trial() {
    assert_eq!(Env::of(DEV), Env::Dev);
    assert_eq!(Env::of(TRIAL), Env::Trial);
    assert_eq!(Env::of(LIVE), Env::Live);
    assert_eq!(Env::of("staging"), Env::Trial);
    for kind in [Env::Dev, Env::Trial, Env::Live] {
        assert_eq!(Env::of(kind.name()), kind);
        assert_eq!(kind.to_string(), kind.name());
    }
}

#[test]
fn k10_env_a_name_that_only_looks_like_a_built_in_one_is_refused_where_the_run_takes_it() {
    assert_eq!(Env::parse("live"), Ok(Env::Live));
    assert_eq!(Env::parse("staging-2"), Ok(Env::Trial));
    let long = "x".repeat(33);
    for bad in [
        "Live",
        "LIVE",
        "Dev",
        "TRIAL",
        "",
        "a b",
        "../live",
        long.as_str(),
    ] {
        assert!(Env::parse(bad).is_err(), "{bad:?}");
    }
}

/// K10 (TESTREVIEW27 ui_tests.rs:18): an environment ctl.toml adds acts as a trial, so a name that
/// says production (and would get none of live's guards, the GUI's LIVE warning included) is
/// refused where the run takes it; production is the one named live.
#[test]
fn k10_env_a_production_name_other_than_live_is_refused() {
    for bad in [
        "prod",
        "production",
        "live2",
        "live-eu",
        "eu-prod",
        "Prod_1",
    ] {
        let e = Env::parse(bad).expect_err(bad);
        assert!(e.contains("named live"), "{bad}: {e}");
    }
    for ok in ["staging", "trial-2", "eu-west", "delivery"] {
        assert_eq!(Env::parse(ok), Ok(Env::Trial), "{ok}");
    }
}

fn io() -> crate::Io {
    crate::Io::new(std::io::sink(), std::io::sink())
}

/// K10-2..K10-6: every stand-in variable a trial run takes makes a live run refuse, and a later
/// reader never hands one to live.
#[test]
fn k10_2_3_4_6_a_live_run_refuses_every_stand_in_variable_and_never_reads_one() {
    for name in LIVE_REFUSED {
        let (_run, _in) = crate::ctx::begin(io().with_var(name, "http://x.test"));
        assert_eq!(var(Env::Trial, name).as_deref(), Some("http://x.test"));
        assert_eq!(var(Env::Dev, name).as_deref(), Some("http://x.test"));
        assert_eq!(var(Env::Live, name), None, "{name}");
        let m = live_refusal(Env::Live).unwrap_or_else(|| panic!("{name} refused"));
        assert!(m.contains(name), "{m}");
        assert_eq!(live_refusal(Env::Trial), None);
        assert_eq!(live_refusal(Env::Dev), None);
    }
    let secret = format!("{LIVE_SECRET_PREFIX}TURSO_TOKEN");
    let (_run, _in) = crate::ctx::begin(io().with_var(&secret, "t"));
    let m = live_refusal(Env::Live).expect("a live keychain stand-in refused");
    assert!(m.contains(&secret), "{m}");
    assert_eq!(live_refusal(Env::Trial), None);
}

/// K10-3: `AZLIN_DOMAIN` left in a shell never names a live node's hostname or `lb sync`'s DNS
/// records; trial still takes it.
#[test]
fn k10_3_the_domain_variable_never_changes_live_s_domain() {
    let (_run, _in) = crate::ctx::begin(io().with_var("AZLIN_DOMAIN", "s3.stand-in.test"));
    let cfg = super::super::config::CtlConfig::default();
    assert_eq!(cfg.domain(LIVE), "s3.azlin.io");
    assert_eq!(cfg.domain(TRIAL), "s3.stand-in.test");
}

/// A key store in memory.
#[derive(Default)]
struct Memory(std::sync::Mutex<std::collections::BTreeMap<String, String>>);

impl super::super::keychain::KeyStore for Memory {
    fn get(&self, name: &str) -> Option<String> {
        self.0.lock().unwrap().get(name).cloned()
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
    fn confirm(&self, _reason: &str) -> Result<(), String> {
        Ok(())
    }
}

/// K10-4: `AZLIN_SECRET_LIVE_<NAME>` never stands in for live's keychain (its signing keys behind
/// the unlock prompt); trial's variables still do.
#[test]
fn k10_4_a_live_keychain_entry_takes_no_variable() {
    use super::super::keychain;
    let store = std::sync::Arc::new(Memory::default());
    store
        .0
        .lock()
        .unwrap()
        .insert("live/turso-token".into(), "stored".into());
    let ring = std::sync::Arc::new(keychain::Keyring::new(store));
    let io = io()
        .with_keyring(ring)
        .with_var("AZLIN_SECRET_LIVE_TURSO_TOKEN", "stand-in")
        .with_var("AZLIN_SECRET_TRIAL_TURSO_TOKEN", "trial-var");
    let (_run, _in) = crate::ctx::begin(io);
    assert_eq!(keychain::get("live/turso-token").as_deref(), Some("stored"));
    assert_eq!(
        keychain::get("trial/turso-token").as_deref(),
        Some("trial-var")
    );
}

/// The source files that decide by environment: azctl's and AzCtl's, without their tests.
fn sources() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "tests" {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
                out.push(p);
            }
        }
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    walk(&crate_dir.join("src"), &mut out);
    walk(&crate_dir.join("../../../apps/azctl/src"), &mut out);
    out
}

/// What a decision by an environment's name looks like.
fn compares() -> Vec<String> {
    let mut out = Vec::new();
    for n in [DEV, TRIAL, LIVE] {
        for p in [
            format!("== \"{n}\""),
            format!("!= \"{n}\""),
            format!("\"{n}\" =="),
            format!("\"{n}\" !="),
            format!("== Some(\"{n}\")"),
            format!("!= Some(\"{n}\")"),
            format!("\"{n}\" =>"),
            format!("| \"{n}\""),
            format!("\"{n}\" |"),
        ] {
            out.push(p);
        }
    }
    for p in [
        "DEV_ENV =>",
        "== DEV_ENV",
        "!= DEV_ENV",
        "DEV_ENV ==",
        "DEV_ENV !=",
        "dev::is_dev(",
    ] {
        out.push(p.to_string());
    }
    out
}

/// The grep gate of K10 (ARCH27 RF7): no decision compares an environment's name outside this
/// module; it asks [`Env`]. Its bypass count is 0: a site that means another name (a payment mode,
/// an apps profile) says so with its own type or table.
#[test]
fn k10_grep_gate_no_decision_compares_an_environment_name_outside_the_env_type() {
    let files = sources();
    assert!(
        files.iter().any(|f| f.ends_with("ctl/mod.rs")),
        "the gate reads azctl's sources"
    );
    let patterns = compares();
    let mut found = Vec::new();
    for f in files {
        if f.ends_with("ctl/env.rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            // an inline test module ends the code the gate reads
            if line.starts_with("mod tests {") {
                break;
            }
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            if let Some(p) = patterns.iter().find(|p| code.contains(p.as_str())) {
                found.push(format!("{}:{}: {p}: {}", f.display(), i + 1, code));
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} decisions by an environment's name; ask super::env::Env:\n{}",
        found.len(),
        found.join("\n")
    );
}
