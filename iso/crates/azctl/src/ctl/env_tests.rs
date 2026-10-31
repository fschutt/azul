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

/// Whether `ident` stands in `code` as a whole identifier (a path before it allowed) beside the
/// operator `op`: `env == LIVE`, `super::env::DEV != e`; for `=>` only as a match arm's pattern
/// (`LIVE =>`), not as an arm's value.
fn ident_beside(code: &str, ident: &str, op: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    code.match_indices(ident).any(|(at, _)| {
        let (before, after) = (&code[..at], &code[at + ident.len()..]);
        if before.ends_with(word) || after.starts_with(word) {
            return false;
        }
        let before = before.trim_end_matches(|c: char| word(c) || c == ':');
        let left = op != "=>" && before.trim_end().ends_with(op);
        left || after.trim_start().starts_with(op)
    })
}

/// The needle a line of source holds when it decides by an environment's name, if any: compares
/// and match arms on the names, string tests of them, and compares with the name constants.
fn decision_by_name(code: &str) -> Option<String> {
    for n in [DEV, TRIAL, LIVE] {
        let quoted = format!("\"{n}\"");
        let needles = [
            format!("== {quoted}"),
            format!("!= {quoted}"),
            format!("{quoted} =="),
            format!("{quoted} !="),
            format!("== Some({quoted})"),
            format!("!= Some({quoted})"),
            format!("{quoted} =>"),
            format!("| {quoted}"),
            format!("{quoted} |"),
            format!("starts_with({quoted})"),
            format!("ends_with({quoted})"),
            format!(".eq({quoted})"),
            format!("eq_ignore_ascii_case({quoted})"),
            format!("contains({quoted})"),
        ];
        if let Some(found) = needles.into_iter().find(|p| code.contains(p.as_str())) {
            return Some(found);
        }
        if code.contains("matches!(") && code.contains(&quoted) {
            return Some(format!("matches!(.., {quoted})"));
        }
    }
    for ident in ["DEV", "TRIAL", "LIVE", "DEV_ENV"] {
        for op in ["==", "!=", "=>"] {
            if ident_beside(code, ident, op) {
                return Some(format!("{ident} {op}"));
            }
        }
    }
    code.contains("dev::is_dev(")
        .then(|| "dev::is_dev(".to_string())
}

/// The gate's own needles (TESTREVIEW27): one planted line each is found; what asks [`Env`], and
/// names that only start like one, are not.
#[test]
fn k10_grep_gate_finds_every_needle_it_names() {
    for planted in [
        r#"if env == "live" {"#,
        r#"if env != "dev" {"#,
        r#"if "trial" == env {"#,
        r#"if "live" != e {"#,
        r#"let live = s.env.as_deref() == Some("live");"#,
        r#"if env != Some("dev") {"#,
        r#""live" => "s3.azlin.io","#,
        r#"Some(x) | "dev" => 1,"#,
        r#""trial" | "staging" => 2,"#,
        r#"if name.starts_with("live") {"#,
        r#"if name.ends_with("dev") {"#,
        r#"if name.eq("trial") {"#,
        r#"if name.eq_ignore_ascii_case("live") {"#,
        r#"if name.contains("dev") {"#,
        r#"if matches!(env, "live") {"#,
        "if env == LIVE {",
        "if env != super::env::DEV {",
        "if TRIAL == name {",
        "if e == dev::DEV_ENV {",
        "DEV_ENV => 1,",
        "LIVE => 2,",
        "if dev::is_dev(&e) {",
    ] {
        assert!(decision_by_name(planted).is_some(), "not found: {planted}");
    }
    for fine in [
        "if Env::of(env).is_live() {",
        "let name = LIVE;",
        "if DEV_POLL_SECS == 2 {",
        r#"if key.starts_with("live:") {"#,
        r#"if label.starts_with("dev ") {"#,
        "Env::Dev => 1,",
        "Cmd::Dev { .. } => dev::DEV_ENV.to_string(),",
        r#"format!("{env}/turso-token")"#,
    ] {
        assert_eq!(decision_by_name(fine), None, "flagged: {fine}");
    }
}

/// The grep gate of K10 (ARCH27 RF7): no decision compares an environment's name outside this
/// module; it asks [`Env`]. Its bypass count is 0: a site that means another name (a payment mode,
/// an apps profile, a slot key) says so with its own type, table or constant.
#[test]
fn k10_grep_gate_no_decision_compares_an_environment_name_outside_the_env_type() {
    let files = sources();
    assert!(
        files.iter().any(|f| f.ends_with("ctl/mod.rs"))
            && files.iter().any(|f| f.ends_with("ui.rs")),
        "the gate reads azctl's and AzCtl's sources"
    );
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
            if let Some(p) = decision_by_name(code) {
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
