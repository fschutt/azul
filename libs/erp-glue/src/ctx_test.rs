use super::*;

use azul_erp_core::mem_db::MemDb;
use azul_erp_core::registry::Registry;
use serde_json::json;

use crate::testkit::{CounterIds, FixedClock, VecOutbox};

fn day() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2026, 10, 3).expect("a real day")
}

fn permissions(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

/// A tool that needs a permission, takes an id from the context and answers it.
fn new_id(ctx: &mut Ctx, args: &serde_json::Value) -> Result<serde_json::Value, ToolError> {
    if !ctx.session.has_permission("sales.invoice.create") {
        return Err(ToolError::Denied("sales.invoice.create".to_string()));
    }
    let prefix = args.get("prefix").and_then(serde_json::Value::as_str).unwrap_or("x");
    Ok(json!({ "id": format!("{prefix}:{}", ctx.ids.next()), "today": ctx.clock.today().to_string() }))
}

fn always_fails(_ctx: &mut Ctx, _args: &serde_json::Value) -> Result<serde_json::Value, ToolError> {
    Err(ToolError::Invalid("an amount is needed".to_string()))
}

struct Parts {
    db: MemDb,
    clock: FixedClock,
    ids: CounterIds,
    session: Session,
}

fn parts(keys: &[&str]) -> Parts {
    Parts {
        db: MemDb::new(Registry::empty()).expect("the shell is made"),
        clock: FixedClock::new(day(), 1_790_000_000_000),
        ids: CounterIds::new("n"),
        session: Session::new("u-1", "r-sales", permissions(keys), 1_790_000_000_000),
    }
}

fn ctx(p: &mut Parts) -> Ctx<'_> {
    Ctx { db: &p.db, clock: &p.clock, ids: &mut p.ids, session: &p.session, outbox: None, pdf: None }
}

#[test]
fn a_registered_tool_is_called_by_its_name_with_the_context() {
    let mut registry = ToolRegistry::new();
    registry.register("sales_new_id", new_id);
    let mut p = parts(&["sales.invoice.create"]);
    let first = registry.call("sales_new_id", &mut ctx(&mut p), &json!({ "prefix": "inv" })).expect("allowed");
    assert_eq!(first, json!({ "id": "inv:n-1", "today": "2026-10-03" }));
    let second = registry.call("sales_new_id", &mut ctx(&mut p), &json!({})).expect("allowed");
    assert_eq!(second, json!({ "id": "x:n-2", "today": "2026-10-03" }), "the id source is the context's, and it counts on");
}

#[test]
fn a_tool_without_the_permission_is_denied_through_the_tool_layer() {
    let mut registry = ToolRegistry::new();
    registry.register("sales_new_id", new_id);
    let mut p = parts(&[]);
    let error = registry.call("sales_new_id", &mut ctx(&mut p), &json!({})).err().expect("denied");
    assert_eq!(error, ToolError::Denied("sales.invoice.create".to_string()));
    assert!(error.to_string().contains("sales.invoice.create"), "{error}");
}

#[test]
fn a_tool_that_is_not_registered_is_an_error_not_a_panic() {
    let registry = ToolRegistry::new();
    let mut p = parts(&[]);
    let error = registry.call("payroll_run", &mut ctx(&mut p), &json!({})).err().expect("unknown");
    assert!(matches!(&error, ToolError::Invalid(why) if why.contains("payroll_run")), "{error}");
}

#[test]
fn a_tool_of_wave_two_is_registered_as_not_built() {
    let mut registry = ToolRegistry::new();
    registry.register_not_built("hr_run_payroll");
    assert!(registry.contains("hr_run_payroll"));
    let mut p = parts(&[]);
    let error = registry.call("hr_run_payroll", &mut ctx(&mut p), &json!({})).err().expect("not built");
    assert_eq!(error, ToolError::NotBuilt("hr_run_payroll".to_string()));
    assert_eq!(error.to_string(), "hr_run_payroll is not built yet");
}

#[test]
fn a_second_registration_replaces_the_first_and_a_built_tool_replaces_a_not_built_one() {
    let mut registry = ToolRegistry::new();
    registry.register_not_built("sales_new_id");
    registry.register("sales_new_id", always_fails);
    registry.register("sales_new_id", new_id);
    assert_eq!(registry.names(), ["sales_new_id"]);
    let mut p = parts(&["sales.invoice.create"]);
    assert!(registry.call("sales_new_id", &mut ctx(&mut p), &json!({})).is_ok());
    registry.register_not_built("sales_new_id");
    assert_eq!(registry.names(), ["sales_new_id"]);
    assert!(matches!(registry.call("sales_new_id", &mut ctx(&mut p), &json!({})), Err(ToolError::NotBuilt(_))));
}

#[test]
fn the_names_of_the_registry_come_in_order_built_or_not() {
    let mut registry = ToolRegistry::new();
    registry.register("b_tool", always_fails);
    registry.register_not_built("a_tool");
    registry.register("c_tool", always_fails);
    assert_eq!(registry.names(), ["a_tool", "b_tool", "c_tool"]);
    assert!(!registry.contains("d_tool"));
}

#[test]
fn the_error_of_a_tool_comes_back_as_it_is() {
    let mut registry = ToolRegistry::new();
    registry.register("always_fails", always_fails);
    let mut p = parts(&[]);
    let error = registry.call("always_fails", &mut ctx(&mut p), &json!(null)).err().expect("fails");
    assert_eq!(error, ToolError::Invalid("an amount is needed".to_string()));
    assert!(error.to_string().contains("an amount is needed"));
}

#[test]
fn a_tool_is_a_plain_function_pointer() {
    let tool: ToolFn = new_id;
    let mut p = parts(&["sales.invoice.create"]);
    assert!(tool(&mut ctx(&mut p), &json!({})).is_ok());
}

#[test]
fn registering_every_lane_runs_and_names_nothing_twice() {
    let mut registry = ToolRegistry::new();
    register_all(&mut registry);
    let names = registry.names();
    let mut sorted = names.clone();
    sorted.dedup();
    assert_eq!(names, sorted);
}

#[test]
fn the_context_traits_are_object_safe() {
    let clock: Box<dyn Clock> = Box::new(FixedClock::new(day(), 5));
    assert_eq!(clock.now_ms(), 5);
    let mut ids: Box<dyn IdSource> = Box::new(CounterIds::new("i"));
    assert_eq!(ids.next(), "i-1");
    let mut outbox: Box<dyn Outbox> = Box::new(VecOutbox::default());
    let mail = OutgoingMailDto { to: vec!["a@example.test".to_string()], subject: String::new(), body: String::new(), attachments: Vec::new() };
    assert_eq!(outbox.send(&mail), Ok(()));
    struct Stub;
    impl PdfOut for Stub {
        fn render(&mut self, doc: &DocumentDto) -> Result<Vec<u8>, ToolError> {
            Ok(doc.number.clone().into_bytes())
        }
    }
    let mut pdf: Box<dyn PdfOut> = Box::new(Stub);
    let doc = DocumentDto { kind: "invoice".to_string(), number: "R-1".to_string(), data: json!({}) };
    assert_eq!(pdf.render(&doc), Ok(b"R-1".to_vec()));
}

#[test]
fn the_outbox_and_the_pdf_output_are_optional_in_the_context() {
    let mut p = parts(&[]);
    let mut outbox = VecOutbox::default();
    let mut context = ctx(&mut p);
    assert!(context.outbox.is_none() && context.pdf.is_none());
    context.outbox = Some(&mut outbox);
    let mail = OutgoingMailDto { to: Vec::new(), subject: "s".to_string(), body: "b".to_string(), attachments: Vec::new() };
    if let Some(out) = context.outbox.as_mut() {
        out.send(&mail).expect("the vec takes it");
    }
    assert_eq!(outbox.sent.len(), 1);
}

#[test]
fn a_session_knows_its_permissions_and_starts_with_the_default_idle_limit() {
    let session = Session::new("u-1", "r-viewer", permissions(&["reports.read"]), 100);
    assert!(session.has_permission("reports.read"));
    assert!(!session.has_permission("reports.write"));
    assert_eq!(session.idle_limit_s, DEFAULT_IDLE_LIMIT_S);
    assert_eq!(DEFAULT_IDLE_LIMIT_S, 15 * 60);
    assert_eq!((session.started, session.last_activity), (100, 100));
}

#[test]
fn a_database_error_and_a_post_error_become_a_tool_error() {
    let db: ToolError = DbError::Busy.into();
    assert_eq!(db, ToolError::Db(DbError::Busy));
    let post: ToolError = PostError::AlreadyPosted.into();
    assert_eq!(post, ToolError::Post(PostError::AlreadyPosted));
    assert!(post.to_string().contains("posted"));
    assert!(db.to_string().contains("in use"));
    assert_eq!(ToolError::Other("x".to_string()).to_string(), "x");
}

#[test]
fn a_dto_goes_to_json_and_back() {
    let mail = OutgoingMailDto {
        to: vec!["a@example.test".to_string()],
        subject: "Invoice R-1".to_string(),
        body: "See the attachment.".to_string(),
        attachments: vec![AttachmentDto { name: "R-1.pdf".to_string(), mime: "application/pdf".to_string(), bytes: vec![1, 2, 3] }],
    };
    let back: OutgoingMailDto = serde_json::from_str(&serde_json::to_string(&mail).expect("written")).expect("read back");
    assert_eq!(back, mail);
    let doc = DocumentDto { kind: "invoice".to_string(), number: "R-1".to_string(), data: json!({ "total": 119_000 }) };
    let back: DocumentDto = serde_json::from_str(&serde_json::to_string(&doc).expect("written")).expect("read back");
    assert_eq!(back, doc);
}
