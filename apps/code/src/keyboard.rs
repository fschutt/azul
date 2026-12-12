//! The settings page's own section: the keys the editor listens to. Which keys (VSCode's, or the
//! owner's Emacs), what `Meta` is on a Mac, whether a save clears a file of its tabs; under them the
//! chords of the keys in force. The user's own chords are in `keymap.json` (the palette opens it).

use azul::{callbacks::SegmentedOnChangeCallbackType, prelude::*, widgets::{Segmented, SegmentedState}};
use azul_appkit::{
    l10n::{labels, t, t_args, Arg},
    ui as kit,
};

use crate::{
    actions::Action,
    app::{AppState, EDIT_AIDS_KEY, FORMAT_ON_SAVE_KEY, META_KEY, UNTABIFY_KEY},
    commands, ids,
    keymap::{self, MetaKey, Preset},
    ui,
};

/// The most chords the section lists (the rest are in the file).
pub const LISTED_MAX: usize = 150;

/// The section: its rows, then the chords.
#[must_use]
pub fn section(app: &RefAny, st: &AppState) -> kit::AppSection {
    let presets: Vec<&str> = Preset::ALL.iter().map(|p| p.label()).collect();
    let chosen = Preset::ALL.iter().position(|p| *p == st.keymap.preset()).unwrap_or(0);
    let mut rows = vec![kit::row(
        "azcode-setting-keymap",
        Segmented::create(labels(&presets))
            .with_selected_index(chosen)
            .with_on_change(app.clone(), on_keymap as SegmentedOnChangeCallbackType)
            .dom()
            .with_id(ids::SETTING_KEYMAP),
    )];
    if cfg!(target_os = "macos") {
        let metas = [MetaKey::Command, MetaKey::Option];
        let names: Vec<&str> = metas.iter().map(|m| meta_label(*m)).collect();
        rows.push(kit::row(
            "azcode-setting-meta",
            Segmented::create(labels(&names))
                .with_selected_index(metas.iter().position(|m| *m == st.meta_key).unwrap_or(0))
                .with_on_change(app.clone(), on_meta as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::SETTING_META),
        ));
    }
    rows.push(kit::row(
        "azcode-setting-untabify",
        Segmented::create(labels(&["azcode-setting-on", "azcode-setting-off"]))
            .with_selected_index(usize::from(!st.untabify_on_save()))
            .with_on_change(app.clone(), on_untabify as SegmentedOnChangeCallbackType)
            .dom()
            .with_id(ids::SETTING_UNTABIFY),
    ));
    rows.push(kit::note("azcode-keymap-file-note"));
    let bindings = st.keymap.bindings();
    for (chord, command) in bindings.iter().take(LISTED_MAX) {
        let words = match Action::from_name(command) {
            Some(action) => action.label(),
            None if command == keymap::VIEW => "azcode-keys-editor-key",
            None => command.as_str(),
        };
        rows.push(kit::row(words, Dom::create_p_with_text(commands::keys(chord).as_str()).with_css("margin: 0px; font-size: 13px;")));
    }
    if bindings.len() > LISTED_MAX {
        rows.push(kit::note("azcode-keys-more"));
    }
    kit::AppSection {
        category: 0,
        title: t("azcode-category-keyboard"),
        content: ui::column(rows),
    }
}

/// The section of the editor's own settings: whether a file is formatted before it is saved.
#[must_use]
pub fn editor_section(app: &RefAny, st: &AppState) -> kit::AppSection {
    let rows = vec![
        kit::row(
            "azcode-setting-format-on-save",
            Segmented::create(labels(&["azcode-setting-on", "azcode-setting-off"]))
                .with_selected_index(usize::from(!st.format_on_save()))
                .with_on_change(app.clone(), on_format_on_save as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::SETTING_FORMAT_ON_SAVE),
        ),
        kit::note("azcode-setting-format-note"),
        kit::row(
            "azcode-setting-edit-aids",
            Segmented::create(labels(&["azcode-setting-on", "azcode-setting-off"]))
                .with_selected_index(usize::from(!st.edit_aids()))
                .with_on_change(app.clone(), on_edit_aids as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::SETTING_EDIT_AIDS),
        ),
        kit::note("azcode-setting-edit-aids-note"),
    ];
    kit::AppSection {
        category: 1,
        title: t("azcode-category-editor"),
        content: ui::column(rows),
    }
}

extern "C" fn on_format_on_save(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let on = state.selected_index == 0;
    ui::with_state(&mut data, &mut info, |st, info, _| {
        let kit_ref = st.kit.clone();
        kit::set_value(&kit_ref, info, FORMAT_ON_SAVE_KEY, if on { "true" } else { "false" });
    })
}

extern "C" fn on_edit_aids(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let on = state.selected_index == 0;
    ui::with_state(&mut data, &mut info, |st, info, _| {
        let kit_ref = st.kit.clone();
        kit::set_value(&kit_ref, info, EDIT_AIDS_KEY, if on { "true" } else { "false" });
    })
}

/// The words that name what `Meta` is.
const fn meta_label(meta: MetaKey) -> &'static str {
    match meta {
        MetaKey::Command => "azcode-setting-meta-command",
        MetaKey::Option => "azcode-setting-meta-option",
    }
}

extern "C" fn on_keymap(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let preset = Preset::ALL[state.selected_index.min(Preset::ALL.len() - 1)];
    ui::with_state(&mut data, &mut info, |st, info, _| commands::use_keymap(st, info, preset))
}

extern "C" fn on_meta(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let meta = if state.selected_index == 1 { MetaKey::Option } else { MetaKey::Command };
    ui::with_state(&mut data, &mut info, |st, info, _| {
        let kit_ref = st.kit.clone();
        kit::set_value(&kit_ref, info, META_KEY, meta.id());
        st.sync_keymap();
        st.notice = t_args("azcode-keymap-now", &[("name", Arg::from(t(st.keymap.preset().label())))]);
    })
}

extern "C" fn on_untabify(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let on = state.selected_index == 0;
    ui::with_state(&mut data, &mut info, |st, info, _| {
        let kit_ref = st.kit.clone();
        kit::set_value(&kit_ref, info, UNTABIFY_KEY, if on { "true" } else { "false" });
    })
}
