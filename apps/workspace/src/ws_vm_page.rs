//! The pages of "Add server": the vendors with what a small server costs there, what to choose at the vendor with the key to paste, the
//! address, and the check of the code. The frame with the steps and the buttons at the bottom is `ws_flow`; on a phone the same pages are
//! a column. The servers that an earlier version ordered and that are in no list any more stand on the page of the servers.
//!
//! The page decides nothing about money: a person orders and pays on the page of the vendor, and the page says so before the first
//! button. The app prefers no vendor: what the list is sorted by is on the page. A light is never told by its colour alone: it has a word
//! and a shape.

use azul::{
    callbacks::DropDownOnChoiceChangeCallbackType,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::DropDown,
};
use azul_appkit::{
    help::with_help,
    l10n::{and_list, money, t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Server,
    checks::Level,
    ssh_keys::KeyRef,
    timing::unix_from_iso,
    vm::{
        lights::{Direction, Role},
        list::{self, Line, Sort, SORTS},
        ordered::{VmIntent, VmState},
        vendors::{FirstWay, Plan, System, Tax, Term, Vendor, READ_ON},
    },
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::Act,
    ws_flow::{self, Flow, FlowPage, Main, Press},
    ws_groups_ui::{advanced_toggle, icon_in, tag, GREEN, YELLOW},
    ws_look::{button, button_text, card, code, controls, field, heading, heading_help, line_row, muted, plain, pressable, say},
    ws_vm_picker::{added, key_of, AsksRole, loses, may_go_back, page_language, server_of, sort_of, KeyState, More, Place, Step, VmAct, VmField},
    ws_vm_sheets::light_glyph,
    Manager,
};

/// So many countries are named in the line of a vendor; more are counted, and the (?) names them.
const NAMED_COUNTRIES: usize = 4;

fn act(a: VmAct) -> Act {
    Act::Vm(a)
}

fn press(a: VmAct) -> Press {
    Press::Act(Box::new(act(a)))
}

fn named(key: &str, name: &str, value: &str) -> String {
    t_args(key, &[(name, Arg::from(value))])
}

// ---- the flow ----

/// The open page of the flow.
pub(crate) fn flow_page(m: &Manager, app: &RefAny) -> FlowPage {
    let ws = &m.ws;
    let second = match ws.vm.step {
        Step::List(Some(Place::Own)) | Step::Make(Place::Own) | Step::Address(Place::Own) | Step::Look(Place::Own) => "azworkspace-vmp-step-key-label",
        Step::List(_) | Step::Make(_) | Step::Address(_) | Step::Look(_) => "azworkspace-vmp-step-server-label",
    };
    let steps = ["azworkspace-vmp-step-vendor-label", second, "azworkspace-vmp-step-address-label", "azworkspace-vmp-step-check-label"].iter().map(|key| t(key)).collect();
    let next = || Main::Go { label: t("azworkspace-vmp-next-button"), press: press(VmAct::Next) };
    let cancel = Some(ws_flow::cancel(Flow::Server, loses(ws)));
    let (step, page, back, main) = match ws.vm.step {
        Step::List(None) => {
            let main = Main::Held { label: t("azworkspace-vmp-next-button"), why: t("azworkspace-vmp-choose-vendor") };
            (0, vendors(ws, app), None, main)
        }
        Step::List(Some(_)) => (0, vendors(ws, app), None, next()),
        Step::Make(Place::At(vendor)) => (1, at_vendor(ws, app, vendor), Some(press(VmAct::Back)), next()),
        Step::Make(Place::Own) => (1, own_key(ws, app), Some(press(VmAct::Back)), next()),
        Step::Address(place) => {
            let main = Main::Go { label: t("azworkspace-server-add"), press: press(VmAct::Add) };
            (2, address(ws, app, place), Some(press(VmAct::Back)), main)
        }
        Step::Look(_) => (3, look(ws, app), may_go_back(ws).then(|| press(VmAct::Back)), look_main(ws)),
    };
    // the server is in the list: there is nothing to cancel any more
    let cancel = cancel.filter(|_| !matches!(ws.vm.step, Step::Look(_)));
    FlowPage { flow: Flow::Server, steps, step, page, back, main, cancel }
}

// ---- a choice of a few ----

struct ChoiceRef {
    app: RefAny,
    /// What each line does.
    acts: Vec<Act>,
}

extern "C" fn on_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let found = data.downcast_ref::<ChoiceRef>().and_then(|list| list.acts.get(index).map(|act| (list.app.clone(), act.clone())));
    let Some((mut app, act)) = found else { return Update::DoNothing };
    crate::ws_actions::run(&mut app, &mut info, act)
}

pub(crate) fn choice(app: &RefAny, label: &str, id: &str, lines: &[(String, Act)], selected: usize) -> Dom {
    let names: Vec<AzString> = lines.iter().map(|(name, _)| AzString::from(name.as_str())).collect();
    let acts = lines.iter().map(|(_, act)| act.clone()).collect();
    let menu = DropDown::create(StringVec::from(names))
        .with_selected(selected)
        .with_accessibility_name(AzString::from(t(label)))
        .with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), acts }), on_choice as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id(id);
    pieces::column("gap: 3px; min-width: 160px; flex-grow: 1;", vec![pieces::block("font-size: 12px;", pieces::text(t(label))), menu])
}

// ---- 1: the vendors ----

/// The day the prices and the steps were read (`2026-12-24`), as the language writes a day.
pub(crate) fn read_on(day: &str) -> String {
    let at = unix_from_iso(&format!("{day}T12:00:00Z")).and_then(|at| u64::try_from(at).ok());
    at.map_or_else(|| day.to_string(), |at| crate::ws_groups::date_year_words(azworkspace_core::groups::day_of(at)))
}

fn vendors(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let roles = [Role::Mail, Role::Pages, Role::Runner];
    let role_lines: Vec<(String, Act)> = roles.iter().map(|role| (t(role.key()), act(VmAct::Role(*role)))).collect();
    let sort_lines: Vec<(String, Act)> = SORTS.iter().map(|sort: &Sort| (t(sort.key(ws.vm.role)), act(VmAct::SortBy(*sort)))).collect();
    let role = roles.iter().position(|role| *role == ws.vm.role).unwrap_or(0);
    let sort = SORTS.iter().position(|sort| *sort == sort_of(ws)).unwrap_or(0);
    let own = pieces::flex_row(
        "gap: 10px; align-items: center; min-width: 0px;",
        vec![
            pieces::block("font-weight: bold; font-size: 15px; flex-grow: 1; min-width: 0px;", pieces::text(t("azworkspace-vmp-own-title"))),
            button(app, "azworkspace-vmp-own-button", "workspace-vendor-own", act(VmAct::Own)),
        ],
    );
    let mut choices = match ws.vm.asks_role {
        AsksRole::Yes => vec![choice(app, "azworkspace-vmp-role-label", "workspace-vendor-role", &role_lines, role)],
        AsksRole::No => Vec::new(),
    };
    choices.push(choice(app, "azworkspace-vmp-sort-label", "workspace-vendor-sort", &sort_lines, sort));
    // whoever has a server does not go through the list
    let mut rows = vec![
        card("workspace-vendor-own-card", vec![own]),
        pieces::flex_row("gap: 12px; flex-wrap: wrap; min-width: 0px;", choices),
        plain(&t("azworkspace-vendor-you-pay")).with_id("workspace-vendor-you-pay"),
    ];
    rows.extend(list::lines(ws.vm.role, sort_of(ws), &|id| crate::ws_vm_measured::probe_of(ws, id)).iter().map(|line| vendor_card(app, line)));
    rows.push(muted(&named("azworkspace-vendor-read-on", "day", &read_on(READ_ON))).with_id("workspace-vendor-read-on"));
    rows
}

/// One light of a vendor: its shape and its word, and the (?) that says what it rests on.
fn light_cell(app: &RefAny, line: &Line, direction: Direction) -> Dom {
    let name = format!("{}: {}", t(direction.key()), t(line.lights.view(direction).light.key()));
    light_line(app, line, direction, pieces::block("font-size: 13px; min-width: 0px;", pieces::text(name)))
}

/// When a server there sends mail: in the letters of the name of the vendor, because a person has to know it before the order.
fn mail_line(app: &RefAny, line: &Line) -> Dom {
    let says = pieces::block("font-weight: bold; font-size: 14px; min-width: 0px;", pieces::text(t(line.mail_out().key())));
    light_line(app, line, Direction::Outbound, says).with_id(format!("workspace-vendor-mail-{}", line.vendor.id).as_str())
}

fn light_line(app: &RefAny, line: &Line, direction: Direction, says: Dom) -> Dom {
    let view = line.lights.view(direction);
    let id = line.vendor.id;
    let way = match direction {
        Direction::Inbound => "in",
        Direction::Outbound => "out",
    };
    let help = pressable(app, icon_in("help_outline", "system:accent"), &t("azworkspace-vmp-light-help"), act(VmAct::Light { entry: id, direction })).with_id(format!("workspace-vendor-help-{id}-{way}").as_str());
    pieces::flex_row("gap: 6px; align-items: center; min-width: 0px;", vec![light_glyph(view.light), says, help])
}

/// What the page of a vendor says about the tax.
pub(crate) fn tax_words(tax: Tax) -> String {
    match tax {
        Tax::Added => t("azworkspace-vendor-tax-added"),
        Tax::Included { percent } => t_args("azworkspace-vendor-tax-included", &[("percent", Arg::from(percent))]),
        Tax::NotSaid => t("azworkspace-vendor-tax-not-said"),
    }
}

/// What the price holds: the tax, and how long a person is bound.
fn terms(plan: &Plan) -> String {
    let tax = tax_words(plan.tax);
    match plan.term {
        Term::Month => tax,
        Term::Months(months) => format!("{tax}, {}", t_args("azworkspace-vendor-term", &[("months", Arg::from(months))])),
    }
}

/// The names of the countries (two capital letters each), in the language of the window.
fn country_names(codes: &[&str]) -> Vec<String> {
    codes.iter().map(|code| t(&format!("azworkspace-country-{}", code.to_ascii_lowercase()))).collect()
}

/// The countries in one line; the (?) names them when they are many.
pub(crate) fn places(codes: &[&str]) -> Dom {
    let names = country_names(codes);
    if names.len() <= NAMED_COUNTRIES {
        return plain(&and_list(names));
    }
    with_help(plain(&t_args("azworkspace-vendor-countries", &[("count", Arg::from(names.len()))])), &and_list(names))
}

fn size_of(plan: &Plan) -> String {
    t_args(
        "azworkspace-vendor-size",
        &[("plan", Arg::from(plan.name)), ("cpus", Arg::from(plan.cpus)), ("memory", Arg::from(plan.memory_gb)), ("disk", Arg::from(plan.disk_gb))],
    )
}

fn open_button(app: &RefAny, vendor: &Vendor) -> Dom {
    button_text(app, &named("azworkspace-vendor-open", "vendor", vendor.name), &format!("workspace-vendor-open-{}", vendor.id), act(VmAct::Open(vendor.id)))
}

fn vendor_card(app: &RefAny, line: &Line) -> Dom {
    let vendor = line.vendor;
    let head = pieces::flex_row(
        "gap: 10px; align-items: baseline; flex-wrap: wrap; min-width: 0px;",
        vec![
            pieces::block("font-weight: bold; font-size: 15px; flex-grow: 1; min-width: 0px;", pieces::text(vendor.name)),
            pieces::block("font-weight: bold; font-size: 15px;", pieces::text(named("azworkspace-vendor-price", "price", &money(vendor.plan.cents, vendor.plan.currency.code())))),
            muted(&terms(&vendor.plan)),
        ],
    );
    // for a mail server the outbound light is the sentence below the name
    let (mail, cells) = match line.lights.role {
        Role::Mail => (Some(mail_line(app, line)), vec![light_cell(app, line, Direction::Inbound)]),
        Role::Pages | Role::Runner => (None, vec![light_cell(app, line, Direction::Inbound), light_cell(app, line, Direction::Outbound)]),
    };
    let lights = pieces::flex_row("gap: 18px; flex-wrap: wrap; min-width: 0px;", cells);
    let facts = pieces::column("gap: 4px; flex-grow: 1; min-width: 0px;", vec![plain(&size_of(&vendor.plan)), places(vendor.countries), lights]);
    let mut rows = vec![head];
    rows.extend(mail);
    rows.push(pieces::flex_row("gap: 12px; align-items: flex-end; flex-wrap: wrap; min-width: 0px;", vec![facts, open_button(app, vendor)]));
    card(&format!("workspace-vendor-{}", vendor.id), rows)
}

// ---- 2: at the vendor ----

/// The name of the system, as a person looks for it on the page.
const fn system_name(system: System) -> &'static str {
    match system {
        System::Choose(name) | System::Comes(name) => name,
    }
}

/// The steps on the page of the vendor, with the names the page has.
fn steps_of(vendor: &Vendor) -> Vec<String> {
    let args = [("plan", Arg::from(vendor.plan.name)), ("system", Arg::from(system_name(vendor.system))), ("button", Arg::from(vendor.button(page_language()))), ("vendor", Arg::from(vendor.name))];
    vendor.steps.iter().enumerate().map(|(place, step)| format!("{}. {}", place + 1, t_args(step, &args))).collect()
}

/// The public key with its copy button, or what stands in its way.
fn public_key(ws: &Ws, app: &RefAny, place: Place) -> Vec<Dom> {
    let mut rows = vec![heading_help(&t("azworkspace-vendor-key-title"), &t("azworkspace-vendor-key-info"))];
    match (key_of(ws, place), &ws.vm.key) {
        (Some(KeyRef { public_line: Some(line), .. }), _) => rows.extend(crate::ws_sshkeys_ui::public_key(ws, app, line, "")),
        // a key of the person's own is on the server already
        (Some(key), _) => rows.push(muted(&named("azworkspace-server-key-kept", "fingerprint", key.fingerprint.as_deref().unwrap_or_default()))),
        (None, KeyState::Failed(words)) => {
            rows.push(plain(&say(words)).with_id("workspace-vendor-key-failed"));
            rows.push(controls(vec![button(app, "azworkspace-try-again", "workspace-vendor-key-again", act(VmAct::MakeKey))]));
        }
        (None, KeyState::NotMade | KeyState::Making | KeyState::Ready(_)) => rows.push(muted(&t("azworkspace-vendor-key-wait")).with_id("workspace-vendor-key-wait")),
    }
    rows
}

fn at_vendor(ws: &Ws, app: &RefAny, vendor: &'static Vendor) -> Vec<Dom> {
    let steps = steps_of(vendor).iter().map(|step| plain(step)).collect();
    let line = Line::of(vendor, ws.vm.role, &crate::ws_vm_measured::probe_of(ws, vendor.id));
    let mut rows: Vec<Dom> = match ws.vm.role {
        Role::Mail => line.iter().map(|line| mail_line(app, line)).collect(),
        Role::Pages | Role::Runner => Vec::new(),
    };
    rows.push(controls(vec![open_button(app, vendor)]));
    rows.push(pieces::column("gap: 8px; min-width: 0px;", steps).with_id("workspace-vendor-steps"));
    rows.extend(public_key(ws, app, Place::At(vendor)));
    rows.push(muted(&named("azworkspace-vendor-read-on", "day", &read_on(READ_ON))));
    rows
}

/// The key for a server that is there already.
fn own_key(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = public_key(ws, app, Place::Own);
    rows.push(plain(&t("azworkspace-vmp-own-key-put")));
    let other = if ws.vm.pasted.is_some() { button(app, "azworkspace-key-make", "workspace-key-make", Act::DropKey) } else { button(app, "azworkspace-key-paste", "workspace-key-paste", Act::KeySheet) };
    rows.push(controls(vec![other]));
    rows
}

// ---- 3: the address ----

fn address(ws: &Ws, app: &RefAny, place: Place) -> Vec<Dom> {
    let typed = &ws.vm.typed;
    let text = |which: VmField, value: &str, label: &str, placeholder: &str, id: &str, css: &str| field(app, Field::Vm(which), value, label, placeholder, id, css);
    let mut rows = Vec::new();
    match place {
        Place::At(vendor) => match vendor.first {
            FirstWay::Password => rows.push(plain(&named("azworkspace-vendor-mails-password", "vendor", vendor.name)).with_id("workspace-vendor-password")),
            FirstWay::NotSaid => rows.push(plain(&t("azworkspace-vendor-maybe-password")).with_id("workspace-vendor-password")),
            FirstWay::Key => {}
        },
        Place::Own => rows.extend(crate::ws_mesh_ui::find_part(&ws.mesh_ui, ws.running, app)),
    }
    rows.push(text(VmField::Address, &typed.address, "azworkspace-server-host", "azworkspace-server-host-placeholder", "workspace-server-host", "gap: 3px;"));
    rows.push(text(VmField::Name, &typed.name, "azworkspace-server-name", "azworkspace-server-name-placeholder", "workspace-server-name", "gap: 3px;"));
    let is_open = ws.vm.more == More::Shown;
    rows.push(advanced_toggle(app, "workspace-server-advanced", is_open, 0, act(VmAct::More)));
    if is_open {
        rows.push(controls(vec![
            text(VmField::User, &typed.user, "azworkspace-server-user", "azworkspace-server-user-placeholder", "workspace-server-user", "gap: 3px; flex-grow: 1;"),
            text(VmField::Port, &typed.port, "azworkspace-server-port", "azworkspace-server-port-placeholder", "workspace-server-port", "gap: 3px; width: 90px;"),
        ]));
    }
    rows
}

// ---- 4: the check ----

/// Whether the question about the code of the server stands on the page of the flow, and not in a sheet over it.
pub(crate) fn asks_code(ws: &Ws) -> bool {
    let shown = ws.flows.shown() == Some(Flow::Server) && matches!(ws.vm.step, Step::Look(_));
    match &ws.sheet {
        Sheet::HostKey { host, port, .. } => shown && added(ws).is_some_and(|server| server.host == *host && server.port == *port),
        _ => false,
    }
}

fn check_rows(app: &RefAny, server: &Server) -> Vec<Dom> {
    let row = |check: &azworkspace_core::checks::Check| {
        let id = format!("workspace-server-check-{}", check.id);
        let fix = check.fix.and_then(|fix| crate::ws_lines::fix_label(fix).map(|label| button(app, label, &format!("{id}-fix"), Act::ServerFix(server.id.clone(), fix))));
        line_row(&id, check.level, "", &say(&check.words), fix.into_iter().collect())
    };
    server.checks.iter().map(row).collect()
}

fn look(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some(server) = added(ws) else {
        return vec![plain(&t("azworkspace-vmp-server-gone")).with_id("workspace-server-gone")];
    };
    let mut rows = vec![heading(&server.name), code(&server.host)];
    if let (Sheet::HostKey { host, key, changed, .. }, true) = (&ws.sheet, asks_code(ws)) {
        rows.push(crate::ws_servers::host_key(app, host, &key.fingerprint, *changed));
        return rows;
    }
    rows.extend(check_rows(app, server));
    if ws.running > 0 {
        rows.push(muted(&t("azworkspace-busy-server")).with_id("workspace-server-looking"));
    } else if server.checks.iter().any(|check| check.level == Level::Fail) || server.host_key.is_none() {
        rows.push(controls(vec![button(app, "azworkspace-try-again", "workspace-server-again", Act::CheckServer(server.id.clone()))]));
    }
    rows
}

fn look_main(ws: &Ws) -> Main {
    let label = t("azworkspace-vmp-done-button");
    if asks_code(ws) {
        return Main::Held { label, why: t("azworkspace-vmp-compare-first") };
    }
    if added(ws).is_some() && ws.running > 0 {
        return Main::Held { label, why: t("azworkspace-busy") };
    }
    Main::Go { label, press: press(VmAct::Done) }
}

// ---- the servers of an earlier version ----

fn state_words(state: VmState) -> &'static str {
    match state {
        VmState::Sent => "azworkspace-vmp-state-sent",
        VmState::Pending => "azworkspace-vmp-state-pending",
        VmState::Unknown => "azworkspace-vmp-state-unknown",
        VmState::Ready => "azworkspace-vmp-state-ready",
        VmState::Failed => "azworkspace-vmp-state-failed",
        VmState::Dismissed => "azworkspace-vmp-state-dismissed",
        VmState::Deleting => "azworkspace-vmp-state-deleting",
        VmState::Deleted => "azworkspace-vmp-state-deleted",
    }
}

fn earlier_row(ws: &Ws, app: &RefAny, intent: &VmIntent) -> Dom {
    let price = t_args("azworkspace-vmp-price-month", &[("price", Arg::from(intent.price.to_string())), ("currency", Arg::from(intent.currency.as_str()))]);
    let tint = match intent.state {
        VmState::Sent | VmState::Pending | VmState::Unknown | VmState::Deleting => YELLOW,
        VmState::Ready | VmState::Failed | VmState::Dismissed | VmState::Deleted => GREEN,
    };
    let head = pieces::flex_row(
        "gap: 8px; align-items: center; flex-wrap: wrap;",
        vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(intent.name.as_str())), tag(&t(state_words(intent.state)), tint)],
    );
    let place = [Some(intent.provider.display().to_string()), intent.ipv4.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
    let mut lines = vec![head, plain(&place), plain(&price)];
    lines.extend(crate::ws_vm_delete::end_button(ws, app, intent).map(|end| controls(vec![end])));
    card(&format!("workspace-order-made-{}", intent.seq), lines)
}

/// The servers that an earlier version ordered, that may cost money and that no row of the page of the servers stands for, the newest
/// first. The others have the button on their row.
pub(crate) fn shown_orders(ws: &Ws) -> Vec<&VmIntent> {
    ws.vm.made.iter().rev().filter(|intent| intent.state.bills() && server_of(ws, intent).is_none()).collect()
}

/// Their cards, for the page of the servers.
pub(crate) fn earlier(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let rows: Vec<Dom> = shown_orders(ws).into_iter().map(|intent| earlier_row(ws, app, intent)).collect();
    if rows.is_empty() {
        return rows;
    }
    std::iter::once(heading_help(&t("azworkspace-vmp-orders-title"), &t("azworkspace-vmp-orders-info"))).chain(rows).collect()
}

#[cfg(test)]
#[path = "ws_vm_page_test.rs"]
mod tests;
