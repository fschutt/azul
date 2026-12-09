//! AzWorkspace's generic management shell: left navigation (`Home`, `Apps`, `Mail`, `Pages`,
//! `Runners`, `People`, `Storage`) and the `Home` overview tab (`azws_desk_home_v1.svg`).
//!
//! No hard-coded storage sizes and no fake company fixtures in normal runs.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    look::{self, CategoryItem},
    pieces,
};

use crate::{
    admin_model::MailSubStep,
    apps,
    jobs::{self, Job},
    mail_ui, pages_ui, people_ui, runners_ui, settings,
    stalwart_ssh::HealthTone,
    storage_ui, Manager, Screen,
};

pub(crate) struct NavPick {
    pub(crate) app: RefAny,
    pub(crate) screen: Screen,
}

pub(crate) struct MailStepJump {
    pub(crate) app: RefAny,
    pub(crate) step: MailSubStep,
}

pub(crate) struct RowIndexAction {
    pub(crate) app: RefAny,
    pub(crate) index: usize,
}

pub(crate) fn s(text: &str) -> AzString {
    AzString::from(text)
}

pub(crate) fn save_admin(m: &mut Manager) {
    if !m.sample_mode {
        if let Err(why) = m.admin.save(&m.places.azlin_dir) {
            m.notice = why;
        }
    }
}

pub(crate) fn pill(text: String, tone: &'static str) -> Dom {
    let palette = match tone {
        "ok" => "background: rgba(57, 106, 78, 0.16); color: system:text; border: 1px solid rgba(57, 106, 78, 0.45);",
        "warn" => "background: rgba(180, 120, 32, 0.18); color: system:text; border: 1px solid rgba(180, 120, 32, 0.50);",
        "err" => "background: rgba(164, 46, 46, 0.18); color: system:text; border: 1px solid rgba(164, 46, 46, 0.50);",
        _ => "background: rgba(127, 127, 127, 0.14); color: system:secondary-text; border: 1px solid rgba(127, 127, 127, 0.32);",
    };
    pieces::block(
        &format!(
            "display: inline-flex; padding: 2px 8px; border-radius: 3px; font-size: 11px; \
             font-weight: bold; flex-shrink: 0; {palette}"
        ),
        pieces::text(text),
    )
}

pub(crate) fn health_pill(tone: HealthTone, text: String) -> Dom {
    let kind = match tone {
        HealthTone::Green => "ok",
        HealthTone::Yellow => "warn",
        HealthTone::Red => "err",
        HealthTone::Unknown => "muted",
    };
    pill(text, kind)
}

pub(crate) fn col_cell(width: &str, child: Dom) -> Dom {
    pieces::block(
        &format!("width: {width}; flex-shrink: 0; padding: 0px 6px; min-width: 0px; overflow: hidden;"),
        child,
    )
}

pub(crate) fn subline(text: String) -> Dom {
    pieces::block(
        "font-size: 11px; color: system:secondary-text; overflow-wrap: anywhere;",
        pieces::text(text),
    )
}

pub(crate) fn table_header(first_key: &str, cols: &[(&str, &str)]) -> Dom {
    let mut children = vec![pieces::block(
        "flex-grow: 1; min-width: 120px; padding: 0px 6px;",
        pieces::text(t(first_key)),
    )];
    for (key, width) in cols {
        children.push(col_cell(width, pieces::text(t(key))));
    }
    pieces::flex_row(
        "font-weight: bold; font-size: 12px; padding: 6px 0px; \
         border-bottom: 1px solid rgba(127, 127, 127, 0.4);",
        children,
    )
}

pub(crate) fn notice_bar(m: &Manager) -> Option<Dom> {
    if m.notice.is_empty() {
        None
    } else {
        Some(
            pieces::block(
                "margin-top: 10px; padding: 8px 10px; border-radius: 3px; \
                 background: rgba(57, 106, 78, 0.10); border: 1px solid rgba(57, 106, 78, 0.32); \
                 font-size: 12px; overflow-wrap: anywhere;",
                pieces::text(m.notice.clone()),
            )
            .with_id(s("workspace-admin-notice")),
        )
    }
}

const NAV_SCREENS: [Screen; 7] = [
    Screen::Home,
    Screen::Apps,
    Screen::Mail,
    Screen::Pages,
    Screen::Runners,
    Screen::People,
    Screen::Storage,
];

fn nav_index(screen: Screen) -> usize {
    match screen {
        Screen::Home | Screen::Wizard => 0,
        Screen::Apps | Screen::Settings => 1,
        Screen::Mail => 2,
        Screen::Pages => 3,
        Screen::Runners => 4,
        Screen::People => 5,
        Screen::Storage => 6,
    }
}

pub(crate) fn shell(m: &Manager, app: &RefAny) -> Dom {
    let items = [
        CategoryItem {
            name: "azworkspace-nav-home",
            id: "workspace-nav-home".to_string(),
            rule_before: false,
        },
        CategoryItem {
            name: "azworkspace-nav-apps",
            id: "workspace-nav-apps".to_string(),
            rule_before: false,
        },
        CategoryItem {
            name: "azworkspace-nav-mail",
            id: "workspace-nav-mail".to_string(),
            rule_before: true,
        },
        CategoryItem {
            name: "azworkspace-nav-pages",
            id: "workspace-nav-pages".to_string(),
            rule_before: false,
        },
        CategoryItem {
            name: "azworkspace-nav-runners",
            id: "workspace-nav-runners".to_string(),
            rule_before: false,
        },
        CategoryItem {
            name: "azworkspace-nav-people",
            id: "workspace-nav-people".to_string(),
            rule_before: true,
        },
        CategoryItem {
            name: "azworkspace-nav-storage",
            id: "workspace-nav-storage".to_string(),
            rule_before: false,
        },
    ];
    let sidebar = look::category_list(
        "workspace-nav",
        &items,
        nav_index(m.screen),
        &|idx| {
            RefAny::new(NavPick {
                app: app.clone(),
                screen: NAV_SCREENS[idx],
            })
        },
        on_nav_pick,
    );

    let right_pane = match m.screen {
        Screen::Apps => Dom::create_div()
            .with_id(s("workspace-pane-apps"))
            .with_css(
                "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; \
                 min-height: 0px; margin-left: 8px; background: system:control-background; \
                 border: 1px solid system:separator;",
            )
            .with_child(apps::screen(m, app)),
        Screen::Settings => Dom::create_div()
            .with_id(s("workspace-pane-settings"))
            .with_css(
                "display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; \
                 min-height: 0px; margin-left: 8px; background: system:control-background; \
                 border: 1px solid system:separator;",
            )
            .with_child(settings::screen(m, app)),
        Screen::Home | Screen::Wizard => home_screen(m, app),
        Screen::Mail => mail_ui::screen(m, app),
        Screen::Pages => pages_ui::screen(m, app),
        Screen::Runners => runners_ui::screen(m, app),
        Screen::People => people_ui::screen(m, app),
        Screen::Storage => storage_ui::screen(m, app),
    };

    pieces::column(
        "flex-grow: 1; min-height: 0px; min-width: 0px; background: system:window-background;",
        vec![Dom::create_div()
            .with_css(format!(
                "display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; \
                 min-width: 0px; padding: 10px; {} {{ flex-direction: column; }}",
                look::NARROW
            ))
            .with_child(sidebar)
            .with_child(right_pane)],
    )
    .with_id(s("workspace-console"))
}

pub(crate) extern "C" fn on_nav_pick(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, screen)) = data
        .downcast_ref::<NavPick>()
        .map(|p| (p.app.clone(), p.screen))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.screen == screen {
        return Update::DoNothing;
    }
    m.screen = screen;
    m.notice.clear();
    println!("AZWORKSPACE_SCREEN {}", screen.name());
    Update::RefreshDom
}

fn setup_card(
    title: String,
    detail: String,
    badge: Dom,
    button_label: String,
    id: &str,
    target: Screen,
    app: &RefAny,
) -> Dom {
    let jump = Button::create(s(&button_label))
        .with_on_click(
            RefAny::new(NavPick {
                app: app.clone(),
                screen: target,
            }),
            on_jump_btn as ButtonOnClickCallbackType,
        )
        .dom()
        .with_id(s(id));
    pieces::column(
        "flex-grow: 1; flex-basis: 220px; gap: 6px; padding: 12px; border-radius: 4px; \
         border: 1px solid system:separator; background: system:window-background;",
        vec![
            pieces::flex_row(
                "gap: 8px;",
                vec![
                    pieces::block("font-weight: bold; flex-grow: 1;", pieces::text(title)),
                    badge,
                ],
            ),
            subline(detail),
            pieces::flex_row("padding-top: 4px;", vec![jump]),
        ],
    )
}

extern "C" fn on_jump_btn(data: RefAny, info: CallbackInfo) -> Update {
    on_nav_pick(data, info)
}

fn home_screen(m: &Manager, app: &RefAny) -> Dom {
    let mail_configured = m.admin.mail.installed.is_some();
    let (dns_found, dns_total) = m.admin.mail.dns_counts();

    let banner = if mail_configured {
        let host = m
            .admin
            .mail
            .installed
            .as_ref()
            .map_or(m.admin.mail.ssh_host.as_str(), |i| i.mail_hostname.as_str());
        pieces::flex_row(
            "gap: 12px; padding: 14px; border-radius: 4px; border: 1px solid system:separator; \
             background: system:window-background; flex-wrap: wrap;",
            vec![
                Dom::create_icon(s("check_circle")).with_css("font-size: 28px; color: system:accent;"),
                pieces::column(
                    "flex-grow: 1; min-width: 180px;",
                    vec![
                        pieces::block(
                            "font-size: 16px; font-weight: bold;",
                            pieces::text(t("azworkspace-home-mail-works")),
                        ),
                        subline(t_args(
                            "azworkspace-home-mail-host-up",
                            &[("host", Arg::from(host))],
                        )),
                    ],
                ),
                Button::create(s(&t("azworkspace-home-check-now")))
                    .with_icon(s("refresh"))
                    .with_on_click(app.clone(), on_home_check_health)
                    .dom()
                    .with_id(s("workspace-home-check-now")),
            ],
        )
    } else {
        pieces::flex_row(
            "gap: 12px; padding: 14px; border-radius: 4px; border: 1px solid system:separator; \
             background: system:window-background; flex-wrap: wrap;",
            vec![
                Dom::create_icon(s("mail")).with_css("font-size: 28px; color: system:accent;"),
                pieces::column(
                    "flex-grow: 1; min-width: 180px;",
                    vec![
                        pieces::block(
                            "font-size: 16px; font-weight: bold;",
                            pieces::text(t("azworkspace-home-setup-title")),
                        ),
                        subline(t("azworkspace-home-setup-sub")),
                    ],
                ),
                Button::create(s(&t("azworkspace-home-setup-btn")))
                    .with_button_type(ButtonType::Primary)
                    .with_on_click(
                        RefAny::new(NavPick {
                            app: app.clone(),
                            screen: Screen::Mail,
                        }),
                        on_jump_btn as ButtonOnClickCallbackType,
                    )
                    .dom()
                    .with_id(s("workspace-home-start-mail")),
            ],
        )
    };

    let storage_detail = match &m.storage.server {
        Some(srv) => srv.clone(),
        None => t("azworkspace-storage-default-short"),
    };
    let domain_detail = if m.admin.mail.domain.is_empty() {
        t("azworkspace-home-not-set")
    } else if dns_total > 0 {
        format!("{} ({dns_found}/{dns_total} DNS)", m.admin.mail.domain)
    } else {
        m.admin.mail.domain.clone()
    };
    let server_detail = if m.admin.mail.ssh_host.is_empty() {
        t("azworkspace-home-not-set")
    } else {
        m.admin.mail.ssh_host.clone()
    };

    let cards = pieces::flex_row(
        "gap: 10px; flex-wrap: wrap; align-items: stretch;",
        vec![
            setup_card(
                t("azworkspace-nav-storage"),
                storage_detail,
                pill(t("azworkspace-badge-configured"), "ok"),
                t("azworkspace-action-open"),
                "workspace-home-open-storage",
                Screen::Storage,
                app,
            ),
            setup_card(
                t("azworkspace-nav-mail"),
                format!("{domain_detail} · {server_detail}"),
                if mail_configured {
                    pill(t("azworkspace-badge-online"), "ok")
                } else {
                    pill(t("azworkspace-badge-not-set"), "muted")
                },
                t("azworkspace-action-open"),
                "workspace-home-open-mail",
                Screen::Mail,
                app,
            ),
            setup_card(
                t("azworkspace-nav-pages"),
                t_args(
                    "azworkspace-home-pages-count",
                    &[
                        ("pages", Arg::from(m.admin.pages.len())),
                        ("vms", Arg::from(m.admin.pages_vms.len())),
                    ],
                ),
                pill(format!("{}", m.admin.pages.len()), "muted"),
                t("azworkspace-action-open"),
                "workspace-home-open-pages",
                Screen::Pages,
                app,
            ),
            setup_card(
                t("azworkspace-nav-runners"),
                t_args(
                    "azworkspace-home-runners-count",
                    &[("runners", Arg::from(m.admin.runners.len()))],
                ),
                pill(format!("{}", m.admin.runners.len()), "muted"),
                t("azworkspace-action-open"),
                "workspace-home-open-runners",
                Screen::Runners,
                app,
            ),
            setup_card(
                t("azworkspace-nav-people"),
                t_args(
                    "azworkspace-home-people-count",
                    &[("people", Arg::from(m.admin.people.len()))],
                ),
                pill(format!("{}", m.admin.people.len()), "muted"),
                t("azworkspace-action-open"),
                "workspace-home-open-people",
                Screen::People,
                app,
            ),
        ],
    );

    let mut attention_rows = Vec::new();
    for line in m
        .admin
        .mail
        .health_lines
        .iter()
        .filter(|l| matches!(l.tone, HealthTone::Yellow | HealthTone::Red))
    {
        let fix_step = if line.group == "Name" {
            MailSubStep::Dns
        } else {
            MailSubStep::Server
        };
        attention_rows.push(pieces::flex_row(
            "gap: 10px; padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
            vec![
                health_pill(line.tone, line.group.clone()),
                pieces::block(
                    "flex-grow: 1;",
                    pieces::text(format!("{}: {}", line.label, line.detail)),
                ),
                Button::create(s(&t("azworkspace-action-fix")))
                    .with_on_click(
                        RefAny::new(MailStepJump {
                            app: app.clone(),
                            step: fix_step,
                        }),
                        on_fix_jump,
                    )
                    .dom(),
            ],
        ));
    }

    let mut children = vec![
        look::header_line(
            "workspace-home-header",
            "home",
            pieces::text(t("azworkspace-home-intro")),
        ),
        banner,
    ];
    if !attention_rows.is_empty() {
        children.push(look::section(
            "azworkspace-home-attention-band",
            pieces::column("gap: 2px;", attention_rows),
        ));
    }
    children.push(look::section("azworkspace-home-setup-band", cards));
    if let Some(notice) = notice_bar(m) {
        children.push(notice);
    }
    look::options_pane("workspace-home", children)
}

extern "C" fn on_fix_jump(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, step)) = data
        .downcast_ref::<MailStepJump>()
        .map(|j| (j.app.clone(), j.step))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.admin.mail.step = step;
    m.screen = Screen::Mail;
    Update::RefreshDom
}

extern "C" fn on_home_check_health(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    m.busy = true;
    let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
    let records = m.admin.mail.dns_records.clone();
    let ptr_matches = m
        .admin
        .mail
        .host_check
        .as_ref()
        .is_some_and(|h| h.ptr_matches_mail_host);
    let storage_configured = m.storage.server.is_some() || m.storage.team_drive.is_some();
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::CheckServerHealth {
            endpoint,
            records,
            ptr_matches,
            storage_configured,
        },
        fetching,
    );
    Update::RefreshDom
}
