use azul::window::WindowDecorations;
use azul::dom::{
    AccordionOnToggleCallback, AlertOnDismissCallback, AttributeNameValue, AttributeType,
    BreadcrumbOnNavigateCallback, ChipOnRemoveCallback, ComboBoxOnSelectCallback,
    DatePickerOnChangeCallback, IdOrClass, NodeType, PaginationOnChangeCallback,
    RadioGroupOnChangeCallback,
    SegmentedOnChangeCallback, SliderOnValueChangeCallback, SplitPaneOnResizeCallback,
    StepperOnStepChangeCallback, SwitchOnToggleCallback, TextAreaOnFocusLostCallback,
    TimePickerOnChangeCallback,
};
use azul::{
    css::DarkLightMode,
    menu::{Menu, MenuItem, StringMenuItem},
    misc::{TransientDock, TransientTearoff},
    option::OptionDarkLightMode,
    prelude::*,
    widgets::*,
    window::TransientWindowConfig,
};

mod forms;
mod hotkeys;
mod blocks;
mod dialogs;
mod mail;
mod notifications;
mod sounds;
mod tab_looks;
mod sidebar;
mod materials;
mod icon_grids;
mod display_settings;
mod video;
mod words;

use words::Words;

#[derive(Clone)]
struct Showcase {
    switch_on: bool,
    slider_value: f32,
    number: f32,
    text: azul::str::String,
    /// The TextArea's text, handed back on every rebuild like the
    /// TextInput's, so a rebuild never depends on the engine still holding
    /// what was typed.
    textarea_text: azul::str::String,
    /// The text of the rename dialog's field, handed back on every rebuild like the TextInput's: the dialog is part of the
    /// page, and a rebuild (any other callback's `RefreshDom`) must not throw away what was typed into it.
    rename_text: azul::str::String,
    checkbox_checked: bool,
    selected_radio: usize,
    selected_segment: usize,
    selected_choice: usize,
    progress: f32,
    current_page: usize,
    current_step: usize,
    interactions: usize,
    color: ColorU,
    menu_status: azul::str::String,
    dropped: Vec<azul::str::String>,
    file_hovering: bool,
    tabs: Vec<azul::str::String>,
    active_tab: usize,
    drag_tab: usize,
    drag_over: usize,
    date: DatePickerState,
    time: TimePickerState,
    combo_text: azul::str::String,
    accordion_open: Vec<bool>,
    /// The SplitPane's first-pane fraction: the pane is a controlled widget,
    /// so the ratio its `on_resize` reports is stored here and handed back
    /// on every rebuild (a fixed ratio snapped the divider back on the
    /// first rebuild after a drag).
    split_ratio: f32,
    /// How the modal dialog was last closed (its return value).
    dialog_result: azul::str::String,
    notifications: notifications::NotificationsDemo,
    /// The "Sounds" section: the sound board (see `sounds.rs`).
    sounds: sounds::SoundsDemo,
    /// The Video card's own state (see `video.rs`).
    video: RefAny,
    hotkey: hotkeys::HotkeyDemo,
    /// The toolbar's mode segment: 0 System, 1 Light, 2 Dark. The choice
    /// itself is the ENGINE's (`CallbackInfo::set_mode`, app-wide); this is
    /// only the controlled segment's selection.
    mode_index: usize,
    /// The "Every input type" form and the "Raw HTML inputs" form (see
    /// `forms.rs`).
    form: forms::FormDemo,
    /// The "Mail" section's values: the Outlook-style mail widgets (see
    /// `mail.rs`).
    mail: mail::MailDemo,
    /// The "Dialogs" section's values: the wizard, settings and standard
    /// dialogs (see `dialogs.rs`).
    dialogs: dialogs::DialogsDemo,
    /// The "Building blocks" section's values: the rich text editor, list
    /// selection, the close guard, the zoom range, toggled / disabled
    /// buttons, the week start (see `blocks.rs`).
    blocks: blocks::BlocksDemo,
    /// The "Tab looks" section's selections (see `tab_looks.rs`).
    tab_looks: tab_looks::TabLooksDemo,
    /// The "Materials" section's switch (see `materials.rs`).
    materials: materials::MaterialsDemo,
    /// The "Sidebar" section's state: the frame every heavy app shares (see `sidebar.rs`).
    sidebar: sidebar::SidebarDemo,
    /// The "Display settings" section's sample check box (see `display_settings.rs`).
    display: display_settings::DisplayDemo,
    /// The "Icon grid" section's views and pictures (see `icon_grids.rs`).
    icon_grids: icon_grids::IconGridDemo,
}

/// The drop-down's choices, as the keys of the page's messages (`Words::strs` says them).
const CHOICES: &[&str] = &["choice-red", "choice-green", "choice-blue"];

fn strs(items: &[&str]) -> Vec<azul::str::String> {
    items.iter().map(|s| (*s).into()).collect()
}

// Every colour on this page is a `system:` colour: the page, the cards, the
// text and the rules are the desktop's own palette, resolved in whichever
// theme the window is in - the same palette the widgets paint from - so the
// demo follows the platform in light AND dark with one value each.
// Surfaces: the page is `system:background`, a card
// `system:window-background`, a drop zone `system:control-background`; the
// titlebar has no fill of its own, like a transparent native titlebar; text is
// `system:text` / `system:secondary-text` / `system:tertiary-text`, rules are
// `system:separator`. The face is the platform's UI font (`system:ui`), and
// the titlebar's is its bold title face (`system:title:bold`).

/// A caption above `widget`, which also becomes the widget's accessible name.
/// For a control whose ROOT is the control and that has no name of its own.
fn labelled(label: &str, widget: Dom) -> Dom {
    captioned(label, widget.with_accessibility_name(label))
}

/// A caption above `content`, leaving its accessibility alone: for a control
/// that already has a name (its own text, or `.with_accessibility_name` on
/// its builder - which reaches the node that carries the role, where a name
/// patched onto the root may not), and for content that is not one control.
fn captioned(label: &str, content: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-bottom: 16px;")
        // Under flora flora's label: capitals, tracked out.
        .with_child(Dom::create_span_with_text(label).with_css(
            "font-size: 12px; font-weight: bold; color: system:secondary-text; \
             margin-bottom: 6px; @theme(flora) { font-size: 11px; text-transform: uppercase; \
             letter-spacing: 0.12em; }",
        ))
        .with_child(content)
}

/// One spinner of the Spinner row, its indicator named under it.
fn spinner_sample(name: &str, spinner: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; align-items: center; gap: 6px;")
        .with_child(spinner)
        .with_child(
            Dom::create_span_with_text(name).with_css(
                "font-size: 11px; color: system:tertiary-text; @theme(flora) { font-size: 12px; }",
            ),
        )
}

fn section(title: &str, items: Vec<Dom>) -> Dom {
    let mut col =
        Dom::create_div()
            // Under flora a card is a leaf at flora's 5px on the desk (the page), its
            // title in capitals.
            .with_css(
                "display: flex; flex-direction: column; background-color: \
                 system:window-background; border-radius: 10px; padding: 18px; margin-bottom: \
                 20px; @theme(flora) { border-radius: 5px; }",
            )
            // A section title is a heading (the UA gives h2 a top margin;
            // the card's padding is the spacing here).
            .with_child(Dom::create_h2_with_text(title).with_css(
                "font-size: 18px; font-weight: bold; color: system:text; margin-top: 0px; \
                 margin-bottom: 14px; @theme(flora) { font-size: 15px; text-transform: \
                 uppercase; letter-spacing: 0.08em; }",
            ));
    for it in items {
        col = col.with_child(it);
    }
    col
}

fn dock_zones(theme: UiTheme) -> Dom {
    let zone = |name: &str, child: Option<Dom>| {
        let mut z = Dom::create_div()
            .with_attributes(vec![AttributeType::custom(AttributeNameValue {
                attr_name: "id".into(),
                value: name.into(),
            })])
            .with_ids_and_classes(vec![IdOrClass::class("dock-zone")])
            .with_css(
                "flex: 1; min-height: 160px; border: 1px dashed system:tertiary-text; \
                 border-radius: 8px; padding: 6px; background-color: system:control-background; \
                 @theme(flora) { border-radius: 5px; }",
            );
        if let Some(c) = child {
            z = z.with_child(c);
        }
        z
    };
    let panel = Dom::create_node(NodeType::transient_window(
        TransientWindowConfig::opened()
            .with_dock(TransientDock::inline())
            .with_tearoff(TransientTearoff::zone())
            .with_material(azul::css::WindowBackgroundMaterial::Transparent),
    ))
    .with_attributes(vec![
        AttributeType::title("Tools"),
        AttributeType::custom(AttributeNameValue {
            attr_name: "tearoff-zone".into(),
            value: ".dock-zone".into(),
        }),
    ])
    .with_css(
        "display: flex; flex-direction: column; background-color: system:window-background; \
         border: 1px solid system:separator; border-radius: 6px; box-shadow: 0px 1px 3px \
         rgba(16, 24, 40, 0.1); @theme(flora) { border-radius: 3px; box-shadow: 0px 1px 3px \
         rgba(48, 45, 38, 0.14); }",
    )
    .with_child(
        Dom::create_div()
            .with_css(
                "display: flex; flex-direction: row; align-items: center; justify-content: \
                 center; height: 18px; background-color: system:selection-background-inactive; \
                 border-radius: 6px 6px 0px 0px; cursor: grab; -azul-app-region: drag; \
                 @theme(flora) { border-radius: 3px 3px 0px 0px; }",
            )
            .with_child(Dom::create_div().with_css(
                "width: 36px; height: 4px; border-radius: 2px; background-color: \
                 system:tertiary-text;",
            )),
    )
    .with_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; gap: 6px; padding: 10px;")
            .with_child(Dom::create_span_with_text("Tools").with_css(
                "font-weight: bold; color: system:text;",
            ))
            .with_child(Dom::create_span_with_text("Drag the grip bar.").with_css(
                "font-size: 12px; color: system:secondary-text;",
            ))
            .with_child(Button::create("A tool button").with_theme(theme).dom()),
    );
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; gap: 12px;")
        .with_child(zone("dock-left", Some(panel)))
        .with_child(zone("dock-right", None))
}

fn menu_action(data: &RefAny, label: &'static str) -> StringMenuItem {
    let item_data = RefAny::new((data.clone(), label));
    StringMenuItem::create(label).with_callback(item_data, on_menu_item)
}

extern "C" fn on_menu_item(mut data: RefAny, _: CallbackInfo) -> Update {
    let (mut showcase, label) = match data.downcast_ref::<(RefAny, &'static str)>() {
        Some(pair) => ((*pair).0.clone(), (*pair).1),
        None => return Update::DoNothing,
    };
    if let Some(mut s) = showcase.downcast_mut::<Showcase>() {
        s.menu_status = format!("Chose: {label}").into();
        s.interactions += 1;
        return Update::RefreshDom;
    }
    Update::DoNothing
}

fn context_menu(data: &RefAny) -> Menu {
    Menu::create(vec![
        MenuItem::string(menu_action(data, "Cut")),
        MenuItem::string(menu_action(data, "Copy")),
        MenuItem::string(menu_action(data, "Paste")),
        MenuItem::separator(),
        MenuItem::string(StringMenuItem::create("More").with_children(vec![
            MenuItem::string(menu_action(data, "Duplicate")),
            MenuItem::string(menu_action(data, "Delete")),
        ])),
    ])
}

fn menu_bar(data: &RefAny) -> Menu {
    Menu::create(vec![
        MenuItem::string(StringMenuItem::create("File").with_children(vec![
            MenuItem::string(menu_action(data, "New")),
            MenuItem::string(menu_action(data, "Open")),
            MenuItem::separator(),
            MenuItem::string(menu_action(data, "Quit")),
        ])),
        MenuItem::string(StringMenuItem::create("Edit").with_children(vec![
            MenuItem::string(menu_action(data, "Undo")),
            MenuItem::string(menu_action(data, "Redo")),
        ])),
    ])
}

fn menus_section(data: &RefAny, status: &str) -> Dom {
    let box_ = Dom::create_div()
        .with_css(
            "display: flex; align-items: center; justify-content: center; height: 80px; border: \
             1px dashed system:tertiary-text; border-radius: 8px; background-color: \
             system:control-background; color: system:secondary-text; cursor: context-menu; \
             @theme(flora) { border-radius: 5px; }",
        )
        .with_child(Dom::create_span_with_text(
            "Right-click me for a context menu",
        ))
        .with_context_menu(context_menu(data));
    section(
        "Menus",
        vec![
            labelled("Context menu", box_),
            labelled(
                "Status",
                Dom::create_span_with_text(status).with_css(
                    "color: system:text;",
                ),
            ),
        ],
    )
}

/// The drop zone at rest, and while files hover over it: the field surface,
/// then the accent and the text-selection tint of the desktop.
const DROP_ZONE_IDLE_CSS: &str =
    "display: flex; flex-direction: column; align-items: center; justify-content: center; \
     min-height: 90px; border: 2px dashed system:tertiary-text; border-radius: 8px; \
     background-color: system:control-background; color: system:secondary-text; padding: 12px; \
     @theme(flora) { border-radius: 5px; }";
const DROP_ZONE_HOVER_CSS: &str =
    "display: flex; flex-direction: column; align-items: center; justify-content: center; \
     min-height: 90px; border: 2px dashed system:accent; border-radius: 8px; \
     background-color: system:text-selection-background; color: system:text; padding: 12px; \
     @theme(flora) { border-radius: 5px; }";

extern "C" fn on_file_hover(mut data: RefAny, info: CallbackInfo) -> Update {
    let hovering = info.is_file_drag_active();
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        if s.file_hovering != hovering {
            s.file_hovering = hovering;
            return Update::RefreshDom;
        }
    }
    Update::DoNothing
}

extern "C" fn on_file_drop(mut data: RefAny, info: CallbackInfo) -> Update {
    let files = info.get_dropped_files();
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.file_hovering = false;
        for f in files.as_ref() {
            s.dropped.push(f.clone());
        }
        s.interactions += 1;
        return Update::RefreshDom;
    }
    Update::DoNothing
}

fn files_section(data: &RefAny, dropped: &[azul::str::String], hovering: bool, w: &Words) -> Dom {
    let mut zone = Dom::create_div()
        .with_css(if hovering {
            DROP_ZONE_HOVER_CSS
        } else {
            DROP_ZONE_IDLE_CSS
        })
        .with_child(Dom::create_span_with_text(if hovering {
            "Release to drop"
        } else {
            "Drag files here from your file manager"
        }));
    zone.add_callback(
        EventFilter::Window(WindowEventFilter::HoveredFile),
        data.clone(),
        on_file_hover,
    );
    zone.add_callback(
        EventFilter::Window(WindowEventFilter::HoveredFileCancelled),
        data.clone(),
        on_file_hover,
    );
    zone.add_callback(
        EventFilter::Window(WindowEventFilter::DroppedFile),
        data.clone(),
        on_file_drop,
    );

    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 2px; margin-top: 8px;");
    if dropped.is_empty() {
        list = list.with_child(Dom::create_span_with_text(w.say("files-none-yet")).with_css(
            "color: system:tertiary-text; font-size: 12px;",
        ));
    } else {
        for f in dropped {
            list = list.with_child(Dom::create_span_with_text(f.as_str()).with_css(
                "font-size: 12px; color: system:text; font-family: system:monospace;",
            ));
        }
    }
    section(
        "Files",
        vec![labelled("Drop zone", zone), labelled("Dropped files", list)],
    )
}

fn tab_data(data: &RefAny, index: usize) -> RefAny {
    RefAny::new((data.clone(), index))
}

fn tab_index_of(data: &mut RefAny) -> Option<usize> {
    data.downcast_ref::<(RefAny, usize)>().map(|p| (*p).1)
}
fn tab_showcase_of(data: &mut RefAny) -> Option<RefAny> {
    data.downcast_ref::<(RefAny, usize)>()
        .map(|p| (*p).0.clone())
}

extern "C" fn on_tab_click(mut data: RefAny, _: CallbackInfo) -> Update {
    let (Some(mut sc), Some(idx)) = (tab_showcase_of(&mut data), tab_index_of(&mut data)) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = sc.downcast_mut::<Showcase>() {
        if s.active_tab != idx {
            s.active_tab = idx;
            return Update::RefreshDom;
        }
    }
    Update::DoNothing
}

extern "C" fn on_tab_drag_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let (Some(mut sc), Some(idx)) = (tab_showcase_of(&mut data), tab_index_of(&mut data)) else {
        return Update::DoNothing;
    };
    let mime = azul::str::String::from("application/x-azul-tab");
    info.set_drag_data(mime, format!("{idx}").into_bytes());
    if let Some(mut s) = sc.downcast_mut::<Showcase>() {
        s.drag_tab = idx;
    }
    Update::DoNothing
}

extern "C" fn on_tab_drag_over(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

extern "C" fn on_tab_drop(mut data: RefAny, _: CallbackInfo) -> Update {
    let (Some(mut sc), Some(target)) = (tab_showcase_of(&mut data), tab_index_of(&mut data)) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = sc.downcast_mut::<Showcase>() {
        let src = s.drag_tab;
        s.drag_tab = usize::MAX;
        if src == usize::MAX || src >= s.tabs.len() || target >= s.tabs.len() || src == target {
            return Update::DoNothing;
        }
        let moving = s.tabs.remove(src);
        s.tabs.insert(target, moving);
        let active_label = s.tabs.get(target).cloned();
        if let Some(al) = active_label {
            if let Some(pos) = s.tabs.iter().position(|t| t.as_str() == al.as_str()) {
                s.active_tab = pos;
            }
        }
        s.interactions += 1;
        return Update::RefreshDom;
    }
    Update::DoNothing
}

/// The selected document tab: the pane's own surface, so the two read as one
/// sheet.
const TAB_ACTIVE_CSS: &str =
    "display: flex; align-items: center; padding: 8px 16px; cursor: grab; background-color: \
     system:window-background; color: system:text; font-weight: bold; border-radius: 6px 6px \
     0px 0px; -azul-user-select: none; @theme(flora) { border-radius: 3px 3px 0px 0px; \
     text-transform: uppercase; letter-spacing: 0.07em; font-size: 12px; }";
/// A document tab in the background: recessed between the strip and the pane.
const TAB_IDLE_CSS: &str =
    "display: flex; align-items: center; padding: 8px 16px; cursor: grab; background-color: \
     system:under-page-background; color: system:secondary-text; font-weight: normal; \
     border-radius: 6px 6px 0px 0px; -azul-user-select: none; @theme(flora) { border-radius: \
     3px 3px 0px 0px; text-transform: uppercase; letter-spacing: 0.07em; font-size: 12px; \
     font-weight: bold; }";

fn tabs_section(data: &RefAny, tabs: &[azul::str::String], active: usize) -> Dom {
    // the tabs wrap onto a second row where a phone's width has no room for them in one
    let mut strip = Dom::create_div().with_css(
        "display: flex; flex-direction: row; flex-wrap: wrap; gap: 2px; border-bottom: 1px solid \
         system:separator; background-color: system:background; border-radius: 8px 8px 0px 0px; \
         padding: 4px 4px 0px 4px; @theme(flora) { border-radius: 5px 5px 0px 0px; }",
    );
    for (i, label) in tabs.iter().enumerate() {
        let is_active = i == active;
        let mut tab = Dom::create_div()
            .with_attributes(vec![AttributeType::draggable(true)])
            .with_css(if is_active {
                TAB_ACTIVE_CSS
            } else {
                TAB_IDLE_CSS
            })
            .with_child(Dom::create_span_with_text(label.as_str()));
        tab.add_callback(
            EventFilter::Hover(HoverEventFilter::MouseDown),
            tab_data(data, i),
            on_tab_click,
        );
        tab.add_callback(
            EventFilter::Hover(HoverEventFilter::DragStart),
            tab_data(data, i),
            on_tab_drag_start,
        );
        tab.add_callback(
            EventFilter::Hover(HoverEventFilter::DragOver),
            tab_data(data, i),
            on_tab_drag_over,
        );
        tab.add_callback(
            EventFilter::Hover(HoverEventFilter::Drop),
            tab_data(data, i),
            on_tab_drop,
        );
        strip = strip.with_child(tab);
    }

    let active_label = tabs
        .get(active)
        .map(|t| t.as_str().to_string())
        .unwrap_or_default();
    let pane = Dom::create_div()
        .with_css(
            "min-height: 90px; padding: 16px; background-color: system:window-background; \
             border: 1px solid system:separator; border-top-style: none; border-radius: 0px 0px \
             8px 8px; color: system:secondary-text; font-family: system:monospace; \
             @theme(flora) { border-radius: 0px 0px 5px 5px; }",
        )
        .with_child(
            Dom::create_span_with_text(format!("// {active_label}")).with_css(
                "color: system:text;",
            ),
        );

    let strip_and_pane = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(strip)
        .with_child(pane);

    section(
        "Documents (VS-style tabs)",
        vec![labelled(
            "Drag a tab onto another to reorder",
            strip_and_pane,
        )],
    )
}

/// A toolbar label.
const TOOLBAR_CAPTION_CSS: &str =
    "font-size: 12px; font-weight: bold; color: system:secondary-text; margin-right: 8px;";

/// The bar under the titlebar: the app's MODE (System / Light / Dark - the
/// engine's `CallbackInfo::set_mode`, for every window) and the app THEME
/// (Flat / Flora - `CallbackInfo::set_theme`; every themed widget on the
/// page is built in it).
///
/// `shown` is the light / dark the window shows, read in `layout()` with
/// `LayoutCallbackInfo::get_mode` so "System (dark)" can say which. Reading
/// it is what makes a mode switch - or a desktop flip while on System -
/// re-run this `layout()`; an app whose `layout()` never reads it is only
/// re-styled, its DOM kept.
///
/// The bar is chrome: its text grows with the system's text size up to 1.3
/// times (`--azul-text-scale-max`), so the two segments stay on a phone's
/// screen at the largest size.
fn toolbar(data: &RefAny, w: &Words, mode_index: usize, theme: UiTheme, shown: DarkLightMode) -> Dom {
    // The note says which light / dark the window shows, pinned or following the system, in the page's language.
    let mode_note = w.say(match (mode_index, shown) {
        (1 | 2, DarkLightMode::Dark) => "mode-note-pinned-dark",
        (1 | 2, DarkLightMode::Light) => "mode-note-pinned-light",
        (_, DarkLightMode::Dark) => "mode-note-system-dark",
        (_, DarkLightMode::Light) => "mode-note-system-light",
    });
    let theme_index = match theme {
        UiTheme::Flat => 0,
        UiTheme::Flora => 1,
    };
    let group = |caption: &str, control: Dom| {
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; row-gap: 4px; align-items: center;")
            .with_child(Dom::create_span_with_text(caption).with_css(TOOLBAR_CAPTION_CSS))
            .with_child(control)
    };
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; \
             column-gap: 24px; row-gap: 8px; flex-grow: 0; \
             flex-shrink: 0; padding: 8px 24px; border-bottom: 1px solid system:separator; \
             background-color: system:window-background; --azul-text-scale-max: 1.3;",
        )
        .with_child(group(
            w.say("toolbar-mode").as_str(),
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 8px;")
                .with_child(
                    Segmented::create(w.strs(&["mode-system", "mode-light", "mode-dark"]))
                        .with_selected_index(mode_index)
                        .with_on_change(data.clone(), on_mode)
                        .with_theme(theme)
                        .dom()
                        .with_accessibility_name(w.say("toolbar-mode")),
                )
                .with_child(
                    Dom::create_span_with_text(mode_note.as_str())
                        .with_css("font-size: 12px; color: system:tertiary-text;"),
                ),
        ))
        .with_child(group(
            w.say("toolbar-theme").as_str(),
            Segmented::create(w.strs(&["theme-flat", "theme-flora"]))
                .with_selected_index(theme_index)
                .with_on_change(data.clone(), on_theme)
                .with_theme(theme)
                .dom()
                .with_accessibility_name(w.say("toolbar-theme")),
        ))
}

/// The mode segment: the APP-wide light / dark choice, applied by the engine
/// to every window when this returns - a restyle (colours only) for a window
/// whose `layout()` never read the mode. This page reads it (the
/// "System (dark)" note), and the segment is a controlled widget, so the
/// demo asks for its own rebuild as well.
extern "C" fn on_mode(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    let mode = match state.selected_index {
        1 => OptionDarkLightMode::Some(DarkLightMode::Light),
        2 => OptionDarkLightMode::Some(DarkLightMode::Dark),
        _ => OptionDarkLightMode::None,
    };
    info.set_mode(mode);
    match data.downcast_mut::<Showcase>() {
        Some(mut s) => {
            s.mode_index = state.selected_index;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

/// The theme segment: the APP theme (`CallbackInfo::set_theme`, every
/// window rebuilt in it - a theme may change a widget's DOM, so this is a
/// rebuild, never a restyle). The page reads it back in `layout()`, so the
/// debug server's `set_theme` and this segment are one switch.
extern "C" fn on_theme(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    info.set_theme(if state.selected_index == 1 { "flora" } else { "flat" });
    bump(&mut data)
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let s = match data.downcast_ref::<Showcase>() {
        Some(s) => (*s).clone(),
        None => return Dom::create_body(),
    };
    // The page's words in the language of this pass (asking for the language declares that this `layout()` depends on
    // it: a change of the system's language builds the page again, and every word below comes out in the new one).
    let w = Words::of(&info);
    // THE theme of this pass: the app theme (the toolbar's Flat / Flora, or
    // the debug server's `set_theme`); every widget below that has a theme
    // (`with_theme`) is built in it - flora for flora and its spins
    // ("flora:green").
    let app_theme = info.get_theme();
    let theme = if app_theme.as_str() == "flora" || app_theme.as_str().starts_with("flora:") {
        UiTheme::Flora
    } else {
        UiTheme::Flat
    };

    let inputs = section(
        &w.say("section-inputs"),
        vec![
            labelled(
                &w.say("label-textinput"),
                TextInput::create()
                    .with_text(s.text.clone())
                    .with_placeholder(w.say("placeholder-textinput"))
                    .with_on_text_input(data.clone(), on_text_input)
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-numberinput"),
                NumberInput::create(s.number)
                    .with_on_value_change(data.clone(), on_number)
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-textarea"),
                TextArea::create()
                    .with_text(s.textarea_text.clone())
                    .with_placeholder(w.say("placeholder-textarea"))
                    .with_on_text_input(data.clone(), on_textarea_input)
                    .with_on_focus_lost(
                        data.clone(),
                        on_textarea_focus_lost,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            captioned(
                &w.say("label-colorinput"),
                ColorInput::create(s.color)
                    .with_accessibility_name(w.say("name-accent-colour"))
                    .with_on_value_change(data.clone(), on_color)
                    .with_theme(theme)
                    .dom(),
            ),
            captioned(
                &w.say("label-slider"),
                Slider::create(s.slider_value, 0.0, 100.0)
                    .with_accessibility_name(w.say("label-slider"))
                    .with_on_value_change(
                        data.clone(),
                        on_slider,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            captioned(
                &w.say("label-switch"),
                Switch::create(s.switch_on)
                    .with_accessibility_name(w.say("label-switch"))
                    .with_on_toggle(
                        data.clone(),
                        on_switch,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
        ],
    );

    let selection = section(
        &w.say("section-selection"),
        vec![
            captioned(
                &w.say("label-checkbox"),
                CheckBox::create(s.checkbox_checked)
                    .with_accessibility_name(w.say("label-checkbox"))
                    .with_on_toggle(data.clone(), on_checkbox)
                    .with_theme(theme)
                    .dom(),
            ),
            captioned(
                &w.say("label-radiogroup"),
                RadioGroup::create(strs(&["Option A", "Option B", "Option C"]))
                    .with_accessibility_name(w.say("label-radiogroup"))
                    .with_selected_index(s.selected_radio)
                    .with_on_change(
                        data.clone(),
                        on_radio,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-segmented"),
                Segmented::create(w.strs(&["segment-day", "segment-week", "segment-month"]))
                    .with_selected_index(s.selected_segment)
                    .with_on_change(
                        data.clone(),
                        on_segmented,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-dropdown"),
                DropDown::create(w.strs(CHOICES))
                    .with_selected(s.selected_choice)
                    .with_on_choice_change(data.clone(), on_dropdown)
                    .with_theme(theme)
                    .dom()
                    // The overlays scenarios address it by this id: the text "Blue" is also a surface of the sidebar demo ("Blue jeans").
                    .with_id("dropdown"),
            ),
            // ComboBox has no widget theme (yet): the same look in both.
            labelled(
                &w.say("label-combobox"),
                ComboBox::create_with_items(w.strs(&["fruit-apple", "fruit-banana", "fruit-cherry", "fruit-date"]))
                    .with_placeholder(w.say("placeholder-combobox"))
                    .with_text(s.combo_text.clone())
                    .with_on_select(
                        data.clone(),
                        on_combobox,
                    )
                    .dom(),
            ),
        ],
    );

    let display = section(
        &w.say("section-display"),
        vec![
            labelled(
                &w.say("label-button"),
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row;")
                    .with_child(
                        Button::create(w.say("button-default"))
                            .with_on_click(data.clone(), on_button)
                            .with_theme(theme)
                            .dom()
                            .with_css("margin-right: 8px;"),
                    )
                    .with_child(
                        Button::with_type(w.say("button-primary"), ButtonType::Primary)
                            .with_theme(theme)
                            .dom()
                            .with_css("margin-right: 8px;"),
                    )
                    .with_child(
                        Button::with_type(w.say("button-danger"), ButtonType::Danger)
                            .with_theme(theme)
                            .dom(),
                    ),
            ),
            labelled(
                &w.say("label-badge"),
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row;")
                    .with_child(
                        Badge::with_kind(w.say("badge-new"), BadgeKind::Primary)
                            .with_theme(theme)
                            .dom()
                            .with_css("margin-right: 8px;"),
                    )
                    .with_child(
                        Badge::with_kind("OK", BadgeKind::Success)
                            .with_theme(theme)
                            .dom()
                            .with_css("margin-right: 8px;"),
                    )
                    .with_child(
                        Badge::with_kind("!", BadgeKind::Danger)
                            .with_theme(theme)
                            .dom(),
                    ),
            ),
            labelled(
                &w.say("label-chip"),
                Chip::with_kind("Rust", ChipKind::Primary)
                    .with_removable(true)
                    .with_on_remove(
                        data.clone(),
                        on_chip_remove,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-avatar"),
                Avatar::create("FS")
                    .with_size(AvatarSize::Large)
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-card"),
                Card::create(Dom::create_p_with_text(w.say("card-body")).with_css("margin: 0px;"))
                    .with_flex_grow(0.0)
                    .with_theme(theme)
                    .dom(),
            ),
            // A group box: the title names the group, the content is its own.
            captioned(
                &w.say("label-frame"),
                Frame::create(
                    w.say("frame-title"),
                    Dom::create_p_with_text(w.say("frame-body"))
                        .with_css("margin: 0px;"),
                )
                .with_flex_grow(0.0)
                .with_theme(theme)
                .dom(),
            ),
            labelled(&w.say("label-divider"), Divider::create().with_theme(theme).dom()),
            captioned(
                &w.say("label-progressbar"),
                ProgressBar::create(s.progress)
                    .with_accessibility_name(w.say("label-progressbar"))
                    .with_theme(theme)
                    .dom()
                    .with_css("width: 240px;"),
            ),
            // No colour of its own: each theme paints its native ink (flat's
            // ring in the desktop accent, flora's spokes in its ink).
            captioned(
                &w.say("label-spinner"),
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; align-items: center; gap: 24px;")
                    .with_child(spinner_sample(
                        &w.say("spinner-default"),
                        Spinner::create().with_theme(theme).dom(),
                    ))
                    .with_child(spinner_sample(
                        &w.say("spinner-spokes"),
                        Spinner::create()
                            .with_indicator(SpinnerStyle::Spokes)
                            .with_theme(theme)
                            .dom(),
                    ))
                    .with_child(spinner_sample(
                        &w.say("spinner-ring"),
                        Spinner::create()
                            .with_indicator(SpinnerStyle::Ring)
                            .with_theme(theme)
                            .dom(),
                    )),
            ),
        ],
    );

    let feedback = section(
        &w.say("section-feedback"),
        vec![
            labelled(
                &w.say("label-alert"),
                Alert::with_kind(w.say("alert-info"), AlertKind::Info)
                    .with_dismissible(true)
                    .with_on_dismiss(
                        data.clone(),
                        on_alert_dismiss,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            // The wrapper only listens for the hover that shows the tip; the
            // button inside is the control, named by its own text.
            captioned(
                &w.say("label-tooltip"),
                Tooltip::create(
                    Button::create(w.say("tooltip-button")).with_theme(theme).dom(),
                    w.say("tooltip-tip"),
                )
                .with_theme(theme)
                .dom(),
            ),
            labelled(
                &w.say("label-dialog"),
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; align-items: flex-start;")
                    .with_child(
                        Dialog::create(dialog_body(&data, &w, theme))
                            .with_title(w.say("dialog-delete-title"))
                            .with_invoker(
                                Button::with_type(w.say("dialog-delete-open"), ButtonType::Danger)
                                    .with_theme(theme)
                                    .dom(),
                            )
                            .with_modal(true)
                            .with_close_button(true)
                            .with_on_close(data.clone(), on_dialog_close)
                            .with_theme(theme)
                            .dom(),
                    )
                    .with_child(Dom::create_p_with_text(s.dialog_result.as_str()).with_css(
                        "font-size: 12px; color: system:secondary-text; margin-top: 6px;",
                    )),
            ),
        ],
    );

    let docking = section(
        &w.say("section-docking"),
        vec![labelled(
            &w.say("label-docking"),
            dock_zones(theme),
        )],
    );

    let notifications = notifications::notifications_section(&data, &s.notifications, theme, &w);
    let sounds = sounds::sounds_section(&data, &s.sounds, &info, theme, &w);
    let video_card = video::card(&s.video, theme);
    let menus = menus_section(&data, s.menu_status.as_str());
    let hotkey = hotkeys::hotkey_section(&data, &s.hotkey, &info, theme);
    let files = files_section(&data, &s.dropped, s.file_hovering, &w);
    let tabs = tabs_section(&data, &s.tabs, s.active_tab);
    let tab_looks = tab_looks::tab_looks_section(&data, &s.tab_looks, theme, &w);
    let materials = materials::materials_section(&data, &s.materials, theme);
    // `get_accessibility_preferences` declares that this `layout()` reads the user's settings: the page is
    // built again when one changes, and the readout of the section follows.
    let display_settings = {
        let p = info.get_accessibility_preferences();
        let scale = p
            .text_scale
            .into_option()
            .map_or_else(|| "unknown".to_string(), |scale| format!("{scale:.2}"));
        display_settings::display_settings_section(
            &data,
            &s.display,
            theme,
            &format!(
                "text scale {scale}; bold text {:?}; contrast {:?}; reduced motion {:?}; reduced \
                 transparency {:?}; differentiate without color {:?}",
                p.bold_text, p.contrast, p.reduced_motion, p.reduced_transparency, p.differentiate_without_color,
            ),
            // `get_locale` declares that this `layout()` depends on the language: a change of the
            // system's language builds the page again, and the Fluent keys come out in the new one.
            info.get_locale().as_str(),
            &w,
        )
    };
    let sidebar = sidebar::sidebar_section(&data, &s.sidebar, theme);
    // the grid's cells are the app's: they follow the text size this `layout()` reads (the page is built again when it changes)
    let icon_grids = icon_grids::icon_grid_section(
        &data,
        &s.icon_grids,
        theme,
        info.get_accessibility_preferences().text_scale.into_option().unwrap_or(1.0),
    );
    // `get_mode` DECLARES that this DOM depends on the light / dark the
    // window shows (the "System (dark)" note): a mode switch re-runs this
    // `layout()` rather than only re-styling the page.
    let bar = toolbar(&data, &w, s.mode_index, theme, info.get_mode());

    let navigation = section(
        &w.say("section-navigation"),
        vec![
            labelled(
                &w.say("label-breadcrumb"),
                Breadcrumb::create(w.strs(&["crumb-home", "crumb-library", "crumb-data"]))
                    .with_on_navigate(
                        data.clone(),
                        on_breadcrumb,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-pagination"),
                Pagination::create(s.current_page, 10)
                    .with_on_change(
                        data.clone(),
                        on_pagination,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-stepper"),
                Stepper::create(w.strs(&["step-cart", "step-shipping", "step-payment", "step-done"]))
                    .with_current_step(s.current_step)
                    .with_on_step_change(
                        data.clone(),
                        on_stepper,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-accordion"),
                Accordion::create_with_sections(vec![
                    AccordionSection {
                        title: w.say("accordion-what-title").into(),
                        content: Dom::create_p_with_text(w.say("accordion-what-body"))
                            .with_css("margin: 0px;"),
                        count: azul::option::OptionUsize::None,
                        is_open: s.accordion_open.first().copied().unwrap_or(true),
                    },
                    AccordionSection {
                        title: w.say("accordion-how-title").into(),
                        content: Dom::create_p_with_text(w.say("accordion-how-body"))
                            .with_css("margin: 0px;"),
                        count: azul::option::OptionUsize::None,
                        is_open: s.accordion_open.get(1).copied().unwrap_or(false),
                    },
                ])
                .with_on_toggle(
                    data.clone(),
                    on_accordion,
                )
                .with_theme(theme)
                .dom(),
            ),
        ],
    );

    let overlays = section(
        &w.say("section-overlays"),
        vec![
            labelled(
                &w.say("label-popover"),
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; align-items: flex-start;")
                    .with_child(
                        Dialog::create(Dom::create_p_with_text(w.say("popover-body")))
                        .with_title(w.say("popover-title"))
                        .with_invoker(Button::create(w.say("popover-open")).with_theme(theme).dom())
                        .with_closed_by(DialogClosedBy::Any)
                        .with_close_button(true)
                        .with_on_close(data.clone(), on_popover_close)
                        .with_theme(theme)
                        .dom(),
                    ),
            ),
            labelled(
                &w.say("label-dialog-field"),
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; align-items: flex-start;")
                    .with_child(
                        Dialog::create(rename_body(&data, &w, theme, s.rename_text.clone()))
                            .with_title(w.say("dialog-rename-title"))
                            .with_invoker(
                                Button::create(w.say("dialog-rename-open"))
                                    .with_theme(theme)
                                    .dom(),
                            )
                            .with_modal(true)
                            .with_close_button(true)
                            .with_theme(theme)
                            .dom(),
                    ),
            ),
            labelled(
                &w.say("label-splitpane"),
                SplitPane::create(
                    SplitDirection::Horizontal,
                    Dom::create_p_with_text(w.say("pane-left")).with_css("margin: 0px;"),
                    Dom::create_p_with_text(w.say("pane-right")).with_css("margin: 0px;"),
                )
                .with_ratio(s.split_ratio)
                .with_on_resize(
                    data.clone(),
                    on_splitpane,
                )
                .with_theme(theme)
                .dom()
                .with_css("height: 120px;"),
            ),
        ],
    );

    let datetime = section(
        &w.say("section-datetime"),
        vec![
            labelled(
                &w.say("label-datepicker"),
                DatePicker::create(s.date.year, s.date.month, s.date.day)
                    .with_on_change(
                        data.clone(),
                        on_datepicker,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
            labelled(
                &w.say("label-timepicker"),
                TimePicker::create(s.time.hour, s.time.minute)
                    .with_24h(s.time.is_24h)
                    .with_pm(s.time.is_pm)
                    .with_on_change(
                        data.clone(),
                        on_timepicker,
                    )
                    .with_theme(theme)
                    .dom(),
            ),
        ],
    );

    // Last on the page: every HTML input type, as widgets in a Form and as
    // raw HTML the engine turns into the same widgets.
    let every_input = forms::every_input_section(&data, &s.form, theme, &w);
    let raw_inputs = forms::raw_inputs_section(&data, &s.form, theme, &w);
    // The Outlook-style mail widgets.
    let mail = mail::mail_section(&data, &s.mail, theme, info.window_width_less_than(mail::COMPACT_WIDTH));
    // The wizard, settings and standard dialogs.
    let dialogs = dialogs::dialogs_section(&data, &s.dialogs, theme, &w);
    // The building blocks the apps share (rich text, selection, close guard, ...).
    let blocks = blocks::blocks_section(&data, &s.blocks, theme);

    let heading = Dom::create_h1_with_text(w.say("page-title")).with_css(
        "font-size: 26px; font-weight: bold; color: system:text; margin-top: 0px; \
         margin-bottom: 4px;",
    );
    // The count moves in place on a callback that changes nothing else the
    // page shows: its text carries a marker.
    let subtitle = Dom::create_p()
        .with_css(
            "font-size: 13px; color: system:secondary-text; margin-top: 0px; margin-bottom: 20px;",
        )
        .with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper(counter_words(&w, s.interactions))
                .with_marker(azul::option::OptionString::Some(azul::str::String::from(
                    COUNTER_MARKER,
                ))),
        );

    // The window is `NoTitle`: azul's own Titlebar draws the title row
    // (drag region, double-click, the traffic lights' room), as in every
    // azul app - the showcase shows the widget, not a hand-made copy of it.
    let titlebar = Titlebar::create(w.say("page-title")).dom();
    // On a simulated phone (the "A phone to try it on" buttons) the top of the page is the touch strip
    // IN the status bar's band, sliding around the camera, and the camera is a black dot over everything.
    let top = match tab_looks::phone_band(&info, &s.tab_looks) {
        Some(band) => tab_looks::phone_strip(&data, &s.tab_looks, theme, band),
        None => titlebar,
    };
    let camera = tab_looks::camera_dots(&info, &s.tab_looks);

    Dom::create_body()
        .with_menu_bar(menu_bar(&data))
        // Under flora the page is the desk the cards (leaves) lie on - the field paper
        // (`system:background`) is lighter than a leaf in flora.
        .with_css(
            "margin: 0; font-family: system:ui; color: system:text; background-color: \
             system:background; display: flex; flex-direction: column; height: 100%; \
             @theme(flora) { background-color: system:under-page-background; }",
        )
        .with_child(top)
        .with_child(bar)
        .with_child(
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: column; overflow-y: auto; flex-grow: 1; \
                     min-height: 0; padding: 24px;",
                )
                .with_child(heading)
                .with_child(subtitle)
                .with_child(inputs)
                .with_child(selection)
                .with_child(display)
                .with_child(video_card)
                .with_child(feedback)
                .with_child(notifications)
                .with_child(sounds)
                .with_child(menus)
                .with_child(hotkey)
                .with_child(files)
                .with_child(tabs)
                .with_child(tab_looks)
                .with_child(sidebar)
                .with_child(icon_grids)
                .with_child(materials)
                .with_child(display_settings)
                .with_child(docking)
                .with_child(navigation)
                .with_child(overlays)
                .with_child(datetime)
                .with_child(mail)
                .with_child(dialogs)
                .with_child(blocks)
                .with_child(every_input)
                .with_child(raw_inputs),
        )
        .with_child(camera)
}

/// THE way a section keeps what a widget reported: `put` writes it into the
/// showcase, the interaction counter goes up, the page is rebuilt. Every
/// section's callbacks go through it (no per-section copy).
pub(crate) fn keep(data: &mut RefAny, put: impl FnOnce(&mut Showcase)) -> Update {
    match data.downcast_mut::<Showcase>() {
        Some(mut s) => {
            put(&mut *s);
            s.interactions += 1;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

fn bump(data: &mut RefAny) -> Update {
    keep(data, |_| {})
}

/// The marker on the subtitle's text: the count of the callbacks fired.
const COUNTER_MARKER: &str = "callbacks-fired";

/// The subtitle's words at `count` callbacks, in the page's language.
fn counter_words(w: &Words, count: usize) -> String {
    w.say_with("page-subtitle", &[("count", i64::try_from(count).unwrap_or(i64::MAX))])
}

/// A callback that changed nothing the page shows but the count: the count
/// goes up in its text, in place - the page is not rebuilt for it. Without
/// the marked text (another window's page) it is rebuilt as before.
fn count_only(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let count = match data.downcast_mut::<Showcase>() {
        Some(mut s) => {
            s.interactions += 1;
            s.interactions
        }
        None => return Update::DoNothing,
    };
    match info
        .get_node_id_by_marker(azul::str::String::from(COUNTER_MARKER))
        .into_option()
    {
        Some(node) => {
            // The same message the layout pass says, in the window's language (the engine's `translate`).
            let words = words::said_in_callback(info, "page-subtitle", &[("count", i64::try_from(count).unwrap_or(i64::MAX))]);
            info.change_node_text(node, azul::str::String::from(words));
            Update::DoNothing
        }
        None => Update::RefreshDom,
    }
}

extern "C" fn on_button(mut data: RefAny, mut info: CallbackInfo) -> Update {
    count_only(&mut data, &mut info)
}
extern "C" fn on_checkbox(mut data: RefAny, _: CallbackInfo, state: CheckBoxState) -> Update {
    match data.downcast_mut::<Showcase>() {
        Some(mut s) => {
            s.checkbox_checked = state.checked;
            s.interactions += 1;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}
extern "C" fn on_dropdown(mut data: RefAny, _: CallbackInfo, choice: usize) -> Update {
    match data.downcast_mut::<Showcase>() {
        Some(mut s) => {
            s.selected_choice = choice;
            s.interactions += 1;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

extern "C" fn on_switch(mut data: RefAny, _: CallbackInfo, state: SwitchState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.switch_on = state.checked;
    }
    bump(&mut data)
}
extern "C" fn on_slider(mut data: RefAny, _: CallbackInfo, state: SliderState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.slider_value = state.value;
    }
    bump(&mut data)
}
extern "C" fn on_number(mut data: RefAny, _: CallbackInfo, state: NumberInputState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.number = state.number;
        s.interactions += 1;
    }
    Update::DoNothing
}

extern "C" fn on_text_input(
    mut data: RefAny,
    _: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.text = state.get_text().as_str().into();
        s.interactions += 1;
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_color(mut data: RefAny, _: CallbackInfo, state: ColorInputState) -> Update {
    match data.downcast_mut::<Showcase>() {
        Some(mut s) => {
            s.color = state.color;
            s.interactions += 1;
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}
extern "C" fn on_segmented(mut data: RefAny, _: CallbackInfo, state: SegmentedState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.selected_segment = state.selected_index;
    }
    bump(&mut data)
}
extern "C" fn on_radio(mut data: RefAny, _: CallbackInfo, state: RadioGroupState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.selected_radio = state.selected_index;
    }
    bump(&mut data)
}
extern "C" fn on_textarea_input(
    mut data: RefAny,
    _: CallbackInfo,
    state: TextAreaState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.textarea_text = state.get_text();
        s.interactions += 1;
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}
extern "C" fn on_textarea_focus_lost(
    mut data: RefAny,
    mut info: CallbackInfo,
    _: TextAreaState,
) -> Update {
    count_only(&mut data, &mut info)
}
extern "C" fn on_combobox(mut data: RefAny, _: CallbackInfo, state: ComboBoxState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.combo_text = state.text;
    }
    bump(&mut data)
}
extern "C" fn on_chip_remove(mut data: RefAny, mut info: CallbackInfo, _: ChipState) -> Update {
    count_only(&mut data, &mut info)
}
extern "C" fn on_alert_dismiss(mut data: RefAny, mut info: CallbackInfo, _: AlertState) -> Update {
    count_only(&mut data, &mut info)
}
/// The modal dialog's content: a message and two buttons that close it
/// with a return value (HTML `dialog.close(value)`).
fn dialog_body(data: &RefAny, w: &Words, theme: UiTheme) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(
            Dom::create_p_with_text(w.say("dialog-delete-body"))
                .with_css("color: system:text; margin-bottom: 16px;"),
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; justify-content: flex-end;")
                .with_child(
                    Button::create(w.say("dialog-keep"))
                        .with_on_click(data.clone(), on_dialog_keep)
                        .with_theme(theme)
                        .dom()
                        .with_css("margin-right: 8px;"),
                )
                .with_child(
                    Button::with_type(w.say("dialog-delete"), ButtonType::Danger)
                        .with_on_click(data.clone(), on_dialog_delete)
                        .with_theme(theme)
                        .dom(),
                ),
        )
}
/// The body of the rename dialog: a text field and two buttons (the dialog closes by itself; nothing is renamed).
fn rename_body(data: &RefAny, w: &Words, theme: UiTheme, text: azul::str::String) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(
            TextInput::create()
                .with_text(text)
                .with_placeholder(w.say("dialog-rename-field"))
                .with_accessibility_name(w.say("dialog-rename-field"))
                .with_on_text_input(data.clone(), on_rename_text_input)
                .with_theme(theme)
                .dom()
                .with_id("rename-field")
                .with_css("margin-bottom: 16px;"),
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; justify-content: flex-end;")
                .with_child(
                    Button::create(w.say("dialog-cancel"))
                        .with_on_click(RefAny::new(()), on_dialog_keep)
                        .with_theme(theme)
                        .dom()
                        .with_css("margin-right: 8px;"),
                )
                .with_child(
                    Button::with_type(w.say("dialog-rename"), ButtonType::Primary)
                        .with_on_click(RefAny::new(()), on_dialog_rename)
                        .with_theme(theme)
                        .dom(),
                ),
        )
}
/// What was typed into the rename dialog's field is kept in the page's state (see `Showcase::rename_text`).
extern "C" fn on_rename_text_input(
    mut data: RefAny,
    _: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.rename_text = state.get_text().as_str().into();
        s.interactions += 1;
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}
extern "C" fn on_dialog_rename(_data: RefAny, info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let _ = Dialog::close_from(info, hit, "rename");
    Update::DoNothing
}
extern "C" fn on_dialog_keep(_data: RefAny, info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let _ = Dialog::close_from(info, hit, "keep");
    Update::DoNothing
}
extern "C" fn on_dialog_delete(_data: RefAny, info: CallbackInfo) -> Update {
    let hit = info.get_hit_node();
    let _ = Dialog::close_from(info, hit, "delete");
    Update::DoNothing
}
/// The dialog closed - by a button, Escape or the close button: say how.
extern "C" fn on_dialog_close(mut data: RefAny, _: CallbackInfo, state: DialogState) -> Update {
    let how = if state.return_value.as_str().is_empty() {
        "Dismissed (Escape or \u{00D7}).".to_string()
    } else {
        format!("Closed with \u{201C}{}\u{201D}.", state.return_value.as_str())
    };
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.dialog_result = how.into();
    }
    bump(&mut data)
}
extern "C" fn on_accordion(mut data: RefAny, _: CallbackInfo, index: usize) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        if let Some(flag) = s.accordion_open.get_mut(index) {
            *flag = !*flag;
        }
    }
    bump(&mut data)
}
extern "C" fn on_breadcrumb(mut data: RefAny, mut info: CallbackInfo, _: BreadcrumbState) -> Update {
    count_only(&mut data, &mut info)
}
extern "C" fn on_pagination(mut data: RefAny, _: CallbackInfo, state: PaginationState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.current_page = state.current_page;
    }
    bump(&mut data)
}
extern "C" fn on_stepper(mut data: RefAny, _: CallbackInfo, state: StepperState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.current_step = state.current_step;
    }
    bump(&mut data)
}
extern "C" fn on_popover_close(mut data: RefAny, mut info: CallbackInfo, _: DialogState) -> Update {
    count_only(&mut data, &mut info)
}
extern "C" fn on_splitpane(mut data: RefAny, _: CallbackInfo, state: SplitPaneState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.split_ratio = state.ratio;
    }
    bump(&mut data)
}
extern "C" fn on_datepicker(mut data: RefAny, _: CallbackInfo, state: DatePickerState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.date = state;
    }
    bump(&mut data)
}
extern "C" fn on_timepicker(mut data: RefAny, _: CallbackInfo, state: TimePickerState) -> Update {
    if let Some(mut s) = data.downcast_mut::<Showcase>() {
        s.time = state;
    }
    bump(&mut data)
}

pub fn start() {
    let data = RefAny::new(Showcase {
        switch_on: true,
        slider_value: 40.0,
        number: 42.0,
        text: "".into(),
        textarea_text: "".into(),
        rename_text: "".into(),
        checkbox_checked: true,
        selected_radio: 0,
        selected_segment: 1,
        selected_choice: 2,
        progress: 65.0,
        current_page: 1,
        current_step: 1,
        interactions: 0,
        color: ColorU {
            r: 255,
            g: 87,
            b: 51,
            a: 255,
        },
        menu_status: "No menu item chosen yet.".into(),
        dropped: Vec::new(),
        file_hovering: false,
        tabs: vec![
            "main.rs".into(),
            "lib.rs".into(),
            "Cargo.toml".into(),
            "README.md".into(),
        ],
        active_tab: 0,
        drag_tab: usize::MAX,
        drag_over: usize::MAX,
        date: DatePickerState {
            year: 2026,
            month: 6,
            day: 23,
        },
        time: TimePickerState {
            hour: 14,
            minute: 30,
            is_pm: false,
            is_24h: true,
        },
        combo_text: "".into(),
        accordion_open: vec![true, false],
        split_ratio: 0.5,
        dialog_result: "Not opened yet.".into(),
        notifications: notifications::NotificationsDemo::probe(),
        sounds: sounds::SoundsDemo::default(),
        video: video::new_state(),
        hotkey: hotkeys::HotkeyDemo::default(),
        // Follow the desktop's light / dark (the toolbar's "System").
        mode_index: 0,
        form: forms::FormDemo::create(),
        mail: mail::MailDemo::create(),
        dialogs: dialogs::DialogsDemo::create(),
        blocks: blocks::BlocksDemo::create(),
        tab_looks: tab_looks::TabLooksDemo::default(),
        materials: materials::MaterialsDemo::default(),
        sidebar: sidebar::SidebarDemo::default(),
        display: display_settings::DisplayDemo::default(),
        icon_grids: icon_grids::IconGridDemo::create(),
    });
    // `None` follows the desktop - the default, spelled out: an app that
    // starts pinned passes `OptionDarkLightMode::Some(DarkLightMode::Dark)`.
    // The showcase starts in the Flora theme (the toolbar's Flat / Flora switch stays); the engine's own
    // default is Flat.
    let mut config = AppConfig::create()
        .with_mode(OptionDarkLightMode::None)
        .with_theme("flora");
    // The page's words (the chrome of the page, the "Language" block) in English and German: the window speaks the
    // system's language and follows it when it changes.
    config.fluent_locales = words::resources();
    let app = azlin_app_identity::this_app!().create_app(data, config);
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = "Azul Widget Showcase".into();
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    app.run(window);
}

#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn android_ctor() {
    start();
}
