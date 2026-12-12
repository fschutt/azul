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

## Normalised by the loader (the file stays as it came)

| What | Rule |
|---|---|
| `tenant_id` | AzERP is one company per database. Every `tenant_id` column, its index entry and its foreign key (to `tenant_settings(tenant_id)`, a column that does not exist) are dropped. 173 foreign keys go with them. |
| Money | The columns in `money_columns.json` are `INTEGER` in minor units. Every other `NUMERIC` or `DECIMAL(15,2)` column is `REAL`. |
| Column order | Columns are sorted by name, as the old generator did. |

## The golden list

`schema_columns.golden.json` is `pragma table_info` of every table of the database the old
generator made (`.spin/sqlite_db.db`, 178 tables, no rows), as `[name, type, not null, pk]`. The
registry tests compare the DDL with it. The list is the old schema before any edit above.
