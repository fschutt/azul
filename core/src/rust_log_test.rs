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
    let many = "a=info,".repeat(MAX_DIRECTIVES) + "debug";
    assert_eq!(parsed(&many).level_of("azul"), Some(Level::Error), "the rest is not read");
}

#[test]
fn rust_log_sets_the_filter_of_a_run_without_az_log() {
    let settings = |env: MapEnv| LogSettings::from_lookup(&env);
    let rust = settings(MapEnv::new().with("RUST_LOG", "info,turso=trace"));
    assert_eq!(rust.level, Some(Level::Info));
    assert_eq!(rust.stderr_echo, None, "the logger that is installed prints");
    let both = MapEnv::new().with("RUST_LOG", "trace").with("AZ_LOG", "warn");
    assert_eq!(settings(both).level, Some(Level::Warn), "AZ_LOG decides alone");
    let off = settings(MapEnv::new().with("RUST_LOG", "off"));
    assert_eq!((off.level, off.stderr_echo), (None, Some(false)));
    let quiet = MapEnv::new().with("RUST_LOG", "debug").with("AZ_LOG_STDERR", "0");
    assert_eq!(settings(quiet).stderr_echo, Some(false));
    let nonsense = settings(MapEnv::new().with("RUST_LOG", "azul=loud"));
    assert_eq!(nonsense, LogSettings::default());
}
