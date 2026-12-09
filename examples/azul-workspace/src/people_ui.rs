//! Generic People (Stalwart mailboxes + invite links) & Shared Space access grants
//! (`azws_desk_people_storage_v1.svg` left).

use azul::{
    callbacks::{SegmentedOnChangeCallbackType, TextInputOnFocusLostCallbackType},
    dom::ClipboardContent,
    option::OptionString,
    prelude::*,
    vec::StyledTextRunVec,
    widgets::{Button, ButtonType, Segmented, SegmentedState, TextInput, TextInputState},
};
use azul_appkit::{
    l10n::{labels, t},
    look, pieces,
};

use crate::{
    admin_model::{MailboxPerson, SpaceAccess, SpaceGrantRow},
    console::{col_cell, notice_bar, pill, s, save_admin, subline, table_header, RowIndexAction},
    jobs::{self, Job},
    Manager,
};

pub(crate) fn screen(m: &Manager, app: &RefAny) -> Dom {
    let domain_hint = if m.admin.mail.domain.trim().is_empty() {
        "example.org"
    } else {
        m.admin.mail.domain.trim()
    };

    let name_input = TextInput::create()
        .with_text(s(&m.admin.new_person_name))
        .with_placeholder(s("Anna"))
        .with_accessibility_name(s(&t("azworkspace-people-name-label")))
        .with_on_focus_lost(app.clone(), on_person_name_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-person-name"))
        .with_css("width: 160px;");

    let local_input = TextInput::create()
        .with_text(s(&m.admin.new_person_local))
        .with_placeholder(s(&format!("anna (for @{domain_hint})")))
        .with_accessibility_name(s(&t("azworkspace-people-address-label")))
        .with_on_focus_lost(app.clone(), on_person_local_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-person-local"))
        .with_css("min-width: 200px;");

    let mut add_person_btn = Button::create(s(&t("azworkspace-people-add-btn")))
        .with_button_type(ButtonType::Primary)
        .with_icon(s("person_add"))
        .with_on_click(app.clone(), on_add_person);
    if m.busy {
        add_person_btn = add_person_btn.with_disabled(s(&t("azworkspace-busy")));
    }

    let mut person_rows = vec![table_header(
        "azworkspace-col-member",
        &[
            ("azworkspace-col-address", "210px"),
            ("azworkspace-col-status", "110px"),
            ("azworkspace-column-actions", "170px"),
        ],
    )];

    if m.admin.people.is_empty() {
        person_rows.push(look::note("azworkspace-people-empty"));
    }

    for (idx, p) in m.admin.people.iter().enumerate() {
        let badge = if p.mailbox_ready {
            pill(t("azworkspace-badge-active"), "ok")
        } else {
            pill(t("azworkspace-badge-invited"), "muted")
        };
        person_rows.push(
            pieces::flex_row(
                "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
                vec![
                    pieces::column(
                        "flex-grow: 1; padding: 0px 6px;",
                        vec![
                            pieces::block("font-weight: bold;", pieces::text(p.name.clone())),
                            subline(p.role.clone()),
                        ],
                    ),
                    col_cell("210px", pieces::text(p.address.clone())),
                    col_cell("110px", badge),
                    col_cell(
                        "170px",
                        pieces::flex_row(
                            "gap: 4px; flex-wrap: wrap;",
                            vec![
                                Button::create(s(&t("azworkspace-people-copy-invite")))
                                    .with_on_click(
                                        RefAny::new(RowIndexAction {
                                            app: app.clone(),
                                            index: idx,
                                        }),
                                        on_copy_invite,
                                    )
                                    .dom()
                                    .with_id(s(&format!("workspace-person-invite-{idx}"))),
                                Button::create(s(&t("azworkspace-action-remove")))
                                    .with_on_click(
                                        RefAny::new(RowIndexAction {
                                            app: app.clone(),
                                            index: idx,
                                        }),
                                        on_remove_person,
                                    )
                                    .dom(),
                            ],
                        ),
                    ),
                ],
            )
            .with_id(s(&format!("workspace-person-row-{idx}"))),
        );
    }

    let space_input = TextInput::create()
        .with_text(s(&m.admin.new_space_name))
        .with_placeholder(s("Shared folder / space"))
        .with_accessibility_name(s(&t("azworkspace-col-space")))
        .with_on_focus_lost(app.clone(), on_space_name_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-space-name-input"))
        .with_css("min-width: 180px;");

    let group_input = TextInput::create()
        .with_text(s(&m.admin.new_space_group))
        .with_placeholder(s("Group or person"))
        .with_accessibility_name(s(&t("azworkspace-col-group")))
        .with_on_focus_lost(app.clone(), on_space_group_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s("workspace-space-group-input"))
        .with_css("min-width: 150px;");

    let mut space_rows = vec![table_header(
        "azworkspace-col-space",
        &[
            ("azworkspace-col-group", "140px"),
            ("azworkspace-col-permission", "230px"),
            ("azworkspace-column-actions", "90px"),
        ],
    )];

    for (idx, sp) in m.admin.spaces.iter().enumerate() {
        let perm_seg = Segmented::create(labels(&[
            "azworkspace-perm-read",
            "azworkspace-perm-write",
            "azworkspace-perm-manage",
        ]))
        .with_selected_index(sp.access.index())
        .with_on_change(
            RefAny::new(RowIndexAction {
                app: app.clone(),
                index: idx,
            }),
            on_space_access as SegmentedOnChangeCallbackType,
        )
        .dom()
        .with_id(s(&format!("workspace-space-perm-{idx}")));

        space_rows.push(pieces::flex_row(
            "padding: 6px 0px; border-bottom: 1px solid rgba(127, 127, 127, 0.18);",
            vec![
                pieces::block(
                    "flex-grow: 1; padding: 0px 6px; font-weight: bold;",
                    pieces::text(sp.space_name.clone()),
                ),
                col_cell("140px", pieces::text(sp.member_or_group.clone())),
                col_cell("230px", perm_seg),
                col_cell(
                    "90px",
                    Button::create(s(&t("azworkspace-action-remove")))
                        .with_on_click(
                            RefAny::new(RowIndexAction {
                                app: app.clone(),
                                index: idx,
                            }),
                            on_remove_space,
                        )
                        .dom(),
                ),
            ],
        ));
    }

    let mut children = vec![
        look::header_line(
            "workspace-people-header",
            "group",
            pieces::text(t("azworkspace-people-intro")),
        ),
        look::section(
            "azworkspace-people-mailboxes-band",
            pieces::column(
                "gap: 6px;",
                vec![
                    look::note("azworkspace-people-note"),
                    pieces::flex_row(
                        "gap: 8px; flex-wrap: wrap;",
                        vec![
                            name_input,
                            local_input,
                            add_person_btn.dom().with_id(s("workspace-person-add")),
                        ],
                    ),
                    pieces::column("", person_rows).with_id(s("workspace-members-table")),
                ],
            ),
        ),
        look::section(
            "azworkspace-people-spaces-band",
            pieces::column(
                "gap: 6px;",
                vec![
                    pieces::flex_row(
                        "gap: 8px; flex-wrap: wrap;",
                        vec![
                            space_input,
                            group_input,
                            Button::create(s(&t("azworkspace-spaces-add-btn")))
                                .with_icon(s("create_new_folder"))
                                .with_on_click(app.clone(), on_add_space)
                                .dom()
                                .with_id(s("workspace-space-add")),
                        ],
                    ),
                    pieces::column("", space_rows).with_id(s("workspace-spaces-table")),
                ],
            ),
        ),
    ];
    if let Some(notice) = notice_bar(m) {
        children.push(notice);
    }
    look::options_pane("workspace-people", children)
}

extern "C" fn on_person_name_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_person_name = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_person_local_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_person_local = state.get_text().as_str().trim().to_ascii_lowercase();
    }
    Update::DoNothing
}

extern "C" fn on_add_person(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let raw_local = m.admin.new_person_local.trim().to_string();
    if raw_local.is_empty() {
        return Update::DoNothing;
    }
    let domain = if m.admin.mail.domain.trim().is_empty() {
        "example.org".to_string()
    } else {
        m.admin.mail.domain.trim().to_string()
    };
    let (local_part, address) = if let Some((l, d)) = raw_local.split_once('@') {
        (l.to_string(), format!("{l}@{d}"))
    } else {
        (raw_local.clone(), format!("{raw_local}@{domain}"))
    };
    let name = if m.admin.new_person_name.trim().is_empty() {
        local_part.clone()
    } else {
        m.admin.new_person_name.trim().to_string()
    };
    let mut tok = [0u8; 8];
    let _ = getrandom::getrandom(&mut tok);
    let invite_secret: String = tok.iter().map(|b| format!("{b:02x}")).collect();
    let has_live_server = !m.sample_mode
        && !m.admin.mail.ssh_host.trim().is_empty()
        && m.admin.mail.ssh_key.is_some();

    m.admin.people.push(MailboxPerson {
        name,
        address: address.clone(),
        role: "Member".to_string(),
        mailbox_ready: !has_live_server,
        invite_link: format!("https://azlin.io/i/{local_part}#{invite_secret}"),
    });
    m.admin.new_person_name.clear();
    m.admin.new_person_local.clear();
    save_admin(&mut m);

    if has_live_server {
        let endpoint = m.admin.mail.ssh_endpoint(&m.places.azlin_dir);
        m.busy = true;
        let fetching = m.fetching();
        jobs::spawn(
            &mut info,
            &app,
            Job::CreateMailbox {
                endpoint,
                domain,
                local_part,
                password: invite_secret,
            },
            fetching,
        );
    }
    Update::RefreshDom
}

extern "C" fn on_copy_invite(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let Some(p) = m.admin.people.get(idx) else {
        return Update::DoNothing;
    };
    let link = p.invite_link.clone();
    info.set_clipboard_content(ClipboardContent {
        plain_text: s(&link),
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

extern "C" fn on_remove_person(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if idx < m.admin.people.len() {
        m.admin.people.remove(idx);
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_space_name_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_space_name = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_space_group_blur(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> Update {
    if let Some(mut m) = data.downcast_mut::<Manager>() {
        m.admin.new_space_group = state.get_text().as_str().trim().to_string();
    }
    Update::DoNothing
}

extern "C" fn on_add_space(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let space_name = m.admin.new_space_name.trim().to_string();
    if space_name.is_empty() {
        return Update::DoNothing;
    }
    let group = if m.admin.new_space_group.trim().is_empty() {
        "Everyone".to_string()
    } else {
        m.admin.new_space_group.trim().to_string()
    };
    m.admin.spaces.push(SpaceGrantRow {
        space_name,
        member_or_group: group,
        access: SpaceAccess::ReadWrite,
    });
    m.admin.new_space_name.clear();
    m.admin.new_space_group.clear();
    save_admin(&mut m);
    Update::RefreshDom
}

extern "C" fn on_space_access(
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
    if let Some(sp) = m.admin.spaces.get_mut(idx) {
        sp.access = SpaceAccess::from_index(state.selected_index);
        save_admin(&mut m);
    }
    Update::RefreshDom
}

extern "C" fn on_remove_space(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, idx)) = data
        .downcast_ref::<RowIndexAction>()
        .map(|a| (a.app.clone(), a.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if idx < m.admin.spaces.len() {
        m.admin.spaces.remove(idx);
        save_admin(&mut m);
    }
    Update::RefreshDom
}
