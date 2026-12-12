//! The dashboards that ship with the app, one per part of the Workspace, made from the catalog of
//! metrics. They are generated, never saved, and cannot be changed; "Duplicate" makes a copy the
//! user owns. Every panel asks for a metric that a source gives (the tests check that).

use azlin_metrics::{model::words_key, Agg, Query, Range};

use crate::{
    checks::Level,
    metrics::{
        dashboard::{Dashboard, Panel, PanelKind, Row, Threshold, Title},
        num::Num,
    },
};

/// The ids of the shipped dashboards, in the order of the chips.
pub static IDS: [&str; 8] = ["overview", "servers", "mail", "drive", "domains", "pages", "runners", "storage"];

fn up(value: f64, level: Level) -> Threshold {
    Threshold { value: Num::of(value), level, below: false }
}

fn down(value: f64, level: Level) -> Threshold {
    Threshold { value: Num::of(value), level, below: true }
}

/// A panel whose title is the words of its metric.
fn panel(id: &str, metric: &str, kind: PanelKind) -> Panel {
    let query = Query::of(metric, Range::H24);
    Panel { id: id.to_string(), title: Title::Key(words_key(metric)), query, kind, thresholds: Vec::new(), unit: None }
}

impl Panel {
    fn agg(mut self, agg: Agg) -> Panel {
        self.query.agg = agg;
        self
    }

    fn by(mut self, labels: &[&str]) -> Panel {
        self.query = self.query.by(labels);
        self
    }

    fn limits(mut self, thresholds: &[Threshold]) -> Panel {
        self.thresholds = thresholds.to_vec();
        self
    }

    fn range(mut self, range: Range) -> Panel {
        self.query.range = range;
        self
    }

    fn titled(mut self, key: &str) -> Panel {
        self.title = Title::Key(key.to_string());
        self
    }
}

fn row(panels: Vec<Panel>) -> Row {
    Row { panels }
}

fn dash(id: &str, rows: Vec<Row>) -> Dashboard {
    Dashboard { id: id.to_string(), title: Title::Key(format!("azworkspace-dash-{id}")), rows, shipped: true }
}

fn overview() -> Dashboard {
    dash(
        "overview",
        vec![
            row(vec![
                panel("servers", "workspace.servers.count", PanelKind::Stat).agg(Agg::Last),
                panel("domains", "workspace.domains.count", PanelKind::Stat).agg(Agg::Last),
                panel("members", "workspace.members.count", PanelKind::Stat).agg(Agg::Last),
            ]),
            row(vec![panel("reach", "server.reach.down", PanelKind::StateTimeline).agg(Agg::Max), panel("units", "server.unit.failed", PanelKind::StateTimeline).agg(Agg::Max).by(&["server"])]),
            row(vec![
                panel("cpu", "server.cpu.pct", PanelKind::Line).by(&["server"]).limits(&[up(90.0, Level::Warn)]),
                panel("mem", "server.mem.used.pct", PanelKind::Line).by(&["server"]).limits(&[up(90.0, Level::Warn)]),
            ]),
            row(vec![
                panel("disk", "server.disk.used.pct", PanelKind::Gauge).agg(Agg::Max).by(&[]).limits(&[up(85.0, Level::Warn), up(95.0, Level::Fail)]),
                panel("queue", "mail.queue.length", PanelKind::Line).by(&["server"]),
            ]),
        ],
    )
}

fn servers() -> Dashboard {
    dash(
        "servers",
        vec![
            row(vec![panel("cpu", "server.cpu.pct", PanelKind::Line).by(&["server"]).limits(&[up(90.0, Level::Warn)]), panel("load", "server.load.5m", PanelKind::Line).by(&["server"])]),
            row(vec![
                panel("mem", "server.mem.used.pct", PanelKind::Area).by(&["server"]).limits(&[up(90.0, Level::Warn)]),
                panel("swap", "server.swap.used.pct", PanelKind::Line).by(&["server"]),
            ]),
            row(vec![
                panel("disk", "server.disk.used.pct", PanelKind::Gauge).agg(Agg::Max).by(&["server", "mount"]).limits(&[up(85.0, Level::Warn), up(95.0, Level::Fail)]),
                panel("inodes", "server.disk.inodes.pct", PanelKind::Line).by(&["server", "mount"]).limits(&[up(90.0, Level::Warn)]),
            ]),
            row(vec![
                panel("rx", "server.net.rx.bytes", PanelKind::Area).agg(Agg::Rate).by(&["server"]).titled("azworkspace-panel-net-in"),
                panel("tx", "server.net.tx.bytes", PanelKind::Area).agg(Agg::Rate).by(&["server"]).titled("azworkspace-panel-net-out"),
            ]),
            row(vec![
                panel("units", "server.unit.failed", PanelKind::StateTimeline).agg(Agg::Max).by(&["server", "unit"]),
                panel("reboot", "server.reboot.needed", PanelKind::StateTimeline).agg(Agg::Max).by(&["server"]),
            ]),
            row(vec![panel("reach", "server.reach.ms", PanelKind::Line).by(&["server"]), panel("journal", "server.journal.errors", PanelKind::Bar).agg(Agg::Sum).by(&["server"]).range(Range::D7)]),
            row(vec![panel("uptime", "server.uptime.seconds", PanelKind::Stat).agg(Agg::Last).by(&["server"])]),
        ],
    )
}

fn mail() -> Dashboard {
    dash(
        "mail",
        vec![
            row(vec![panel("queue", "mail.queue.length", PanelKind::Line).by(&["server"]), panel("cert", "mail.cert.days", PanelKind::Gauge).agg(Agg::Last).by(&["server"]).limits(&[down(14.0, Level::Warn), down(3.0, Level::Fail)])]),
            row(vec![panel("ports", "mail.port.closed", PanelKind::StateTimeline).agg(Agg::Max).by(&["server", "port", "from"])]),
            row(vec![panel("drift", "mail.dns.drift", PanelKind::StateTimeline).agg(Agg::Max).by(&["domain", "check"])]),
            row(vec![panel("delivered", "mail.delivered.count", PanelKind::Bar).agg(Agg::Rate).by(&["server"]).range(Range::D7), panel("failed", "mail.failed.count", PanelKind::Line).by(&["server"])]),
            row(vec![
                panel("rep-rdns", "mail.rep.rdns.failed", PanelKind::StateTimeline).agg(Agg::Max).by(&["server", "domain"]).range(Range::D7),
                panel("rep-listed", "mail.rep.listed.count", PanelKind::Line).by(&["server", "domain"]).range(Range::D7).limits(&[up(1.0, Level::Fail)]),
                panel("rep-bounce", "mail.rep.bounce.percent", PanelKind::Line).by(&["server", "domain"]).range(Range::D7).limits(&[up(2.0, Level::Warn), up(5.0, Level::Fail)]),
                panel("rep-dmarc", "mail.rep.dmarc.pass.percent", PanelKind::Line).by(&["server", "domain"]).range(Range::D7).limits(&[down(98.0, Level::Warn)]),
            ]),
        ],
    )
}

fn drive() -> Dashboard {
    dash(
        "drive",
        vec![
            row(vec![
                panel("lag", "drive.unsynced.oldest.seconds", PanelKind::Line).by(&["server"]).limits(&[up(3600.0, Level::Warn), up(86_400.0, Level::Fail)]),
                panel("failed", "drive.failed.files", PanelKind::Stat).agg(Agg::Last).by(&["server"]),
            ]),
            row(vec![panel("files", "drive.spool.files", PanelKind::Line).by(&["server"]), panel("bytes", "drive.spool.bytes", PanelKind::Area).by(&["server"])]),
            row(vec![panel("ack", "drive.ack.age.seconds", PanelKind::Line).by(&["server"]), panel("storage", "drive.storage.down", PanelKind::StateTimeline).agg(Agg::Max).by(&["server"])]),
        ],
    )
}

fn domains() -> Dashboard {
    dash(
        "domains",
        vec![
            row(vec![panel("drift", "domain.records.drift", PanelKind::StateTimeline).agg(Agg::Max).by(&["domain"]), panel("missing", "domain.records.missing", PanelKind::Bar).agg(Agg::Max).by(&["domain"])]),
            row(vec![panel("expiry", "domain.expiry.days", PanelKind::Gauge).agg(Agg::Last).by(&["domain"]).limits(&[down(30.0, Level::Warn), down(7.0, Level::Fail)]), panel("dns", "domain.dns.ms", PanelKind::Line).by(&["domain"])]),
        ],
    )
}

fn pages() -> Dashboard {
    dash(
        "pages",
        vec![
            row(vec![panel("down", "pages.down", PanelKind::StateTimeline).agg(Agg::Max).by(&["page"]), panel("response", "pages.response.ms", PanelKind::Line).by(&["page"])]),
            row(vec![panel("cert", "pages.cert.days", PanelKind::Gauge).agg(Agg::Last).by(&["page"]).limits(&[down(14.0, Level::Warn), down(3.0, Level::Fail)]), panel("served", "pages.served.count", PanelKind::Bar).agg(Agg::Rate).by(&["page"]).range(Range::D7)]),
        ],
    )
}

fn runners() -> Dashboard {
    dash(
        "runners",
        vec![
            row(vec![panel("offline", "runner.offline", PanelKind::StateTimeline).agg(Agg::Max).by(&["runner"]), panel("queue", "runner.queue.length", PanelKind::Line).by(&["runner"])]),
            row(vec![panel("job", "runner.job.seconds", PanelKind::Line).by(&["runner"]), panel("failed", "runner.job.failed.count", PanelKind::Bar).agg(Agg::Rate).by(&["runner"]).range(Range::D7)]),
            row(vec![panel("secrets", "runner.secrets.used.count", PanelKind::Stat).agg(Agg::Last).by(&["runner"])]),
        ],
    )
}

fn storage() -> Dashboard {
    dash(
        "storage",
        vec![
            row(vec![panel("pct", "storage.used.pct", PanelKind::Gauge).agg(Agg::Last).limits(&[up(80.0, Level::Warn), up(95.0, Level::Fail)]), panel("bill", "storage.bill.days", PanelKind::Stat).agg(Agg::Last)]),
            row(vec![panel("used", "storage.used.bytes", PanelKind::Area), panel("plan", "storage.plan.bytes", PanelKind::Line)]),
        ],
    )
}

/// The shipped dashboards, in the order of [`IDS`].
#[must_use]
pub fn shipped() -> Vec<Dashboard> {
    vec![overview(), servers(), mail(), drive(), domains(), pages(), runners(), storage()]
}

/// The shipped dashboard with the id.
#[must_use]
pub fn shipped_by_id(id: &str) -> Option<Dashboard> {
    shipped().into_iter().find(|d| d.id == id)
}
