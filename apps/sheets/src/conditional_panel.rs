//! HOME > Styles > Rules: the drawer at the right of the grid that makes a conditional format as a function. From the top: the code field
//! (azul's `CodeView`, monospace 13 px, eight lines tall) holding the function of the rule, the heading "Style: Warning" (the name the
//! function returns) with the properties of that style as option rows (the fill and the text color, a row of swatches each), the list
//! "Rules on this sheet" (the range at the left, the first line of the function at the right) and, in the foot, Apply and Delete.
//!
//! The text of a rule is kept with the rule ([`RuleText`], in the workbook's sidecar). Evaluation is the engine's: a function of the simple
//! form `if value > 250: return "Warning"` (`>`, `>=`, `<`, `<=` or `==` and a number, [`rule_of`]) is the comparison rule it says and
//! IronCalc colors the cells with the fill and the text color of the swatches; any other text is kept and not evaluated.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, CodeViewDataSourceCallbackType, CodeViewOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Button, ButtonType, CodeView, CodeViewEvent, CodeViewEventKind, CodeViewLine, CodeViewMark, CodeViewSpan, CodeViewView},
};
use azul_appkit::{
    drawer::{delete_button, option_row},
    edit_line::plain_toggle,
    l10n::{self, t, t_args, t_text, Arg},
};
use serde::{Deserialize, Serialize};

use crate::{
    a1_area,
    engine::{CellArea, CondLook, CondRule, ConditionalFormat},
    fetch_if_needed, go_to, ids, run, to_range, with_app,
    worker::Command,
    AppState,
};

/// The function the code field starts with.
pub const TEMPLATE: &str = "def style(value):\n    if value > 250:\n        return \"Warning\"\n    return None";

/// The lines the code field shows, and the height of one in px.
const CODE_LINES: u32 = 8;
const LINE_PX: f32 = 20.0;
/// The most bytes the text of a rule has.
pub const CODE_MAX: usize = 2000;
/// The most texts a workbook keeps: the oldest go first.
pub const TEXTS_MAX: usize = 200;
/// The room at each side of the code field, px.
const SIDE_PX: u32 = 12;

/// The panel's choices while it is open.
#[derive(Clone, Debug, PartialEq)]
pub struct CondDraft {
    /// The function in the code field.
    pub code: String,
    /// The cursors and the scroll of the code field.
    pub view: CodeViewView,
    /// An index into [`CondLook::FILLS`].
    pub fill: usize,
    /// An index into [`CondLook::INKS`].
    pub ink: usize,
}

impl Default for CondDraft {
    fn default() -> Self {
        Self { code: String::from(TEMPLATE), view: CodeViewView::create(), fill: 0, ink: 0 }
    }
}

impl CondDraft {
    /// The look the swatches make.
    #[must_use]
    pub const fn look(&self) -> CondLook {
        CondLook::of(self.fill, self.ink)
    }
}

/// The function of a rule, kept with the rule: the area it was made for (1-based) and its text. `live` is whether the engine evaluates it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleText {
    pub sheet: u32,
    pub row: i32,
    pub column: i32,
    pub width: i32,
    pub height: i32,
    pub text: String,
    pub live: bool,
}

impl RuleText {
    /// The text `text` of the rule over `area`.
    #[must_use]
    pub fn of(area: CellArea, text: &str, live: bool) -> Self {
        Self { sheet: area.sheet, row: area.row, column: area.column, width: area.width, height: area.height, text: text.to_string(), live }
    }

    /// The area the rule is over.
    #[must_use]
    pub const fn area(&self) -> CellArea {
        CellArea { sheet: self.sheet, row: self.row, column: self.column, width: self.width, height: self.height }
    }
}

/// `entry` is kept: the text of the same area is replaced, the oldest texts go past [`TEXTS_MAX`].
pub fn keep(texts: &mut Vec<RuleText>, entry: RuleText) {
    texts.retain(|t| t.area() != entry.area());
    texts.push(entry);
    if texts.len() > TEXTS_MAX {
        let extra = texts.len() - TEXTS_MAX;
        texts.drain(..extra);
    }
}

/// The texts over `area` are forgotten (the rules over it are cleared).
pub fn forget(texts: &mut Vec<RuleText>, area: CellArea) {
    texts.retain(|t| !(t.sheet == area.sheet && t.area().overlaps(&area)));
}

// ==== The function ====

/// The text of a string literal at the start of `text` ("Warning" or 'Warning') and what follows its closing quote.
fn quoted(text: &str) -> Option<(String, &str)> {
    let quote = text.chars().next().filter(|c| matches!(*c, '"' | '\''))?;
    let inner = &text[1..];
    let end = inner.find(quote)?;
    (end > 0).then(|| (inner[..end].to_string(), &inner[end + 1..]))
}

/// The name a function returns: the first string literal after a `return`.
#[must_use]
pub fn style_name(code: &str) -> Option<String> {
    let mut rest = code;
    while let Some(at) = rest.find("return ") {
        rest = &rest[at + "return ".len()..];
        if let Some((name, _)) = quoted(rest.trim_start()) {
            return Some(name);
        }
    }
    None
}

/// The comparison `value > 250` says: the operator and a plain number.
fn comparison(condition: &str) -> Option<CondRule> {
    let rest = condition.trim().strip_prefix("value")?.trim_start();
    let (op, number) = [">=", "<=", "==", ">", "<"].iter().find_map(|op| rest.strip_prefix(*op).map(|n| (*op, n.trim())))?;
    let plain = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-'));
    if !plain || number.parse::<f64>().is_err() {
        return None;
    }
    let number = number.to_string();
    Some(match op {
        ">" => CondRule::GreaterThan(number),
        ">=" => CondRule::GreaterOrEqual(number),
        "<" => CondRule::LessThan(number),
        "<=" => CondRule::LessOrEqual(number),
        _ => CondRule::EqualTo(number),
    })
}

/// The rule a function of the simple form is, and the name it returns: `def style(value):`, then `if value > N:` (the comparison is one of
/// `>`, `>=`, `<`, `<=`, `==`; N a number) with `return "Name"` on its line or the next, and at most `return None` after it. Blank lines,
/// comments and the indentation do not matter. `None` for any other text.
#[must_use]
pub fn rule_of(code: &str) -> Option<(CondRule, String)> {
    let mut lines = code.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let def = lines.next()?;
    if !(def.starts_with("def ") && def.ends_with(':') && def.contains("(value)")) {
        return None;
    }
    let (condition, same_line) = lines.next()?.strip_prefix("if ")?.split_once(':')?;
    let rule = comparison(condition)?;
    let same_line = same_line.trim();
    let returned = if same_line.is_empty() { lines.next()? } else { same_line };
    let (name, rest) = quoted(returned.strip_prefix("return")?.trim())?;
    if !rest.trim().is_empty() {
        return None;
    }
    match lines.next() {
        None | Some("return None" | "return") => {}
        Some(_) => return None,
    }
    lines.next().is_none().then_some((rule, name))
}

/// The first line of the function worth showing in the list: the line after the `def` line (what the function tests), else the first.
#[must_use]
pub fn first_line(code: &str) -> String {
    let mut lines = code.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    if first.starts_with("def ") {
        lines.next().unwrap_or(first).to_string()
    } else {
        first.to_string()
    }
}

/// `insert` replaces the text from (`start_line`, `start_column`) to (`end_line`, `end_column`): lines from 0, columns in bytes of the line, a
/// place past the end of its line or the text is its end. The text never grows past [`CODE_MAX`] bytes.
pub fn replace(text: &mut String, start: (u32, u32), end: (u32, u32), insert: &str) {
    let offset = |(line, column): (u32, u32)| {
        let mut from = 0;
        for (n, l) in text.split('\n').enumerate() {
            if u32::try_from(n).is_ok_and(|n| n == line) {
                let mut at = (column as usize).min(l.len());
                while !l.is_char_boundary(at) {
                    at -= 1;
                }
                return from + at;
            }
            from += l.len() + 1;
        }
        text.len()
    };
    let (a, b) = (offset(start), offset(end));
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    text.replace_range(a..b, insert);
    if text.len() > CODE_MAX {
        let mut cut = CODE_MAX;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
}

// ==== The list ====

/// One line of the list "Rules on this sheet": the range and what to say of the rule at the right of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub area: CellArea,
    /// The first line of the function, or what the engine says the rule is.
    pub detail: String,
    /// The text of the function, when it is kept with the rule.
    pub text: Option<String>,
}

/// The rules of the sheet `sheet` as the list shows them: the engine's rules (a function kept for the same range is their text), then the
/// functions kept that the engine does not evaluate.
#[must_use]
pub fn listed(conditional: &[ConditionalFormat], texts: &[RuleText], sheet: u32) -> Vec<Listed> {
    let mut out: Vec<Listed> = conditional
        .iter()
        .map(|c| match texts.iter().find(|t| t.live && t.area() == c.area) {
            Some(t) => Listed { area: c.area, detail: first_line(&t.text), text: Some(t.text.clone()) },
            None => Listed { area: c.area, detail: t_text(&c.description), text: None },
        })
        .collect();
    out.extend(
        texts
            .iter()
            .filter(|t| t.sheet == sheet && !t.live)
            .map(|t| Listed { area: t.area(), detail: first_line(&t.text), text: Some(t.text.clone()) }),
    );
    out
}

// ==== The drawer ====

/// What a swatch sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Fill,
    Ink,
}

struct SwatchRef {
    app: RefAny,
    which: Which,
    index: usize,
}

/// A line of the list, clicked: its range is selected and its function is in the code field.
struct RowRef {
    app: RefAny,
    area: CellArea,
    text: Option<String>,
}

/// The lines of the code field, for its data callback.
struct RuleCode(Vec<String>);

/// The data callback of the code field: line `line` of the function, plain.
extern "C" fn rule_line(mut data: RefAny, line: u32) -> CodeViewLine {
    let text = data.downcast_ref::<RuleCode>().and_then(|c| c.0.get(line as usize).cloned()).unwrap_or_default();
    CodeViewLine { text: AzString::from(text), spans: Vec::<CodeViewSpan>::new().into(), mark: CodeViewMark::None }
}

/// The code field: monospace 13 px, [`CODE_LINES`] lines tall, the width of the drawer less [`SIDE_PX`] at each side.
fn code_field(s: &AppState, app: &RefAny) -> Dom {
    let lines: Vec<String> = s.cond.code.split('\n').map(str::to_string).collect();
    let height = CODE_LINES as f32 * LINE_PX;
    let room = if s.pane_size > 0.0 { s.pane_size } else { 360.0 };
    let width = room - 2.0 * SIDE_PX as f32;
    let view = CodeView::create(u32::try_from(lines.len()).unwrap_or(u32::MAX))
        .with_id(ids::RULE_CODE)
        .with_accessibility_name(l10n::label("azsheets-rule-code"))
        .with_view(s.cond.view.clone())
        .with_font_size(13.0)
        .with_line_height(LINE_PX)
        .with_show_line_numbers(false)
        .with_viewport(width.max(200.0), height)
        .with_data_source(RefAny::new(RuleCode(lines)), rule_line as CodeViewDataSourceCallbackType)
        .with_on_event(app.clone(), on_code_event as CodeViewOnEventCallbackType)
        .dom();
    let field = Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: column; flex-shrink: 0; height: {height}px; min-height: {height}px; \
             margin: {SIDE_PX}px {SIDE_PX}px 0px {SIDE_PX}px; border: 1px solid system:separator; border-radius: 6px; overflow: hidden;"
        ))
        .with_child(view);
    // which functions colour cells, said under the field at all times: a comparison of the value with a number that returns a style
    let note = Dom::create_p_with_text(l10n::label("azsheets-rule-forms")).with_css(format!(
        "margin: 6px {SIDE_PX}px 0px {SIDE_PX}px; font-size: 13px; color: system:secondary-text;"
    ));
    Dom::create_div().with_css("display: flex; flex-direction: column; flex-shrink: 0;").with_child(field).with_child(note)
}

/// A row of swatches, the chosen one ringed.
fn swatches(app: &RefAny, which: Which, colors: &[&str], chosen: usize) -> Dom {
    let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; align-items: center;");
    for (index, color) in colors.iter().enumerate() {
        let on = index == chosen;
        // the ring of the chosen one is the ink of the text, so it shows on a light and on a dark ground
        let ring = if on { "2px solid system:text" } else { "2px solid system:separator" };
        row.add_child(plain_toggle(
            &format!(
                "width: 22px; height: 22px; min-width: 22px; flex-shrink: 0; margin: 0px 0px 0px 6px; padding: 0px; border-radius: 11px; \
                 background: {color}; border: {ring};"
            ),
            l10n::label(CondLook::NAMES[index.min(CondLook::NAMES.len() - 1)]),
            Some(on),
            RefAny::new(SwatchRef { app: app.clone(), which, index }),
            on_swatch as ButtonOnClickCallbackType,
            Vec::new(),
        ));
    }
    row
}

/// A line of an option, set in from the edge of the drawer.
fn option(name: &str, control: Dom, phone: bool) -> Dom {
    Dom::create_div().with_css(format!("padding: 0px {SIDE_PX}px;")).with_child(option_row(name, control, phone))
}

/// A line of the list of rules: the range at the left, the detail at the right in the secondary ink.
fn list_row(app: &RefAny, row: &Listed, height: u32) -> Dom {
    plain_toggle(
        &format!(
            "display: flex; flex-direction: row; align-items: center; justify-content: space-between; box-sizing: border-box; \
             height: {height}px; min-height: {height}px; flex-shrink: 0; padding: 0px {SIDE_PX}px; margin: 0px; border: none; \
             border-radius: 0px; background: transparent; color: system:text; border-bottom: 1px solid system:separator; \
             :hover {{ background: rgba(127, 127, 127, 0.14); }}"
        ),
        AzString::from(a1_area(row.area)),
        None,
        RefAny::new(RowRef { app: app.clone(), area: row.area, text: row.text.clone() }),
        on_row as ButtonOnClickCallbackType,
        vec![
            Dom::create_span_with_text(AzString::from(a1_area(row.area))).with_css("font-size: 14px; flex-shrink: 0; margin-right: 12px;"),
            Dom::create_span_with_text(AzString::from(row.detail.as_str()))
                .with_css("font-size: 13px; color: system:secondary-text; min-width: 0px; overflow: hidden; white-space: nowrap;"),
        ],
    )
}

/// The drawer.
pub(crate) fn panel(s: &AppState, app: &RefAny) -> Dom {
    let height = azul_appkit::drawer::row_px(s.phone);
    let heading = match style_name(&s.cond.code) {
        Some(name) => t_args("azsheets-rule-style", &[("name", Arg::from(name))]),
        None => t("azsheets-rule-style-plain"),
    };
    let caption = |text: String, top: u32| {
        Dom::create_p_with_text(AzString::from(text))
            .with_css(format!("font-size: 14px; font-weight: 600; margin: {top}px {SIDE_PX}px 4px {SIDE_PX}px; flex-shrink: 0;"))
    };
    let mut body = Dom::create_div()
        .with_id(ids::SIDE_PANEL)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;")
        .with_child(code_field(s, app))
        .with_child(caption(heading, 16))
        .with_child(option("azsheets-rule-fill", swatches(app, Which::Fill, &CondLook::FILLS, s.cond.fill), s.phone))
        .with_child(option("azsheets-rule-ink", swatches(app, Which::Ink, &CondLook::INKS, s.cond.ink), s.phone))
        .with_child(caption(t("azsheets-cond-rules-sheet"), 16));
    let rows = listed(&s.cache.snapshot.conditional, &s.rule_texts, s.sheet);
    if rows.is_empty() {
        body.add_child(
            Dom::create_p_with_text(l10n::label("azsheets-cond-none"))
                .with_css(format!("font-size: 13px; color: system:secondary-text; margin: 0px {SIDE_PX}px 12px {SIDE_PX}px;")),
        );
    }
    for row in &rows {
        body.add_child(list_row(app, row, height));
    }
    let foot = Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: flex-end; flex-shrink: 0; padding: 0px {SIDE_PX}px 12px {SIDE_PX}px; \
             border-top: 1px solid system:separator;"
        ))
        .with_child(
            Dom::create_div().with_css("margin-top: 16px; margin-right: 8px;").with_child(
                Button::create(l10n::label("azsheets-apply"))
                    .with_button_type(ButtonType::Primary)
                    .with_on_click(app.clone(), on_apply as ButtonOnClickCallbackType)
                    .dom(),
            ),
        )
        .with_child(delete_button("azsheets-delete", app.clone(), on_delete as ButtonOnClickCallbackType));
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(body)
        .with_child(foot)
}

// ==== Callbacks ====

/// An event of the code field: an edit is applied to the function, the view (cursors, scroll) is kept; a scroll rebuilds nothing.
extern "C" fn on_code_event(mut data: RefAny, mut info: CallbackInfo, event: CodeViewEvent) -> Update {
    let scroll = event.kind == CodeViewEventKind::Scroll;
    let update = with_app(&mut data, &mut info, |_, _, s| {
        s.cond.view = event.view.clone();
        if event.kind == CodeViewEventKind::Edit {
            for edit in event.edits.as_slice() {
                replace(
                    &mut s.cond.code,
                    (edit.start.line, edit.start.column),
                    (edit.end.line, edit.end.column),
                    edit.text.as_str(),
                );
            }
        }
    });
    if scroll {
        Update::DoNothing
    } else {
        update
    }
}

extern "C" fn on_swatch(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, which, index)) = data.downcast_ref::<SwatchRef>().map(|r| (r.app.clone(), r.which, r.index)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |_, _, s| match which {
        Which::Fill => s.cond.fill = index.min(CondLook::FILLS.len() - 1),
        Which::Ink => s.cond.ink = index.min(CondLook::INKS.len() - 1),
    })
}

extern "C" fn on_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, area, text)) = data.downcast_ref::<RowRef>().map(|r| (r.app.clone(), r.area, r.text.clone())) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |info, app, s| {
        if let Some(text) = text {
            s.cond.code = text;
            s.cond.view = CodeViewView::create();
        }
        go_to(s, area.sheet, to_range(area));
        fetch_if_needed(info, app, s);
    })
}

/// Apply: the function is kept with the rule over the selection; a function of the simple form is the comparison rule it says (a rule over
/// the same range is replaced), any other text is kept and the message bar says it is not evaluated.
extern "C" fn on_apply(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| {
        let text = s.cond.code.trim_end().to_string();
        if text.trim().is_empty() {
            s.message = t("azsheets-rule-empty");
            return;
        }
        let area = s.current_area();
        let look = s.cond.look();
        let rule = rule_of(&text).map(|(rule, _)| rule);
        keep(&mut s.rule_texts, RuleText::of(area, &text, rule.is_some()));
        match rule {
            Some(rule) => {
                if s.cache.snapshot.conditional.iter().any(|c| c.area == area) {
                    run(info, app, s, Command::ClearConditional { area });
                }
                // the cells take the look at once: that is the answer, no line at the foot says it again
                run(info, app, s, Command::AddConditional { area, rule, look });
            }
            None => s.message = t("azsheets-rule-stored"),
        }
    })
}

/// Delete: the rules over the selection go, with their functions.
extern "C" fn on_delete(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| {
        let area = s.current_area();
        forget(&mut s.rule_texts, area);
        run(info, app, s, Command::ClearConditional { area });
    })
}

#[cfg(test)]
#[path = "conditional_panel_test.rs"]
mod conditional_panel_test;
