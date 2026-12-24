//! Domains: the list of the company's domains, and for one domain its names: who looks after them,
//! the lines they need, what DNS says about each, and the three ways to get the lines in.
//!
//! - The provider's page adds the lines (a button, offered only when the provider takes our
//!   template and the signing service answers).
//! - The checklist: the page that says in plain words that the app cannot set this up at the
//!   provider yet, and lists what to add. It is no error.
//! - "I manage my DNS myself" (Advanced): the same lines as a table or a zone file, a Copy on every
//!   row, Copy all, Save as file, and Check now, which reads the zone back from its own name servers.
//!
//! Whatever the way, the table is the truth: each row is read from DNS.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    advanced::{AdvancedRow, AdvancedView, Dot},
    checks::Level,
    dns_records,
    half::{Need, Stand, Thing},
    zone_net::CheckSource,
};

use crate::{
    ws::{Ask, DomainView, Lines, Ws},
    ws_actions::{current_domain, Act},
    ws_dns::{self, Row},
    ws_half,
    ws_lines::{Line, Place},
    ws_look::{self, button, card, code, code_block, controls, dot, field, frame_page, grey_dot, heading, icon_button, idle_button, muted, plain, pressable, primary},
    ws::Field,
    Manager,
};

/// The page of the open view: the list, or the names of one domain.
pub(crate) fn page(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    if m.ws.view() == crate::ws_nav::View::Names {
        names(m, app)
    } else {
        list(m, app, lines)
    }
}

// ---- the list ----

/// The worst level of the lines of `domain`, and how many are not fine.
fn level_of(lines: &[Line], domain: &str) -> (Level, usize) {
    let mine: Vec<&Line> = lines.iter().filter(|l| l.place == Place::Domain(domain.to_string())).collect();
    (mine.iter().map(|l| l.level).max().unwrap_or(Level::Ok), mine.iter().filter(|l| l.level != Level::Ok).count())
}

/// The list: one card per domain, then the card that adds one.
fn list(m: &Manager, app: &RefAny, lines: &[Line]) -> Dom {
    let ws = &m.ws;
    let mut children = Vec::new();
    if ws.workspace.domains.is_empty() {
        children.push(muted(&t("azworkspace-domains-none")));
    }
    for (index, domain) in ws.workspace.domains.iter().enumerate() {
        let thing = Thing::Domain(domain.name.clone());
        let Some(stand) = ws.workspace.stand(&thing) else { continue };
        let (level, open) = level_of(lines, &domain.name);
        let missing = domain.records.iter().filter(|record| record.need == dns_records::Need::Required && record.state != dns_records::State::Found).count();
        let tally = match &stand {
            // what it waits for stands below it
            Stand::Needs(_) | Stand::Behind(_) => None,
            Stand::Unused => Some(t("azworkspace-half-unused")),
            Stand::Settling => Some(t("azworkspace-half-reads-dns")),
            Stand::Asks(_) | Stand::Failed(_) => Some(t_args("azworkspace-domain-look", &[("count", Arg::from(missing.max(open)))])),
            Stand::Ready if open == 0 => Some(t("azworkspace-domain-fine")),
            Stand::Ready => Some(t_args("azworkspace-domain-look", &[("count", Arg::from(open))])),
        };
        let provider = domain.provider.as_deref().map_or_else(|| t("azworkspace-domain-no-provider"), |p| t_args("azworkspace-domain-at", &[("provider", Arg::from(p))]));
        let inside = pieces::flex_row(
            "gap: 12px;",
            vec![
                if stand == Stand::Ready { dot(level) } else { ws_half::mark(&stand) },
                pieces::column(
                    &format!("gap: 2px; flex-grow: 1; min-width: 0px; {}", ws_half::shade(&stand)),
                    [pieces::block("font-weight: bold; font-size: 15px;", pieces::text(domain.name.as_str()))]
                        .into_iter()
                        .chain(tally.map(|words| muted(&words)))
                        .chain([muted(&provider)])
                        .chain(crate::ws_buy_page::expiry_row(ws, &domain.name, index))
                        .collect(),
                ),
            ],
        );
        let id = format!("workspace-domain-{}", domain.name);
        let row = pressable(app, inside, &domain.name, Act::OpenDomain(domain.name.clone())).with_id(id.as_str());
        // a press in a press would do both
        let below = ws_half::way(ws, app, &thing, &format!("{id}-needs")).map(|way| pieces::block("padding-left: 22px;", way));
        children.push(pieces::column("gap: 2px; padding: 10px 12px; border: 1px solid system:separator; border-radius: 8px; flex-shrink: 0;", [row].into_iter().chain(below).collect()));
    }
    children.push(add_card(ws, app));
    children.extend(crate::ws_buy_page::domains_card(m, app));
    frame_page("workspace-page-domains", children)
}

/// The card that adds a domain: one field, one button.
fn add_card(ws: &Ws, app: &RefAny) -> Dom {
    card(
        "workspace-add-domain",
        vec![
            heading(&t("azworkspace-domain-add-title")),
            controls(vec![
                field(app, Field::Domain, &ws.drafts.domain, "azworkspace-domain-field", "azworkspace-domain-placeholder", "workspace-domain-input", "gap: 3px; flex-grow: 1; min-width: 220px;"),
                primary(app, "azworkspace-domain-add", "workspace-domain-add", Act::AddDomain),
            ]),
        ],
    )
}

// ---- the names of one domain ----

/// How long ago a look was, in words.
pub(crate) fn ago(at: u64) -> String {
    ws_look::ago_seconds(azul_appkit::update::unix_now().saturating_sub(at))
}

/// The names page of the open domain.
fn names(m: &Manager, app: &RefAny) -> Dom {
    match current_domain(&m.ws) {
        Some(domain) => {
            let mut parts = names_of(m, app, &domain);
            parts.extend(crate::ws_certificate::card_of(&m.ws, app, &domain));
            parts.extend(crate::ws_move_dns_sheets::card_of(&m.ws, app, &domain));
            parts.extend(crate::ws_zone_ui::card_of(&m.ws, app, &domain));
            parts.push(controls(vec![button(app, "azworkspace-domain-remove", "workspace-domain-remove", Act::Ask(Box::new(Act::RemoveDomain(domain))))]));
            frame_page("workspace-page-names", parts)
        }
        None => frame_page(
            "workspace-page-names",
            vec![muted(&t("azworkspace-domains-none")), button(app, "azworkspace-names-back", "workspace-names-back", Act::BackToDomains)],
        ),
    }
}

/// What the names of `domain` show: the card over the lines, then the table, the zone file, or the
/// way to the server. The first setup shows the same.
pub(crate) fn names_of(m: &Manager, app: &RefAny, domain: &str) -> Vec<Dom> {
    let ws = &m.ws;
    let fallback;
    let view = match ws.domain_view_of(domain) {
        Some(view) => view,
        None => {
            fallback = DomainView::new(domain);
            &fallback
        }
    };
    let records = ws.workspace.lines_to_have(domain);
    let mut children = vec![header(ws, app, view, &records)];
    if records.is_empty() {
        children.push(card(
            "workspace-names-empty",
            vec![
                plain(&t("azworkspace-names-no-lines")),
                controls(vec![button(app, "azworkspace-half-get-mail-server", "workspace-names-add-server", Act::Half(ws_half::HalfAct::Get { need: Need::MailServer, whom: vec![Thing::Domain(domain.to_string())] }))]),
            ],
        ));
    } else if view.advanced && view.lines == Lines::Zone {
        let (text, hint) = match &view.adv {
            Some(adv) => (adv.zone_text.clone(), t(&adv.zone_hint.key)),
            None => (ws_dns::zone_file(domain, &records), t("azworkspace-adv-zone-hint")),
        };
        children.push(heading(&t("azworkspace-adv-zone")));
        children.push(muted(&hint));
        children.push(code_block("workspace-zone-text", &text));
    } else if let (true, Some(adv)) = (view.advanced, &view.adv) {
        children.push(adv_table(ws, app, adv));
        children.push(muted(&ws_look::say(&adv.summary)));
    } else {
        children.push(table(ws, app, domain, &records));
        children.extend(wrong_cards(app, domain, &records));
    }
    children
}

/// The card over the lines: who keeps the names, and how the lines get in.
fn header(ws: &Ws, app: &RefAny, view: &DomainView, records: &[azworkspace_core::dns_records::Expected]) -> Dom {
    let domain = view.name.as_str();
    let provider = view.discovery.as_ref().and_then(|d| d.provider_name());
    let mut children = Vec::new();
    if view.advanced {
        children.push(heading(&t("azworkspace-adv-title")));
        let servers = servers_of(view);
        if !servers.is_empty() {
            children.push(muted(&t_args("azworkspace-adv-servers", &[("servers", Arg::from(servers.join(", ")))])));
        }
        children.push(controls(vec![
            toggle(app, "azworkspace-adv-table", "workspace-adv-table", Act::LinesAs(domain.to_string(), Lines::Table), view.lines == Lines::Table),
            toggle(app, "azworkspace-adv-zone", "workspace-adv-zone", Act::LinesAs(domain.to_string(), Lines::Zone), view.lines == Lines::Zone),
        ]));
        children.push(controls(vec![
            muted(&t("azworkspace-adv-ask")),
            toggle(app, "azworkspace-adv-ask-zone", "workspace-ask-zone", Act::AskWho(domain.to_string(), Ask::ZoneServers), view.ask == Ask::ZoneServers),
            toggle(app, "azworkspace-adv-ask-public", "workspace-ask-public", Act::AskWho(domain.to_string(), Ask::Public), view.ask == Ask::Public),
            toggle(app, "azworkspace-adv-ask-one", "workspace-ask-one", Act::AskWho(domain.to_string(), Ask::OneServer), view.ask == Ask::OneServer),
        ]));
        if view.ask == Ask::OneServer {
            children.push(field(
                app,
                Field::NameServer,
                &ws.drafts.name_server,
                "azworkspace-adv-one-label",
                "azworkspace-adv-one-placeholder",
                "workspace-ask-one-input",
                "gap: 3px; max-width: 360px;",
            ));
        }
        let mut row = Vec::new();
        if !records.is_empty() {
            row.push(button(app, "azworkspace-adv-copy-all", "workspace-copy-all", Act::CopyAll(domain.to_string())));
            row.push(button(app, "azworkspace-adv-copy-zone", "workspace-copy-zone", Act::CopyZone(domain.to_string())));
            row.push(button(app, "azworkspace-adv-save", "workspace-save-zone", Act::SaveZone(domain.to_string())));
            row.push(check_button(ws, app, domain));
        }
        if view.connect_offered() {
            row.push(button(app, "azworkspace-adv-back", "workspace-adv-back", Act::Advanced(domain.to_string(), false)));
        }
        children.push(controls(row));
    } else if view.connect_offered() {
        let name = provider.unwrap_or_default();
        children.push(heading(&t_args("azworkspace-who-title", &[("provider", Arg::from(name.as_str()))])));
        children.push(muted(&t_args("azworkspace-who-found", &[("provider", Arg::from(name.as_str()))])));
        children.push(controls(vec![
            primary_label(app, &t_args("azworkspace-connect-button", &[("provider", Arg::from(name.as_str()))]), "workspace-connect", Act::ConnectAt(domain.to_string())),
            button(app, "azworkspace-adv-enter", "workspace-adv-enter", Act::Advanced(domain.to_string(), true)),
        ]));
    } else if let Some(preset) = crate::ws_cloudflare::native_preset(ws, view) {
        // the app can write the lines at this company with a key the user pastes
        children.extend(crate::ws_cloudflare::card(ws, app, view, preset, records.len()));
        if !records.is_empty() {
            children.push(controls(vec![check_button(ws, app, domain)]));
        }
    } else {
        // the checklist: the normal page when the provider cannot add the lines; no error styling
        children.push(heading(&t("azworkspace-checklist-title")));
        if let Some(name) = &provider {
            children.push(muted(&t_args("azworkspace-who-at", &[("provider", Arg::from(name.as_str()))])));
        }
        if let Some(words) = &view.failed {
            children.push(muted(&ws_look::say(words)));
        } else if let (Some(_), azworkspace_core::domain_connect::Route::Checklist { why }) = (&view.discovery, view.route()) {
            children.push(muted(&ws_look::say(&why)));
        }
        let mut row = Vec::new();
        if !records.is_empty() {
            row.push(button(app, "azworkspace-adv-copy-all", "workspace-copy-all", Act::CopyAll(domain.to_string())));
            row.push(check_button(ws, app, domain));
        }
        row.push(button(app, "azworkspace-adv-enter", "workspace-adv-enter", Act::Advanced(domain.to_string(), true)));
        if view.discovery.is_none() {
            row.push(icon_button(app, "azworkspace-who-again", "refresh", "workspace-who-again", Act::Discover(domain.to_string())));
        }
        children.push(controls(row));
    }
    if view.looked_at > 0 {
        children.push(muted(&look_line(view)));
    }
    if asked_public(view) {
        children.push(ws_look::asked_dns());
    }
    card("workspace-names-header", children)
}

/// Whether what the page shows was asked of the public DNS servers: by the last look, or, before any look, by the search for the provider.
/// A look at the domain's own servers names them itself (`look_line`).
fn asked_public(view: &DomainView) -> bool {
    match &view.adv {
        Some(adv) => adv.source == CheckSource::PublicResolvers,
        None => view.discovery.is_some(),
    }
}

/// The name servers to name on the page: the ones the last look asked, else the ones the discovery read.
fn servers_of(view: &DomainView) -> Vec<String> {
    match (&view.adv, &view.discovery) {
        (Some(adv), _) if !adv.servers.is_empty() && adv.source == CheckSource::ZoneServers => adv.servers.iter().map(|s| s.host.clone()).collect(),
        (_, Some(found)) => found.name_servers.clone(),
        _ => Vec::new(),
    }
}

/// "Last look 12 seconds ago · ns1 answered · ns2 did not answer"
fn look_line(view: &DomainView) -> String {
    let mut parts = vec![t_args("azworkspace-adv-last-look", &[("ago", Arg::from(ago(view.looked_at)))])];
    if let Some(adv) = &view.adv {
        for server in &adv.servers {
            let key = if server.answered { "azworkspace-adv-answered" } else { "azworkspace-adv-silent" };
            parts.push(t_args(key, &[("server", Arg::from(server.host.as_str()))]));
        }
        if let Some(problem) = &adv.problem {
            parts.push(ws_look::say(problem));
        }
    }
    parts.join(" · ")
}

/// A button that is pressed or not (the choice among a few).
fn toggle(app: &RefAny, label: &str, id: &str, act: Act, on: bool) -> Dom {
    if on {
        primary(app, label, id, act)
    } else {
        button(app, label, id, act)
    }
}

fn primary_label(app: &RefAny, text: &str, id: &str, act: Act) -> Dom {
    // the words are already made (they hold the provider's name): a key of the resources is not needed
    ws_look::primary_text(app, text, id, act)
}

/// Check now, or the same button waiting while a look runs.
fn check_button(ws: &Ws, app: &RefAny, domain: &str) -> Dom {
    if ws.running > 0 {
        idle_button(app, "azworkspace-adv-check", "workspace-check-names", Act::CheckLines(domain.to_string()), "azworkspace-busy")
    } else {
        primary(app, "azworkspace-adv-check", "workspace-check-names", Act::CheckLines(domain.to_string()))
    }
}

/// The column of a Copy, in the head and in the rows. It is as wide as the longest word on the button ("Kopieren").
const COPY_COLUMN: &str = "width: 100px; flex-shrink: 0;";
/// The column with the two buttons of a row ("Namen kopieren", "Wert kopieren").
const COPIES_COLUMN: &str = "width: 144px; flex-shrink: 0; gap: 4px;";

/// The table: one row per line, with its state in words and a Copy.
fn table(ws: &Ws, app: &RefAny, domain: &str, records: &[azworkspace_core::dns_records::Expected]) -> Dom {
    let rows = ws_dns::rows(records);
    let mut children = Vec::new();
    if !ws.phone {
        children.push(
            pieces::flex_row(
                "gap: 10px; padding: 2px 10px; font-size: 11px; opacity: 0.7;",
                vec![
                    pieces::block("width: 160px; flex-shrink: 0;", pieces::text(t("azworkspace-col-name"))),
                    pieces::block("width: 56px; flex-shrink: 0;", pieces::text(t("azworkspace-col-type"))),
                    pieces::block("flex-grow: 1; min-width: 0px;", pieces::text(t("azworkspace-col-should"))),
                    pieces::block("width: 120px; flex-shrink: 0;", pieces::text(t("azworkspace-col-state"))),
                    pieces::block(COPY_COLUMN, Dom::create_div()),
                ],
            ),
        );
    }
    for (i, row) in rows.iter().enumerate() {
        children.push(table_row(ws, app, domain, i, row));
    }
    pieces::column("gap: 6px;", children).with_id("workspace-names-table")
}

fn state_pill(row: &Row) -> Dom {
    pieces::flex_row(
        "gap: 6px;",
        vec![dot(row.level), pieces::block("font-size: 12px;", pieces::text(t(row.state)))],
    )
}

fn table_row(ws: &Ws, app: &RefAny, domain: &str, index: usize, row: &Row) -> Dom {
    let id = format!("workspace-row-{index}");
    let copy = button(app, "azworkspace-copy", &format!("{id}-copy"), Act::CopyRow(domain.to_string(), index));
    let frame = "padding: 6px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;";
    if ws.phone {
        let found = row.found.as_deref().map(|f| muted(&t_args("azworkspace-row-found", &[("value", Arg::from(f))])));
        let mut inside = vec![
            pieces::flex_row(
                "gap: 8px;",
                vec![
                    pieces::block("font-weight: bold; flex-grow: 1;", pieces::text(row.name.as_str())),
                    pieces::block("font-size: 12px; opacity: 0.8;", pieces::text(row.kind)),
                ],
            ),
            code(&row.value),
            state_pill(row),
        ];
        inside.extend(found);
        inside.push(controls(vec![copy]));
        return pieces::column(&format!("gap: 4px; {frame}"), inside).with_id(id.as_str());
    }
    let mut value = vec![code(&row.value)];
    if let Some(found) = &row.found {
        value.push(muted(&t_args("azworkspace-row-found", &[("value", Arg::from(found.as_str()))])));
    }
    pieces::flex_row(
        &format!("gap: 10px; {frame}"),
        vec![
            pieces::block("width: 160px; flex-shrink: 0; font-weight: bold; font-size: 13px;", pieces::text(row.name.as_str())),
            pieces::block("width: 56px; flex-shrink: 0; font-size: 12px;", pieces::text(row.kind)),
            pieces::column("flex-grow: 1; min-width: 0px; gap: 2px;", value),
            pieces::block("width: 120px; flex-shrink: 0;", state_pill(row)),
            pieces::block(COPY_COLUMN, copy),
        ],
    )
    .with_id(id.as_str())
}

/// The mark of a row's dot.
fn row_dot(dot_of: Dot) -> Dom {
    match dot_of {
        Dot::Green => dot(Level::Ok),
        Dot::Yellow => dot(Level::Warn),
        Dot::Red => dot(Level::Fail),
        Dot::Grey => grey_dot(),
    }
}

/// The rows of the last look, as the core crate made them: one per line, the reverse name last.
fn adv_table(ws: &Ws, app: &RefAny, adv: &AdvancedView) -> Dom {
    let mut children = Vec::new();
    if !ws.phone {
        children.push(
            pieces::flex_row(
                "gap: 10px; padding: 2px 10px; font-size: 11px; opacity: 0.7;",
                vec![
                    pieces::block("width: 170px; flex-shrink: 0;", pieces::text(t("azworkspace-col-name"))),
                    pieces::block("width: 56px; flex-shrink: 0;", pieces::text(t("azworkspace-col-type"))),
                    pieces::block("flex-grow: 1; min-width: 0px;", pieces::text(t("azworkspace-col-should"))),
                    pieces::block("width: 150px; flex-shrink: 0;", pieces::text(t("azworkspace-col-state"))),
                    pieces::block(COPIES_COLUMN, Dom::create_div()),
                ],
            ),
        );
    }
    for (i, row) in adv.rows.iter().enumerate() {
        children.push(adv_row(ws, app, i, row));
    }
    pieces::column("gap: 6px;", children).with_id("workspace-names-table")
}

/// What stands in a row under its value: the line that is in the way and the one that should be
/// there, or the exact line for the server company.
fn adv_notes(app: &RefAny, index: usize, row: &AdvancedRow) -> Vec<Dom> {
    let mut notes = Vec::new();
    if let Some(new_line) = &row.new_line {
        notes.push(muted(&t("azworkspace-wrong-now")));
        for old in &row.old_lines {
            notes.push(code(old));
        }
        notes.push(muted(&t("azworkspace-wrong-after")));
        notes.push(code(new_line));
        notes.push(controls(vec![button(app, "azworkspace-wrong-copy", &format!("workspace-wrong-{index}-copy"), Act::CopyText(new_line.clone()))]));
    }
    if let Some(line) = &row.exact_line {
        notes.push(code(line));
        notes.push(controls(vec![button(app, "azworkspace-adv-copy-line", &format!("workspace-row-{index}-copy-line"), Act::CopyText(line.clone()))]));
    }
    notes
}

/// One row: the dot, the name, the type, the value, the state in words, and what is copied.
fn adv_row(ws: &Ws, app: &RefAny, index: usize, row: &AdvancedRow) -> Dom {
    let id = format!("workspace-row-{index}");
    let frame = "padding: 6px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;";
    let state = pieces::flex_row("gap: 6px;", vec![row_dot(row.dot), pieces::block("font-size: 12px;", pieces::text(ws_look::say(&row.state)))]);
    let copy_value = button(app, "azworkspace-copy-value", &format!("{id}-copy"), Act::CopyText(row.copy_value.clone()));
    let name = row.name.clone();
    let mut value = vec![code(&row.value)];
    value.extend(adv_notes(app, index, row));
    if ws.phone {
        // one Copy on the row copies the value; the name copies when it is pressed
        let name_dom = pressable(app, pieces::block("font-weight: bold; flex-grow: 1;", pieces::text(name.as_str())), &name, Act::CopyText(row.copy_name.clone()));
        let inside = vec![
            pieces::flex_row("gap: 8px;", vec![name_dom, pieces::block("font-size: 12px; opacity: 0.8;", pieces::text(row.type_label))]),
            pieces::column("gap: 2px;", value),
            state,
            controls(vec![copy_value]),
        ];
        return pieces::column(&format!("gap: 4px; {frame}"), inside).with_id(id.as_str());
    }
    let copy_name = button(app, "azworkspace-copy-name", &format!("{id}-copy-name"), Act::CopyText(row.copy_name.clone()));
    pieces::flex_row(
        &format!("gap: 10px; {frame}"),
        vec![
            pieces::block("width: 170px; flex-shrink: 0; font-weight: bold; font-size: 13px;", pieces::text(name.as_str())),
            pieces::block("width: 56px; flex-shrink: 0; font-size: 12px;", pieces::text(row.type_label)),
            pieces::column("flex-grow: 1; min-width: 0px; gap: 2px;", value),
            pieces::block("width: 150px; flex-shrink: 0;", state),
            pieces::column(COPIES_COLUMN, vec![copy_name, copy_value]),
        ],
    )
    .with_id(id.as_str())
}

/// A card for every line that holds another value than ours: what it says now, what it should
/// say, and the new line to copy. Nothing is deleted that we did not write.
fn wrong_cards(app: &RefAny, domain: &str, records: &[azworkspace_core::dns_records::Expected]) -> Vec<Dom> {
    records
        .iter()
        .enumerate()
        .filter_map(|(i, record)| match &record.state {
            azworkspace_core::dns_records::State::Wrong(found) => Some((i, record, found)),
            _ => None,
        })
        .map(|(i, record, found)| {
            card(
                &format!("workspace-wrong-{i}"),
                vec![
                    heading(&t_args("azworkspace-wrong-title", &[("name", Arg::from(record.name.as_str()))])),
                    muted(&t("azworkspace-wrong-text")),
                    muted(&t("azworkspace-wrong-now")),
                    code(found),
                    muted(&t("azworkspace-wrong-after")),
                    code(&record.value),
                    controls(vec![button(app, "azworkspace-wrong-copy", &format!("workspace-wrong-{i}-copy"), Act::CopyRow(domain.to_string(), i))]),
                ],
            )
        })
        .collect()
}
