//! The window's shared parts: the sidebar, the status bar, the pieces every page is built from
//! (cards, facts, badges, tables, fields, buttons, banners, the progress of a long command) and
//! the confirm of a plan.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, DataTableDataSourceCallbackType, DataTableOnEventCallbackType,
        DropDownOnChoiceChangeCallbackType, ModalOnCloseCallbackType, SegmentedOnChangeCallbackType,
        StandardDialogOnEventCallbackType, TextInputOnTextInputCallbackType,
    },
    dom::{AccessibilityInfo, AccessibilityRole, AttributeType, TabIndex},
    menu::{Menu, MenuItem, StringMenuItem},
    prelude::*,
    str::String as AzString,
    vec::{MenuItemVec, StringVec},
    widgets::{
        Button, ButtonType, DataTable, DataTableColumn, DataTableSortKind, DataTableView, DropDown,
        MessageBox, MessageBoxKind, Modal, Segmented, StatusBar, StatusBarSegment, TextInput,
    },
};

use azul_appkit::pieces::Clickable;

use crate::{
    act_ref, format, ids,
    l10n::{self, t, t_args, t_label, tr, Arg},
    jobs::QuitReason,
    local::{self, LocalState},
    look,
    model::{ActionDoc, Body, Failure},
    on_act, on_confirm_answer, on_confirm_closed, on_field, on_pick, on_recovery_closed, on_seg,
    on_quit_answer, on_quit_closed, on_stop_answer, on_stop_closed, on_table,
    pages::Page,
    recovery::RecoveryStep,
    table_cell, Act, AzCtl, Confirm, FieldRef, Job, Outcome, PickRef, Purpose, RowAct, Seg, SegRef, TableRef,
    TableRows, CONFIRM_BUTTON, CONFIRM_BUTTONS, QUIT_BUTTONS, QUIT_GO, QUIT_STAY, STOP_BUTTONS, STOP_GO,
    STOP_KEEP,
    forms::{Field, Toggle},
};

// ==== Small pieces ====

/// A run of text: data as it is, a key of the resources (`tr`) in the window's language.
#[must_use]
pub fn text(s: impl Into<AzString>) -> Dom {
    Dom::create_span_with_text(s)
}

/// `anchor` with a tooltip in `words`: the node's title, which azul shows in the OS tooltip
/// window once the pointer has rested on it for the system's hover time (as a browser shows a
/// title), and hides when the pointer leaves.
#[must_use]
pub fn tip_words(anchor: Dom, words: String) -> Dom {
    div(look::TIP_WRAP)
        .with_child(anchor)
        .with_attribute(AttributeType::Title(words.into()))
}

/// `dom` with `words` as its tooltip, when there are any.
fn titled(dom: Dom, words: Option<String>) -> Dom {
    match words {
        Some(w) => dom.with_attribute(AttributeType::Title(w.into())),
        None => dom,
    }
}

/// The words of a button's tooltip: the message `<label>-tip`, one sentence on what a click
/// does. A name, or a key the resources hold no tip for, has none.
#[must_use]
pub fn button_tip(label: &str) -> Option<String> {
    if !label.starts_with("azctl-") {
        return None;
    }
    let key = format!("{label}-tip");
    let words = t(&key);
    // a message the resources lack comes back as its key
    (words != key).then_some(words)
}

/// A tooltip (`key`: a key of the resources) on `anchor`.
#[must_use]
pub fn tip(anchor: Dom, key: &str) -> Dom {
    tip_words(anchor, t(key))
}

/// An (i) icon whose tooltip explains the thing it stands by, in the words of `key`.
#[must_use]
pub fn info(key: &str) -> Dom {
    tip(Dom::create_icon("info").with_css(look::INFO), key)
        .with_accessibility_assign(AccessibilityInfo::named(t(key), AccessibilityRole::Graphic))
        .with_tab_index(TabIndex::Auto)
}

/// `dom` (an icon beside words that name it) as decoration a screen reader skips.
#[must_use]
pub fn decorative(dom: Dom) -> Dom {
    dom.with_accessibility_info(AccessibilityInfo {
        role: AccessibilityRole::Nothing,
        ..AccessibilityInfo::default()
    })
}

/// A block of text with `css` (a `<p>` without the UA margin).
#[must_use]
pub fn para(s: impl Into<AzString>, css: &str) -> Dom {
    Dom::create_p_with_text(s).with_css(format!("margin: 0px; {css}"))
}

/// A `<div>` with `css`.
#[must_use]
pub fn div(css: &str) -> Dom {
    Dom::create_div().with_css(css)
}

/// The children side by side, centred on the cross axis, plus `css`.
#[must_use]
pub fn hrow(css: &str, children: Vec<Dom>) -> Dom {
    let mut row = Dom::create_div().with_css(format!(
        "display: flex; flex-direction: row; align-items: center; {css}"
    ));
    for c in children {
        row.add_child(c);
    }
    row
}

/// The children one under the other, plus `css`.
#[must_use]
pub fn vcol(css: &str, children: Vec<Dom>) -> Dom {
    let mut col = Dom::create_div().with_css(format!("display: flex; flex-direction: column; {css}"));
    for c in children {
        col.add_child(c);
    }
    col
}

/// The room between a row's left and right parts.
#[must_use]
pub fn spacer() -> Dom {
    div("flex-grow: 1;")
}

/// A badge's tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    /// The tone's colours.
    #[must_use]
    pub fn css(self) -> &'static str {
        match self {
            Tone::Ok => look::TONE_OK,
            Tone::Warn => look::TONE_WARN,
            Tone::Bad => look::TONE_BAD,
            Tone::Muted => look::TONE_MUTED,
        }
    }
}

/// A small rounded label in a tone.
#[must_use]
pub fn badge(label: impl Into<AzString>, tone: Tone) -> Dom {
    Dom::create_span_with_text(label).with_css(format!("{} {}", look::BADGE, tone.css()))
}

/// A sentence azctl said (a finding, a check, a warning) in a tone: a line that wraps.
#[must_use]
pub fn note(text: impl Into<AzString>, tone: Tone) -> Dom {
    para(text, &format!("{} {}", look::NOTE, tone.css()))
}

/// A card: a title band over its body (`title`: a key of the resources, or a name).
#[must_use]
pub fn card(title: &str, body: Dom) -> Dom {
    card_base(title, None, Vec::new(), body)
}

/// A card whose title band carries more (buttons, a badge) at its right.
#[must_use]
pub fn card_with(title: &str, head: Vec<Dom>, body: Dom) -> Dom {
    card_base(title, None, head, body)
}

/// A card with an (i) beside its title that explains it in the words of `help`.
#[must_use]
pub fn card_help(title: &str, help: &str, head: Vec<Dom>, body: Dom) -> Dom {
    card_base(title, Some(help), head, body)
}

fn card_base(title: &str, help: Option<&str>, head: Vec<Dom>, body: Dom) -> Dom {
    let mut band = div(look::CARD_HEAD).with_child(text(tr(title)));
    band.add_child(spacer());
    for h in head {
        band.add_child(h.with_css("margin-left: 6px;"));
    }
    // the (i) at the band's far edge, clear of the title and the buttons
    if let Some(key) = help {
        band.add_child(info(key).with_css("margin-left: 12px;"));
    }
    div(look::CARD)
        .with_child(band)
        .with_child(div(look::CARD_BODY).with_child(body))
}

/// Cards side by side, wrapping.
#[must_use]
pub fn card_row(cards: Vec<Dom>) -> Dom {
    let mut row = div(look::CARD_ROW);
    for c in cards {
        row.add_child(div(look::CARD_TILE).with_child(c));
    }
    row
}

/// Labels (keys of the resources) and their values.
#[must_use]
pub fn facts(rows: Vec<(&str, String)>) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    for (label, value) in rows {
        col.add_child(
            div(look::FACT_ROW)
                .with_child(para(tr(label), look::FACT_LABEL))
                .with_child(para(value, look::FACT_VALUE)),
        );
    }
    col
}

/// Labels and their values, both as words (a label that takes arguments).
#[must_use]
pub fn facts_words(rows: Vec<(String, String)>) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    for (label, value) in rows {
        col.add_child(
            div(look::FACT_ROW)
                .with_child(para(label, look::FACT_LABEL))
                .with_child(para(value, look::FACT_VALUE)),
        );
    }
    col
}

/// Labels (keys of the resources) and their values as DOM: a badge, a count that stands out.
#[must_use]
pub fn facts_dom(rows: Vec<(&str, Dom)>) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    for (label, value) in rows {
        col.add_child(
            div(look::FACT_ROW)
                .with_child(para(tr(label), look::FACT_LABEL))
                .with_child(div(look::FACT_VALUE).with_child(value)),
        );
    }
    col
}

/// A count: plain when it is nothing, in `tone` when there is something to look at.
#[must_use]
pub fn count_badge(n: i64, tone: Tone) -> Dom {
    if n == 0 {
        text("0")
    } else {
        badge(n.to_string(), tone)
    }
}

/// A big number under its caption, with its facts in rows under it.
#[must_use]
pub fn tile(caption: AzString, value: String, rows: Vec<(&str, Dom)>) -> Dom {
    vcol(
        "min-width: 0px;",
        vec![
            para(value, look::BIG),
            para(caption, "font-weight: 600; padding-bottom: 4px;"),
            facts_dom(rows),
        ],
    )
}

/// A big number under its caption.
#[must_use]
pub fn big(caption: AzString, value: String, detail: String) -> Dom {
    vcol(
        "min-width: 0px;",
        vec![
            para(value, look::BIG),
            para(caption, "font-weight: 600;"),
            para(detail, look::QUIET),
        ],
    )
}

/// A line of quiet text.
#[must_use]
pub fn quiet(s: impl Into<AzString>) -> Dom {
    para(s, look::QUIET)
}

/// `-` for nothing.
#[must_use]
pub fn or_dash(v: Option<&str>) -> String {
    match v {
        Some(x) if !x.is_empty() => x.to_string(),
        _ => "-".to_string(),
    }
}

// ==== Buttons, toggles, fields, segmented controls ====

/// A button doing `act` (`label`: a key of the resources, or a name), its tooltip the
/// label's tip ([`button_tip`]).
#[must_use]
pub fn button(label: &str, id_stem: &str, app: &RefAny, act: Act) -> Dom {
    command(label, ButtonType::Default, id_stem, app, act, button_tip(label))
}

/// [`button`] with tooltip words of its own (a tip that names the row it acts on).
#[must_use]
pub fn button_with_tip(label: &str, id_stem: &str, app: &RefAny, act: Act, words: String) -> Dom {
    command(label, ButtonType::Default, id_stem, app, act, Some(words))
}

/// The page's main button, its tooltip the label's tip.
#[must_use]
pub fn primary(label: &str, id_stem: &str, app: &RefAny, act: Act) -> Dom {
    command(label, ButtonType::Primary, id_stem, app, act, button_tip(label))
}

/// [`primary`] with tooltip words of its own.
#[must_use]
pub fn primary_with_tip(label: &str, id_stem: &str, app: &RefAny, act: Act, words: String) -> Dom {
    command(label, ButtonType::Primary, id_stem, app, act, Some(words))
}

/// A button with an icon before its label, its tooltip the label's tip.
#[must_use]
pub fn icon_button(label: &str, icon: &str, id_stem: &str, app: &RefAny, act: Act) -> Dom {
    titled(
        Button::create(l10n::label(label))
            .with_icon(icon)
            .with_on_click(act_ref(app, act), on_act as ButtonOnClickCallbackType)
            .dom()
            .with_id(ids::id(id_stem)),
        button_tip(label),
    )
}

/// A button of `kind` doing `act`, with `tip` as its tooltip.
fn command(label: &str, kind: ButtonType, id_stem: &str, app: &RefAny, act: Act, tip: Option<String>) -> Dom {
    titled(
        Button::create(l10n::label(label))
            .with_button_type(kind)
            .with_on_click(act_ref(app, act), on_act as ButtonOnClickCallbackType)
            .dom()
            .with_id(ids::id(id_stem)),
        tip,
    )
}

/// One of a row of choices doing `act`, shown pressed when it is the `picked` one (the Start's
/// presets).
#[must_use]
pub fn choice(label: &str, picked: bool, id_stem: &str, app: &RefAny, act: Act) -> Dom {
    Button::create(l10n::label(label))
        .with_toggled(picked)
        .with_on_click(act_ref(app, act), on_act as ButtonOnClickCallbackType)
        .dom()
        .with_id(ids::id(id_stem))
}

/// A button that cannot act now, and why (the button's tooltip and accessible description).
#[must_use]
pub fn unable(label: &str, why: &str, id_stem: &str) -> Dom {
    Button::create(l10n::label(label))
        .with_disabled(t_label(why))
        .dom()
        .with_id(ids::id(id_stem))
}

/// An on / off button.
#[must_use]
pub fn toggle(label: &str, on: bool, id_stem: &str, app: &RefAny, toggle: Toggle) -> Dom {
    let state = t(if on { "azctl-word-on" } else { "azctl-word-off" });
    Button::create(l10n::label(label))
        .with_toggled(on)
        .with_on_click(act_ref(app, Act::Toggle(toggle)), on_act as ButtonOnClickCallbackType)
        .dom()
        .with_id(ids::id(id_stem))
        .with_accessibility_name(t_args(
            "azctl-word-toggle-name",
            &[("label", Arg::from(t_label(label))), ("state", Arg::from(state))],
        ))
}

/// A field: its label over its text input, `width` px wide.
#[must_use]
pub fn field(
    label: &str,
    f: Field,
    s: &AzCtl,
    app: &RefAny,
    id_stem: &str,
    placeholder: &str,
    width: f32,
) -> Dom {
    div(look::FIELD)
        .with_child(para(tr(label), look::FIELD_LABEL))
        .with_child(
            TextInput::create()
                .with_text(s.forms.get(f))
                .with_placeholder(t_label(placeholder))
                .with_accessibility_name(t_label(label))
                .with_on_text_input(
                    RefAny::new(FieldRef {
                        app: app.clone(),
                        field: f,
                    }),
                    on_field as TextInputOnTextInputCallbackType,
                )
                .dom()
                .with_id(ids::id(id_stem))
                .with_css(format!("width: {width}px;")),
        )
}

/// A field whose value is picked from a list: its label over a DropDown of `choices` (the value,
/// the words shown), the field's value picked (else the first choice), `width` px wide.
#[must_use]
pub fn pick(
    label: &str,
    f: Field,
    choices: &[(String, String)],
    s: &AzCtl,
    app: &RefAny,
    id_stem: &str,
    width: f32,
) -> Dom {
    let current = s.forms.get(f);
    let selected = choices.iter().position(|(v, _)| v == current).unwrap_or(0);
    let words: Vec<AzString> = choices.iter().map(|(_, w)| AzString::from(w.as_str())).collect();
    div(look::FIELD)
        .with_child(para(tr(label), look::FIELD_LABEL))
        .with_child(
            DropDown::create(StringVec::from_vec(words))
                .with_selected(selected)
                .with_accessibility_name(t_label(label))
                .with_on_choice_change(
                    RefAny::new(PickRef {
                        app: app.clone(),
                        field: f,
                        values: choices.iter().map(|(v, _)| v.clone()).collect(),
                    }),
                    on_pick as DropDownOnChoiceChangeCallbackType,
                )
                .dom()
                .with_id(ids::id(id_stem))
                .with_css(format!("width: {width}px;")),
        )
}

/// A row of fields and buttons, each on the row's baseline.
#[must_use]
pub fn form_row(children: Vec<Dom>) -> Dom {
    let mut row = div(look::FORM_ROW);
    for c in children {
        row.add_child(div(look::FORM_ITEM).with_child(c));
    }
    row
}

/// A segmented control over `labels` (keys of the resources, or names).
#[must_use]
pub fn segmented(labels: &[&str], selected: usize, id_stem: &str, app: &RefAny, seg: Seg) -> Dom {
    Segmented::create(l10n::labels(labels))
        .with_selected_index(selected)
        .with_on_change(
            RefAny::new(SegRef {
                app: app.clone(),
                seg,
            }),
            on_seg as SegmentedOnChangeCallbackType,
        )
        .dom()
        .with_id(ids::id(id_stem))
}

// ==== Tables ====

/// A row of a simple table: its cells, what a click (or Enter) on it does, whether it is the
/// picked one.
pub struct Row {
    pub cells: Vec<Dom>,
    pub pick: Option<Act>,
    pub picked: bool,
    /// What a screen reader names the row.
    pub label: String,
    /// The cells' text when it is known: the context menu copies one.
    pub values: Vec<String>,
    /// The context menu's own items (words and the act), before the copies.
    pub menu: Vec<(String, Act)>,
}

impl Row {
    /// A row of text cells.
    #[must_use]
    pub fn texts(cells: Vec<String>) -> Self {
        let label = cells.join(", ");
        Self {
            cells: cells.iter().cloned().map(text).collect(),
            pick: None,
            picked: false,
            label,
            values: cells,
            menu: Vec::new(),
        }
    }

    /// The row's own context menu items.
    #[must_use]
    pub fn with_menu(mut self, items: Vec<(String, Act)>) -> Self {
        self.menu = items;
        self
    }

    /// The row acts on a click.
    #[must_use]
    pub fn picks(mut self, act: Act, picked: bool) -> Self {
        self.pick = Some(act);
        self.picked = picked;
        self
    }
}

/// A simple table: `cols` are the titles and their shares of the width (percent).
#[must_use]
pub fn table(id_stem: &str, cols: &[(&str, f32)], rows: Vec<Row>, app: &RefAny) -> Dom {
    let mut t = div(look::TABLE).with_id(ids::id(id_stem));
    let mut head = div(look::TABLE_HEAD);
    for (title, share) in cols {
        head.add_child(
            div(&format!("{} width: {share}%;", look::CELL)).with_child(text(tr(title))),
        );
    }
    t.add_child(head);
    if rows.is_empty() {
        t.add_child(div(look::TABLE_ROW).with_child(div(look::CELL).with_child(quiet(tr("azctl-word-none")))));
    }
    for row in rows {
        let Row {
            cells,
            pick,
            picked,
            label,
            values,
            menu,
        } = row;
        let mut css = look::TABLE_ROW.to_string();
        if pick.is_some() {
            css.push(' ');
            css.push_str(look::TABLE_ROW_PICK);
        }
        if picked {
            css.push(' ');
            css.push_str(look::TABLE_ROW_PICKED);
        }
        let mut r = Dom::create_div()
            .with_css(css)
            .with_context_menu(row_menu(cols, menu, &values, &label, pick.clone(), app));
        for (i, cell) in cells.into_iter().enumerate() {
            let share = cols.get(i).map_or(10.0, |c| c.1);
            let wrap = if i + 1 == cols.len() {
                look::CELL_WRAP
            } else {
                look::CELL
            };
            r.add_child(div(&format!("{wrap} width: {share}%;")).with_child(cell));
        }
        if let Some(act) = pick {
            // a row a click opens: a row of the table, its words its name
            r = r.clickable_as(&label, AccessibilityRole::Row, act_ref(app, act), on_act);
        }
        t.add_child(r);
    }
    t
}

/// What a right-click on a row offers: Open when a click opens it, the row's own items, then a
/// copy of the row and of each cell whose text is known.
fn row_menu(
    cols: &[(&str, f32)],
    own: Vec<(String, Act)>,
    values: &[String],
    label: &str,
    pick: Option<Act>,
    app: &RefAny,
) -> Menu {
    let mut items: Vec<MenuItem> = Vec::new();
    if let Some(act) = pick {
        items.push(menu_item(t("azctl-menu-open"), app, act));
    }
    for (words, act) in own {
        items.push(menu_item(words, app, act));
    }
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(menu_item(
        t("azctl-menu-copy-row"),
        app,
        Act::Copy {
            what: t("azctl-menu-row"),
            value: label.to_string(),
        },
    ));
    for (i, value) in values.iter().enumerate() {
        let Some((title, _)) = cols.get(i) else {
            break;
        };
        if title.is_empty() || value.is_empty() || value == "-" {
            continue;
        }
        let column = t(title);
        items.push(menu_item(
            t_args(
                "azctl-menu-copy-cell",
                &[("column", Arg::from(&column)), ("value", Arg::from(shorten(value)))],
            ),
            app,
            Act::Copy {
                what: column.clone(),
                value: value.clone(),
            },
        ));
    }
    Menu::create(MenuItemVec::from_vec(items))
}

/// A context menu item doing `act`.
#[must_use]
pub fn menu_item(words: String, app: &RefAny, act: Act) -> MenuItem {
    MenuItem::string(StringMenuItem::create(words).with_callback(act_ref(app, act), on_act))
}

/// A cell's text as a menu item shows it: its first line, at most 40 characters.
fn shorten(value: &str) -> String {
    let line = value.lines().next().unwrap_or("");
    let mut out: String = line.chars().take(40).collect();
    if line.chars().count() > 40 {
        out.push('\u{2026}');
    }
    out
}

/// What a node's row offers: its log, its disks.
#[must_use]
pub fn node_menu(node: &str) -> Vec<(String, Act)> {
    vec![
        (t("azctl-menu-node-log"), Act::LogsOf(node.to_string())),
        (t("azctl-menu-node-disks"), Act::DisksOf(node.to_string())),
    ]
}

/// The context menu of a DataTable: each item acts on the row the cursor is on.
#[must_use]
pub fn table_menu(app: &RefAny, table: &'static str, items: &[(&str, RowAct)]) -> Menu {
    let items: Vec<MenuItem> = items
        .iter()
        .map(|(key, what)| menu_item(t(key), app, Act::TableRow { table, what: *what }))
        .collect();
    Menu::create(MenuItemVec::from_vec(items))
}

/// A DataTable column: its title, its width in px, whether it holds numbers.
pub type Column<'a> = (&'a str, f32, bool);

/// azul's DataTable over `cells`, read-only, one Tab stop, the arrows on its rows; a header click
/// sorts it (again: Z to A, a third time: the app's order). Its view is the app's
/// (`AzCtl::tables`); when its rows change (a refetch, a follow line) the app says so and the
/// table orders the new rows by the view's sort (`rows_changed`).
#[must_use]
pub fn data_table(
    s: &AzCtl,
    app: &RefAny,
    table: &'static str,
    name: &str,
    cols: &[Column<'_>],
    cells: Vec<Vec<(String, f64)>>,
    viewport: (f32, f32),
) -> Dom {
    let columns: Vec<DataTableColumn> = cols
        .iter()
        .map(|(title, width, number)| {
            let kind = if *number {
                DataTableSortKind::Number
            } else {
                DataTableSortKind::Text
            };
            DataTableColumn::create(t_label(title), *width, kind).with_filterable(false)
        })
        .collect();
    let rows = u32::try_from(cells.len()).unwrap_or(u32::MAX);
    let view = s
        .tables
        .get(table)
        .cloned()
        .unwrap_or_else(DataTableView::create);
    DataTable::create(columns, rows)
        .with_id(ids::id(table))
        .with_accessibility_name(t_label(name))
        .with_view(view)
        .with_viewport(viewport.0.max(200.0), viewport.1.max(96.0))
        .with_read_only(true)
        .with_show_filter_row(false)
        .with_data_source(
            RefAny::new(TableRows { cells }),
            table_cell as DataTableDataSourceCallbackType,
        )
        .with_on_event(
            RefAny::new(TableRef {
                app: app.clone(),
                table,
            }),
            on_table as DataTableOnEventCallbackType,
        )
        .dom()
}

/// The width the page gives its content, px (the window less the sidebar and the padding).
#[must_use]
pub fn content_width(s: &AzCtl) -> f32 {
    (s.window.0 * (1.0 - crate::SIDEBAR_RATIO) - 48.0).max(320.0)
}

// ==== Meters ====

/// A fill meter: `fill` of the scale (1 = the target), ticks at `marks`, the fill in `tone`.
#[must_use]
pub fn meter(fill: f64, marks: &[f64], tone: Tone, label: &str) -> Dom {
    #[allow(clippy::cast_possible_truncation)] // a percentage
    let width = (fill.clamp(0.0, 1.0) * 100.0) as f32;
    let mut track = div(look::METER)
        .with_accessibility_assign(AccessibilityInfo::named(
            format!("{}: {}", t_label(label), format::percent(fill)),
            AccessibilityRole::ProgressBar,
        ))
        .with_child(div(&format!(
            "height: 100%; width: {width}%; {}",
            tone.css()
        )));
    for m in marks {
        #[allow(clippy::cast_possible_truncation)] // a percentage
        let at = (m.clamp(0.0, 1.0) * 100.0) as f32;
        track.add_child(div(&format!("{} left: {at}%;", look::METER_MARK)));
    }
    track
}

// ==== Banners and progress ====

/// An error document as a banner in plain words ([`crate::trouble::banner`]): a title that names
/// what could not be loaded, a second line only for a fact the title lacks, the one button that
/// helps (rebuild an outdated local database, open Setup), and azctl's own message only under
/// Details (`key` keeps its toggle). A run that stopped halfway lists what it had changed.
#[must_use]
pub fn error_banner(s: &AzCtl, app: &RefAny, key: &str, what: &str, f: &Failure) -> Dom {
    let b = crate::trouble::banner(what, f, s.env_or_dev());
    let mut head = vec![para(b.title, look::BANNER_TITLE), spacer()];
    if let Some(fix) = b.fix {
        head.push(fix_button(s, app, fix, key));
    }
    let open = s.details.contains(key);
    if !b.details.is_empty() {
        let label = if open { "azctl-trouble-hide-details" } else { "azctl-trouble-details" };
        head.push(button(label, &format!("{}-{}", ids::ERROR_DETAILS, slug_of(key)), app, Act::Details(key.to_string())));
    }
    let mut lines = vec![hrow("gap: 8px; align-items: center; flex-wrap: wrap;", head)];
    if !b.sentence.is_empty() {
        lines.push(para(b.sentence, "overflow-wrap: anywhere; user-select: text;"));
    }
    // a run that stopped halfway: what it had changed, and what is left to do by hand
    if !f.completed.is_empty() {
        let mut done = vcol("min-width: 0px;", Vec::new()).with_id(ids::id(ids::HALFWAY));
        done.add_child(para(tr("azctl-frame-halfway"), "font-weight: 600;"));
        for c in &f.completed {
            done.add_child(para(format!("\u{2022} {c}"), "overflow-wrap: anywhere;"));
        }
        if let Some(n) = f.next.as_deref().and_then(crate::model::next_words) {
            done.add_child(para(
                t_args("azctl-frame-finishes", &[("next", Arg::from(n))]),
                "overflow-wrap: anywhere;",
            ));
        }
        lines.push(done);
    }
    if open && !b.details.is_empty() {
        lines.push(para(b.details, &format!("{} overflow-wrap: anywhere; user-select: text;", look::QUIET)).with_id(ids::id(ids::ERROR_TEXT)));
    }
    vcol(&format!("{} {}", look::BANNER, look::BANNER_BAD), lines).with_id(ids::id(ids::ERROR))
}

/// A banner key as an id's tail.
fn slug_of(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// The button of a banner's `fix`: Rebuild (the local environment made anew for this version,
/// after its plan) or Open Setup at the control database or its tables.
fn fix_button(s: &AzCtl, app: &RefAny, fix: crate::trouble::Fix, key: &str) -> Dom {
    let id = format!("{}-{}", ids::ERROR_FIX, slug_of(key));
    match fix {
        crate::trouble::Fix::Rebuild => {
            if s.light().state.busy() {
                return unable(fix.label(), "azctl-light-busy", &id);
            }
            primary(fix.label(), &id, app, Act::LocalRebuild)
        }
        crate::trouble::Fix::OpenSetup => {
            let control = crate::setup::section_of("control").unwrap_or(0);
            primary(fix.label(), &id, app, Act::Section(Page::Setup, control))
        }
        crate::trouble::Fix::OpenTables => {
            let tables = crate::setup::section_of("tables").unwrap_or(0);
            primary(fix.label(), &id, app, Act::Section(Page::Setup, tables))
        }
    }
}

/// A findings banner: azctl ran and found problems.
#[must_use]
pub fn findings_banner(what: &str) -> Dom {
    vcol(
        &format!("{} {}", look::BANNER, look::BANNER_WARN),
        vec![
            para(
                t_args("azctl-frame-findings", &[("what", Arg::from(t_label(what)))]),
                look::BANNER_TITLE,
            ),
        ],
    )
    .with_id(ids::id(ids::FINDINGS))
}

/// The banner key of the outcome's Details toggle.
pub const OUTCOME_DETAILS: &str = "outcome";

/// The outcome's title, with the environment it ran on in front when the window shows another
/// one by now (a run that was started before the switch).
#[must_use]
pub fn outcome_title(s: &AzCtl, o: &Outcome) -> String {
    match &o.env {
        Some(env) if o.env != s.env => t_args(
            "azctl-outcome-on-env",
            &[("env", Arg::from(env.as_str())), ("title", Arg::from(o.title.as_str()))],
        ),
        _ => o.title.clone(),
    }
}

/// The last action's outcome on its page, with a Dismiss; azctl's own message of a failure only
/// under Details.
#[must_use]
pub fn outcome_banner(s: &AzCtl, o: &Outcome, app: &RefAny) -> Dom {
    let tone = if o.ok { look::BANNER_OK } else { look::BANNER_BAD };
    let open = s.details.contains(OUTCOME_DETAILS);
    let mut head = vec![para(outcome_title(s, o), look::BANNER_TITLE), spacer()];
    if !o.details.is_empty() {
        let label = if open { "azctl-trouble-hide-details" } else { "azctl-trouble-details" };
        head.push(button(
            label,
            &format!("{}-{}", ids::ERROR_DETAILS, OUTCOME_DETAILS),
            app,
            Act::Details(OUTCOME_DETAILS.to_string()),
        ));
    }
    head.push(button("azctl-frame-dismiss", ids::OUTCOME_DISMISS, app, Act::DismissOutcome));
    let mut col = vcol(&format!("{} {tone}", look::BANNER), vec![hrow("gap: 8px; align-items: center; flex-wrap: wrap;", head)])
        .with_id(ids::id(ids::OUTCOME));
    for l in &o.lines {
        col.add_child(para(l.clone(), "overflow-wrap: anywhere;"));
    }
    if open && !o.details.is_empty() {
        col.add_child(para(o.details.clone(), &format!("{} overflow-wrap: anywhere; user-select: text;", look::QUIET)).with_id(ids::id(ids::ERROR_TEXT)));
    }
    col
}

/// A running command's progress: its label, how long it runs, its last lines, Cancel.
#[must_use]
pub fn progress_panel(job: &Job, app: &RefAny) -> Dom {
    let secs = i64::try_from(job.started.elapsed().as_secs()).unwrap_or(i64::MAX);
    // a job asked to stop that has not ended (a change is waited for): it says so and offers no
    // second Cancel
    let stopping = job.stopping();
    let cancel_id = format!("{}-{}", ids::CANCEL, job.id);
    let cancel = if stopping {
        unable("azctl-frame-cancel", "azctl-frame-stopping-tip", &cancel_id)
    } else {
        button("azctl-frame-cancel", &cancel_id, app, Act::Cancel(job.id))
    };
    let mut col = vcol(
        look::PROGRESS,
        vec![hrow(
            "",
            vec![
                para(
                    t_args(
                        if stopping { "azctl-frame-stopping" } else { "azctl-frame-running" },
                        &[
                            ("label", Arg::from(job_name(job))),
                            ("duration", Arg::from(format::duration(secs))),
                        ],
                    ),
                    "font-weight: 600;",
                ),
                spacer(),
                cancel,
            ],
        )],
    )
    .with_id(ids::id(ids::PROGRESS))
    .with_accessibility_assign(AccessibilityInfo::named(
        t_args("azctl-frame-running-name", &[("label", Arg::from(job_name(job)))]),
        AccessibilityRole::Grouping,
    ));
    let lines = job.progress.lines();
    let skip = lines.len().saturating_sub(12);
    for l in lines.into_iter().skip(skip) {
        col.add_child(para(l, look::MONO));
    }
    col
}

// ==== The sidebar ====

/// A row's count: the open pages on Overview, the open alerts on Alerts (an alert when one is
/// critical), on Customers the overdue authority requests (an alert) or else the open reports;
/// `true` = alert.
fn nav_badge(s: &AzCtl, page: Page) -> Option<(String, bool)> {
    // a stopped local environment is no error: the light says it, and nothing of it can load
    let resting = s.env_kind().is_dev() && !s.light().state.runs();
    let failed = !resting && page.fetches(&s.filters).iter().any(|f| {
        s.slots
            .get(&f.key)
            .and_then(|slot| slot.error.as_ref())
            .is_some_and(|e| !(e.kind == azctl::api::kinds::NO_ENVIRONMENT && f.key.starts_with(crate::pages::LOCAL_SLOT_PREFIX)))
    });
    if failed {
        return Some(("!".to_string(), true));
    }
    match page {
        Page::Overview => match s.doc("status").map(|d| &d.body) {
            Some(Body::Status(st)) if !st.open_pages.is_empty() => {
                Some((st.open_pages.len().to_string(), true))
            }
            _ => None,
        },
        Page::Alerts => match s.doc("alerts").map(|d| &d.body) {
            Some(Body::Alerts(d)) => crate::alerts::nav_count(d),
            _ => None,
        },
        Page::Setup => crate::setup::nav_count(s),
        Page::Customers => {
            if let Some(Body::Authority(a)) = s.doc("authority").map(|d| &d.body) {
                if a.summary.overdue > 0 {
                    return Some((a.summary.overdue.to_string(), true));
                }
            }
            match s.doc("reports").map(|d| &d.body) {
                Some(Body::Reports(r)) => {
                    let open = r.reports.iter().filter(|x| x.status == "open").count();
                    (open > 0).then(|| (open.to_string(), false))
                }
                _ => None,
            }
        }
        _ => {
            let running = s.jobs.iter().filter(|j| j.page == page && j.long).count();
            (running > 0).then(|| ("\u{2026}".to_string(), false))
        }
    }
}

/// The light's tone.
#[must_use]
pub fn light_tone(state: LocalState) -> Tone {
    match state {
        LocalState::Running => Tone::Ok,
        LocalState::Degraded | LocalState::Starting | LocalState::Stopping => Tone::Warn,
        LocalState::Failed => Tone::Bad,
        LocalState::Stopped | LocalState::Down | LocalState::Unknown => Tone::Muted,
    }
}

/// The local environment's status light, in the sidebar on every page: the light and its words
/// (a click opens the Local environment page), Start or Stop right there, and "Use local
/// everywhere" (or "Back to default") while it runs. No shell command to copy: the buttons do it.
#[must_use]
pub fn local_light(app: &RefAny, light: &local::Light) -> Dom {
    let dot = div(&format!("{} {}", look::LED, light_tone(light.state).css()));
    // a caption over a few words: the sidebar is narrow (the whole sentence is the status bar's)
    let words = vcol(
        "flex-grow: 1; min-width: 0px;",
        vec![
            para(tr("azctl-light-caption"), look::LIGHT_CAPTION),
            para(light.short.clone(), look::LIGHT_TEXT),
        ],
    );
    let name = match &light.detail {
        Some(d) => t_args(
            "azctl-light-opens-detail",
            &[("text", Arg::from(&light.text)), ("detail", Arg::from(d))],
        ),
        None => t_args("azctl-light-opens", &[("text", Arg::from(&light.text))]),
    };
    // it goes to the Local environment page: a link
    let row = hrow(look::LIGHT_ROW, vec![dot, words])
        .with_id(ids::id(ids::LOCAL_LIGHT))
        .clickable_as(&name, AccessibilityRole::Link, act_ref(app, Act::Page(Page::Local)), on_act);
    // Start and Stop are here alone; connecting the apps to it is the Local page's
    let buttons = light_buttons(app, light.state);
    let mut col = vcol(look::LIGHT, vec![row]);
    if let Some(d) = &light.detail {
        col.add_child(para(d.clone(), look::LIGHT_DETAIL));
    }
    col.add_child(hrow("gap: 4px; flex-wrap: wrap; padding-top: 4px;", buttons));
    col
}

/// The light's buttons for `state` ([`local::light_buttons`]); while a start or a stop runs, a
/// Start that cannot act and why.
#[must_use]
pub fn light_buttons(app: &RefAny, state: LocalState) -> Vec<Dom> {
    use local::LightButton;
    if state.busy() {
        return vec![unable("azctl-light-start", "azctl-light-busy", ids::LOCAL_START)];
    }
    local::light_buttons(state)
        .into_iter()
        .map(|b| {
            let act = match b {
                LightButton::Start => Act::LocalUp,
                LightButton::Resume | LightButton::Restart => Act::LocalResume,
                LightButton::Stop => Act::LocalDown,
            };
            button(b.label(), b.id(), app, act)
        })
        .collect()
}

/// The sidebar: the environment (LIVE marked) in the window's title strip beside the window's
/// controls (`insets`), the local environment's light (its one Start and Stop; it opens the Local
/// environment page), the pages in a few groups ([`crate::pages::NAV`]), each page's sub-pages
/// under it.
#[must_use]
pub fn sidebar(s: &AzCtl, app: &RefAny, insets: azul_appkit::ui::TitleInsets) -> Dom {
    // the environment every command runs against: the switch itself, LIVE marked
    let choices = s.env_choices();
    let names: Vec<&str> = choices.iter().map(String::as_str).collect();
    let mut env_line = hrow(
        &look::title_strip(insets),
        vec![div(look::NO_DRAG).with_child(segmented(
            &names,
            s.env_index(&choices),
            ids::ENV_SIDEBAR,
            app,
            Seg::Env,
        ))],
    );
    if s.is_live() {
        env_line.add_child(div(look::PILL_ALERT).with_child(text(tr("azctl-sidebar-live"))));
    }
    let light = s.light();
    let head = vcol(look::SIDEBAR_HEAD, vec![local_light(app, &light)]);
    let mut list = div(look::SIDEBAR_LIST)
        .with_id(ids::id(ids::SIDEBAR))
        .with_accessibility_assign(AccessibilityInfo::named(t("azctl-sidebar-pages"), AccessibilityRole::Grouping));
    let marked = s.page.row();
    for (g, group) in crate::pages::NAV.iter().enumerate() {
        match group.title {
            Some(title) => list.add_child(para(tr(title), look::NAV_GROUP)),
            // the last group (Setup, Settings, Help) stands apart from the pages above it
            None if g > 0 => list.add_child(div(look::NAV_GROUP_GAP)),
            None => {}
        }
        for &page in group.pages {
            let current = page == marked;
            let css = if current {
                format!("{} {}", look::NAV_ROW, look::NAV_ROW_CURRENT)
            } else {
                look::NAV_ROW.to_string()
            };
            let name = if current {
                t_args("azctl-sidebar-shown", &[("page", Arg::from(t(page.title())))])
            } else {
                t(page.title())
            };
            // a row of the sidebar goes to its page: a link; its icon only decorates the words
            let mut row = Dom::create_div()
                .with_css(css)
                .with_id(ids::nav(page.name()))
                .with_child(decorative(Dom::create_icon(page.icon()).with_css(look::NAV_ICON)))
                .with_child(div(look::NAV_LABEL).with_child(text(tr(page.title()))))
                .clickable_as(&name, AccessibilityRole::Link, act_ref(app, Act::Page(page)), on_act);
            if let Some((count, alert)) = nav_badge(s, page) {
                row.add_child(div(if alert { look::PILL_ALERT } else { look::PILL }).with_child(text(count)));
            }
            list.add_child(row);
            // every page's sub-pages, the shown one marked: picking a page moves no row
            if let Some(rows) = section_rows(s, app, page) {
                list.add_child(rows);
            }
        }
    }
    div(look::SIDEBAR)
        .with_child(env_line)
        .with_child(head)
        .with_child(list)
}

/// The sub-pages of `page` as rows under its own (the shown one marked), then the pages the
/// sidebar lists as its parts ([`Page::guests`]); `None` for a page that is one piece. The group
/// carries the page's tab id: a script clicks a sub-page by its words inside it.
fn section_rows(s: &AzCtl, app: &RefAny, page: Page) -> Option<Dom> {
    let sections = page.sections();
    let guests = page.guests();
    if sections.is_empty() && guests.is_empty() {
        return None;
    }
    // the sub-page shown: this page's own, or the one another page's alias shows here
    let shown = match s.page {
        p if p == page => Some(s.filters.section(page)),
        p => p.alias(s.filters.section(p)).filter(|(host, _)| *host == page).map(|(_, i)| i),
    };
    let mut group = div(look::NAV_SUBLIST).with_id(ids::id(&page.tab_id()));
    for (i, section) in sections.iter().enumerate() {
        // a setup screen of a provider this environment does not use is not listed
        if page == Page::Setup && !crate::setup::section_shown(s, i) {
            continue;
        }
        let id = format!("nav-{}-{}", page.name(), section.name);
        group.add_child(sub_row(app, &id, section.title, shown == Some(i), Act::Section(page, i)));
    }
    for &(guest, section) in guests {
        let (id, title, act, current) = match section.and_then(|i| guest.sections().get(i).map(|x| (i, x))) {
            Some((i, x)) => (
                format!("nav-{}-{}", guest.name(), x.name),
                x.title,
                Act::Section(guest, i),
                s.page == guest && s.filters.section(guest) == i,
            ),
            None => (
                format!("nav-{}-{}", page.name(), guest.name()),
                guest.title(),
                Act::Page(guest),
                s.page == guest,
            ),
        };
        group.add_child(sub_row(app, &id, title, current, act));
    }
    Some(group)
}

/// One row under a page's own: its words (a key of the resources), marked when it shows.
fn sub_row(app: &RefAny, id: &str, title: &str, current: bool, act: Act) -> Dom {
    let css = if current {
        format!("{} {}", look::NAV_SUBROW, look::NAV_SUBROW_CURRENT)
    } else {
        look::NAV_SUBROW.to_string()
    };
    let name = if current {
        t_args("azctl-sidebar-shown", &[("page", Arg::from(t(title)))])
    } else {
        t(title)
    };
    Dom::create_div()
        .with_css(css)
        .with_id(ids::id(id))
        .with_child(div(look::NAV_LABEL).with_child(text(tr(title))))
        .clickable_as(&name, AccessibilityRole::Link, act_ref(app, act), on_act)
}

// ==== What a job is called ====

/// An action's name in words (`disk evacuate` is "Move data off a disk"): its label is azctl's
/// command path, which the window never shows. A label without words stays as it is.
#[must_use]
pub fn action_words(label: &str) -> String {
    let key = match label {
        "block order" => "azctl-job-block-order",
        "node provision" => "azctl-job-node-provision",
        "overflow up" => "azctl-job-overflow-up",
        "rollout start" => "azctl-job-rollout-start",
        "rollout halt" => "azctl-job-rollout-halt",
        "rollout resume" => "azctl-job-rollout-resume",
        "rollback" => "azctl-job-rollback",
        "disk evacuate" => "azctl-job-disk-evacuate",
        "disk rebalance" => "azctl-job-disk-rebalance",
        "secrets rotate" => "azctl-job-secrets-rotate",
        "secrets issuer-keys" => "azctl-job-secrets-issuer-keys",
        "revoke" => "azctl-job-revoke",
        "link unblock" => "azctl-job-link-unblock",
        "reports decide" => "azctl-job-reports-decide",
        "payments accept" => "azctl-job-payments-accept",
        "payments stop-mandate" => "azctl-job-payments-stop-mandate",
        "authority respond" => "azctl-job-authority-respond",
        "secrets anchor" => "azctl-job-secrets-anchor",
        "block rekey" => "azctl-job-block-rekey",
        "node token give" => "azctl-job-node-token-give",
        "dev down" => "azctl-job-dev-down",
        "dev drive delete" => "azctl-job-dev-drive-delete",
        "dev use-local" => "azctl-job-dev-use-local",
        "dev use-default" => "azctl-job-dev-use-default",
        "finance filed" => "azctl-job-finance-filed",
        "finance post" => "azctl-job-finance-post",
        "finance yearend" => "azctl-job-finance-yearend",
        "payments cash activate" => "azctl-job-payments-cash-activate",
        "payments cash reject" => "azctl-job-payments-cash-reject",
        "drives ban" => "azctl-job-drives-ban",
        "drives unban" => "azctl-job-drives-unban",
        "drives delete-objects" => "azctl-job-drives-delete-objects",
        "dns failover enable" => "azctl-job-dns-failover-enable",
        "dns failover disable" => "azctl-job-dns-failover-disable",
        "cert schedule" => "azctl-job-cert-schedule",
        "vswitch set" => "azctl-job-vswitch-set",
        "dns forget" => "azctl-job-dns-forget",
        "prices apply" => "azctl-job-prices-apply",
        "prices schedule" => "azctl-job-prices-schedule",
        "prices draft seed" => "azctl-job-prices-draft-seed",
        "prices draft compute" => "azctl-job-prices-draft-compute",
        "server add" => "azctl-job-server-add",
        "server drain" => "azctl-job-server-drain",
        "server remove" => "azctl-job-server-remove",
        "disk replace" => "azctl-job-disk-replace",
        "map apply" => "azctl-job-map-apply",
        "disk burnin" => "azctl-job-disk-burnin",
        "disk burnin-abort" => "azctl-job-disk-burnin-abort",
        "disk compact" => "azctl-job-disk-compact",
        "secrets init" => "azctl-job-secrets-init",
        "image activate" => "azctl-job-image-activate",
        "image retire" => "azctl-job-image-retire",
        "image gc" => "azctl-job-image-gc",
        "offsite repair" => "azctl-job-offsite-repair",
        "bucket sweep" => "azctl-job-bucket-sweep",
        "disk weight" => "azctl-job-disk-weight",
        "disk state" => "azctl-job-disk-state",
        "dev disk evacuate" => "azctl-job-dev-disk-evacuate",
        "dev disk add" => "azctl-job-dev-disk-add",
        "dev node add" => "azctl-job-dev-node-add",
        "dev drive create" => "azctl-job-dev-drive-create",
        "dev open-azdrive" => "azctl-job-dev-open-azdrive",
        "dev up" => "azctl-job-dev-up",
        "dev stack up" => "azctl-job-dev-stack-up",
        "dev stack down" => "azctl-job-dev-stack-down",
        "dev stack wipe" => "azctl-job-dev-stack-wipe",
        "dev stack restart" => "azctl-job-dev-stack-restart",
        "dev stack check" => "azctl-job-dev-stack-check",
        "dev stack open-azdrive" => "azctl-job-dev-stack-open-azdrive",
        "alerts mute" => "azctl-job-alerts-mute",
        "alerts silence expire" => "azctl-job-alerts-silence-expire",
        "alerts test" => "azctl-job-alerts-test",
        "alerts unmute" => "azctl-job-alerts-unmute",
        "config set" => "azctl-job-config-set",
        "disk compact --abort" => "azctl-job-disk-compact-abort",
        "providers set" => "azctl-job-providers-set",
        "image import-ci" => "azctl-job-image-import-ci",
        "image reproduce" => "azctl-job-image-reproduce",
        "image sign" => "azctl-job-image-sign",
        "image upload" => "azctl-job-image-upload",
        "image verify" => "azctl-job-image-verify",
        "repair now" => "azctl-job-repair-now",
        "repair pause" => "azctl-job-repair-pause",
        "repair resume" => "azctl-job-repair-resume",
        "scrub start" => "azctl-job-scrub-start",
        "server confirm" => "azctl-job-server-confirm",
        "reports add" => "azctl-job-reports-add",
        "authority add" => "azctl-job-authority-add",
        l if l.starts_with("setup ") => return crate::setup::action_words(l),
        // the go-live screens' changes have words of their own
        _ => return crate::golive::action_words(label).unwrap_or_else(|| label.to_string()),
    };
    t(key)
}

/// The title of an action's confirm: its words and "check the plan".
#[must_use]
pub fn confirm_title(label: &str) -> String {
    t_args("azctl-confirm-title", &[("what", Arg::from(action_words(label)))])
}

/// What a running job is called on screen: a fetch by its page, the follow of the events, an
/// action by its words (its plan marked as one).
#[must_use]
pub fn job_name(job: &Job) -> String {
    match &job.purpose {
        // a call of the Go-live page the operator started says what it does
        Purpose::Fetch { key } if crate::golive::job_words(key).is_some() => {
            crate::golive::job_words(key).unwrap_or_default()
        }
        Purpose::Fetch { .. } => t_args(
            "azctl-job-fetching",
            &[("page", Arg::from(t(job.page.title())))],
        ),
        Purpose::Follow => t("azctl-job-follow"),
        Purpose::Plan(r) => t_args(
            "azctl-job-planning",
            &[("what", Arg::from(action_words(r.label())))],
        ),
        Purpose::Run(r) => action_words(r.label()),
        Purpose::Submit { label } => action_words(label),
    }
}

// ==== The status bar ====

/// The status bar: the environment, the azctl binary, what runs, the last word.
#[must_use]
pub fn status_bar(s: &AzCtl) -> Dom {
    // the light's own poll is no news
    let poll = crate::pages::QUICK.join(" ");
    let names: Vec<String> = s
        .jobs
        .iter()
        .filter(|j| j.label != poll)
        .map(job_name)
        .collect();
    let running = if names.is_empty() {
        t("azctl-status-idle")
    } else {
        t_args("azctl-status-running", &[("jobs", Arg::from(names.join(", ")))])
    };
    // the environment, the azctl and the light stand in the sidebar: here what runs and the
    // last word only
    let mut segments = vec![StatusBarSegment::create(running)];
    if s.is_live() {
        segments.insert(0, StatusBarSegment::create(t("azctl-status-live")).with_icon("warning"));
    }
    if !s.notice.is_empty() {
        segments.push(StatusBarSegment::create(s.notice.clone()));
    }
    StatusBar::create(segments).dom()
}

// ==== The confirm ====

/// What the confirm says under the plan's summary: what it costs or destroys (LIVE first),
/// azctl's warnings, then the line over the numbered steps - paragraphs, `\n\n` apart.
#[must_use]
pub fn confirm_text(plan: &ActionDoc, live: bool) -> String {
    let mut what = Vec::new();
    if live {
        what.push(t("azctl-confirm-live"));
    }
    if plan.costs_money {
        what.push(t("azctl-confirm-costs"));
    }
    if plan.destructive {
        what.push(t("azctl-confirm-destructive"));
    }
    let mut paragraphs = Vec::new();
    if !what.is_empty() {
        paragraphs.push(what.join(" "));
    }
    for w in &plan.warnings {
        paragraphs.push(t_args("azctl-confirm-before", &[("warning", Arg::from(w))]));
    }
    if !plan.steps.is_empty() {
        paragraphs.push(t("azctl-confirm-steps"));
    }
    paragraphs.join("\n\n")
}

/// Why the confirm's Confirm wears the danger face, as a screen reader hears it: what the plan
/// costs or destroys, or that it runs on LIVE. `None`: it does neither, and Confirm is the plain
/// primary button.
#[must_use]
pub fn confirm_warning(plan: &ActionDoc, live: bool) -> Option<String> {
    let mut what = Vec::new();
    if plan.costs_money {
        what.push(t("azctl-confirm-warn-costs"));
    }
    if plan.destructive {
        what.push(t("azctl-confirm-warn-destructive"));
    }
    if live {
        what.push(t("azctl-confirm-warn-live"));
    }
    match what.as_slice() {
        [] => None,
        [one] => Some(t_args("azctl-confirm-warn-one", &[("what", Arg::from(one))])),
        [rest @ .., last] => Some(t_args(
            "azctl-confirm-warn-many",
            &[("rest", Arg::from(rest.join(", "))), ("last", Arg::from(last))],
        )),
    }
}

/// The confirm's last line: where the action runs (never the command line it would be in a
/// terminal: AzCtl runs it itself).
#[must_use]
pub fn confirm_detail(env: &str) -> String {
    t_args("azctl-confirm-env", &[("env", Arg::from(env))])
}

/// Whether the confirm's plan runs against the LIVE environment: the one it was made on.
#[must_use]
pub fn confirm_is_live(c: &Confirm) -> bool {
    c.env.as_deref().is_some_and(|e| azctl::api::Env::of(e).is_live())
}

/// The plan's confirm: azul's MessageBox in a Modal - the summary (LIVE: when it is), what it
/// costs or destroys, the warnings, the steps numbered, the environment it runs on. Confirm runs it with
/// `--yes` (in the danger face when it costs money, cannot be undone or runs on LIVE); Cancel (and
/// Escape, and the close button) runs nothing.
#[must_use]
pub fn confirm_dom(s: &AzCtl, c: &Confirm, app: &RefAny) -> Dom {
    let plan = &c.plan;
    // by the environment the plan was made on, not the one the window shows when it is drawn
    let live = confirm_is_live(c);
    let title = if live {
        t_args("azctl-confirm-live-title", &[("summary", Arg::from(&plan.summary))])
    } else {
        plan.summary.clone()
    };
    let warning = confirm_warning(plan, live);
    let kind = if warning.is_some() {
        MessageBoxKind::Warning
    } else {
        MessageBoxKind::Question
    };
    let steps: Vec<AzString> = plan.steps.iter().map(|x| AzString::from(x.as_str())).collect();
    let mut message = MessageBox::create(kind, title, confirm_text(plan, live))
        .with_steps(StringVec::from_vec(steps))
        .with_detail(confirm_detail(c.env.as_deref().unwrap_or(s.env_or_dev())))
        .with_buttons(l10n::labels(&CONFIRM_BUTTONS), CONFIRM_BUTTON)
        .with_on_event(app.clone(), on_confirm_answer as StandardDialogOnEventCallbackType);
    if let Some(w) = warning {
        message = message.with_destructive_button(CONFIRM_BUTTON, w);
    }
    Modal::create(message.dom().with_id(ids::id(ids::CONFIRM)))
        .with_title(confirm_title(c.request.label()))
        .with_open(true)
        .with_on_close(app.clone(), on_confirm_closed as ModalOnCloseCallbackType)
        .dom()
}

/// The question before a running change is stopped (Cancel or Escape on it): what stopping
/// means for it, Keep running (the default) or Stop. None while no question is open.
#[must_use]
pub fn stop_dom(s: &AzCtl, app: &RefAny) -> Option<Dom> {
    let job = s.jobs.iter().find(|j| Some(j.id) == s.stop_ask)?;
    let name = job_name(job);
    let message = MessageBox::create(
        MessageBoxKind::Warning,
        t_args("azctl-stop-title", &[("label", Arg::from(name.clone()))]),
        t("azctl-stop-text"),
    )
    .with_buttons(l10n::labels(&STOP_BUTTONS), STOP_KEEP)
    .with_destructive_button(STOP_GO, t("azctl-stop-warn"))
    .with_on_event(app.clone(), on_stop_answer as StandardDialogOnEventCallbackType);
    Some(
        Modal::create(message.dom().with_id(ids::id(ids::STOP)))
            .with_title(t_args("azctl-stop-title", &[("label", Arg::from(name))]))
            .with_open(true)
            .with_on_close(app.clone(), on_stop_closed as ModalOnCloseCallbackType)
            .dom(),
    )
}

/// The question over a close that would lose something: what it loses, Keep open (the default)
/// or Quit. None while no question is open.
#[must_use]
pub fn quit_dom(s: &AzCtl, app: &RefAny) -> Option<Dom> {
    if !s.quit_asked {
        return None;
    }
    let text = match s.quit_reason()? {
        QuitReason::RecoveryKey => t("azctl-quit-key"),
        QuitReason::Running(label) => t_args("azctl-quit-running", &[("label", Arg::from(label))]),
    };
    let message = MessageBox::create(MessageBoxKind::Warning, t("azctl-quit-title"), text)
        .with_buttons(l10n::labels(&QUIT_BUTTONS), QUIT_STAY)
        .with_destructive_button(QUIT_GO, t("azctl-quit-warn"))
        .with_on_event(app.clone(), on_quit_answer as StandardDialogOnEventCallbackType);
    Some(
        Modal::create(message.dom().with_id(ids::id(ids::QUIT)))
            .with_title(t("azctl-quit-title"))
            .with_open(true)
            .with_on_close(app.clone(), on_quit_closed as ModalOnCloseCallbackType)
            .dom(),
    )
}

/// The recovery key's step after `secrets init` made a new identity: what the key is for, the
/// key in mono type with Copy and Save to file, the tick "I stored it somewhere safe", and Close,
/// which acts only once the tick is on. The window's close button does the same as Close.
#[must_use]
pub fn recovery_dom(r: &RecoveryStep, app: &RefAny) -> Dom {
    let close = if r.can_close() {
        primary("azctl-recovery-close", ids::RECOVERY_CLOSE, app, Act::RecoveryClose)
    } else {
        unable("azctl-recovery-close", "azctl-recovery-close-first", ids::RECOVERY_CLOSE)
    };
    let body = vcol(
        "gap: 10px; padding: 16px; max-width: 560px;",
        vec![
            para(tr("azctl-recovery-text"), look::FIELD_LABEL),
            quiet(t_args(
                "azctl-recovery-public-key",
                &[("key", Arg::from(r.public_key.as_str()))],
            )),
            para(r.key.expose().to_string(), look::MONO).with_id(ids::id(ids::RECOVERY_KEY)),
            form_row(vec![
                icon_button("azctl-recovery-copy", "content_copy", ids::RECOVERY_COPY, app, Act::RecoveryCopy),
                icon_button("azctl-recovery-save", "save", ids::RECOVERY_SAVE, app, Act::RecoverySave),
            ]),
            form_row(vec![
                choice("azctl-recovery-stored", r.stored, ids::RECOVERY_STORED, app, Act::RecoveryStored),
                close,
            ]),
        ],
    )
    .with_id(ids::id(ids::RECOVERY));
    Modal::create(body)
        .with_title(t("azctl-recovery-title"))
        .with_open(true)
        .with_on_close(app.clone(), on_recovery_closed as ModalOnCloseCallbackType)
        .dom()
}

#[cfg(test)]
#[path = "tests/ui_tests.rs"]
mod tests;
