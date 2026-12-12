//! The public API of the crate, pinned. Lane L0 wrote it from design section 14.6.
//!
//! A later lane fills the bodies and may add items. It does not change a name, a field, a variant
//! or a signature that is pinned here: the compile-time pins below stop compiling, and the text
//! pins stop matching. A signature changes when main says so, together with this file.
//!
//! Additions to the design: `NotBuilt` variants that carry the typed `ErpError` a shell returns,
//! the text of the clock, the envelope types of the change file, `MemFolder` and the key helpers.

use std::any::type_name;
use std::collections::{BTreeMap, BTreeSet};

use azul_erp_core::db::{ErpDb, Touched, Val};
use azul_erp_core::error::ErpError;

use crate::change_file::{ChangeFile, ChangeScene, Op, RowChange, RowScene};
use crate::error::SyncError;
use crate::folder::{change_key, changes_prefix, parse_change_key, ChangeFolder, MemFolder};
use crate::hlc::{valid_device_id, Hlc};
use crate::log::{publish, replay, ReplayReport, SyncState};
use crate::migrate::{migrate_assets, MigrateError, MigrationReport};

// ---- the fields ----

#[test]
fn the_structs_have_the_fields_of_the_design() {
    let clock = Hlc { wall_ms: 0_u64, counter: 0_u32, device: String::new() };
    let Hlc { wall_ms: _, counter: _, device: _ } = clock;
    let change = RowChange {
        table: String::new(),
        pk: Vec::<Val>::new(),
        op: Op::Put,
        row: Option::<Vec<(String, Val)>>::None,
    };
    let RowChange { table: _, pk: _, op: _, row: _ } = change;
    let file = ChangeFile {
        device: String::new(),
        seq: 0_u64,
        hlc: Hlc::new(0, 0, "d"),
        rows: Vec::<RowChange>::new(),
    };
    let ChangeFile { device: _, seq: _, hlc: _, rows: _ } = file;
    let report = ReplayReport { applied: 0_usize, held: Vec::<(String, u64)>::new(), conflicts: 0_usize };
    let ReplayReport { applied: _, held: _, conflicts: _ } = report;
    let state = SyncState {
        device: String::new(),
        seq: 0_u64,
        applied: BTreeMap::<String, u64>::new(),
        posting_device: false,
    };
    let SyncState { device: _, seq: _, applied: _, posting_device: _ } = state;
    let migration = MigrationReport {
        migrated: 0_usize,
        skipped: Vec::<(String, String)>::new(),
        counts: crate::migrate::KindCounts::default(),
        already: 0_usize,
        notes: Vec::<String>::new(),
        ran: false,
    };
    let MigrationReport { migrated: _, skipped: _, counts: _, already: _, notes: _, ran: _ } = migration;
    let scene = ChangeScene {
        device: String::new(),
        seq: 0_u64,
        hlc: String::new(),
        rows: Vec::<RowScene>::new(),
    };
    let ChangeScene { device: _, seq: _, hlc: _, rows: _ } = scene;
    let row = RowScene {
        table: String::new(),
        pk: Vec::<serde_json::Value>::new(),
        op: Op::Del,
        row: Option::<serde_json::Map<String, serde_json::Value>>::None,
    };
    let RowScene { table: _, pk: _, op: _, row: _ } = row;
}

// ---- the variants ----

fn op(value: Op) -> u8 {
    match value {
        Op::Put => 0,
        Op::Del => 1,
    }
}

fn sync_error(value: &SyncError) -> u8 {
    match value {
        SyncError::NotBuilt(_) => 0,
        SyncError::Format(_) => 1,
        SyncError::TooLarge { bytes: _, cap: _ } => 2,
        SyncError::Folder(_) => 3,
        SyncError::Db(_) => 4,
    }
}

fn migrate_error(value: &MigrateError) -> u8 {
    match value {
        MigrateError::NotBuilt(_) => 0,
        MigrateError::Db(_) => 1,
        MigrateError::Format { file: _, why: _ } => 2,
    }
}

#[test]
fn the_enums_have_the_variants_of_the_design() {
    assert_eq!([op(Op::Put), op(Op::Del)], [0, 1]);
    let sync = [
        SyncError::NotBuilt(ErpError::not_built("x", "L0")),
        SyncError::Format(String::new()),
        SyncError::TooLarge { bytes: 0, cap: 0 },
        SyncError::Folder(String::new()),
        SyncError::Db(azul_erp_core::db::DbError::Busy),
    ];
    assert_eq!(sync.iter().map(sync_error).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
    let migrate = [
        MigrateError::NotBuilt(ErpError::not_built("x", "L0")),
        MigrateError::Db(azul_erp_core::db::DbError::Busy),
        MigrateError::Format { file: String::new(), why: String::new() },
    ];
    assert_eq!(migrate.iter().map(migrate_error).collect::<Vec<_>>(), [0, 1, 2]);
}

// ---- the trait ----

struct PinFolder;

impl ChangeFolder for PinFolder {
    fn put(&mut self, key: &str, bytes: &[u8]) -> Result<(), SyncError> {
        let _ = (key, bytes);
        Ok(())
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, SyncError> {
        let _ = prefix;
        Ok(Vec::new())
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, SyncError> {
        let _ = key;
        Ok(Vec::new())
    }
}

#[test]
fn the_folder_has_the_methods_of_the_design_and_is_object_safe() {
    let mut folder: Box<dyn ChangeFolder> = Box::new(PinFolder);
    assert_eq!(folder.put("k", b"v"), Ok(()));
    assert_eq!(folder.list("k"), Ok(Vec::new()));
    assert_eq!(folder.get("k"), Ok(Vec::new()));
    let shared: &dyn ChangeFolder = &PinFolder;
    assert_eq!(shared.list(""), Ok(Vec::new()));
    let _: Box<dyn ChangeFolder> = Box::new(MemFolder::new());
}

// ---- the functions ----

#[test]
fn the_functions_have_the_signatures_of_the_design() {
    let _: fn(&dyn ErpDb, &Touched, &mut SyncState, &mut dyn ChangeFolder) -> Result<(), SyncError> = publish;
    let _: fn(&dyn ErpDb, &mut SyncState, &dyn ChangeFolder) -> Result<ReplayReport, SyncError> = replay;
    let _: fn(&dyn ErpDb, &[(String, Vec<u8>)]) -> Result<MigrationReport, MigrateError> = migrate_assets;
    let _: fn(u64, u32, &str) -> Hlc = Hlc::new;
    let _: fn(&Hlc) -> String = Hlc::to_text;
    let _: fn(&str) -> Result<Hlc, String> = Hlc::parse;
    let _: fn(&str) -> bool = valid_device_id;
    let _: fn(&ChangeFile) -> Result<String, SyncError> = ChangeFile::to_text;
    let _: fn(&str) -> Result<ChangeFile, SyncError> = ChangeFile::from_text;
    let _: fn(&str) -> Result<SyncState, SyncError> = SyncState::new;
    let _: fn(&str) -> Result<String, SyncError> = changes_prefix;
    let _: fn(&str, u64) -> Result<String, SyncError> = change_key;
    let _: fn(&str) -> Option<(String, u64)> = parse_change_key;
}

#[test]
fn the_clocks_are_in_total_order() {
    let early = Hlc::new(1, 9, "z");
    let later_counter = Hlc::new(1, 10, "a");
    let later_wall = Hlc::new(2, 0, "a");
    let other_device = Hlc::new(2, 0, "b");
    assert!(early < later_counter && later_counter < later_wall && later_wall < other_device);
}

#[test]
fn the_crate_root_names_what_the_design_names() {
    let names = [
        type_name::<crate::Hlc>(),
        type_name::<crate::Op>(),
        type_name::<crate::RowChange>(),
        type_name::<crate::RowScene>(),
        type_name::<crate::ChangeFile>(),
        type_name::<crate::ChangeScene>(),
        type_name::<dyn crate::ChangeFolder>(),
        type_name::<crate::MemFolder>(),
        type_name::<crate::SyncState>(),
        type_name::<crate::SyncError>(),
        type_name::<crate::ReplayReport>(),
        type_name::<crate::MigrationReport>(),
        type_name::<crate::MigrateError>(),
    ];
    for name in names {
        assert!(name.contains("azul_erp_sync::"), "{name}");
    }
    let _: fn(&dyn ErpDb, &Touched, &mut SyncState, &mut dyn ChangeFolder) -> Result<(), SyncError> = crate::publish;
    let _: fn(&dyn ErpDb, &mut SyncState, &dyn ChangeFolder) -> Result<ReplayReport, SyncError> = crate::replay;
    let _: fn(&dyn ErpDb, &[(String, Vec<u8>)]) -> Result<MigrationReport, MigrateError> = crate::migrate_assets;
    let _: fn(&str, u64) -> Result<String, SyncError> = crate::change_key;
    let _: fn(&str) -> Result<String, SyncError> = crate::changes_prefix;
    let _: fn(&str) -> Option<(String, u64)> = crate::parse_change_key;
}

// ---- the text of the declarations ----

const HLC: &str = include_str!("hlc.rs");
const CHANGE_FILE: &str = include_str!("change_file.rs");
const FOLDER: &str = include_str!("folder.rs");
const LOG: &str = include_str!("log.rs");
const MIGRATE: &str = include_str!("migrate.rs");

/// `(file, source, declaration)`: the declaration must stand in the file as written, spaces and
/// line breaks aside.
const DECLARATIONS: &[(&str, &str, &str)] = &[
    ("hlc.rs", HLC, "pub struct Hlc {"),
    ("hlc.rs", HLC, "pub wall_ms: u64,"),
    ("hlc.rs", HLC, "pub counter: u32,"),
    ("hlc.rs", HLC, "pub device: String,"),
    ("hlc.rs", HLC, "pub fn new(wall_ms: u64, counter: u32, device: &str) -> Hlc {"),
    ("hlc.rs", HLC, "pub fn to_text(&self) -> String {"),
    ("hlc.rs", HLC, "pub fn parse(text: &str) -> Result<Hlc, String> {"),
    ("hlc.rs", HLC, "pub fn valid_device_id(id: &str) -> bool {"),
    ("change_file.rs", CHANGE_FILE, "pub const CHANGE_KIND: &str = \"azerp-changes\";"),
    ("change_file.rs", CHANGE_FILE, "pub const CHANGE_VERSION: u32 = 1;"),
    ("change_file.rs", CHANGE_FILE, "pub enum Op {"),
    ("change_file.rs", CHANGE_FILE, "pub struct RowChange {"),
    ("change_file.rs", CHANGE_FILE, "pub table: String,"),
    ("change_file.rs", CHANGE_FILE, "pub pk: Vec<Val>,"),
    ("change_file.rs", CHANGE_FILE, "pub op: Op,"),
    ("change_file.rs", CHANGE_FILE, "pub row: Option<Vec<(String, Val)>>,"),
    ("change_file.rs", CHANGE_FILE, "pub struct ChangeFile {"),
    ("change_file.rs", CHANGE_FILE, "pub device: String,"),
    ("change_file.rs", CHANGE_FILE, "pub seq: u64,"),
    ("change_file.rs", CHANGE_FILE, "pub hlc: Hlc,"),
    ("change_file.rs", CHANGE_FILE, "pub rows: Vec<RowChange>,"),
    ("change_file.rs", CHANGE_FILE, "impl SceneState for ChangeFile {"),
    ("change_file.rs", CHANGE_FILE, "pub fn to_text(&self) -> Result<String, SyncError> {"),
    ("change_file.rs", CHANGE_FILE, "pub fn from_text(text: &str) -> Result<ChangeFile, SyncError> {"),
    ("folder.rs", FOLDER, "pub trait ChangeFolder {"),
    ("folder.rs", FOLDER, "fn put(&mut self, key: &str, bytes: &[u8]) -> Result<(), SyncError>;"),
    ("folder.rs", FOLDER, "fn list(&self, prefix: &str) -> Result<Vec<String>, SyncError>;"),
    ("folder.rs", FOLDER, "fn get(&self, key: &str) -> Result<Vec<u8>, SyncError>;"),
    ("folder.rs", FOLDER, "pub const CHANGES_ROOT: &str = \"erp/changes/\";"),
    ("folder.rs", FOLDER, "pub fn changes_prefix(device: &str) -> Result<String, SyncError> {"),
    ("folder.rs", FOLDER, "pub fn change_key(device: &str, seq: u64) -> Result<String, SyncError> {"),
    ("folder.rs", FOLDER, "pub fn parse_change_key(key: &str) -> Option<(String, u64)> {"),
    ("log.rs", LOG, "pub struct SyncState {"),
    ("log.rs", LOG, "pub applied: BTreeMap<String, u64>,"),
    ("log.rs", LOG, "pub posting_device: bool,"),
    ("log.rs", LOG, "pub struct ReplayReport {"),
    ("log.rs", LOG, "pub applied: usize,"),
    ("log.rs", LOG, "pub held: Vec<(String, u64)>,"),
    ("log.rs", LOG, "pub conflicts: usize,"),
    (
        "log.rs",
        LOG,
        "pub fn publish(db: &dyn ErpDb, touched: &Touched, st: &mut SyncState, f: &mut dyn ChangeFolder) -> Result<(), SyncError> {",
    ),
    (
        "log.rs",
        LOG,
        "pub fn replay(db: &dyn ErpDb, st: &mut SyncState, f: &dyn ChangeFolder) -> Result<ReplayReport, SyncError> {",
    ),
    (
        "migrate.rs",
        MIGRATE,
        "pub fn migrate_assets(db: &dyn ErpDb, files: &[(String, Vec<u8>)]) -> Result<MigrationReport, MigrateError> {",
    ),
];

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_declaration_of_the_design_stands_in_its_file_as_written() {
    let mut missing = Vec::new();
    for (file, source, declaration) in DECLARATIONS {
        if !squash(source).contains(&squash(declaration)) {
            missing.push(format!("{file}: {declaration}"));
        }
    }
    assert!(missing.is_empty(), "declarations that changed or went away:\n{}", missing.join("\n"));
}

#[test]
fn the_declaration_list_is_not_empty_and_has_no_double() {
    assert!(DECLARATIONS.len() >= 30);
    let mut seen = BTreeSet::new();
    for (file, _, declaration) in DECLARATIONS {
        assert!(seen.insert((*file, *declaration)), "{file}: {declaration} is listed twice");
    }
}
