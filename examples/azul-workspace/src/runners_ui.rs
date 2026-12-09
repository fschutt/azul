//! Generic Runner VMs (`azcid`) & per-runner secret visibility scoping (`None`, `Scoped`,
//! `Own & Attested`), detached agent leases, and opt-in confidential WASM burst policy.

use azul::{
    callbacks::{
        SegmentedOnChangeCallbackType, SwitchOnToggleCallbackType, TextInputOnFocusLostCallbackType,
    },
    prelude::*,
    widgets::{
        Button, ButtonType, Segmented, SegmentedState, Switch, SwitchState, TextInput,
        TextInputState,
    },
};
use azul_appkit::{
    l10n::{labels, t},
    look, pieces,
};

use crate::{
    admin_model::{ManagedVm, RunnerNode, RunnerSecretPolicy, SecretScopeBinding, VmRole},
    console::{col_cell, notice_bar, pill, s, save_admin, subline, table_header, RowIndexAction},
    jobs::{self, Job},
    stalwart_ssh::SshEndpoint,
    Manager,
};

pub(crate) fn screen(m: &Manager, app: &RefAny) -> Dom {
    let own_first = Switch::create(m.admin.own_devices_first)
        .with_accessibility_name(s(&t("azworkspace-runners-own-first")))
        .with_on_toggle(app.clone(), on_own_first as SwitchOnToggleCallbackType)
        .dom()
        .with_id(s("workspace-runners-own-first"));

    let agent_leases = Switch::create(m.admin.agent_detached_leases)
        .with_accessibility_name(s(&t("azworkspace-runners-agent-offload")))
        .with_on_toggle(app.clone(), on_agent_leases as SwitchOnToggleCallbackType)
        .dom()
        .with_id(s("workspace-runners-agent-leases"));

    let confidential = Switch::create(m.admin.confidential_wasm_burst)
        .with_accessibility_name(s(&t("azworkspace-runners-confidential")))
        .with_on_toggle(app.clone(), on_confidential as SwitchOnToggleCallbackType)
        .dom()
        .with_id(s("workspace-runners-confidential"));

    let host_input = TextInput::create()
        .with_text(s(&m.admin.new_runner_host))
        .with_placeholder(s("runner-1.example.org or IPv4"))
        .with_accessibility_name(s(&t("azworkspace-runners-host-label")))
        .with_on_focus_lost(app.clone(), on_runner_host_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-runner-host-input"))
        .with_css("min-width: 200px;");

    let label_input = TextInput::create()
        .with_text(s(&m.admin.new_runner_labels))
        .with_placeholder(s("pages-build, linux"))
        .with_accessibility_name(s(&t("azworkspace-runners-labels-label")))
        .with_on_focus_lost(app.clone(), on_runner_labels_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-runner-labels-input"))
        .with_css("min-width: 160px;");

    let mut runner_rows = vec![table_header(
        "azworkspace-col-runner",
        &[
            ("azworkspace-col-secret-policy", "225px"),
            ("azworkspace-col-pipelines", "130px"),
            ("azworkspace-column-actions", "150px"),
        ],
    )];

    if m.admin.runners.is_empty() {
        runner_rows.push(look::note("azworkspace-runners-empty"));
    }

    for (idx, r) in m.admin.runners.iter().enumerate() {
        let secret_seg = Segmented::create(labels(&[
            "azworkspace-secrets-none",
            "azworkspace-secrets-scoped",
            "azworkspace-secrets-attested",
        ]))
        .with_selected_index(r.secret_policy.index())
        .with_on_change(
            RefAny::new(RowIndexAction {
                app: app.clone(),
                index: idx,
            }),
            on_runner_secret as SegmentedOnChangeCallbackType,
        )
        .dom()
        .with_id(s(&format!("workspace-runner-secrets-{idx}")));

        let badge = if !r.enabled {
            pill(t("azworkspace-badge-drained"), "warn")
        } else if r.vm.healthy {
            pill(t("azworkspace-badge-online"), "ok")
        } else {
            pill(t("azworkspace-badge-not-checked"), "muted")
        };

        runner_rows.push(
            pieces::flex_row(
                "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
                vec![
                    pieces::column(
                        "flex-grow: 1; min-width: 120px; padding: 0px 6px;",
                        vec![
                            pieces::flex_row(
                                "gap: 6px;",
                                vec![
                                    pieces::block("font-weight: bold;", pieces::text(r.vm.name.clone())),
                                    badge,
                                ],
                            ),
                            subline(format!("{} · {}", r.vm.host, r.vm.status_summary)),
                        ],
                    ),
                    col_cell("225px", secret_seg),
                    col_cell("130px", subline(r.labels.clone())),
                    col_cell(
                        "150px",
                        pieces::flex_row(
                            "gap: 4px; flex-wrap: wrap;",
                            vec![
                                Button::create(s(&t("azworkspace-action-check-ssh")))
                                    .with_on_click(
                                        RefAny::new(RowIndexAction {
                                            app: app.clone(),
                                            index: idx,
                                        }),
                                        on_check_runner_vm,
                                    )
                                    .dom()
                                    .with_id(s(&format!("workspace-runner-check-{idx}"))),
                                Button::create(s(&t("azworkspace-action-remove")))
                                    .with_on_click(
                                        RefAny::new(RowIndexAction {
                                            app: app.clone(),
                                            index: idx,
                                        }),
                                        on_remove_runner,
                                    )
                                    .dom(),
                            ],
                        ),
                    ),
                ],
            )
            .with_id(s(&format!("workspace-runner-row-{idx}"))),
        );
    }

    let sec_name_input = TextInput::create()
        .with_text(s(&m.admin.new_secret_name))
        .with_placeholder(s("DEPLOY_TOKEN"))
        .with_accessibility_name(s(&t("azworkspace-runners-secret-name")))
        .with_on_focus_lost(app.clone(), on_sec_name_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-secret-name"))
        .with_css("min-width: 180px;");

    let sec_scope_input = TextInput::create()
        .with_text(s(&m.admin.new_secret_scope))
        .with_placeholder(s("pages-build / release"))
        .with_accessibility_name(s(&t("azworkspace-runners-secret-scope")))
        .with_on_focus_lost(app.clone(), on_sec_scope_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-secret-scope"))
        .with_css("min-width: 160px;");

    let mut sec_rows = vec![table_header(
        "azworkspace-col-secret-name",
        &[
            ("azworkspace-col-scope", "140px"),
            ("azworkspace-column-actions", "100px"),
        ],
    )];
    for (idx, sec) in m.admin.secret_scopes.iter().enumerate() {
        sec_rows.push(pieces::flex_row(
            "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
            vec![
                pieces::block(
                    "flex-grow: 1; padding: 0px 6px; font-weight: bold;",
                    pieces::text(sec.name.clone()),
                ),
                col_cell("140px", pieces::text(sec.scope.clone())),
                col_cell(
                    "100px",
                    Button::create(s(&t("azworkspace-action-remove")))
                        .with_on_click(
                            RefAny::new(RowIndexAction {
                                app: app.clone(),
                                index: idx,
                            }),
                            on_remove_secret,
                        )
                        .dom(),
                ),
            ],
        ));
    }

    let mut children = vec![
        look::header_line(
            "workspace-runners-header",
            "memory",
            pieces::text(t("azworkspace-runners-intro")),
        ),
        look::section(
            "azworkspace-runners-policy-band",
            pieces::column(
                "gap: 4px;",
                vec![
                    look::row("azworkspace-runners-own-first", own_first),
                    look::row("azworkspace-runners-agent-offload", agent_leases),
                    look::row("azworkspace-runners-confidential", confidential),
                    look::note("azworkspace-runners-policy-note"),
                ],
            ),
        ),
        look::section(
            "azworkspace-runners-nodes-band",
            pieces::column(
                "gap: 6px;",
                vec![
                    pieces::flex_row(
                        "gap: 8px; flex-wrap: wrap;",
                        vec![
                            host_input,
                            label_input,
                            Button::create(s(&t("azworkspace-runners-add-btn")))
                                .with_button_type(ButtonType::Primary)
                                .with_icon(s("add"))
                                .with_on_click(app.clone(), on_add_runner)
                                .dom()
                                .with_id(s("workspace-runner-add")),
                        ],
                    ),
                    pieces::column("", runner_rows).with_id(s("workspace-runners-table")),
                ],
            ),
        ),
        look::section(
            "azworkspace-runners-secrets-band",
            pieces::column(
                "gap: 6px;",
                vec![
                    look::note("azworkspace-runners-secrets-note"),
                    pieces::flex_row(
                        "gap: 8px; flex-wrap: wrap;",
                        vec![
                            sec_name_input,
                            sec_scope_input,
                            Button::create(s(&t("azworkspace-runners-add-secret")))
                                .with_icon(s("key"))
                                .with_on_click(app.clone(), on_add_secret)
                                .dom()
                                .with_id(s("workspace-secret-add")),
                        ],
                    ),
                    pieces::column("", sec_rows).with_id(s("workspace-secrets-table")),
                ],
            ),
        ),
    ];
    if let Some(notice) = notice_bar(m) {
        children.push(notice);
    }
    look::options_pane("workspace-runners", children)
}

extern "C" fn on_own_first(mut data: RefAny, _info: CallbackInfo, state: SwitchState) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.own_devices_first = state.checked;
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_agent_leases(mut data: RefAny, _info: CallbackInfo, state: SwitchState) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.agent_detached_leases = state.checked;
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_confidential(mut data: RefAny, _info: CallbackInfo, state: SwitchState) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.confidential_wasm_burst = state.checked;
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_runner_host_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_runner_host = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_runner_labels_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_runner_labels = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_add_runner(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let host = m.admin.new_runner_host.trim().to_string();
    if host.is_empty() {
        return Update::DoNothing;
    }
    let n = m.admin.runners.len() + 1;
    let labels_val = if m.admin.new_runner_labels.trim().is_empty() {
        "pages-build".to_string()
    } else {
        m.admin.new_runner_labels.trim().to_string()
    };
    m.admin.runners.push(RunnerNode {
        vm: ManagedVm {
            name: format!("runner-{n}"),
            host,
            ssh_user: m.admin.mail.ssh_user.clone(),
            ssh_port: 22,
            status_summary: "Added · click Check SSH to verify".to_string(),
            healthy: false,
        },
        labels: labels_val,
        secret_policy: RunnerSecretPolicy::None,
        enabled: true,
    });
    m.admin.new_runner_host.clear();
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_runner_secret(
    mut data: RefAny,
    _info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if let Some(r) = m.admin.runners.get_mut(idx) {
        r.secret_policy = RunnerSecretPolicy::from_index(state.selected_index);
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_check_runner_vm(mut data: RefAny, mut info: CallbackInfo) -> Update {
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
    let Some(r) = m.admin.runners.get(idx) else {
        return Update::DoNothing;
    };
    let key_path = m
        .admin
        .mail
        .ssh_key
        .as_ref()
        .map_or_else(String::new, |k| k.private_key_path().to_string());
    let endpoint = SshEndpoint {
        host: r.vm.host.clone(),
        port: r.vm.ssh_port,
        user: r.vm.ssh_user.clone(),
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
            role: VmRole::CiRunner,
            index: idx,
            endpoint,
        },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_remove_runner(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if idx < m.admin.runners.len() {
        m.admin.runners.remove(idx);
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_sec_name_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_secret_name = state.get_text().as_str().trim().to_ascii_uppercase();
    }
    Update::DoNothing
}

extern "C" fn on_sec_scope_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_secret_scope = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_add_secret(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let name = m
        .admin
        .new_secret_name
        .trim()
        .to_ascii_uppercase()
        .replace('-', "_");
    if name.is_empty() {
        return Update::DoNothing;
    }
    let scope = if m.admin.new_secret_scope.trim().is_empty() {
        "default".to_string()
    } else {
        m.admin.new_secret_scope.trim().to_string()
    };
    if !m.admin.secret_scopes.iter().any(|s| s.name == name) {
        m.admin.secret_scopes.push(SecretScopeBinding {
            name,
            scope,
            visibility: RunnerSecretPolicy::Scoped,
        });
    }
    m.admin.new_secret_name.clear();
    m.admin.new_secret_scope.clear();
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_remove_secret(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if idx < m.admin.secret_scopes.len() {
        m.admin.secret_scopes.remove(idx);
        save_admin(&mut m);
    }
    Update::RefreshDom
}
