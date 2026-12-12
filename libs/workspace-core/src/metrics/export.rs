//! Taking data out and bringing a dashboard in: the numbers of one panel as CSV, and a dashboard as
//! JSON (to copy to another workspace or to keep). What is read in is checked against the caps; a file
//! that is too big, of a newer version, or not a dashboard is refused with words, never half taken.

use azlin_metrics::{Answer, Time, Unit};
use serde::{Deserialize, Serialize};

use crate::{
    metrics::{
        dashboard::Dashboard,
        saved::check_shape,
    },
    words::{Outcome, Words},
};

/// The most bytes of a dashboard file that are read (256 KiB).
pub const IMPORT_MAX_BYTES: usize = 256 * 1024;
/// The most rows of a CSV file: past it the file stops and says so.
pub const CSV_ROWS_MAX: usize = 200_000;
/// The version of the dashboard file.
pub const DASHBOARD_FORMAT: u32 = 1;

/// A time as people write it, with no locale: `(year, month, day, hour, minute, second)`.
#[must_use]
pub fn civil(t: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // the days of the civil calendar (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (secs / 3600) as u32, (secs % 3600 / 60) as u32, (secs % 60) as u32)
}

/// `2026-12-09T14:32:00Z`.
#[must_use]
pub fn iso(t: Time) -> String {
    let (y, m, d, h, mi, s) = civil(i64::try_from(t).unwrap_or(i64::MAX));
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// What a CSV export gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Csv {
    pub text: String,
    pub rows: usize,
    /// The file stops at [`CSV_ROWS_MAX`] rows.
    pub cut: bool,
}

fn quoted(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// The values of an answer as CSV (RFC 4180): `time,series,value,unit`, one row per point, one
/// series after the other, the time in UTC. A cell that starts with `=`, `+`, `-` or `@` gets a
/// quote in front, so a spreadsheet does not take a label for a formula.
#[must_use]
pub fn csv(answer: &Answer, unit: Unit) -> Csv {
    let mut text = String::from("time,series,value,unit\r\n");
    let mut rows = 0usize;
    let mut cut = false;
    let unit_text = unit.suffix().trim();
    'lines: for line in &answer.lines {
        let series = line.key.text();
        let safe = if series.starts_with(['=', '+', '-', '@']) { format!("'{series}") } else { series };
        let series = quoted(&safe);
        for p in &line.points {
            if rows >= CSV_ROWS_MAX {
                cut = true;
                break 'lines;
            }
            text.push_str(&format!("{},{},{},{}\r\n", iso(p.t), series, p.v, unit_text));
            rows += 1;
        }
    }
    Csv { text, rows, cut }
}

#[derive(Serialize, Deserialize)]
struct File {
    azworkspace: String,
    format: u32,
    dashboard: Dashboard,
}

/// A dashboard as JSON text.
#[must_use]
pub fn dashboard_json(dashboard: &Dashboard) -> String {
    let file = File { azworkspace: "dashboard".to_string(), format: DASHBOARD_FORMAT, dashboard: dashboard.clone() };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// A dashboard from JSON text.
///
/// # Errors
///
/// `azworkspace-monitor-import-too-big`, `azworkspace-monitor-import-newer`,
/// `azworkspace-monitor-import-invalid`, or the words of the cap or the panel that is not fit.
pub fn import_dashboard(text: &str) -> Outcome<Dashboard> {
    if text.len() > IMPORT_MAX_BYTES {
        return Err(Words::new("azworkspace-monitor-import-too-big").arg("max", IMPORT_MAX_BYTES / 1024));
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| Words::new("azworkspace-monitor-import-invalid"))?;
    if value.get("azworkspace").and_then(serde_json::Value::as_str) != Some("dashboard") {
        return Err(Words::new("azworkspace-monitor-import-invalid"));
    }
    if value.get("format").and_then(serde_json::Value::as_u64).is_some_and(|f| f > u64::from(DASHBOARD_FORMAT)) {
        return Err(Words::new("azworkspace-monitor-import-newer"));
    }
    let file: File = serde_json::from_value(value).map_err(|_| Words::new("azworkspace-monitor-import-invalid"))?;
    check_shape(&file.dashboard)?;
    let mut dashboard = file.dashboard;
    dashboard.shipped = false;
    Ok(dashboard)
}
