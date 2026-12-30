//! The sheets of "New site": the form with the steps, the site that was made, and the question before a new password. The card of a page shows the
//! two buttons of a site whose admin this program knows.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    half::Need,
    networks::NetworkKind,
    new_site::{DomainLook, OrderEnd, LANGUAGES},
    pages::Page,
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton},
    ws_half::HalfAct,
    ws_look::{self, button, choice, code, controls, dot, field, grey_dot, heading, idle_button, muted, plain, primary, secret_field},
    ws_newsite::{NewAct, NewField, NewSheet, NewUi, Ordered, Password, Pick},
    ws_pages::{page_name, PageSheet, PagesAct},
};

/// A button of the screen as an `Act`.
pub(crate) fn act(a: NewAct) -> Act {
    Act::NewSite(a)
}

const FIELD: &str = "gap: 3px;";

fn text(app: &RefAny, which: NewField, value: &str, label: &str, placeholder: &str, id: &str) -> Dom {
    field(app, Field::NewSite(which), value, label, placeholder, id, FIELD)
}

fn chips(of: Vec<Dom>) -> Dom {
    pieces::flex_row("gap: 8px; flex-wrap: wrap;", of)
}

fn row(light: Dom, words: &str) -> Dom {
    pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![light, plain(words)])
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(st: &NewUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &NewSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        NewSheet::From => ("azworkspace-newsite-new", from(f, app)),
        NewSheet::Form => ("azworkspace-newsite-title", form(st, model, f, app)),
        NewSheet::Made => ("azworkspace-newsite-made-title", made(st, f, app)),
        NewSheet::Password { page } => ("azworkspace-newsite-password-title", ask_password(st, model, f, app, page)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// Where the new website comes from: each answer leads to the form that asks for the rest.
fn from(f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.extend([
        choice(app, "edit_note", &t("azworkspace-newsite-from-wordpress"), "workspace-newsite-open", act(NewAct::Open)),
        choice(app, "upload_file", &t("azworkspace-newsite-from-file"), "workspace-page-open-file", Act::File(crate::ws_openfile::FileAct::Pick)),
        choice(app, "folder_open", &t("azworkspace-newsite-from-folder"), "workspace-page-add", Act::Pages(PagesAct::Sheet(PageSheet::Add))),
        controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(NewAct::Close))]),
    ]);
    rows
}

fn form(st: &NewUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.extend(st.folder.as_deref().map(|folder| muted(folder).with_id("workspace-newsite-folder")));
    rows.push(text(app, NewField::Title, &st.title, "azworkspace-newsite-site-title", "azworkspace-newsite-site-title-ph", "workspace-newsite-title"));
    rows.push(text(app, NewField::Address, &st.address, "azworkspace-pages-address", "azworkspace-pages-address-placeholder", "workspace-newsite-address"));
    rows.push(text(app, NewField::Admin, &st.admin, "azworkspace-newsite-admin", "azworkspace-newsite-admin-ph", "workspace-newsite-admin"));
    rows.push(text(app, NewField::Email, &st.email, "azworkspace-newsite-email", "azworkspace-newsite-email-ph", "workspace-newsite-email"));
    rows.push(heading(&t("azworkspace-newsite-language")));
    rows.push(chips(LANGUAGES.iter().enumerate().map(|(i, (word, name))| chip(app, name, &format!("workspace-newsite-language-{i}"), act(NewAct::Language((*word).to_string())), st.language == *word)).collect()));
    let networks = model.networks_of_kind(NetworkKind::Pages);
    let proxies = st.network.as_deref().map(|id| model.network_proxies(id)).unwrap_or_default();
    if networks.len() > 1 {
        rows.push(heading(&t("azworkspace-networks-served-by")));
        rows.push(chips(networks.iter().enumerate().map(|(i, n)| chip(app, &n.name, &format!("workspace-newsite-network-{i}"), act(NewAct::Network(n.id.clone())), st.network.as_deref() == Some(n.id.as_str()))).collect()));
    }
    if proxies.is_empty() {
        rows.push(muted(&t("azworkspace-file-no-servers")).with_id("workspace-newsite-no-servers"));
        let add = Act::Half(HalfAct::Get { need: Need::WebServer, whom: Vec::new() });
        rows.push(controls(vec![primary(app, "azworkspace-pages-vm-add", "workspace-newsite-add-server", add)]));
    }
    rows.extend(database(st, model, app));
    // where the work is: the steps before this one are done
    for (i, step) in st.steps.iter().enumerate() {
        let light = match st.at {
            Some(at) if *step < at => dot(Level::Ok),
            Some(at) if *step == at && !st.making => dot(Level::Fail),
            _ => grey_dot(),
        };
        rows.push(row(light, &ws_look::say(&step.words(&st.files()))).with_id(format!("workspace-newsite-step-{i}").as_str()));
    }
    let go = act(NewAct::Make);
    let label = if st.silent.is_empty() { "azworkspace-newsite-make" } else { "azworkspace-newsite-make-anyway" };
    let go = if st.making {
        idle_button(app, "azworkspace-newsite-make", "workspace-newsite-make", go, "azworkspace-busy")
    } else if proxies.is_empty() {
        idle_button(app, "azworkspace-newsite-make", "workspace-newsite-make", go, "azworkspace-file-no-servers")
    } else {
        primary(app, label, "workspace-newsite-make", go)
    };
    let close = if st.making { "azworkspace-close" } else { "azworkspace-cancel" };
    rows.push(controls(vec![button(app, close, "workspace-sheet-close", act(NewAct::Close)), go]));
    rows
}

/// The database of the new site: one of the list that no other site has, or another one.
fn database(st: &NewUi, model: &Workspace, app: &RefAny) -> Vec<Dom> {
    let picked = st.data.clone().unwrap_or(Pick::New);
    let mut all = Vec::new();
    for (i, database) in model.free_databases(&st.address).enumerate() {
        let pick = Pick::Known(database.id.clone());
        all.push(chip(app, &database.name, &format!("workspace-newsite-data-{i}"), act(NewAct::Data(pick.clone())), picked == pick));
    }
    let mut rows = vec![heading(&t("azworkspace-newsite-data"))];
    if !all.is_empty() {
        all.push(chip(app, &t("azworkspace-newsite-data-new"), "workspace-newsite-data-new", act(NewAct::Data(Pick::New)), picked == Pick::New));
        rows.push(chips(all));
    }
    if picked == Pick::New {
        rows.push(text(app, NewField::DbAddress, &st.db_address, "azworkspace-databases-address", "azworkspace-newsite-data-address-ph", "workspace-newsite-db-address"));
    }
    let password = st.db_password.as_ref().map_or("", azworkspace_core::stalwart_plan::Secret::expose);
    rows.push(secret_field(app, Field::NewSite(NewField::DbPassword), password, "azworkspace-newsite-data-password", "azworkspace-newsite-data-password-ph", "workspace-newsite-db-password", FIELD));
    rows
}

/// The site is there. Its password is on this sheet and nowhere else.
fn made(st: &NewUi, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let close = button(app, "azworkspace-close", "workspace-sheet-close", act(NewAct::Close));
    let Some(made) = &st.made else {
        rows.push(controls(vec![close]));
        return rows;
    };
    let host = [("host", Arg::from(made.host.as_str()))];
    let (end, words) = match &made.what {
        Ordered::Site(end, _) => (*end, end.setup_words()),
        Ordered::Password(end) => (*end, end.password_words()),
    };
    let level = match end {
        OrderEnd::Done => Level::Ok,
        OrderEnd::WasThere | OrderEnd::Runs | OrderEnd::Waits(_) | OrderEnd::NoAnswer | OrderEnd::NotKnown => Level::Warn,
    };
    rows.push(row(dot(level), &t_args(words, &host)).with_id("workspace-newsite-result"));
    let mut connect = None;
    let leads = match &made.what {
        Ordered::Site(end, domain) => {
            match domain {
                DomainLook::Here | DomainLook::NotLooked => {}
                DomainLook::NoCertificate => rows.push(row(dot(Level::Warn), &t_args("azworkspace-newsite-no-certificate", &host)).with_id("workspace-newsite-domain")),
                DomainLook::NotFound => rows.push(row(dot(Level::Warn), &t_args("azworkspace-newsite-waits-domain", &host)).with_id("workspace-newsite-domain")),
                DomainLook::Elsewhere(found) => rows.push(row(dot(Level::Warn), &t_args("azworkspace-newsite-domain-elsewhere", &[("host", Arg::from(made.host.as_str())), ("found", Arg::from(found.join(", ").as_str()))])).with_id("workspace-newsite-domain")),
            }
            let is_reached = match domain {
                DomainLook::Here | DomainLook::Elsewhere(_) | DomainLook::NotLooked => true,
                DomainLook::NotFound | DomainLook::NoCertificate => false,
            };
            let is_connected = match domain {
                DomainLook::Here | DomainLook::NotLooked => true,
                DomainLook::Elsewhere(_) | DomainLook::NotFound | DomainLook::NoCertificate => false,
            };
            connect = made.page.clone().filter(|_| !is_connected);
            end.is_open() && is_reached
        }
        Ordered::Password(_) => true,
    };
    let open = Act::OpenUrl(made.admin_url.clone());
    let mut last = vec![close];
    if let Some(page) = connect {
        let label = match st.password {
            Password::Asked => "azworkspace-newsite-connect-without",
            Password::OnTheSheet | Password::Copying | Password::Copied => "azworkspace-pageconnect-button",
        };
        last.push(button(app, label, "workspace-newsite-connect", act(NewAct::Connect(page))));
    }
    let Some(password) = &made.password else {
        if leads {
            last.push(primary(app, "azworkspace-newsite-open-admin", "workspace-newsite-open-admin", open));
        }
        rows.push(controls(last));
        return rows;
    };
    let fact = |label: &str, value: Dom| pieces::flex_row("gap: 10px; align-items: baseline; min-width: 0px;", vec![pieces::block("width: 90px; flex-shrink: 0; font-size: 12px; opacity: 0.75;", pieces::text(t(label))), value]);
    rows.push(fact("azworkspace-newsite-admin", code(&made.admin).with_id("workspace-newsite-made-admin")));
    rows.push(fact("azworkspace-newsite-password", code(password.expose()).with_id("workspace-newsite-made-password")));
    rows.push(match st.password {
        Password::Asked => row(dot(Level::Warn), &t("azworkspace-newsite-password-not-copied")).with_id("workspace-newsite-not-copied"),
        Password::OnTheSheet | Password::Copying | Password::Copied => muted(&t("azworkspace-newsite-password-once")),
    });
    if leads {
        last.push(button(app, "azworkspace-newsite-open-admin", "workspace-newsite-open-admin", open));
    }
    last.push(primary(app, "azworkspace-password-copy", "workspace-newsite-copy", act(NewAct::Copy)));
    rows.push(controls(last));
    rows
}

fn ask_password(st: &NewUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let admin = model.page(page).and_then(|page| page.app.as_ref()).map_or("", |app| app.admin.as_str());
    let mut rows = vec![heading(&page_name(model, page)), plain(&t_args("azworkspace-newsite-password-ask", &[("admin", Arg::from(admin))]))];
    rows.extend(said_words(f.notice));
    let go = act(NewAct::NewPassword(page.to_string()));
    let go = if st.making { idle_button(app, "azworkspace-newsite-password-go", "workspace-newsite-password-go", go, "azworkspace-busy") } else { primary(app, "azworkspace-newsite-password-go", "workspace-newsite-password-go", go) };
    rows.push(controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(NewAct::Close)), go]));
    rows
}

/// The part of the card of a page whose admin this program knows.
pub(crate) fn part(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page) -> Vec<Dom> {
    let Some(known) = page.app.as_ref().filter(|_| !page.address.is_empty()) else { return Vec::new() };
    let url = format!("https://{}{}", page.address, known.kind.admin_path());
    vec![controls(vec![
        button(app, "azworkspace-newsite-open-admin", "workspace-page-open-admin", Act::OpenUrl(url)),
        gbutton(app, "azworkspace-newsite-password-new", "workspace-page-new-password", act(NewAct::AskPassword(page.id.clone())), f.may_manage_servers(model), "azworkspace-pages-not-allowed"),
    ])]
}

#[cfg(test)]
#[path = "ws_newsite_ui_test.rs"]
mod ws_newsite_ui_test;
