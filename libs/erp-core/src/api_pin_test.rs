//! The public API of the crate, pinned. Lane L0 wrote it from design sections 14.2 and 14.5.
//!
//! A later lane fills the bodies and may add items. It does not change a name, a field, a variant
//! or a signature that is pinned here: the compile-time pins below stop compiling, and the text
//! pins stop matching. A signature changes when main says so, together with this file.
//!
//! The one addition to the design: `DbError::NotBuilt`, `RegistryError::NotBuilt` and
//! `SceneError::NotBuilt` carry the typed [`ErpError`] a shell returns.

use std::any::type_name;
use std::path::{Path, PathBuf};

use crate::db::{device_state_dir, DbError, ErpDb, Limits, Rows, Touched, Tx, Val};
use crate::error::ErpError;
use crate::local_db::LocalDb;
use crate::mem_db::MemDb;
use crate::registry::{
    ColType, ColumnDef, DataSet, Filter, FilterOp, ParamDef, Registry, RegistryError, Statement, StmtKind, SyncClass,
    TableDef, WriteTarget,
};
use crate::scene::{CompanyScene, ErpScene, SessionScene, TableMap, UiScene};
use crate::scene_tables::{dump_tables, load_tables, SceneError};
use crate::view_model::{GenericRecord, ListQuery};

// ---- the fields, by building every struct with typed values and taking it apart again ----

#[test]
fn the_registry_structs_have_the_fields_of_the_design() {
    let column = ColumnDef {
        name: String::new(),
        ty: ColType::Money,
        not_null: true,
        unique: true,
        default: Some(String::new()),
        fk: Some((String::new(), String::new())),
        desc: Some(String::new()),
    };
    let ColumnDef { name: _, ty: _, not_null: _, unique: _, default: _, fk: _, desc: _ } = column;

    let table = TableDef {
        name: String::new(),
        module: String::new(),
        columns: Vec::<ColumnDef>::new(),
        pk: Vec::<String>::new(),
        indices: Vec::<Vec<String>>::new(),
        sync: SyncClass::Derived,
        audited: true,
    };
    let TableDef { name: _, module: _, columns: _, pk: _, indices: _, sync: _, audited: _ } = table;

    let param = ParamDef { name: String::new(), ty: ColType::Real, optional: true, default: Some(serde_json::Value::Null) };
    let ParamDef { name: _, ty: _, optional: _, default: _ } = param;

    let filter = Filter { param: String::new(), column: String::new(), op: FilterOp::Like };
    let Filter { param: _, column: _, op: _ } = filter;

    let target = WriteTarget { table: String::new(), pk_params: Vec::<String>::new() };
    let WriteTarget { table: _, pk_params: _ } = target;

    let statement = Statement {
        name: String::new(),
        kind: StmtKind::Static,
        table: Some(String::new()),
        sql: Vec::<String>::new(),
        params: Vec::<ParamDef>::new(),
        filters: Vec::<Filter>::new(),
        order_by: Vec::<String>::new(),
        returns: Vec::<String>::new(),
        writes: Vec::<WriteTarget>::new(),
    };
    let Statement { name: _, kind: _, table: _, sql: _, params: _, filters: _, order_by: _, returns: _, writes: _ } =
        statement;
}

#[test]
fn the_database_structs_have_the_fields_of_the_design() {
    let rows = Rows { columns: Vec::<String>::new(), rows: Vec::<Vec<Val>>::new() };
    let Rows { columns: _, rows: _ } = rows;
    let Touched(_touched): Touched = Touched(Vec::<(String, Vec<Val>)>::new());
    let limits = Limits { max_rows: 0_usize, max_text_bytes: 0_usize, max_params: 0_usize };
    let Limits { max_rows: _, max_text_bytes: _, max_params: _ } = limits;
}

#[test]
fn the_scene_and_view_structs_have_the_fields_of_the_design() {
    let company = CompanyScene {
        name: String::new(),
        language: String::new(),
        today: String::new(),
        currency: String::new(),
    };
    let CompanyScene { name: _, language: _, today: _, currency: _ } = company;
    let session = SessionScene { email: String::new(), role: String::new() };
    let SessionScene { email: _, role: _ } = session;
    let ui = UiScene {
        route: String::new(),
        selection: Some(String::new()),
        form: Some(serde_json::Map::new()),
        dialog: Some(String::new()),
        scroll: 0.0_f64,
        filter: String::new(),
    };
    let UiScene { route: _, selection: _, form: _, dialog: _, scroll: _, filter: _ } = ui;
    let scene = ErpScene {
        company,
        session: None,
        tables: TableMap::new(),
        ui: UiScene::default(),
    };
    let ErpScene { company: _, session: _, tables: _, ui: _ } = scene;
    let record = GenericRecord { table: String::new(), row: Vec::<(String, Val)>::new() };
    let GenericRecord { table: _, row: _ } = record;
    let query = ListQuery {
        filters: Vec::<(String, String)>::new(),
        sort: Some((String::new(), true)),
        limit: 0_usize,
        offset: 0_usize,
    };
    let ListQuery { filters: _, sort: _, limit: _, offset: _ } = query;
}

// ---- the variants, by matching without a wildcard ----

fn col_type(value: ColType) -> u8 {
    match value {
        ColType::Text => 0,
        ColType::Integer => 1,
        ColType::Real => 2,
        ColType::Money => 3,
    }
}

fn sync_class(value: SyncClass) -> u8 {
    match value {
        SyncClass::Rows => 0,
        SyncClass::Append => 1,
        SyncClass::Derived => 2,
    }
}

fn stmt_kind(value: StmtKind) -> u8 {
    match value {
        StmtKind::Read => 0,
        StmtKind::ReadOne => 1,
        StmtKind::Write => 2,
        StmtKind::Batch => 3,
        StmtKind::Transaction => 4,
        StmtKind::Static => 5,
    }
}

fn filter_op(value: FilterOp) -> u8 {
    match value {
        FilterOp::Eq => 0,
        FilterOp::Like => 1,
        FilterOp::Ge => 2,
        FilterOp::Le => 3,
    }
}

fn val(value: &Val) -> u8 {
    match value {
        Val::Null => 0,
        Val::Int(_) => 1,
        Val::Real(_) => 2,
        Val::Text(_) => 3,
        Val::Blob(_) => 4,
    }
}

fn db_error(value: &DbError) -> u8 {
    match value {
        DbError::UnknownStatement(_) => 0,
        DbError::BadArgument { statement: _, param: _, why: _ } => 1,
        DbError::TooManyRows { statement: _, cap: _ } => 2,
        DbError::Constraint(_) => 3,
        DbError::Sql(_) => 4,
        DbError::Busy => 5,
        DbError::ReadOnly => 6,
        DbError::NotBuilt(_) => 7,
    }
}

fn registry_error(value: &RegistryError) -> u8 {
    match value {
        RegistryError::NotBuilt(_) => 0,
        RegistryError::Invalid { file: _, why: _ } => 1,
    }
}

fn scene_error(value: &SceneError) -> u8 {
    match value {
        SceneError::UnknownTable(_) => 0,
        SceneError::UnknownColumn { table: _, column: _ } => 1,
        SceneError::WrongType { table: _, row: _, column: _, why: _ } => 2,
        SceneError::Db(_) => 3,
        SceneError::NotBuilt(_) => 4,
    }
}

#[test]
fn the_enums_have_the_variants_of_the_design() {
    let types = [ColType::Text, ColType::Integer, ColType::Real, ColType::Money];
    assert_eq!(types.map(col_type), [0, 1, 2, 3]);
    assert_eq!([SyncClass::Rows, SyncClass::Append, SyncClass::Derived].map(sync_class), [0, 1, 2]);
    let kinds = [StmtKind::Read, StmtKind::ReadOne, StmtKind::Write, StmtKind::Batch, StmtKind::Transaction, StmtKind::Static];
    assert_eq!(kinds.map(stmt_kind), [0, 1, 2, 3, 4, 5]);
    assert_eq!([FilterOp::Eq, FilterOp::Like, FilterOp::Ge, FilterOp::Le].map(filter_op), [0, 1, 2, 3]);
    let values = [Val::Null, Val::Int(0), Val::Real(0.0), Val::Text(String::new()), Val::Blob(Vec::new())];
    assert_eq!(values.iter().map(val).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
    let errors = [
        DbError::UnknownStatement(String::new()),
        DbError::BadArgument { statement: String::new(), param: String::new(), why: String::new() },
        DbError::TooManyRows { statement: String::new(), cap: 0 },
        DbError::Constraint(String::new()),
        DbError::Sql(String::new()),
        DbError::Busy,
        DbError::ReadOnly,
        DbError::NotBuilt(ErpError::not_built("x", "L0")),
    ];
    assert_eq!(errors.iter().map(db_error).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 7]);
    let registry_errors = [
        RegistryError::NotBuilt(ErpError::not_built("x", "L0")),
        RegistryError::Invalid { file: String::new(), why: String::new() },
    ];
    assert_eq!(registry_errors.iter().map(registry_error).collect::<Vec<_>>(), [0, 1]);
    let scene_errors = [
        SceneError::UnknownTable(String::new()),
        SceneError::UnknownColumn { table: String::new(), column: String::new() },
        SceneError::WrongType { table: String::new(), row: 0, column: String::new(), why: String::new() },
        SceneError::Db(DbError::Busy),
        SceneError::NotBuilt(ErpError::not_built("x", "L0")),
    ];
    assert_eq!(scene_errors.iter().map(scene_error).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
}

// ---- the traits, by implementing them with the signatures of the design ----

struct PinTx;

impl Tx for PinTx {
    fn run(&mut self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let _ = (statement, args);
        Ok(Rows::default())
    }
}

struct PinDb {
    registry: Registry,
}

impl ErpDb for PinDb {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        let _ = (statement, args);
        Ok(Rows::default())
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        f(&mut PinTx)?;
        Ok(Touched::default())
    }

    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        let _ = (table, pk);
        Ok(None)
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        Ok(())
    }
}

#[test]
fn the_traits_have_the_methods_of_the_design() {
    let db = PinDb { registry: Registry::empty() };
    let as_dyn: &dyn ErpDb = &db;
    assert!(as_dyn.integrity_check().is_ok());
    assert!(as_dyn.transaction(&mut |tx: &mut dyn Tx| tx.run("x", &[]).map(|_| ())).is_ok());
}

// ---- the functions, by taking them as function pointers of the designed type ----

#[test]
fn the_functions_have_the_signatures_of_the_design() {
    let _: fn(&DataSet) -> Result<Registry, RegistryError> = Registry::load;
    let _: fn() -> Registry = Registry::empty;
    let _: for<'a> fn(&'a Registry, &str) -> Option<&'a TableDef> = Registry::table;
    let _: for<'a> fn(&'a Registry, &str) -> Option<&'a Statement> = Registry::statement;
    let _: fn(&Registry) -> Vec<String> = Registry::ddl;
    let _ = |registry: &Registry| -> usize { registry.tables().map(|table: &TableDef| table.columns.len()).sum() };
    let _: fn(&Path, Registry) -> Result<LocalDb, DbError> = LocalDb::open;
    let _: fn(Registry) -> Result<LocalDb, DbError> = LocalDb::in_memory;
    let _: fn(Registry) -> Result<MemDb, DbError> = MemDb::new;
    let _: fn(&str) -> PathBuf = device_state_dir;
    let _: fn(&dyn ErpDb, &TableMap) -> Result<(), SceneError> = load_tables;
    let _: fn(&dyn ErpDb) -> Result<TableMap, SceneError> = dump_tables;
    let _: fn(&Val) -> serde_json::Value = Val::to_json;
    let _: fn(&serde_json::Value) -> Result<Val, String> = Val::from_json;
    let _: fn(&ErpScene) -> Result<(), String> = ErpScene::check;
}

#[test]
fn the_crate_root_names_what_the_design_names() {
    let names = [
        type_name::<crate::ColType>(),
        type_name::<crate::SyncClass>(),
        type_name::<crate::ColumnDef>(),
        type_name::<crate::TableDef>(),
        type_name::<crate::StmtKind>(),
        type_name::<crate::ParamDef>(),
        type_name::<crate::FilterOp>(),
        type_name::<crate::Filter>(),
        type_name::<crate::WriteTarget>(),
        type_name::<crate::Statement>(),
        type_name::<crate::DataSet>(),
        type_name::<crate::Registry>(),
        type_name::<crate::RegistryError>(),
        type_name::<crate::Val>(),
        type_name::<crate::Rows>(),
        type_name::<crate::Touched>(),
        type_name::<crate::Limits>(),
        type_name::<crate::DbError>(),
        type_name::<dyn crate::Tx>(),
        type_name::<dyn crate::ErpDb>(),
        type_name::<crate::LocalDb>(),
        type_name::<crate::MemDb>(),
        type_name::<crate::ErpError>(),
        type_name::<crate::ErpScene>(),
        type_name::<crate::CompanyScene>(),
        type_name::<crate::SessionScene>(),
        type_name::<crate::UiScene>(),
        type_name::<crate::TableMap>(),
        type_name::<crate::SceneError>(),
        type_name::<crate::GenericRecord>(),
        type_name::<crate::ListQuery>(),
    ];
    for name in names {
        assert!(name.starts_with("azul_erp_core::") || name.starts_with("dyn azul_erp_core::") || name.starts_with("alloc::"), "{name}");
    }
    assert_eq!((crate::SCENE_KIND, crate::SCENE_VERSION), ("azerp", 1));
}

// ---- the text of the declarations ----

const DB: &str = include_str!("db.rs");
const LIMITS: &str = include_str!("limits.rs");
const LOCAL_DB: &str = include_str!("local_db.rs");
const MEM_DB: &str = include_str!("mem_db.rs");
const REGISTRY: &str = include_str!("registry.rs");
const SCENE: &str = include_str!("scene.rs");
const SCENE_TABLES: &str = include_str!("scene_tables.rs");
const VIEW_MODEL: &str = include_str!("view_model.rs");

/// `(file, source, declaration)`: the declaration must stand in the file as written, spaces and
/// line breaks aside.
const DECLARATIONS: &[(&str, &str, &str)] = &[
    ("registry.rs", REGISTRY, "pub enum ColType {"),
    ("registry.rs", REGISTRY, "pub enum SyncClass {"),
    ("registry.rs", REGISTRY, "pub struct ColumnDef {"),
    ("registry.rs", REGISTRY, "pub struct TableDef {"),
    ("registry.rs", REGISTRY, "pub enum StmtKind {"),
    ("registry.rs", REGISTRY, "pub struct ParamDef {"),
    ("registry.rs", REGISTRY, "pub enum FilterOp {"),
    ("registry.rs", REGISTRY, "pub struct Filter {"),
    ("registry.rs", REGISTRY, "pub struct WriteTarget {"),
    ("registry.rs", REGISTRY, "pub struct Statement {"),
    ("registry.rs", REGISTRY, "pub struct DataSet {"),
    ("registry.rs", REGISTRY, "pub struct Registry {"),
    ("registry.rs", REGISTRY, "pub fn load(data: &DataSet) -> Result<Registry, RegistryError> {"),
    ("registry.rs", REGISTRY, "pub fn table(&self, name: &str) -> Option<&TableDef> {"),
    ("registry.rs", REGISTRY, "pub fn statement(&self, name: &str) -> Option<&Statement> {"),
    ("registry.rs", REGISTRY, "pub fn ddl(&self) -> Vec<String> {"),
    ("registry.rs", REGISTRY, "pub fn tables(&self) -> impl Iterator<Item = &TableDef> {"),
    ("db.rs", DB, "pub enum Val {"),
    ("db.rs", DB, "pub struct Rows {"),
    ("db.rs", DB, "pub struct Touched(pub Vec<(String, Vec<Val>)>);"),
    ("db.rs", DB, "pub struct Limits {"),
    ("db.rs", DB, "pub enum DbError {"),
    ("db.rs", DB, "pub trait Tx {"),
    ("db.rs", DB, "pub trait ErpDb: Send + Sync {"),
    ("db.rs", DB, "fn run(&mut self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError>;"),
    ("db.rs", DB, "fn registry(&self) -> &Registry;"),
    ("db.rs", DB, "fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError>;"),
    (
        "db.rs",
        DB,
        "fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError>;",
    ),
    ("db.rs", DB, "fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError>;"),
    ("db.rs", DB, "fn integrity_check(&self) -> Result<(), DbError>;"),
    ("db.rs", DB, "pub fn device_state_dir(app: &str) -> PathBuf {"),
    ("limits.rs", LIMITS, "pub const MAX_ROWS: usize = 100_000;"),
    ("limits.rs", LIMITS, "pub const MAX_TEXT_BYTES: usize = 65_536;"),
    ("limits.rs", LIMITS, "pub const MAX_PARAMS: usize = 64;"),
    ("limits.rs", LIMITS, "pub const MAX_SCENE_BYTES: usize = azul_appkit::app_state::MAX_STATE_BYTES;"),
    ("local_db.rs", LOCAL_DB, "pub struct LocalDb {"),
    ("local_db.rs", LOCAL_DB, "pub fn open(path: &Path, reg: Registry) -> Result<LocalDb, DbError> {"),
    ("local_db.rs", LOCAL_DB, "pub fn in_memory(reg: Registry) -> Result<LocalDb, DbError> {"),
    ("mem_db.rs", MEM_DB, "pub struct MemDb {"),
    ("mem_db.rs", MEM_DB, "pub fn new(registry: Registry) -> Result<MemDb, DbError> {"),
    ("scene.rs", SCENE, "pub const SCENE_KIND: &str = \"azerp\";"),
    ("scene.rs", SCENE, "pub const SCENE_VERSION: u32 = 1;"),
    ("scene.rs", SCENE, "pub type TableMap = BTreeMap<String, Vec<Map<String, Value>>>;"),
    ("scene.rs", SCENE, "#[serde(deny_unknown_fields)] pub struct CompanyScene {"),
    ("scene.rs", SCENE, "#[serde(deny_unknown_fields)] pub struct SessionScene {"),
    ("scene.rs", SCENE, "#[serde(deny_unknown_fields)] pub struct UiScene {"),
    ("scene.rs", SCENE, "#[serde(deny_unknown_fields)] pub struct ErpScene {"),
    ("scene.rs", SCENE, "azul_appkit::plain_app_state!(ErpScene, kind = SCENE_KIND, version = SCENE_VERSION, rebuild = check_scene);"),
    ("scene_tables.rs", SCENE_TABLES, "pub fn load_tables(db: &dyn ErpDb, tables: &TableMap) -> Result<(), SceneError> {"),
    ("scene_tables.rs", SCENE_TABLES, "pub fn dump_tables(db: &dyn ErpDb) -> Result<TableMap, SceneError> {"),
    ("view_model.rs", VIEW_MODEL, "pub struct GenericRecord {"),
    ("view_model.rs", VIEW_MODEL, "pub struct ListQuery {"),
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
    assert!(DECLARATIONS.len() >= 50);
    let mut seen = std::collections::BTreeSet::new();
    for (file, _, declaration) in DECLARATIONS {
        assert!(seen.insert((*file, *declaration)), "{file}: {declaration} is listed twice");
    }
}
