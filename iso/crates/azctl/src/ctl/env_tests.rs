//! [`super::Env`] and the live refusal; the gate that keeps environment names out of decisions.

use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};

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

/// What a decision by an environment's name looks like: each needle with a line it must find
/// and lines it must not (the shared gate of `azlin_proto::pins::gate`): compares and match arms
/// on the names, string tests of them, and compares with the name constants. What asks [`Env`],
/// and names that only start like one, are clean.
fn compares() -> Vec<Needle> {
    let mut out = Vec::new();
    let clean = [
        "    if Env::of(&env).is_live() {}",
        "    let label = \"dev-label\";",
        "    let name = LIVE;",
        "    if DEV_POLL_SECS == 2 {}",
        "    if key.starts_with(\"live:\") {}",
        "    if label.starts_with(\"dev \") {}",
        "        Env::Dev => 1,",
        "        Cmd::Dev { .. } => dev::DEV_ENV.to_string(),",
        "    let k = format!(\"{env}/turso-token\");",
    ];
    for n in [DEV, TRIAL, LIVE] {
        for (p, planted) in [
            (format!("== \"{n}\""), format!("    if env == \"{n}\" {{}}")),
            (format!("!= \"{n}\""), format!("    if env != \"{n}\" {{}}")),
            (format!("\"{n}\" =="), format!("    if \"{n}\" == env {{}}")),
            (format!("\"{n}\" !="), format!("    if \"{n}\" != env {{}}")),
            (
                format!("== Some(\"{n}\")"),
                format!("    if env.as_deref() == Some(\"{n}\") {{}}"),
            ),
            (
                format!("!= Some(\"{n}\")"),
                format!("    if env.as_deref() != Some(\"{n}\") {{}}"),
            ),
            (format!("\"{n}\" =>"), format!("        \"{n}\" => 1,")),
            (
                format!("| \"{n}\""),
                format!("        \"other\" | \"{n}\" => 1,"),
            ),
            (
                format!("\"{n}\" |"),
                format!("        \"{n}\" | \"other\" => 1,"),
            ),
            (
                format!("starts_with(\"{n}\")"),
                format!("    if name.starts_with(\"{n}\") {{}}"),
            ),
            (
                format!("ends_with(\"{n}\")"),
                format!("    if name.ends_with(\"{n}\") {{}}"),
            ),
            (
                format!(".eq(\"{n}\")"),
                format!("    if name.eq(\"{n}\") {{}}"),
            ),
            (
                format!("eq_ignore_ascii_case(\"{n}\")"),
                format!("    if name.eq_ignore_ascii_case(\"{n}\") {{}}"),
            ),
            (
                format!("contains(\"{n}\")"),
                format!("    if name.contains(\"{n}\") {{}}"),
            ),
        ] {
            out.push(Needle::text(&p, &[planted.as_str()], &clean));
        }
        let quoted = format!("\"{n}\"");
        let planted = format!("    if matches!(env, {quoted}) {{}}");
        out.push(Needle::line(
            &format!("matches!(.., {quoted})"),
            move |l| usize::from(l.contains("matches!(") && l.contains(quoted.as_str())),
            &[planted.as_str()],
            &clean,
        ));
    }
    for (ident, planted) in [
        (
            "DEV",
            [
                "    if env == DEV {}",
                "    if env != super::env::DEV {}",
                "        DEV => 1,",
            ],
        ),
        (
            "TRIAL",
            [
                "    if TRIAL == name {}",
                "    if TRIAL != name {}",
                "        TRIAL => 1,",
            ],
        ),
        (
            "LIVE",
            [
                "    if env == LIVE {}",
                "    if LIVE != env {}",
                "        LIVE => 2,",
            ],
        ),
        (
            "DEV_ENV",
            [
                "    if e == dev::DEV_ENV {}",
                "    if env != DEV_ENV {}",
                "        DEV_ENV => 1,",
            ],
        ),
    ] {
        for (op, planted) in ["==", "!=", "=>"].into_iter().zip(planted) {
            out.push(Needle::line(
                &format!("{ident} {op}"),
                move |l| usize::from(ident_beside(l, ident, op)),
                &[planted],
                &clean,
            ));
        }
    }
    out.push(Needle::text(
        "dev::is_dev(",
        &["    if dev::is_dev(&env) {}"],
        &clean,
    ));
    out
}

/// env.rs, the one module that maps the names.
const ENV_RS: &str = "iso/crates/azctl/src/ctl/env.rs";

/// The grep gate of K10 (ARCH27 RF7): no decision compares an environment's name; it asks
/// [`Env`] (env.rs maps the names through its constants, its four sites allowed by count). It
/// reads every file azctl and AzCtl compile (test items and comments left out by the lexer, a
/// file it cannot read fails it); its bypass count is 0: a site that means another name (a
/// payment mode, an apps profile) says so with its own type or table.
#[test]
fn k10_grep_gate_no_decision_compares_an_environment_name_outside_the_env_type() {
    Gate {
        name: "K10: decisions by an environment's name; ask super::env::Env",
        roots: &[
            Root {
                dir: "iso/crates/azctl/src",
                min_files: 120,
            },
            Root {
                dir: "apps/azctl/src",
                min_files: 50,
            },
        ],
        needles: compares(),
        allows: &[
            Allow::exactly(ENV_RS, "DEV =>", 1, "Env::of maps the name"),
            Allow::exactly(ENV_RS, "LIVE =>", 1, "Env::of maps the name"),
            Allow::exactly(
                ENV_RS,
                "LIVE ==",
                1,
                "Env::parse: a name that says production",
            ),
            Allow::exactly(ENV_RS, "LIVE !=", 1, "Env::parse: other than live itself"),
        ],
    }
    .run();
}

/// The gate's needles: one per shape and name, each with its own cases.
#[test]
fn k10_the_env_gate_finds_each_comparison_and_nothing_else() {
    let needles = compares();
    assert_eq!(needles.len(), 3 * 15 + 4 * 3 + 1);
    azlin_proto::pins::gate::self_test(&needles);
}
