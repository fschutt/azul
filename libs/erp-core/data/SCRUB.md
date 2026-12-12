# What was scrubbed and what was edited

The files in this folder come from the old ERP repository at commit `eb8a39b` (design section 9.2:
files, not history). Every file was scanned for the words of the PII scan (names, company
addresses, IBANs, VAT ids, tokens, local paths) before it was copied. The scan was clean.

## Scrubs

| File | What | Why |
|---|---|---|
| `schema.json` | `erp_name` `raylay-erp` is now `azerp` | The old name was a temporary working name. |

Not copied on purpose: `patch.json`, `oldcode/`, `json/plan/`, `boilerplate.md`, `templates/`, the
Spin and web files, `scripts/`, the git history.

## Edits at the root (the data is fixed, nothing is patched at run time)

| File | Edit | Why |
|---|---|---|
| `schema.json` | `fixed_assets`: `category` and `location` are now `category_id` and `location_id`, foreign keys to the new tables `asset_categories` and `asset_locations`; new columns `declining_rate_bp`, `custodian`, `maintenance_interval_months`, `notes`; the three ledger account ids are nullable; `status` defaults to `IN_USE`; `book_value` defaults to 0 | The five asset record kinds of AzERP are tables now (design section 8.1). The ledger accounts are assigned when depreciation posts. |
| `schema.json` | new tables `asset_categories`, `asset_locations`, `asset_checkouts` | Same. |
| `schema.json` | `maintenance_logs`: new columns `kind`, `performed_by` | Same. |
| `queries/*.json` | Every `?` is a named `:param` (434 statements). A name is the parameter the SQL reads, in the order it stands in the SQL, not in the order it was declared. | One way to bind: by name. The old files bound by position, and 11 statements declared their parameters in another order than the SQL used them. |
| `queries/*.json` | 5 template queries (`generic_get_by_id`, `generic_check_existence_by_id`, `generic_soft_delete_by_id`, `generic_hard_delete_by_id`, `ui_helper_get_list_for_select`) are marked `"template": true`. | They hold `${table}`. The registry generates `<table>__get`, `__exists`, `__soft_delete`, `__delete` and `__list` for every table instead. |
| `queries/*.json` | 27 stubs have `"generated": "insert"`, `"update"` or `"delete"` and no SQL. | Their SQL was empty or named columns the table does not have. The registry generates the statement from the table and keeps the old name. |
| `queries/*.json` | The second `system_list_audit_log_paginated` (in `admin.json`, `SELECT * ... ORDER BY id`) is removed. The one in `common.json` is kept and fixed: table `audit_logs`, a join to `users`, filters for user, dates, action and table. | One name, one statement. |
| `queries/*.json` | `filters` and `order_by` entries are added to the list statements (journal entries, supplier invoices, invoices, purchase orders, employees, tickets, documents, activities, products, users, stock levels, fixed assets and others). A filter the SQL never used is a filter spec now. | The caller never builds SQL text. The loader writes the predicates and checks the sort column against the list. |
| `queries/*.json` | 5 batch inserts and 12 transactions use `json_each(:array)` for their lists, with named SQL in every step. 3 queries that had `IN (?)` for a list read `IN (SELECT value FROM json_each(:list))`. | A `?` cannot hold a list. |
| `queries/*.json` | SQL the engine refused is fixed: `FOR UPDATE` removed (2), parentheses around the operands of `UNION ALL` removed (2), `warehouses.is_active`, `shipments.carrier_id`, `employees.department_id`, `employees.full_name`, `tenant_settings` key, `audit_logs` columns, two `brief` parameters that no SQL read, an `id` that was declared and never used. | The statements are meant to run. 433 of 433 prepare on the engine (`tests/registry_ddl.rs`). |
| `queries/*.json` | `ar_update_invoice_payment_status` sets `amount_due` and `status` from the new paid amount. `sales_update_invoice_payment_status` reads the sum of the allocations. Both do it inside one `UPDATE`. | `amount_due` and `status` read the old `amount_paid` and could not agree with the new one. |
| `queries/*.json` | The parameters `new_paid_amount` and `paid_amount_increment` have the type `MONEY` (a new type of a query parameter: an amount in minor units). | The loader types a NUMERIC parameter by the column of the same name. These two have none. |
| `queries/assets.json`, `queries/manufacturing.json` | The depreciation preview reads `status <> 'DISPOSED' AND book_value > residual_value`. The maintenance query reads `status <> 'DISPOSED'`. `assets_mark_asset_fully_depreciated` is removed. | The old statuses were `ACTIVE`, `DISPOSED`, `FULLY_DEPRECIATED`. The asset kinds say `IN_USE`, `IN_STORAGE`, `CHECKED_OUT`, `IN_REPAIR`, `DISPOSED`. Fully depreciated is a state of the books, not of the thing. |
| `sync_classes.json` (new) | Lists the append tables (`journal_lines`, `stock_movements`, `stock_movement_lots`, `audit_logs`, `payments_made`, `payments_received`) and the derived table (`stock_levels`). | Design section 7.3, rule 2. Every other table is `Rows`. |
| `immutable.json` (new) | The second wall of design section 8.1 (OI-14): a posted journal entry, its lines and the audit log. The loader turns it into 7 triggers. | The first wall is the posting function in Rust. Nothing here holds a value of a row. |

## Normalised by the loader (the file stays as it came)

| What | Rule |
|---|---|
| `tenant_id` | AzERP is one company per database. Every `tenant_id` column, its index entry and its foreign key (to `tenant_settings(tenant_id)`, a column that does not exist) are dropped. 173 foreign keys go with them. |
| Money | The columns in `money_columns.json` are `INTEGER` in minor units. Every other `NUMERIC` or `DECIMAL(15,2)` column is `REAL`. |
| Column order | Columns are sorted by name, as the old generator did. The primary key follows that order. |
| Foreign keys | A foreign key whose target table or column does not exist, or is not a single-column primary key or a unique column, is an error that names the table and the column. Nothing is dropped without a word. |
| Indices | Every declared index is created (285 entries). The name is `idx_<table>_<columns joined with _>`. |
| Module `products` | A module that lists columns only, with no tables, is ignored. |
| Sync class and audit | The class comes from `sync_classes.json`. A table is audited when it says `is_audited`. |

## The golden list

`schema_columns.golden.json` is `pragma table_info` of every table of the database the old
generator made (`.spin/sqlite_db.db`, 178 tables, no rows), as `[name, type, not null, pk]`. The
registry tests compare the DDL with it. The list is the old schema before any edit above. `tests/registry_load.rs` compares the registry with it: 178 tables, `tenant_id` dropped, money INTEGER, the other NUMERIC columns REAL. `fixed_assets` and `maintenance_logs` have more columns than the list, and 3 tables are new.
