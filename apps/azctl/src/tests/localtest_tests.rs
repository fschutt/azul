//! Settings > Local testing without a window: what its fields show of the settings, what Save
//! reads back from them, which field a problem belongs to, how the settings are kept, and the
//! Start's presets named by their shapes' numbers.

use std::path::PathBuf;

use azctl::localcfg::{LocalConfig, Preset, Role, Shape, Tool};

use super::*;
use crate::forms::{Field, Forms, Toggle};

fn sample() -> LocalConfig {
    let mut c = LocalConfig::default();
    c.paths.azinit = Some(PathBuf::from("/opt/azlin/azinit"));
    c.paths.vm_image = Some(PathBuf::from("/b/out/images/generic-arm64-v80"));
    c.paths.state_dir = Some(PathBuf::from("/b/state"));
    c.services.port_base = Some(28_080);
    c.services.token_server.port = Some(28_181);
    c.services.relay.enabled = Some(true);
    c.services.payment_sandbox.enabled = Some(false);
    c.vms.memory_mb = Some(2048);
    c.vms.cpus = Some(4);
    c.vms.profile = Some("qemu-arm64-v80-virtio".to_string());
    c.vms.new_disk_gib = Some(8);
    c.shapes.insert(
        Preset::Cluster,
        Shape { servers: 7, disks_per_server: 2, k: 4, m: 2 },
    );
    c
}

#[test]
fn the_page_shows_the_settings_and_save_reads_back_the_same() {
    let mut f = Forms::default();
    fill(&mut f, &sample());
    assert_eq!(f.get(path_field(Tool::Azinit)), "/opt/azlin/azinit");
    assert_eq!(f.get(port_field(Role::TokenServer)), "28181");
    assert_eq!(f.get(Field::LtPortBase), "28080");
    assert!(f.toggle(Toggle::Service(Role::Relay), false));
    assert!(!f.toggle(Toggle::Service(Role::PaymentSandbox), false));
    assert_eq!(f.get(shape_fields(Preset::Cluster)[0]), "7");
    assert_eq!(config_of(&f), Ok(sample()));
}

#[test]
fn an_empty_page_saves_nothing_and_every_default_stays_open() {
    let mut f = Forms::default();
    fill(&mut f, &LocalConfig::default());
    assert_eq!(f.get(path_field(Tool::Sqld)), "", "found, not chosen");
    assert_eq!(
        f.get(shape_fields(Preset::Stage0)[1]),
        "12",
        "a shape shows its numbers, the defaults table's too"
    );
    assert_eq!(config_of(&f), Ok(LocalConfig::default()));
    f.set(path_field(Tool::Sqld), "   ");
    assert_eq!(config_of(&f).unwrap().paths.sqld, None, "blank is found again");
}

#[test]
fn a_number_that_does_not_read_is_a_problem_of_its_field() {
    let _words = crate::l10n::in_english();
    let mut f = Forms::default();
    fill(&mut f, &LocalConfig::default());
    f.set(port_field(Role::TokenServer), "eighty");
    f.set(Field::LtVmCpus, "-1");
    let p = config_of(&f).unwrap_err();
    let fields: Vec<&str> = p.iter().map(|p| p.field.as_str()).collect();
    assert_eq!(fields, ["services.token_server.port", "vms.cpus"]);
}

#[test]
fn a_service_switched_back_to_its_default_saves_as_open() {
    let mut f = Forms::default();
    fill(&mut f, &LocalConfig::default());
    f.flip(Toggle::Service(Role::Relay));
    assert_eq!(config_of(&f).unwrap().services.relay.enabled, Some(true));
    f.flip(Toggle::Service(Role::Relay));
    assert_eq!(config_of(&f).unwrap().services.relay.enabled, None);
}

#[test]
fn a_preset_shape_as_the_defaults_table_has_it_is_not_saved() {
    let mut f = Forms::default();
    fill(&mut f, &LocalConfig::default());
    assert!(config_of(&f).unwrap().shapes.is_empty());
    f.set(shape_fields(Preset::Stage0)[1], "10");
    let c = config_of(&f).unwrap();
    assert_eq!(c.shape(Preset::Stage0).disks_per_server, 10);
    assert_eq!(c.shapes.len(), 1);
}

#[test]
fn every_problem_the_checks_name_points_at_a_field_of_the_page() {
    let mut bad = LocalConfig::default();
    bad.services.port_base = Some(1);
    for r in Role::ALL {
        bad.services.get_mut(r).enabled = Some(true);
        bad.services.get_mut(r).port = Some(80);
    }
    bad.vms.memory_mb = Some(1);
    bad.vms.cpus = Some(0);
    bad.vms.new_disk_gib = Some(0);
    for p in Preset::ALL {
        bad.shapes.insert(p, Shape { servers: 0, disks_per_server: 0, k: 0, m: 0 });
    }
    for t in Tool::ALL {
        bad.paths.set(t, Some(PathBuf::from("/not/there")));
    }
    let mut problems = bad.check();
    problems.extend(bad.check_paths(&azctl::localcfg::OnDisk));
    assert!(problems.len() > 20, "{problems:?}");
    for p in problems {
        assert!(field_of(&p.field).is_some(), "{} has no field on the page", p.field);
    }
    assert_eq!(field_of("vms.profile"), Some(Field::LtVmProfile));
}

#[test]
fn the_settings_load_forgivingly_and_save_as_json() {
    let text = save_text(&sample());
    assert_eq!(load(Some(&text)), sample());
    assert_eq!(load(None), LocalConfig::default());
    assert_eq!(load(Some("not json")), LocalConfig::default(), "a damaged file starts empty");
}

#[test]
fn the_start_names_each_preset_by_the_numbers_of_its_shape() {
    let _words = crate::l10n::in_english();
    let mut c = LocalConfig::default();
    c.shapes.insert(
        Preset::Cluster,
        Shape { servers: 8, disks_per_server: 2, k: 4, m: 2 },
    );
    let options = crate::local::start_options(&c, false, Some(64 * 1024));
    let cluster = options
        .iter()
        .find(|o| o.choice == crate::local::StartChoice::Preset(Preset::Cluster))
        .unwrap();
    assert!(cluster.words.contains('8'), "{}", cluster.words);
    assert!(!cluster.words.contains('6'), "{}", cluster.words);
    assert!(cluster.tip.contains('8'), "{}", cluster.tip);
    let call = crate::local::start_call(
        &c,
        crate::local::StartChoice::Preset(Preset::Cluster),
        false,
        "",
        "",
        Some(64 * 1024),
    );
    assert!(call.is_ok(), "{call:?}");
}

/// The stack's databases (built into AzCtl, or the external sqld, closest to Turso; on disk or in
/// memory) and the parts the Local stack card starts by default show on the page and Save keeps
/// them; what is at its default stays open.
#[test]
fn the_stacks_database_and_its_parts_show_on_the_page_and_save_back() {
    use azctl::localcfg::{DbEngine, DbStorage};
    let mut c = LocalConfig::default();
    c.db.engine = Some(DbEngine::Sqld);
    c.db.storage = Some(DbStorage::Memory);
    c.stack.meet = Some(false);
    c.stack.token_worker = Some(true);
    let mut f = Forms::default();
    fill(&mut f, &c);
    assert!(f.toggle(Toggle::Lt(LtSwitch::DbSqld), false));
    assert!(f.toggle(Toggle::Lt(LtSwitch::DbMemory), false));
    assert!(!f.toggle(Toggle::Lt(LtSwitch::Meet), false));
    assert!(f.toggle(Toggle::Lt(LtSwitch::AppsDb), false), "on by default");
    assert!(f.toggle(Toggle::Lt(LtSwitch::TokenWorker), false));
    assert_eq!(config_of(&f), Ok(c));
    f.flip(Toggle::Lt(LtSwitch::DbSqld));
    f.flip(Toggle::Lt(LtSwitch::Meet));
    let saved = config_of(&f).unwrap();
    assert_eq!(saved.db.engine, None, "the built-in database is the default");
    assert_eq!(saved.stack.meet, None, "on is the default");
    for w in LtSwitch::ALL {
        assert!(w.label().starts_with("azctl-lt-") && w.tip().ends_with("-tip"), "{w:?}");
    }
}
