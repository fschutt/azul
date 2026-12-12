//! The record files of the old AzERP, read tolerantly.
//!
//! The old app keeps one JSON file per record (`erp/assets/<uuid>.json`, and four more folders).
//! This module reads them without the app's model: every kind has a small reading type that takes
//! what the file says and refuses what it cannot take, with a sentence. A file it refuses is
//! reported and left where it is; it never stops the others.
//!
//! The rules are the rules of the app's `store.rs` and `model.rs`: which keys are records
//! ([`parse_key`]), a `format` and a `version` in front of every file, a file of a newer version is
//! left alone, an id that is not the name of its file is refused, money is a decimal string with at
//! most two decimals (never a JSON float), days are `YYYY-MM-DD`.
//!
//! The result is rows in the form a scene's tables have: one JSON object per row, the column names
//! of the asset tables of the registry, so that the migration and the sample load go through the
//! same insertion ([`super::insert_rows`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use azul_erp_core::limits::MAX_TEXT_BYTES;

/// The app's folder in the data tree.
pub const APP_FOLDER: &str = "erp";

/// The newest file version this reads.
pub const VERSION: u64 = 1;

/// The five kinds of record, in the order their tables can be written: a row only points at rows
/// of the kinds before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// `asset_categories`
    Category,
    /// `asset_locations`
    Location,
    /// `fixed_assets`
    Asset,
    /// `maintenance_logs`
    Maintenance,
    /// `asset_checkouts`
    Checkout,
}

impl Kind {
    /// Every kind, in the order of writing.
    pub const ALL: [Kind; 5] = [Kind::Category, Kind::Location, Kind::Asset, Kind::Maintenance, Kind::Checkout];

    /// The folder of its files under `erp/`.
    #[must_use]
    pub fn folder(self) -> &'static str {
        match self {
            Kind::Category => "categories",
            Kind::Location => "locations",
            Kind::Asset => "assets",
            Kind::Maintenance => "maintenance",
            Kind::Checkout => "checkouts",
        }
    }

    /// The `format` its files carry.
    #[must_use]
    pub fn format(self) -> &'static str {
        match self {
            Kind::Category => "azerp.category",
            Kind::Location => "azerp.location",
            Kind::Asset => "azerp.asset",
            Kind::Maintenance => "azerp.maintenance",
            Kind::Checkout => "azerp.checkout",
        }
    }

    /// The table its records are rows of.
    #[must_use]
    pub fn table(self) -> &'static str {
        match self {
            Kind::Category => "asset_categories",
            Kind::Location => "asset_locations",
            Kind::Asset => "fixed_assets",
            Kind::Maintenance => "maintenance_logs",
            Kind::Checkout => "asset_checkouts",
        }
    }

    /// What `count` records of the kind are called: `1 asset`, `5 categories`.
    #[must_use]
    pub fn noun(self, count: usize) -> &'static str {
        match (self, count == 1) {
            (Kind::Category, true) => "category",
            (Kind::Category, false) => "categories",
            (Kind::Location, true) => "location",
            (Kind::Location, false) => "locations",
            (Kind::Asset, true) => "asset",
            (Kind::Asset, false) => "assets",
            (Kind::Maintenance, true) => "maintenance entry",
            (Kind::Maintenance, false) => "maintenance entries",
            (Kind::Checkout, true) => "check-out",
            (Kind::Checkout, false) => "check-outs",
        }
    }
}

/// What `key` names: a record's kind and id, or `None` for any other file (the settings, an export,
/// a change file, a folder this version does not know, an id with characters an id never has).
#[must_use]
pub fn parse_key(key: &str) -> Option<(Kind, String)> {
    let mut parts = key.split('/');
    let (app, folder, file) = (parts.next()?, parts.next()?, parts.next()?);
    if app != APP_FOLDER || parts.next().is_some() {
        return None;
    }
    let kind = Kind::ALL.into_iter().find(|k| k.folder() == folder)?;
    let id = file.strip_suffix(".json")?;
    let valid = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then(|| (kind, id.to_string()))
}

/// A record that was read: the file it came from and its row.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    /// The key of the file.
    pub file: String,
    /// The id of the record.
    pub id: String,
    /// The row, by column name.
    pub row: Map<String, Value>,
}

/// What reading the files gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Records {
    /// The records, by kind, in the order of their ids.
    pub read: BTreeMap<Kind, Vec<Read>>,
    /// The files that were left out: the key and the reason.
    pub skipped: Vec<(String, String)>,
    /// What was changed to make a record fit, one sentence each.
    pub notes: Vec<String>,
}

impl Records {
    /// How many records were read.
    #[must_use]
    pub fn total(&self) -> usize {
        self.read.values().map(Vec::len).sum()
    }

    /// The records of `kind`.
    #[must_use]
    pub fn of(&self, kind: Kind) -> &[Read] {
        self.read.get(&kind).map_or(&[][..], Vec::as_slice)
    }
}

/// Reads every record file of `files` (`(key, bytes)`). Files that are no records are passed over.
#[must_use]
pub fn read_files(files: &[(String, Vec<u8>)]) -> Records {
    let mut out = Records::default();
    let mut ordered: Vec<&(String, Vec<u8>)> = files.iter().collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0));
    for (key, bytes) in ordered {
        let Some((kind, id)) = parse_key(key) else { continue };
        match read_one(kind, &id, bytes) {
            Ok(row) => out.read.entry(kind).or_default().push(Read { file: key.clone(), id, row }),
            Err(why) => out.skipped.push((key.clone(), why)),
        }
    }
    resolve(&mut out);
    out
}

/// One file as a row.
fn read_one(kind: Kind, id: &str, bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let text = String::from_utf8_lossy(bytes);
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("not a JSON file ({e})"))?;
    if value.get("format").and_then(Value::as_str) != Some(kind.format()) {
        return Err("not an AzERP record of this kind".to_string());
    }
    let version = value.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version > VERSION {
        return Err(format!("written by a newer AzERP (version {version}); left alone"));
    }
    let wrong = |e: serde_json::Error| format!("a field is wrong ({e})");
    let row = match kind {
        Kind::Category => category(serde_json::from_value::<CategoryDto>(value).map_err(wrong)?)?,
        Kind::Location => location(serde_json::from_value::<LocationDto>(value).map_err(wrong)?)?,
        Kind::Asset => asset(serde_json::from_value::<AssetDto>(value).map_err(wrong)?)?,
        Kind::Maintenance => maintenance(serde_json::from_value::<MaintenanceDto>(value).map_err(wrong)?)?,
        Kind::Checkout => checkout(serde_json::from_value::<CheckoutDto>(value).map_err(wrong)?)?,
    };
    if row.get("id").and_then(Value::as_str) != Some(id) {
        return Err("its id is not its file's name".to_string());
    }
    for (column, value) in &row {
        if value.as_str().is_some_and(|t| t.len() > MAX_TEXT_BYTES) {
            return Err(format!("the text of {column} is over {MAX_TEXT_BYTES} bytes"));
        }
    }
    Ok(row)
}

// ==== What a file says ====

#[derive(Deserialize)]
struct CategoryDto {
    id: String,
    name: String,
    #[serde(default)]
    useful_life_years: u32,
    #[serde(default)]
    depreciation_method: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Deserialize)]
struct LocationDto {
    id: String,
    name: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Deserialize)]
struct AssetDto {
    id: String,
    asset_number: String,
    name: String,
    #[serde(default)]
    category_id: Option<String>,
    #[serde(default)]
    location_id: Option<String>,
    #[serde(default)]
    serial_number: Option<String>,
    acquisition_date: String,
    acquisition_cost: String,
    #[serde(default)]
    residual_value: Option<String>,
    useful_life_years: u32,
    #[serde(default)]
    depreciation_method: Option<String>,
    #[serde(default)]
    declining_rate_bp: u32,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    custodian: Option<String>,
    #[serde(default)]
    maintenance_interval_months: u32,
    #[serde(default)]
    disposal_date: Option<String>,
    #[serde(default)]
    disposal_amount: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Deserialize)]
struct MaintenanceDto {
    id: String,
    asset_id: String,
    date: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    cost: Option<String>,
    #[serde(default)]
    performed_by: Option<String>,
}

#[derive(Deserialize)]
struct CheckoutDto {
    id: String,
    asset_id: String,
    custodian: String,
    checked_out: String,
    #[serde(default)]
    due_date: Option<String>,
    #[serde(default)]
    checked_in: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

// ==== The codes of the files ====

static METHODS: [&str; 2] = ["STRAIGHT_LINE", "DECLINING_BALANCE"];
static STATUSES: [&str; 5] = ["IN_USE", "IN_STORAGE", "CHECKED_OUT", "IN_REPAIR", "DISPOSED"];
static MAINTENANCE_KINDS: [&str; 5] = ["SERVICE", "INSPECTION", "REPAIR", "CALIBRATION", "OTHER"];

/// A code of the files: one of `allowed`, or the default when the file leaves it out.
fn code(given: Option<&str>, allowed: &[&str], default: &str, what: &str) -> Result<String, String> {
    match given {
        None => Ok(default.to_string()),
        Some(text) if allowed.contains(&text) => Ok(text.to_string()),
        Some(_) => Err(format!("a field is wrong (the {what} is none of {})", allowed.join(", "))),
    }
}

/// An optional text: empty is nothing.
fn optional(text: Option<String>) -> Value {
    match text {
        Some(t) if !t.is_empty() => Value::String(t),
        _ => Value::Null,
    }
}

/// An optional reference (an id).
fn reference(text: Option<String>) -> Value {
    match text.map(|t| t.trim().to_string()) {
        Some(t) if !t.is_empty() => Value::String(t),
        _ => Value::Null,
    }
}

fn row(value: Value) -> Result<Map<String, Value>, String> {
    match value {
        Value::Object(map) => Ok(map),
        _ => Err("the record is not an object".to_string()),
    }
}

fn category(dto: CategoryDto) -> Result<Map<String, Value>, String> {
    row(json!({
        "id": dto.id,
        "name": dto.name,
        "useful_life_years": dto.useful_life_years,
        "depreciation_method": code(dto.depreciation_method.as_deref(), &METHODS, "STRAIGHT_LINE", "depreciation method")?,
        "notes": optional(dto.notes),
    }))
}

fn location(dto: LocationDto) -> Result<Map<String, Value>, String> {
    row(json!({
        "id": dto.id,
        "name": dto.name,
        "address": optional(dto.address),
        "notes": optional(dto.notes),
    }))
}

fn asset(dto: AssetDto) -> Result<Map<String, Value>, String> {
    let cost = amount(&dto.acquisition_cost)?;
    let residual = dto.residual_value.as_deref().map(amount).transpose()?.unwrap_or(0);
    let disposal_date = match dto.disposal_date.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(text) => Value::String(day(text)?),
        None => Value::Null,
    };
    let disposal_amount = match dto.disposal_amount.as_deref().map(amount).transpose()? {
        Some(0) | None if disposal_date.is_null() => Value::Null,
        Some(cents) => Value::from(cents),
        None => Value::from(0),
    };
    row(json!({
        "id": dto.id,
        "asset_number": dto.asset_number,
        "name": dto.name,
        "category_id": reference(dto.category_id),
        "location_id": reference(dto.location_id),
        "serial_number": optional(dto.serial_number),
        "acquisition_date": day(&dto.acquisition_date)?,
        "acquisition_cost": cost,
        "residual_value": residual,
        "useful_life_years": dto.useful_life_years,
        "depreciation_method": code(dto.depreciation_method.as_deref(), &METHODS, "STRAIGHT_LINE", "depreciation method")?,
        "declining_rate_bp": dto.declining_rate_bp,
        "status": code(dto.status.as_deref(), &STATUSES, "IN_USE", "status")?,
        "custodian": optional(dto.custodian),
        "maintenance_interval_months": dto.maintenance_interval_months,
        "disposal_date": disposal_date,
        "disposal_amount": disposal_amount,
        "notes": optional(dto.notes),
        // nothing was depreciated in the books yet: the book value is the cost
        "book_value": cost,
        "accumulated_depreciation": 0,
    }))
}

fn maintenance(dto: MaintenanceDto) -> Result<Map<String, Value>, String> {
    row(json!({
        "id": dto.id,
        "asset_id": dto.asset_id,
        "maintenance_date": day(&dto.date)?,
        "kind": code(dto.kind.as_deref(), &MAINTENANCE_KINDS, "SERVICE", "kind")?,
        "description": dto.description.unwrap_or_default(),
        "cost": dto.cost.as_deref().map(amount).transpose()?.unwrap_or(0),
        "performed_by": optional(dto.performed_by),
    }))
}

fn checkout(dto: CheckoutDto) -> Result<Map<String, Value>, String> {
    let optional_day = |text: &Option<String>| -> Result<Value, String> {
        match text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => Ok(Value::String(day(t)?)),
            None => Ok(Value::Null),
        }
    };
    row(json!({
        "id": dto.id,
        "asset_id": dto.asset_id,
        "custodian": dto.custodian,
        "checked_out": day(&dto.checked_out)?,
        "due_date": optional_day(&dto.due_date)?,
        "checked_in": optional_day(&dto.checked_in)?,
        "note": optional(dto.note),
    }))
}

// ==== Money and days ====

/// A day of a file: `2026-01-15` (a month or a day of one digit is read, and written with two).
fn day(text: &str) -> Result<String, String> {
    let t = text.trim();
    let bad = || format!("a field is wrong (\"{t}\" is not a day, YYYY-MM-DD)");
    let mut parts = t.split('-');
    let (Some(year), Some(month), Some(day), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(bad());
    };
    let digits = |s: &str, most: usize| !s.is_empty() && s.len() <= most && s.bytes().all(|b| b.is_ascii_digit());
    if year.len() != 4 || !digits(year, 4) || !digits(month, 2) || !digits(day, 2) {
        return Err(bad());
    }
    let (year, month, day): (u32, u32, u32) = match (year.parse(), month.parse(), day.parse()) {
        (Ok(y), Ok(m), Ok(d)) => (y, m, d),
        _ => return Err(bad()),
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(bad()),
    };
    if day == 0 || day > last {
        return Err(bad());
    }
    Ok(format!("{year:04}-{month:02}-{day:02}"))
}

/// An amount of a file in minor units: `1596.64`, `-0.50`, also `12` and `12.5`. Never a float.
fn amount(text: &str) -> Result<i64, String> {
    let t = text.trim();
    let bad = || format!("a field is wrong (\"{t}\" is not an amount, like 1596.64)");
    let (negative, body) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if int.is_empty() || !digits(int) || !digits(frac) || frac.len() > 2 {
        return Err(bad());
    }
    let major: i64 = int.parse().map_err(|_| bad())?;
    let minor: i64 = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().map_err(|_| bad())? * 10,
        _ => frac.parse::<i64>().map_err(|_| bad())?,
    };
    let cents = major.checked_mul(100).and_then(|m| m.checked_add(minor)).ok_or_else(bad)?;
    Ok(if negative { -cents } else { cents })
}

// ==== What the records say about each other ====

/// The checks across records: an asset number is used once, an asset points at a category and a
/// location that are there, a log entry and a check-out belong to an asset that is there. The
/// database has foreign keys, so a record that points at nothing is not written as it is.
fn resolve(records: &mut Records) {
    let ids = |records: &Records, kind: Kind| -> BTreeSet<String> { records.of(kind).iter().map(|r| r.id.clone()).collect() };
    let categories = ids(records, Kind::Category);
    let locations = ids(records, Kind::Location);

    // an asset number is used once: the first file (in the order of the keys) keeps it
    let mut numbers: BTreeMap<String, String> = BTreeMap::new();
    let mut dropped: Vec<(String, String)> = Vec::new();
    if let Some(assets) = records.read.get_mut(&Kind::Asset) {
        assets.retain(|r| {
            let number = r.row.get("asset_number").and_then(Value::as_str).unwrap_or_default().to_string();
            match numbers.get(&number) {
                Some(first) => {
                    dropped.push((r.file.clone(), format!("the number {number} is the number of {first} already")));
                    false
                }
                None => {
                    numbers.insert(number, r.file.clone());
                    true
                }
            }
        });
    }
    records.skipped.append(&mut dropped);

    let mut notes: Vec<String> = Vec::new();
    for r in records.read.get_mut(&Kind::Asset).into_iter().flatten() {
        for (column, known, what) in [("category_id", &categories, "category"), ("location_id", &locations, "location")] {
            let missing = r.row.get(column).and_then(Value::as_str).filter(|id| !known.contains(*id)).map(str::to_string);
            if let Some(id) = missing {
                notes.push(format!("{}: the {what} {id} is not there; the asset has none", r.file));
                r.row.insert(column.to_string(), Value::Null);
            }
        }
    }
    records.notes.append(&mut notes);

    let assets = ids(records, Kind::Asset);
    let mut orphans: Vec<(String, String)> = Vec::new();
    for kind in [Kind::Maintenance, Kind::Checkout] {
        if let Some(list) = records.read.get_mut(&kind) {
            list.retain(|r| {
                let asset = r.row.get("asset_id").and_then(Value::as_str).unwrap_or_default();
                let there = assets.contains(asset);
                if !there {
                    orphans.push((r.file.clone(), format!("its asset {asset} is not among the records")));
                }
                there
            });
        }
    }
    records.skipped.append(&mut orphans);
    records.skipped.sort();
    records.read.retain(|_, list| !list.is_empty());
}

#[cfg(test)]
#[path = "records_test.rs"]
mod records_test;
