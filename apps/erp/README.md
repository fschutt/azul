# AzERP

The ERP's first section on azul: **asset management**. Fixed assets with straight-line and declining-balance
depreciation (monthly pro rata, money in integer minor units), categories, locations, a maintenance log,
check-out and check-in, CSV import and export, reports. One window for a desktop and a phone.

The five record kinds are rows in the database of the device (`erp.db`), read after the sign-in. A change goes to the
database first and then to the record file, one JSON file per record under `erp/` in the data folder, until sync takes
over. The files of an older AzERP are moved into an empty database once (`erp/migrated-to-db.json` says what was moved);
they are never deleted. No server. The screens are
INTERPRETED from the ERP's view JSON (`ui.assets.json`, a corrected copy in `src/views`): the interpreter turns a
`table`, `form`, `detail` or `wizard` view into the DataTable's columns, the form's fields, the record's tabs and the
wizard's steps. The panels the JSON only names (the depreciation schedule, the overview) are built by hand.

## The window

The window is azul's widget family (`AppFrame`); the same code is the desktop's window and the phone's.

| Where | What it is |
|---|---|
| left, full height | the **Sidebar**: the modules and their pages (Register, Categories, Locations, Maintenance, Check-outs, Reports) with their counts. A phone keeps the 18 px rail and opens the page list as a drawer. |
| top | the tab **Ribbon**: *File* is the location (where you are, a way back), then *Home* (the page's commands and the selected record's), *Reports* and *View* (the Preview and the sidebar). A phone shows the commands as icons and scrolls the band sideways. |
| middle | the **table** of the page's records (azul's virtualised DataTable: a register of any size builds only the rows in view), or the record's page, or a form. |
| right (desktop) or under the table (phone) | the **Preview** of the selected record: its facts, the banner that matters (overdue check-out, service due), the details behind (?) buttons, *Open*. |
| foot | the **status line**: the count and the book value, what is being saved, the last notice. |

The selection and the Preview follow the row at the table's top edge while you scroll; a click, a tap or a key holds the
selection until you scroll on. Enter or a double click opens the record; on a phone a long press opens the record's action
sheet.

The text follows the system's text size: the table's rows, header and columns grow with it. Light and dark follow the
system.

## First start

An empty register is not a blank page: it says what is missing and offers the way out.

- **New asset**: the form.
- **Import CSV**: choose a file, map its columns, see what the import would do, import.
- **Load sample data**: a register to look around in (the same records `--sample` writes). It is shown only while the
  register is empty.

## Run

```sh
cargo run -p azlin-erp --release
cargo run -p azlin-erp --release -- --sample                 # the sample register
cargo run -p azlin-erp --release -- --data-dir /some/folder  # records, settings and exports live there
cargo run -p azlin-erp --release -- --screen reports --language de
cargo run -p azlin-erp --release -- assets.csv                # opens the import with a CSV file
```

`AZERP_TODAY=2026-10-03` fixes the day book values are for (scripts and pictures need the same numbers every run).

CSV exports (the register, one asset's schedule, a depreciation run) are written into the data folder
(`erp/exports/<name>.csv`) and the status line says where; on a phone they are handed to the share sheet when the
platform can share a file. A CSV the system hands to the app ("Open with AzERP" in a files app or a mail) opens the
import page with its preview, as the file the import dialog read does; a file over 64 MiB is refused with a sentence.

## Tests

```sh
cargo test -p azlin-erp --lib          # the unit tests: money, depreciation, CSV, the views, the window's arithmetic
```

The window is tested without a display: the family around the interpreted views is plain functions
(`nav`, `follow`, `metrics`) and the pages' DOM is asserted by the tests next to each module (`*_test.rs`).

The end-to-end scenarios are JSON files in `e2e/` (one per situation: first launch, the pages, the record and its
Preview, the top-edge selection, the forms and the wizard, dark, a tablet, the landscape phone, four phone sizes, text
sizes). They run in the engine's e2e runner against the real window, in the desktop QA build
(`scripts/ci/desktop_e2e_build.sh linux AzERP`, which links the engine's e2e executor):

```sh
AZ_E2E=apps/erp/e2e/erp_first_launch_desktop.json AZ_BACKEND=headless \
  AzERP-e2e-linux --data-dir "$(mktemp -d)" --language en
```

`scripts/azerp_e2e.py` drives the flows that need files (new asset, check-out, maintenance, delete, export, reports,
the depreciation run, restart and CSV import) over the debug server. `scripts/azerp_scenarios.py` generates the scenario
files.

## Not here yet

The ERP's other sections (sales, inventory, invoices, ...) are not in the window: the interpreter reads the asset views
only. The view types the asset file does not use (dashboard, kanban, calendar, inbox, search results) show a designed
"no screen yet" page. Whether the other sections come through a generic record layer or by hand is the owner's decision.

## Files

| | |
|---|---|
| `src/ui/` | the window: `frame` (the family), `sidebar`, `ribbon`, `location`, `preview`, `sheet`, `table`, `detail`, `form`, `panels`, `states`, `share` |
| `src/nav.rs`, `follow.rs`, `metrics.rs` | what the sidebar, the sheet and a phone's table are made of; the top-edge selection policy; the widths a phone's columns and the charts get (the table's height is the layout's: its rows are rendered into the box the layout gives it) |
| `src/views/` | the view-JSON interpreter and the asset views |
| `src/app.rs` | the state without a window: navigation, forms, what a change writes |
| `src/asset_db.rs` | the five kinds in the database: what a change writes, the first read (the old files moved in, the sample), the book read back |
| `src/store.rs`, `model.rs`, `money.rs`, `depreciation.rs`, `csv_io.rs`, `reports.rs` | the data tree and the records, money in minor units, schedules, CSV, totals |
| `resources/en.ftl`, `de.ftl` | the words, English and German |
| `e2e/` | the scenario files |
