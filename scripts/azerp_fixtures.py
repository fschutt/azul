#!/usr/bin/env python3
"""Writes AzERP's fixtures: the fake company Mustermann GmbH as JSON tables.

    python3 scripts/azerp_fixtures.py [--check] [--verify] [--schema FILE] [--erp-json DIR] [--out DIR]

The files land in `fixtures/` of the azul-erp-core crate (found by its package name, so the move of the crate to libs/ does not
break the script). Each file is a map `{ "<table>": [ { "<column>": <value>, ... }, ... ] }`: the form `load_tables` takes and
`dump_tables` gives, and the form of the `tables` of a scene (design section 11). It is the database row for row:

  * EVERY column of a row is written, the names sorted, NULL as null. The rows of a table are ordered by its primary key.
    So `dump_tables(load_tables(file))` is the file.
  * money is an integer in minor units, every other number column is a JSON float (19.0), a flag is 0 or 1, a date is ISO text.
  * there is no `tenant_id`: one company per database.
  * a timestamp with a default is written out, so no two loads differ.

The company is invented. Names, streets, e-mail addresses (example.test), tax ids and IBANs are obviously fake; the IBANs have
the check digits 00, which never pass the checksum, and the VAT id is DE000000000. "Today" of the fixtures is 2026-10-03
(AZERP_TODAY). The fiscal year 2025 is CLOSED, 2026 is OPEN.

  fixtures/empty_company.json   roles, permissions, chart of accounts, tax rates, fiscal years, settings; no documents
  fixtures/mustermann.json      the whole small company: users, customers, suppliers, products with stock, quotes, orders,
                                invoices, credit notes, payments, purchase orders, receipts, supplier invoices, 12 fixed
                                assets with their records, the ledger and a bank account
  fixtures/scenario_*.json      small overlays that a single test loads on top of mustermann (new rows only)

The schema is the crate's `data/schema.json` (or `--schema`). The permission keys are the list in `fixtures/permission_keys.json`,
which must be the permissions of the app's index `data/ui/api_index.json` (the script stops when it is not; `--keys-from-index` writes
the list from the index again; `--erp-json DIR`, the folder of the old ERP with `api/`, reads the keys of the old API files alone). The money columns are `data/money_columns.json` when it exists, else the
columns named like money. `--verify` loads the files into a SQLite database made from the same schema (foreign keys, unique
and not-null checks) and tests the books: every posted entry balances (G1), the trial balance is zero (G2), the stock levels
equal the sum of the movements (G3), the invoices, the receivables, the accumulated depreciation and the assets agree.
`--check` fails when a file on disk is not what this script writes.
"""
import argparse
import datetime
import glob
import json
import os
import pathlib
import re
import sqlite3
import sys
from decimal import ROUND_HALF_UP, Decimal

ROOT = pathlib.Path(__file__).resolve().parent.parent
TODAY = datetime.date(2026, 10, 3)
FIXED_AT = "2026-01-01 08:00:00"
PERMISSION = re.compile(r"^[a-z_]+(:[a-z_]+){2}$")
SCHEMA = None


# ---------------------------------------------------------------- where things are

def crate_dir(stem):
    """The folder of the crate `azul-<stem>` (or `azlin-<stem>` after the restructure), wherever it lives."""
    for base in ("examples", "libs", "apps"):
        for cargo in sorted(glob.glob(str(ROOT / base / "*" / "Cargo.toml"))):
            text = open(cargo, encoding="utf-8").read()
            if re.search(r'^name\s*=\s*"az(?:ul|lin)-%s"' % re.escape(stem), text, re.M):
                return pathlib.Path(cargo).parent
    sys.exit("azerp_fixtures.py: no crate named azul-%s or azlin-%s" % (stem, stem))


# ---------------------------------------------------------------- the schema

# The columns of a NUMERIC type that hold money (minor units) when no data/money_columns.json says which.
MONEY_NAMES = {
    "total_amount", "amount", "unit_price", "subtotal", "total_tax", "line_total", "amount_base_currency", "allocated_amount",
    "discount_amount", "opening_balance", "amount_paid", "closing_balance", "debit", "credit", "acquisition_cost", "residual_value",
    "accumulated_depreciation", "book_value", "disposal_amount", "depreciation_amount", "current_balance", "budgeted_amount", "fee",
    "fee_applied", "amount_to_pay", "total_outstanding", "credit_limit", "total_revenue", "shipping_cost", "amount_due", "value",
    "minimum_order_value", "discount_amount_applied", "applied_amount", "expected_value", "sale_price", "purchase_price",
    "variance_value", "salary_per_year", "hourly_rate", "gross_pay", "net_pay", "budget_cost", "cost", "price",
    "channel_specific_price",
}


class Col:
    def __init__(self, name, kind, not_null, default, unique, pk, fk):
        self.name, self.kind, self.not_null, self.default = name, kind, not_null or pk, default
        self.unique, self.pk, self.fk = unique, pk, fk


class Tab:
    def __init__(self, name, cols):
        self.name, self.cols = name, cols
        self.pk = sorted(c.name for c in cols.values() if c.pk)


class Schema:
    def __init__(self, path, money_path=None):
        raw = json.load(open(path, encoding="utf-8"))
        tables = {}
        for module in raw["modules"].values():
            for name, tv in module.get("tables", {}).items():
                tables[name] = json.loads(json.dumps(tv["columns"]))
        self.normalise(tables)
        self.money = None
        if money_path and os.path.exists(money_path):
            self.money = set(json.load(open(money_path, encoding="utf-8"))["columns"])
        self.tabs = {}
        for name, cols in tables.items():
            made = {}
            for cn, cv in cols.items():
                made[cn] = Col(cn, self.kind(name, cn, cv), bool(cv.get("not_null")), self.default(cv), bool(cv.get("unique")),
                               bool(cv.get("pk")), cv.get("fk"))
            self.tabs[name] = Tab(name, made)

    @staticmethod
    def normalise(tables):
        """The edits lane L1 makes to the old schema: no tenant_id, and the asset records of design section 8.1. Each edit
        is skipped when the schema has it already (the crate's own data/schema.json is normalised)."""
        for cols in tables.values():
            cols.pop("tenant_id", None)
        for cols in tables.values():
            for cv in cols.values():
                if cv.get("fk", "").startswith("tenant_settings("):
                    cv.pop("fk")
        ts = {"type": "TEXT", "not_null": True, "default": "CURRENT_TIMESTAMP"}
        if "asset_categories" not in tables:
            tables["asset_categories"] = {
                "id": {"type": "TEXT", "pk": True}, "name": {"type": "TEXT", "not_null": True},
                "useful_life_years": {"type": "INTEGER", "not_null": True, "default": 0},
                "depreciation_method": {"type": "TEXT", "not_null": True, "default": "'STRAIGHT_LINE'"},
                "notes": {"type": "TEXT"}, "created_at": dict(ts), "updated_at": dict(ts)}
            tables["asset_locations"] = {
                "id": {"type": "TEXT", "pk": True}, "name": {"type": "TEXT", "not_null": True},
                "address": {"type": "TEXT"}, "notes": {"type": "TEXT"}, "created_at": dict(ts), "updated_at": dict(ts)}
            tables["asset_checkouts"] = {
                "id": {"type": "TEXT", "pk": True}, "asset_id": {"type": "TEXT", "not_null": True, "fk": "fixed_assets(id)"},
                "custodian": {"type": "TEXT", "not_null": True}, "checked_out": {"type": "TEXT", "not_null": True},
                "due_date": {"type": "TEXT"}, "checked_in": {"type": "TEXT"}, "note": {"type": "TEXT"},
                "created_at": dict(ts), "updated_at": dict(ts)}
            fa = tables["fixed_assets"]
            fa["category_id"] = {"type": "TEXT", "fk": "asset_categories(id)"}
            fa["location_id"] = {"type": "TEXT", "fk": "asset_locations(id)"}
            fa.pop("category", None)
            fa.pop("location", None)
            fa["declining_rate_bp"] = {"type": "INTEGER", "not_null": True, "default": 0}
            fa["custodian"] = {"type": "TEXT"}
            fa["maintenance_interval_months"] = {"type": "INTEGER", "not_null": True, "default": 0}
            fa["notes"] = {"type": "TEXT"}
            for key in ("asset_account_id", "accumulated_depreciation_account_id", "depreciation_account_id"):
                fa[key].pop("not_null", None)
            fa["status"]["default"] = "'IN_USE'"
            ml = tables["maintenance_logs"]
            ml["kind"] = {"type": "TEXT", "not_null": True, "default": "'SERVICE'"}
            ml["performed_by"] = {"type": "TEXT"}

    def kind(self, table, column, cv):
        t = cv["type"].upper()
        if t == "TEXT":
            return "text"
        if t == "INTEGER":
            return "int"
        if self.money is not None:
            return "money" if "%s.%s" % (table, column) in self.money else "real"
        return "money" if column in MONEY_NAMES else "real"

    @staticmethod
    def default(cv):
        if "default" not in cv or cv["default"] is None:
            return None
        d = cv["default"]
        if isinstance(d, str) and len(d) >= 2 and d[0] == "'" and d[-1] == "'":
            return d[1:-1]
        return d


# ---------------------------------------------------------------- the rows

def half_up(value):
    """A Decimal or a number rounded half away from zero to an integer (the rounding of money in AzERP)."""
    d = Decimal(value)
    return int(d.quantize(Decimal(1), rounding=ROUND_HALF_UP)) if d >= 0 else -int((-d).quantize(Decimal(1), rounding=ROUND_HALF_UP))


def eur(text):
    """'1596.64' as 159664 minor units."""
    return half_up(Decimal(text) * 100)


class Fixture:
    """The rows of one file, completed from the schema."""

    def __init__(self, schema):
        self.schema = schema
        self.rows = {}
        self.stamp = FIXED_AT

    def at(self, date, time="09:00:00"):
        self.stamp = "%s %s" % (date, time)

    def add(self, table, **values):
        tab = self.schema.tabs[table]
        unknown = set(values) - set(tab.cols)
        if unknown:
            raise SystemExit("%s has no column %s" % (table, ", ".join(sorted(unknown))))
        row = {}
        for name in sorted(tab.cols):
            col = tab.cols[name]
            if name in values:
                value = values[name]
            elif col.default == "CURRENT_TIMESTAMP":
                value = self.stamp
            elif col.default is not None:
                value = col.default
            elif not col.not_null:
                value = None
            else:
                raise SystemExit("%s: the column %s has no value and no default" % (table, name))
            row[name] = self.coerce(table, col, value)
        self.rows.setdefault(table, []).append(row)
        return row

    @staticmethod
    def coerce(table, col, value):
        where = "%s.%s" % (table, col.name)
        if value is None:
            if col.not_null:
                raise SystemExit("%s is NOT NULL" % where)
            return None
        if col.kind == "text":
            if not isinstance(value, str):
                raise SystemExit("%s is text, not %r" % (where, value))
            return value
        if isinstance(value, bool):
            value = int(value)
        if col.kind in ("int", "money"):
            if isinstance(value, float) and value != int(value):
                raise SystemExit("%s is an integer, not %r" % (where, value))
            if not isinstance(value, (int, float)):
                raise SystemExit("%s is an integer, not %r" % (where, value))
            return int(value)
        if not isinstance(value, (int, float)):
            raise SystemExit("%s is a number, not %r" % (where, value))
        return float(value)

    def ordered(self):
        """The tables sorted by name, the rows by primary key."""
        out = {}
        for table in sorted(self.rows):
            tab = self.schema.tabs[table]
            out[table] = sorted(self.rows[table], key=lambda r: tuple(r[c] for c in tab.pk))
        return out

    def count(self, table):
        return len(self.rows.get(table, []))


def render(tables):
    """One row per line: a file a person can read and a diff can follow."""
    parts = []
    for table, rows in tables.items():
        lines = ",\n".join("    " + json.dumps(row, ensure_ascii=False, separators=(", ", ": ")) for row in rows)
        parts.append("  %s: [\n%s\n  ]" % (json.dumps(table), lines))
    return "{\n" + ",\n".join(parts) + "\n}\n"


# ---------------------------------------------------------------- depreciation (the schedule of azul-erp/src/depreciation.rs)

FULL_RATE_BP = 10_000


def div_round(num, den):
    """Integer division rounded half away from zero."""
    sign = -1 if (num < 0) != (den < 0) else 1
    n, d = abs(num), abs(den)
    return sign * ((2 * n + d) // (2 * d))


def months_from(start, end):
    months = (end.year - start.year) * 12 + end.month - start.month + 1
    return max(months, 0)


def schedule(cost, residual, life_years, method, rate_bp, start, end=None):
    """The rows (year, months, depreciation, accumulated, closing) of the schedule, as the app computes it."""
    depreciable = cost - residual
    if depreciable <= 0:
        return []
    stop = months_from(start, end) if end else None
    if stop == 0:
        return []
    if life_years == 0:
        return [(start.year, 12 - start.month + 1, depreciable, depreciable, residual)]
    total = life_years * 12
    rows, remaining, elapsed, book, acc, year, first = [], total, 0, cost, 0, start.year, start.month
    while remaining > 0:
        months = min(12 - first + 1, remaining)
        if stop is not None:
            if elapsed >= stop:
                break
            months = min(months, stop - elapsed)
        left = book - residual
        if months == remaining:
            dep = left
        else:
            if method == "STRAIGHT_LINE":
                straight = div_round(depreciable * months, total)
                amount = straight
            else:
                straight = div_round(left * months, remaining)
                declining = div_round(book * rate_bp * months, 12 * FULL_RATE_BP)
                amount = max(declining, straight)
            dep = min(max(amount, 0), max(left, 0))
        book -= dep
        acc += dep
        rows.append((year, months, dep, acc, book))
        elapsed += months
        remaining -= months
        if stop is not None and elapsed >= stop:
            break
        year += 1
        first = 1
    return rows


# ---------------------------------------------------------------- the permission keys

def permission_keys(erp_json):
    """The permission keys: the old ERP's API files when `--erp-json` names them, else the list that sits next to the fixtures."""
    if erp_json:
        keys = set()
        for path in sorted(glob.glob(str(pathlib.Path(erp_json) / "api" / "*.json"))):
            walk(json.load(open(path, encoding="utf-8")), keys)
        if not keys:
            sys.exit("azerp_fixtures.py: %s/api has no permission keys" % erp_json)
        return sorted(keys)
    listed = crate_dir("erp-core") / "fixtures" / "permission_keys.json"
    if not listed.exists():
        sys.exit("azerp_fixtures.py: %s does not exist; give --erp-json or --keys-from-index" % listed)
    keys = sorted(json.load(open(listed, encoding="utf-8"))["keys"])
    held = index_keys()
    if keys != held:
        sys.exit("azerp_fixtures.py: %s is not the permissions of data/ui/api_index.json (%d keys listed, %d in the index; missing %s, extra %s); "
                 "run --keys-from-index" % (listed, len(keys), len(held), sorted(set(held) - set(keys))[:5], sorted(set(keys) - set(held))[:5]))
    return keys


def index_keys():
    """The permission keys of the app's index (`data/ui/api_index.json`, one entry for each endpoint): the keys of the old ERP's API files and
    the ones the app derives where those files have none (the entries with `"derived": true`)."""
    path = crate_dir("erp-core") / "data" / "ui" / "api_index.json"
    found = set()
    for entry in json.load(open(path, encoding="utf-8")).values():
        found.update(p for p in entry.get("permissions", []) if isinstance(p, str))
    return sorted(found)


def walk(node, keys):
    if isinstance(node, dict):
        security = node.get("security")
        if isinstance(security, dict) and isinstance(security.get("required_permissions"), list):
            keys.update(p for p in security["required_permissions"] if isinstance(p, str) and PERMISSION.match(p))
        for value in node.values():
            walk(value, keys)
    elif isinstance(node, list):
        for value in node:
            walk(value, keys)


def role_keys(role, keys):
    """The permission keys a seeded role holds. The rule is the one of the app (`seed_permissions` in azul-erp's auth.rs): the viewer reads,
    each other role has the modules of its work, every role has the `self:` keys of its own account, the administrator has every key."""
    def module(k):
        return k.split(":")[0]

    def reads(k):
        return k.endswith(":read") or k.endswith(":read_own")
    full = {
        "accountant": {"accounting", "ar", "ap", "banking", "assets", "billing"},
        "sales": {"sales", "crm", "returns", "ecommerce"},
        "purchasing": {"procurement", "ap", "inventory"},
        "warehouse": {"inventory", "logistics", "returns"},
    }
    if role == "administrator":
        return list(keys)
    if role == "viewer":
        return [k for k in keys if reads(k) or module(k) == "self"]
    read_only = {"sales": {"ar"}}.get(role, set())
    return [k for k in keys if module(k) in full[role] or module(k) == "self" or (module(k) in read_only and reads(k))]


# ---------------------------------------------------------------- the company

COMPANY = {"name": "Mustermann GmbH", "street": "Musterstraße 1", "postal": "12345", "city": "Musterstadt", "country": "DE",
           "vat": "DE000000000", "tax": "00/000/00000"}

# (number, name, type, category, report mapping, active)
CHART = [
    ("0200", "Technical equipment and machinery", "ASSET", "FIXED_ASSET", "BS_FIXED_ASSETS", 1),
    ("0320", "Vehicles", "ASSET", "FIXED_ASSET", "BS_FIXED_ASSETS", 1),
    ("0420", "Office equipment", "ASSET", "FIXED_ASSET", "BS_FIXED_ASSETS", 1),
    ("0490", "Accumulated depreciation of equipment", "ASSET", "FIXED_ASSET", "BS_FIXED_ASSETS", 1),
    ("0630", "Bank loans", "LIABILITY", "LONG_TERM_LIABILITY", "BS_LONG_TERM_LIABILITIES", 1),
    ("0800", "Subscribed capital", "EQUITY", "EQUITY", "BS_EQUITY", 1),
    ("0860", "Retained earnings brought forward", "EQUITY", "EQUITY", "BS_EQUITY", 1),
    ("1000", "Cash", "ASSET", "CURRENT_ASSET", "BS_CASH", 1),
    ("1200", "Bank", "ASSET", "CURRENT_ASSET", "BS_CASH", 1),
    ("1400", "Trade receivables", "ASSET", "CURRENT_ASSET", "BS_CURRENT_ASSETS", 1),
    ("1571", "Input VAT 7%", "ASSET", "CURRENT_ASSET", "BS_CURRENT_ASSETS", 1),
    ("1576", "Input VAT 19%", "ASSET", "CURRENT_ASSET", "BS_CURRENT_ASSETS", 1),
    ("1600", "Trade payables", "LIABILITY", "CURRENT_LIABILITY", "BS_CURRENT_LIABILITIES", 1),
    ("1700", "Other liabilities", "LIABILITY", "CURRENT_LIABILITY", "BS_CURRENT_LIABILITIES", 1),
    ("1740", "Payroll liabilities", "LIABILITY", "CURRENT_LIABILITY", "BS_CURRENT_LIABILITIES", 1),
    ("1770", "Output VAT 7%", "LIABILITY", "CURRENT_LIABILITY", "BS_CURRENT_LIABILITIES", 1),
    ("1776", "Output VAT 19%", "LIABILITY", "CURRENT_LIABILITY", "BS_CURRENT_LIABILITIES", 1),
    ("1790", "VAT settlement", "LIABILITY", "CURRENT_LIABILITY", "BS_CURRENT_LIABILITIES", 1),
    ("3300", "Goods purchased, 7% VAT", "EXPENSE", "COGS", "PL_COGS", 1),
    ("3400", "Goods purchased, 19% VAT", "EXPENSE", "COGS", "PL_COGS", 1),
    ("3980", "Merchandise inventory", "ASSET", "INVENTORY", "BS_INVENTORY", 1),
    ("4120", "Salaries", "EXPENSE", "PERSONNEL", "PL_PERSONNEL", 1),
    ("4130", "Social security contributions", "EXPENSE", "PERSONNEL", "PL_PERSONNEL", 1),
    ("4210", "Rent", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4240", "Utilities", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4360", "Insurance", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4530", "Vehicle running costs", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4600", "Advertising", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4806", "Software and IT services", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4830", "Depreciation of fixed assets", "EXPENSE", "DEPRECIATION", "PL_DEPRECIATION", 1),
    ("4855", "Book value of assets disposed", "EXPENSE", "OTHER", "PL_OTHER_EXPENSE", 1),
    ("4910", "Postage", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4920", "Telephone", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4930", "Office supplies", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4950", "Legal and consulting fees", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("4970", "Bank charges", "EXPENSE", "OPERATING", "PL_OPERATING", 1),
    ("8300", "Revenue, 7% VAT", "REVENUE", "SALES", "PL_REVENUE", 1),
    ("8400", "Revenue, 19% VAT", "REVENUE", "SALES", "PL_REVENUE", 1),
    ("8820", "Gains from the disposal of fixed assets", "REVENUE", "OTHER", "PL_OTHER_INCOME", 1),
    ("9999", "Legacy account (closed)", "EXPENSE", "OTHER", "PL_OTHER_EXPENSE", 0),
]

# (key, customer number, name, street, postal, city, country, contact first, contact last)
CUSTOMERS = [
    ("01", "K-1001", "Beispiel AG", "Beispielallee 10", "23456", "Beispielstadt", "DE", "Anna", "Beispiel"),
    ("02", "K-1002", "Muster & Söhne KG", "Hauptstraße 5", "34567", "Musterdorf", "DE", "Bernd", "Muster"),
    ("03", "K-1003", "Testkunde GmbH", "Testweg 3", "45678", "Teststadt", "DE", "Clara", "Test"),
    ("04", "K-1004", "Probe Handels GmbH", "Probeplatz 7", "56789", "Probehausen", "DE", "Dieter", "Probe"),
    ("05", "K-1005", "Demo Bau GmbH", "Demostraße 22", "67890", "Demoburg", "DE", "Eva", "Demo"),
    ("06", "K-1006", "Fiktiv Software AG", "Fiktivring 8", "78901", "Fiktivstadt", "DE", "Fabian", "Fiktiv"),
    ("07", "K-1007", "Platzhalter OHG", "Platzhaltergasse 2", "89012", "Platzhausen", "DE", "Gerda", "Platzhalter"),
    ("08", "K-1008", "Example Trading Ltd", "1 Example Street", "EX1 1AA", "Exampleton", "GB", "Harry", "Example"),
]

# (key, supplier number, name, street, postal, city)
SUPPLIERS = [
    ("01", "L-2001", "Lieferant Eins GmbH", "Lieferweg 1", "11111", "Lieferstadt"),
    ("02", "L-2002", "Mustermaterial AG", "Materialstraße 9", "22222", "Materialburg"),
    ("03", "L-2003", "Papier und Toner Beispiel GmbH", "Tonerallee 4", "33333", "Papierhausen"),
    ("04", "L-2004", "Fiktive Logistik GmbH", "Logistikring 12", "44444", "Fiktivhafen"),
    ("05", "L-2005", "Testteile OHG", "Teilegasse 6", "55555", "Testteilingen"),
]

# (key, sku, name, type, tracked, sale price, purchase price, VAT rate, unit)
PRODUCTS = [
    ("01", "WID-100", "Standard widget", "GOODS", 1, "25.00", "12.00", 19, "Stk"),
    ("02", "WID-200", "Premium widget", "GOODS", 1, "48.00", "24.50", 19, "Stk"),
    ("03", "BRK-010", "Mounting bracket", "GOODS", 1, "9.50", "4.20", 19, "Stk"),
    ("04", "CBL-020", "Cable set, 2 m", "GOODS", 1, "14.90", "6.80", 19, "Stk"),
    ("05", "CTL-300", "Control unit", "GOODS", 1, "189.00", "96.00", 19, "Stk"),
    ("06", "SNS-310", "Sensor module", "GOODS", 1, "64.00", "31.00", 19, "Stk"),
    ("07", "PKG-001", "Packaging box (10 pieces)", "GOODS", 1, "18.00", "8.50", 19, "Pck"),
    ("08", "KIT-400", "Service kit", "GOODS", 1, "79.00", "39.00", 19, "Stk"),
    ("09", "MAN-500", "Printed manual", "GOODS", 1, "12.00", "4.00", 7, "Stk"),
    ("10", "SRV-INS", "Installation (hour)", "SERVICE", 0, "85.00", "0.00", 19, "h"),
    ("11", "SRV-CON", "Consulting (hour)", "SERVICE", 0, "120.00", "0.00", 19, "h"),
    ("12", "SRV-MNT", "Maintenance contract (month)", "SERVICE", 0, "150.00", "0.00", 19, "Mon"),
]

# the asset records of the AzERP sample (examples/azul-erp/src/sample.rs), relative to 2026
ASSET_CATEGORIES = [("it", "IT equipment", 3, "STRAIGHT_LINE"), ("furniture", "Office furniture", 13, "STRAIGHT_LINE"),
                    ("vehicles", "Vehicles", 6, "DECLINING_BALANCE"), ("machinery", "Machinery", 10, "DECLINING_BALANCE"),
                    ("lowvalue", "Low-value assets", 0, "STRAIGHT_LINE")]
ASSET_LOCATIONS = [("munich", "Head office, Munich", "Musterstraße 1, 12345 Musterstadt"),
                   ("warehouse", "Warehouse, Augsburg", "Lagerstraße 4, 12346 Musterstadt"),
                   ("berlin", "Branch office, Berlin", "Beispielallee 100, 23457 Beispielstadt")]
# (number, name, category, location, years ago, month, day, cost, life, method, rate bp, serial, service months, account)
ASSETS = [
    ("A-0001", "ThinkPad X1 Carbon", 0, 0, 1, 1, 15, 159_664, 3, "STRAIGHT_LINE", 0, "PF-2XK91", 0, "0420"),
    ("A-0002", "Dell UltraSharp 27 monitor", 0, 0, 1, 2, 1, 34_900, 3, "STRAIGHT_LINE", 0, "CN-0F8K2", 0, "0420"),
    ("A-0003", "HP LaserJet M507", 0, 0, 2, 5, 12, 89_900, 3, "STRAIGHT_LINE", 0, "VNB3K21907", 12, "0420"),
    ("A-0004", "Synology NAS DS923+", 0, 0, 2, 9, 1, 119_000, 5, "STRAIGHT_LINE", 0, "2260PDN8", 0, "0420"),
    ("A-0005", "Standing desk, oak", 1, 0, 3, 3, 1, 129_000, 13, "STRAIGHT_LINE", 0, "", 0, "0420"),
    ("A-0006", "Conference table", 1, 2, 4, 6, 15, 245_000, 13, "STRAIGHT_LINE", 0, "", 0, "0420"),
    ("A-0007", "VW Crafter van", 2, 1, 2, 4, 1, 4_290_000, 6, "DECLINING_BALANCE", 2500, "WV1ZZZSYZN9012345", 12, "0320"),
    ("A-0008", "Forklift Linde E20", 3, 1, 3, 7, 1, 2_850_000, 10, "DECLINING_BALANCE", 0, "H2X386R01234", 6, "0200"),
    ("A-0009", "Pallet racking", 3, 1, 5, 1, 10, 1_240_000, 10, "STRAIGHT_LINE", 0, "", 0, "0200"),
    ("A-0010", "iPhone 15", 4, 2, 0, 1, 1, 79_900, 0, "STRAIGHT_LINE", 0, "F2LXK0Q1PQ", 0, "0420"),
    ("A-0011", "Office chair", 4, 0, 1, 11, 20, 64_900, 0, "STRAIGHT_LINE", 0, "", 0, "0420"),
    ("A-0012", "VW Caddy van", 2, 1, 7, 3, 1, 2_390_000, 6, "DECLINING_BALANCE", 2500, "WV2ZZZ2KZHX054321", 12, "0320"),
]
# (asset index, days ago, kind, description, cost, by)
MAINTENANCE = [
    (2, 200, "SERVICE", "Toner and fuser replaced", 18_900, "Service desk"),
    (6, 300, "INSPECTION", "Main inspection (TUV)", 14_900, "DEKRA"),
    (7, 100, "SERVICE", "Battery and brakes checked", 32_000, "Linde Service"),
    (7, 30, "REPAIR", "Hydraulic hose replaced", 54_050, "Linde Service"),
    (8, 400, "INSPECTION", "Racking inspection (DIN EN 15635)", 0, "Safety officer"),
]
# (asset index, custodian, out days ago, due days from today, returned days ago)
CHECKOUTS = [(0, "Ida Musterfrau", 40, -10, None), (1, "Jonas Mustermann", 5, 25, None), (2, "Karla Probe", 120, -90, 95)]

# (key, customer key, issue date, term key, [(sku, quantity)], order key or None, final status)
INVOICES = [
    ("01", "01", "2026-02-10", "14", [("WID-100", 10), ("BRK-010", 10), ("SRV-INS", 2)], "01", "PAID"),
    ("02", "02", "2026-03-15", "14", [("CTL-300", 2), ("SNS-310", 4), ("SRV-INS", 4)], "02", "PAID"),
    ("03", "03", "2026-04-20", "14", [("WID-200", 8), ("CBL-020", 8)], "03", "CREDITED"),
    ("04", "04", "2026-06-11", "14", [("KIT-400", 6), ("SRV-CON", 5), ("MAN-500", 10)], "04", "OVERDUE"),
    ("05", "05", "2026-07-11", "14", [("CTL-300", 1), ("PKG-001", 20)], "05", "OVERDUE"),
    ("06", "06", "2026-08-10", "14", [("SRV-MNT", 6)], None, "OVERDUE"),
    ("07", "07", "2026-09-09", "14", [("WID-100", 40), ("CBL-020", 40)], None, "OVERDUE"),
    ("08", "08", "2026-09-15", "30", [("SNS-310", 10), ("SRV-INS", 3)], None, "PARTIALLY_PAID"),
    ("09", "01", "2026-09-28", "14", [("WID-200", 5), ("MAN-500", 5)], None, "SENT"),
    ("10", "02", "2026-10-02", "14", [("KIT-400", 2), ("SRV-CON", 3)], None, "DRAFT"),
]


def d(text):
    return datetime.date.fromisoformat(text)


def plus(date, days):
    return (date + datetime.timedelta(days=days)).isoformat()


def iban(n):
    """The IBAN of an invented bank account: the check digits 00 never pass the checksum."""
    return "DE00%018d" % n


class Ledger:
    """The journal entries of a fixture: collected with a key, numbered by date when the file is written."""

    def __init__(self, fx):
        self.fx, self.entries = fx, []
        self.ids = {}

    def entry(self, key, date, description, lines, source_type, source_id, reference, user="usr-max", posted=True):
        """lines: (account number, debit, credit, text); the sums are checked here."""
        debit, credit = sum(l[1] for l in lines), sum(l[2] for l in lines)
        if debit != credit:
            raise SystemExit("the entry %s does not balance: %d against %d" % (key, debit, credit))
        self.entries.append(dict(key=key, date=date, description=description, lines=lines, source_type=source_type,
                                 source_id=source_id, reference=reference, user=user, posted=posted))
        self.ids[key] = "je-" + key
        return "je-" + key

    def flush(self):
        fx = self.fx
        counters = {}
        for n, e in enumerate(sorted(self.entries, key=lambda e: (e["date"], self.entries.index(e)))):
            year = e["date"][:4]
            counters[year] = counters.get(year, 0) + 1
            number = "JE-%s-%04d" % (year, counters[year])
            fx.at(e["date"], "17:00:00")
            eid = self.ids[e["key"]]
            fx.add("journal_entries", id=eid, created_by_user_id=e["user"], description=e["description"], entry_date=e["date"],
                   entry_number=number, fiscal_year_id="fy-" + year, period=e["date"][:7], posted_at=e["date"] + " 17:00:00",
                   posted_by_user_id=e["user"], posting_date=e["date"], reference=e["reference"], source_document_id=e["source_id"],
                   source_document_type=e["source_type"], status="POSTED")
            for i, (account, debit, credit, text) in enumerate(e["lines"], 1):
                fx.add("journal_lines", id="%s-l%d" % (eid, i), account_id="acc-" + account, amount_base_currency=debit or credit,
                       credit=credit, debit=debit, description=text, journal_entry_id=eid, line_number=i, currency="EUR",
                       exchange_rate=1.0, exchange_rate_to_base=1.0)
            fx.add("audit_logs", id="aud-" + eid, action="UPDATE", new_values=json.dumps({"status": "POSTED"}),
                   old_values=json.dumps({"status": "DRAFT"}), record_id=eid, table_name="journal_entries", user_id=e["user"],
                   timestamp=e["date"] + " 17:00:00")
        return counters


def build_base(fx, perm_keys, full_users):
    """Everything an empty company has: settings, roles and permissions, the chart, taxes, years, the first user."""
    fx.at("2026-01-01", "08:00:00")
    settings = [("company_name", "STRING", COMPANY["name"]), ("company_street", "STRING", COMPANY["street"]),
                ("company_postal_code", "STRING", COMPANY["postal"]), ("company_city", "STRING", COMPANY["city"]),
                ("company_country", "STRING", COMPANY["country"]), ("company_vat_id", "STRING", COMPANY["vat"]),
                ("company_tax_number", "STRING", COMPANY["tax"]), ("base_currency", "STRING", "EUR"),
                ("default_language", "STRING", "en"), ("default_fiscal_year_start", "STRING", "01-01"),
                ("default_payment_term_days", "INTEGER", "14"), ("enable_manufacturing_module", "BOOLEAN", "false")]
    for key, kind, value in settings:
        fx.add("tenant_settings", key=key, data_type=kind, value=value, user_configurable=1)
    for code, name, symbol in (("EUR", "Euro", "€"), ("USD", "US dollar", "$"), ("GBP", "Pound sterling", "£"), ("CHF", "Swiss franc", "CHF")):
        fx.add("currencies", code=code, name=name, symbol=symbol, decimal_places=2)
    for code, name in (("DE", "Germany"), ("AT", "Austria"), ("CH", "Switzerland"), ("NL", "Netherlands"), ("FR", "France"), ("GB", "United Kingdom")):
        fx.add("countries", code=code, name=name)
    roles = [("administrator", "Administrator", "Full access to every module and to the settings."),
             ("accountant", "Accountant", "Ledger, payables, receivables, banking, assets and billing."),
             ("sales", "Sales", "Quotes, orders, customers, returns and the shop; reads the receivables."),
             ("purchasing", "Purchasing", "Requisitions, purchase orders, payables, receipts and stock."),
             ("warehouse", "Warehouse", "Stock, shipments and returns."),
             ("viewer", "Viewer", "Reads everything and changes nothing.")]
    for rid, name, text in roles:
        fx.add("roles", id=rid, name=name, description=text, is_system_role=1)
        for key in role_keys(rid, perm_keys):
            fx.add("role_permissions", role_id=rid, permission_key=key)
    for number, name, kind, category, mapping, active in CHART:
        fx.add("chart_of_accounts", id="acc-" + number, account_number=number, name=name, type=kind, category=category,
               report_mapping=mapping, is_active=active, is_system_account=1 if number in ("1200", "1400", "1600") else 0,
               tax_relevant=1 if number in ("1571", "1576", "1770", "1776", "8300", "8400") else 0)
    for rid, name, rate, kind, code in (("tax-sales-19", "USt. 19%", 19.0, "SALES_TAX", "81"), ("tax-sales-7", "USt. 7%", 7.0, "SALES_TAX", "86"),
                                        ("tax-purchase-19", "Vorsteuer 19%", 19.0, "PURCHASE_TAX", "66"),
                                        ("tax-purchase-7", "Vorsteuer 7%", 7.0, "PURCHASE_TAX", "66")):
        fx.add("tax_rates", id=rid, name=name, rate_percent=rate, type=kind, valid_from="2007-01-01", jurisdiction="DE",
               tax_authority_code=code, is_default=1 if rid == "tax-sales-19" else 0)
    for year, status in ((2025, "CLOSED"), (2026, "OPEN")):
        closed = dict(closed_at="2026-01-31 10:00:00", closed_by_user_id="usr-erika") if status == "CLOSED" else {}
        fx.add("fiscal_years", id="fy-%d" % year, year=year, start_date="%d-01-01" % year, end_date="%d-12-31" % year, status=status, **closed)
    for rid, name, days, d1, p1 in (("pt-14", "Net 14 days", 14, None, None), ("pt-30", "Net 30 days", 30, None, None),
                                    ("pt-30-2", "Net 30, 2% within 10 days", 30, 10, 2.0)):
        fx.add("payment_terms", id=rid, name=name, due_days=days, discount_1_days=d1, discount_1_percent=p1, is_default=1 if rid == "pt-14" else 0)
    for level, name, grace, fee in ((1, "Payment reminder", 14, "5.00"), (2, "First dunning", 14, "10.00"), (3, "Second dunning", 14, "15.00"),
                                    (4, "Final notice", 7, "25.00")):
        fx.add("dunning_levels", id="dun-%d" % level, level=level, name=name, grace_days=grace, fee=eur(fee))
    # users: the administrator always; the accountant and the viewer in the full company
    users = [("erika", "erika.musterfrau@example.test", "Erika Musterfrau", "administrator")]
    if full_users:
        users += [("max", "max.mustermann@example.test", "Max Mustermann", "accountant"),
                  ("vera", "vera.beispiel@example.test", "Vera Beispiel", "viewer")]
    for uid, email, name, role in users:
        fx.add("users", id="usr-" + uid, email=email, full_name=name, password_hash="unset", role_id=role, is_active=1,
               employee_id=("emp-001" if uid == "erika" else "emp-002" if uid == "max" else None), last_login_at="2026-10-02 08:15:00")
        fx.add("user_preferences", user_id="usr-" + uid, locale="en-US", date_format="YYYY-MM-DD", theme="LIGHT", timezone="Europe/Berlin")
    fx.add("employees", id="emp-001", employee_number="E-001", first_name="Erika", last_name="Musterfrau", start_date="2019-04-01",
           status="ACTIVE", user_id="usr-erika")
    if full_users:
        fx.add("employees", id="emp-002", employee_number="E-002", first_name="Max", last_name="Mustermann", start_date="2021-09-01",
               status="ACTIVE", user_id="usr-max", manager_employee_id="emp-001")
    return users


def sequences(fx, used):
    for entity, prefix, padding, reset in (("invoice", "RE-2026-", 4, "YEARLY"), ("credit_note", "GS-2026-", 4, "YEARLY"),
                                           ("quote", "AN-2026-", 4, "YEARLY"), ("sales_order", "AU-2026-", 4, "YEARLY"),
                                           ("purchase_order", "PO-2026-", 4, "YEARLY"), ("goods_receipt", "WE-2026-", 4, "YEARLY"),
                                           ("journal_entry", "JE-2026-", 4, "YEARLY"), ("customer", "K-", 4, "NEVER"),
                                           ("supplier", "L-", 4, "NEVER"), ("asset", "A-", 4, "NEVER")):
        fx.add("number_sequences", id="seq-" + entity, entity_type=entity, prefix=prefix, padding=padding, reset_frequency=reset,
               next_number=used.get(entity, {"customer": 1001, "supplier": 2001, "asset": 1}.get(entity, 1)))


class Lines:
    """The money of a document: per line rounded half away from zero, the tax per line."""

    def __init__(self, products, rows):
        self.rows = []
        for sku, qty in rows:
            p = products[sku]
            net = half_up(Decimal(str(qty)) * p["price"])
            tax = half_up(Decimal(net) * p["rate"] / 100)
            self.rows.append(dict(sku=sku, qty=float(qty), price=p["price"], net=net, tax=tax, rate=p["rate"], product=p["id"],
                                  name=p["name"], unit=p["unit"], tracked=p["tracked"]))
        self.net = sum(r["net"] for r in self.rows)
        self.tax = sum(r["tax"] for r in self.rows)
        self.total = self.net + self.tax

    def by_rate(self):
        out = {}
        for r in self.rows:
            n, t = out.get(r["rate"], (0, 0))
            out[r["rate"]] = (n + r["net"], t + r["tax"])
        return out


def revenue_lines(lines, sign=1):
    """The journal lines of an invoice (sign 1) or its credit note (sign -1): receivables against revenue and output VAT."""
    out = []
    receivable = ("1400", lines.total if sign > 0 else 0, 0 if sign > 0 else lines.total, "Trade receivable")
    out.append(receivable)
    for rate, (net, tax) in sorted(lines.by_rate().items()):
        revenue = "8400" if rate == 19 else "8300"
        vat = "1776" if rate == 19 else "1770"
        out.append((revenue, 0 if sign > 0 else net, net if sign > 0 else 0, "Revenue %d%%" % rate))
        if tax:
            out.append((vat, 0 if sign > 0 else tax, tax if sign > 0 else 0, "Output VAT %d%%" % rate))
    return out


def build_mustermann(fx, ledger, perm_keys):
    users = build_base(fx, perm_keys, True)
    products = {}

    # ---- addresses, customers, suppliers
    fx.at("2026-01-01")
    fx.add("addresses", id="adr-company", street_1=COMPANY["street"], postal_code=COMPANY["postal"], city=COMPANY["city"],
           country_code="DE", address_type="OFFICE")
    fx.add("addresses", id="adr-branch", street_1="Lagerstraße 4", postal_code="12346", city="Musterstadt", country_code="DE",
           address_type="WAREHOUSE")
    sales_by_customer = {}
    for key, number, name, street, postal, city, country, first, last in CUSTOMERS:
        fx.add("addresses", id="adr-cus-" + key, street_1=street, postal_code=postal, city=city, country_code=country, address_type="BILLING")
        fx.add("company_addresses", address_id="adr-cus-" + key, address_type="BILLING", company_id="cus-" + key, is_default=1)
        fx.add("contacts", id="con-" + key, company_id="cus-" + key, first_name=first, last_name=last, is_primary=1,
               email="%s.%s@example.test" % (first.lower(), last.lower()), position="Purchasing", salutation="Divers")
    for key, number, name, street, postal, city in SUPPLIERS:
        fx.add("addresses", id="adr-sup-" + key, street_1=street, postal_code=postal, city=city, country_code="DE", address_type="OFFICE")
        fx.add("supplier_addresses", address_id="adr-sup-" + key, address_type="OFFICE", supplier_id="sup-" + key, is_default=1)
        fx.add("suppliers", id="sup-" + key, supplier_number=number, name=name, currency="EUR", default_payment_term_id="pt-30",
               email="orders@lieferant%s.example.test" % key, vat_id="DE000000000", iban=iban(int(key)), bic="TESTDEFFXXX",
               contact_name="Sales desk")
    for rid, name in (("pc-goods", "Goods"), ("pc-parts", "Parts and accessories"), ("pc-services", "Services")):
        fx.add("product_categories", id=rid, name=name)
    fx.add("warehouses", id="wh-main", name="Main warehouse", address_id="adr-company", is_default=1, is_fulfillment_center=1)
    fx.add("warehouses", id="wh-branch", name="Branch warehouse", address_id="adr-branch")
    for key, sku, name, kind, tracked, sale, purchase, rate, unit in PRODUCTS:
        pid = "prd-" + key
        products[sku] = dict(id=pid, name=name, price=eur(sale), cost=eur(purchase), rate=rate, unit=unit, tracked=tracked)
        fx.add("products", id=pid, sku=sku, name=name, type=kind, is_stock_tracked=tracked, sale_price=eur(sale), purchase_price=eur(purchase),
               sales_tax_rate_id="tax-sales-%d" % rate, purchase_tax_rate_id="tax-purchase-%d" % rate, unit_of_measure=unit,
               category_id="pc-services" if kind == "SERVICE" else "pc-goods" if int(key) <= 5 else "pc-parts",
               supplier_id=None if kind == "SERVICE" else "sup-0%d" % (1 + int(key) % 5), tax_category="REDUCED" if rate == 7 else "STANDARD",
               description=name)

    # ---- stock: the movements first, the levels are their sums
    moves = []

    def move(mid, date, kind, sku, qty, src, dst, ref_type, ref_id):
        moves.append(dict(id=mid, date=date, kind=kind, product=products[sku]["id"], qty=float(qty), src=src, dst=dst,
                          ref_type=ref_type, ref_id=ref_id))

    opening_main = {"WID-100": 400, "WID-200": 150, "BRK-010": 600, "CBL-020": 300, "CTL-300": 40, "SNS-310": 80, "PKG-001": 500,
                    "KIT-400": 60, "MAN-500": 200}
    opening_branch = {"WID-100": 100, "WID-200": 50, "BRK-010": 200, "CBL-020": 100, "PKG-001": 150}
    n = 0
    for wh, table in (("wh-main", opening_main), ("wh-branch", opening_branch)):
        for sku, qty in sorted(table.items()):
            n += 1
            move("mov-%03d" % n, "2025-12-15", "GOODS_RECEIPT", sku, qty, None, wh, "OPENING", "stock-2025")

    # ---- the ledger of 2025: opening balances, purchases, the sale of a van, depreciation
    asset_rows = []
    for number, name, cat, loc, ago, month, day, cost, life, method, rate_bp, serial, service, account in ASSETS:
        acquired = datetime.date(TODAY.year - ago, month, day)
        sched = schedule(cost, 0, life, method, rate_bp, acquired, d("2025-06-30") if number == "A-0012" else None)
        asset_rows.append(dict(number=number, name=name, cat=cat, loc=loc, acquired=acquired, cost=cost, life=life, method=method,
                               rate_bp=rate_bp, serial=serial, service=service, account=account, sched=sched))

    def acc_through(a, year):
        rows = [r for r in a["sched"] if r[0] <= year]
        return rows[-1][3] if rows else 0

    def dep_in(a, year):
        return sum(r[2] for r in a["sched"] if r[0] == year)

    old = [a for a in asset_rows if a["acquired"].year < 2025]
    cost_by = {}
    for a in old:
        cost_by[a["account"]] = cost_by.get(a["account"], 0) + a["cost"]
    acc_old = sum(acc_through(a, 2024) for a in old)
    capital, loan = eur("100000.00"), eur("80000.00")
    cash = capital + loan + acc_old - sum(cost_by.values())
    opening = [(acc, v, 0, "Opening balance") for acc, v in sorted(cost_by.items())]
    opening += [("1200", cash, 0, "Opening balance"), ("0490", 0, acc_old, "Opening balance"), ("0630", 0, loan, "Opening balance"),
                ("0800", 0, capital, "Opening balance")]
    ledger.entry("open-2025", "2025-01-01", "Opening balances 2025", opening, "MANUAL", None, "EB-2025", user="usr-erika")
    purchase_entries = {}
    for a in asset_rows:
        if a["acquired"].year in (2025, 2026):
            net = a["cost"]
            vat = half_up(Decimal(net) * 19 / 100)
            key = "buy-" + a["number"].lower()
            date = a["acquired"].isoformat() if a["acquired"].year == 2025 else "2026-01-02"
            purchase_entries[a["number"]] = ledger.entry(
                key, date, "Purchase of %s" % a["name"], [(a["account"], net, 0, a["name"]), ("1576", vat, 0, "Input VAT 19%"),
                                                          ("1200", 0, net + vat, "Paid by bank transfer")], "MANUAL", None, a["number"])
    van = next(a for a in asset_rows if a["number"] == "A-0012")
    sale_net = 450_000
    sale_vat = half_up(Decimal(sale_net) * 19 / 100)
    dep_until_sale = dep_in(van, 2025)
    ledger.entry("disp-a-0012", "2025-06-30", "Sale of VW Caddy van (A-0012)",
                 [("1200", sale_net + sale_vat, 0, "Paid by the dealer"), ("0490", acc_through(van, 2024), 0, "Accumulated depreciation"),
                  ("4830", dep_until_sale, 0, "Depreciation until the sale"), (van["account"], 0, van["cost"], "Cost of the van"),
                  ("1776", 0, sale_vat, "Output VAT 19%"), ("8820", 0, sale_net, "Gain on the sale")], "MANUAL", None, "A-0012", user="usr-max")
    run_assets = [a for a in asset_rows if a["number"] != "A-0012" and dep_in(a, 2025) > 0]
    run_total = sum(dep_in(a, 2025) for a in run_assets)
    run_entry = ledger.entry("dep-2025", "2025-12-31", "Depreciation run 2025", [("4830", run_total, 0, "Depreciation 2025"),
                                                                                ("0490", 0, run_total, "Accumulated depreciation 2025")],
                             "DEPRECIATION_RUN", "dep-2025", "AfA 2025")

    # ---- the asset records (the register of the app)
    fx.at("2026-01-01")
    for key, name, life, method in ASSET_CATEGORIES:
        fx.add("asset_categories", id="acat-" + key, name=name, useful_life_years=life, depreciation_method=method, notes="")
    for key, name, address in ASSET_LOCATIONS:
        fx.add("asset_locations", id="aloc-" + key, name=name, address=address, notes="")
    open_out = {c[0] for c in CHECKOUTS if c[4] is None}
    for i, a in enumerate(asset_rows):
        disposed = a["number"] == "A-0012"
        accumulated = a["cost"] if disposed else acc_through(a, 2025)
        fx.add("fixed_assets", id="ast-%02d" % (i + 1), asset_number=a["number"], name=a["name"], acquisition_cost=a["cost"],
               acquisition_date=a["acquired"].isoformat(), accumulated_depreciation=accumulated,
               book_value=0 if disposed else a["cost"] - accumulated, asset_account_id="acc-" + a["account"],
               accumulated_depreciation_account_id="acc-0490", depreciation_account_id="acc-4830",
               category_id="acat-" + ASSET_CATEGORIES[a["cat"]][0], location_id="aloc-" + ASSET_LOCATIONS[a["loc"]][0],
               depreciation_method=a["method"], residual_value=0, serial_number=a["serial"], useful_life_years=a["life"],
               declining_rate_bp=a["rate_bp"], maintenance_interval_months=a["service"],
               status="DISPOSED" if disposed else "CHECKED_OUT" if i in open_out else "IN_USE",
               custodian=next((c[1] for c in CHECKOUTS if c[0] == i and c[4] is None), ""),
               disposal_date="2025-06-30" if disposed else None, disposal_amount=sale_net if disposed else None,
               notes="Sold to a dealer; replaced by the Crafter." if disposed else "")
    for i, (idx, ago, kind, text, cost, by) in enumerate(MAINTENANCE, 1):
        fx.add("maintenance_logs", id="mnt-%02d" % i, asset_id="ast-%02d" % (idx + 1), maintenance_date=plus(TODAY, -ago), description=text,
               cost=cost, kind=kind, performed_by=by)
    for i, (idx, who, out, due, back) in enumerate(CHECKOUTS, 1):
        fx.add("asset_checkouts", id="chk-%02d" % i, asset_id="ast-%02d" % (idx + 1), custodian=who, checked_out=plus(TODAY, -out),
               due_date=plus(TODAY, due), checked_in=None if back is None else plus(TODAY, -back), note="")
    fx.add("depreciation_runs", id="dep-2025", created_by_user_id="usr-max", fiscal_year_id="fy-2025", journal_entry_id=run_entry,
           period="2025", run_date="2025-12-31", status="POSTED")
    for a in run_assets:
        num = int(a["number"][2:])
        fx.add("depreciation_details", id="depd-2025-%02d" % num, depreciation_amount=dep_in(a, 2025), depreciation_run_id="dep-2025",
               fixed_asset_id="ast-%02d" % num)

    # ---- sales: quotes, orders, invoices, credit notes, payments
    products["ADJ"] = dict(id=None, name="Price adjustment", price=15_966, cost=0, rate=19, unit="Stk", tracked=0)
    revenue_of, last_order, shipments = {}, {}, []

    def so_lines(prefix, L, shipped):
        for i, r in enumerate(L.rows, 1):
            fx.add("sales_order_lines", id="%s-l%d" % (prefix, i), description=r["name"], line_number=i, line_total=r["net"],
                   product_id=r["product"], quantity=r["qty"], quantity_invoiced=r["qty"] if shipped else 0.0,
                   quantity_shipped=r["qty"] if shipped else 0.0, sales_order_id=prefix, tax_rate_id="tax-sales-%d" % r["rate"],
                   unit_of_measure=r["unit"], unit_price=r["price"])

    for qkey, ckey, date, status, valid, rows in (("01", "02", "2026-09-10", "ACCEPTED", "2026-10-10", [("WID-200", 20), ("CTL-300", 3)]),
                                                  ("02", "05", "2026-09-22", "SENT", "2026-10-22", [("SRV-CON", 10)])):
        L = Lines(products, rows)
        fx.at(date)
        fx.add("quotes", id="quo-" + qkey, assigned_user_id="usr-erika", billing_address_id="adr-cus-" + ckey, company_id="cus-" + ckey,
               contact_id="con-" + ckey, issue_date=date, quote_number="AN-2026-%04d" % int(qkey), status=status, subtotal=L.net,
               total_amount=L.total, total_tax=L.tax, valid_until_date=valid, payment_term_id="pt-14")
        for i, r in enumerate(L.rows, 1):
            fx.add("quote_lines", id="quo-%s-l%d" % (qkey, i), description=r["name"], line_number=i, line_total=r["net"],
                   product_id=r["product"], quantity=r["qty"], quote_id="quo-" + qkey, tax_rate_id="tax-sales-%d" % r["rate"],
                   unit_of_measure=r["unit"], unit_price=r["price"])

    payments = {"01": ("2026-02-24", None), "02": ("2026-03-28", None), "08": ("2026-09-30", eur("500.00"))}
    for key, ckey, issue, term, rows, okey, status in INVOICES:
        L = Lines(products, rows)
        posted = status != "DRAFT"
        iid = "inv-" + key
        due = plus(d(issue), 30 if term == "30" else 14)
        paid = 0
        if key in payments:
            paid = payments[key][1] or L.total
        credited = status == "CREDITED"
        entry = None
        if posted:
            entry = ledger.entry("inv-" + key, issue, "Invoice RE-2026-%04d" % int(key), revenue_lines(L), "INVOICE", iid, "RE-2026-%04d" % int(key))
            revenue_of[ckey] = revenue_of.get(ckey, 0) + L.net
        if okey:
            odate = plus(d(issue), -7)
            oid = "so-" + okey
            fx.at(odate)
            fx.add("sales_orders", id=oid, assigned_user_id="usr-erika", billing_address_id="adr-cus-" + ckey, company_id="cus-" + ckey,
                   contact_id="con-" + ckey, order_date=odate, order_number="AU-2026-%04d" % int(okey), status="INVOICED",
                   subtotal=L.net, total_amount=L.total, total_tax=L.tax, payment_term_id="pt-" + term,
                   expected_delivery_date=issue, actual_delivery_date=issue)
            so_lines(oid, L, True)
            last_order[ckey] = max(last_order.get(ckey, ""), odate)
        fx.at(issue)
        fx.add("invoices", id=iid, amount_due=0 if credited else L.total - paid, amount_paid=paid, billing_address_id="adr-cus-" + ckey,
               company_id="cus-" + ckey, contact_id="con-" + ckey, created_by_user_id="usr-max", credit_note_id="cn-01" if credited else None,
               due_date=due, invoice_number=("RE-2026-%04d" % int(key)) if posted else "DRAFT-%04d" % int(key), is_posted=1 if posted else 0,
               issue_date=issue, journal_entry_id=entry, payment_term_id="pt-" + term, posted_at=(issue + " 17:00:00") if posted else None,
               sales_order_id=("so-" + okey) if okey else None, status=status, subtotal=L.net, total_amount=L.total, total_tax=L.tax)
        for i, r in enumerate(L.rows, 1):
            fx.add("invoice_lines", id="%s-l%d" % (iid, i), description=r["name"], invoice_id=iid, line_number=i, line_total=r["net"],
                   product_id=r["product"], quantity=r["qty"], sales_order_line_id=("so-%s-l%d" % (okey, i)) if okey else None,
                   tax_rate_id="tax-sales-%d" % r["rate"], unit_of_measure=r["unit"], unit_price=r["price"], amount_base_currency=r["net"])
        if posted:
            for r in L.rows:
                if r["tracked"]:
                    shipments.append((issue, r["sku"], r["qty"], "SALES_ORDER" if okey else "INVOICE", ("so-" + okey) if okey else iid))
    # the order that is open: confirmed, nothing shipped, its stock committed
    L6 = Lines(products, [("WID-100", 10), ("SRV-INS", 2)])
    fx.at("2026-09-30")
    fx.add("sales_orders", id="so-06", assigned_user_id="usr-erika", billing_address_id="adr-cus-06", company_id="cus-06", contact_id="con-06",
           order_date="2026-09-30", order_number="AU-2026-0006", status="CONFIRMED", subtotal=L6.net, total_amount=L6.total, total_tax=L6.tax,
           payment_term_id="pt-14", expected_delivery_date="2026-10-12")
    so_lines("so-06", L6, False)
    last_order["06"] = "2026-09-30"

    cn_total = {}
    inv3 = Lines(products, INVOICES[2][4])
    for ckey_, key, date, status, orig, L, reason in (
            ("03", "01", "2026-05-05", "APPLIED", "inv-03", inv3, "Goods returned in full"),
            ("02", "02", "2026-09-20", "POSTED", "inv-02", Lines(products, [("ADJ", 1)]), "Price adjustment")):
        cid = "cn-" + key
        entry = ledger.entry("cn-" + key, date, "Credit note GS-2026-%04d" % int(key), revenue_lines(L, -1), "CREDIT_NOTE", cid, "GS-2026-%04d" % int(key))
        fx.at(date)
        fx.add("credit_notes", id=cid, company_id="cus-" + ckey_, credit_note_number="GS-2026-%04d" % int(key), currency="EUR", is_posted=1,
               issue_date=date, journal_entry_id=entry, original_invoice_id=orig, posted_at=date + " 17:00:00", reason=reason, status=status,
               subtotal=L.net, total_amount=L.total, total_tax=L.tax)
        for i, r in enumerate(L.rows, 1):
            fx.add("credit_note_lines", id="%s-l%d" % (cid, i), credit_note_id=cid, description=r["name"], line_total=r["net"],
                   product_id=r["product"], quantity=r["qty"], tax_rate_id="tax-sales-%d" % r["rate"], unit_price=r["price"])
        cn_total[key] = (status, L.total)
    inv_total = {k: Lines(products, rows).total for k, _, _, _, rows, _, _ in INVOICES}
    for pkey, (date, part) in sorted(payments.items()):
        amount = part or inv_total[pkey]
        ckey = next(i[1] for i in INVOICES if i[0] == pkey)
        entry = ledger.entry("pay-" + pkey, date, "Payment RE-2026-%04d" % int(pkey), [("1200", amount, 0, "Received by bank transfer"),
                                                                                    ("1400", 0, amount, "Payment of the invoice")],
                             "PAYMENT", "pay-" + pkey, "RE-2026-%04d" % int(pkey))
        fx.at(date)
        fx.add("payments_received", id="pay-" + pkey, amount=amount, bank_account_id="bank-main", company_id="cus-" + ckey, currency="EUR",
               journal_entry_id=entry, payment_date=date, payment_method="BANK_TRANSFER", reference="RE-2026-%04d" % int(pkey), status="ALLOCATED")
        fx.add("invoice_payment_allocations", invoice_id="inv-" + pkey, payment_id="pay-" + pkey, allocated_amount=amount, allocation_date=date)

    # ---- purchasing: orders, receipts, supplier invoices, a payment
    receipts = []
    purchase_open = {}
    pos = (("01", "01", "2026-03-02", "BILLED", [("WID-100", 200, 200), ("BRK-010", 300, 300)], "2026-03-12"),
           ("02", "02", "2026-08-20", "PARTIALLY_RECEIVED", [("CTL-300", 10, 4)], "2026-09-05"),
           ("03", "03", "2026-09-25", "SENT", [("SNS-310", 50, 0)], "2026-10-15"),
           ("04", "04", "2026-10-01", "DRAFT", [("PKG-001", 100, 0)], "2026-10-20"))
    for pkey, skey, date, status, rows, expected in pos:
        raw = []
        for sku, qty, got in rows:
            p = products[sku]
            net = half_up(Decimal(str(qty)) * p["cost"])
            raw.append((sku, qty, got, p, net, half_up(Decimal(net) * p["rate"] / 100)))
        net, tax = sum(r[4] for r in raw), sum(r[5] for r in raw)
        fx.at(date)
        fx.add("purchase_orders", id="po-" + pkey, created_by_user_id="usr-erika", currency="EUR", expected_delivery_date=expected,
               order_date=date, po_number="PO-2026-%04d" % int(pkey), status=status, subtotal=net, supplier_id="sup-" + skey,
               total_amount=net + tax, total_tax=tax)
        for i, (sku, qty, got, p, lnet, ltax) in enumerate(raw, 1):
            fx.add("purchase_order_lines", id="po-%s-l%d" % (pkey, i), description=p["name"], line_number=i, line_total=lnet, product_id=p["id"],
                   purchase_order_id="po-" + pkey, quantity=float(qty), quantity_received=float(got), tax_rate_id="tax-purchase-%d" % p["rate"],
                   unit_price=p["cost"], amount_base_currency=lnet)
            if status in ("SENT", "PARTIALLY_RECEIVED") and qty - got > 0:
                purchase_open[(sku, "wh-main")] = purchase_open.get((sku, "wh-main"), 0) + qty - got
        if status in ("BILLED", "PARTIALLY_RECEIVED"):
            rid = "gr-" + pkey
            fx.at(expected if status == "BILLED" else expected)
            fx.add("goods_receipts", id=rid, created_by_user_id="usr-max", purchase_order_id="po-" + pkey, receipt_date=expected,
                   receipt_number="WE-2026-%04d" % int(pkey), supplier_id="sup-" + skey, warehouse_id="wh-main")
            for i, (sku, qty, got, p, lnet, ltax) in enumerate(raw, 1):
                fx.add("goods_receipt_lines", id="%s-l%d" % (rid, i), goods_receipt_id=rid, purchase_order_line_id="po-%s-l%d" % (pkey, i),
                       quantity_received=float(got))
                receipts.append((expected, sku, float(got), "GOODS_RECEIPT", rid))
    supplier_invoices = (("01", "01", "LR-77001", "2026-03-15", "2026-04-14", "01", "PAID", [("WID-100", 200), ("BRK-010", 300)]),
                         ("02", "02", "LR-4410", "2026-09-08", "2026-10-08", "02", "APPROVED", [("CTL-300", 4)]),
                         ("03", "03", "LR-9901", "2026-09-30", "2026-10-30", None, "AWAITING_APPROVAL", None))
    si_totals = {}
    for skey_, sup, number, issue, due, po, status, rows in supplier_invoices:
        if rows:
            net = sum(half_up(Decimal(str(q)) * products[s]["cost"]) for s, q in rows)
            tax = sum(half_up(half_up(Decimal(str(q)) * products[s]["cost"]) * Decimal(products[s]["rate"]) / 100) for s, q in rows)
        else:
            net, tax = eur("500.00"), eur("95.00")
        si_totals[skey_] = net + tax
        entry = None
        if status != "AWAITING_APPROVAL":
            entry = ledger.entry("si-" + skey_, issue, "Supplier invoice %s" % number, [("3400", net, 0, "Goods purchased"), ("1576", tax, 0, "Input VAT 19%"),
                                                                                      ("1600", 0, net + tax, "Payable")], "SUPPLIER_INVOICE", "si-" + skey_, number)
        fx.at(issue)
        fx.add("supplier_invoices", id="si-" + skey_, amount_paid=net + tax if status == "PAID" else 0, due_date=due, invoice_number=number,
               issue_date=issue, journal_entry_id=entry, purchase_order_id=("po-" + po) if po else None, status=status, subtotal=net,
               supplier_id="sup-" + sup, total_amount=net + tax, total_tax=tax)
        if status == "PAID":
            paid_total = net + tax
            entry = ledger.entry("pm-01", due, "Payment of %s" % number, [("1600", paid_total, 0, "Payment of the supplier invoice"),
                                                                       ("1200", 0, paid_total, "Paid by bank transfer")], "PAYMENT", "pm-01", number)
            fx.at(due)
            fx.add("payments_made", id="pm-01", amount=paid_total, bank_account_id="bank-main", currency="EUR", journal_entry_id=entry,
                   payment_date=due, payment_method="BANK_TRANSFER", reference=number, status="ALLOCATED", supplier_id="sup-" + sup)
            fx.add("supplier_invoice_payment_allocations", payment_id="pm-01", supplier_invoice_id="si-" + skey_, allocated_amount=paid_total,
                   allocation_date=due)

    # ---- stock: shipments, receipts, one transfer, one correction; then the levels
    for date, sku, qty, kind, ref in shipments:
        move("", date, "DELIVERY_SHIPMENT", sku, qty, "wh-main", None, kind, ref)
    for date, sku, qty, kind, ref in receipts:
        move("", date, "GOODS_RECEIPT", sku, qty, None, "wh-main", kind, ref)
    move("", "2026-05-12", "TRANSFER", "CTL-300", 5, "wh-main", "wh-branch", "TRANSFER", "transfer-2026-05")
    move("", "2026-06-30", "ADJUSTMENT", "WID-200", 3, "wh-branch", None, "STOCK_COUNT", "count-2026-06")
    on_hand = {}
    for i, m in enumerate(sorted(moves, key=lambda m: (m["date"], moves.index(m))), 1):
        mid = "mov-%03d" % i
        fx.at(m["date"])
        fx.add("stock_movements", id=mid, created_by_user_id="usr-max", from_warehouse_id=m["src"], movement_date=m["date"],
               movement_type=m["kind"], product_id=m["product"], quantity=m["qty"], reference_document_id=m["ref_id"],
               reference_document_type=m["ref_type"], to_warehouse_id=m["dst"])
        for wh, sign in ((m["src"], -1), (m["dst"], 1)):
            if wh:
                on_hand[(m["product"], wh)] = on_hand.get((m["product"], wh), 0.0) + sign * m["qty"]
    committed = {(products["WID-100"]["id"], "wh-main"): 10.0}
    on_order = {(products[sku]["id"], wh): float(q) for (sku, wh), q in purchase_open.items()}
    fx.at("2026-10-03")
    for (pid, wh), qty in sorted(on_hand.items()):
        fx.add("stock_levels", product_id=pid, warehouse_id=wh, quantity_on_hand=qty, quantity_committed=committed.get((pid, wh), 0.0),
               quantity_on_order=on_order.get((pid, wh), 0.0), minimum_stock_level=10.0, reorder_point=25.0, bin_location="A-%02d-01" % int(pid[-2:]))

    # ---- customers last: their revenue and last order are the sums of the documents
    fx.at("2026-01-01")
    for key, number, name, street, postal, city, country, first, last in CUSTOMERS:
        fx.add("companies", id="cus-" + key, customer_number=number, name=name, type="CUSTOMER", status="ACTIVE", default_currency="EUR",
               default_payment_term_id="pt-14", email="office@%s.example.test" % number.lower(), credit_limit=eur("10000.00"),
               customer_since="2025-0%d-01" % (1 + int(key) % 9), vat_id="DE000000000", tax_number="00/000/00000",
               total_revenue=revenue_of.get(key, 0), last_order_date=last_order.get(key), assigned_sales_user_id="usr-erika",
               customer_group="STANDARD")

    # ---- the bank account and its statement
    txns = [("2026-02-24", inv_total["01"], "Beispiel AG", "Payment RE-2026-0001", "je-pay-01"),
            ("2026-03-28", inv_total["02"], "Muster & Söhne KG", "Payment RE-2026-0002", "je-pay-02"),
            ("2026-04-14", -si_totals["01"], "Lieferant Eins GmbH", "Payment LR-77001", "je-pm-01"),
            ("2026-09-30", eur("500.00"), "Example Trading Ltd", "Part payment RE-2026-0008", "je-pay-08"),
            ("2026-07-01", -eur("412.50"), "Musterversicherung AG", "Insurance premium", None),
            ("2026-08-01", -eur("1800.00"), "Immobilien Beispiel GmbH", "Rent August", None),
            ("2026-09-01", -eur("1800.00"), "Immobilien Beispiel GmbH", "Rent September", None),
            ("2026-10-01", -eur("1800.00"), "Immobilien Beispiel GmbH", "Rent October", None),
            ("2026-08-15", -eur("59.00"), "Cloud Werkzeuge GmbH", "Software subscription", None),
            ("2026-09-15", -eur("59.00"), "Cloud Werkzeuge GmbH", "Software subscription", None),
            ("2026-09-05", -eur("89.90"), "Telefon Beispiel AG", "Telephone", None),
            ("2026-09-12", -eur("134.20"), "Papier und Toner Beispiel GmbH", "Office supplies", None),
            ("2026-09-18", -eur("96.00"), "Tankstelle Muster", "Fuel", None),
            ("2026-09-25", -eur("96.00"), "Tankstelle Muster", "Fuel", None),
            ("2026-09-30", -eur("12.40"), "Testbank", "Account charges", None)]
    fx.at("2026-01-01")
    fx.add("bank_accounts", id="bank-main", bank_name="Testbank Musterstadt", bic="TESTDEFFXXX", currency="EUR",
           current_balance=sum(t[1] for t in txns), iban=iban(1000), ledger_account_id="acc-1200", name="Main account", opening_balance=0)
    for i, (date, amount, who, text, entry) in enumerate(sorted(txns), 1):
        fx.at(date)
        fx.add("bank_transactions", id="btx-%02d" % i, amount=amount, bank_account_id="bank-main", counterparty_iban=iban(2000 + i),
               counterparty_name=who, currency="EUR", description=text, imported_at=date + " 18:00:00", is_reconciled=1 if entry else 0,
               journal_entry_id=entry, reconciled_at=(date + " 18:30:00") if entry else None, reconciled_by_user_id="usr-max" if entry else None,
               reference=text, transaction_date=date, value_date=date)

    counters = ledger.flush()
    sequences(fx, {"invoice": 10, "credit_note": 3, "quote": 3, "sales_order": 7, "purchase_order": 5, "goods_receipt": 3,
                   "journal_entry": counters.get("2026", 0) + 1, "customer": 1009, "supplier": 2006, "asset": 13})
    return users


def build_overlays(perm_keys):
    """Small files of new rows that one test loads on top of mustermann.json."""
    out = {}
    schema = SCHEMA

    def draft(fx, key, lines, text):
        eid = "je-" + key
        fx.at("2026-10-03")
        fx.add("journal_entries", id=eid, created_by_user_id="usr-max", description=text, entry_date="2026-10-03", fiscal_year_id="fy-2026",
               period="2026-10", posting_date="2026-10-03", status="DRAFT", source_document_type="MANUAL")
        for i, (account, debit, credit) in enumerate(lines, 1):
            fx.add("journal_lines", id="%s-l%d" % (eid, i), account_id="acc-" + account, amount_base_currency=abs(debit or credit), credit=credit,
                   debit=debit, journal_entry_id=eid, line_number=i, currency="EUR", exchange_rate=1.0, exchange_rate_to_base=1.0)
    bad = Fixture(schema)
    draft(bad, "draft-unbalanced", [("1200", 100_000, 0), ("8400", 0, 90_000)], "Unbalanced draft: debit 1,000.00 against credit 900.00")
    draft(bad, "draft-both-sides", [("1200", 10_000, 10_000), ("8400", 0, 0)], "A line with a debit and a credit")
    draft(bad, "draft-negative", [("1200", -10_000, 0), ("8400", 0, -10_000)], "A negative amount")
    draft(bad, "draft-inactive-account", [("9999", 10_000, 0), ("1200", 0, 10_000)], "A line on the inactive account 9999")
    out["scenario_bad_drafts.json"] = bad.ordered()
    good = Fixture(schema)
    for n in (1, 2, 3):
        draft(good, "draft-valid-%d" % n, [("4930", n * 10_000, 0), ("1200", 0, n * 10_000)], "Office supplies, draft %d" % n)
    out["scenario_valid_drafts.json"] = good.ordered()
    return out


# ---------------------------------------------------------------- the checks

SQL_TYPES = {"text": "TEXT", "int": "INTEGER", "real": "REAL", "money": "INTEGER"}


def database(schema, tables_list):
    """A SQLite database with the tables of `schema`, filled with the files `tables_list` (loaded in order, foreign keys off)."""
    db = sqlite3.connect(":memory:")
    for name, tab in schema.tabs.items():
        parts = []
        for cn, c in sorted(tab.cols.items()):
            parts.append("%s %s%s%s" % (cn, SQL_TYPES[c.kind], " NOT NULL" if c.not_null else "", " UNIQUE" if c.unique else ""))
        if tab.pk:
            parts.append("PRIMARY KEY (%s)" % ", ".join(tab.pk))
        for cn, c in sorted(tab.cols.items()):
            if c.fk:
                target, column = c.fk.rstrip(")").split("(")
                parts.append("FOREIGN KEY (%s) REFERENCES %s(%s)" % (cn, target, column))
        db.execute("CREATE TABLE %s (%s)" % (name, ", ".join(parts)))
    for tables in tables_list:
        for name, rows in tables.items():
            for row in rows:
                cols = sorted(row)
                db.execute("INSERT INTO %s (%s) VALUES (%s)" % (name, ", ".join(cols), ", ".join("?" * len(cols))), [row[c] for c in cols])
    return db


def one(db, sql, *args):
    return db.execute(sql, args).fetchone()[0]


def check_books(db):
    """The invariants and the agreements between documents and ledger. Returns a list of what is wrong."""
    bad = []
    for table, tab_rows in (("fk", db.execute("PRAGMA foreign_key_check").fetchall()),):
        if tab_rows:
            bad.append("foreign keys: %d violations, the first %r" % (len(tab_rows), tab_rows[0]))
    for row in db.execute("SELECT e.id, SUM(l.debit), SUM(l.credit) FROM journal_entries e JOIN journal_lines l ON l.journal_entry_id = e.id "
                          "WHERE e.status = 'POSTED' GROUP BY e.id HAVING SUM(l.debit) != SUM(l.credit)"):
        bad.append("G1: the entry %s has debit %d and credit %d" % row)
    if one(db, "SELECT COALESCE(SUM(l.debit) - SUM(l.credit), 0) FROM journal_lines l JOIN journal_entries e ON e.id = l.journal_entry_id "
               "WHERE e.status = 'POSTED'") != 0:
        bad.append("G2: the trial balance is not zero")
    for row in db.execute(
            "SELECT s.product_id, s.warehouse_id, s.quantity_on_hand, "
            "COALESCE((SELECT SUM(quantity) FROM stock_movements WHERE product_id = s.product_id AND to_warehouse_id = s.warehouse_id), 0) - "
            "COALESCE((SELECT SUM(quantity) FROM stock_movements WHERE product_id = s.product_id AND from_warehouse_id = s.warehouse_id), 0) "
            "FROM stock_levels s"):
        if abs(row[2] - row[3]) > 1e-9:
            bad.append("G3: %s in %s holds %s, the movements say %s" % row)
        if row[2] < 0:
            bad.append("negative stock: %s in %s" % row[:3])
    for row in db.execute("SELECT id, subtotal, total_tax, total_amount, amount_paid, amount_due, status FROM invoices"):
        if row[1] + row[2] != row[3]:
            bad.append("invoice %s: subtotal + tax is not the total" % row[0])
    for table, parent, link in (("invoices", "invoices", "invoice_id"), ("sales_orders", "sales_orders", "sales_order_id"),
                                ("quotes", "quotes", "quote_id"), ("credit_notes", "credit_notes", "credit_note_id")):
        line_table = {"invoices": "invoice_lines", "sales_orders": "sales_order_lines", "quotes": "quote_lines", "credit_notes": "credit_note_lines"}[table]
        for row in db.execute("SELECT p.id, p.subtotal, COALESCE(SUM(l.line_total), 0) FROM %s p LEFT JOIN %s l ON l.%s = p.id GROUP BY p.id" % (table, line_table, link)):
            if row[1] != row[2]:
                bad.append("%s %s: the lines add up to %d, the header says %d" % (table, row[0], row[2], row[1]))
    receivables = one(db, "SELECT COALESCE(SUM(l.debit) - SUM(l.credit), 0) FROM journal_lines l JOIN journal_entries e ON e.id = l.journal_entry_id "
                          "WHERE e.status = 'POSTED' AND l.account_id = 'acc-1400'")
    open_due = one(db, "SELECT COALESCE(SUM(amount_due), 0) FROM invoices WHERE is_posted = 1")
    unapplied = one(db, "SELECT COALESCE(SUM(total_amount), 0) FROM credit_notes WHERE status = 'POSTED'")
    if receivables != open_due - unapplied:
        bad.append("receivables: the ledger says %d, the invoices less the open credit notes say %d" % (receivables, open_due - unapplied))
    payables = one(db, "SELECT COALESCE(SUM(l.credit) - SUM(l.debit), 0) FROM journal_lines l JOIN journal_entries e ON e.id = l.journal_entry_id "
                       "WHERE e.status = 'POSTED' AND l.account_id = 'acc-1600'")
    owed = one(db, "SELECT COALESCE(SUM(total_amount - amount_paid), 0) FROM supplier_invoices WHERE journal_entry_id IS NOT NULL")
    if payables != owed:
        bad.append("payables: the ledger says %d, the supplier invoices say %d" % (payables, owed))
    accumulated = one(db, "SELECT COALESCE(SUM(l.credit) - SUM(l.debit), 0) FROM journal_lines l JOIN journal_entries e ON e.id = l.journal_entry_id "
                          "WHERE e.status = 'POSTED' AND l.account_id = 'acc-0490'")
    held = one(db, "SELECT COALESCE(SUM(accumulated_depreciation), 0) FROM fixed_assets WHERE status != 'DISPOSED'")
    if accumulated != held:
        bad.append("accumulated depreciation: the ledger says %d, the assets say %d" % (accumulated, held))
    for account in ("0200", "0320", "0420"):
        cost = one(db, "SELECT COALESCE(SUM(l.debit) - SUM(l.credit), 0) FROM journal_lines l JOIN journal_entries e ON e.id = l.journal_entry_id "
                       "WHERE e.status = 'POSTED' AND l.account_id = ?", "acc-" + account)
        held = one(db, "SELECT COALESCE(SUM(acquisition_cost), 0) FROM fixed_assets WHERE status != 'DISPOSED' AND asset_account_id = ?", "acc-" + account)
        if cost != held:
            bad.append("cost account %s: the ledger says %d, the assets say %d" % (account, cost, held))
    for row in db.execute("SELECT asset_number, acquisition_cost, accumulated_depreciation, book_value, status FROM fixed_assets"):
        if row[4] != "DISPOSED" and row[1] - row[2] != row[3]:
            bad.append("asset %s: cost less accumulated is not the book value" % row[0])
    for row in db.execute("SELECT id, entry_number FROM journal_entries WHERE status = 'POSTED' AND entry_number IS NULL"):
        bad.append("the posted entry %s has no number" % row[0])
    return bad


def check_privacy(text, name):
    """No address outside example.test, no IBAN that could pass its checksum."""
    bad = []
    for mail in set(re.findall(r"[\w.+-]+@[\w.-]+", text)):
        if not mail.endswith("example.test"):
            bad.append("%s: the address %s is not at example.test" % (name, mail))
    for candidate in set(re.findall(r"\b[A-Z]{2}\d{2}[A-Z0-9]{18}\b", text)):
        if not candidate.startswith("DE00"):
            bad.append("%s: %s looks like an IBAN with check digits other than 00" % (name, candidate))
    return bad


# ---------------------------------------------------------------- the files

def generate(perm_keys):
    files = {}
    fx = Fixture(SCHEMA)
    build_base(fx, perm_keys, False)
    sequences(fx, {})
    files["empty_company.json"] = fx.ordered()
    fx = Fixture(SCHEMA)
    build_mustermann(fx, Ledger(fx), perm_keys)
    files["mustermann.json"] = fx.ordered()
    files.update(build_overlays(perm_keys))
    return files


def main():
    global SCHEMA
    ap = argparse.ArgumentParser(description="Writes the fixtures of AzERP (fixtures/*.json of azul-erp-core).")
    ap.add_argument("--check", action="store_true", help="fail when a file on disk is not what this script writes")
    ap.add_argument("--verify", action="store_true", help="load the files into SQLite and test the books")
    ap.add_argument("--schema", help="schema.json (default: data/schema.json of the crate)")
    ap.add_argument("--erp-json", help="a folder with api/*.json to read the permission keys from (default: fixtures/permission_keys.json)")
    ap.add_argument("--keys-from-index", action="store_true",
                    help="write fixtures/permission_keys.json from data/ui/api_index.json, then stop (run the script again to write the fixtures)")
    ap.add_argument("--out", help="the folder to write (default: fixtures/ of the crate)")
    args = ap.parse_args()
    core = crate_dir("erp-core")
    if args.keys_from_index:
        keys = index_keys()
        listed = core / "fixtures" / "permission_keys.json"
        listed.write_text(json.dumps({"keys": keys}, indent=1) + "\n", encoding="utf-8")
        print("%s: %d keys" % (listed, len(keys)))
        return 0
    schema_path = args.schema or str(core / "data" / "schema.json")
    if not os.path.exists(schema_path):
        sys.exit("azerp_fixtures.py: %s does not exist; give --schema" % schema_path)
    SCHEMA = Schema(schema_path, os.path.join(os.path.dirname(schema_path), "money_columns.json"))
    keys = permission_keys(args.erp_json)
    files = generate(keys)
    out = pathlib.Path(args.out) if args.out else core / "fixtures"
    texts = {name: render(tables) for name, tables in files.items()}
    problems = []
    if args.verify:
        base = files["mustermann.json"]
        for name in ("empty_company.json", "mustermann.json"):
            problems += ["%s: %s" % (name, p) for p in check_books(database(SCHEMA, [files[name]]))]
        for name in sorted(files):
            if name.startswith("scenario_"):
                problems += ["%s: %s" % (name, p) for p in check_books(database(SCHEMA, [base, files[name]]))]
        for name, text in texts.items():
            problems += check_privacy(text, name)
        total = sum(len(rows) for rows in base.values())
        print("mustermann.json: %d tables, %d rows" % (len(base), total))
        if problems:
            print("\n".join(problems))
            return 1
        print("the books are right: G1, G2, G3, the documents, the receivables, the payables, the assets")
    if args.check:
        for name, text in texts.items():
            path = out / name
            if not path.exists() or path.read_text(encoding="utf-8") != text:
                problems.append(name)
        if out.exists():
            for name in sorted(os.listdir(out)):
                if name.endswith(".json") and name not in texts and name != "permission_keys.json":
                    problems.append(name + " (nothing writes it)")
        if problems:
            print("not what scripts/azerp_fixtures.py writes:", ", ".join(problems))
            return 1
        print("%s: %d files, as the generator writes them" % (out, len(texts)))
        return 0
    if not args.verify or not problems:
        out.mkdir(parents=True, exist_ok=True)
        for name, text in texts.items():
            (out / name).write_text(text, encoding="utf-8")
            print("%-28s %8d bytes %6d rows" % (name, len(text.encode("utf-8")), sum(len(r) for r in files[name].values())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
