//! Dashboards as data: a dashboard is ordered rows, a row is panels, a panel is a title, a query, a
//! way to draw it, thresholds and a unit. The shipped dashboards are made by [`crate::metrics::defaults`];
//! the ones a user makes live in the saved workspace.

use azlin_metrics::{model::unit_of, Query, Unit};
use serde::{Deserialize, Serialize};

use crate::{checks::Level, metrics::num::Num};

/// A title: the key of its words (a shipped panel), or text the user typed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Title {
    Key(String),
    Text(String),
}

/// How a panel is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PanelKind {
    Line,
    Area,
    Bar,
    /// The newest value on a dial, with the thresholds as bands.
    Gauge,
    /// The newest value as a big number.
    Stat,
    /// A strip per series that is green, yellow or red over time.
    StateTimeline,
}

impl PanelKind {
    /// Every kind, in the order of the menu.
    pub const ALL: [PanelKind; 6] = [PanelKind::Line, PanelKind::Area, PanelKind::Bar, PanelKind::Gauge, PanelKind::Stat, PanelKind::StateTimeline];

    /// A short stable name.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            PanelKind::Line => "line",
            PanelKind::Area => "area",
            PanelKind::Bar => "bar",
            PanelKind::Gauge => "gauge",
            PanelKind::Stat => "stat",
            PanelKind::StateTimeline => "state",
        }
    }

    /// The key of the words of the kind.
    #[must_use]
    pub fn words_key(self) -> String {
        format!("azworkspace-panel-kind-{}", self.code())
    }

    /// The kind of a short name.
    #[must_use]
    pub fn from_code(code: &str) -> Option<PanelKind> {
        PanelKind::ALL.iter().copied().find(|k| k.code() == code)
    }

    /// The material icon of the kind.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            PanelKind::Line => "show_chart",
            PanelKind::Area => "area_chart",
            PanelKind::Bar => "bar_chart",
            PanelKind::Gauge => "speed",
            PanelKind::Stat => "pin",
            PanelKind::StateTimeline => "view_timeline",
        }
    }
}

/// A limit drawn on a panel as a line (or a band on a gauge).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Threshold {
    pub value: Num,
    /// The level a value past the limit has.
    pub level: Level,
    /// The limit counts below the value (a certificate with few days left) and not above it.
    #[serde(default)]
    pub below: bool,
}

/// One panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    /// Unique in its dashboard.
    pub id: String,
    pub title: Title,
    pub query: Query,
    pub kind: PanelKind,
    #[serde(default)]
    pub thresholds: Vec<Threshold>,
    /// The unit; `None` takes the unit of the metric.
    #[serde(default)]
    pub unit: Option<Unit>,
}

impl Panel {
    /// The unit the values are shown in.
    #[must_use]
    pub fn unit(&self) -> Unit {
        self.unit.unwrap_or_else(|| unit_of(&self.query.name))
    }
}

/// A row of panels. A wide window draws them side by side, a phone one under the other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub panels: Vec<Panel>,
}

/// A dashboard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dashboard {
    /// `servers` for a shipped one, `user-3` for one the user made.
    pub id: String,
    pub title: Title,
    pub rows: Vec<Row>,
    /// A shipped dashboard cannot be changed: whoever changes one gets a copy ([`super::saved::Monitor::own_copy`]).
    #[serde(default)]
    pub shipped: bool,
    /// The shipped dashboard that this one is made from: it stands where that one stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

impl Dashboard {
    /// How many panels.
    #[must_use]
    pub fn panel_count(&self) -> usize {
        self.rows.iter().map(|r| r.panels.len()).sum()
    }

    /// The panel with the id.
    #[must_use]
    pub fn panel(&self, id: &str) -> Option<&Panel> {
        self.rows.iter().flat_map(|r| &r.panels).find(|p| p.id == id)
    }
}
