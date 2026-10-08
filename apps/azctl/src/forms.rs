//! What the pages' fields hold - plain Rust, no azul types. A field keeps its text in the app's
//! state ([`Forms`]): a page rebuilt after a fetch shows what the operator typed.

/// Every text field of the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    OrderType,
    OrderCount,
    OrderLocations,
    ProvServer,
    ProvBlock,
    ProvSlot,
    ProvCloud,
    ProvLocation,
    ProvIp,
    OvfEndpoint,
    OvfBucket,
    OvfName,
    OvfLayout,
    LogsNode,
    TraceId,
    DiskNode,
    SpeedSize,
    SpeedCount,
    SelftestSize,
    IssuerYear,
    Decision,
    AddUrl,
    AddReason,
    AddCategory,
    AddEmail,
    DriveId,
    RevokeMember,
    RolloutVersion,
    RolloutBlock,
    HaltReason,
    RollbackVersion,
}

/// Every on / off choice of the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Toggle {
    /// `block order --uplink-10g`.
    OrderUplink,
    /// `net` pings (off: `--no-ping`).
    NetPing,
    /// `speed --nodes`.
    SpeedNodes,
    /// `selftest --nodes`.
    SelftestNodes,
    /// `reports decide --block`.
    DecideBlock,
    /// `reports all`.
    ReportsAll,
}

/// The fields' and toggles' values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forms {
    texts: std::collections::BTreeMap<FieldKey, String>,
    pub order_uplink: bool,
    pub net_ping: bool,
    pub speed_nodes: bool,
    pub selftest_nodes: bool,
    pub decide_block: bool,
}

/// [`Field`] as a map key (ordered).
type FieldKey = u8;

impl Default for Forms {
    fn default() -> Self {
        let mut f = Self {
            texts: std::collections::BTreeMap::new(),
            order_uplink: false,
            net_ping: true,
            speed_nodes: false,
            selftest_nodes: false,
            decide_block: true,
        };
        for (field, value) in [
            (Field::OrderType, "sx65-2"),
            (Field::OrderCount, "3"),
            (Field::OrderLocations, "fsn1"),
            (Field::ProvSlot, "0"),
            (Field::ProvLocation, "fsn1"),
            (Field::SpeedSize, "8MB"),
            (Field::SpeedCount, "3"),
            (Field::SelftestSize, "1MB"),
            (Field::AddCategory, "copyright"),
            (Field::HaltReason, "operator halt"),
        ] {
            f.set(field, value);
        }
        f
    }
}

impl Forms {
    /// The field's text ("" when untouched and without a default).
    #[must_use]
    pub fn get(&self, field: Field) -> &str {
        self.texts.get(&(field as u8)).map_or("", String::as_str)
    }

    /// Sets the field's text.
    pub fn set(&mut self, field: Field, value: &str) {
        self.texts.insert(field as u8, value.to_string());
    }

    /// Empties the field.
    pub fn clear(&mut self, field: Field) {
        self.texts.remove(&(field as u8));
    }

    /// A toggle's value.
    #[must_use]
    pub fn toggle(&self, t: Toggle, reports_all: bool) -> bool {
        match t {
            Toggle::OrderUplink => self.order_uplink,
            Toggle::NetPing => self.net_ping,
            Toggle::SpeedNodes => self.speed_nodes,
            Toggle::SelftestNodes => self.selftest_nodes,
            Toggle::DecideBlock => self.decide_block,
            Toggle::ReportsAll => reports_all,
        }
    }

    /// Flips a toggle kept here (`ReportsAll` lives in the pages' filters).
    pub fn flip(&mut self, t: Toggle) {
        match t {
            Toggle::OrderUplink => self.order_uplink = !self.order_uplink,
            Toggle::NetPing => self.net_ping = !self.net_ping,
            Toggle::SpeedNodes => self.speed_nodes = !self.speed_nodes,
            Toggle::SelftestNodes => self.selftest_nodes = !self.selftest_nodes,
            Toggle::DecideBlock => self.decide_block = !self.decide_block,
            Toggle::ReportsAll => {}
        }
    }
}

/// `net [--no-ping]`.
#[must_use]
pub fn net_args(f: &Forms) -> Vec<String> {
    let mut args = vec!["net".to_string()];
    if !f.net_ping {
        args.push("--no-ping".to_string());
    }
    args
}

/// `speed --size S --count N [--nodes]`.
///
/// # Errors
/// A count that is not a whole number from 1 to 100, a blank size.
pub fn speed_args(f: &Forms) -> Result<Vec<String>, String> {
    let size = f.get(Field::SpeedSize).trim();
    if size.is_empty() {
        return Err("the size is missing (e.g. 8MB)".to_string());
    }
    let count: u32 = f
        .get(Field::SpeedCount)
        .trim()
        .parse()
        .map_err(|_| "the count is not a whole number".to_string())?;
    if !(1..=100).contains(&count) {
        return Err(format!("1 to 100 objects, not {count}"));
    }
    let mut args = vec![
        "speed".to_string(),
        "--size".to_string(),
        size.to_string(),
        "--count".to_string(),
        count.to_string(),
    ];
    if f.speed_nodes {
        args.push("--nodes".to_string());
    }
    Ok(args)
}

/// `selftest --size S [--nodes]`.
///
/// # Errors
/// A blank size.
pub fn selftest_args(f: &Forms) -> Result<Vec<String>, String> {
    let size = f.get(Field::SelftestSize).trim();
    if size.is_empty() {
        return Err("the size is missing (e.g. 1MB)".to_string());
    }
    let mut args = vec!["selftest".to_string(), "--size".to_string(), size.to_string()];
    if f.selftest_nodes {
        args.push("--nodes".to_string());
    }
    Ok(args)
}

/// `reports add --url U --reason R --category C [--reporter-email E]` (a notice received by
/// mail).
///
/// # Errors
/// A missing link or reason.
pub fn report_add_args(f: &Forms) -> Result<Vec<String>, String> {
    let url = f.get(Field::AddUrl).trim();
    let reason = f.get(Field::AddReason).trim();
    if url.is_empty() {
        return Err("the reported link is missing".to_string());
    }
    if reason.is_empty() {
        return Err("the reason is missing".to_string());
    }
    let category = match f.get(Field::AddCategory).trim() {
        "" => "other",
        c => c,
    };
    let mut args: Vec<String> = ["reports", "add", "--url", url, "--reason", reason, "--category", category]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let email = f.get(Field::AddEmail).trim();
    if !email.is_empty() {
        args.push("--reporter-email".to_string());
        args.push(email.to_string());
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    //! No azul types here.

    use super::*;

    #[test]
    fn the_fields_start_with_the_usual_answers() {
        let f = Forms::default();
        assert_eq!(f.get(Field::OrderType), "sx65-2");
        assert_eq!(f.get(Field::OrderCount), "3");
        assert_eq!(f.get(Field::ProvServer), "");
        assert!(f.net_ping && f.decide_block && !f.speed_nodes);
    }

    #[test]
    fn a_field_keeps_what_was_typed_until_cleared() {
        let mut f = Forms::default();
        f.set(Field::TraceId, "n1-4711");
        assert_eq!(f.get(Field::TraceId), "n1-4711");
        f.clear(Field::TraceId);
        assert_eq!(f.get(Field::TraceId), "");
        f.flip(Toggle::SpeedNodes);
        assert!(f.toggle(Toggle::SpeedNodes, false));
        assert!(f.toggle(Toggle::ReportsAll, true), "reports-all lives in the filters");
    }

    #[test]
    fn the_checks_build_their_arguments() {
        let mut f = Forms::default();
        assert_eq!(net_args(&f), vec!["net".to_string()]);
        f.flip(Toggle::NetPing);
        assert_eq!(net_args(&f), vec!["net".to_string(), "--no-ping".to_string()]);
        assert_eq!(
            speed_args(&f).expect("valid"),
            ["speed", "--size", "8MB", "--count", "3"].map(String::from).to_vec()
        );
        f.set(Field::SpeedCount, "0");
        assert!(speed_args(&f).is_err());
        f.flip(Toggle::SelftestNodes);
        assert_eq!(
            selftest_args(&f).expect("valid"),
            ["selftest", "--size", "1MB", "--nodes"].map(String::from).to_vec()
        );
        assert!(report_add_args(&f).is_err(), "no link yet");
        f.set(Field::AddUrl, "https://dl.azlin.io/l/new777");
        f.set(Field::AddReason, "my photos");
        f.set(Field::AddEmail, "ada@example.org");
        assert_eq!(
            report_add_args(&f).expect("valid"),
            [
                "reports",
                "add",
                "--url",
                "https://dl.azlin.io/l/new777",
                "--reason",
                "my photos",
                "--category",
                "copyright",
                "--reporter-email",
                "ada@example.org"
            ]
            .map(String::from)
            .to_vec()
        );
    }
}
