//! The form of a rule: what it offers, what it says, and what it keeps.

use super::*;
use crate::{has_id, ws_monitor_scenes, Manager};

fn manager_in(name: &str) -> Manager {
    let (config, _) = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
    let mut m = Manager::for_test(std::path::PathBuf::from("/tmp/azlin-test/config.json"), config.updates);
    ws_monitor_scenes::apply(&mut m.ws, name);
    m
}

fn press(m: &mut Manager, what: RuleAct) -> Vec<Effect> {
    let mut out = Vec::new();
    ws_monitor::reduce(&mut m.ws, MonitorAct::Rule(what), &mut out);
    out
}

fn type_in(m: &mut Manager, field: RuleField, text: &str) {
    m.ws.keep_draft(&Field::Rule(field), text);
}

fn form(m: &Manager) -> Dom {
    sheet(&m.ws, &RefAny::new(0u8)).1
}

fn kept(m: &Manager, id: &str) -> Rule {
    m.ws.workspace.monitor.rules().into_iter().find(|rule| rule.id == id).expect("the rule")
}

fn saved(out: &[Effect]) -> bool {
    out.iter().any(|effect| matches!(effect, Effect::Save))
}

#[test]
fn a_shipped_rule_opens_with_its_numbers_and_keeps_a_new_limit() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let before = kept(&m, "disk-85");
    let _ = press(&mut m, RuleAct::Open("disk-85".to_string()));
    assert_eq!(m.ws.sheet, Sheet::Rule);
    assert_eq!(m.ws.draft(&Field::Rule(RuleField::Limit)), "85");
    let dom = form(&m);
    for id in ["workspace-rule-name", "workspace-rule-way", "workspace-rule-limit", "workspace-rule-lasts", "workspace-rule-severity", "workspace-rule-tell", "workspace-rule-preview", "workspace-rule-save"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-rule-metric"), "a shipped rule stays about what it is about");
    // nothing is kept before "Save"
    type_in(&mut m, RuleField::Limit, "70,5");
    let _ = press(&mut m, RuleAct::Lasts(1800));
    let _ = press(&mut m, RuleAct::Severity(Severity::Critical));
    assert_eq!(kept(&m, "disk-85"), before);
    assert!(saved(&press(&mut m, RuleAct::Save)));
    assert_eq!(m.ws.sheet, Sheet::None);
    assert!(m.ws.monitor.alerts.editor.is_none());
    let after = kept(&m, "disk-85");
    assert_eq!((after.when, after.for_seconds, after.severity), (Condition::Over(Num::of(70.5)), 1800, Severity::Critical));
    assert_eq!(after.name, None, "the words of the app stay");
    assert!(m.ws.workspace.monitor.is_changed("disk-85"));
    let _ = press(&mut m, RuleAct::Reset("disk-85".to_string()));
    assert_eq!(kept(&m, "disk-85"), before);
}

#[test]
fn a_limit_that_cannot_be_is_said_and_the_form_stays() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let _ = press(&mut m, RuleAct::Open("disk-85".to_string()));
    for wrong in ["", "much", "140"] {
        type_in(&mut m, RuleField::Limit, wrong);
        assert!(!has_id(&form(&m), "workspace-rule-preview"), "{wrong}");
        assert!(!saved(&press(&mut m, RuleAct::Save)), "{wrong}");
        assert!(m.ws.notice.is_some(), "{wrong}");
        assert_eq!(m.ws.sheet, Sheet::Rule, "{wrong}");
        assert_eq!(m.ws.draft(&Field::Rule(RuleField::Limit)), wrong);
    }
    let _ = press(&mut m, RuleAct::Cancel);
    assert_eq!(m.ws.sheet, Sheet::None);
    assert!(!m.ws.workspace.monitor.is_changed("disk-85"));
}

#[test]
fn a_new_rule_is_made_changed_and_deleted() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let count = m.ws.workspace.monitor.custom_rules.len();
    let _ = press(&mut m, RuleAct::New);
    assert!(has_id(&form(&m), "workspace-rule-metric"));
    let _ = press(&mut m, RuleAct::Metric("server.mem.avail.bytes"));
    let _ = press(&mut m, RuleAct::Way(Way::Under));
    let _ = press(&mut m, RuleAct::Scale(Scale::Mebi));
    type_in(&mut m, RuleField::Limit, "512");
    assert!(saved(&press(&mut m, RuleAct::Save)));
    let own = m.ws.workspace.monitor.custom_rules.clone();
    assert_eq!(own.len(), count + 1);
    let rule = own.last().expect("the new rule");
    assert_eq!(rule.when, Condition::Under(Num::of(512.0 * 1_048_576.0)));
    assert_eq!(rule.name.as_deref(), Some("Free memory"), "a rule without a name is called after its metric");

    // it opens with the number that was typed
    let _ = press(&mut m, RuleAct::Open(rule.id.clone()));
    assert_eq!(m.ws.draft(&Field::Rule(RuleField::Limit)), "512");
    type_in(&mut m, RuleField::Name, "Little memory");
    let _ = press(&mut m, RuleAct::Save);
    assert_eq!(kept(&m, &rule.id).name.as_deref(), Some("Little memory"));

    let _ = press(&mut m, RuleAct::Delete(rule.id.clone()));
    assert_eq!(m.ws.workspace.monitor.custom_rules.len(), count);
}

#[test]
fn a_copy_is_a_rule_of_its_own() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let _ = press(&mut m, RuleAct::Copy("disk-85".to_string()));
    assert!(m.ws.draft(&Field::Rule(RuleField::Name)).starts_with("Copy of "));
    let _ = press(&mut m, RuleAct::Save);
    let copy = m.ws.workspace.monitor.custom_rules.last().cloned().expect("the copy");
    assert_eq!(copy.when, kept(&m, "disk-85").when);
    assert_ne!(copy.id, "disk-85");
}

#[test]
fn another_area_starts_with_a_condition_that_fits_and_for_all() {
    let _words = crate::l10n::in_english();
    let mut editor = RuleEditor::new("server.disk.used.pct").expect("a metric of the catalog");
    editor.reach = Reach::Chosen;
    editor.chosen.insert("srv-1".to_string());
    editor.rule.severity = Severity::Critical;
    editor.pick_metric("server.cpu.pct");
    assert_eq!(editor.reach, Reach::Chosen, "the same servers");
    editor.pick_metric("domain.expiry.days");
    assert_eq!((editor.way, editor.reach, editor.chosen.len()), (Way::Under, Reach::All, 0));
    assert_eq!(editor.rule.severity, Severity::Critical);
    editor.pick_metric("pages.down");
    assert_eq!(editor.way, Way::Fault);
    assert_eq!(editor.build().map(|rule| rule.when), Ok(Condition::Fault(Fault::Any)));
}

#[test]
fn a_rule_for_chosen_servers_needs_one() {
    let _words = crate::l10n::in_english();
    let mut m = manager_in("monitor-alerts");
    let server = m.ws.workspace.servers[0].id.clone();
    let _ = press(&mut m, RuleAct::Open("disk-85".to_string()));
    let _ = press(&mut m, RuleAct::Reach(Reach::Chosen));
    assert!(!saved(&press(&mut m, RuleAct::Save)));
    let _ = press(&mut m, RuleAct::Place(server.clone()));
    assert!(has_id(&form(&m), &format!("workspace-rule-place-{server}")));
    assert!(saved(&press(&mut m, RuleAct::Save)));
    assert_eq!(kept(&m, "disk-85").scope, Scope::Only(vec![server]));
}

#[test]
fn a_time_and_a_size_are_shown_in_their_greatest_whole_unit() {
    assert_eq!(Scale::of(Unit::Seconds, 3600.0), Scale::Hours);
    assert_eq!(Scale::of(Unit::Seconds, 5400.0), Scale::Minutes);
    assert_eq!(Scale::of(Unit::Seconds, 172_800.0), Scale::Days);
    assert_eq!(Scale::of(Unit::Bytes, 1_073_741_824.0), Scale::Gibi);
    assert_eq!(Scale::of(Unit::Bytes, 1_610_612_736.0), Scale::Mebi);
    assert_eq!(Scale::of(Unit::Percent, 85.0), Scale::Plain);
}

#[test]
fn every_way_and_unit_of_every_metric_has_its_words() {
    let _words = crate::l10n::in_english();
    for metric in azworkspace_core::metrics::model::CATALOG {
        for way in Way::all_of(metric.name) {
            assert!(*way == Way::Fault || t(way.label()) != way.label(), "{}", way.id());
        }
        for scale in Scale::all_of(metric.unit) {
            let label = scale.label(metric.unit);
            assert!(!label.starts_with("azworkspace-") || t(label) != label, "{label}");
        }
    }
}
