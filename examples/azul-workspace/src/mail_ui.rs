//! The Mail Server & Domain Connect screen (`briefs/azworkspace_app_2026-12-08.md` §2.2–2.6):
//! 1. Domain: enter domain, probe `_domainconnect` TXT + provider settings.
//! 2. Server & SSH key: connect with a user-provided SSH private key (file path or pasted PEM) OR
//!    generate an Ed25519 SSH keypair locally, confirm TOFU host key fingerprint, run SSH host check.
//! 3. Install: run the 7-step idempotent Stalwart 1.x installer over SSH (with Show details & Undo).
//! 4. DNS records: one-click Domain Connect apply in browser (or Copy-records fallback) + live DNS
//!    verification of A, MX, SPF, DKIM, DMARC, TLS-RPT and `_azlin`.
//! 5. Health: live SSH + DNS health monitor across Services, Machine, Name and Backup.

use azul::{
    callbacks::{
        SegmentedOnChangeCallbackType, TextInputOnFocusLostCallbackType,
        TextInputOnVirtualKeyDownCallbackType,
    },
    dom::{ClipboardContent, VirtualKeyCode},
    option::OptionString,
    prelude::*,
    vec::StyledTextRunVec,
    widgets::{
        Button, ButtonType, OnTextInputReturn, Segmented, SegmentedState, TextInput,
        TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    l10n::{labels, t, t_args, Arg},
    look, pieces,
};

use crate::{
    admin_model::{MailSubStep, SshKeyUiMode},
    console::{
        col_cell, health_pill, notice_bar, pill, s, save_admin, subline, table_header,
        RowIndexAction,
    },
    domain_connect::{DnsCheckState, SERVICE_MAIL_STALWART},
    jobs::{self, Job},
    stalwart_ssh::InstallStepStatus,
    Manager,
};

pub(crate) fn screen(m: &Manager, app: &RefAny) -> Dom {
    let step_bar = Segmented::create(labels(&[
        "azworkspace-mail-step-domain",
        "azworkspace-mail-step-server",
        "azworkspace-mail-step-install",
        "azworkspace-mail-step-dns",
        "azworkspace-mail-step-health",
    ]))
    .with_selected_index(m.admin.mail.step.index())
    .with_on_change(app.clone(), on_step_pick as SegmentedOnChangeCallbackType)
    .dom()
    .with_id(s("workspace-mail-steps"));

    let body = match m.admin.mail.step {
        MailSubStep::Domain => domain_pane(m, app),
        MailSubStep::Server => server_pane(m, app),
        MailSubStep::Install => install_pane(m, app),
        MailSubStep::Dns => dns_pane(m, app),
        MailSubStep::Health => health_pane(m, app),
    };

    let mut children = vec![
        look::header_line(
            "workspace-mail-header",
            "mail",
            pieces::text(t("azworkspace-mail-intro")),
        ),
        pieces::flex_row("padding: 4px 0px 8px 0px;", vec![step_bar]),
        body,
    ];
    if let Some(notice) = notice_bar(m) {
        children.push(notice);
    }
    look::options_pane("workspace-mail", children)
}

extern "C" fn on_step_pick(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.admin.mail.step = MailSubStep::from_index(state.selected_index);
    save_admin(&mut m);
    Update::RefreshDom
}

// ---------------------------------------------------------------------------
// 1. Domain & Domain Connect Discovery
// ---------------------------------------------------------------------------

fn domain_pane(m: &Manager, app: &RefAny) -> Dom {
    let domain_input = TextInput::create()
        .with_text(s(&m.admin.mail.domain))
        .with_placeholder(s("example.org"))
        .with_accessibility_name(s(&t("azworkspace-mail-domain-label")))
        .with_on_virtual_key_down(
            app.clone(),
            on_domain_key as TextInputOnVirtualKeyDownCallbackType,
        )
        .with_on_focus_lost(
            app.clone(),
            on_domain_blur as TextInputOnFocusLostCallbackType,
        )
        .dom()
        .with_id(s("workspace-mail-domain"))
        .with_css("min-width: 240px;");

    let mut check_btn = Button::create(s(&t("azworkspace-mail-discover-btn")))
        .with_button_type(ButtonType::Primary)
        .with_icon(s("travel_explore"))
        .with_on_click(app.clone(), on_discover_domain);
    if m.busy {
        check_btn = check_btn.with_disabled(s(&t("azworkspace-busy")));
    }

    let mut rows = vec![
        look::row("azworkspace-mail-domain-label", domain_input),
        look::note("azworkspace-mail-domain-note"),
        pieces::flex_row(
            "gap: 8px; padding-top: 6px;",
            vec![check_btn.dom().with_id(s("workspace-mail-discover"))],
        ),
    ];

    if let Some(disc) = &m.admin.mail.discovery {
        let provider = disc.provider_display();
        let summary = if disc.template_supported {
            t_args(
                "azworkspace-mail-dc-supported",
                &[("provider", Arg::from(provider.as_str()))],
            )
        } else if disc.domain_connect_host.is_some() {
            t_args(
                "azworkspace-mail-dc-no-template",
                &[("provider", Arg::from(provider.as_str()))],
            )
        } else {
            t_args(
                "azworkspace-mail-dc-manual",
                &[("provider", Arg::from(provider.as_str()))],
            )
        };
        rows.push(
            pieces::flex_row(
                "gap: 8px; padding-top: 10px;",
                vec![
                    pill(
                        provider,
                        if disc.template_supported { "ok" } else { "muted" },
                    ),
                    pieces::text(summary),
                ],
            )
            .with_id(s("workspace-mail-discovery-result")),
        );
    }

    look::section("azworkspace-mail-step-domain", pieces::column("gap: 4px;", rows))
}

extern "C" fn on_domain_key(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.mail.domain = state.get_text().as_str().trim().to_ascii_lowercase();
    }
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            info.stop_propagation();
            start_discover(data, &mut info)
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_domain_blur(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.mail.domain = state.get_text().as_str().trim().to_ascii_lowercase();
        let storage_srv = m.storage.server.clone();
        m.admin.mail.refresh_expected_dns(storage_srv.as_deref());
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_discover_domain(data: RefAny, mut info: CallbackInfo) -> Update {
    start_discover(data, &mut info)
}

fn start_discover(mut data: RefAny, info: &mut CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let domain = m.admin.mail.domain.trim().to_string();
    if domain.is_empty() {
        m.notice = t("azworkspace-mail-domain-empty");
        return Update::RefreshDom;
    }
    let storage_srv = m.storage.server.clone();
    m.admin.mail.refresh_expected_dns(storage_srv.as_deref());
    let records = m.admin.mail.dns_records.clone();
    m.busy = true;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(
        info,
        &app,
        Job::DiscoverDomain {
            domain,
            service_id: SERVICE_MAIL_STALWART.to_string(),
            records,
        },
        fetching,
    );
    Update::RefreshDom
}

// ---------------------------------------------------------------------------
// 2. Server Address, SSH Key (Provided or Generated) & Host Check
// ---------------------------------------------------------------------------

fn server_pane(m: &Manager, app: &RefAny) -> Dom {
    let ml = &m.admin.mail;

    let host_input = TextInput::create()
        .with_text(s(&ml.ssh_host))
        .with_placeholder(s("mail.example.org or 203.0.113.7"))
        .with_accessibility_name(s(&t("azworkspace-ssh-host-label")))
        .with_on_focus_lost(app.clone(), on_ssh_host_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-ssh-host"))
        .with_css("min-width: 240px;");

    let user_input = TextInput::create()
        .with_text(s(&ml.ssh_user))
        .with_placeholder(s("root"))
        .with_accessibility_name(s(&t("azworkspace-ssh-user-label")))
        .with_on_focus_lost(app.clone(), on_ssh_user_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-ssh-user"))
        .with_css("width: 120px;");

    let key_mode = Segmented::create(labels(&[
        "azworkspace-ssh-mode-provided",
        "azworkspace-ssh-mode-generate",
    ]))
    .with_selected_index(ml.key_mode.index())
    .with_on_change(app.clone(), on_key_mode as SegmentedOnChangeCallbackType)
    .dom()
    .with_id(s("workspace-ssh-key-mode"));

    let mut key_controls = vec![look::row("azworkspace-ssh-key-source", key_mode)];

    match ml.key_mode {
        SshKeyUiMode::ProvidedKey => {
            let key_input = TextInput::create()
                .with_text(s(&ml.provided_key_input))
                .with_placeholder(s("~/.ssh/id_ed25519 or paste -----BEGIN OPENSSH PRIVATE KEY-----"))
                .with_accessibility_name(s(&t("azworkspace-ssh-key-path-label")))
                .with_on_focus_lost(
                    app.clone(),
                    on_provided_key_blur as TextInputOnFocusLostCallbackType,
                )
                .dom()
                .with_id(s("workspace-ssh-key-input"))
                .with_css("flex-grow: 1; min-width: 260px;");
            let mut import_btn = Button::create(s(&t("azworkspace-ssh-use-key-btn")))
                .with_icon(s("vpn_key"))
                .with_on_click(app.clone(), on_import_ssh_key);
            if m.busy {
                import_btn = import_btn.with_disabled(s(&t("azworkspace-busy")));
            }
            key_controls.push(look::row(
                "azworkspace-ssh-key-path-label",
                pieces::flex_row(
                    "gap: 8px; flex-wrap: wrap;",
                    vec![key_input, import_btn.dom().with_id(s("workspace-ssh-import"))],
                ),
            ));
            key_controls.push(look::note("azworkspace-ssh-provided-note"));
        }
        SshKeyUiMode::GenerateKey => {
            let mut gen_btn = Button::create(s(&t("azworkspace-ssh-generate-btn")))
                .with_icon(s("key"))
                .with_on_click(app.clone(), on_generate_ssh_key);
            if m.busy {
                gen_btn = gen_btn.with_disabled(s(&t("azworkspace-busy")));
            }
            key_controls.push(pieces::flex_row(
                "gap: 8px; padding: 4px 0px;",
                vec![gen_btn.dom().with_id(s("workspace-ssh-generate"))],
            ));
            key_controls.push(look::note("azworkspace-ssh-generate-note"));
        }
    }

    if let Some(choice) = &ml.ssh_key {
        key_controls.push(
            pieces::flex_row(
                "gap: 8px; padding: 6px 8px; border-radius: 3px; border: 1px solid system:separator; \
                 background: system:window-background; flex-wrap: wrap;",
                vec![
                    pieces::block(
                        "flex-grow: 1; font-size: 11px; overflow-wrap: anywhere;",
                        pieces::text(choice.public_line().to_string()),
                    ),
                    Button::create(s(&t("azworkspace-copy")))
                        .with_on_click(app.clone(), on_copy_ssh_pub)
                        .dom()
                        .with_id(s("workspace-ssh-copy-pub")),
                ],
            )
            .with_id(s("workspace-ssh-active-key")),
        );
    }

    let mut connect_btn = Button::create(s(&t("azworkspace-ssh-connect-btn")))
        .with_button_type(ButtonType::Primary)
        .with_icon(s("lan"))
        .with_on_click(app.clone(), on_connect_and_check);
    if m.busy {
        connect_btn = connect_btn.with_disabled(s(&t("azworkspace-busy")));
    }

    let mut connect_row = vec![connect_btn.dom().with_id(s("workspace-ssh-connect"))];
    if let Some((_, fp)) = &ml.pending_host_key {
        connect_row.push(pieces::text(t_args(
            "azworkspace-ssh-tofu-ask",
            &[("fp", Arg::from(fp.as_str()))],
        )));
        connect_row.push(
            Button::create(s(&t("azworkspace-ssh-tofu-yes")))
                .with_button_type(ButtonType::Primary)
                .with_on_click(app.clone(), on_trust_host_key)
                .dom()
                .with_id(s("workspace-ssh-trust-host")),
        );
    }

    let mut rows = vec![
        look::row("azworkspace-ssh-host-label", host_input),
        look::row("azworkspace-ssh-user-label", user_input),
    ];
    rows.extend(key_controls);
    rows.push(pieces::flex_row(
        "gap: 8px; padding-top: 8px; flex-wrap: wrap;",
        connect_row,
    ));

    if let Some(hc) = &ml.host_check {
        let mut findings = vec![
            pieces::flex_row(
                "gap: 8px;",
                vec![
                    pill(t("azworkspace-badge-ok"), "ok"),
                    pieces::text(format!(
                        "{} ({}) · {} MB RAM · {} GB free · IP {}",
                        hc.os_pretty, hc.arch, hc.ram_mb, hc.disk_free_gb, hc.public_ipv4
                    )),
                ],
            ),
        ];
        for b in &hc.blockers {
            findings.push(pieces::flex_row(
                "gap: 8px;",
                vec![pill(t("azworkspace-badge-error"), "err"), pieces::text(b.clone())],
            ));
        }
        for w in &hc.warnings {
            findings.push(pieces::flex_row(
                "gap: 8px;",
                vec![pill(t("azworkspace-badge-note"), "warn"), pieces::text(w.clone())],
            ));
        }
        rows.push(
            pieces::column("gap: 6px; padding-top: 10px;", findings)
                .with_id(s("workspace-ssh-host-report")),
        );
    }

    look::section("azworkspace-mail-step-server", pieces::column("gap: 4px;", rows))
}

extern "C" fn on_ssh_host_blur(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        let next = state.get_text().as_str().trim().to_string();
        if next != m.admin.mail.ssh_host {
            m.admin.mail.ssh_host = next;
            m.admin.mail.pinned_fingerprint = None;
            m.admin.mail.pending_host_key = None;
            save_admin(&mut m);
        }
    }
    Update::RefreshDom
}

extern "C" fn on_ssh_user_blur(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.mail.ssh_user = state.get_text().as_str().trim().to_string();
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_key_mode(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.admin.mail.key_mode = SshKeyUiMode::from_index(state.selected_index);
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_provided_key_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.mail.provided_key_input = state.get_text().as_str().to_string();
        save_admin(&mut m);
    }
    Update::DoNothing
}

extern "C" fn on_import_ssh_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let input = m.admin.mail.provided_key_input.clone();
    m.busy = true;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::ImportSshKey {
            label: "mail".to_string(),
            input,
        },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_generate_ssh_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    m.busy = true;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::GenerateSshKey {
            label: "mail".to_string(),
        },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_copy_ssh_pub(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let Some(key) = &m.admin.mail.ssh_key else {
        return Update::DoNothing;
    };
    let line = key.public_line().to_string();
    info.set_clipboard_content(ClipboardContent {
        plain_text: s(&line),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: OptionString::None,
        concealed: false,
    });
    m.notice = t("azworkspace-copied");
    Update::RefreshDom
}

extern "C" fn on_connect_and_check(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    // If the user typed a key path in ProvidedKey mode and clicked Connect directly, import it first
    // if no key is loaded yet.
    if m.admin.mail.ssh_key.is_none()
        && m.admin.mail.key_mode == SshKeyUiMode::ProvidedKey
        && !m.admin.mail.provided_key_input.trim().is_empty()
    {
        match crate::stalwart_ssh::import_provided_ssh_key(
            &m.places.azlin_dir,
            "mail",
            &m.admin.mail.provided_key_input,
        ) {
            Ok(k) => m.admin.mail.ssh_key = Some(k),
            Err(why) => {
                m.notice = why;
                return Update::RefreshDom;
            }
        }
    }
    let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
    let domain = m.admin.mail.domain.clone();
    m.busy = true;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::ConnectAndCheckHost {
            endpoint,
            domain,
            trust_host_key_line: None,
        },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_trust_host_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let Some((line, _)) = m.admin.mail.pending_host_key.take() else {
        return Update::DoNothing;
    };
    let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
    let domain = m.admin.mail.domain.clone();
    m.busy = true;
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::ConnectAndCheckHost {
            endpoint,
            domain,
            trust_host_key_line: Some(line),
        },
        fetching,
    );
    Update::RefreshDom
}

// ---------------------------------------------------------------------------
// 3. Install Stalwart 1.x Step Engine
// ---------------------------------------------------------------------------

fn install_pane(m: &Manager, app: &RefAny) -> Dom {
    let ml = &m.admin.mail;

    let mut step_rows = Vec::new();
    for st in &ml.install_steps {
        let badge = match st.status {
            InstallStepStatus::Pending => pill(t("azworkspace-step-state-pending"), "muted"),
            InstallStepStatus::Running => pill(t("azworkspace-step-state-running"), "warn"),
            InstallStepStatus::Done => pill(t("azworkspace-step-state-done"), "ok"),
            InstallStepStatus::Failed => pill(t("azworkspace-step-state-failed"), "err"),
        };
        let mut col = vec![pieces::text(t(st.label_key))];
        if !st.detail.is_empty() {
            col.push(subline(st.detail.clone()));
        }
        step_rows.push(pieces::flex_row(
            "gap: 10px; padding: 7px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
            vec![badge, pieces::column("flex-grow: 1;", col)],
        ));
    }

    let mut install_btn = Button::create(s(&t("azworkspace-stalwart-install-btn")))
        .with_button_type(ButtonType::Primary)
        .with_icon(s("play_arrow"))
        .with_on_click(app.clone(), on_install_stalwart);
    let mut undo_btn = Button::create(s(&t("azworkspace-stalwart-undo-btn")))
        .with_on_click(app.clone(), on_undo_stalwart);
    if m.busy {
        install_btn = install_btn.with_disabled(s(&t("azworkspace-busy")));
        undo_btn = undo_btn.with_disabled(s(&t("azworkspace-busy")));
    }

    let details_label = if ml.show_install_details {
        t("azworkspace-hide-details")
    } else {
        t("azworkspace-show-details")
    };

    let mut children = vec![
        look::note("azworkspace-stalwart-install-note"),
        pieces::column("", step_rows).with_id(s("workspace-stalwart-steps")),
        pieces::flex_row(
            "gap: 8px; padding-top: 10px; flex-wrap: wrap;",
            vec![
                install_btn.dom().with_id(s("workspace-stalwart-install")),
                undo_btn.dom().with_id(s("workspace-stalwart-undo")),
                Button::create(s(&details_label))
                    .with_on_click(app.clone(), on_toggle_install_details)
                    .dom()
                    .with_id(s("workspace-stalwart-details")),
            ],
        ),
    ];

    if ml.show_install_details {
        if let Some(inst) = &ml.installed {
            children.push(
                pieces::block(
                    "margin-top: 8px; padding: 8px; border: 1px solid system:separator; \
                     font-size: 11px; overflow-wrap: anywhere;",
                    pieces::text(inst.log_lines.join("\n")),
                )
                .with_id(s("workspace-stalwart-log")),
            );
        }
    }

    look::section(
        "azworkspace-mail-step-install",
        pieces::column("gap: 4px;", children),
    )
}

extern "C" fn on_install_stalwart(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    if m.admin.mail.domain.trim().is_empty() {
        m.notice = t("azworkspace-mail-domain-empty");
        return Update::RefreshDom;
    }
    if m.admin.mail.ssh_host.trim().is_empty() || m.admin.mail.ssh_key.is_none() {
        m.notice = t("azworkspace-stalwart-need-ssh");
        return Update::RefreshDom;
    }
    for st in &mut m.admin.mail.install_steps {
        st.status = InstallStepStatus::Pending;
        st.detail.clear();
    }
    let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
    let domain = m.admin.mail.domain.clone();
    m.busy = true;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::InstallStalwart { endpoint, domain },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_undo_stalwart(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy || m.admin.mail.ssh_host.trim().is_empty() {
        return Update::DoNothing;
    }
    let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
    m.busy = true;
    let fetching = m.fetching();
    jobs::spawn(&mut info, &app, Job::UndoStalwart { endpoint }, fetching);
    Update::RefreshDom
}

extern "C" fn on_toggle_install_details(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.admin.mail.show_install_details = !m.admin.mail.show_install_details;
    Update::RefreshDom
}

// ---------------------------------------------------------------------------
// 4. DNS Records (Domain Connect Synchronous Apply + Copy-Records Fallback)
// ---------------------------------------------------------------------------

fn dns_pane(m: &Manager, app: &RefAny) -> Dom {
    let ml = &m.admin.mail;
    let dc_ready = ml
        .discovery
        .as_ref()
        .is_some_and(|d| d.template_supported)
        && !ml.force_copy_dns;

    let dmarc_idx = match ml.dmarc_policy.as_str() {
        "none" => 0,
        "reject" => 2,
        _ => 1,
    };
    let dmarc_seg = Segmented::create(labels(&[
        "azworkspace-dmarc-none",
        "azworkspace-dmarc-quarantine",
        "azworkspace-dmarc-reject",
    ]))
    .with_selected_index(dmarc_idx)
    .with_on_change(app.clone(), on_dmarc_change as SegmentedOnChangeCallbackType)
    .dom()
    .with_id(s("workspace-dmarc-policy"));

    let mut top_actions = Vec::new();
    if dc_ready {
        let provider = ml
            .discovery
            .as_ref()
            .map_or_else(|| "DNS".to_string(), |d| d.provider_display());
        let mut apply_btn = Button::create(s(&t_args(
            "azworkspace-dns-dc-add-at",
            &[("provider", Arg::from(provider.as_str()))],
        )))
        .with_button_type(ButtonType::Primary)
        .with_icon(s("open_in_new"))
        .with_on_click(app.clone(), on_apply_domain_connect);
        if m.busy {
            apply_btn = apply_btn.with_disabled(s(&t("azworkspace-busy")));
        }
        top_actions.push(apply_btn.dom().with_id(s("workspace-domainconnect-apply")));
        top_actions.push(
            Button::create(s(&t("azworkspace-dns-copy-instead")))
                .with_on_click(app.clone(), on_toggle_copy_dns)
                .dom()
                .with_id(s("workspace-dns-switch-copy")),
        );
    }

    let mut verify_btn = Button::create(s(&t("azworkspace-dns-check-again")))
        .with_icon(s("fact_check"))
        .with_on_click(app.clone(), on_verify_dns);
    if !dc_ready {
        verify_btn = verify_btn.with_button_type(ButtonType::Primary);
    }
    if m.busy {
        verify_btn = verify_btn.with_disabled(s(&t("azworkspace-busy")));
    }
    top_actions.push(verify_btn.dom().with_id(s("workspace-dns-verify")));

    let mut rec_rows = vec![table_header(
        "azworkspace-col-record",
        &[
            ("azworkspace-col-type", "64px"),
            ("azworkspace-col-value", "280px"),
            ("azworkspace-col-status", "100px"),
            ("azworkspace-column-actions", "84px"),
        ],
    )];

    for (idx, rec) in ml.dns_records.iter().enumerate() {
        let badge = match &rec.state {
            DnsCheckState::Found => pill(t("azworkspace-dns-found"), "ok"),
            DnsCheckState::Missing => pill(t("azworkspace-dns-not-yet"), "muted"),
            DnsCheckState::Mismatch(_) => pill(t("azworkspace-dns-mismatch"), "warn"),
            DnsCheckState::Unchecked => pill(t("azworkspace-dns-unchecked"), "muted"),
        };
        rec_rows.push(
            pieces::flex_row(
                "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
                vec![
                    pieces::column(
                        "flex-grow: 1; min-width: 110px; padding: 0px 6px;",
                        vec![
                            pieces::block("font-weight: bold;", pieces::text(rec.name.clone())),
                            subline(rec.fqdn.clone()),
                        ],
                    ),
                    col_cell("64px", pieces::text(rec.rtype.label())),
                    col_cell("280px", subline(rec.value.clone())),
                    col_cell("100px", badge),
                    col_cell(
                        "84px",
                        Button::create(s(&t("azworkspace-copy")))
                            .with_on_click(
                                RefAny::new(RowIndexAction {
                                    app: app.clone(),
                                    index: idx,
                                }),
                                on_copy_dns_record,
                            )
                            .dom()
                            .with_id(s(&format!("workspace-dns-copy-{idx}"))),
                    ),
                ],
            )
            .with_id(s(&format!("workspace-dns-row-{idx}"))),
        );
    }

    look::section(
        "azworkspace-mail-step-dns",
        pieces::column(
            "gap: 6px;",
            vec![
                look::row("azworkspace-dns-dmarc-label", dmarc_seg),
                look::note("azworkspace-dns-explain-note"),
                pieces::flex_row("gap: 8px; flex-wrap: wrap;", top_actions),
                pieces::column("", rec_rows).with_id(s("workspace-dns-records")),
            ],
        ),
    )
}

extern "C" fn on_dmarc_change(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.admin.mail.dmarc_policy = match state.selected_index {
        0 => "none",
        2 => "reject",
        _ => "quarantine",
    }
    .to_string();
    let storage_srv = m.storage.server.clone();
    m.admin.mail.refresh_expected_dns(storage_srv.as_deref());
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_toggle_copy_dns(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.admin.mail.force_copy_dns = !m.admin.mail.force_copy_dns;
    Update::RefreshDom
}

extern "C" fn on_apply_domain_connect(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let Some(settings) = m
        .admin
        .mail
        .discovery
        .as_ref()
        .and_then(|d| d.settings.clone())
    else {
        return Update::DoNothing;
    };
    let storage_srv = m.storage.server.clone();
    m.admin.mail.refresh_expected_dns(storage_srv.as_deref());
    let ip = m.admin.mail.server_ipv4();
    let dkim = m
        .admin
        .mail
        .installed
        .as_ref()
        .map_or_else(String::new, |i| i.dkim_public_record.clone());
    let mut params = Vec::new();
    if !ip.is_empty() {
        params.push(("ip".to_string(), ip));
    }
    if !dkim.is_empty() {
        params.push(("dkim".to_string(), dkim));
    }
    let domain = m.admin.mail.domain.clone();
    let records = m.admin.mail.dns_records.clone();
    m.busy = true;
    m.notice = t("azworkspace-dns-waiting-browser");
    let fetching = m.fetching();
    jobs::spawn(
        &mut info,
        &app,
        Job::ApplyDomainConnect {
            settings,
            service_id: SERVICE_MAIL_STALWART.to_string(),
            domain,
            host_sub: None,
            params,
            records,
        },
        fetching,
    );
    Update::RefreshDom
}

extern "C" fn on_verify_dns(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let storage_srv = m.storage.server.clone();
    m.admin.mail.refresh_expected_dns(storage_srv.as_deref());
    let records = m.admin.mail.dns_records.clone();
    if records.is_empty() {
        m.notice = t("azworkspace-mail-domain-empty");
        return Update::RefreshDom;
    }
    m.busy = true;
    let fetching = m.fetching();
    jobs::spawn(&mut info, &app, Job::VerifyDns { records }, fetching);
    Update::RefreshDom
}

extern "C" fn on_copy_dns_record(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let Some(rec) = m.admin.mail.dns_records.get(idx) else {
        return Update::DoNothing;
    };
    let line = format!("{} {} {}", rec.name, rec.rtype.label(), rec.value);
    info.set_clipboard_content(ClipboardContent {
        plain_text: s(&line),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: OptionString::None,
        concealed: false,
    });
    m.notice = t_args("azworkspace-copied-command", &[("command", Arg::from(line.as_str()))]);
    Update::RefreshDom
}

// ---------------------------------------------------------------------------
// 5. Mail & Machine Health Monitor
// ---------------------------------------------------------------------------

fn health_pane(m: &Manager, app: &RefAny) -> Dom {
    let mut check_btn = Button::create(s(&t("azworkspace-health-check-btn")))
        .with_button_type(ButtonType::Primary)
        .with_icon(s("refresh"))
        .with_on_click(app.clone(), on_check_server_health);
    if m.busy {
        check_btn = check_btn.with_disabled(s(&t("azworkspace-busy")));
    }

    let mut rows = vec![pieces::flex_row(
        "gap: 8px; padding-bottom: 6px;",
        vec![check_btn.dom().with_id(s("workspace-mail-health-check"))],
    )];

    if m.admin.mail.health_lines.is_empty() {
        rows.push(look::note("azworkspace-health-empty"));
    } else {
        for line in &m.admin.mail.health_lines {
            rows.push(pieces::flex_row(
                "gap: 10px; padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
                vec![
                    health_pill(line.tone, line.group.clone()),
                    pieces::block("width: 190px; font-weight: bold;", pieces::text(line.label.clone())),
                    pieces::block("flex-grow: 1;", subline(line.detail.clone())),
                ],
            ));
        }
    }

    look::section("azworkspace-mail-step-health", pieces::column("gap: 2px;", rows))
}

extern "C" fn on_check_server_health(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let storage_srv = m.storage.server.clone();
    m.admin.mail.refresh_expected_dns(storage_srv.as_deref());
    let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
    let records = m.admin.mail.dns_records.clone();
    let ptr_matches = m
        .admin
        .mail
        .host_check
        .as_ref()
        .is_some_and(|h| h.ptr_matches_mail_host);
    let storage_configured = m.storage.server.is_some() || m.storage.team_drive.is_some();
    m.busy = true;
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
