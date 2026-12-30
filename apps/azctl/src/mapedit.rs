//! The cluster-map editor, the Map sub-page of Servers & disks: the cluster map as a picture of
//! datacenters, servers and disks the operator changes by clicking them, what the layout survives
//! always in view, the space before and after, the placement rule as a choice with what each one
//! survives, the unpublished changes in sentences with who made them, Undo and Discard, the
//! preview before Apply (with a typed word when protection drops), and the data moving after it.
//!
//! The library computes all of it ([`azctl::api::map_editor`] and its siblings, typed calls);
//! this module only puts it into words and draws it. The words are plain functions without azul
//! types, so the tests read them. A local environment's map is edited the same way; there Add a
//! server and Add a disk start them in the environment itself.

use azctl::api::{
    Capacity, Change, DcTile, DiskState, DiskTile, Edit, EditError, EditorDoc, KeyState, KeyUse,
    MapField, MapPart, Mark, MoveState, Preview, Problem, RebalanceDoc, RebalanceView, RuleChoice,
    RuleOption, ServerTile, Shape, StepLine, Survives, TestGap, Tracker, TrustedFor, UnreadMap,
};
use azul::{prelude::*, widgets::Popover};
use serde_json::Value;

use crate::forms::Field;
use crate::l10n::{decimal, t, t_args, tr, Arg};
use crate::model::{Body, Document, Parsed};
use crate::pages::{place, Fetch, Page};
use crate::runner::{Call, Work};
use crate::ui::{
    self, badge, button, button_with_tip, div, facts_words, field, form_row, hrow, note, para,
    pick, primary, quiet, text, tip_words, unable, vcol, Tone,
};
use crate::{format, ids, look, Act, AzCtl};

// ==== the slots and the documents ====

/// The editor's view of the environment (`map_editor`, and every step's answer).
pub const EDITOR_KEY: &str = "map-editor";
/// The preview before Apply (fetched on its button only).
pub const PREVIEW_KEY: &str = "map-preview";
/// The looks at the moves after a change.
pub const MOVES_KEY: &str = "map-moves";
/// This computer's cluster-map key (looked at on its button only: the key store may ask).
pub const KEY_KEY: &str = "map-key";

/// The editor's fetch when the page shows (a typed call).
pub const EDITOR: [&str; 2] = ["map", "editor"];
/// One look at the moves (a typed call).
pub const MOVES: [&str; 2] = ["map", "moves"];

/// What the editor's calls answer.
#[derive(Debug, Clone, PartialEq)]
pub enum MapBody {
    Editor(EditorDoc),
    Preview(Preview),
    Key(KeyState),
}

/// The commands whose documents [`read_body`] reads (the E2E's fake answers them as JSON).
#[must_use]
pub fn handles(command: &str) -> bool {
    matches!(
        command,
        "map editor" | "map edit" | "map preview" | "map key"
    )
}

/// A document of one of [`handles`]' commands.
///
/// # Errors
/// A document that does not read as its command's.
pub fn read_body(command: &str, v: Value) -> Result<MapBody, String> {
    let e = |e: serde_json::Error| e.to_string();
    Ok(match command {
        "map preview" => MapBody::Preview(serde_json::from_value(v).map_err(e)?),
        "map key" => MapBody::Key(serde_json::from_value(v).map_err(e)?),
        _ => MapBody::Editor(serde_json::from_value(v).map_err(e)?),
    })
}

/// The editor's document, when it arrived.
#[must_use]
pub fn editor_doc(s: &AzCtl) -> Option<&EditorDoc> {
    match s.doc(EDITOR_KEY).map(|d| &d.body) {
        Some(Body::MapEditor(b)) => match &**b {
            MapBody::Editor(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

/// The preview, when it arrived.
#[must_use]
pub fn preview_doc(s: &AzCtl) -> Option<&Preview> {
    match s.doc(PREVIEW_KEY).map(|d| &d.body) {
        Some(Body::MapEditor(b)) => match &**b {
            MapBody::Preview(p) => Some(p),
            _ => None,
        },
        _ => None,
    }
}

/// The key's state, once its button asked.
fn key_state(s: &AzCtl) -> Option<&KeyState> {
    match s.doc(KEY_KEY).map(|d| &d.body) {
        Some(Body::MapEditor(b)) => match &**b {
            MapBody::Key(k) => Some(k),
            _ => None,
        },
        _ => None,
    }
}

// ==== the editor's state and its buttons ====

/// What the window keeps for the editor between frames ([`AzCtl::map`]).
#[derive(Debug, Default)]
pub struct EditorState {
    /// The operator opened the preview; a step on the draft closes it (it would be stale).
    pub previewing: bool,
    /// The map version an Apply published, until the servers settled under it: the moves are
    /// watched until then even before they start.
    pub awaiting: Option<u64>,
    /// The moves are polled (after an Apply, and while a look says data moves).
    pub watching: bool,
    /// The successive looks at the moves (the rate, the time to go) and the newest view.
    pub tracker: Tracker,
    pub moves: Option<RebalanceView>,
}

/// The editor's buttons.
#[derive(Debug, Clone, PartialEq)]
pub enum MapAct {
    /// A step on the draft.
    Edit(Edit),
    /// Add the datacenter typed into the form.
    AddDc,
    /// The Custom rule with the limits picked.
    CustomRule,
    /// Fetch the preview (again: a new link speed).
    Preview,
    ClosePreview,
    /// Publish after the preview (and the typed word when protection drops).
    Apply,
    /// Add a server to this datacenter: the Add-server steps, or in the local environment one
    /// more server there.
    AddServer {
        dc: String,
    },
    /// One more disk for this server of the local environment.
    AddDisk {
        server: String,
    },
    /// Look at this computer's cluster-map key, or make one.
    Key {
        create: bool,
    },
}

/// A typed call into `key`'s slot as a fetch of the Servers page (its answer replaces the
/// slot's document); the job's id.
fn run(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    key: &str,
    call: Call,
    long: bool,
) -> Option<u64> {
    let args = call.args();
    let spec = crate::JobSpec {
        purpose: crate::Purpose::Fetch {
            key: key.to_string(),
        },
        args: args.clone(),
        page: Page::Servers,
        label: args.join(" "),
        long,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    };
    let work = Work::Call {
        call,
        env: s.env.clone(),
    };
    let id = crate::start_work(app, s, info, spec, work)?;
    s.slots.entry(key.to_string()).or_default().begin(id, args);
    Some(id)
}

/// A change that needs no plan of its own (`label`: its action's name), its outcome on the
/// Servers page, which is fetched again after it.
fn change(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, call: Call, label: &str) {
    let spec = crate::JobSpec {
        purpose: crate::Purpose::Submit {
            label: label.to_string(),
        },
        args: call.args(),
        page: Page::Servers,
        label: label.to_string(),
        long: true,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    };
    let work = Work::Call {
        call,
        env: s.env.clone(),
    };
    crate::start_work(app, s, info, spec, work);
}

/// A step on the draft: one at a time, since each reads and writes the draft's file.
fn step(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, edit: Edit) {
    if s.fetching(EDITOR_KEY) {
        s.say(t("azctl-mapedit-busy"));
        return;
    }
    s.map.previewing = false;
    run(app, s, info, EDITOR_KEY, Call::MapEdit(edit), false);
}

/// What an editor button does.
pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: MapAct) {
    match a {
        MapAct::Edit(e) => step(app, s, info, e),
        MapAct::AddDc => {
            let name = s.forms.get(Field::MapDcName).trim().to_string();
            let metro = s.forms.get(Field::MapDcMetro).trim().to_string();
            if name.is_empty() {
                crate::form_error(s, Page::Servers, &t("azctl-mapedit-dc-name-missing"));
                return;
            }
            s.forms.clear(Field::MapDcName);
            s.forms.clear(Field::MapDcMetro);
            step(app, s, info, Edit::AddDc { name, metro });
        }
        MapAct::CustomRule => {
            let now = editor_doc(s)
                .and_then(|d| d.rule)
                .map(RuleChoice::rule)
                .unwrap_or(RuleChoice::OneServer.rule());
            let limit = |f: Field, now: u8| match s.forms.get(f).trim() {
                "" => Some(now),
                v => v.parse::<u8>().ok(),
            };
            match (
                limit(Field::MapPerServer, now.max_per_server),
                limit(Field::MapPerDc, now.max_per_dc),
            ) {
                (Some(per_server), Some(per_dc)) => step(
                    app,
                    s,
                    info,
                    Edit::SetRule {
                        rule: RuleChoice::Custom { per_server, per_dc },
                    },
                ),
                _ => crate::form_error(s, Page::Servers, &t("azctl-mapedit-custom-pick")),
            }
        }
        MapAct::Preview => {
            s.map.previewing = true;
            s.forms.clear(Field::MapConfirm);
            let link = link_of(s.forms.get(Field::MapLink));
            run(app, s, info, PREVIEW_KEY, Call::MapPreview { link }, true);
        }
        MapAct::ClosePreview => s.map.previewing = false,
        MapAct::Apply => apply(app, s, info),
        MapAct::AddServer { dc } => {
            if editor_doc(s).is_some_and(|d| d.local) {
                if let Some(why) = local_server_blocked(s) {
                    crate::form_error(s, Page::Servers, &why);
                    return;
                }
                change(app, s, info, Call::DevNodeAdd, "dev node add");
            } else {
                // the Add-server steps register it, with this datacenter filled in
                s.forms.set(Field::SrvDc, &dc);
                crate::act_on(
                    app,
                    s,
                    info,
                    Act::Section(Page::Servers, place::SERVERS_ADD),
                );
            }
        }
        MapAct::AddDisk { server } => {
            if let Some(why) = local_disk_blocked(s) {
                crate::form_error(s, Page::Servers, &t(why));
                return;
            }
            let vms = s.quick().is_some_and(|q| q.mode == "vms");
            match crate::local::disk_add_call(&server, vms, s.forms.get(Field::LocalDiskSize)) {
                Ok(call) => change(app, s, info, call, "dev disk add"),
                Err(why) => crate::form_error(s, Page::Servers, &why),
            }
        }
        MapAct::Key { create } => {
            run(app, s, info, KEY_KEY, Call::MapKey { create }, false);
        }
    }
}

/// Apply: the preview must allow it and, when it lowers protection, the word must be typed.
fn apply(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    let Some(p) = preview_doc(s).cloned() else {
        crate::form_error(s, Page::Servers, &t("azctl-mapedit-apply-no-preview"));
        return;
    };
    if !p.ok {
        crate::form_error(s, Page::Servers, &t("azctl-mapedit-apply-blocked"));
        return;
    }
    if !azctl::api::confirmed(&p, s.forms.get(Field::MapConfirm)) {
        let word = p.confirm_word.clone().unwrap_or_default();
        crate::form_error(
            s,
            Page::Servers,
            &t_args("azctl-mapedit-confirm-wrong", &[("word", Arg::from(word))]),
        );
        return;
    }
    let to = p.to_epoch;
    // the draft the preview showed: azctl publishes that one or nothing
    let draft = Some(p.draft_hash.clone()).filter(|h| !h.is_empty());
    let link = link_of(s.forms.get(Field::MapLink));
    s.forms.clear(Field::MapConfirm);
    s.map.previewing = false;
    s.map.awaiting = Some(to);
    s.map.watching = true;
    s.map.tracker = Tracker::default();
    s.map.moves = None;
    change(app, s, info, Call::MapApply { link, draft }, "map apply");
}

/// Why Add a server cannot run in the local environment now, in words.
fn local_server_blocked(s: &AzCtl) -> Option<String> {
    let adding = s.jobs.iter().any(|j| crate::local::is_add(&j.label));
    match s.quick() {
        Some(q) if s.light().state.runs() => crate::local::node_add_blocked(q, adding, s.host_mb),
        _ => Some(t("azctl-mapedit-local-not-running")),
    }
}

/// Why Add a disk cannot run in the local environment now (a key of the resources).
fn local_disk_blocked(s: &AzCtl) -> Option<&'static str> {
    let adding = s.jobs.iter().any(|j| crate::local::is_add(&j.label));
    match s.quick() {
        Some(q) if s.light().state.runs() => crate::local::disk_add_blocked(q, adding),
        _ => Some("azctl-mapedit-local-not-running"),
    }
}

/// The look a fetch of [`MOVES_KEY`] answered (none for any other slot, or a failure).
#[must_use]
pub fn fresh_moves(key: &str, parsed: &Parsed) -> Option<RebalanceDoc> {
    match parsed {
        Parsed::Doc(Document {
            body: Body::Rebalance(d),
            ..
        }) if key == MOVES_KEY => Some(d.clone()),
        _ => None,
    }
}

/// Whether the moves are still worth a look: data moves, a server did not answer, or the version
/// an Apply published has not settled on every server yet. `map_epoch` is the published version,
/// not one the servers reached (ARCH27 K1-4); only `settled` says every server has settled under
/// it, and a look that cannot say (none) is no proof. K5: a server that did not answer is no
/// "settled" either: watching stopped while a server was silent.
#[must_use]
pub fn still_watching(view: &RebalanceView, awaiting: Option<u64>) -> bool {
    let d = &view.doc;
    let silent = d.nodes.iter().any(|n| n.error.is_some());
    let settled = awaiting.is_none_or(|to| {
        d.map_epoch.is_some_and(|e| e >= to) && d.settled == Some(true) && !silent
    });
    d.state != MoveState::Idle || !settled
}

/// A new look at the moves: the tracker's view, and whether to keep watching.
pub fn took_moves(s: &mut AzCtl, doc: RebalanceDoc) {
    let view = s.map.tracker.push(doc);
    s.map.watching = still_watching(&view, s.map.awaiting);
    if !s.map.watching {
        s.map.awaiting = None;
    }
    s.map.moves = Some(view);
}

/// The poll: one more look at the moves while the Map sub-page shows and they are watched.
pub(crate) fn poll(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    let shown = s.page == Page::Servers && s.filters.section(Page::Servers) == place::SERVERS_MAP;
    if !shown || s.env.is_none() || !s.map.watching || s.fetching(MOVES_KEY) {
        return;
    }
    crate::fetch(
        app,
        s,
        info,
        Fetch::new(MOVES_KEY, &MOVES),
        Page::Servers,
        false,
    );
}

/// The page's fetches of the editor: its view and one look at the moves.
#[must_use]
pub fn fetches() -> Vec<Fetch> {
    vec![
        Fetch::new(EDITOR_KEY, &EDITOR),
        Fetch::new(MOVES_KEY, &MOVES),
    ]
}

// ==== the words (no azul types) ====

/// The link speeds the preview offers, Gbit/s (empty: azctl's standard estimate).
pub const LINKS: [&str; 6] = ["", "1", "10", "25", "40", "100"];

/// The bytes a second a link of `gbit` (typed or picked) moves at: 80 % of its line rate, as
/// azctl's own estimate takes it. None: azctl's standard.
#[must_use]
pub fn link_of(gbit: &str) -> Option<u64> {
    let g: f64 = gbit
        .trim()
        .parse()
        .ok()
        .filter(|g: &f64| g.is_finite() && *g > 0.0)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a speed far below 2^63
    Some((g * 100_000_000.0) as u64)
}

/// The link speed choices as (value, words).
#[must_use]
pub fn link_choices() -> Vec<(String, String)> {
    LINKS
        .iter()
        .map(|g| {
            let words = if g.is_empty() {
                t_args(
                    "azctl-mapedit-link-standard",
                    &[(
                        "gbit",
                        Arg::from(azctl::api::DEFAULT_LINK_BYTES_PER_SEC / 100_000_000),
                    )],
                )
            } else {
                format!("{g} Gbit/s")
            };
            ((*g).to_string(), words)
        })
        .collect()
}

/// A size as the page writes it.
fn size(bytes: u64) -> String {
    format::bytes(i64::try_from(bytes).unwrap_or(i64::MAX))
}

/// A disk's share (1000 is its full share) as a percentage.
#[must_use]
pub fn share_words(weight_milli: u32) -> String {
    if weight_milli.is_multiple_of(10) {
        format!("{} %", weight_milli / 10)
    } else {
        decimal(&format!("{}.{} %", weight_milli / 10, weight_milli % 10))
    }
}

/// `p` permille as a percentage with one decimal.
fn permille_words(p: u32) -> String {
    decimal(&format!("{}.{} %", p / 10, p % 10))
}

/// A disk's state in words.
#[must_use]
pub fn state_words(state: DiskState) -> String {
    crate::plain::map_disk_state(state.as_str())
}

/// A rule in words, with the numbers it puts a chunk's pieces by.
#[must_use]
pub fn rule_words(choice: RuleChoice) -> String {
    let rule = choice.rule();
    let (servers, dcs) = azctl::api::rule_needs(rule);
    let per = Arg::from(u32::from(rule.max_per_server));
    let per_dc = Arg::from(u32::from(rule.max_per_dc));
    match choice {
        RuleChoice::OneServer => t("azctl-mapedit-rule-one-server"),
        RuleChoice::ThreeServers => t_args(
            "azctl-mapedit-rule-three-servers",
            &[("servers", Arg::from(servers)), ("per", per)],
        ),
        RuleChoice::ThreeDcsOneServer => t_args(
            "azctl-mapedit-rule-dcs-one-server",
            &[("dcs", Arg::from(dcs))],
        ),
        RuleChoice::ThreeDcsTwoServers => t_args(
            "azctl-mapedit-rule-dcs-two-servers",
            &[("dcs", Arg::from(dcs))],
        ),
        RuleChoice::ThreeDcs => t_args("azctl-mapedit-rule-dcs", &[("dcs", Arg::from(dcs))]),
        RuleChoice::ManyDcs => t_args("azctl-mapedit-rule-many-dcs", &[("perdc", per_dc)]),
        RuleChoice::Custom { .. } => t_args(
            "azctl-mapedit-rule-custom",
            &[("per", per), ("perdc", per_dc)],
        ),
    }
}

/// ✔ or ✘.
fn mark(ok: bool) -> &'static str {
    if ok {
        "\u{2714}"
    } else {
        "\u{2718}"
    }
}

/// "a disk ✔, a server ✘, a datacenter ✘", or that nothing can be stored yet: what a layout
/// survives, for a sentence around it.
#[must_use]
pub fn survives_line(s: &Survives) -> String {
    if !s.placeable {
        return t("azctl-mapedit-survives-nothing");
    }
    t_args(
        "azctl-mapedit-survives",
        &[
            ("disk", Arg::from(mark(s.disk))),
            ("server", Arg::from(mark(s.server))),
            ("dc", Arg::from(mark(s.dc))),
        ],
    )
}

/// Why it survives what it does: one sentence for a disk, a server and a datacenter each.
#[must_use]
pub fn why_lines(s: &Survives, shape: Shape) -> Vec<String> {
    let total = u32::from(shape.pieces());
    let data = u32::from(shape.data);
    if !s.placeable {
        return vec![t_args(
            "azctl-mapedit-why-unplaceable",
            &[("total", Arg::from(total)), ("disks", Arg::from(s.disks))],
        )];
    }
    let level = |ok: bool, per: u8, ok_key: &str, bad_key: &str| {
        let per = u32::from(per);
        t_args(
            if ok { ok_key } else { bad_key },
            &[
                ("per", Arg::from(per)),
                ("total", Arg::from(total)),
                ("left", Arg::from(total.saturating_sub(per))),
                ("data", Arg::from(data)),
            ],
        )
    };
    vec![
        t_args(
            "azctl-mapedit-why-disk",
            &[("spare", Arg::from(u32::from(shape.spare)))],
        ),
        level(
            s.server,
            s.per_server,
            "azctl-mapedit-why-server-ok",
            "azctl-mapedit-why-server-bad",
        ),
        level(
            s.dc,
            s.per_dc,
            "azctl-mapedit-why-dc-ok",
            "azctl-mapedit-why-dc-bad",
        ),
    ]
}

/// The protection in plain words: the chunk's shape and what it may lose.
#[must_use]
pub fn shape_words(shape: Shape, placeable: bool) -> String {
    let args = [
        ("data", Arg::from(u32::from(shape.data))),
        ("spare", Arg::from(u32::from(shape.spare))),
        ("total", Arg::from(u32::from(shape.pieces()))),
    ];
    if placeable {
        t_args("azctl-mapedit-shape", &args)
    } else {
        t_args("azctl-mapedit-shape-unplaceable", &args)
    }
}

/// What a key of the map is for.
fn key_use_words(of: KeyUse) -> String {
    match of {
        KeyUse::Identity { group } => t_args(
            "azctl-mapedit-key-identity",
            &[("group", Arg::from(u32::from(group)))],
        ),
        KeyUse::Payments => t("azctl-mapedit-key-payments"),
    }
}

/// How long a key counts.
fn trusted_words(time: TrustedFor) -> String {
    let from = format::utc(time.from.get());
    match time.until {
        None => t_args("azctl-mapedit-trusted-on", &[("from", Arg::from(from))]),
        Some(until) => t_args(
            "azctl-mapedit-trusted-until",
            &[
                ("from", Arg::from(from)),
                ("until", Arg::from(format::utc(until.get()))),
            ],
        ),
    }
}

/// What a changed value belongs to.
fn part_words(part: &MapPart) -> String {
    match part {
        MapPart::Map => t("azctl-mapedit-part-map"),
        MapPart::Class { name } => t_args("azctl-mapedit-part-class", &[("name", Arg::from(name))]),
        MapPart::Dc { name } => t_args("azctl-mapedit-part-dc", &[("name", Arg::from(name))]),
        MapPart::Server { name } => {
            t_args("azctl-mapedit-part-server", &[("name", Arg::from(name))])
        }
        MapPart::Disk { disk, server } => t_args(
            "azctl-mapedit-part-disk",
            &[
                ("disk", Arg::from(disk.to_string())),
                ("server", Arg::from(server)),
            ],
        ),
        MapPart::Group { group } => t_args(
            "azctl-mapedit-part-group",
            &[("group", Arg::from(u32::from(*group)))],
        ),
    }
}

/// Which value of the map it is.
fn field_words(field: MapField) -> String {
    match field {
        MapField::Cluster | MapField::Name => t("azctl-mapedit-field-name"),
        MapField::Root => t("azctl-mapedit-field-root"),
        MapField::Formats => t("azctl-mapedit-field-formats"),
        MapField::Placement => t("azctl-mapedit-field-placement"),
        MapField::GroupBits => t("azctl-mapedit-field-group-bits"),
        MapField::VoteCount => t("azctl-mapedit-field-votes"),
        MapField::Receipts => t("azctl-mapedit-field-receipts"),
        MapField::SignUp => t("azctl-mapedit-field-sign-up"),
        MapField::PayAt => t("azctl-mapedit-field-pay-at"),
        MapField::TimeServers => t("azctl-mapedit-field-time-servers"),
        MapField::Pieces => t("azctl-mapedit-field-pieces"),
        MapField::EveryDc => t("azctl-mapedit-field-every-dc"),
        MapField::EveryServer => t("azctl-mapedit-field-every-server"),
        MapField::Metro => t("azctl-mapedit-field-metro"),
        MapField::Datacenter => t("azctl-mapedit-field-dc"),
        MapField::Key => t("azctl-mapedit-field-key"),
        MapField::LinkKey => t("azctl-mapedit-field-link-key"),
        MapField::BoxKey => t("azctl-mapedit-field-box-key"),
        MapField::Address => t("azctl-mapedit-field-address"),
        MapField::AppAddress => t("azctl-mapedit-field-app-address"),
        MapField::Server => t("azctl-mapedit-field-server"),
        MapField::Tag => t("azctl-mapedit-field-tag"),
        MapField::Capacity => t("azctl-mapedit-field-capacity"),
        MapField::IdentityGivenOut => t("azctl-mapedit-field-identity-given-out"),
        MapField::IdentitySignsFrom => t("azctl-mapedit-field-identity-signs-from"),
        MapField::CredentialGivenOut => t("azctl-mapedit-field-credential-given-out"),
        MapField::CredentialSignsFrom => t("azctl-mapedit-field-credential-signs-from"),
    }
}

/// A value of the map as it stands there; a switch in the window's own words.
fn value_words(field: MapField, value: Option<&str>) -> String {
    match (field, value) {
        (_, None) => "\u{2013}".to_string(),
        (MapField::EveryDc | MapField::EveryServer, Some("yes")) => t("azctl-word-yes"),
        (MapField::EveryDc | MapField::EveryServer, Some("no")) => t("azctl-word-no"),
        (MapField::SignUp, Some("paid")) => t("azctl-mapedit-sign-up-paid"),
        (MapField::SignUp, Some("invited")) => t("azctl-mapedit-sign-up-invited"),
        (MapField::PayAt, Some("nobody")) => t("azctl-mapedit-pay-at-nobody"),
        (MapField::TimeServers, Some("program")) => t("azctl-mapedit-time-servers-program"),
        (_, Some(value)) => value.to_string(),
    }
}

/// A change in a sentence.
#[must_use]
pub fn change_words(c: &Change) -> String {
    let disk_args = |disk: u32, server: &str| {
        vec![
            ("disk", Arg::from(disk.to_string())),
            ("server", Arg::from(server)),
        ]
    };
    match c {
        Change::FirstMap {
            cluster,
            operator,
            root,
            rule,
        } => t_args(
            "azctl-mapedit-change-first",
            &[
                ("cluster", Arg::from(cluster)),
                ("operator", Arg::from(operator)),
                ("root", Arg::from(root)),
                ("rule", Arg::from(rule_words(*rule))),
            ],
        ),
        Change::Rule { from, to } => t_args(
            "azctl-mapedit-change-rule",
            &[
                ("from", Arg::from(rule_words(*from))),
                ("to", Arg::from(rule_words(*to))),
            ],
        ),
        Change::ClassRule { class, from, to } => t_args(
            "azctl-mapedit-change-class-rule",
            &[
                ("name", Arg::from(class)),
                ("from", Arg::from(rule_words(*from))),
                ("to", Arg::from(rule_words(*to))),
            ],
        ),
        Change::ClassJoins {
            class,
            data,
            spare,
            rule,
        } => t_args(
            "azctl-mapedit-change-class",
            &[
                ("name", Arg::from(class)),
                ("data", Arg::from(u32::from(*data))),
                ("spare", Arg::from(u32::from(*spare))),
                ("rule", Arg::from(rule_words(*rule))),
            ],
        ),
        Change::ClassLeaves { class } => t_args(
            "azctl-mapedit-change-class-gone",
            &[("name", Arg::from(class))],
        ),
        Change::Operator { from, to } => t_args(
            "azctl-mapedit-change-operator",
            &[("from", Arg::from(from)), ("to", Arg::from(to))],
        ),
        Change::Voters { servers } => t_args(
            "azctl-mapedit-change-voters",
            &[
                ("count", Arg::from(servers.len())),
                ("servers", Arg::from(servers.join(", "))),
            ],
        ),
        Change::MayVote { servers } if servers.is_empty() => t("azctl-mapedit-change-may-vote-all"),
        Change::MayVote { servers } => t_args(
            "azctl-mapedit-change-may-vote",
            &[("servers", Arg::from(servers.join(", ")))],
        ),
        Change::Seeds { servers } if servers.is_empty() => t("azctl-mapedit-change-seeds-none"),
        Change::Seeds { servers } => t_args(
            "azctl-mapedit-change-seeds",
            &[("servers", Arg::from(servers.join(", ")))],
        ),
        Change::DcJoins { name, metro } if metro.is_empty() => {
            t_args("azctl-mapedit-change-dc", &[("name", Arg::from(name))])
        }
        Change::DcJoins { name, metro } => t_args(
            "azctl-mapedit-change-dc-metro",
            &[("name", Arg::from(name)), ("metro", Arg::from(metro))],
        ),
        Change::DcLeaves { name } => {
            t_args("azctl-mapedit-change-dc-gone", &[("name", Arg::from(name))])
        }
        Change::ServerJoins {
            name,
            dc,
            disks,
            ready,
            bytes,
            key,
            link,
            seal,
            address,
            apps,
        } => {
            let joins = t_args(
                "azctl-mapedit-change-server",
                &[
                    ("name", Arg::from(name)),
                    ("dc", Arg::from(dc)),
                    ("disks", Arg::from(*disks)),
                    ("size", Arg::from(size(*bytes))),
                ],
            );
            let known_by = t_args(
                "azctl-mapedit-change-server-key",
                &[
                    ("key", Arg::from(key)),
                    ("link", Arg::from(link)),
                    ("seal", Arg::from(seal)),
                    ("address", Arg::from(address)),
                    ("apps", Arg::from(apps)),
                ],
            );
            let at_once = (*ready > 0).then(|| {
                t_args(
                    "azctl-mapedit-change-server-ready",
                    &[("disks", Arg::from(*ready))],
                )
            });
            [Some(joins), at_once, Some(known_by)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(". ")
        }
        Change::ServerDrains { name } => {
            t_args("azctl-mapedit-change-drain", &[("name", Arg::from(name))])
        }
        Change::ServerLeaves { name, still_votes } => t_args(
            if *still_votes {
                "azctl-mapedit-change-leave-votes"
            } else {
                "azctl-mapedit-change-leave"
            },
            &[("name", Arg::from(name))],
        ),
        Change::ServerReturns { name } => {
            t_args("azctl-mapedit-change-returns", &[("name", Arg::from(name))])
        }
        Change::ServerBarred { name, link } => t_args(
            "azctl-mapedit-change-barred",
            &[("name", Arg::from(name)), ("key", Arg::from(link))],
        ),
        Change::ServerDropped { name } => t_args(
            "azctl-mapedit-change-server-gone",
            &[("name", Arg::from(name))],
        ),
        Change::DiskJoins {
            disk,
            server,
            bytes,
            state,
        } => {
            let mut args = disk_args(*disk, server.as_str());
            args.push(("size", Arg::from(size(*bytes))));
            args.push(("state", Arg::from(state_words(*state))));
            t_args("azctl-mapedit-change-disk", &args)
        }
        Change::DiskDropped { disk, server } => t_args(
            "azctl-mapedit-change-disk-gone",
            &disk_args(*disk, server.as_str()),
        ),
        Change::DiskState {
            disk,
            server,
            from,
            to,
        } => {
            let mut args = disk_args(*disk, server.as_str());
            args.push(("from", Arg::from(state_words(*from))));
            args.push(("to", Arg::from(state_words(*to))));
            t_args("azctl-mapedit-change-state", &args)
        }
        Change::DiskShare {
            disk,
            server,
            from,
            to,
        } => {
            let mut args = disk_args(*disk, server.as_str());
            args.push(("from", Arg::from(share_words(*from))));
            args.push(("to", Arg::from(share_words(*to))));
            t_args("azctl-mapedit-change-share", &args)
        }
        Change::KeyJoins { of, key, trusted } => t_args(
            "azctl-mapedit-change-key",
            &[
                ("use", Arg::from(key_use_words(*of))),
                ("key", Arg::from(key)),
                ("time", Arg::from(trusted_words(*trusted))),
            ],
        ),
        Change::KeyDates {
            of,
            key,
            was,
            trusted,
        } => t_args(
            "azctl-mapedit-change-key-time",
            &[
                ("use", Arg::from(key_use_words(*of))),
                ("key", Arg::from(key)),
                ("from", Arg::from(trusted_words(*was))),
                ("to", Arg::from(trusted_words(*trusted))),
            ],
        ),
        Change::KeyLeaves { of, key } => t_args(
            "azctl-mapedit-change-key-gone",
            &[
                ("use", Arg::from(key_use_words(*of))),
                ("key", Arg::from(key)),
            ],
        ),
        Change::Value {
            of,
            field,
            from,
            to,
        } => t_args(
            "azctl-mapedit-change-value",
            &[
                ("of", Arg::from(part_words(of))),
                ("field", Arg::from(field_words(*field))),
                ("from", Arg::from(value_words(*field, from.as_deref()))),
                ("to", Arg::from(value_words(*field, to.as_deref()))),
            ],
        ),
        Change::Order => t("azctl-mapedit-change-order"),
    }
}

/// An editing step in a sentence: who, when, what.
#[must_use]
pub fn step_words(st: &StepLine) -> String {
    let server = |id: u32| st.server.clone().unwrap_or_else(|| id.to_string());
    let what = match &st.edit {
        Edit::AddDc { name, .. } => t_args("azctl-mapedit-step-dc", &[("name", Arg::from(name))]),
        Edit::SetRule { rule } => t_args(
            "azctl-mapedit-step-rule",
            &[("rule", Arg::from(rule_words(*rule)))],
        ),
        Edit::SetDiskShare { disk, weight_milli } => t_args(
            "azctl-mapedit-step-share",
            &[
                ("disk", Arg::from(disk.to_string())),
                ("server", Arg::from(server(0))),
                ("share", Arg::from(share_words(*weight_milli))),
            ],
        ),
        Edit::SetDiskState { disk, state } => t_args(
            "azctl-mapedit-step-state",
            &[
                ("disk", Arg::from(disk.to_string())),
                ("server", Arg::from(server(0))),
                ("state", Arg::from(state_words(*state))),
            ],
        ),
        Edit::DrainServer { server: id } => t_args(
            "azctl-mapedit-step-drain",
            &[("server", Arg::from(server(*id)))],
        ),
        Edit::RemoveServer { server: id, dead } => t_args(
            if *dead {
                "azctl-mapedit-step-dead"
            } else {
                "azctl-mapedit-step-remove"
            },
            &[("server", Arg::from(server(*id)))],
        ),
        Edit::Discard => t("azctl-mapedit-discard"),
        Edit::Undo => t("azctl-mapedit-undo"),
    };
    t_args(
        "azctl-mapedit-step",
        &[
            ("who", Arg::from(&st.by)),
            ("when", Arg::from(format::utc(st.at))),
            ("what", Arg::from(what)),
        ],
    )
}

/// Why a disk's test does not let it take data, in words.
fn gap_key(gap: TestGap) -> &'static str {
    match gap {
        TestGap::NoTest => "azctl-mapedit-problem-untested",
        TestGap::Failed => "azctl-mapedit-problem-test-failed",
        TestGap::OtherDisk => "azctl-mapedit-problem-test-other-disk",
        TestGap::NoSerial => "azctl-mapedit-problem-test-no-serial",
        TestGap::NotSigned => "azctl-mapedit-problem-test-not-signed",
    }
}

/// A problem in a sentence.
#[must_use]
pub fn problem_words(p: &Problem) -> String {
    let n = |v: u8| Arg::from(u32::from(v));
    match p {
        Problem::Outdated { base, published } => t_args(
            "azctl-mapedit-problem-outdated",
            &[
                ("base", Arg::from(*base)),
                ("published", Arg::from(*published)),
            ],
        ),
        Problem::TooFewDisks { have, need } => t_args(
            "azctl-mapedit-problem-too-few-disks",
            &[("have", Arg::from(*have)), ("need", n(*need))],
        ),
        Problem::RuleNeedsServers {
            need,
            have,
            per,
            left,
            data,
        } => t_args(
            "azctl-mapedit-problem-needs-servers",
            &[
                ("need", Arg::from(*need)),
                ("have", Arg::from(*have)),
                ("per", n(*per)),
                ("left", n(*left)),
                ("data", n(*data)),
            ],
        ),
        Problem::RuleNeedsDcs {
            need,
            have,
            per,
            left,
            data,
        } => t_args(
            "azctl-mapedit-problem-needs-dcs",
            &[
                ("need", Arg::from(*need)),
                ("have", Arg::from(*have)),
                ("per", n(*per)),
                ("left", n(*left)),
                ("data", n(*data)),
            ],
        ),
        Problem::RuleNeedsDisks { per } => {
            t_args("azctl-mapedit-problem-needs-disks", &[("per", n(*per))])
        }
        Problem::Untested { disk, server, gap } => t_args(
            gap.map_or("azctl-mapedit-problem-test-pending", gap_key),
            &[
                ("disk", Arg::from(disk.to_string())),
                ("server", Arg::from(server)),
            ],
        ),
        Problem::Waiting { server } => t_args(
            "azctl-mapedit-problem-waiting",
            &[("server", Arg::from(server))],
        ),
        Problem::Rebuild { disk, server } => t_args(
            "azctl-mapedit-problem-rebuild",
            &[
                ("disk", Arg::from(disk.to_string())),
                ("server", Arg::from(server)),
            ],
        ),
        Problem::EmptyDc { name } => t_args(
            "azctl-mapedit-problem-empty-dc",
            &[("name", Arg::from(name))],
        ),
        Problem::StillMoving { epochs } => {
            let list: Vec<String> = epochs.iter().map(u64::to_string).collect();
            t_args(
                "azctl-mapedit-problem-still-moving",
                &[("epochs", Arg::from(list.join(", ")))],
            )
        }
        Problem::NoChange => t("azctl-mapedit-problem-no-change"),
        Problem::Invalid { why } => {
            t_args("azctl-mapedit-problem-invalid", &[("why", Arg::from(why))])
        }
    }
}

/// Why the editor refused a step, in a sentence.
#[must_use]
pub fn refused_words(e: &EditError) -> String {
    match e {
        EditError::DcName => t("azctl-mapedit-refused-dc-name"),
        EditError::DcExists { name } => t_args(
            "azctl-mapedit-refused-dc-exists",
            &[("name", Arg::from(name))],
        ),
        EditError::NoDisk { disk } => t_args(
            "azctl-mapedit-refused-no-disk",
            &[("disk", Arg::from(disk.to_string()))],
        ),
        EditError::NoServer { server } => t_args(
            "azctl-mapedit-refused-no-server",
            &[("server", Arg::from(server.to_string()))],
        ),
        EditError::StateNotAllowed { disk, from, to } => t_args(
            "azctl-mapedit-refused-state",
            &[
                ("disk", Arg::from(disk.to_string())),
                ("from", Arg::from(state_words(*from))),
                ("to", Arg::from(state_words(*to))),
            ],
        ),
        EditError::ShareTooHigh => t("azctl-mapedit-refused-share"),
        EditError::RuleLimits => t_args(
            "azctl-mapedit-refused-rule",
            &[("total", Arg::from(u32::from(Shape::PROTOCOL.pieces())))],
        ),
        EditError::StillHoldsData { server } => t_args(
            "azctl-mapedit-refused-holds-data",
            &[("server", Arg::from(server))],
        ),
        EditError::OnlyVoter { server } => t_args(
            "azctl-mapedit-refused-only-voter",
            &[("server", Arg::from(server))],
        ),
        EditError::NothingToEmpty { server } => t_args(
            "azctl-mapedit-refused-nothing-to-empty",
            &[("server", Arg::from(server))],
        ),
        EditError::NothingToUndo => t("azctl-mapedit-refused-nothing-to-undo"),
        EditError::ChangedElsewhere => t("azctl-mapedit-refused-elsewhere"),
    }
}

/// The space's rows: (label, value), a value "now → after" when the change alters it.
#[must_use]
pub fn capacity_rows(before: Option<&Capacity>, after: &Capacity) -> Vec<(String, String)> {
    let row = |key: &str, get: &dyn Fn(&Capacity) -> String| {
        let now = get(after);
        let value = match before.map(get) {
            Some(b) if b != now => format!("{b} \u{2192} {now}"),
            _ => now,
        };
        (t(key), value)
    };
    let mut rows = vec![
        row("azctl-mapedit-space-raw", &|c: &Capacity| size(c.raw)),
        row("azctl-mapedit-space-usable", &|c: &Capacity| size(c.usable)),
        row("azctl-mapedit-space-used", &|c: &Capacity| {
            t_args(
                "azctl-mapedit-space-used-value",
                &[
                    ("data", Arg::from(size(c.data))),
                    ("percent", Arg::from(permille_words(c.fill_permille()))),
                ],
            )
        }),
    ];
    if after.joining > 0 || before.is_some_and(|b| b.joining > 0) {
        rows.push(row("azctl-mapedit-space-joining", &|c: &Capacity| {
            size(c.joining)
        }));
    }
    if after.leaving > 0 || before.is_some_and(|b| b.leaving > 0) {
        rows.push(row("azctl-mapedit-space-leaving", &|c: &Capacity| {
            size(c.leaving)
        }));
    }
    rows
}

/// The label of the button that moves a disk to `state` (a key of the resources).
#[must_use]
pub fn state_action(state: DiskState) -> &'static str {
    match state {
        DiskState::New => "azctl-mapedit-disk-to-new",
        DiskState::BurnIn => "azctl-mapedit-disk-to-test",
        DiskState::In => "azctl-mapedit-disk-to-in",
        DiskState::Draining => "azctl-mapedit-disk-to-drain",
        DiskState::Out => "azctl-mapedit-disk-to-out",
    }
}

/// The shares a disk's details offer (1000 is the full share).
pub const SHARES: [u32; 5] = [1000, 750, 500, 250, 0];

/// What a word of the editor means: (the word, its explanation), keys of the resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Term {
    Chunk,
    Piece,
    Group,
    Datacenter,
    FailureDomain,
    Share,
    DiskTest,
    MapVersion,
    Unpublished,
    Rule,
}

impl Term {
    /// Every term, in the order the glossary lists them.
    pub const ALL: [Term; 10] = [
        Term::Chunk,
        Term::Piece,
        Term::Group,
        Term::Datacenter,
        Term::FailureDomain,
        Term::Share,
        Term::DiskTest,
        Term::MapVersion,
        Term::Unpublished,
        Term::Rule,
    ];

    /// The word and what it means (keys of the resources).
    #[must_use]
    pub fn keys(self) -> (&'static str, &'static str) {
        match self {
            Term::Chunk => ("azctl-mapedit-term-chunk", "azctl-mapedit-term-chunk-means"),
            Term::Piece => ("azctl-mapedit-term-piece", "azctl-mapedit-term-piece-means"),
            Term::Group => ("azctl-mapedit-term-group", "azctl-mapedit-term-group-means"),
            Term::Datacenter => ("azctl-mapedit-term-dc", "azctl-mapedit-term-dc-means"),
            Term::FailureDomain => (
                "azctl-mapedit-term-domain",
                "azctl-mapedit-term-domain-means",
            ),
            Term::Share => ("azctl-mapedit-term-share", "azctl-mapedit-term-share-means"),
            Term::DiskTest => ("azctl-mapedit-term-test", "azctl-mapedit-term-test-means"),
            Term::MapVersion => (
                "azctl-mapedit-term-version",
                "azctl-mapedit-term-version-means",
            ),
            Term::Unpublished => (
                "azctl-mapedit-term-unpublished",
                "azctl-mapedit-term-unpublished-means",
            ),
            Term::Rule => ("azctl-mapedit-term-rule", "azctl-mapedit-term-rule-means"),
        }
    }

    /// Its name in element ids (`map-term-<stem>`).
    #[must_use]
    pub fn stem(self) -> &'static str {
        match self {
            Term::Chunk => "chunk",
            Term::Piece => "piece",
            Term::Group => "group",
            Term::Datacenter => "dc",
            Term::FailureDomain => "domain",
            Term::Share => "share",
            Term::DiskTest => "test",
            Term::MapVersion => "version",
            Term::Unpublished => "unpublished",
            Term::Rule => "rule",
        }
    }

    /// What it means, in the window's words (with the chunk's shape where it names it).
    #[must_use]
    pub fn meaning(self) -> String {
        let s = Shape::PROTOCOL;
        t_args(
            self.keys().1,
            &[
                ("data", Arg::from(u32::from(s.data))),
                ("spare", Arg::from(u32::from(s.spare))),
                ("total", Arg::from(u32::from(s.pieces()))),
            ],
        )
    }
}

// ==== the look ====

/// A datacenter's box; a new one is drawn dashed.
const DC_BOX: &str = "display: flex; flex-direction: column; min-width: 260px; flex-grow: 1; \
     flex-basis: 300px; margin: 0px 10px 10px 0px; padding: 8px 10px; border-radius: 6px; \
     border: 1px solid rgba(128, 128, 128, 0.55); box-sizing: border-box;";
/// The datacenters side by side, wrapping.
const DC_ROW: &str =
    "display: flex; flex-direction: row; flex-wrap: wrap; align-items: flex-start; min-width: 0px;";
/// A server's box inside its datacenter.
const SERVER_BOX: &str =
    "display: flex; flex-direction: column; min-width: 0px; margin: 6px 0px 0px 0px; \
     padding: 6px 8px; border-radius: 4px; border: 1px solid rgba(128, 128, 128, 0.40); \
     background: rgba(128, 128, 128, 0.07);";
/// A server's head: the anchor of its details.
const SERVER_HEAD: &str =
    "display: flex; flex-direction: row; align-items: center; flex-wrap: wrap; \
     gap: 6px; cursor: pointer; min-width: 0px;";
/// A disk's tile; its state's tone follows.
const DISK_TILE: &str = "display: flex; flex-direction: column; width: 70px; min-height: 46px; \
     margin: 4px 6px 0px 0px; padding: 3px 5px; border-radius: 3px; box-sizing: border-box; \
     cursor: pointer; flex-shrink: 0; font-size: 10px;";
/// A disk tile's lines.
const TILE_LINE: &str =
    "font-size: 10px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;";
/// What changes: new things dashed, things that go struck through and faded.
const NEW_CSS: &str = "border: 2px dashed rgba(128, 128, 128, 0.9);";
const GONE_CSS: &str = "text-decoration: line-through; opacity: 0.55;";
const LEAVING_CSS: &str = "border: 2px dotted rgba(128, 128, 128, 0.9);";
/// A fill bar's track and its filled part.
const FILL_TRACK: &str =
    "height: 4px; margin-top: 2px; border-radius: 2px; background: rgba(0, 0, 0, 0.25);";
/// A term of the glossary in running text: dotted, it opens its meaning on a click.
const TERM: &str = "text-decoration: underline; text-decoration-style: dotted; cursor: pointer; \
     margin-right: 10px; font-size: 12px;";
/// A popover's panel.
const POP: &str =
    "display: flex; flex-direction: column; width: 380px; padding: 10px 12px; font-size: 12px;";

/// The extra look of a thing marked `m`.
fn mark_css(m: Mark) -> &'static str {
    match m {
        Mark::New => NEW_CSS,
        Mark::Gone => GONE_CSS,
        Mark::Leaving => LEAVING_CSS,
        Mark::Same | Mark::Changed => "",
    }
}

/// A disk state's tone.
fn state_tone(state: DiskState) -> Tone {
    match state {
        DiskState::In => Tone::Ok,
        DiskState::New | DiskState::BurnIn | DiskState::Draining => Tone::Warn,
        DiskState::Out => Tone::Muted,
    }
}

/// The badge of what the draft does to something (none when nothing).
fn mark_badge(m: Mark) -> Option<Dom> {
    let (key, tone) = match m {
        Mark::Same => return None,
        Mark::New => ("azctl-mapedit-mark-new", Tone::Ok),
        Mark::Changed => ("azctl-mapedit-mark-changed", Tone::Warn),
        Mark::Leaving => ("azctl-mapedit-mark-leaving", Tone::Warn),
        Mark::Gone => ("azctl-mapedit-mark-gone", Tone::Bad),
    };
    Some(badge(tr(key), tone))
}

// ==== the view ====

/// The element ids of the editor (the E2E finds them).
pub mod id {
    pub const PROTECTION: &str = "map-protection";
    pub const SPACE: &str = "map-space";
    pub const PICTURE: &str = "map-picture";
    pub const RULES: &str = "map-rules";
    pub const CHANGES: &str = "map-changes";
    pub const PREVIEW: &str = "map-preview";
    pub const MOVES: &str = "map-moves";
    pub const GLOSSARY: &str = "map-glossary";
    pub const LEGEND: &str = "map-legend";
    pub const REFUSED: &str = "map-refused";
    pub const DC_NAME: &str = "map-dc-name";
    pub const DC_METRO: &str = "map-dc-metro";
    pub const DC_ADD: &str = "map-dc-add";
    pub const PER_SERVER: &str = "map-per-server";
    pub const PER_DC: &str = "map-per-dc";
    pub const CUSTOM: &str = "map-custom";
    pub const UNDO: &str = "map-undo";
    pub const DISCARD: &str = "map-discard";
    pub const DISCARD_SURE: &str = "map-discard-sure";
    pub const PREVIEW_OPEN: &str = "map-preview-open";
    pub const PREVIEW_CLOSE: &str = "map-preview-close";
    pub const LINK: &str = "map-link";
    pub const CONFIRM: &str = "map-confirm";
    pub const APPLY: &str = "map-apply";
    pub const KEY_CHECK: &str = "map-key-check";
    pub const KEY_CREATE: &str = "map-key-create";
}

/// The Map sub-page: the editor's cards, or what shows before its first view.
pub fn view(s: &AzCtl, app: &RefAny, col: &mut Dom) {
    let doc =
        crate::view::slot(s, app, EDITOR_KEY, "azctl-mapedit-slot", col).and_then(|d| {
            match &d.body {
                Body::MapEditor(b) => match &**b {
                    MapBody::Editor(e) => Some(e),
                    _ => None,
                },
                _ => None,
            }
        });
    let Some(d) = doc else {
        col.add_child(crate::view::pending(s, EDITOR_KEY, "azctl-mapedit-slot"));
        return;
    };
    if let Some(e) = &d.refused {
        col.add_child(
            vcol(
                &format!("{} {}", look::BANNER, look::BANNER_WARN),
                vec![
                    para(tr("azctl-mapedit-refused-title"), look::BANNER_TITLE),
                    para(refused_words(e), ""),
                ],
            )
            .with_id(ids::id(id::REFUSED)),
        );
    }
    protection_card(col, d);
    if let Some(v) = s
        .map
        .moves
        .as_ref()
        .filter(|v| s.map.watching || v.doc.state != MoveState::Idle)
    {
        moves_card(col, v);
    }
    if s.map.previewing {
        preview_card(col, s, app);
    }
    changes_card(col, s, d, app);
    picture_card(col, s, d, app);
    rule_card(col, s, d, app);
    space_card(col, d);
}

/// A word of the glossary in running text: a click shows what it means.
fn term(which: Term) -> Dom {
    let word = which.keys().0;
    let anchor = tip_words(para(tr(word), TERM), which.meaning())
        .with_id(ids::id(&format!("map-term-{}", which.stem())));
    Popover::create(
        anchor,
        vcol(
            POP,
            vec![
                para(tr(word), "font-weight: 700; padding-bottom: 4px;"),
                para(which.meaning(), ""),
            ],
        ),
    )
    .dom()
}

/// Every term of the editor, each opening what it means.
fn glossary_row() -> Dom {
    let mut row = hrow(
        "flex-wrap: wrap; gap: 2px; padding-top: 6px;",
        vec![quiet(tr("azctl-mapedit-words"))],
    );
    for x in Term::ALL {
        row.add_child(term(x));
    }
    row.with_id(ids::id(id::GLOSSARY))
}

/// What the layout survives, always in view: the chunk's shape (fixed), what the published map
/// and the change survive, and why.
fn protection_card(col: &mut Dom, d: &EditorDoc) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(para(
        shape_words(d.shape, d.after.placeable),
        "font-weight: 600;",
    ));
    body.add_child(hrow(
        "gap: 6px; padding: 2px 0px 6px 0px;",
        vec![
            badge(
                t_args(
                    "azctl-mapedit-shape-fixed",
                    &[
                        ("data", Arg::from(u32::from(d.shape.data))),
                        ("spare", Arg::from(u32::from(d.shape.spare))),
                    ],
                ),
                Tone::Muted,
            ),
            ui::info("azctl-mapedit-shape-fixed-tip"),
        ],
    ));
    let after_key = if d.changes.is_empty() {
        "azctl-mapedit-survives-now"
    } else {
        "azctl-mapedit-survives-after"
    };
    body.add_child(para(
        t_args(after_key, &[("line", Arg::from(survives_line(&d.after)))]),
        "font-weight: 600;",
    ));
    if let Some(b) = d
        .before
        .as_ref()
        .filter(|b| **b != d.after && !d.changes.is_empty())
    {
        body.add_child(quiet(t_args(
            "azctl-mapedit-survives-published",
            &[("line", Arg::from(survives_line(b)))],
        )));
    }
    for w in why_lines(&d.after, d.shape) {
        body.add_child(quiet(w));
    }
    body.add_child(glossary_row());
    col.add_child(
        ui::card_help(
            "azctl-mapedit-protection",
            "azctl-mapedit-protection-tip",
            Vec::new(),
            body,
        )
        .with_id(ids::id(id::PROTECTION)),
    );
}

/// The space now and after the change.
fn space_card(col: &mut Dom, d: &EditorDoc) {
    let body = facts_words(capacity_rows(d.capacity_before.as_ref(), &d.capacity_after));
    col.add_child(
        ui::card_help(
            "azctl-mapedit-space",
            "azctl-mapedit-space-tip",
            Vec::new(),
            body,
        )
        .with_id(ids::id(id::SPACE)),
    );
}

/// The map as a picture: each datacenter, its servers and their disks; Add a datacenter; the
/// legend of the colours and marks.
fn picture_card(col: &mut Dom, s: &AzCtl, d: &EditorDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        field(
            "azctl-mapedit-dc-name",
            Field::MapDcName,
            s,
            app,
            id::DC_NAME,
            "azctl-mapedit-dc-name-placeholder",
            170.0,
        ),
        field(
            "azctl-mapedit-dc-metro",
            Field::MapDcMetro,
            s,
            app,
            id::DC_METRO,
            "azctl-mapedit-dc-metro-placeholder",
            130.0,
        ),
        button(
            "azctl-mapedit-dc-add",
            id::DC_ADD,
            app,
            Act::Map(MapAct::AddDc),
        ),
    ]));
    if d.layout.is_empty() {
        body.add_child(quiet(tr("azctl-mapedit-empty")));
    }
    let life = crate::servers::life_doc(s);
    let mut row = div(DC_ROW);
    for dc in &d.layout {
        row.add_child(dc_box(s, d, dc, life, app));
    }
    body.add_child(row);
    body.add_child(legend());
    let head = vec![badge(
        match (d.published_epoch, d.draft_epoch) {
            (Some(p), Some(x)) => t_args(
                "azctl-mapedit-version-draft",
                &[("epoch", Arg::from(p)), ("draft", Arg::from(x))],
            ),
            (Some(p), None) => t_args("azctl-mapedit-version", &[("epoch", Arg::from(p))]),
            (None, Some(x)) => t_args("azctl-mapedit-version-first", &[("draft", Arg::from(x))]),
            (None, None) => t("azctl-mapedit-version-none"),
        },
        Tone::Muted,
    )];
    col.add_child(
        ui::card_help(
            "azctl-mapedit-picture",
            "azctl-mapedit-picture-tip",
            head,
            body,
        )
        .with_id(ids::id(id::PICTURE)),
    );
}

/// What the colours and the marks of the picture mean.
fn legend() -> Dom {
    let sample = |words: String, tone: Tone, extra: &str| {
        para(
            words,
            &format!(
                "{} {} {extra} width: auto; min-height: 0px; cursor: default;",
                DISK_TILE,
                tone.css()
            ),
        )
    };
    hrow(
        "flex-wrap: wrap; gap: 4px; padding-top: 8px;",
        vec![
            quiet(tr("azctl-mapedit-legend")),
            sample(state_words(DiskState::In), Tone::Ok, ""),
            sample(state_words(DiskState::BurnIn), Tone::Warn, ""),
            sample(state_words(DiskState::Draining), Tone::Warn, LEAVING_CSS),
            sample(t("azctl-mapedit-mark-new"), Tone::Muted, NEW_CSS),
            sample(t("azctl-mapedit-mark-gone"), Tone::Muted, GONE_CSS),
        ],
    )
    .with_id(ids::id(id::LEGEND))
}

/// A datacenter: its name, metro and mark, Add a server, its servers.
fn dc_box(
    s: &AzCtl,
    d: &EditorDoc,
    dc: &DcTile,
    life: Option<&crate::servers::LifeDoc>,
    app: &RefAny,
) -> Dom {
    let mut head = vec![para(dc.name.clone(), "font-weight: 700; font-size: 14px;")];
    if !dc.metro.is_empty() {
        head.push(quiet(dc.metro.clone()));
    }
    if let Some(b) = mark_badge(dc.mark) {
        head.push(b);
    }
    head.push(ui::spacer());
    let add_id = format!("map-dc-{}-add-server", dc.id);
    let add = match (d.local, local_server_blocked(s)) {
        (true, Some(why)) => unable("azctl-mapedit-add-server", &why, &add_id),
        _ => button_with_tip(
            "azctl-mapedit-add-server",
            &add_id,
            app,
            Act::Map(MapAct::AddServer {
                dc: dc.name.clone(),
            }),
            t(if d.local {
                "azctl-mapedit-add-server-local-tip"
            } else {
                "azctl-mapedit-add-server-tip"
            }),
        ),
    };
    head.push(add);
    let mut b = vcol(
        &format!("{DC_BOX} {}", mark_css(dc.mark)),
        vec![hrow("gap: 6px;", head)],
    )
    .with_id(ids::id(&format!("map-dc-{}", dc.id)));
    if dc.servers.is_empty() {
        b.add_child(quiet(tr("azctl-mapedit-dc-no-server")));
    }
    for srv in &dc.servers {
        b.add_child(server_box(s, d, srv, life, app));
    }
    b
}

/// The life doc's row of a map disk (its bay, what it holds, its test), when the node said.
fn life_of(
    life: Option<&crate::servers::LifeDoc>,
    disk: u32,
) -> Option<&crate::servers::LifeRowBody> {
    life?.disks.iter().find(|r| r.map_disk == Some(disk))
}

/// A server: its head (a click shows its facts and actions) over its disks' tiles.
fn server_box(
    s: &AzCtl,
    d: &EditorDoc,
    srv: &ServerTile,
    life: Option<&crate::servers::LifeDoc>,
    app: &RefAny,
) -> Dom {
    let mut head = vec![para(srv.name.clone(), "font-weight: 700;")];
    if let Some(p) = &srv.profile {
        head.push(quiet(p.clone()));
    }
    head.push(quiet(t_args(
        "azctl-mapedit-server-share",
        &[("share", Arg::from(permille_words(srv.share_permille)))],
    )));
    if srv.waiting {
        head.push(badge(tr("azctl-mapedit-server-waiting"), Tone::Warn));
    }
    if let Some(b) = mark_badge(srv.mark) {
        head.push(b);
    }
    let facts = server_facts(srv);
    let anchor = tip_words(hrow(SERVER_HEAD, head), facts.join("\n"))
        .with_id(ids::id(&format!("map-server-{}", srv.id)));
    let mut tiles = hrow("flex-wrap: wrap; align-items: flex-start;", Vec::new());
    for k in &srv.disks {
        tiles.add_child(disk_tile(srv, k, life, app));
    }
    vcol(
        &format!("{SERVER_BOX} {}", mark_css(srv.mark)),
        vec![
            Popover::create(anchor, server_details(s, d, srv, &facts, app)).dom(),
            tiles,
        ],
    )
}

/// A server's facts, a line each: what hovering shows and its details list.
#[must_use]
pub fn server_facts(srv: &ServerTile) -> Vec<String> {
    let mut v = vec![t_args(
        "azctl-mapedit-server-facts",
        &[
            ("name", Arg::from(&srv.name)),
            ("id", Arg::from(srv.id.to_string())),
            (
                "disks",
                Arg::from(
                    srv.disks
                        .iter()
                        .filter(|k| k.state != DiskState::Out)
                        .count(),
                ),
            ),
        ],
    )];
    if let Some(p) = &srv.profile {
        v.push(t_args(
            "azctl-mapedit-server-profile",
            &[("profile", Arg::from(p))],
        ));
    }
    if let (Some(used), Some(total)) = (srv.used, srv.total) {
        v.push(t_args(
            "azctl-mapedit-server-fill",
            &[
                ("used", Arg::from(size(used))),
                ("total", Arg::from(size(total))),
            ],
        ));
    }
    match srv.heard_at {
        Some(at) => v.push(t_args(
            "azctl-mapedit-server-heard",
            &[("at", Arg::from(format::utc(at)))],
        )),
        None => v.push(t("azctl-mapedit-server-never-heard")),
    }
    if srv.waiting {
        v.push(t("azctl-mapedit-server-waiting-tip"));
    }
    v
}

/// A server's details and its actions: empty it, remove it (once it is empty), mark it dead,
/// and in the local environment add a disk.
fn server_details(
    s: &AzCtl,
    d: &EditorDoc,
    srv: &ServerTile,
    facts: &[String],
    app: &RefAny,
) -> Dom {
    let mut body = vcol(
        POP,
        vec![para(
            srv.name.clone(),
            "font-weight: 700; font-size: 14px; padding-bottom: 4px;",
        )],
    );
    for f in facts {
        body.add_child(para(f.clone(), ""));
    }
    let stem = format!("map-server-{}", srv.id);
    let gone = srv.mark == Mark::Gone;
    let takes_data = srv
        .disks
        .iter()
        .any(|k| matches!(k.state, DiskState::In | DiskState::New | DiskState::BurnIn));
    let mut actions = Vec::new();
    actions.push(if takes_data {
        button(
            "azctl-mapedit-server-empty",
            &format!("{stem}-empty"),
            app,
            Act::Map(MapAct::Edit(Edit::DrainServer { server: srv.id })),
        )
    } else {
        unable(
            "azctl-mapedit-server-empty",
            "azctl-mapedit-server-nothing-to-empty",
            &format!("{stem}-empty"),
        )
    });
    if !gone {
        actions.push(if srv.removable {
            button(
                "azctl-mapedit-server-remove",
                &format!("{stem}-remove"),
                app,
                Act::Map(MapAct::Edit(Edit::RemoveServer {
                    server: srv.id,
                    dead: false,
                })),
            )
        } else {
            unable(
                "azctl-mapedit-server-remove",
                "azctl-mapedit-server-remove-not-yet",
                &format!("{stem}-remove"),
            )
        });
        actions.push(button(
            "azctl-mapedit-server-dead",
            &format!("{stem}-dead"),
            app,
            Act::Map(MapAct::Edit(Edit::RemoveServer {
                server: srv.id,
                dead: true,
            })),
        ));
    }
    if d.local && !gone {
        let add_id = format!("{stem}-add-disk");
        actions.push(match local_disk_blocked(s) {
            Some(why) => unable("azctl-mapedit-add-disk", why, &add_id),
            None => button(
                "azctl-mapedit-add-disk",
                &add_id,
                app,
                Act::Map(MapAct::AddDisk {
                    server: srv.name.clone(),
                }),
            ),
        });
    }
    body.add_child(form_row(actions));
    body
}

/// A disk's facts, a line each: what hovering its tile shows and its details list.
#[must_use]
pub fn disk_facts(k: &DiskTile, bay: Option<&str>, live_bytes: Option<u64>) -> Vec<String> {
    let mut v = vec![t_args(
        "azctl-mapedit-disk-facts",
        &[
            ("disk", Arg::from(k.id.to_string())),
            ("tag", Arg::from(&k.tag)),
            (
                "size",
                Arg::from(size(u64::from(k.capacity_gb).saturating_mul(1_000_000_000))),
            ),
        ],
    )];
    if let Some(b) = bay.filter(|b| !b.is_empty()) {
        v.push(t_args("azctl-mapedit-disk-bay", &[("bay", Arg::from(b))]));
    }
    v.push(match k.was {
        Some(was) => t_args(
            "azctl-mapedit-disk-state-change",
            &[
                ("from", Arg::from(state_words(was))),
                ("to", Arg::from(state_words(k.state))),
            ],
        ),
        None => t_args(
            "azctl-mapedit-disk-state",
            &[("state", Arg::from(state_words(k.state)))],
        ),
    });
    v.push(match k.weight_was {
        Some(was) => t_args(
            "azctl-mapedit-disk-share-change",
            &[
                ("from", Arg::from(share_words(was))),
                ("to", Arg::from(share_words(k.weight_milli))),
            ],
        ),
        None => t_args(
            "azctl-mapedit-disk-share",
            &[
                ("share", Arg::from(share_words(k.weight_milli))),
                ("part", Arg::from(permille_words(k.share_permille))),
            ],
        ),
    });
    if let Some(bytes) = live_bytes {
        v.push(t_args(
            "azctl-mapedit-disk-holds",
            &[("bytes", Arg::from(size(bytes)))],
        ));
    }
    v
}

/// How full a disk is, 0 to 1, from what its node says it holds.
fn disk_fill(k: &DiskTile, live_bytes: Option<u64>) -> Option<f64> {
    let total = u64::from(k.capacity_gb).saturating_mul(1_000_000_000);
    #[allow(clippy::cast_precision_loss)] // disk sizes far below 2^52 bytes
    live_bytes
        .filter(|_| total > 0)
        .map(|b| (b as f64 / total as f64).clamp(0.0, 1.0))
}

/// A disk's tile: its bay (or tag), size, share, state colour, how far its test is and how full
/// it is; a click shows its details.
fn disk_tile(
    srv: &ServerTile,
    k: &DiskTile,
    life: Option<&crate::servers::LifeDoc>,
    app: &RefAny,
) -> Dom {
    let row = life_of(life, k.id);
    let bay = row.map(|r| r.slot.as_str()).filter(|b| !b.is_empty());
    let live = row.and_then(|r| r.live_bytes);
    let facts = disk_facts(k, bay, live);
    let mut tile = vcol(
        &format!(
            "{DISK_TILE} {} {}",
            state_tone(k.state).css(),
            mark_css(k.mark)
        ),
        vec![
            para(
                bay.unwrap_or(&k.tag).to_string(),
                &format!("{TILE_LINE} font-weight: 700;"),
            ),
            para(
                size(u64::from(k.capacity_gb).saturating_mul(1_000_000_000)),
                TILE_LINE,
            ),
            para(share_words(k.weight_milli), TILE_LINE),
        ],
    );
    let testing = (k.state == DiskState::BurnIn)
        .then(|| crate::servers::burnin_progress(life, &k.tag))
        .flatten();
    if let Some(p) = testing {
        tile.add_child(para(
            t_args(
                "azctl-mapedit-disk-testing",
                &[("percent", Arg::from(permille_words(p)))],
            ),
            TILE_LINE,
        ));
    }
    if let Some(fill) = disk_fill(k, live) {
        let pct = (fill * 100.0).round();
        tile.add_child(div(FILL_TRACK).with_child(div(&format!(
            "height: 4px; width: {pct}%; border-radius: 2px; background: currentColor;"
        ))));
    }
    let anchor = tip_words(tile, facts.join("\n")).with_id(ids::id(&format!("map-disk-{}", k.id)));
    Popover::create(anchor, disk_details(srv, k, &facts, row, app)).dom()
}

/// A disk's details and its actions: the states its life allows, its share.
fn disk_details(
    srv: &ServerTile,
    k: &DiskTile,
    facts: &[String],
    row: Option<&crate::servers::LifeRowBody>,
    app: &RefAny,
) -> Dom {
    let mut body = vcol(
        POP,
        vec![para(
            t_args(
                "azctl-mapedit-disk-title",
                &[
                    ("disk", Arg::from(k.id.to_string())),
                    ("server", Arg::from(&srv.name)),
                ],
            ),
            "font-weight: 700; font-size: 14px; padding-bottom: 4px;",
        )],
    );
    for f in facts {
        body.add_child(para(f.clone(), ""));
    }
    if let Some(b) = row.and_then(|r| r.burnin.as_ref()) {
        body.add_child(para(crate::servers::burnin_text(b), ""));
    }
    let stem = format!("map-disk-{}", k.id);
    let states: Vec<Dom> = k
        .next
        .iter()
        .map(|next| {
            button(
                state_action(*next),
                &format!("{stem}-to-{}", next.as_str()),
                app,
                Act::Map(MapAct::Edit(Edit::SetDiskState {
                    disk: k.id,
                    state: *next,
                })),
            )
        })
        .collect();
    if !states.is_empty() {
        body.add_child(quiet(tr("azctl-mapedit-disk-states")));
        body.add_child(form_row(states));
    }
    if k.state != DiskState::Out {
        let shares: Vec<Dom> = SHARES
            .iter()
            .map(|w| {
                let words = share_words(*w);
                if *w == k.weight_milli {
                    badge(words, Tone::Muted)
                } else {
                    button_with_tip(
                        &words,
                        &format!("{stem}-share-{w}"),
                        app,
                        Act::Map(MapAct::Edit(Edit::SetDiskShare {
                            disk: k.id,
                            weight_milli: *w,
                        })),
                        t_args(
                            "azctl-mapedit-share-to-tip",
                            &[("share", Arg::from(share_words(*w)))],
                        ),
                    )
                }
            })
            .collect();
        body.add_child(hrow(
            "gap: 4px; padding-top: 4px;",
            vec![
                quiet(tr("azctl-mapedit-disk-shares")),
                ui::info("azctl-mapedit-term-share-means"),
            ],
        ));
        body.add_child(form_row(shares));
    }
    body
}

/// The placement rule as a choice: every rule with what the map would survive under it and why;
/// Custom with its own limits.
fn rule_card(col: &mut Dom, s: &AzCtl, d: &EditorDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    for o in &d.rules {
        body.add_child(rule_row(o, d.shape, app));
    }
    let pieces = d.shape.pieces();
    let now = d.rule.unwrap_or(RuleChoice::OneServer).rule();
    let limits = |current: u8| {
        let mut v = vec![(
            String::new(),
            t_args(
                "azctl-mapedit-as-now",
                &[("n", Arg::from(u32::from(current)))],
            ),
        )];
        v.extend((1..=pieces).map(|n| (n.to_string(), n.to_string())));
        v
    };
    body.add_child(para(
        tr("azctl-mapedit-custom"),
        "font-weight: 600; padding-top: 8px;",
    ));
    body.add_child(form_row(vec![
        pick(
            "azctl-mapedit-per-server",
            Field::MapPerServer,
            &limits(now.max_per_server),
            s,
            app,
            id::PER_SERVER,
            130.0,
        ),
        pick(
            "azctl-mapedit-per-dc",
            Field::MapPerDc,
            &limits(now.max_per_dc),
            s,
            app,
            id::PER_DC,
            130.0,
        ),
        button(
            "azctl-mapedit-custom-use",
            id::CUSTOM,
            app,
            Act::Map(MapAct::CustomRule),
        ),
    ]));
    col.add_child(
        ui::card_help(
            "azctl-mapedit-rules",
            "azctl-mapedit-rules-tip",
            Vec::new(),
            body,
        )
        .with_id(ids::id(id::RULES)),
    );
}

/// One rule: Use (or In use), its words, what it survives and why.
fn rule_row(o: &RuleOption, shape: Shape, app: &RefAny) -> Dom {
    let use_it = if o.current {
        badge(tr("azctl-mapedit-rule-current"), Tone::Ok)
    } else {
        button(
            "azctl-mapedit-rule-use",
            &format!("map-rule-{}", o.choice.name()),
            app,
            Act::Map(MapAct::Edit(Edit::SetRule { rule: o.choice })),
        )
    };
    let mut words = vcol(
        "min-width: 0px; flex-grow: 1;",
        vec![
            para(rule_words(o.choice), "font-weight: 600;"),
            text(t_args(
                "azctl-mapedit-rule-survives",
                &[("line", Arg::from(survives_line(&o.survives)))],
            )),
        ],
    );
    let why = why_lines(&o.survives, shape);
    // the server's and the datacenter's sentences: the disk's is the same for every rule
    for w in why.iter().skip(usize::from(o.survives.placeable)) {
        words.add_child(quiet(w.clone()));
    }
    if o.survives.loosened {
        words.add_child(note(
            t_args(
                "azctl-mapedit-rule-needs",
                &[
                    ("servers", Arg::from(o.needs_servers)),
                    ("dcs", Arg::from(o.needs_dcs)),
                ],
            ),
            Tone::Warn,
        ));
    }
    hrow(
        "align-items: flex-start; gap: 10px; padding: 6px 0px; border-bottom: 1px solid rgba(128, 128, 128, 0.25);",
        vec![div("width: 90px; flex-shrink: 0;").with_child(use_it), words],
    )
}

/// The unpublished changes: in sentences, the steps with who made them, what stands in the way;
/// Undo, Discard all, Preview; the map key Apply signs with.
fn changes_card(col: &mut Dom, s: &AzCtl, d: &EditorDoc, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    let draft = d.draft_epoch.is_some();
    if d.changes.is_empty() {
        body.add_child(quiet(tr("azctl-mapedit-no-changes")));
    }
    for c in &d.changes {
        body.add_child(text(format!("\u{2022} {}", change_words(c))));
    }
    if !d.steps.is_empty() {
        body.add_child(para(
            tr("azctl-mapedit-steps"),
            "font-weight: 600; padding-top: 6px;",
        ));
        for st in &d.steps {
            body.add_child(quiet(step_words(st)));
        }
    }
    for p in &d.problems {
        body.add_child(note(
            problem_words(p),
            if p.blocks() { Tone::Bad } else { Tone::Warn },
        ));
    }
    let undo = if d.can_undo {
        button(
            "azctl-mapedit-undo",
            id::UNDO,
            app,
            Act::Map(MapAct::Edit(Edit::Undo)),
        )
    } else if d.steps.is_empty() {
        unable("azctl-mapedit-undo", "azctl-mapedit-undo-none", id::UNDO)
    } else {
        unable(
            "azctl-mapedit-undo",
            "azctl-mapedit-refused-elsewhere",
            id::UNDO,
        )
    };
    let discard = if draft {
        // a click asks first: Discard cannot be undone
        Popover::create(
            tip_words(
                para(tr("azctl-mapedit-discard"), TERM),
                t("azctl-mapedit-discard-tip"),
            )
            .with_id(ids::id(id::DISCARD)),
            vcol(
                POP,
                vec![
                    para(tr("azctl-mapedit-discard-ask"), ""),
                    form_row(vec![button(
                        "azctl-mapedit-discard-sure",
                        id::DISCARD_SURE,
                        app,
                        Act::Map(MapAct::Edit(Edit::Discard)),
                    )]),
                ],
            ),
        )
        .dom()
    } else {
        unable(
            "azctl-mapedit-discard",
            "azctl-mapedit-no-changes",
            id::DISCARD,
        )
    };
    let preview = if draft {
        primary(
            "azctl-mapedit-preview",
            id::PREVIEW_OPEN,
            app,
            Act::Map(MapAct::Preview),
        )
    } else {
        unable(
            "azctl-mapedit-preview",
            "azctl-mapedit-no-changes",
            id::PREVIEW_OPEN,
        )
    };
    body.add_child(form_row(vec![undo, discard, preview]));
    body.add_child(key_row(s, app));
    let head = vec![badge(
        if draft {
            t_args(
                "azctl-mapedit-changes-count",
                &[("n", Arg::from(d.changes.len()))],
            )
        } else {
            t("azctl-mapedit-changes-none")
        },
        if draft { Tone::Warn } else { Tone::Muted },
    )];
    col.add_child(
        ui::card_help(
            "azctl-mapedit-changes",
            "azctl-mapedit-changes-tip",
            head,
            body,
        )
        .with_id(ids::id(id::CHANGES)),
    );
}

/// The cluster-map key Apply signs with: looked at, or made, on a button only (the key store
/// may ask for Touch ID or a password).
fn key_row(s: &AzCtl, app: &RefAny) -> Dom {
    let words = match key_state(s) {
        None => t("azctl-mapedit-key-unknown"),
        Some(k) if k.present && k.made => t_args(
            "azctl-mapedit-key-made",
            &[("gen", Arg::from(k.generation.unwrap_or(0)))],
        ),
        Some(k) if k.present => t_args(
            "azctl-mapedit-key-present",
            &[("gen", Arg::from(k.generation.unwrap_or(0)))],
        ),
        Some(_) => t("azctl-mapedit-key-missing"),
    };
    let mut row = vec![quiet(words), ui::spacer()];
    row.push(button(
        "azctl-mapedit-key-check",
        id::KEY_CHECK,
        app,
        Act::Map(MapAct::Key { create: false }),
    ));
    if key_state(s).is_some_and(|k| !k.present) {
        row.push(button(
            "azctl-mapedit-key-create",
            id::KEY_CREATE,
            app,
            Act::Map(MapAct::Key { create: true }),
        ));
    }
    hrow("gap: 6px; padding-top: 6px; flex-wrap: wrap;", row)
}

/// The preview before Apply: what moves and how long it takes, the protection now, during and
/// after, what stands in the way, the word to type when protection drops; Apply.
fn preview_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    let Some(p) = crate::view::slot(s, app, PREVIEW_KEY, "azctl-mapedit-preview-slot", &mut body)
        .and_then(|d| match &d.body {
            Body::MapEditor(b) => match &**b {
                MapBody::Preview(p) => Some(p),
                _ => None,
            },
            _ => None,
        })
    else {
        body.add_child(crate::view::pending(
            s,
            PREVIEW_KEY,
            "azctl-mapedit-preview-slot",
        ));
        col.add_child(
            ui::card_help(
                "azctl-mapedit-preview-card",
                "azctl-mapedit-preview-card-tip",
                Vec::new(),
                body,
            )
            .with_id(ids::id(id::PREVIEW)),
        );
        return;
    };
    if let Some(unread) = &p.unread {
        body.add_child(note(unread_words(unread), Tone::Warn));
        for c in &unread.changes {
            body.add_child(text(format!("\u{2022} {}", change_words(c))));
        }
        body.add_child(quiet(tr("azctl-mapedit-unread-yours")));
    }
    for c in &p.changes {
        body.add_child(text(format!("\u{2022} {}", change_words(c))));
    }
    let mut rows = preview_rows(p);
    if !p.promoted.is_empty() {
        let list: Vec<String> = p.promoted.iter().map(u32::to_string).collect();
        rows.push((
            t("azctl-mapedit-preview-promoted"),
            t_args(
                "azctl-mapedit-preview-promoted-value",
                &[("disks", Arg::from(list.join(", ")))],
            ),
        ));
    }
    body.add_child(facts_words(rows));
    body.add_child(form_row(vec![
        pick(
            "azctl-mapedit-link",
            Field::MapLink,
            &link_choices(),
            s,
            app,
            id::LINK,
            200.0,
        ),
        button(
            "azctl-mapedit-estimate",
            "map-estimate",
            app,
            Act::Map(MapAct::Preview),
        ),
    ]));
    for pr in &p.problems {
        body.add_child(note(
            problem_words(pr),
            if pr.blocks() { Tone::Bad } else { Tone::Warn },
        ));
    }
    let mut actions = Vec::new();
    if let Some(word) = &p.confirm_word {
        body.add_child(note(
            t_args("azctl-mapedit-confirm-ask", &[("word", Arg::from(word))]),
            Tone::Bad,
        ));
        actions.push(field(
            "azctl-mapedit-confirm",
            Field::MapConfirm,
            s,
            app,
            id::CONFIRM,
            "azctl-mapedit-confirm-placeholder",
            160.0,
        ));
    }
    actions.push(if p.ok {
        primary(
            "azctl-mapedit-apply",
            id::APPLY,
            app,
            Act::Map(MapAct::Apply),
        )
    } else {
        unable(
            "azctl-mapedit-apply",
            "azctl-mapedit-apply-blocked",
            id::APPLY,
        )
    });
    actions.push(button(
        "azctl-mapedit-preview-close",
        id::PREVIEW_CLOSE,
        app,
        Act::Map(MapAct::ClosePreview),
    ));
    body.add_child(form_row(actions));
    body.add_child(quiet(tr("azctl-mapedit-apply-signs")));
    let head = vec![badge(
        t_args(
            "azctl-mapedit-preview-versions",
            &[
                ("from", Arg::from(p.from_epoch)),
                ("to", Arg::from(p.to_epoch)),
            ],
        ),
        if p.drops { Tone::Bad } else { Tone::Muted },
    )];
    col.add_child(
        ui::card_help(
            "azctl-mapedit-preview-card",
            "azctl-mapedit-preview-card-tip",
            head,
            body,
        )
        .with_id(ids::id(id::PREVIEW)),
    );
}

/// The heading over what the published map says that was not signed on this computer.
#[must_use]
pub fn unread_words(unread: &UnreadMap) -> String {
    let epoch = ("epoch", Arg::from(unread.epoch));
    match unread.after_epoch {
        Some(since) => t_args(
            "azctl-mapedit-unread",
            &[epoch, ("since", Arg::from(since))],
        ),
        None => t_args("azctl-mapedit-unread-all", &[epoch]),
    }
}

/// The preview's facts: the data that moves, the time, the protection now, during and after,
/// the pieces rebuilt.
#[must_use]
pub fn preview_rows(p: &Preview) -> Vec<(String, String)> {
    let mut rows = vec![
        (
            t("azctl-mapedit-preview-moves"),
            if p.bytes_to_move == 0 {
                t("azctl-mapedit-preview-moves-none")
            } else {
                t_args(
                    "azctl-mapedit-preview-moves-value",
                    &[
                        ("bytes", Arg::from(size(p.bytes_to_move))),
                        ("stored", Arg::from(size(p.stored_bytes))),
                        ("percent", Arg::from(permille_words(p.moved_permille))),
                    ],
                )
            },
        ),
        (
            t("azctl-mapedit-preview-time"),
            t_args(
                "azctl-mapedit-preview-time-value",
                &[
                    (
                        "time",
                        Arg::from(format::duration(
                            i64::try_from(p.seconds).unwrap_or(i64::MAX),
                        )),
                    ),
                    (
                        "speed",
                        Arg::from(format!("{}/s", size(p.link_bytes_per_sec))),
                    ),
                ],
            ),
        ),
    ];
    if let Some(b) = &p.before {
        rows.push((t("azctl-mapedit-preview-before"), survives_line(b)));
    }
    rows.push((t("azctl-mapedit-preview-after"), survives_line(&p.after)));
    rows.push((
        t("azctl-mapedit-preview-during"),
        t_args(
            "azctl-mapedit-preview-during-value",
            &[("line", Arg::from(survives_line(&p.during)))],
        ),
    ));
    if !p.rebuilds.is_empty() {
        rows.push((
            t("azctl-mapedit-preview-rebuilds"),
            t_args(
                "azctl-mapedit-preview-rebuilds-value",
                &[("n", Arg::from(p.rebuilds.len()))],
            ),
        ));
    }
    if p.loosened_groups > 0 {
        rows.push((
            t("azctl-mapedit-preview-loosened"),
            t_args(
                "azctl-mapedit-preview-loosened-value",
                &[("n", Arg::from(p.loosened_groups))],
            ),
        ));
    }
    rows
}

/// The data moving after a change: the Local page's storage view in short (its words from
/// [`crate::moves`]): what this run moved, what is left, the rate, the time to go, each server.
fn moves_card(col: &mut Dom, v: &RebalanceView) {
    let tone = if v.doc.state == MoveState::Idle {
        Tone::Ok
    } else {
        Tone::Warn
    };
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(hrow(
        "gap: 8px;",
        vec![
            badge(tr(crate::moves::state_word(v.doc.state)), tone),
            text(crate::moves::moves_line(v)),
        ],
    ));
    if let Some(done) = crate::moves::done_fraction(v) {
        body.add_child(ui::meter(done, &[], Tone::Ok, "azctl-local-moves-progress"));
    }
    if let Some(e) = v.doc.map_epoch {
        let key = match v.doc.settled {
            Some(true) => "azctl-mapedit-moves-settled",
            _ => "azctl-mapedit-moves-epoch",
        };
        body.add_child(quiet(t_args(key, &[("epoch", Arg::from(e))])));
    }
    for n in &v.doc.nodes {
        body.add_child(para(
            crate::moves::node_line(n),
            "font-weight: 600; padding-top: 4px;",
        ));
        if n.error.is_none() {
            body.add_child(ui::meter(
                crate::moves::node_fraction(n),
                &[],
                Tone::Ok,
                &crate::moves::node_line(n),
            ));
        }
    }
    col.add_child(
        ui::card_help(
            "azctl-mapedit-moves",
            "azctl-mapedit-moves-tip",
            Vec::new(),
            body,
        )
        .with_id(ids::id(id::MOVES)),
    );
}

#[cfg(test)]
#[path = "tests/mapedit_tests.rs"]
mod tests;
