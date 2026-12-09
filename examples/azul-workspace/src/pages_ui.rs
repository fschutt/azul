//! ShareDot Pages & Pages VMs (`briefs/azworkspace_app_2026-12-08.md §7`, `pages-sdt.md §5A`):
//! - Scans `~/.azlin/pages/*.sdt` and lets the user add/bind `.sdt` containers.
//! - Each page picks `Link` (blind share link) or `Proxy` (`AzPageProxy` on Pages VMs), writing
//!   `<azlin_dir>/pages/<host>.page.json` and offering Domain Connect / Copy DNS for its address.
//! - Pages VMs are added and checked over SSH using the workspace's SSH key.

use azul::{
    callbacks::{SegmentedOnChangeCallbackType, TextInputOnFocusLostCallbackType},
    prelude::*,
    widgets::{Button, ButtonType, Segmented, SegmentedState, TextInput, TextInputState},
};
use azul_appkit::{
    l10n::{labels, t, t_args, Arg},
    look, pieces,
};

use crate::{
    admin_model::{ManagedVm, PageRecord, PageServeMode, VmRole},
    console::{col_cell, notice_bar, pill, s, save_admin, subline, table_header, RowIndexAction},
    jobs::{self, Job},
    stalwart_ssh::SshEndpoint,
    Manager,
};

pub(crate) fn screen(m: &Manager, app: &RefAny) -> Dom {
    let file_input = TextInput::create()
        .with_text(s(&m.admin.new_page_file))
        .with_placeholder(s("~/.azlin/pages/site.sdt"))
        .with_accessibility_name(s(&t("azworkspace-pages-file-label")))
        .with_on_focus_lost(app.clone(), on_page_file_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-page-path-input"))
        .with_css("min-width: 210px;");

    let addr_input = TextInput::create()
        .with_text(s(&m.admin.new_page_address))
        .with_placeholder(s("docs.example.org (optional, for Proxy mode)"))
        .with_accessibility_name(s(&t("azworkspace-pages-addr-label")))
        .with_on_focus_lost(app.clone(), on_page_addr_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-page-domain-input"))
        .with_css("min-width: 230px;");

    let add_bar = pieces::flex_row(
        "gap: 8px; flex-wrap: wrap; padding-bottom: 6px;",
        vec![
            file_input,
            addr_input,
            Button::create(s(&t("azworkspace-pages-add-btn")))
                .with_button_type(ButtonType::Primary)
                .with_icon(s("add"))
                .with_on_click(app.clone(), on_add_page)
                .dom()
                .with_id(s("workspace-page-publish")),
            Button::create(s(&t("azworkspace-pages-rescan-btn")))
                .with_icon(s("folder_open"))
                .with_on_click(app.clone(), on_rescan_pages)
                .dom()
                .with_id(s("workspace-pages-rescan")),
        ],
    );

    let mut page_rows = vec![table_header(
        "azworkspace-col-page",
        &[
            ("azworkspace-col-serving-mode", "150px"),
            ("azworkspace-col-binding", "195px"),
            ("azworkspace-col-proxy-vm", "125px"),
            ("azworkspace-column-actions", "145px"),
        ],
    )];

    if m.admin.pages.is_empty() {
        page_rows.push(look::note("azworkspace-pages-empty"));
    }

    for (idx, pg) in m.admin.pages.iter().enumerate() {
        let mode_seg = Segmented::create(labels(&[
            "azworkspace-pages-mode-link",
            "azworkspace-pages-mode-proxy",
        ]))
        .with_selected_index(pg.mode.index())
        .with_on_change(
            RefAny::new(RowIndexAction {
                app: app.clone(),
                index: idx,
            }),
            on_page_mode as SegmentedOnChangeCallbackType,
        )
        .dom()
        .with_id(s(&format!("workspace-page-mode-{idx}")));

        let address_shown = if pg.mode == PageServeMode::Proxy && !pg.public_address.is_empty() {
            pg.public_address.clone()
        } else {
            pg.share_link.clone()
        };
        let vms_shown = if pg.proxy_vms.is_empty() {
            "-".to_string()
        } else {
            pg.proxy_vms.join(", ")
        };
        let status_badge = if pg.paused {
            pill(t("azworkspace-badge-paused"), "warn")
        } else {
            pill(pg.version.clone(), "ok")
        };
        let pause_label = if pg.paused {
            t("azworkspace-action-resume")
        } else {
            t("azworkspace-action-pause")
        };

        page_rows.push(
            pieces::flex_row(
                "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
                vec![
                    pieces::column(
                        "flex-grow: 1; min-width: 120px; padding: 0px 6px;",
                        vec![
                            pieces::flex_row(
                                "gap: 6px;",
                                vec![
                                    pieces::block("font-weight: bold;", pieces::text(pg.name.clone())),
                                    status_badge,
                                ],
                            ),
                            subline(format!("{} · {}", pg.sdt_file, pg.status_text)),
                        ],
                    ),
                    col_cell("150px", mode_seg),
                    col_cell("195px", subline(address_shown)),
                    col_cell("125px", subline(vms_shown)),
                    col_cell(
                        "145px",
                        pieces::flex_row(
                            "gap: 4px; flex-wrap: wrap;",
                            vec![
                                Button::create(s(&pause_label))
                                    .with_on_click(
                                        RefAny::new(RowIndexAction {
                                            app: app.clone(),
                                            index: idx,
                                        }),
                                        on_toggle_page,
                                    )
                                    .dom()
                                    .with_id(s(&format!("workspace-page-toggle-{idx}"))),
                                Button::create(s(&t("azworkspace-action-remove")))
                                    .with_on_click(
                                        RefAny::new(RowIndexAction {
                                            app: app.clone(),
                                            index: idx,
                                        }),
                                        on_remove_page,
                                    )
                                    .dom()
                                    .with_id(s(&format!("workspace-page-remove-{idx}"))),
                            ],
                        ),
                    ),
                ],
            )
            .with_id(s(&format!("workspace-page-row-{idx}"))),
        );
    }

    let vm_input = TextInput::create()
        .with_text(s(&m.admin.new_pages_vm_host))
        .with_placeholder(s("proxy-1.example.org or IPv4"))
        .with_accessibility_name(s(&t("azworkspace-pages-vm-host")))
        .with_on_focus_lost(app.clone(), on_pages_vm_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-pages-vm-input"))
        .with_css("min-width: 220px;");

    let mut vm_rows = vec![table_header(
        "azworkspace-col-proxy-vm",
        &[
            ("azworkspace-col-status", "240px"),
            ("azworkspace-column-actions", "150px"),
        ],
    )];
    for (idx, vm) in m.admin.pages_vms.iter().enumerate() {
        vm_rows.push(pieces::flex_row(
            "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
            vec![
                pieces::column(
                    "flex-grow: 1; padding: 0px 6px;",
                    vec![
                        pieces::block("font-weight: bold;", pieces::text(vm.name.clone())),
                        subline(format!("{}@{}", vm.ssh_user, vm.host)),
                    ],
                ),
                col_cell("240px", subline(vm.status_summary.clone())),
                col_cell(
                    "150px",
                    pieces::flex_row(
                        "gap: 4px;",
                        vec![
                            Button::create(s(&t("azworkspace-action-check-ssh")))
                                .with_on_click(
                                    RefAny::new(RowIndexAction {
                                        app: app.clone(),
                                        index: idx,
                                    }),
                                    on_check_pages_vm,
                                )
                                .dom()
                                .with_id(s(&format!("workspace-pages-vm-check-{idx}"))),
                            Button::create(s(&t("azworkspace-action-remove")))
                                .with_on_click(
                                    RefAny::new(RowIndexAction {
                                        app: app.clone(),
                                        index: idx,
                                    }),
                                    on_remove_pages_vm,
                                )
                                .dom(),
                        ],
                    ),
                ),
            ],
        ));
    }

    let mut children = vec![
        look::header_line(
            "workspace-pages-header",
            "language",
            pieces::text(t("azworkspace-pages-intro")),
        ),
        look::section(
            "azworkspace-pages-list-band",
            pieces::column(
                "gap: 4px;",
                vec![
                    look::note("azworkspace-pages-clear-note"),
                    add_bar,
                    pieces::column("", page_rows).with_id(s("workspace-pages-table")),
                ],
            ),
        ),
        look::section(
            "azworkspace-pages-vms-band",
            pieces::column(
                "gap: 6px;",
                vec![
                    look::note("azworkspace-pages-vms-note"),
                    pieces::flex_row(
                        "gap: 8px; flex-wrap: wrap;",
                        vec![
                            vm_input,
                            Button::create(s(&t("azworkspace-pages-add-vm-btn")))
                                .with_icon(s("dns"))
                                .with_on_click(app.clone(), on_add_pages_vm)
                                .dom()
                                .with_id(s("workspace-pages-vm-add")),
                        ],
                    ),
                    pieces::column("", vm_rows).with_id(s("workspace-pages-vms-table")),
                ],
            ),
        ),
    ];
    if let Some(notice) = notice_bar(m) {
        children.push(notice);
    }
    look::options_pane("workspace-pages", children)
}

extern "C" fn on_page_file_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_page_file = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_page_addr_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_page_address = state.get_text().as_str().trim().to_ascii_lowercase();
    }
    Update::DoNothing
}

extern "C" fn on_rescan_pages(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let dir = m.places.azlin_dir.clone();
    m.admin.discover_local_sdt_files(&dir);
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_add_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let file = m.admin.new_page_file.trim().to_string();
    if file.is_empty() {
        m.notice = t("azworkspace-pages-path-invalid");
        return Update::RefreshDom;
    }
    let addr = m.admin.new_page_address.trim().to_string();
    let stem = file
        .rsplit('/')
        .next()
        .unwrap_or("page")
        .trim_end_matches(".sdt");
    let has_addr = !addr.is_empty();
    let vms: Vec<String> = if has_addr {
        m.admin.pages_vms.iter().map(|v| v.name.clone()).collect()
    } else {
        Vec::new()
    };
    let record = PageRecord {
        name: stem.to_string(),
        sdt_file: file,
        mode: if has_addr {
            PageServeMode::Proxy
        } else {
            PageServeMode::Link
        },
        public_address: addr,
        share_link: format!("share link ...{}", &stem[..stem.len().min(6)]),
        proxy_vms: vms,
        version: "v1".to_string(),
        paused: false,
        status_text: if has_addr {
            "page record written".to_string()
        } else {
            "link active".to_string()
        },
    };
    if !m.sample_mode {
        let _ = m.admin.write_page_binding_file(&m.places.azlin_dir, &record);
    }
    m.admin.pages.push(record);
    m.admin.new_page_file.clear();
    m.admin.new_page_address.clear();
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_page_mode(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let vm_names: Vec<String> = m.admin.pages_vms.iter().map(|v| v.name.clone()).collect();
    let mut switched_to_proxy = false;
    let mut updated_copy = None;
    if let Some(pg) = m.admin.pages.get_mut(idx) {
        pg.mode = PageServeMode::from_index(state.selected_index);
        if pg.mode == PageServeMode::Proxy {
            switched_to_proxy = true;
            if pg.proxy_vms.is_empty() {
                pg.proxy_vms = vm_names;
            }
        }
        updated_copy = Some(pg.clone());
    }
    if let (false, Some(rec)) = (m.sample_mode, updated_copy) {
        let _ = m.admin.write_page_binding_file(&m.places.azlin_dir, &rec);
    }
    if switched_to_proxy {
        m.notice = t("azworkspace-pages-proxy-cleartext-notice");
    }
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_toggle_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if let Some(pg) = m.admin.pages.get_mut(idx) {
        pg.paused = !pg.paused;
    }
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_remove_page(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if idx < m.admin.pages.len() {
        m.admin.pages.remove(idx);
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_pages_vm_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_pages_vm_host = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_add_pages_vm(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let host = m.admin.new_pages_vm_host.trim().to_string();
    if host.is_empty() {
        return Update::DoNothing;
    }
    let n = m.admin.pages_vms.len() + 1;
    let name = format!("proxy-{n}");
    m.admin.pages_vms.push(ManagedVm {
        name: name.clone(),
        host,
        ssh_user: m.admin.mail.ssh_user.clone(),
        ssh_port: 22,
        status_summary: "Added · click Check SSH to verify".to_string(),
        healthy: false,
    });
    m.admin.new_pages_vm_host.clear();
    save_admin(&mut m);
    m.notice = t_args("azworkspace-vm-added", &[("name", Arg::from(name.as_str()))]);
    Update::RefreshDom
}

extern "C" fn on_check_pages_vm(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let app_ref = app.clone();
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let Some(vm) = m.admin.pages_vms.get(idx) else {
        return Update::DoNothing;
    };
    let key_path = m
        .admin
        .mail
        .ssh_key
        .as_ref()
        .map_or_else(String::new, |k| k.private_key_path().to_string());
    let endpoint = SshEndpoint {
        host: vm.host.clone(),
        port: vm.ssh_port,
        user: vm.ssh_user.clone(),
        private_key_path: key_path,
        known_hosts_path: m.places.azlin_dir.join("known_hosts").to_string_lossy().into_owned(),
        pinned_fingerprint: None,
    };
    m.busy = true;
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app_ref,
        Job::CheckManagedVm {
            role: VmRole::PagesProxy,
            index: idx,
            endpoint,
        },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_remove_pages_vm(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if idx < m.admin.pages_vms.len() {
        m.admin.pages_vms.remove(idx);
        save_admin(&mut m);
    }
    Update::RefreshDom
}
