//! The public API of the crate, pinned. Lane L0 wrote it from design section 14.3.
//!
//! A later lane fills the bodies and may add items. It does not change a name, a field, a variant
//! or a signature that is pinned here: the compile-time pins below stop compiling, and the text
//! pins stop matching. A signature changes when main says so, together with this file.
//!
//! The one addition to the design: `PostError::NotBuilt` carries the typed `ErpError` a shell
//! returns.

use std::any::type_name;
use std::collections::BTreeSet;

use azul_erp_core::db::{DbError, ErpDb};
use azul_erp_core::error::ErpError;

use crate::ctx::{
    register_all, AttachmentDto, Clock, Ctx, DocumentDto, IdSource, Outbox, OutgoingMailDto, PdfOut, Session, ToolError,
    ToolFn, ToolRegistry,
};
use crate::ledger::{
    check_invariants, post_journal_entry, reverse_journal_entry, trial_balance, PostError, PostedEntry, TrialRow,
};

// ---- the fields ----

#[test]
fn the_structs_have_the_fields_of_the_design() {
    let entry = PostedEntry { id: String::new(), number: String::new() };
    let PostedEntry { id: _, number: _ } = entry;
    let row = TrialRow { account_id: String::new(), debit: 0_i64, credit: 0_i64 };
    let TrialRow { account_id: _, debit: _, credit: _ } = row;
    let session = Session {
        user_id: String::new(),
        role_id: String::new(),
        permissions: BTreeSet::<String>::new(),
        started: 0_i64,
        last_activity: 0_i64,
        idle_limit_s: 0_u32,
    };
    let Session { user_id: _, role_id: _, permissions: _, started: _, last_activity: _, idle_limit_s: _ } = session;
    let mail = OutgoingMailDto {
        to: Vec::<String>::new(),
        subject: String::new(),
        body: String::new(),
        attachments: Vec::<AttachmentDto>::new(),
    };
    let OutgoingMailDto { to: _, subject: _, body: _, attachments: _ } = mail;
    let attachment = AttachmentDto { name: String::new(), mime: String::new(), bytes: Vec::<u8>::new() };
    let AttachmentDto { name: _, mime: _, bytes: _ } = attachment;
    let doc = DocumentDto { kind: String::new(), number: String::new(), data: serde_json::Value::Null };
    let DocumentDto { kind: _, number: _, data: _ } = doc;
}

/// The context, taken apart: a field added, removed or retyped stops this compiling.
fn take_apart(ctx: Ctx<'_>) {
    let Ctx { db: _, clock: _, ids: _, session: _, outbox: _, pdf: _ } = ctx;
}

#[test]
fn the_context_has_the_fields_of_the_design() {
    fn fields<'a>(
        db: &'a dyn ErpDb,
        clock: &'a dyn Clock,
        ids: &'a mut dyn IdSource,
        session: &'a Session,
        outbox: Option<&'a mut dyn Outbox>,
        pdf: Option<&'a mut dyn PdfOut>,
    ) -> Ctx<'a> {
        Ctx { db, clock, ids, session, outbox, pdf }
    }
    let _ = fields;
    let _ = take_apart;
}

// ---- the variants ----

fn post_error(value: &PostError) -> u8 {
    match value {
        PostError::Unbalanced { debit: _, credit: _ } => 0,
        PostError::LineHasBothSides(_) => 1,
        PostError::NegativeAmount => 2,
        PostError::AccountInactive(_) => 3,
        PostError::UnknownAccount(_) => 4,
        PostError::AlreadyPosted => 5,
        PostError::NotPosted => 6,
        PostError::PeriodClosed { period: _ } => 7,
        PostError::NoPostingDevice => 8,
        PostError::NotBuilt(_) => 9,
    }
}

fn tool_error(value: &ToolError) -> u8 {
    match value {
        ToolError::Denied(_) => 0,
        ToolError::Invalid(_) => 1,
        ToolError::NotBuilt(_) => 2,
        ToolError::Post(_) => 3,
        ToolError::Db(_) => 4,
        ToolError::Other(_) => 5,
    }
}

#[test]
fn the_enums_have_the_variants_of_the_design() {
    let post = [
        PostError::Unbalanced { debit: 0, credit: 0 },
        PostError::LineHasBothSides(0),
        PostError::NegativeAmount,
        PostError::AccountInactive(String::new()),
        PostError::UnknownAccount(String::new()),
        PostError::AlreadyPosted,
        PostError::NotPosted,
        PostError::PeriodClosed { period: String::new() },
        PostError::NoPostingDevice,
        PostError::NotBuilt(ErpError::not_built("x", "L0")),
    ];
    assert_eq!(post.iter().map(post_error).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let tool = [
        ToolError::Denied(String::new()),
        ToolError::Invalid(String::new()),
        ToolError::NotBuilt(String::new()),
        ToolError::Post(PostError::NotPosted),
        ToolError::Db(DbError::Busy),
        ToolError::Other(String::new()),
    ];
    assert_eq!(tool.iter().map(tool_error).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
}

// ---- the traits ----

struct PinClock;

impl Clock for PinClock {
    fn today(&self) -> chrono::NaiveDate {
        chrono::NaiveDate::MIN
    }

    fn now_ms(&self) -> i64 {
        0
    }
}

struct PinIds;

impl IdSource for PinIds {
    fn next(&mut self) -> String {
        String::new()
    }
}

struct PinOutbox;

impl Outbox for PinOutbox {
    fn send(&mut self, mail: &OutgoingMailDto) -> Result<(), ToolError> {
        let _ = mail;
        Ok(())
    }
}

struct PinPdf;

impl PdfOut for PinPdf {
    fn render(&mut self, doc: &DocumentDto) -> Result<Vec<u8>, ToolError> {
        let _ = doc;
        Ok(Vec::new())
    }
}

#[test]
fn the_traits_have_the_methods_of_the_design_and_are_object_safe() {
    let clock: Box<dyn Clock> = Box::new(PinClock);
    assert_eq!(clock.now_ms(), 0);
    let mut ids: Box<dyn IdSource> = Box::new(PinIds);
    assert_eq!(ids.next(), "");
    let mut outbox: Box<dyn Outbox> = Box::new(PinOutbox);
    let mail = OutgoingMailDto { to: Vec::new(), subject: String::new(), body: String::new(), attachments: Vec::new() };
    assert_eq!(outbox.send(&mail), Ok(()));
    let mut pdf: Box<dyn PdfOut> = Box::new(PinPdf);
    let doc = DocumentDto { kind: String::new(), number: String::new(), data: serde_json::Value::Null };
    assert_eq!(pdf.render(&doc), Ok(Vec::new()));
}

// ---- the functions ----

#[test]
fn the_functions_have_the_signatures_of_the_design() {
    let _: ToolFn = |_ctx, _args| Ok(serde_json::Value::Null);
    let _: fn(&mut ToolRegistry, &'static str, ToolFn) = ToolRegistry::register;
    let _: fn(&mut ToolRegistry) = register_all;
    let _: fn() -> ToolRegistry = ToolRegistry::new;
    let _: fn(&ToolRegistry, &str, &mut Ctx, &serde_json::Value) -> Result<serde_json::Value, ToolError> = ToolRegistry::call;
    let _: fn(&mut Ctx, &str) -> Result<PostedEntry, PostError> = post_journal_entry;
    let _: fn(&mut Ctx, &str, chrono::NaiveDate, &str) -> Result<PostedEntry, PostError> = reverse_journal_entry;
    let _: fn(&Ctx, Option<i32>) -> Result<Vec<TrialRow>, DbError> = trial_balance;
    let _: fn(&dyn ErpDb) -> Result<(), String> = check_invariants;
    let _: fn(&mut ToolRegistry) = crate::ledger::register;
    let _: fn(&mut ToolRegistry) = crate::ops::register;
    let _: fn(&mut ToolRegistry) = crate::services::register;
}

#[test]
fn the_crate_root_names_what_the_design_names() {
    let names = [
        type_name::<crate::Ctx<'static>>(),
        type_name::<crate::Session>(),
        type_name::<crate::ToolError>(),
        type_name::<crate::ToolRegistry>(),
        type_name::<crate::PostError>(),
        type_name::<crate::PostedEntry>(),
        type_name::<crate::TrialRow>(),
        type_name::<crate::OutgoingMailDto>(),
        type_name::<crate::DocumentDto>(),
        type_name::<crate::AttachmentDto>(),
        type_name::<dyn crate::Clock>(),
        type_name::<dyn crate::IdSource>(),
        type_name::<dyn crate::Outbox>(),
        type_name::<dyn crate::PdfOut>(),
    ];
    for name in names {
        assert!(name.contains("azul_erp_glue::"), "{name}");
    }
    let _: ToolFn = |_ctx, _args| Ok(serde_json::Value::Null);
    let _: fn(&mut ToolRegistry) = crate::register_all;
    let _: fn(&mut Ctx, &str) -> Result<PostedEntry, PostError> = crate::post_journal_entry;
    let _: fn(&mut Ctx, &str, chrono::NaiveDate, &str) -> Result<PostedEntry, PostError> = crate::reverse_journal_entry;
    let _: fn(&Ctx, Option<i32>) -> Result<Vec<TrialRow>, DbError> = crate::trial_balance;
    let _: fn(&dyn ErpDb) -> Result<(), String> = crate::check_invariants;
}

// ---- the text of the declarations ----

const CTX: &str = include_str!("ctx.rs");
const LEDGER: &str = include_str!("ledger/mod.rs");

/// `(file, source, declaration)`: the declaration must stand in the file as written, spaces and
/// line breaks aside.
const DECLARATIONS: &[(&str, &str, &str)] = &[
    ("ctx.rs", CTX, "pub trait Clock {"),
    ("ctx.rs", CTX, "fn today(&self) -> chrono::NaiveDate;"),
    ("ctx.rs", CTX, "fn now_ms(&self) -> i64;"),
    ("ctx.rs", CTX, "pub trait IdSource {"),
    ("ctx.rs", CTX, "fn next(&mut self) -> String;"),
    ("ctx.rs", CTX, "pub trait Outbox {"),
    ("ctx.rs", CTX, "fn send(&mut self, mail: &OutgoingMailDto) -> Result<(), ToolError>;"),
    ("ctx.rs", CTX, "pub trait PdfOut {"),
    ("ctx.rs", CTX, "fn render(&mut self, doc: &DocumentDto) -> Result<Vec<u8>, ToolError>;"),
    ("ctx.rs", CTX, "pub struct Ctx<'a> {"),
    ("ctx.rs", CTX, "pub db: &'a dyn ErpDb,"),
    ("ctx.rs", CTX, "pub clock: &'a dyn Clock,"),
    ("ctx.rs", CTX, "pub ids: &'a mut dyn IdSource,"),
    ("ctx.rs", CTX, "pub session: &'a Session,"),
    ("ctx.rs", CTX, "pub outbox: Option<&'a mut dyn Outbox>,"),
    ("ctx.rs", CTX, "pub pdf: Option<&'a mut dyn PdfOut>,"),
    ("ctx.rs", CTX, "pub enum ToolError {"),
    ("ctx.rs", CTX, "pub type ToolFn = fn(&mut Ctx, &serde_json::Value) -> Result<serde_json::Value, ToolError>;"),
    ("ctx.rs", CTX, "pub struct ToolRegistry {"),
    ("ctx.rs", CTX, "pub fn new() -> Self {"),
    ("ctx.rs", CTX, "pub fn register(&mut self, name: &'static str, f: ToolFn) {"),
    (
        "ctx.rs",
        CTX,
        "pub fn call(&self, name: &str, ctx: &mut Ctx, args: &serde_json::Value) -> Result<serde_json::Value, ToolError> {",
    ),
    ("ctx.rs", CTX, "pub fn register_all(reg: &mut ToolRegistry) {"),
    ("ctx.rs", CTX, "pub struct Session {"),
    ("ledger/mod.rs", LEDGER, "pub struct PostedEntry {"),
    ("ledger/mod.rs", LEDGER, "pub struct TrialRow {"),
    ("ledger/mod.rs", LEDGER, "pub enum PostError {"),
    ("ledger/mod.rs", LEDGER, "pub fn post_journal_entry(ctx: &mut Ctx, entry_id: &str) -> Result<PostedEntry, PostError> {"),
    (
        "ledger/mod.rs",
        LEDGER,
        "pub fn reverse_journal_entry(ctx: &mut Ctx, entry_id: &str, on: chrono::NaiveDate, reason: &str) -> Result<PostedEntry, PostError> {",
    ),
    ("ledger/mod.rs", LEDGER, "pub fn trial_balance(ctx: &Ctx, year: Option<i32>) -> Result<Vec<TrialRow>, DbError> {"),
    ("ledger/mod.rs", LEDGER, "pub fn check_invariants(db: &dyn ErpDb) -> Result<(), String> {"),
    ("ledger/mod.rs", LEDGER, "pub fn register(reg: &mut ToolRegistry) {"),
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
