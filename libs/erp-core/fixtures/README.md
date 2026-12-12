# Fixtures: the fake company Mustermann GmbH

Data only. Every file is a map `{ "<table>": [ { "<column>": <value>, ... }, ... ] }`: the form
`load_tables` takes and `dump_tables` gives, and the form of `tables` in a scene
(`ErpScene`, design section 11).

The company, its people, its streets, its e-mail addresses and its tax ids are invented. The
addresses are at `example.test`. The IBANs start with `DE00`: check digits 00 never pass the
checksum. The VAT id is `DE000000000`. No phone number is real. Nothing here comes from a real
company. The files are written by `scripts/azerp_fixtures.py`; do not edit them by hand.

## What is where

| File | Bytes | Tables | Rows | What it is |
|---|---|---|---|---|
| `empty_company.json` | 102,173 | 14 | 592 | A set-up company with no documents: settings, 6 roles with their permissions, the chart of accounts (40), 4 tax rates, the fiscal years 2025 (closed) and 2026 (open), payment terms, dunning levels, number sequences, the administrator. For first-run and empty states. |
| `mustermann.json` | 265,932 | 54 | 981 | The whole small company. It contains `empty_company.json` and adds what is listed below. |
| `scenario_bad_drafts.json` | 5,417 | 2 | 12 | Four DRAFT entries that must not post: debit 1,000.00 against credit 900.00; a line with a debit and a credit; a negative amount; a line on the inactive account 9999. New rows only: load it on top of `mustermann.json`. |
| `scenario_valid_drafts.json` | 3,985 | 2 | 9 | Three balanced DRAFT entries (100.00, 200.00, 300.00). New rows only, for the numbering tests. |

`permission_keys.json` is not a table map. It is the list of the 240 permission keys that the
roles are made from (`{"keys": [...]}`), the input of the script. It is the union of the
permissions of `data/ui/api_index.json`: the 224 keys of the old API files and the 16 `sales:`
keys that the app derives, where those files have none. The script stops when the list and the
index differ; `--keys-from-index` writes the list again.

The first run of the app has no fixture: its database is empty, and the set-up creates the
administrator, the roles and the seed data.

## What `mustermann.json` holds

"Today" is 2026-10-03 (`AZERP_TODAY`). The fiscal year 2025 is CLOSED, 2026 is OPEN.

| Part | Content |
|---|---|
| People | 3 users, all with `password_hash = "unset"` (a scene carries no hash): Erika Musterfrau (`administrator`), Max Mustermann (`accountant`), Vera Beispiel (`viewer`). 2 employees. |
| Roles | `administrator`, `accountant`, `sales`, `purchasing`, `warehouse`, `viewer`; 498 role permissions over the 240 permission keys of the index. The administrator has every key; the other roles follow the seed rule of the app (`seed_permissions` in `azul-erp/src/auth.rs`): the viewer reads, the accountant has accounting, receivables, payables, banking, assets and billing, and so on. |
| Chart of accounts | 40 accounts in the style of the SKR03: 0200 to 9999. 9999 is inactive. |
| Customers, suppliers | 8 customers with an address and a contact each, 5 suppliers with an address and a made-up IBAN. |
| Stock | 12 products (9 goods in stock, 3 services) in 2 warehouses. 34 stock movements; the 15 stock levels are their sums. |
| Sales | 2 quotes (one ACCEPTED, one SENT), 6 sales orders (5 invoiced, 1 CONFIRMED and committed), 10 invoices, 2 credit notes, 3 payments. |
| The invoices | `RE-2026-0001` and `-0002` PAID; `-0003` CREDITED in full by `GS-2026-0001`; `-0004`, `-0005`, `-0006` and `-0007` unpaid and overdue by 100, 70, 40 and 10 days; `-0008` partly paid (500.00); `-0009` posted and not due; the tenth is a DRAFT (`DRAFT-0010`, no number used). `GS-2026-0002` (190.00) is posted and not applied. |
| Purchasing | 4 purchase orders (BILLED, PARTIALLY_RECEIVED with 4 of 10 received, SENT, DRAFT), 2 goods receipts, 3 supplier invoices (PAID, APPROVED, AWAITING_APPROVAL), 1 payment. |
| Assets | The 12 assets of the AzERP sample (`A-0001` to `A-0012`) with 5 categories, 3 locations, 5 maintenance entries and 3 check-outs (two open, one of them overdue). The depreciation run of 2025 is posted. `A-0012` was sold on 2025-06-30. |
| Ledger | 24 posted entries (`JE-2025-0001` to `-0006`, `JE-2026-0001` to `-0018`), 78 lines, one audit row each. Opening balances, three asset purchases of 2025, the sale of the van, the depreciation run 2025, one asset purchase of 2026, the invoices, the credit notes, the payments and two supplier invoices. 2026 is not depreciated yet. |
| Bank | 1 bank account, 15 transactions: 4 reconciled against an entry, 11 not. |

## Rules of the files

- Every column of a row is written (the names sorted, NULL as `null`), and the rows are ordered by
  primary key: `dump_tables(load_tables(file))` is the file.
- Money is an integer in minor units. Every other number column is a JSON float (`19.0`). A flag
  is 0 or 1. A date is ISO text. There is no `tenant_id`.
- A timestamp with a default is written out, so no two loads differ.
- The ids are words (`inv-04`, `acc-1200`, `je-pay-01`), so a test names the row it means.
- Each posted entry balances (G1), the trial balance is zero (G2), the stock levels equal the sum
  of the movements (G3). The receivables, the payables, the accumulated depreciation and the cost
  accounts agree with the documents and with the asset records. `scripts/azerp_fixtures.py
  --verify` tests all of it on a SQLite database made from the same schema.

## Who reads the files

- `tests/rules_fixtures.rs` checks the files themselves: the shape, the invented data, and the global
  invariants. `tests/rules_db.rs` loads them into the database and dumps them back, and tries the
  posted-entry lock and the period lock there.
- `scripts/azerp_scenarios.py` cuts scenes out of them: `scripts/site_screens/states/erp-*.json`
  and the `setup.app_state` of the e2e scenarios `examples/azul-erp/e2e/erp_*.json`.
  `tests/rules_scenes.rs` checks that every scene decodes and holds rows of these files only.
- The rules of the ledger and of the documents (design section 10.1) run on `mustermann.json` and
  on the overlays in `azul-erp-glue/tests/rules_*.rs`, as the lanes build the functions.

## Changing a fixture

```text
python3 scripts/azerp_fixtures.py --verify          # write the files and test the books
python3 scripts/azerp_fixtures.py --check           # fail when a file is not what the script writes
```

The script reads the schema from `data/schema.json` and the money columns from
`data/money_columns.json` of this crate, and the permission keys from `permission_keys.json` next
to the fixtures. `--schema FILE` names another schema; `--erp-json DIR` reads the keys from the
`api/` folder of the old ERP instead. The depreciation of the
assets is the schedule of `azul-erp/src/depreciation.rs`, ported to the script.

## Size, small now and full later

This is the small version: enough for the sidebar, the login, the assets pages and the first
rule tests. The full version (a bank statement with matched lines, a requisition, a dunning run,
payroll rows) is added to the same script when lane L3a needs it. A scene embeds the tables it
shows, so the files stay under 300 KB.
