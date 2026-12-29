//! The words that are made from a name (a metric, a rule, a dashboard, a part, a kind, a refusal)
//! cannot be found by the check of the literal keys, so this one looks for them by name.

use std::collections::BTreeSet;

use azul_appkit::l10n_check::ftl_ids;
use azlin_metrics::{Kind, Refusal, Unit};

use crate::metrics::{
    condition::faults_of,
    dashboard::{PanelKind, Title},
    defaults::{self, IDS},
    model::{words_key, CATALOG},
    rules::DEFAULTS,
    source::Part,
    words::{refusal_words, CODES},
};

const EN: &str = include_str!("../../../../apps/workspace/resources/en.ftl");
const DE: &str = include_str!("../../../../apps/workspace/resources/de.ftl");

fn both() -> [(&'static str, BTreeSet<String>, &'static str); 2] {
    [("en", ftl_ids(EN).expect("en parses"), EN), ("de", ftl_ids(DE).expect("de parses"), DE)]
}

fn missing(keys: impl Iterator<Item = String>) -> Vec<String> {
    let keys: Vec<String> = keys.collect();
    let mut out = Vec::new();
    for (lang, ids, _) in both() {
        for key in &keys {
            if !ids.contains(key) {
                out.push(format!("{key}: not in {lang}"));
            }
        }
    }
    out
}

#[test]
fn every_metric_of_the_catalog_has_words() {
    let problems = missing(CATALOG.iter().map(|i| words_key(i.name)));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn every_shipped_rule_has_a_line_and_a_name() {
    let keys = DEFAULTS.iter().flat_map(|d| [format!("azworkspace-alert-{}", d.id), format!("azworkspace-alert-{}-name", d.id)]);
    let others = ["custom", "custom-state", "expired-certificate", "expired-domain"].map(|end| format!("azworkspace-alert-{end}"));
    let problems = missing(keys.chain(others));
    assert!(problems.is_empty(), "{problems:#?}");
}

/// A condition is a sentence of its own for each metric: what it asks, the days before an end, and the worse of two faults.
#[test]
fn every_metric_of_the_catalog_can_be_asked_for_in_words() {
    let when = |name: &str| words_key(name).replacen("-metric-", "-when-", 1);
    let of_all = CATALOG.iter().map(|i| when(i.name));
    let of_ends = CATALOG.iter().filter(|i| i.unit == Unit::Days).map(|i| format!("{}-under", when(i.name)));
    let of_faults = CATALOG.iter().filter(|i| i.kind == Kind::State && faults_of(i.name).len() > 1).map(|i| format!("{}-broken", when(i.name)));
    let problems = missing(of_all.chain(of_ends).chain(of_faults));
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn every_dashboard_part_and_kind_has_words() {
    let keys = IDS.iter().map(|id| format!("azworkspace-dash-{id}")).chain(Part::ALL.iter().map(|p| p.words_key())).chain(PanelKind::ALL.iter().map(|k| k.words_key()));
    let problems = missing(keys);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn every_title_of_a_shipped_panel_has_words() {
    let mut keys = Vec::new();
    for dashboard in defaults::shipped() {
        let titles = std::iter::once(&dashboard.title).chain(dashboard.rows.iter().flat_map(|r| r.panels.iter().map(|p| &p.title)));
        for title in titles {
            if let Title::Key(key) = title {
                keys.push(key.clone());
            }
        }
    }
    let problems = missing(keys.into_iter());
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_codes_of_the_refusals_are_the_codes_that_have_words() {
    let all = [
        Refusal::NameInvalid,
        Refusal::LabelKeyInvalid,
        Refusal::LabelTooLong { max: 1 },
        Refusal::TooManyLabels { max: 1 },
        Refusal::TooManySeries { max: 1 },
        Refusal::NotFinite,
        Refusal::TooManyLines { max: 1 },
        Refusal::TooManyPoints { max: 1 },
        Refusal::FileTooBig { max: 1 },
        Refusal::FileBroken("x"),
        Refusal::FileTail,
        Refusal::FileNewer(2),
        Refusal::LineSkipped,
        Refusal::InFuture,
        Refusal::Io("x".to_string()),
    ];
    let codes: BTreeSet<&str> = all.iter().map(Refusal::code).collect();
    let listed: BTreeSet<&str> = CODES.iter().copied().collect();
    assert_eq!(codes, listed);
    assert_eq!(CODES.len(), all.len(), "each code once");
    let problems = missing(all.iter().map(|r| refusal_words(r).key));
    assert!(problems.is_empty(), "{problems:#?}");
}

/// The words a message may use: a label of a series, the value and the limit.
const ARGS: [&str; 14] = ["server", "mount", "iface", "unit", "port", "from", "domain", "check", "page", "runner", "member", "place", "value", "limit"];

fn variables(text: &str, key: &str) -> BTreeSet<String> {
    let line = text.lines().find(|l| l.starts_with(&format!("{key} ="))).unwrap_or("");
    line.split("{ $").skip(1).filter_map(|rest| rest.split(' ').next()).map(str::to_string).collect()
}

#[test]
fn an_alert_line_uses_only_what_an_alert_hands_it_and_both_languages_use_the_same() {
    for d in &DEFAULTS {
        let key = format!("azworkspace-alert-{}", d.id);
        let (en, de) = (variables(EN, &key), variables(DE, &key));
        assert_eq!(en, de, "{key}: the languages use other variables");
        for name in &en {
            assert!(ARGS.contains(&name.as_str()), "{key} uses ${name}, which no alert hands it");
        }
    }
}
