//! What the workspace file keeps of the monitor: the settings, the dashboards the user made, the rules
//! the user made, changed or turned off, and the state of the alerts. (The numbers themselves are in a ring
//! file of their own, next to the workspace file.) Every operation here is a plain function on the
//! data: the app calls it and saves.
//!
//! The shipped dashboards and rules are not saved. They are generated, so a new version can improve
//! them; only what the user changed about a rule is kept, and the choice "off".

use azlin_metrics::{retention::TIERS, Key, Limits, Retention};
use serde::{Deserialize, Serialize};

use crate::{
    metrics::{
        alerts::{AlertState, Rule},
        dashboard::{Dashboard, Panel, Row, Title},
        defaults, rules,
    },
    words::{Outcome, Words},
};

/// The caps of what a user can make.
pub struct EditLimits {
    pub dashboards: usize,
    pub rows: usize,
    pub panels_per_row: usize,
    pub panels: usize,
    pub title_chars: usize,
    pub thresholds: usize,
    pub filters: usize,
    pub rules: usize,
    /// The servers (domains, websites) a rule can name.
    pub scope: usize,
}

/// The caps (one place).
pub static LIMITS: EditLimits = EditLimits { dashboards: 20, rows: 30, panels_per_row: 4, panels: 60, title_chars: 60, thresholds: 6, filters: 8, rules: 50, scope: 50 };

/// The layout of the saved part.
pub const FORMAT: u32 = 1;

/// The choices of the Graphs and Alerts tabs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How long a raw point (one a minute) is kept, in seconds. The default is [`TIERS`]; a value is
    /// brought into its bounds ([`Settings::retention`]).
    pub raw_keep: u64,
    pub mid_keep: u64,
    pub long_keep: u64,
    /// The graphs are drawn again this often while the window is open, in seconds; 0 is never.
    pub refresh_seconds: u32,
    /// The app looks at the servers this often while it runs, in seconds.
    pub look_seconds: u32,
    /// An alert that fires, and a server that does not answer, are told as a notification of the system too.
    pub tell: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { raw_keep: TIERS[0].keep, mid_keep: TIERS[1].keep, long_keep: TIERS[2].keep, refresh_seconds: 30, look_seconds: 60, tell: true }
    }
}

/// The refresh times the page offers, in seconds (0 is "off").
pub static REFRESH_CHOICES: [u32; 5] = [0, 10, 30, 60, 300];

impl Settings {
    /// The tiers these settings make, with the names of those that were brought into their bounds.
    #[must_use]
    pub fn retention(&self) -> (Retention, Vec<&'static str>) {
        Retention::checked(self.raw_keep, self.mid_keep, self.long_keep)
    }
}

/// Which way a panel moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Left,
    Right,
}

/// Where a panel is put down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Before the panel with this id, in its row.
    Before(String),
    /// After the panel with this id, in its row.
    After(String),
    /// In a row of its own, before the row with this number; behind the last row when there is none.
    Row(usize),
}

/// The saved part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Monitor {
    pub format: u32,
    pub settings: Settings,
    /// The dashboards the user made.
    pub dashboards: Vec<Dashboard>,
    /// The rules the user made.
    pub custom_rules: Vec<Rule>,
    /// The shipped rules the user changed, by their id. (`off` says which are off.)
    pub changed: Vec<Rule>,
    /// The ids of the shipped rules that are turned off.
    pub off: Vec<String>,
    pub alerts: AlertState,
    /// The next number for an id.
    pub counter: u64,
}

impl Default for Monitor {
    fn default() -> Monitor {
        Monitor { format: FORMAT, settings: Settings::default(), dashboards: Vec::new(), custom_rules: Vec::new(), changed: Vec::new(), off: Vec::new(), alerts: AlertState::default(), counter: 1 }
    }
}

impl Monitor {
    /// Nothing is chosen or kept: the workspace file leaves the whole part out.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Monitor::default()
    }
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

fn no_such(key: &str) -> Words {
    Words::new(key)
}

/// A panel is fit to be saved: a valid metric name, labels and caps.
///
/// # Errors
///
/// The words that say what is wrong.
pub fn validate_panel(panel: &Panel) -> Outcome<()> {
    let limits = Limits::default();
    if Key::new(&panel.query.name, &[], &limits).is_err() {
        return Err(Words::new("azworkspace-monitor-metric-invalid"));
    }
    if panel.query.filters.len() > LIMITS.filters || panel.query.by.as_ref().is_some_and(|b| b.len() > LIMITS.filters) {
        return Err(limit("azworkspace-monitor-limit-filters", LIMITS.filters));
    }
    if panel.thresholds.len() > LIMITS.thresholds {
        return Err(limit("azworkspace-monitor-limit-thresholds", LIMITS.thresholds));
    }
    if let Title::Text(text) = &panel.title {
        if text.chars().count() > LIMITS.title_chars {
            return Err(limit("azworkspace-monitor-limit-title", LIMITS.title_chars));
        }
    }
    Ok(())
}

fn title_ok(text: &str) -> Outcome<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Words::new("azworkspace-monitor-title-empty"));
    }
    if text.chars().count() > LIMITS.title_chars {
        return Err(limit("azworkspace-monitor-limit-title", LIMITS.title_chars));
    }
    Ok(text.chars().filter(|c| !c.is_control()).collect())
}

impl Monitor {
    pub(super) fn next_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.counter);
        self.counter += 1;
        id
    }

    /// The shipped rules (as the user changed them; those that are off say so) and the rules the user made.
    #[must_use]
    pub fn rules(&self) -> Vec<Rule> {
        let mut all = rules::default_rules();
        for rule in &mut all {
            if let Some(changed) = self.changed.iter().find(|changed| changed.id == rule.id) {
                *rule = changed.clone();
            }
            rule.enabled = !self.off.contains(&rule.id);
        }
        all.extend(self.custom_rules.iter().cloned());
        all
    }

    /// Turns a rule on or off.
    pub fn set_rule_enabled(&mut self, id: &str, on: bool) {
        if let Some(rule) = self.custom_rules.iter_mut().find(|r| r.id == id) {
            rule.enabled = on;
            if on {
                // It may wait longer than the minutes are kept since it was switched off.
                self.set_keep(self.settings.raw_keep, self.settings.mid_keep, self.settings.long_keep);
            }
            return;
        }
        self.off.retain(|o| o != id);
        if !on && rules::DEFAULTS.iter().any(|d| d.id == id) {
            self.off.push(id.to_string());
        }
    }

    /// Every dashboard: the shipped ones, then the user's.
    #[must_use]
    pub fn all_dashboards(&self) -> Vec<Dashboard> {
        let mut all = defaults::shipped();
        all.extend(self.dashboards.iter().cloned());
        all
    }

    /// One dashboard.
    #[must_use]
    pub fn dashboard(&self, id: &str) -> Option<Dashboard> {
        defaults::shipped_by_id(id).or_else(|| self.dashboards.iter().find(|d| d.id == id).cloned())
    }

    fn user_mut(&mut self, id: &str) -> Outcome<&mut Dashboard> {
        if defaults::IDS.contains(&id) {
            return Err(no_such("azworkspace-monitor-shipped"));
        }
        self.dashboards.iter_mut().find(|d| d.id == id).ok_or_else(|| no_such("azworkspace-monitor-no-dashboard"))
    }

    fn room_for_dashboard(&self) -> Outcome<()> {
        if self.dashboards.len() >= LIMITS.dashboards {
            return Err(limit("azworkspace-monitor-limit-dashboards", LIMITS.dashboards));
        }
        Ok(())
    }

    /// A new, empty dashboard of the user's.
    ///
    /// # Errors
    ///
    /// The title is empty or too long, or there are too many dashboards.
    pub fn add_dashboard(&mut self, title: &str) -> Outcome<String> {
        self.room_for_dashboard()?;
        let text = title_ok(title)?;
        let id = self.next_id("user");
        self.dashboards.push(Dashboard { id: id.clone(), title: Title::Text(text), rows: Vec::new(), shipped: false, from: None });
        Ok(id)
    }

    /// Puts a dashboard that was imported into the user's own (it gets a new id).
    ///
    /// # Errors
    ///
    /// Too many dashboards, or a panel that is not fit.
    pub fn add_imported(&mut self, mut dashboard: Dashboard) -> Outcome<String> {
        self.room_for_dashboard()?;
        check_shape(&dashboard)?;
        let id = self.next_id("user");
        dashboard.id = id.clone();
        dashboard.shipped = false;
        // the ids of the panels are the file's: they could meet the ones made here
        for row in &mut dashboard.rows {
            for panel in &mut row.panels {
                panel.id = self.next_id("p");
            }
        }
        self.dashboards.push(dashboard);
        Ok(id)
    }

    /// A copy of a dashboard (a shipped one too) that the user owns.
    ///
    /// # Errors
    ///
    /// No such dashboard, or too many.
    pub fn duplicate(&mut self, id: &str, copy_title: &str) -> Outcome<String> {
        self.room_for_dashboard()?;
        let mut copy = self.dashboard(id).ok_or_else(|| no_such("azworkspace-monitor-no-dashboard"))?;
        let new_id = self.next_id("user");
        copy.from = if copy.shipped { Some(copy.id) } else { copy.from };
        copy.id = new_id.clone();
        copy.shipped = false;
        copy.title = Title::Text(title_ok(copy_title)?);
        self.dashboards.push(copy);
        Ok(new_id)
    }

    /// The dashboard that a change of `id` goes to: itself when it is the user's, else a copy that the user owns, called `title` (with a
    /// number when there is one of that name). The panels keep their ids.
    ///
    /// # Errors
    ///
    /// No such dashboard, or too many.
    pub fn own_copy(&mut self, id: &str, title: &str) -> Outcome<String> {
        if self.dashboards.iter().any(|d| d.id == id) {
            return Ok(id.to_string());
        }
        let is_taken = |text: &str| self.dashboards.iter().any(|d| d.title == Title::Text(text.to_string()));
        let name = std::iter::once(title.to_string()).chain((2..=LIMITS.dashboards + 1).map(|n| format!("{title} {n}"))).find(|text| !is_taken(text)).unwrap_or_else(|| title.to_string());
        self.duplicate(id, &name)
    }

    /// Changes the title of a dashboard of the user's.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, or the title is not fit.
    pub fn rename(&mut self, id: &str, title: &str) -> Outcome<()> {
        let text = title_ok(title)?;
        self.user_mut(id)?.title = Title::Text(text);
        Ok(())
    }

    /// Removes a dashboard of the user's.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there.
    pub fn delete(&mut self, id: &str) -> Outcome<()> {
        self.user_mut(id)?;
        self.dashboards.retain(|d| d.id != id);
        Ok(())
    }

    /// Adds a panel to a dashboard of the user's: at the end of row `row` (a row number that is not
    /// there makes a new row at the end). The panel gets an id of its own.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, the panel is not fit, or a cap is hit.
    pub fn add_panel(&mut self, dashboard: &str, row: Option<usize>, mut panel: Panel) -> Outcome<String> {
        validate_panel(&panel)?;
        let id = self.next_id("p");
        let d = self.user_mut(dashboard)?;
        if d.panel_count() >= LIMITS.panels {
            return Err(limit("azworkspace-monitor-limit-panels", LIMITS.panels));
        }
        panel.id = id.clone();
        match row.filter(|r| *r < d.rows.len() && d.rows[*r].panels.len() < LIMITS.panels_per_row) {
            Some(r) => d.rows[r].panels.push(panel),
            None => {
                if d.rows.len() >= LIMITS.rows {
                    return Err(limit("azworkspace-monitor-limit-rows", LIMITS.rows));
                }
                d.rows.push(Row { panels: vec![panel] });
            }
        }
        Ok(id)
    }

    /// Replaces the panel that has the same id.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, the panel is not there or not fit.
    pub fn edit_panel(&mut self, dashboard: &str, panel: Panel) -> Outcome<()> {
        validate_panel(&panel)?;
        let d = self.user_mut(dashboard)?;
        let slot = d.rows.iter_mut().flat_map(|r| r.panels.iter_mut()).find(|p| p.id == panel.id).ok_or_else(|| no_such("azworkspace-monitor-no-panel"))?;
        *slot = panel;
        Ok(())
    }

    /// Makes a copy of a panel next to it.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, the panel is not there, or a cap is hit.
    pub fn duplicate_panel(&mut self, dashboard: &str, panel: &str) -> Outcome<String> {
        let id = self.next_id("p");
        let d = self.user_mut(dashboard)?;
        if d.panel_count() >= LIMITS.panels {
            return Err(limit("azworkspace-monitor-limit-panels", LIMITS.panels));
        }
        let (r, c) = find(d, panel).ok_or_else(|| no_such("azworkspace-monitor-no-panel"))?;
        let mut copy = d.rows[r].panels[c].clone();
        copy.id = id.clone();
        if d.rows[r].panels.len() < LIMITS.panels_per_row {
            d.rows[r].panels.insert(c + 1, copy);
        } else if d.rows.len() < LIMITS.rows {
            d.rows.insert(r + 1, Row { panels: vec![copy] });
        } else {
            return Err(limit("azworkspace-monitor-limit-rows", LIMITS.rows));
        }
        Ok(id)
    }

    /// Removes a panel (an empty row goes with it).
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, or the panel is not there.
    pub fn delete_panel(&mut self, dashboard: &str, panel: &str) -> Outcome<()> {
        let d = self.user_mut(dashboard)?;
        let (r, c) = find(d, panel).ok_or_else(|| no_such("azworkspace-monitor-no-panel"))?;
        d.rows[r].panels.remove(c);
        if d.rows[r].panels.is_empty() {
            d.rows.remove(r);
        }
        Ok(())
    }

    /// Puts a panel down somewhere else, as one drags it. A row that is empty then goes.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, a panel is not there, or the row or the dashboard is full.
    pub fn place_panel(&mut self, dashboard: &str, panel: &str, spot: &Spot) -> Outcome<()> {
        let d = self.user_mut(dashboard)?;
        let missing = || no_such("azworkspace-monitor-no-panel");
        let (r, c) = find(d, panel).ok_or_else(missing)?;
        match spot {
            Spot::Before(onto) | Spot::After(onto) if onto == panel => return Ok(()),
            Spot::Before(onto) | Spot::After(onto) => {
                let (to, _) = find(d, onto).ok_or_else(missing)?;
                if to != r && d.rows[to].panels.len() >= LIMITS.panels_per_row {
                    return Err(limit("azworkspace-monitor-limit-panels-row", LIMITS.panels_per_row));
                }
                let moved = d.rows[r].panels.remove(c);
                let (to, at) = find(d, onto).ok_or_else(missing)?;
                let at = if matches!(spot, Spot::After(_)) { at + 1 } else { at };
                d.rows[to].panels.insert(at, moved);
            }
            Spot::Row(at) => {
                let is_alone = d.rows[r].panels.len() == 1;
                if !is_alone && d.rows.len() >= LIMITS.rows {
                    return Err(limit("azworkspace-monitor-limit-rows", LIMITS.rows));
                }
                let moved = d.rows[r].panels.remove(c);
                let at = (*at).min(d.rows.len());
                d.rows.insert(at, Row { panels: vec![moved] });
            }
        }
        d.rows.retain(|row| !row.panels.is_empty());
        Ok(())
    }

    /// Moves a panel. Left and right swap it with its neighbour in the row. Up and down move it into
    /// the row above or below: a panel that is alone in its row swaps rows with the neighbour, one
    /// that is not leaves its row and makes a new one on that side.
    ///
    /// # Errors
    ///
    /// The dashboard is shipped or not there, or the panel is not there, or the rows are at their cap.
    pub fn move_panel(&mut self, dashboard: &str, panel: &str, way: Move) -> Outcome<()> {
        let d = self.user_mut(dashboard)?;
        let (r, c) = find(d, panel).ok_or_else(|| no_such("azworkspace-monitor-no-panel"))?;
        match way {
            Move::Left => {
                if c > 0 {
                    d.rows[r].panels.swap(c, c - 1);
                }
            }
            Move::Right => {
                if c + 1 < d.rows[r].panels.len() {
                    d.rows[r].panels.swap(c, c + 1);
                }
            }
            Move::Up | Move::Down => {
                let up = way == Move::Up;
                if d.rows[r].panels.len() == 1 {
                    if up && r > 0 {
                        d.rows.swap(r, r - 1);
                    } else if !up && r + 1 < d.rows.len() {
                        d.rows.swap(r, r + 1);
                    }
                } else {
                    if d.rows.len() >= LIMITS.rows {
                        return Err(limit("azworkspace-monitor-limit-rows", LIMITS.rows));
                    }
                    let moved = d.rows[r].panels.remove(c);
                    d.rows.insert(if up { r } else { r + 1 }, Row { panels: vec![moved] });
                }
            }
        }
        Ok(())
    }
}

fn find(d: &Dashboard, panel: &str) -> Option<(usize, usize)> {
    d.rows.iter().enumerate().find_map(|(r, row)| row.panels.iter().position(|p| p.id == panel).map(|c| (r, c)))
}

/// The shape of a whole dashboard against the caps (an import is checked with this).
///
/// # Errors
///
/// The words that say which cap was hit or what is not fit.
pub fn check_shape(dashboard: &Dashboard) -> Outcome<()> {
    if dashboard.rows.len() > LIMITS.rows {
        return Err(limit("azworkspace-monitor-limit-rows", LIMITS.rows));
    }
    if dashboard.panel_count() > LIMITS.panels {
        return Err(limit("azworkspace-monitor-limit-panels", LIMITS.panels));
    }
    if let Title::Text(text) = &dashboard.title {
        if text.chars().count() > LIMITS.title_chars {
            return Err(limit("azworkspace-monitor-limit-title", LIMITS.title_chars));
        }
    }
    let mut ids: Vec<&str> = Vec::new();
    for row in &dashboard.rows {
        if row.panels.len() > LIMITS.panels_per_row {
            return Err(limit("azworkspace-monitor-limit-panels-row", LIMITS.panels_per_row));
        }
        for panel in &row.panels {
            validate_panel(panel)?;
            if ids.contains(&panel.id.as_str()) {
                return Err(Words::new("azworkspace-monitor-import-invalid"));
            }
            ids.push(&panel.id);
        }
    }
    Ok(())
}
