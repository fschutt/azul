//! The sheet that lies over the page: the lines of the Advanced page as a text to copy, the page of
//! the provider that adds the lines, and (with the server pages) the form of a server, the key of a
//! server to confirm, the pasted key, a mailbox password shown once.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. The
//! content is built once here and the frame puts it where the form wants it.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    advanced::Dot,
    domain_connect::{site_of, PageSite},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Act,
    ws_commands::{again, page_bar},
    ws_frame,
    ws_group_sheets::{said, SAID},
    ws_groups::GroupSheet,
    ws_look::{button, code, code_block, controls, heading, muted, plain, primary},
    ws_networks::NetworkSheet,
    ws_pages::PageSheet,
    ws_runners::RunnerSheet,
    ws_vm_picker::VmSheet,
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// The title (a key) and the content of the open sheet, if one is open. The question who somebody is comes before it.
fn content(ws: &Ws, app: &RefAny) -> Option<(&'static str, Dom)> {
    if let Some(field) = ws.password_field().filter(|_| ws.sheet != Sheet::ForgetAccount) {
        return Some(crate::ws_person_ui::sheet(ws, app, field));
    }
    match &ws.sheet {
        Sheet::None => None,
        // the first setup and the flow show the key of the server on their page
        Sheet::HostKey { .. } if ws.onboarding_open || crate::ws_vm_page::asks_code(ws) => None,
        Sheet::Question(act) => Some(crate::ws_question::sheet(ws, app, act)),
        Sheet::Text { title, text, name } => Some((*title, text_sheet(ws, app, title, text, name))),
        Sheet::Connect { domain, url } => Some(("azworkspace-connect-title", connect_sheet(ws, app, domain, url))),
        Sheet::Check { domain } => Some(("azworkspace-adv-check-title", check_sheet(ws, app, domain))),
        Sheet::ChangeServer { .. } | Sheet::HostKey { .. } | Sheet::Key | Sheet::Password { .. } => crate::ws_servers::sheet(ws, app),
        Sheet::NewPassword(ask) => Some(crate::ws_password::sheet(app, ask)),
        Sheet::Groups(sheet) => Some(crate::ws_group_sheets::sheet(ws, app, sheet)),
        Sheet::Runners(sheet) => Some(crate::ws_host_runners::sheet(ws, app, sheet)),
        Sheet::Pages(sheet) => Some(crate::ws_host_pages::sheet(ws, app, sheet)),
        Sheet::Mail(sheet) => Some(crate::ws_mail_work::sheet(ws, app, sheet)),
        Sheet::Vm(sheet) => Some(crate::ws_vm_sheets::sheet(ws, app, sheet)),
        Sheet::Drive(sheet) => Some(crate::ws_drive_ui::sheet(ws, app, *sheet)),
        Sheet::Upgrade(sheet) => Some(crate::ws_upgrade_sheets::sheet(ws, app, sheet)),
        Sheet::Move(sheet) => Some(crate::ws_move_dns_sheets::sheet(ws, app, sheet)),
        Sheet::Buy(sheet) => Some(crate::ws_buy_sheets::sheet(ws, app, sheet)),
        Sheet::Secrets(sheet) => Some(crate::ws_secret_sheets::sheet(ws, app, sheet)),
        Sheet::Ssh(sheet) => Some(crate::ws_sshkeys_ui::sheet(ws, app, sheet)),
        Sheet::Programs(_) => Some(crate::ws_host_programs::sheet(ws, app)),
        Sheet::Networks(sheet) => Some(crate::ws_host_networks::sheet(ws, app, sheet)),
        Sheet::Databases(sheet) => Some(crate::ws_host_databases::sheet(ws, app, sheet)),
        Sheet::Deploy(sheet) => Some(crate::ws_host_deploy::sheet(ws, app, sheet)),
        Sheet::SiteKeys(sheet) => Some(crate::ws_host_site::sheet(ws, app, *sheet)),
        Sheet::NewSite(sheet) => Some(crate::ws_host_newsite::sheet(ws, app, sheet)),
        Sheet::File(_) => Some(crate::ws_host_openfile::sheet(ws, app)),
        Sheet::Fleet(sheet) => Some(crate::ws_host_fleet::sheet(ws, app, sheet)),
        Sheet::Mesh(sheet) => Some(crate::ws_host_mesh::sheet(ws, app, sheet)),
        Sheet::PageConnect(sheet) => Some(crate::ws_host_connect::sheet(ws, app, sheet)),
        Sheet::Zone(sheet) => Some(crate::ws_host_zone::sheet(ws, app, sheet)),
        Sheet::Requests(_) => Some(crate::ws_host_requests::sheet(ws, app)),
        Sheet::Recovery => Some(crate::ws_recovery::sheet(ws, app)),
        Sheet::ForgetAccount => Some(crate::ws_accounts::sheet(ws, app)),
        Sheet::OldKeys => Some(crate::ws_old_keys::sheet(ws, app)),
        Sheet::Team(sheet) => Some(crate::ws_team_ui::sheet(ws, app, *sheet)),
        Sheet::Rule => Some(crate::ws_rule_editor::sheet(ws, app)),
    }
}

/// A text of the lines to copy: what became of the copy, and the text for a look.
fn text_sheet(ws: &Ws, app: &RefAny, title: &str, text: &str, name: &str) -> Dom {
    let zone = title == "azworkspace-adv-sheet-zone";
    let copy = if zone { Act::CopyZone(name.to_string()) } else { Act::CopyAll(name.to_string()) };
    let list = Commands::of("workspace-sheet", name)
        .main(Command::new("workspace-sheet-copy", "azworkspace-adv-copy-again", "content_copy", copy))
        .with_some(zone.then(|| Command::new("workspace-sheet-save", "azworkspace-adv-save", "save", Act::SaveZone(name.to_string()))))
        .with(again("workspace-sheet-check", "azworkspace-adv-check", Act::CheckLines(name.to_string())));
    let row = vec![page_bar(app, &list), button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)];
    let mut children = vec![heading(&t(title))];
    children.extend(ws.copy_answer.map(|answer| muted(&t(azul_appkit::copying::trouble(answer).unwrap_or("azworkspace-adv-copied")))));
    children.extend([code_block("workspace-sheet-text", text), controls(row)]);
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children)
}

/// "Check now" on a phone: whom is asked, what each server said, and the rows that are not green.
fn check_sheet(ws: &Ws, app: &RefAny, domain: &str) -> Dom {
    let view = ws.domain_view_of(domain);
    let mut children = vec![heading(&t("azworkspace-adv-check-title"))];
    children.push(controls(vec![muted(&t("azworkspace-adv-ask")), crate::ws_domains::ask_choice(app, domain, view.map(|v| v.ask))]));
    if let Some(adv) = view.and_then(|v| v.adv.as_ref()) {
        for server in &adv.servers {
            let line = if server.answered {
                t_args(
                    "azworkspace-adv-server-found",
                    &[("server", Arg::from(server.host.as_str())), ("found", Arg::from(server.found)), ("total", Arg::from(server.total))],
                )
            } else {
                t_args("azworkspace-adv-silent", &[("server", Arg::from(server.host.as_str()))])
            };
            children.push(plain(&line));
        }
        if let Some(problem) = &adv.problem {
            children.push(muted(&crate::ws_look::say(problem)));
        }
        let waiting: Vec<_> = adv.rows.iter().filter(|r| r.dot != Dot::Green).collect();
        if !waiting.is_empty() {
            children.push(heading(&t("azworkspace-adv-not-green")));
            for row in waiting {
                children.push(plain(&format!("{}  {}", row.name, crate::ws_look::say(&row.state))));
            }
        }
    } else if ws.running > 0 {
        children.push(muted(&t("azworkspace-busy-names")));
    }
    children.push(controls(vec![
        primary(app, "azworkspace-adv-check-again", "workspace-sheet-check", Act::CheckLines(domain.to_string())),
        button(app, "azworkspace-adv-back-to-lines", "workspace-sheet-close", Act::CloseSheet),
    ]));
    pieces::column("gap: 8px; padding: 4px 4px 12px 4px; min-width: 0px;", children)
}

/// The provider's page that adds the lines. A sample run does not load a page: it shows the link. The page of a company that this program does not
/// know opens in the browser only, where its address stands above it.
fn connect_sheet(ws: &Ws, app: &RefAny, domain: &str, url: &str) -> Dom {
    let site = site_of(url);
    let check = ("azworkspace-connect-done", "workspace-connect-done", Act::ConnectDone(domain.to_string()));
    let browser = ("azworkspace-connect-browser", "workspace-connect-browser", Act::OpenUrl(url.to_string()));
    let (first, second) = match &site {
        PageSite::Known(_) => (check, browser),
        PageSite::Other(_) => (browser, check),
    };
    let provider = ws
        .domain_view_of(domain)
        .and_then(|v| v.discovery.as_ref())
        .and_then(|d| d.provider_name())
        .unwrap_or_default();
    let page = if let PageSite::Other(host) = &site {
        plain(&t_args("azworkspace-connect-elsewhere", &[("host", Arg::from(host.as_str()))])).with_id(s("workspace-connect-elsewhere"))
    } else if ws.services.sample_dns.is_some() {
        pieces::column("padding: 10px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 6px;", vec![code(url)]).with_id(s("workspace-connect-page"))
    } else {
        Dom::create_webview(s(url)).with_css(if ws.phone { "width: 100%; height: 420px;" } else { "width: 100%; height: 440px;" }).with_id(s("workspace-connect-page"))
    };
    pieces::column(
        "gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;",
        vec![
            heading(&crate::ws_look::say(&azworkspace_core::words::Words::new("azworkspace-connect-title").arg("provider", provider))),
            page,
            controls(vec![
                primary(app, first.0, first.1, first.2),
                button(app, second.0, second.1, second.2),
                button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet),
            ]),
        ],
    )
}

/// Whether a sheet lies over the page. What there is to tell stands in it then, and not in the window behind it too.
pub(crate) fn is_open(ws: &Ws) -> bool {
    match &ws.sheet {
        _ if ws.password_field().is_some() => true,
        Sheet::None => false,
        Sheet::HostKey { .. } => !ws.onboarding_open && !crate::ws_vm_page::asks_code(ws),
        _ => true,
    }
}

/// What a tap beside the sheet of a phone does. The page behind the sheet gets no tap while a sheet is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    /// The sheet shows something, or asks before something is done: it closes, as with "Close" or "Cancel".
    Closes,
    /// Something is typed there, is shown once, or runs: only its buttons and its grip close it. Example: the new password of a mailbox.
    Stays,
}

pub(crate) fn beside(ws: &Ws) -> Beside {
    if ws.password_field().is_some() {
        return Beside::Stays;
    }
    match &ws.sheet {
        Sheet::None | Sheet::Text { .. } | Sheet::Check { .. } | Sheet::Question(_) => Beside::Closes,
        Sheet::Groups(sheet) => match sheet {
            GroupSheet::Detail { .. } | GroupSheet::Person { .. } | GroupSheet::Rules { edit: false, .. } | GroupSheet::Delete { .. } | GroupSheet::Log => Beside::Closes,
            GroupSheet::Add { .. } | GroupSheet::New { .. } | GroupSheet::Move { .. } | GroupSheet::Rules { edit: true, .. } | GroupSheet::Offboard { .. } | GroupSheet::HandOver | GroupSheet::Import => Beside::Stays,
            GroupSheet::Access { .. } | GroupSheet::Change | GroupSheet::Owner { .. } | GroupSheet::Lost { .. } | GroupSheet::Places { .. } => Beside::Stays,
        },
        Sheet::Pages(sheet) => match sheet {
            PageSheet::Page { .. } | PageSheet::Versions { .. } | PageSheet::Remove { .. } => Beside::Closes,
            PageSheet::Add | PageSheet::AddFor { .. } | PageSheet::Rename { .. } | PageSheet::Address { .. } | PageSheet::Link { .. } => Beside::Stays,
        },
        Sheet::Networks(sheet) => match sheet {
            NetworkSheet::Network { .. } | NetworkSheet::RemoveServer { .. } => Beside::Closes,
            NetworkSheet::New { .. } | NetworkSheet::AddServer { .. } => Beside::Stays,
        },
        Sheet::Runners(sheet) => match sheet {
            RunnerSheet::Runner { .. } | RunnerSheet::RemoveSecret { .. } => Beside::Closes,
            RunnerSheet::Secret { .. } => Beside::Stays,
        },
        Sheet::Vm(sheet) => match sheet {
            VmSheet::Light { .. } => Beside::Closes,
            VmSheet::End { .. } => Beside::Stays,
        },
        Sheet::ChangeServer { .. } | Sheet::HostKey { .. } | Sheet::Key | Sheet::Connect { .. } | Sheet::NewPassword(_) | Sheet::Recovery | Sheet::ForgetAccount | Sheet::OldKeys | Sheet::Team(_) | Sheet::Password { .. } => Beside::Stays,
        Sheet::Mail(_) | Sheet::Drive(_) | Sheet::Upgrade(_) | Sheet::Move(_) | Sheet::Buy(_) | Sheet::Secrets(_) | Sheet::Ssh(_) | Sheet::Programs(_) | Sheet::Databases(_) => Beside::Stays,
        Sheet::Deploy(_) | Sheet::SiteKeys(_) | Sheet::NewSite(_) | Sheet::File(_) | Sheet::Fleet(_) | Sheet::Mesh(_) | Sheet::PageConnect(_) | Sheet::Zone(_) | Sheet::Requests(_) | Sheet::Rule => Beside::Stays,
    }
}

/// The content with the last thing to tell: most sheets say it at a place of their own, the others get it on top. What opens when the sheet
/// is closed stands at its end.
fn told(ws: &Ws, body: Dom) -> Dom {
    let on_top = said(ws).filter(|_| !crate::has_id(&body, SAID)).map(|words| pieces::block("padding: 4px 4px 0px 4px;", words));
    let next = crate::ws_waiting::line(ws).map(|line| pieces::block("padding: 0px 4px 8px 4px;", line));
    if on_top.is_none() && next.is_none() {
        return body;
    }
    pieces::column("gap: 6px; min-width: 0px;", on_top.into_iter().chain([body]).chain(next).collect())
}

/// The sheet as a dialog, on a desktop.
pub(crate) fn desktop(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let (title, body) = content(ws, app)?;
    let body = told(ws, body);
    let body = pieces::column("min-width: 420px; max-width: 640px;", vec![body]);
    Some(ws_frame::dialog(&t(title), body, app))
}

/// The sheet as a bottom sheet, on a phone.
pub(crate) fn phone(ws: &Ws, app: &RefAny, info: &LayoutCallbackInfo) -> Option<Dom> {
    let (_, body) = content(ws, app)?;
    Some(ws_frame::bottom_sheet(told(ws, body), app, info))
}
