use azul_css::env::MapEnv;

use super::*;
use crate::log_filter::LogSettings;

fn parsed(raw: &str) -> RustLog {
    RustLog::parse(raw).unwrap_or_else(|| panic!("{raw:?} says something"))
}

#[test]
fn a_level_counts_for_every_target_and_the_longest_name_wins() {
    let filter = parsed("warn, turso=off,turso::sync=Debug");
    assert_eq!(filter.level_of("azul::window"), Some(Level::Warn));
    assert_eq!(filter.level_of("turso::vdbe"), None);
    assert_eq!(filter.level_of("turso::sync::pull"), Some(Level::Debug));
    assert_eq!(filter.max_level(), Some(Level::Debug));
    assert_eq!(filter.engine_level(), Some(Level::Warn));
}

#[test]
fn a_target_nobody_names_keeps_its_errors() {
    let filter = parsed("turso=trace");
    assert_eq!(filter.level_of("azul"), Some(Level::Error));
    assert_eq!(filter.engine_level(), Some(Level::Error));
    assert_eq!(parsed("azul=off").max_level(), Some(Level::Error));
    assert_eq!(parsed("off").max_level(), None);
    assert_eq!(parsed("off").engine_level(), None);
}

#[test]
fn a_part_of_the_engine_opens_the_gate_for_its_own_target_only() {
    let filter = parsed("azul::window=debug");
    assert_eq!(filter.engine_level(), Some(Level::Debug));
    assert_eq!(filter.level_of("azul::window"), Some(Level::Debug));
    assert_eq!(filter.level_of("azul::layout"), Some(Level::Error));
}

#[test]
fn a_name_alone_is_everything_of_that_target_and_nonsense_is_skipped() {
    assert_eq!(parsed("azul").level_of("azul"), Some(Level::Trace));
    assert_eq!(parsed("azul=").level_of("azul"), Some(Level::Trace));
    assert_eq!(parsed("info/regex,debug").level_of("azul"), Some(Level::Info));
    for nothing in ["", " , ", "azul=loud", "/x"] {
        assert_eq!(RustLog::parse(nothing), None, "{nothing:?}");
    }
    let many = "x=info,".repeat(MAX_DIRECTIVES) + "debug";
    assert_eq!(parsed(&many).level_of("azul"), Some(Level::Error), "the rest is not read");
}

#[test]
fn rust_log_is_read_only_where_az_log_is_unset() {
    let read = |env: MapEnv| RustLog::from_lookup(&env);
    assert_eq!(read(MapEnv::new().with("RUST_LOG", "info,turso=trace")), RustLog::parse("info,turso=trace"));
    assert_eq!(read(MapEnv::new().with("RUST_LOG", "trace").with("AZ_LOG", "warn")), None);
    assert_eq!(read(MapEnv::new().with("RUST_LOG", "azul=loud")), None);
    assert_eq!(read(MapEnv::new()), None);
    // the level of the process waits for the logger: a host's logger reads RUST_LOG itself
    let settings = LogSettings::from_lookup(&MapEnv::new().with("RUST_LOG", "trace"));
    assert_eq!(settings, LogSettings::default());
}

#[test]
fn the_gate_follows_the_filter_and_never_loses_what_was_asked_for() {
    let not_asked = Some(LEVEL_WHEN_NOT_ASKED);
    assert_eq!(parsed("info").gate_level(not_asked), Some(Level::Info));
    assert_eq!(parsed("wgpu=trace").gate_level(not_asked), Some(Level::Error));
    assert_eq!(parsed("off").gate_level(not_asked), None);
    // AZ_RECORD, AZ_DEBUG and AZ_LOG_FILE stand at Debug
    for quiet in ["wgpu=warn", "warn", "off"] {
        assert_eq!(parsed(quiet).gate_level(Some(Level::Debug)), Some(Level::Debug), "{quiet}");
    }
    assert_eq!(parsed("trace").gate_level(Some(Level::Debug)), Some(Level::Trace));
}
