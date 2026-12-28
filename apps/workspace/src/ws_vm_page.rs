//! The pages of "Add server": the vendors with what a small server costs there, what to choose at the vendor with the key to paste, the
//! address with the first sign-in, the check of the code, and what the server is for. The frame with the steps and the buttons at the bottom is `ws_flow`; on a phone the same pages are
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
    commands::Choice,
    help::with_help,
    l10n::{and_list, money, t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Server, ServerRole},
    checks::{Fix, Level},
    installs::Program,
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
    ws_commands::{choice as one_of, switch},
    ws_flow::{self, Flow, FlowPage, Main, Press},
    ws_key_work::SshField,
    ws_groups_ui::{advanced_toggle, icon_in, tag, GREEN, YELLOW},
    ws_look::{button, button_text, card, code, controls, field, heading, heading_help, line_row, muted, plain, pressable, say, secret_field},
    ws_servers::role_words,
    ws_vm_picker::{
        added, asks_tasks, key_of, lets_in, loses, may_go_back, missing, page_language, server_of, sign_in_of, sort_of, AsksRole, KeyState, LetsIn, More, Place, SignIn, Step, VmAct, VmField,
    },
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
    // a server that one has already is chosen nowhere
    let at_vendor_label = match ws.vm.step.place() {
        Some(Place::Own) => None,
        Some(Place::At(_)) | None => Some("azworkspace-vmp-step-server-label"),
    };
    let tasks_label = asks_tasks(ws).then_some("azworkspace-vmp-step-tasks-label");
    let steps: Vec<String> = std::iter::once("azworkspace-vmp-step-vendor-label")
        .chain(at_vendor_label)
        .chain(["azworkspace-vmp-step-address-label", "azworkspace-vmp-step-check-label"])
        .chain(tasks_label)
        .map(t)
        .collect();
    let at_address = 1 + usize::from(at_vendor_label.is_some());
    let next = || Main::Go { label: t("azworkspace-vmp-next-button"), press: press(VmAct::Next) };
    let cancel = Some(ws_flow::cancel(Flow::Server, loses(ws)));
    let (step, page, back, main) = match ws.vm.step {
        Step::List(None) => {
            let main = Main::Held { label: t("azworkspace-vmp-next-button"), why: t("azworkspace-vmp-choose-vendor") };
            (0, vendors(ws, app), None, main)
        }
        Step::List(Some(_)) => (0, vendors(ws, app), None, next()),
        Step::Make(vendor) => (1, at_vendor(ws, app, vendor), Some(press(VmAct::Back)), next()),
        Step::Address(place) => {
            let main = match sign_in_of(ws, place) {
                SignIn::Password | SignIn::Key => Main::Go { label: t("azworkspace-server-add"), press: press(VmAct::Add) },
                SignIn::Windows => Main::Go { label: t("azworkspace-vmp-done-button"), press: press(VmAct::Done) },
            };
            (at_address, address(ws, app, place), Some(press(VmAct::Back)), main)
        }
        Step::Look(_) => (at_address + 1, look(ws, app), may_go_back(ws).then(|| press(VmAct::Back)), look_main(ws)),
        Step::Tasks(_) => (at_address + 2, tasks(ws, app), (!ws.programs_ui.install_running()).then(|| press(VmAct::Back)), tasks_main(ws)),
    };
    // the server is in the list: there is nothing to cancel any more
    let cancel = cancel.filter(|_| !matches!(ws.vm.step, Step::Look(_) | Step::Tasks(_)));
    FlowPage { flow: Flow::Server, steps, step, page, back, main, cancel }
}

// ---- a choice of a few ----

struct ChoiceRef {
    app: RefAny,
    /// What each line does.
    acts: Vec<VmAct>,
}

extern "C" fn on_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let found = data.downcast_ref::<ChoiceRef>().and_then(|list| list.acts.get(index).map(|act| (list.app.clone(), act.clone())));
    let Some((mut app, act)) = found else { return Update::DoNothing };
    crate::ws_actions::run(&mut app, &mut info, Act::Vm(act))
}

fn choice(app: &RefAny, label: &str, id: &str, lines: &[(String, VmAct)], selected: usize) -> Dom {
    let names: Vec<AzString> = lines.iter().map(|(name, _)| AzString::from(name.as_str())).collect();
    let acts = lines.iter().map(|(_, act)| act.clone()).collect();
    let menu = DropDown::create(StringVec::from(names))
        .with_selected(selected)
        .with_accessibility_name(AzString::from(t(label)))
        .with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), acts }), on_choice as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id(id);
    crate::ws_look::labelled(label, menu, "gap: 3px; min-width: 160px; flex-grow: 1;")
}

// ---- 1: the vendors ----

/// The day the prices and the steps were read, as the language writes a day.
fn read_on() -> String {
    let at = unix_from_iso(&format!("{READ_ON}T12:00:00Z")).and_then(|at| u64::try_from(at).ok());
    at.map_or_else(|| READ_ON.to_string(), |at| crate::ws_groups::date_year_words(azworkspace_core::groups::day_of(at)))
}

fn vendors(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let roles = [Role::Mail, Role::Pages, Role::Runner];
    let role_lines: Vec<(String, VmAct)> = roles.iter().map(|role| (t(role.key()), VmAct::Role(*role))).collect();
    let sort_lines: Vec<(String, VmAct)> = SORTS.iter().map(|sort: &Sort| (t(sort.key(ws.vm.role)), VmAct::SortBy(*sort))).collect();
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
    rows.push(muted(&named("azworkspace-vendor-read-on", "day", &read_on())).with_id("workspace-vendor-read-on"));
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

/// What the price holds: the tax, and how long a person is bound.
fn terms(plan: &Plan) -> String {
    let tax = match plan.tax {
        Tax::Added => t("azworkspace-vendor-tax-added"),
        Tax::Included { percent } => t_args("azworkspace-vendor-tax-included", &[("percent", Arg::from(percent))]),
        Tax::NotSaid => t("azworkspace-vendor-tax-not-said"),
    };
    match plan.term {
        Term::Month => tax,
        Term::Months(months) => format!("{tax}, {}", t_args("azworkspace-vendor-term", &[("months", Arg::from(months))])),
    }
}

/// The names of the countries, in the language of the window.
fn country_names(vendor: &Vendor) -> Vec<String> {
    vendor.countries.iter().map(|code| t(&format!("azworkspace-country-{}", code.to_ascii_lowercase()))).collect()
}

fn places(vendor: &Vendor) -> Dom {
    let names = country_names(vendor);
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
    let facts = pieces::column("gap: 4px; flex-grow: 1; min-width: 0px;", std::iter::once(plain(&size_of(&vendor.plan))).chain(vendor.arm.as_ref().map(|arm| plain(&named("azworkspace-vendor-also", "plan", arm.name)))).chain([places(vendor), lights]).collect());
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

/// Why there is no key, and the button that makes one.
fn key_failed(app: &RefAny, words: &azworkspace_core::words::Words) -> [Dom; 2] {
    [
        plain(&say(words)).with_id("workspace-vendor-key-failed"),
        controls(vec![button(app, "azworkspace-try-again", "workspace-vendor-key-again", act(VmAct::MakeKey))]),
    ]
}

/// The public key with its copy button, or what stands in its way.
fn public_key(ws: &Ws, app: &RefAny, place: Place) -> Vec<Dom> {
    let mut rows = vec![heading_help(&t("azworkspace-vendor-key-title"), &t("azworkspace-vendor-key-info"))];
    match (key_of(ws, place), &ws.vm.key) {
        (Some(KeyRef { public_line: Some(line), .. }), _) => rows.extend(crate::ws_sshkeys_ui::public_key(ws, app, line, "")),
        // a key of the person's own is on the server already
        (Some(key), _) => rows.push(muted(&named("azworkspace-server-key-kept", "fingerprint", key.fingerprint.as_deref().unwrap_or_default()))),
        (None, KeyState::Failed(words)) => rows.extend(key_failed(app, words)),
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
    match vendor.first {
        FirstWay::Key { .. } | FirstWay::Password { .. } | FirstWay::NotSaid => rows.extend(public_key(ws, app, Place::At(vendor))),
        FirstWay::Windows => {}
    }
    rows.push(muted(&named("azworkspace-vendor-read-on", "day", &read_on())));
    rows
}

/// The key for a server that is there already.
fn own_key(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = public_key(ws, app, Place::Own);
    rows.push(plain(&t("azworkspace-vmp-own-key-put")));
    let other = if ws.vm.pasted.is_some() { button(app, "azworkspace-key-make", "workspace-key-make", Act::DropKey) } else { button(app, "azworkspace-key-paste", "workspace-key-paste", Act::KeySheet) };
    rows.push(controls(std::iter::once(other).chain(crate::ws_keys_ui::existing_keys(ws, app)).collect()));
    rows
}

// ---- 3: the address ----

fn address(ws: &Ws, app: &RefAny, place: Place) -> Vec<Dom> {
    let typed = &ws.vm.typed;
    let text = |which: VmField, value: &str, label: &str, placeholder: &str, id: &str, css: &str| field(app, Field::Vm(which), value, label, placeholder, id, css);
    let mut rows = Vec::new();
    match place {
        Place::At(vendor) => match vendor.first {
            FirstWay::Password { user } => {
                let args = [("vendor", Arg::from(vendor.name)), ("user", Arg::from(user))];
                rows.push(plain(&t_args("azworkspace-vendor-mails-password", &args)).with_id("workspace-vendor-password"));
            }
            FirstWay::NotSaid | FirstWay::Key { .. } => {}
            FirstWay::Windows => return windows(ws, app),
        },
        Place::Own if sign_in_of(ws, place) == SignIn::Windows => {
            rows.extend(first_sign_in(ws, app, place));
            rows.extend(windows(ws, app));
            return rows;
        }
        Place::Own => rows.extend(crate::ws_mesh_ui::find_part(&ws.mesh_ui, ws.running, app)),
    }
    rows.push(text(VmField::Address, &typed.address, "azworkspace-server-host", "azworkspace-server-host-placeholder", "workspace-server-host", "gap: 3px;"));
    rows.push(text(VmField::Name, &typed.name, "azworkspace-server-name", "azworkspace-server-name-placeholder", "workspace-server-name", "gap: 3px;"));
    rows.extend(first_sign_in(ws, app, place));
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

/// The one line for a Windows server, with its copy button.
fn windows(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![
        plain(&t("azworkspace-windows-how")),
        field(app, Field::Vm(VmField::Name), &ws.vm.typed.name, "azworkspace-server-name", "azworkspace-windows-name-placeholder", "workspace-server-name", "gap: 3px;"),
    ];
    rows.extend(match crate::ws_vm_picker::windows_line(ws) {
        Ok(line) => vec![code(&line).with_id("workspace-windows-line"), controls(vec![button(app, "azworkspace-windows-copy", "workspace-windows-copy", Act::CopyText(line))]), plain(&t("azworkspace-windows-then"))],
        Err(words) => vec![plain(&say(&words)).with_id("workspace-windows-why-not")],
    });
    rows
}

/// The password of the server. It is held until the code of the server is confirmed, and is used once.
fn password(ws: &Ws, app: &RefAny) -> Dom {
    secret_field(app, Field::Ssh(SshField::Password), &ws.ssh_ui.drafts.password, "azworkspace-first-login-password", "azworkspace-first-login-password-placeholder", "workspace-first-login-password", "gap: 3px;")
}

/// How to sign in the first time, and what it takes.
fn first_sign_in(ws: &Ws, app: &RefAny, place: Place) -> Vec<Dom> {
    let sign_in = sign_in_of(ws, place);
    let ways = [
        Choice::new("workspace-sign-in-password", "azworkspace-vmp-sign-in-password", act(VmAct::SignIn(SignIn::Password))),
        Choice::new("workspace-sign-in-key", "azworkspace-vmp-sign-in-key", act(VmAct::SignIn(SignIn::Key))),
        Choice::new("workspace-sign-in-windows", "azworkspace-vmp-sign-in-windows", act(VmAct::SignIn(SignIn::Windows))),
    ];
    // what a server at a vendor runs is in the table
    let ways = match place {
        Place::Own => &ways[..],
        Place::At(_) => &ways[..2],
    };
    let chosen = match sign_in {
        SignIn::Password => 0,
        SignIn::Key => 1,
        SignIn::Windows => 2,
    };
    let mut rows = vec![one_of(app, "workspace-sign-in", "azworkspace-vmp-sign-in", ways, Some(chosen))];
    match (sign_in, place, &ws.vm.key) {
        (SignIn::Password, _, KeyState::Failed(words)) => rows.extend(key_failed(app, words)),
        (SignIn::Password, _, KeyState::NotMade | KeyState::Making | KeyState::Ready(_)) => rows.push(password(ws, app)),
        (SignIn::Key, Place::Own, _) => rows.extend(own_key(ws, app)),
        // it was pasted at the vendor
        (SignIn::Key, Place::At(_), _) => {}
        // the page of the line stands below
        (SignIn::Windows, _, _) => {}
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
        // the password is asked for on this page
        let fix = check.fix.filter(|fix| *fix != Fix::AddKey).and_then(|fix| crate::ws_lines::fix_label(fix).map(|label| button(app, label, &format!("{id}-fix"), Act::ServerFix(server.id.clone(), fix))));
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
        return rows;
    }
    let again = || controls(vec![button(app, "azworkspace-try-again", "workspace-server-again", Act::CheckServer(server.id.clone()))]);
    match lets_in(server) {
        LetsIn::Refused => {
            let keys_only = server.checks.iter().any(|check| check.words.key == "azworkspace-ssh-keys-only");
            match server.key.as_ref().and_then(|key| key.public_line.as_deref()).filter(|_| keys_only) {
                Some(line) => {
                    rows.push(plain(&t("azworkspace-vmp-own-key-put")));
                    rows.extend(crate::ws_sshkeys_ui::public_key(ws, app, line, ""));
                }
                None => rows.push(password(ws, app)),
            }
            rows.push(again());
        }
        LetsIn::Yes if server.checks.iter().any(|check| check.level == Level::Fail) => rows.push(again()),
        // the main button does it
        LetsIn::Yes | LetsIn::NotAsked | LetsIn::NotReached => {}
    }
    rows
}

fn look_main(ws: &Ws) -> Main {
    let done = || (t("azworkspace-vmp-done-button"), VmAct::Done);
    let Some(server) = added(ws) else {
        let (label, act) = done();
        return Main::Go { label, press: press(act) };
    };
    let (label, on) = if asks_tasks(ws) { (t("azworkspace-vmp-next-button"), VmAct::Next) } else { done() };
    if asks_code(ws) {
        return Main::Held { label, why: t("azworkspace-vmp-compare-first") };
    }
    if ws.running > 0 {
        return Main::Held { label, why: t("azworkspace-busy") };
    }
    match lets_in(server) {
        LetsIn::Yes => Main::Go { label, press: press(on) },
        LetsIn::Refused => Main::Go { label: t("azworkspace-vmp-log-in"), press: press(VmAct::LogIn) },
        LetsIn::NotAsked | LetsIn::NotReached => Main::Go { label: t("azworkspace-try-again"), press: Press::Act(Box::new(Act::CheckServer(server.id.clone()))) },
    }
}

// ---- 5: what the server is for ----

/// What a server can do, in the order of the page, with the program that does it. The mail has its own setup, which goes on with the server.
static TASKS: [(ServerRole, Option<Program>); 3] = [(ServerRole::Pages, Some(Program::Azproxy)), (ServerRole::Runner, Some(Program::Azci)), (ServerRole::Mail, None)];

/// What scripts call a task.
const fn task_name(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Pages => "pages",
        ServerRole::Runner => "runner",
        ServerRole::Mail => "mail",
    }
}

fn tasks(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some(server) = added(ws) else {
        return vec![plain(&t("azworkspace-vmp-server-gone")).with_id("workspace-server-gone")];
    };
    let mut rows = vec![heading(&server.name)];
    for (role, program) in &TASKS {
        let id = format!("workspace-task-{}", task_name(*role));
        rows.push(match program.and_then(|program| ws.workspace.program_record(&server.id, program)) {
            Some(record) => line_row(&id, Level::Ok, &t(role_words(*role)), &t_args("azworkspace-program-installed", &[("version", Arg::from(record.version.as_str()))]), Vec::new()),
            None => switch(app, &id, role_words(*role), ws.vm.tasks.contains(role), act(VmAct::Task(*role))),
        });
    }
    rows.extend(crate::ws_host_programs::steps_of(ws, app, &server.id));
    rows
}

fn tasks_main(ws: &Ws) -> Main {
    if ws.programs_ui.install_running() {
        return Main::Held { label: t("azworkspace-program-install"), why: t("azworkspace-busy-program") };
    }
    if added(ws).is_none() || missing(ws).is_empty() {
        return Main::Go { label: t("azworkspace-vmp-done-button"), press: press(VmAct::Done) };
    }
    let stopped = ws.programs_ui.run.as_ref().is_some_and(|run| matches!(run.ended, Some(Err(_))));
    Main::Go { label: t(if stopped { "azworkspace-program-again" } else { "azworkspace-program-install" }), press: press(VmAct::Install) }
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
