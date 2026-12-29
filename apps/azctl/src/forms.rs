//! What the pages' fields hold - plain Rust, no azul types. A field keeps its text in the app's
//! state ([`Forms`]): a page rebuilt after a fetch shows what the operator typed.

use crate::l10n::{t, t_args, Arg};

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
    /// The disk the image goes to (a dedicated server: `lsblk` in its rescue system).
    ProvBootDisk,
    /// The data disks, comma-separated (a dedicated server needs at least one).
    ProvDataDisks,
    /// The SSD for the metadata (optional; none: the metadata stays on the data disks).
    ProvMetaDisk,
    /// The rescue system's SSH host key fingerprint, as the provider's console shows it (C43).
    ProvHostKey,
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
    /// `payments accept --note`.
    PaymentNote,
    /// `authority add --authority`.
    AuthAuthority,
    /// `authority add --legal-basis`.
    AuthLegalBasis,
    /// `authority add --scope`.
    AuthScope,
    /// `authority add --deadline` (YYYY-MM-DD).
    AuthDeadline,
    /// `authority add --notes`.
    AuthNotes,
    /// `authority respond --decision`.
    RespondDecision,
    /// `authority respond --provided`.
    RespondProvided,
    /// `authority respond --notes`.
    RespondNotes,
    /// `dev up --nodes`.
    LocalNodes,
    /// `dev up --layout`.
    LocalLayout,
    /// `dev disk add --size`: a VM's new disk.
    LocalDiskSize,
    /// `dev drive create --tier`.
    DriveTier,
    /// `dev drive create --name`.
    DriveName,
    /// Finance, Returns: the UStVA's month (YYYY-MM).
    FinanceMonth,
    /// Finance, Returns: the OSS return's quarter (YYYY-Qn).
    FinanceQuarter,
    /// `finance filed --reference`.
    FinanceReference,
    /// Finance, Books: the year the statements, the ledger and the filings are of.
    FinanceYear,
    /// Finance, Abroad: a jurisdiction's code (`GB`, `US-TX`) for its checklist.
    FinanceCode,
    /// The calculator: paying customers (`finance costs --model --customers`).
    CalcCustomers,
    /// The calculator: cash in the bank, in euros (`--cash`).
    CalcCash,
    /// The calculator: one-time costs already paid, in euros (`--one-time-paid`).
    CalcPaid,
    /// `finance project --months`.
    ProjMonths,
    /// `finance project --new`.
    ProjNew,
    /// `finance project --growth` (per cent).
    ProjGrowth,
    /// `finance project --churn` (per cent).
    ProjChurn,
    /// `finance project --yearly` (per cent).
    ProjYearly,
    /// `finance project --fill` (per cent).
    ProjFill,
    /// Cash by post: the activation code as typed (CONTRACT cash v1).
    CashCode,
    /// `payments cash activate --received`, in euros.
    CashReceived,
    /// `payments cash reject --reason`.
    CashReason,
    /// `drives ban --reason` (CONTRACT ban v1).
    BanReason,
    /// `drives ban --grace`, hours.
    BanGrace,
    /// `drives delete-objects --share`: the reported link.
    DeleteShare,
    /// `drives delete-objects --key ...`: keys, spaces, commas or lines between them.
    DeleteKeys,
    /// `drives delete-objects --reason`.
    DeleteReason,
    /// `vswitch set --vlan`.
    VswitchVlan,
    /// `vswitch set --subnet`.
    VswitchSubnet,
    /// `vswitch set --mtu` (empty: 1400).
    VswitchMtu,
    /// `vswitch set --block` (empty: every block).
    VswitchBlock,
    /// Prices, Compute: the fill (per cent) at which the floor price makes no loss.
    PriceFloorFill,
    /// Prices, Compute: the margin (per cent) the floor keeps at that fill.
    PriceFloorMargin,
    /// Prices, Compute: what a stored TB costs a month, EUR.
    PriceCostPerTb,
    /// Prices, Compute: the undercut by size, `200GB:25,2TB:10`.
    PriceUndercut,
    /// Prices, Compute: the cents prices end in, `49,99`.
    PriceEndings,
    /// Prices, Compute: the what-if's customers.
    PriceCustomers,
    /// Prices, Compute: the what-if's yearly share (per cent).
    PriceYearly,
    /// Prices, Compute: the what-if's average fill (per cent).
    PriceFill,
    /// Prices, Compute: the what-if's mix, `100GB:30,1TB:20`.
    PriceMix,
    /// Prices, Compute: the name the computed ladder is saved under.
    PriceDraftName,
    /// Prices, Ladder: when the applied draft starts selling (empty: now).
    PriceFrom,
    /// Prices, Changes: the version whose customers move.
    PriceChangeFrom,
    /// Prices, Changes: the version whose prices they pay then.
    PriceChangeTo,
    /// Prices, Changes: when they pay them.
    PriceChangeEffective,
    /// The map editor's new datacenter: its name, and its metro region (may stay empty).
    MapDcName,
    MapDcMetro,
    /// The map editor's Custom rule: at most this many pieces of a chunk per server, and per
    /// datacenter (picked, 1 to a chunk's pieces).
    MapPerServer,
    MapPerDc,
    /// The link speed the map preview estimates the moves' time at, Gbit/s (empty: azctl's).
    MapLink,
    /// The word typed to apply a map change that lowers protection.
    MapConfirm,
    /// The Add-server wizard: `server add --name`.
    SrvName,
    /// `--dc`: a datacenter of the map, or a new one.
    SrvDc,
    /// `--profile`: the server's hardware profile (a slug of `profile list`), which decides the
    /// image it boots; picked from the list, required.
    SrvProfile,
    /// `--metro`.
    SrvMetro,
    /// `--provider`.
    SrvProvider,
    /// `--provider-ref`: the order or contract number.
    SrvProviderRef,
    /// `--public-ip` (commas or spaces between several).
    SrvPublicIp,
    /// `--private-ip`.
    SrvPrivateIp,
    /// `--ipmi-addr`.
    SrvIpmiAddr,
    /// `--ipmi-user`.
    SrvIpmiUser,
    /// The IPMI password: handed to azctl as the run's AZLIN_IPMI_PASSWORD (never an argument:
    /// AzCtl prints its jobs' arguments), cleared once `server add` runs.
    SrvIpmiPassword,
    /// `--link-gbit`.
    SrvLinkGbit,
    /// `--notes`.
    SrvNotes,
    /// `--boot`: virtual-media or rescue.
    SrvBoot,
    /// The server id whose report the wizard's last step looks for.
    SrvWatchId,
    /// `disk replace <serial>` (" dead" at the end: `--dead`).
    DiskSerial,
    /// `disk burnin ... --confirm <serial>`: the serial of the disk to burn in, typed.
    BurninConfirm,
    /// The wizard's costs: `--price`.
    CostPrice,
    /// `--currency`.
    CostCurrency,
    /// `--purchase-date` (YYYY-MM-DD).
    CostDate,
    /// `--invoice`.
    CostInvoice,
    /// `--supplier`.
    CostSupplier,
    /// `--rent` (monthly).
    CostRent,
    /// `--contract-terms`.
    CostTerms,
    /// `--depreciation`: straight-line, immediate or none.
    CostDepreciation,
    /// `--life-months`.
    CostLife,
    /// `--vat`: reverse-charge, domestic-19, domestic-7 or none.
    CostVat,
    /// The secrets repo to use (Keys & secrets): a git URL or a path.
    SecretsRepo,
    /// Disks / Locate: the object's bucket and key, or a chunk id.
    LocateBucket,
    LocateKey,
    LocateChunk,
    /// Images: the CI run id or the folder to import, the approval file, the passphrase of the
    /// sealed dev key (cleared as soon as it is handed over).
    ImageRun,
    ImageDir,
    ImageApproval,
    SignPassphrase,
    /// Capacity / Buckets: the object to repair from the off-site copy (`offsite repair`): the
    /// node whose copier holds it, its bucket and its key.
    OffsiteNode,
    OffsiteBucket,
    OffsiteKey,
    /// The Add-server wizard: the server whose place the new one takes (`server add --replace`,
    /// under the same name): a lost server's, or the restore drill's stand-in and back.
    SrvReplace,
    /// Settings > Local testing: a program's or folder's path (blank: found by itself).
    LtAzinit,
    LtVmImage,
    LtVmDisks,
    LtQemuX86,
    LtQemuArm,
    LtSqld,
    LtIrohRelay,
    LtAzDrive,
    LtStateDir,
    /// How long Mute on an alert holds (`alerts mute --for`).
    MuteFor,
    /// How long Pause holds the repairs (`repair pause --for`).
    PauseFor,
    /// The port every port keeps its distance to (blank: the default).
    LtPortBase,
    /// A service's own port (blank: its default on the base).
    LtPortToken,
    LtPortLb,
    LtPortProxy,
    LtPortCa,
    LtPortSandbox,
    LtPortRelay,
    /// The VMs: memory (MB), cores, profile, a new disk's size (GiB); blank: the defaults.
    LtVmMemory,
    LtVmCpus,
    LtVmProfile,
    LtVmNewDisk,
    /// A preset's shape: servers, disks per server, data pieces, spare pieces.
    LtSingleServers,
    LtSingleDisks,
    LtSingleK,
    LtSingleM,
    LtStage0Servers,
    LtStage0Disks,
    LtStage0K,
    LtStage0M,
    LtClusterServers,
    LtClusterDisks,
    LtClusterK,
    LtClusterM,
    /// The Local stack card's Wipe: the word typed to confirm it (`crate::stackcard`).
    StackWipeWord,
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
    /// `payments list --all`.
    PaymentsAll,
    /// `authority list --all`.
    AuthorityAll,
    /// `authority add --gag-order`.
    GagOrder,
    /// `disk replace --dead`: the disk to replace has died, its data is rebuilt from the others.
    ReplaceDead,
    /// `dev keys --show-secrets` (the test drives' secrets shown).
    DevSecrets,
    /// `payments cash activate --accept-short`.
    CashAcceptShort,
    /// The Logs page's node log, fetched again on every poll (follow).
    NodeLogFollow,
    /// Settings > Local testing: a local service on or off.
    Service(azctl::localcfg::Role),
    /// Settings > Local testing: the stack's database and its parts beside the services.
    Lt(crate::localtest::LtSwitch),
}

crate::hidden::texts!(
    /// The fields' texts; Debug shows a secret field's text as `<redacted>` (A1-15).
    FormTexts,
    FieldKey,
    |k| *k == Field::SrvIpmiPassword as u8 || *k == Field::SignPassphrase as u8
);

/// The fields' and toggles' values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forms {
    texts: FormTexts,
    pub order_uplink: bool,
    pub net_ping: bool,
    pub speed_nodes: bool,
    pub selftest_nodes: bool,
    pub decide_block: bool,
    pub gag_order: bool,
    /// The local environment's nodes are VMs (`dev up --vms`), else processes.
    pub local_vms: bool,
    /// The Start's choice: its index in `local::StartChoice::ALL` (a preset, or Custom).
    pub local_preset: usize,
    /// Cash by post: activate although less arrived than the price.
    pub cash_accept_short: bool,
    /// The node log follows (fetched on every poll).
    pub node_log_follow: bool,
    /// Replace's switch: the disk to replace has died (`disk replace --dead`).
    pub replace_dead: bool,
    /// Settings > Local testing: the services' switches as the page shows them (a role not
    /// here is at its default).
    pub services_on: std::collections::BTreeMap<azctl::localcfg::Role, bool>,
    /// Settings > Local testing: the stack's database and parts as the page shows them (a switch
    /// not here is at its default).
    pub lt_switches: std::collections::BTreeMap<crate::localtest::LtSwitch, bool>,
}

/// [`Field`] as a map key (ordered).
type FieldKey = u8;

impl Default for Forms {
    fn default() -> Self {
        let mut f = Self {
            texts: FormTexts::default(),
            order_uplink: false,
            net_ping: true,
            speed_nodes: false,
            selftest_nodes: false,
            decide_block: true,
            gag_order: false,
            local_vms: false,
            local_preset: 0,
            cash_accept_short: false,
            node_log_follow: false,
            replace_dead: false,
            services_on: std::collections::BTreeMap::new(),
            lt_switches: std::collections::BTreeMap::new(),
        };
        for (field, value) in [
            (Field::OrderCount, "3"),
            (Field::ProvSlot, "0"),
            (Field::SpeedSize, "8MB"),
            (Field::SpeedCount, "3"),
            (Field::SelftestSize, "1MB"),
            (Field::AddCategory, "copyright"),
            (Field::HaltReason, "operator halt"),
            (Field::LocalNodes, "3"),
            (Field::LocalLayout, "2+1"),
            (Field::LocalDiskSize, "4GiB"),
            (Field::MuteFor, "2h"),
            (Field::PauseFor, "4h"),
            (Field::DriveTier, "100GB"),
            (Field::DriveName, "Test drive"),
            (Field::ProjMonths, "24"),
            (Field::ProjNew, "50"),
            (Field::ProjGrowth, "5"),
            (Field::ProjChurn, "2"),
            (Field::ProjYearly, "40"),
            (Field::ProjFill, "30"),
            (Field::BanGrace, "48"),
            (Field::PriceCustomers, "100"),
            (Field::PriceYearly, "40"),
            (Field::PriceFill, "30"),
            (
                Field::PriceMix,
                "100GB:30,200GB:15,500GB:20,1TB:18,2TB:10,5TB:5,10TB:1.5,20TB:0.5",
            ),
            (Field::PriceDraftName, "computed"),
            (Field::CostDepreciation, "none"),
        ] {
            f.set(field, value);
        }
        let now = crate::format::now();
        let (month, quarter) = crate::finance::default_periods(now);
        f.set(Field::FinanceMonth, &month);
        f.set(Field::FinanceQuarter, &quarter);
        f.set(Field::FinanceYear, &crate::finance::default_year(now));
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

    /// A toggle's value; `listing_all` is the value of the one asked for when it lives in the
    /// pages' filters (`ReportsAll`, `PaymentsAll`, `AuthorityAll`, `DevSecrets`).
    #[must_use]
    pub fn toggle(&self, t: Toggle, listing_all: bool) -> bool {
        match t {
            Toggle::OrderUplink => self.order_uplink,
            Toggle::NetPing => self.net_ping,
            Toggle::SpeedNodes => self.speed_nodes,
            Toggle::SelftestNodes => self.selftest_nodes,
            Toggle::DecideBlock => self.decide_block,
            Toggle::GagOrder => self.gag_order,
            Toggle::CashAcceptShort => self.cash_accept_short,
            Toggle::NodeLogFollow => self.node_log_follow,
            Toggle::ReplaceDead => self.replace_dead,
            Toggle::Service(r) => self.services_on.get(&r).copied().unwrap_or(r.on_by_default()),
            Toggle::Lt(w) => self.lt_switches.get(&w).copied().unwrap_or(w.default_on()),
            Toggle::ReportsAll | Toggle::PaymentsAll | Toggle::AuthorityAll | Toggle::DevSecrets => {
                listing_all
            }
        }
    }

    /// Flips a toggle kept here (the lists' "every ..." toggles live in the pages' filters).
    pub fn flip(&mut self, t: Toggle) {
        match t {
            Toggle::OrderUplink => self.order_uplink = !self.order_uplink,
            Toggle::NetPing => self.net_ping = !self.net_ping,
            Toggle::SpeedNodes => self.speed_nodes = !self.speed_nodes,
            Toggle::SelftestNodes => self.selftest_nodes = !self.selftest_nodes,
            Toggle::DecideBlock => self.decide_block = !self.decide_block,
            Toggle::GagOrder => self.gag_order = !self.gag_order,
            Toggle::CashAcceptShort => self.cash_accept_short = !self.cash_accept_short,
            Toggle::NodeLogFollow => self.node_log_follow = !self.node_log_follow,
            Toggle::ReplaceDead => self.replace_dead = !self.replace_dead,
            Toggle::Service(r) => {
                let on = self.toggle(t, false);
                self.services_on.insert(r, !on);
            }
            Toggle::Lt(w) => {
                let on = self.toggle(t, false);
                self.lt_switches.insert(w, !on);
            }
            Toggle::ReportsAll | Toggle::PaymentsAll | Toggle::AuthorityAll | Toggle::DevSecrets => {}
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
        return Err(t_args("azctl-form-size-missing", &[("example", Arg::from("8MB"))]));
    }
    let count: u32 = f
        .get(Field::SpeedCount)
        .trim()
        .parse()
        .map_err(|_| {
            t_args(
                "azctl-form-not-whole",
                &[("what", Arg::from(t("azctl-what-count"))), ("text", Arg::from(f.get(Field::SpeedCount).trim()))],
            )
        })?;
    if !(1..=100).contains(&count) {
        return Err(t_args("azctl-form-objects-range", &[("count", Arg::from(count))]));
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
        return Err(t_args("azctl-form-size-missing", &[("example", Arg::from("1MB"))]));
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
        return Err(t("azctl-form-reported-link"));
    }
    if reason.is_empty() {
        return Err(t("azctl-form-reason"));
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

/// `authority add --authority A --legal-basis L --scope S [--deadline YYYY-MM-DD] [--gag-order]
/// [--notes N]` (a request received by letter, fax or mail).
///
/// # Errors
/// A missing authority, legal basis or scope; a deadline that is not a date (YYYY-MM-DD).
pub fn authority_add_args(f: &Forms) -> Result<Vec<String>, String> {
    let authority = f.get(Field::AuthAuthority).trim();
    let basis = f.get(Field::AuthLegalBasis).trim();
    let scope = f.get(Field::AuthScope).trim();
    if authority.is_empty() {
        return Err(t("azctl-form-authority"));
    }
    if basis.is_empty() {
        return Err(t("azctl-form-legal-basis"));
    }
    if scope.is_empty() {
        return Err(t("azctl-form-scope"));
    }
    let mut args: Vec<String> = [
        "authority",
        "add",
        "--authority",
        authority,
        "--legal-basis",
        basis,
        "--scope",
        scope,
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    let deadline = f.get(Field::AuthDeadline).trim();
    if !deadline.is_empty() {
        if !is_date(deadline) {
            return Err(t_args("azctl-form-not-date", &[("text", Arg::from(deadline))]));
        }
        args.push("--deadline".to_string());
        args.push(deadline.to_string());
    }
    if f.gag_order {
        args.push("--gag-order".to_string());
    }
    let notes = f.get(Field::AuthNotes).trim();
    if !notes.is_empty() {
        args.push("--notes".to_string());
        args.push(notes.to_string());
    }
    Ok(args)
}

/// `YYYY-MM-DD` with a month from 1 to 12 and a day from 1 to 31.
fn is_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 {
        return false;
    }
    let digits = |p: &str, n: usize| p.len() == n && p.chars().all(|c| c.is_ascii_digit());
    if !(digits(parts[0], 4) && digits(parts[1], 2) && digits(parts[2], 2)) {
        return false;
    }
    let month: u32 = parts[1].parse().unwrap_or(0);
    let day: u32 = parts[2].parse().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

#[cfg(test)]
mod tests {
    //! No azul types here.

    use super::*;

    #[test]
    fn the_fields_start_with_the_usual_answers() {
        let f = Forms::default();
        assert_eq!(f.get(Field::OrderType), "", "no product by default: the provider's choice");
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
        let _words = crate::l10n::in_english();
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

    #[test]
    fn an_authority_request_needs_who_asks_on_what_basis_and_for_what() {
        let _words = crate::l10n::in_english();
        let mut f = Forms::default();
        assert!(!f.gag_order);
        assert!(authority_add_args(&f).is_err(), "nothing typed");
        f.set(Field::AuthAuthority, "LKA Hamburg");
        f.set(Field::AuthLegalBasis, "§ 100j StPO");
        assert!(authority_add_args(&f).is_err(), "no scope");
        f.set(Field::AuthScope, " d_7f3a ");
        let base = [
            "authority",
            "add",
            "--authority",
            "LKA Hamburg",
            "--legal-basis",
            "§ 100j StPO",
            "--scope",
            "d_7f3a",
        ];
        assert_eq!(authority_add_args(&f).expect("valid"), base.map(String::from).to_vec());
        f.set(Field::AuthDeadline, "2026-10-20");
        f.set(Field::AuthNotes, "fax of 2026-10-08");
        f.flip(Toggle::GagOrder);
        assert!(f.toggle(Toggle::GagOrder, false));
        let mut full: Vec<String> = base.map(String::from).to_vec();
        full.extend(
            ["--deadline", "2026-10-20", "--gag-order", "--notes", "fax of 2026-10-08"]
                .map(String::from),
        );
        assert_eq!(authority_add_args(&f).expect("valid"), full);
        f.set(Field::AuthDeadline, "20.10.2026");
        assert!(authority_add_args(&f).is_err(), "a deadline is YYYY-MM-DD");
        f.set(Field::AuthDeadline, "2026-13-01");
        assert!(authority_add_args(&f).is_err(), "no 13th month");
        f.set(Field::AuthDeadline, "2026-10-32");
        assert!(authority_add_args(&f).is_err(), "no 32nd day");
    }

    #[test]
    fn the_lists_every_toggles_live_in_the_filters() {
        let mut f = Forms::default();
        f.flip(Toggle::PaymentsAll);
        f.flip(Toggle::AuthorityAll);
        assert!(f.toggle(Toggle::PaymentsAll, true) && !f.toggle(Toggle::PaymentsAll, false));
        assert!(f.toggle(Toggle::AuthorityAll, true));
        assert!(!f.gag_order, "flipping a list toggle changes no form value");
    }

    /// A new operator's forms hold no provider, location, uplink, boot method or tax of the
    /// owner's own setup: what is empty takes azctl's default, and a drop-down shows it.
    #[test]
    fn no_field_starts_out_with_one_operators_provider_details() {
        let f = Forms::default();
        for field in [
            Field::OrderLocations,
            Field::ProvLocation,
            Field::SrvProvider,
            Field::SrvLinkGbit,
            Field::SrvBoot,
            Field::CostCurrency,
            Field::CostVat,
        ] {
            assert_eq!(f.get(field), "", "{field:?} starts out empty");
        }
    }

}
