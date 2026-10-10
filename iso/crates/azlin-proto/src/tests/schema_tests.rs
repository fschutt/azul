//! The schema's tables and columns, read from iso/schema (REVIEW-AZCTL-2026-10 D11): the one list
//! of the tables `azctl db` shows, `schema apply`'s migrations are checked against, and the GUI's
//! Database page lists.

use crate::schema::tables;

const SAMPLE: &str = "-- a header comment
create table if not exists blocks (
  id integer primary key, name text unique not null,
  endpoint text not null,               -- public base URL
  k integer not null default 2, m integer not null default 1,
  backend text not null default 'local',  -- 'local' | 'remote-s3'
  sig text);                            -- a signature
create index if not exists blocks_name on blocks(name);
create table if not exists nodes (      -- the servers
  id integer primary key, block_id integer not null references blocks(id),
  slot integer not null,
  unique(block_id, slot));
create table if not exists block_keys (
  block_id integer not null, node_id integer not null,
  sealed_key text not null,             -- sealed to the node
  primary key (block_id, node_id));
";

#[test]
fn a_tables_columns_types_keys_defaults_and_comments_come_out_of_the_schema() {
    let t = tables(SAMPLE);
    let names: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        ["blocks", "nodes", "block_keys"],
        "indexes are not tables"
    );
    let blocks = &t[0];
    let cols: Vec<&str> = blocks.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["id", "name", "endpoint", "k", "m", "backend", "sig"]);
    let id = blocks.column("id").unwrap();
    assert!(id.primary_key && id.ty == "integer");
    let name = blocks.column("name").unwrap();
    assert!(name.not_null && !name.primary_key);
    assert_eq!(blocks.column("k").unwrap().default.as_deref(), Some("2"));
    assert_eq!(
        blocks.column("backend").unwrap().default.as_deref(),
        Some("'local'")
    );
    assert_eq!(
        blocks.column("endpoint").unwrap().comment.as_deref(),
        Some("public base URL")
    );
    assert_eq!(
        blocks.column("sig").unwrap().comment.as_deref(),
        Some("a signature")
    );
    assert_eq!(t[1].comment.as_deref(), Some("the servers"));
    let nodes: Vec<&str> = t[1].columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(nodes, ["id", "block_id", "slot"], "unique(..) is no column");
    let keys = &t[2];
    assert!(
        keys.column("block_id").unwrap().primary_key,
        "a table's primary key"
    );
    assert!(keys.column("node_id").unwrap().primary_key);
    assert!(!keys.column("sealed_key").unwrap().primary_key);
}

#[test]
fn the_real_schema_has_every_table_of_its_create_statements() {
    for sql in [
        include_str!("../../../../schema/control.sql"),
        include_str!("../../../../schema/tax.sql"),
    ] {
        let t = tables(sql);
        let creates = sql.matches("create table if not exists").count();
        assert_eq!(t.len(), creates);
        for table in &t {
            assert!(!table.columns.is_empty(), "{} has columns", table.name);
        }
    }
    let control = tables(include_str!("../../../../schema/control.sql"));
    for name in [
        "blocks",
        "nodes",
        "node_events",
        "drives",
        "lockdown_log",
        "webhook_events",
    ] {
        assert!(control.iter().any(|t| t.name == name), "{name}");
    }
    let nodes = control.iter().find(|t| t.name == "nodes").unwrap();
    assert!(nodes.column("public_url").is_some() && nodes.column("sig").is_some());
}
