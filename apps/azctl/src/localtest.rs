//! Settings > Local testing: the local environment's settings (the library's
//! [`LocalConfig`]) on a page of AzCtl's settings, kept in AzCtl's settings file and handed to
//! every command it runs, so the Local page's Start and its presets use them.
//!
//! The page has four parts: the programs and folders (each with what was found where, its
//! version, a Browse button and a Use button for another place it was found), the local services
//! (on or off, each port), the VMs (memory, cores, which kind, a new disk's size), and the presets'
//! shapes. A blank field means "found by itself" or "the default". Save checks the fields and
//! keeps them only when nothing is wrong; what is wrong is said beside the page.
//!
//! The mapping between the settings and the page's fields is plain Rust ([`fill`],
//! [`config_of`], [`field_of`]); the rest builds the page.

use std::path::PathBuf;

use azctl::localcfg::{
    Candidate, DbEngine, DbStorage, LocalConfig, LocalReport, Need, Preset, Problem, Role, Shape,
    Source, Tool, ToolReport,
};
use azul::prelude::*;

use crate::forms::{Field, Forms, Toggle};
use crate::l10n::{t, t_args, tr, Arg};
use crate::model::Body;
use crate::ui::{
    badge, button, card_help, field, form_row, hrow, info, note, pick, primary, quiet, toggle, vcol, Tone,
};
use crate::{Act, AzCtl};

/// A switch of the page's stack card: the stack's database and the parts the Local stack card
/// starts by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LtSwitch {
    /// The external sqld instead of the database built into AzCtl.
    DbSqld,
    /// The built-in database keeps its data in memory only.
    DbMemory,
    AppsDb,
    Watcher,
    Meet,
    /// The token server as the Worker build.
    TokenWorker,
}

impl LtSwitch {
    pub const ALL: [LtSwitch; 6] = [
        LtSwitch::DbSqld,
        LtSwitch::DbMemory,
        LtSwitch::AppsDb,
        LtSwitch::Watcher,
        LtSwitch::Meet,
        LtSwitch::TokenWorker,
    ];

    /// Its value when the settings leave it open.
    #[must_use]
    pub fn default_on(self) -> bool {
        matches!(self, LtSwitch::AppsDb | LtSwitch::Watcher | LtSwitch::Meet)
    }

    /// Its value in `cfg`.
    #[must_use]
    pub fn of(self, cfg: &LocalConfig) -> bool {
        match self {
            LtSwitch::DbSqld => cfg.db.engine() == DbEngine::Sqld,
            LtSwitch::DbMemory => cfg.db.storage() == DbStorage::Memory,
            LtSwitch::AppsDb => cfg.stack.apps_db_on(),
            LtSwitch::Watcher => cfg.stack.watcher_on(),
            LtSwitch::Meet => cfg.stack.meet_on(),
            LtSwitch::TokenWorker => cfg.stack.token_worker(),
        }
    }

    /// Its label (a key of the resources); its tooltip is [`LtSwitch::tip`].
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            LtSwitch::DbSqld => "azctl-lt-db-sqld",
            LtSwitch::DbMemory => "azctl-lt-db-memory",
            LtSwitch::AppsDb => "azctl-lt-stack-apps-db",
            LtSwitch::Watcher => "azctl-lt-stack-watcher",
            LtSwitch::Meet => "azctl-lt-stack-meet",
            LtSwitch::TokenWorker => "azctl-lt-stack-token-worker",
        }
    }

    #[must_use]
    pub fn tip(self) -> &'static str {
        match self {
            LtSwitch::DbSqld => "azctl-lt-db-sqld-tip",
            LtSwitch::DbMemory => "azctl-lt-db-memory-tip",
            LtSwitch::AppsDb => "azctl-lt-stack-apps-db-tip",
            LtSwitch::Watcher => "azctl-lt-stack-watcher-tip",
            LtSwitch::Meet => "azctl-lt-stack-meet-tip",
            LtSwitch::TokenWorker => "azctl-lt-stack-token-worker-tip",
        }
    }

    fn key(self) -> &'static str {
        match self {
            LtSwitch::DbSqld => "lt-db-sqld",
            LtSwitch::DbMemory => "lt-db-memory",
            LtSwitch::AppsDb => "lt-stack-apps-db",
            LtSwitch::Watcher => "lt-stack-watcher",
            LtSwitch::Meet => "lt-stack-meet",
            LtSwitch::TokenWorker => "lt-stack-token-worker",
        }
    }
}

/// The settings file's key the settings are kept under (as JSON).
pub const SETTINGS_KEY: &str = "local-testing";

/// Where the report of the settings (`dev settings`) is kept.
pub const REPORT_KEY: &str = "local-report";

/// The settings kept as `text` (none: never saved); a file that does not read starts empty,
/// as the settings file's other values do.
#[must_use]
pub fn load(text: Option<&str>) -> LocalConfig {
    text.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default()
}

/// The settings as they are kept.
#[must_use]
pub fn save_text(cfg: &LocalConfig) -> String {
    serde_json::to_string(cfg).unwrap_or_default()
}

// ---- the fields ---------------------------------------------------------------------------------

/// The field of a program's or folder's path.
#[must_use]
pub fn path_field(tool: Tool) -> Field {
    match tool {
        Tool::Azinit => Field::LtAzinit,
        Tool::VmImage => Field::LtVmImage,
        Tool::VmDisks => Field::LtVmDisks,
        Tool::QemuX86 => Field::LtQemuX86,
        Tool::QemuArm => Field::LtQemuArm,
        Tool::Sqld => Field::LtSqld,
        Tool::Node => Field::LtNode,
        Tool::Wrangler => Field::LtWrangler,
        Tool::IrohRelay => Field::LtIrohRelay,
        Tool::AzDrive => Field::LtAzDrive,
        Tool::StateDir => Field::LtStateDir,
    }
}

/// The field of a service's own port.
#[must_use]
pub fn port_field(role: Role) -> Field {
    match role {
        Role::TokenServer => Field::LtPortToken,
        Role::LoadBalancer => Field::LtPortLb,
        Role::FaultProxy => Field::LtPortProxy,
        Role::LocalCa => Field::LtPortCa,
        Role::PaymentSandbox => Field::LtPortSandbox,
        Role::Relay => Field::LtPortRelay,
    }
}

/// The fields of a preset's shape: servers, disks per server, data pieces, spare pieces.
#[must_use]
pub fn shape_fields(preset: Preset) -> [Field; 4] {
    match preset {
        Preset::Single => [
            Field::LtSingleServers,
            Field::LtSingleDisks,
            Field::LtSingleK,
            Field::LtSingleM,
        ],
        Preset::Stage0 => [
            Field::LtStage0Servers,
            Field::LtStage0Disks,
            Field::LtStage0K,
            Field::LtStage0M,
        ],
        Preset::Cluster => [
            Field::LtClusterServers,
            Field::LtClusterDisks,
            Field::LtClusterK,
            Field::LtClusterM,
        ],
    }
}

/// The field a problem of the settings (`services.relay.port`) belongs to.
#[must_use]
pub fn field_of(key: &str) -> Option<Field> {
    if let Some(k) = key.strip_prefix("paths.") {
        return Tool::ALL.into_iter().find(|t| t.key() == k).map(path_field);
    }
    if let Some(k) = key
        .strip_prefix("services.")
        .and_then(|k| k.strip_suffix(".port"))
    {
        return Role::ALL.into_iter().find(|r| r.key() == k).map(port_field);
    }
    if let Some(k) = key.strip_prefix("shapes.") {
        return Preset::parse(k).map(|p| shape_fields(p)[0]);
    }
    Some(match key {
        "services.port_base" => Field::LtPortBase,
        "vms.memory_mb" => Field::LtVmMemory,
        "vms.cpus" => Field::LtVmCpus,
        "vms.profile" => Field::LtVmProfile,
        "vms.new_disk_gib" => Field::LtVmNewDisk,
        _ => return None,
    })
}

fn number_text(n: Option<impl ToString>) -> String {
    n.map(|n| n.to_string()).unwrap_or_default()
}

/// The page's fields as `cfg` has them: a blank one is found or the default; a shape shows its
/// numbers, the defaults table's too.
pub fn fill(forms: &mut Forms, cfg: &LocalConfig) {
    for tool in Tool::ALL {
        let text = cfg
            .paths
            .get(tool)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        forms.set(path_field(tool), &text);
    }
    forms.set(Field::LtPortBase, &number_text(cfg.services.port_base));
    for role in Role::ALL {
        forms.set(port_field(role), &number_text(cfg.services.get(role).port));
        forms.services_on.insert(role, cfg.services.on(role));
    }
    for w in LtSwitch::ALL {
        forms.lt_switches.insert(w, w.of(cfg));
    }
    forms.set(Field::LtVmMemory, &number_text(cfg.vms.memory_mb));
    forms.set(Field::LtVmCpus, &number_text(cfg.vms.cpus));
    forms.set(Field::LtVmProfile, cfg.vms.profile.as_deref().unwrap_or_default());
    forms.set(Field::LtVmNewDisk, &number_text(cfg.vms.new_disk_gib));
    for preset in Preset::ALL {
        let s = cfg.shape(preset);
        let [servers, disks, k, m] = shape_fields(preset);
        forms.set(servers, &s.servers.to_string());
        forms.set(disks, &s.disks_per_server.to_string());
        forms.set(k, &s.k.to_string());
        forms.set(m, &s.m.to_string());
    }
}

/// A field's number (blank: none).
fn number<T: std::str::FromStr>(
    forms: &Forms,
    f: Field,
    key: &str,
    problems: &mut Vec<Problem>,
) -> Option<T> {
    let text = forms.get(f).trim();
    if text.is_empty() {
        return None;
    }
    match text.parse() {
        Ok(n) => Some(n),
        Err(_) => {
            problems.push(Problem {
                field: key.to_string(),
                message: t_args("azctl-lt-not-a-number", &[("text", Arg::from(text))]),
            });
            None
        }
    }
}

/// The settings the page's fields say: blank paths, ports and VM numbers stay open, a service
/// at its default stays open, a shape equal to the defaults table is not kept.
///
/// # Errors
/// The fields whose number does not read, as problems of their settings.
pub fn config_of(forms: &Forms) -> Result<LocalConfig, Vec<Problem>> {
    let mut c = LocalConfig::default();
    let mut problems = Vec::new();
    for tool in Tool::ALL {
        let text = forms.get(path_field(tool)).trim();
        c.paths
            .set(tool, (!text.is_empty()).then(|| PathBuf::from(text)));
    }
    c.services.port_base = number(forms, Field::LtPortBase, "services.port_base", &mut problems);
    for role in Role::ALL {
        let key = format!("services.{}.port", role.key());
        let port = number(forms, port_field(role), &key, &mut problems);
        let on = forms.toggle(Toggle::Service(role), false);
        let s = c.services.get_mut(role);
        s.port = port;
        s.enabled = (on != role.on_by_default()).then_some(on);
    }
    let on = |w: LtSwitch| forms.toggle(Toggle::Lt(w), false);
    c.db.engine = on(LtSwitch::DbSqld).then_some(DbEngine::Sqld);
    c.db.storage = on(LtSwitch::DbMemory).then_some(DbStorage::Memory);
    // a part at its default stays open, as a service does
    let part = |w: LtSwitch| (on(w) != w.default_on()).then_some(on(w));
    c.stack.apps_db = part(LtSwitch::AppsDb);
    c.stack.watcher = part(LtSwitch::Watcher);
    c.stack.meet = part(LtSwitch::Meet);
    c.stack.token_worker = part(LtSwitch::TokenWorker);
    c.vms.memory_mb = number(forms, Field::LtVmMemory, "vms.memory_mb", &mut problems);
    c.vms.cpus = number(forms, Field::LtVmCpus, "vms.cpus", &mut problems);
    let profile = forms.get(Field::LtVmProfile).trim();
    c.vms.profile = (!profile.is_empty()).then(|| profile.to_string());
    c.vms.new_disk_gib = number(forms, Field::LtVmNewDisk, "vms.new_disk_gib", &mut problems);
    for preset in Preset::ALL {
        let key = format!("shapes.{}", preset.name());
        let d = preset.default_shape();
        let [servers, disks, k, m] = shape_fields(preset);
        let mut part = |f: Field, default: u32| number(forms, f, &key, &mut problems).unwrap_or(default);
        let shape = Shape {
            servers: part(servers, d.servers),
            disks_per_server: part(disks, d.disks_per_server),
            k: part(k, d.k),
            m: part(m, d.m),
        };
        if shape != d {
            c.shapes.insert(preset, shape);
        }
    }
    if problems.is_empty() {
        Ok(c)
    } else {
        Err(problems)
    }
}

// ---- words ----------------------------------------------------------------------------------------

/// A program's or folder's label (a key of the resources); its tip is the key with `-tip`.
#[must_use]
pub fn tool_label(tool: Tool) -> &'static str {
    match tool {
        Tool::Azinit => "azctl-lt-azinit",
        Tool::VmImage => "azctl-lt-vm-image",
        Tool::VmDisks => "azctl-lt-vm-disks",
        Tool::QemuX86 => "azctl-lt-qemu-x86",
        Tool::QemuArm => "azctl-lt-qemu-arm",
        Tool::Sqld => "azctl-lt-sqld",
        Tool::Node => "azctl-lt-node",
        Tool::Wrangler => "azctl-lt-wrangler",
        Tool::IrohRelay => "azctl-lt-iroh-relay",
        Tool::AzDrive => "azctl-lt-azdrive",
        Tool::StateDir => "azctl-lt-state-dir",
    }
}

fn tool_tip(tool: Tool) -> &'static str {
    match tool {
        Tool::Azinit => "azctl-lt-azinit-tip",
        Tool::VmImage => "azctl-lt-vm-image-tip",
        Tool::VmDisks => "azctl-lt-vm-disks-tip",
        Tool::QemuX86 => "azctl-lt-qemu-x86-tip",
        Tool::QemuArm => "azctl-lt-qemu-arm-tip",
        Tool::Sqld => "azctl-lt-sqld-tip",
        Tool::Node => "azctl-lt-node-tip",
        Tool::Wrangler => "azctl-lt-wrangler-tip",
        Tool::IrohRelay => "azctl-lt-iroh-relay-tip",
        Tool::AzDrive => "azctl-lt-azdrive-tip",
        Tool::StateDir => "azctl-lt-state-dir-tip",
    }
}

/// Whether a tool is a folder (Browse picks a folder).
fn is_folder(tool: Tool) -> bool {
    matches!(tool, Tool::VmImage | Tool::VmDisks | Tool::StateDir)
}

/// A service's label (a key of the resources).
#[must_use]
pub fn role_label(role: Role) -> &'static str {
    match role {
        Role::TokenServer => "azctl-lt-svc-token",
        Role::LoadBalancer => "azctl-lt-svc-lb",
        Role::FaultProxy => "azctl-lt-svc-proxy",
        Role::LocalCa => "azctl-lt-svc-ca",
        Role::PaymentSandbox => "azctl-lt-svc-sandbox",
        Role::Relay => "azctl-lt-svc-relay",
    }
}

fn role_tip(role: Role) -> &'static str {
    match role {
        Role::TokenServer => "azctl-lt-svc-token-tip",
        Role::LoadBalancer => "azctl-lt-svc-lb-tip",
        Role::FaultProxy => "azctl-lt-svc-proxy-tip",
        Role::LocalCa => "azctl-lt-svc-ca-tip",
        Role::PaymentSandbox => "azctl-lt-svc-sandbox-tip",
        Role::Relay => "azctl-lt-svc-relay-tip",
    }
}

/// Where a candidate was found, in words (a key of the resources).
#[must_use]
pub fn source_words(source: Source) -> &'static str {
    match source {
        Source::Setting => "azctl-lt-from-setting",
        Source::BesideProgram => "azctl-lt-from-beside",
        Source::AppBundle => "azctl-lt-from-bundle",
        Source::RepoRelease => "azctl-lt-from-repo-release",
        Source::RepoDebug => "azctl-lt-from-repo-debug",
        Source::Path => "azctl-lt-from-path",
        Source::Homebrew => "azctl-lt-from-homebrew",
        Source::Installed => "azctl-lt-from-installed",
        Source::Download => "azctl-lt-from-download",
        Source::RepoOut => "azctl-lt-from-repo-out",
        Source::Repo => "azctl-lt-from-repo",
        Source::Home => "azctl-lt-from-home",
    }
}

/// The words a problem's field goes by on the page.
fn field_words(key: &str) -> String {
    if let Some(k) = key.strip_prefix("paths.") {
        if let Some(tool) = Tool::ALL.into_iter().find(|x| x.key() == k) {
            return t(tool_label(tool));
        }
    }
    if let Some(k) = key.strip_prefix("services.").and_then(|k| k.strip_suffix(".port")) {
        if let Some(r) = Role::ALL.into_iter().find(|x| x.key() == k) {
            return t(role_label(r));
        }
    }
    if let Some(p) = key.strip_prefix("shapes.").and_then(Preset::parse) {
        return crate::local::preset_name(p);
    }
    t(match key {
        "services.port_base" => "azctl-lt-port-base",
        "vms.memory_mb" => "azctl-lt-vm-memory",
        "vms.cpus" => "azctl-lt-vm-cpus",
        "vms.profile" => "azctl-lt-vm-profile",
        "vms.new_disk_gib" => "azctl-lt-vm-new-disk",
        _ => "azctl-lt-setting",
    })
}

// ---- the page --------------------------------------------------------------------------------------

/// The page: what is wrong (when Save found something), the four parts, Save.
pub fn page(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let report = match s.doc(REPORT_KEY).map(|d| &d.body) {
        Some(Body::LocalReport(r)) => Some(r),
        _ => None,
    };
    let mut problems: Vec<&Problem> = s.lt_problems.iter().collect();
    if let Some(r) = report {
        problems.extend(r.problems.iter().filter(|p| !s.lt_problems.contains(p)));
    }
    col.add_child(form_row(vec![
        primary("azctl-lt-save", "lt-save", app, Act::LocalSettingsSave),
        button("azctl-lt-look-again", "lt-look", app, Act::LocalSettingsLook),
        button("azctl-lt-reset", "lt-reset", app, Act::LocalSettingsReset),
    ]));
    for p in problems {
        col.add_child(note(
            t_args(
                "azctl-lt-problem",
                &[
                    ("setting", Arg::from(field_words(&p.field))),
                    ("why", Arg::from(p.message.as_str())),
                ],
            ),
            Tone::Bad,
        ));
    }
    col.add_child(paths_card(s, app, report));
    col.add_child(services_card(s, app));
    col.add_child(stack_card(s, app));
    col.add_child(vms_card(s, app, report));
    col.add_child(shapes_card(s, app));
}

/// A tool's status badge: found (with its version), the chosen one gone, missing, not needed.
fn status(r: &ToolReport, chosen: bool) -> Dom {
    match (&r.used, chosen) {
        (Some(_), _) => badge(
            r.version.as_ref().map_or_else(
                || t("azctl-lt-found"),
                |v| t_args("azctl-lt-found-version", &[("version", Arg::from(v.as_str()))]),
            ),
            Tone::Ok,
        ),
        (None, true) => badge(t("azctl-lt-gone"), Tone::Bad),
        (None, false) if r.need == Need::Optional => badge(t("azctl-lt-not-needed"), Tone::Muted),
        (None, false) => badge(t("azctl-lt-missing"), Tone::Warn),
    }
}

/// Where a candidate is, and where it was found.
fn candidate_words(c: &Candidate) -> String {
    t_args(
        "azctl-lt-candidate",
        &[
            ("path", Arg::from(c.path.display().to_string())),
            ("source", Arg::from(t(source_words(c.source)))),
        ],
    )
}

/// The programs and folders: one row each.
fn paths_card(s: &AzCtl, app: &RefAny, report: Option<&LocalReport>) -> Dom {
    let mut body = vcol("min-width: 0px; gap: 10px;", Vec::new());
    for tool in Tool::ALL {
        let f = path_field(tool);
        let stem = format!("lt-path-{}", tool.key());
        let mut row = vec![
            field(tool_label(tool), f, s, app, &stem, "azctl-lt-found-by-itself", 360.0),
            button(
                "azctl-lt-browse",
                &format!("{stem}-browse"),
                app,
                Act::Browse {
                    field: f,
                    folder: is_folder(tool),
                },
            ),
            info(tool_tip(tool)),
        ];
        let item = report.and_then(|r| r.items.iter().find(|i| i.tool == tool));
        if let Some(i) = item {
            row.push(status(i, s.local_cfg.paths.get(tool).is_some()));
        }
        let mut block = vcol("min-width: 0px;", vec![form_row(row)]);
        if let Some(i) = item {
            match &i.used {
                Some(c) => block.add_child(quiet(t_args(
                    "azctl-lt-uses",
                    &[("what", Arg::from(candidate_words(c)))],
                ))),
                None => block.add_child(quiet(tr("azctl-lt-none-found"))),
            }
            // the other places it was found: one click makes one of them the setting
            for c in i
                .candidates
                .iter()
                .filter(|c| c.found && Some(&c.path) != i.used.as_ref().map(|u| &u.path))
                .take(3)
            {
                block.add_child(hrow(
                    "gap: 6px; align-items: center;",
                    vec![
                        quiet(t_args(
                            "azctl-lt-also-found",
                            &[("what", Arg::from(candidate_words(c)))],
                        )),
                        button(
                            "azctl-lt-use",
                            &format!("{stem}-use-{}", source_words(c.source)),
                            app,
                            Act::LocalSettingsUse {
                                field: f,
                                path: c.path.display().to_string(),
                            },
                        ),
                    ],
                ));
            }
        }
        body.add_child(block);
    }
    card_help("azctl-lt-paths", "azctl-lt-paths-tip", Vec::new(), body)
}

/// The services: the port base, then each service's switch and port.
fn services_card(s: &AzCtl, app: &RefAny) -> Dom {
    let base = s.local_cfg.services.base();
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        field(
            "azctl-lt-port-base",
            Field::LtPortBase,
            s,
            app,
            "lt-port-base",
            &base.to_string(),
            100.0,
        ),
        info("azctl-lt-port-base-tip"),
    ]));
    for role in Role::ALL {
        let on = s.forms.toggle(Toggle::Service(role), false);
        let default = azctl::localcfg::on_base(base, role.default_port());
        body.add_child(form_row(vec![
            toggle(
                role_label(role),
                on,
                &format!("lt-svc-{}", role.key()),
                app,
                Toggle::Service(role),
            ),
            field(
                "azctl-lt-port",
                port_field(role),
                s,
                app,
                &format!("lt-port-{}", role.key()),
                &default.to_string(),
                100.0,
            ),
            info(role_tip(role)),
        ]));
    }
    body.add_child(quiet(tr("azctl-lt-services-note")));
    card_help("azctl-lt-services", "azctl-lt-services-tip", Vec::new(), body)
}

/// The stack's databases (built in or the external sqld; on disk or in memory) and the parts
/// the Local stack card starts by default.
fn stack_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new());
    for w in LtSwitch::ALL {
        let on = s.forms.toggle(Toggle::Lt(w), false);
        body.add_child(form_row(vec![
            toggle(w.label(), on, w.key(), app, Toggle::Lt(w)),
            info(w.tip()),
        ]));
    }
    body.add_child(quiet(tr("azctl-lt-stack-note")));
    card_help("azctl-lt-stack", "azctl-lt-stack-tip", Vec::new(), body)
}

/// The VMs: memory, cores, which kind, a new disk's size.
fn vms_card(s: &AzCtl, app: &RefAny, report: Option<&LocalReport>) -> Dom {
    let mut profiles = vec![(String::new(), t("azctl-lt-vm-profile-native"))];
    profiles.extend(
        report
            .map(|r| r.vm_profiles.clone())
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.clone(), p)),
    );
    let body = vcol(
        "min-width: 0px;",
        vec![
            form_row(vec![
                field("azctl-lt-vm-memory", Field::LtVmMemory, s, app, "lt-vm-memory", "azctl-lt-by-preset", 140.0),
                info("azctl-lt-vm-memory-tip"),
                field("azctl-lt-vm-cpus", Field::LtVmCpus, s, app, "lt-vm-cpus", "2", 80.0),
                info("azctl-lt-vm-cpus-tip"),
            ]),
            form_row(vec![
                pick("azctl-lt-vm-profile", Field::LtVmProfile, &profiles, s, app, "lt-vm-profile", 260.0),
                info("azctl-lt-vm-profile-tip"),
                field("azctl-lt-vm-new-disk", Field::LtVmNewDisk, s, app, "lt-vm-new-disk", "4", 80.0),
                info("azctl-lt-vm-new-disk-tip"),
            ]),
        ],
    );
    card_help("azctl-lt-vms", "azctl-lt-vms-tip", Vec::new(), body)
}

/// The presets' shapes: servers, disks per server, data and spare pieces, and what the shape
/// means.
fn shapes_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("min-width: 0px;", Vec::new());
    for preset in Preset::ALL {
        let [servers, disks, k, m] = shape_fields(preset);
        let stem = format!("lt-shape-{}", preset.name());
        let shape = s.local_cfg.shape(preset);
        body.add_child(crate::ui::para(crate::local::preset_name(preset), crate::look::FIELD_LABEL));
        body.add_child(form_row(vec![
            field("azctl-lt-servers", servers, s, app, &format!("{stem}-servers"), "", 70.0),
            field("azctl-lt-disks", disks, s, app, &format!("{stem}-disks"), "", 70.0),
            field("azctl-lt-k", k, s, app, &format!("{stem}-k"), "", 70.0),
            field("azctl-lt-m", m, s, app, &format!("{stem}-m"), "", 70.0),
            info("azctl-lt-shape-tip"),
        ]));
        body.add_child(quiet(crate::local::preset_tip(preset, &shape)));
    }
    card_help("azctl-lt-presets", "azctl-lt-presets-tip", Vec::new(), body)
}

#[cfg(test)]
#[path = "tests/localtest_tests.rs"]
mod tests;
