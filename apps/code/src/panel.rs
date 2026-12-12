//! The bottom panel (View > Terminal, Ctrl+`, Mod+J, or a tab of the status bar): VSCode's panel under
//! the editor - a header with its three tabs, TERMINAL, PROBLEMS and OUTPUT, over the view of the one
//! in front. The terminal is [`crate::terminal`]'s (a shell on a PTY in azul's `TerminalView`); the
//! problems and the output are what AzCode says about its own work ([`crate::diagnostics`]): a file
//! that could not be read, a folder opened, a search run, and the errors and warnings of the last run of
//! cargo or go - each problem with a file opens it (at its line, for a place of a run) on a click. On a phone the same panel is the content of the bottom sheet, its tabs a finger tall.
//!
//! On stdout (for scripts): `AZCODE_PANEL open|closed`, `AZCODE_PANEL_TAB terminal|problems|output`.

use std::path::{Path, PathBuf};

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole},
    prelude::*,
    str::String as AzString,
};
use azul_appkit::l10n::{self, t};

use crate::{
    app::{AppState, PanelTab},
    commands,
    compile::Class,
    diagnostics::Severity,
    ids, terminal, ui,
};

/// The header's height on a desktop, px.
pub const HEADER_HEIGHT: f32 = 35.0;
/// The header's height on a phone, px: a finger's.
pub const PHONE_HEADER_HEIGHT: f32 = 48.0;
/// The lines of output the panel shows, the newest first (the list keeps more).
pub const OUTPUT_SHOWN: usize = 300;

/// The tabs this device can show, in the order they stand: the terminal where a shell can run,
/// then the problems and the output.
#[must_use]
pub fn tabs() -> Vec<PanelTab> {
    if terminal::AVAILABLE {
        vec![PanelTab::Terminal, PanelTab::Compile, PanelTab::Problems, PanelTab::Output]
    } else {
        vec![PanelTab::Compile, PanelTab::Problems, PanelTab::Output]
    }
}

/// The key of the words that name a tab.
#[must_use]
pub const fn tab_name(tab: PanelTab) -> &'static str {
    match tab {
        PanelTab::Terminal => "azcode-action-terminal",
        PanelTab::Compile => "azcode-panel-compile",
        PanelTab::Problems => "azcode-panel-problems",
        PanelTab::Output => "azcode-panel-output",
    }
}

/// What stdout says of a tab.
#[must_use]
pub const fn tab_key(tab: PanelTab) -> &'static str {
    match tab {
        PanelTab::Terminal => "terminal",
        PanelTab::Compile => "compile",
        PanelTab::Problems => "problems",
        PanelTab::Output => "output",
    }
}

/// The DOM id of a tab's button.
fn tab_id(tab: PanelTab) -> AzString {
    match tab {
        PanelTab::Terminal => ids::PANEL_TAB_TERMINAL,
        PanelTab::Compile => ids::PANEL_TAB_COMPILE,
        PanelTab::Problems => ids::PANEL_TAB_PROBLEMS,
        PanelTab::Output => ids::PANEL_TAB_OUTPUT,
    }
}

/// A status bar tab: the panel shows `tab`; when it already does, it closes.
pub fn toggle_tab(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tab: PanelTab) {
    if st.panel.open && st.panel_tab == tab {
        terminal::close(st, info);
        return;
    }
    terminal::show_tab(st, info, app, tab);
    println!("AZCODE_PANEL_TAB {}", tab_key(st.panel_tab));
}

/// What a tab's button acts on.
struct TabRef {
    app: RefAny,
    tab: PanelTab,
}

/// What a problem's row acts on.
struct ProblemRef {
    app: RefAny,
    index: usize,
}

/// The panel: its header over the view of the tab in front; `phone`: the tabs and the buttons a
/// finger's size (the panel is the bottom sheet's content).
#[must_use]
pub fn panel(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let height = if phone { PHONE_HEADER_HEIGHT } else { HEADER_HEIGHT };
    let button = if phone { PHONE_HEADER_HEIGHT } else { 22.0 };
    let tab = if tabs().contains(&st.panel_tab) { st.panel_tab } else { PanelTab::Problems };
    let mut header = Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; height: {height}px; flex-shrink: 0; \
             padding: 0px 8px 0px {}px; border-top: 1px solid {}; overflow: hidden;",
            if phone { 4 } else { 16 },
            ui::RULE
        ))
        .with_id(ids::PANEL_HEADER);
    if phone {
        // The tabs scroll sideways in what the buttons leave them, and the buttons stay: a narrow phone (360 dp) or a count
        // in a tab's name must never push the close button out of reach.
        let mut strip = Dom::create_div().with_css(
            "display: flex; flex-direction: row; align-items: center; flex-grow: 1; flex-shrink: 1; min-width: 0px; \
             height: 100%; overflow-x: auto; overflow-y: hidden; scrollbar-width: none;",
        );
        for t in tabs() {
            strip.add_child(tab_button(app, st, t, t == tab, height));
        }
        header.add_child(strip);
    } else {
        for t in tabs() {
            header.add_child(tab_button(app, st, t, t == tab, height));
        }
        header.add_child(Dom::create_div().with_css("flex-grow: 1; min-width: 4px;"));
    }
    match tab {
        // On a phone the shells' tabs and the new / kill buttons are a bar of their own under the header (see below).
        PanelTab::Terminal if phone => {}
        PanelTab::Terminal => {
            for tab in terminal::shell_tabs(app, st, 22.0) {
                header.add_child(tab);
            }
            for action in terminal::actions(app, button) {
                header.add_child(action);
            }
        }
        PanelTab::Compile => {
            if st.compile.running() {
                header.add_child(ui::icon_button_sized(
                    ids::COMPILE_STOP,
                    "stop",
                    "azcode-compile-stop",
                    app.clone(),
                    on_stop,
                    button,
                ));
            }
        }
        PanelTab::Problems | PanelTab::Output => {
            header.add_child(ui::icon_button_sized(
                ids::PANEL_CLEAR,
                "delete_sweep",
                "azcode-panel-clear",
                app.clone(),
                on_clear,
                button,
            ));
        }
    }
    header.add_child(ui::icon_button_sized(
        ids::PANEL_CLOSE,
        "close",
        "azcode-close-panel",
        app.clone(),
        terminal::on_close_panel,
        button,
    ));
    let body = match tab {
        PanelTab::Terminal => terminal::view(app, st),
        PanelTab::Compile => compile_view(app, st, phone),
        PanelTab::Problems => problems_view(app, st, phone),
        PanelTab::Output => output_view(st, phone),
    };
    let mut panel = Dom::create_div()
        .with_id(ids::PANEL)
        // The split pane is a block: the panel takes its whole height itself
        // (`flex-grow` alone left it as tall as its header, and the terminal
        // under it 0 px tall - its view never rendered a row).
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; height: 100%; min-height: 0px; \
             min-width: 0px;",
        )
        .with_child(header);
    if phone && tab == PanelTab::Terminal {
        panel.add_child(terminal_bar(app, st));
    }
    panel.with_child(body)
}

/// The Terminal tab's bar on a phone: the shells' tabs (they scroll sideways) and the new / kill buttons, each a finger
/// wide - the header over it has the three tabs and the close button, and no room for these.
fn terminal_bar(app: &RefAny, st: &AppState) -> Dom {
    let mut chips = Dom::create_div().with_css(
        "display: flex; flex-direction: row; align-items: center; flex-grow: 1; flex-shrink: 1; min-width: 0px; \
         height: 100%; overflow-x: auto; overflow-y: hidden; scrollbar-width: none;",
    );
    for chip in terminal::shell_tabs(app, st, 36.0) {
        chips.add_child(chip);
    }
    let mut bar = Dom::create_div()
        .with_id(ids::TERMINAL_BAR)
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; height: {PHONE_HEADER_HEIGHT}px; flex-shrink: 0; \
             padding: 0px 8px 0px 8px; border-top: 1px solid {}; overflow: hidden;",
            ui::RULE
        ))
        .with_child(chips);
    for action in terminal::actions(app, PHONE_HEADER_HEIGHT) {
        bar.add_child(action);
    }
    bar
}

/// One tab of the header: its name (and the problems' count), the one in front underlined.
fn tab_button(app: &RefAny, st: &AppState, tab: PanelTab, active: bool, height: f32) -> Dom {
    let mut name = l10n::t(tab_name(tab)).to_uppercase();
    if tab == PanelTab::Problems && !st.diag.problems().is_empty() {
        name = format!("{name} {}", st.diag.problems().len());
    }
    if tab == PanelTab::Compile {
        let errors = st.compile.run.as_ref().map_or(0, |r| r.results.errors());
        if errors > 0 {
            name = format!("{name} {errors}");
        }
    }
    let look = if active {
        // Under flora the underline is the stone (its glow at night).
        "opacity: 1; border-bottom: 1px solid var(--az-accent, #0078D4); @theme(flora) { border-bottom: 1px solid system:accent; }"
    } else {
        "opacity: 0.7; border-bottom: 1px solid transparent; :hover { opacity: 1; }"
    };
    let size = if height > 40.0 { 13 } else { 11 };
    ui::clickable(
        tab_id(tab),
        &format!(
            "display: flex; flex-direction: row; align-items: center; height: {height}px; flex-shrink: 0; \
             padding: 0px {}px; font-size: {size}px; white-space: nowrap; cursor: pointer; box-sizing: border-box; {look}",
            if height > 40.0 { 14 } else { 10 }
        ),
        &l10n::t(tab_name(tab)),
        AccessibilityRole::PageTab,
        RefAny::new(TabRef { app: app.clone(), tab }),
        on_tab,
    )
    .with_child(Dom::create_span_with_text(name))
}

/// A line that says there is nothing to show, in the middle of the view.
fn empty(key: &str, id: AzString) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(
            "display: flex; flex-direction: row; align-items: center; justify-content: center; flex-grow: 1; \
             padding: 12px 16px; font-size: 13px; opacity: 0.7;",
        )
        .with_child(Dom::create_span_with_text(l10n::label(key)))
}

/// The ink of a problem's icon: the theme's (`system:danger`, `system:warning`; an info is the secondary ink, it is not a problem).
/// A literal red keeps its colour in every theme and mode (the flat red read at 2.8:1 on flora's night leaf).
const fn severity_colour(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "system:danger",
        Severity::Warning => "system:warning",
        Severity::Info => "system:secondary-text",
    }
}

/// The Problems list, the newest first: an icon, the message, the file it is about (a click opens it).
fn problems_view(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let problems = st.diag.problems();
    if problems.is_empty() {
        return empty("azcode-no-problems", ids::PROBLEMS);
    }
    let row_height = if phone { 48.0 } else { 24.0 };
    let mut list = Dom::create_div()
        .with_id(ids::PROBLEMS)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto;")
        .with_accessibility_info(AccessibilityInfo::named(l10n::label("azcode-panel-problems"), AccessibilityRole::List));
    for (i, problem) in problems.iter().enumerate().rev() {
        let mut row = ui::clickable(
            ids::problem(i),
            &format!(
                "display: flex; flex-direction: row; align-items: center; min-height: {row_height}px; padding: 2px 16px; \
                 flex-shrink: 0; font-size: 13px; cursor: pointer; :hover {{ background: rgba(128, 128, 128, 0.15); }}"
            ),
            &format!("{}: {}", t(problem.severity.name()), problem.message),
            AccessibilityRole::ListItem,
            RefAny::new(ProblemRef { app: app.clone(), index: i }),
            on_problem,
        )
        .with_child(
            Dom::create_icon(problem.severity.icon())
                .with_css(format!("font-size: 16px; padding-right: 8px; flex-shrink: 0; color: {};", severity_colour(problem.severity))),
        )
        .with_child(ui::label(&problem.message, "min-width: 0px; white-space: normal;"));
        if let Some(file) = &problem.file {
            let place = problem.line.map_or_else(|| file.clone(), |line| format!("{file}:{}", line + 1));
            row.add_child(ui::label(&place, "font-size: 12px; opacity: 0.6; padding-left: 10px; white-space: nowrap; flex-shrink: 0;"));
        }
        list.add_child(row);
    }
    if st.diag.dropped_problems() > 0 {
        list.add_child(dropped_note(st.diag.dropped_problems()));
    }
    list
}

/// What a list says under its last (oldest) entry when its cap let older ones go.
fn dropped_note(count: usize) -> Dom {
    ui::label(
        &l10n::t_args("azcode-panel-dropped", &[("count", l10n::Arg::from(count))]),
        "flex-shrink: 0; font-size: 12px; opacity: 0.6; padding: 6px 16px;",
    )
}

/// The Output, the newest line first.
fn output_view(st: &AppState, _phone: bool) -> Dom {
    if st.diag.output_len() == 0 {
        return empty("azcode-no-output", ids::OUTPUT);
    }
    let lines: Vec<&str> = st.diag.output().collect();
    let mut list = Dom::create_div()
        .with_id(ids::OUTPUT)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 4px 0px;")
        .with_accessibility_info(AccessibilityInfo::named(l10n::label("azcode-panel-output"), AccessibilityRole::List));
    for line in lines.iter().rev().take(OUTPUT_SHOWN) {
        list.add_child(
            Dom::create_div()
                .with_css("padding: 1px 16px; font-size: 12px; font-family: monospace; white-space: pre-wrap; flex-shrink: 0;")
                .with_child(Dom::create_span_with_text(*line)),
        );
    }
    if st.diag.dropped_output() > 0 {
        list.add_child(dropped_note(st.diag.dropped_output()));
    }
    list
}

/// What a line of the compile output acts on.
struct CompileLineRef {
    app: RefAny,
    index: usize,
}

/// The ink of a line of output.
const fn class_colour(class: Class) -> &'static str {
    match class {
        Class::Plain => "",
        Class::Error => "color: system:danger;",
        Class::Warning => "color: system:warning;",
        Class::Good => "color: system:success;",
    }
}

/// The Compile tab: a status line (what ran, where, how it ended, the place the keys are at), then the last
/// lines of its output - errors red, warnings yellow, a line that names a place a click away from the file.
fn compile_view(app: &RefAny, st: &AppState, phone: bool) -> Dom {
    let Some(run) = st.compile.run.as_ref() else {
        return empty("azcode-compile-empty", ids::COMPILE);
    };
    let command = run.command.clone();
    let folder = run.folder.display().to_string();
    let status = if run.running {
        l10n::t_args("azcode-compile-running", &[("command", l10n::Arg::from(command)), ("folder", l10n::Arg::from(folder))])
    } else if let Some(why) = &run.failure {
        l10n::t_args("azcode-compile-failed", &[("why", l10n::Arg::from(why.as_str()))])
    } else {
        let key = match run.exit {
            Some(0) => "azcode-compile-ok",
            Some(_) => "azcode-compile-errors",
            None => "azcode-compile-stopped",
        };
        l10n::t_args(
            key,
            &[
                ("command", l10n::Arg::from(command)),
                ("errors", l10n::Arg::from(run.results.errors())),
                ("warnings", l10n::Arg::from(run.results.warnings())),
            ],
        )
    };
    let here = run.results.current().map(|item| {
        l10n::t_args(
            "azcode-compile-here",
            &[
                ("number", l10n::Arg::from(run.results.cursor().map_or(0, |i| i + 1))),
                ("count", l10n::Arg::from(run.results.items().len())),
                ("file", l10n::Arg::from(item.file.as_str())),
                ("line", l10n::Arg::from(item.line + 1)),
            ],
        )
    });
    let mut list = Dom::create_div()
        .with_id(ids::COMPILE)
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 0px 0px 4px 0px;")
        .with_accessibility_info(AccessibilityInfo::named(l10n::label("azcode-panel-compile"), AccessibilityRole::List));
    let status_line = match here {
        Some(here) => format!("{status}  {here}"),
        None => status,
    };
    list.add_child(
        ui::label(&status_line, "flex-shrink: 0; font-size: 12px; opacity: 0.8; padding: 4px 16px; white-space: normal;")
            .with_id(ids::COMPILE_STATUS),
    );
    let total = run.lines.len();
    let first = total.saturating_sub(OUTPUT_SHOWN);
    if first > 0 || run.lines.dropped() > 0 {
        list.add_child(dropped_note(first + run.lines.dropped()));
    }
    let row_height = if phone { 36.0 } else { 18.0 };
    for index in first..total {
        let Some(line) = run.lines.get(index) else {
            continue;
        };
        let css = format!(
            "padding: 1px 16px; min-height: {row_height}px; font-size: 12px; font-family: monospace; white-space: pre-wrap; flex-shrink: 0; {}",
            class_colour(line.class)
        );
        let text = Dom::create_span_with_text(line.text.as_str());
        if line.link.is_some() {
            list.add_child(
                ui::clickable(
                    ids::compile_line(index),
                    &format!("{css} cursor: pointer; :hover {{ background: rgba(128, 128, 128, 0.15); }}"),
                    &line.text,
                    AccessibilityRole::ListItem,
                    RefAny::new(CompileLineRef { app: app.clone(), index }),
                    on_compile_line,
                )
                .with_child(text),
            );
        } else {
            list.add_child(Dom::create_div().with_css(css).with_child(text));
        }
    }
    list
}

extern "C" fn on_stop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    ui::with_state(&mut data, &mut info, |st, _, _| st.compile.stop())
}

extern "C" fn on_compile_line(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<CompileLineRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    ui::with_state(&mut app, &mut info, |st, info, app| commands::open_compile_line(st, info, app, index))
}

extern "C" fn on_tab(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, tab)) = data.downcast_ref::<TabRef>().map(|r| (r.app.clone(), r.tab)) else {
        return Update::DoNothing;
    };
    ui::with_state(&mut app, &mut info, |st, info, app| {
        if tab == PanelTab::Terminal {
            terminal::open(st, info, app);
        } else {
            terminal::show_tab(st, info, app, tab);
        }
        println!("AZCODE_PANEL_TAB {}", tab_key(st.panel_tab));
    })
}

extern "C" fn on_clear(mut data: RefAny, mut info: CallbackInfo) -> Update {
    ui::with_state(&mut data, &mut info, |st, _, _| match st.panel_tab {
        PanelTab::Problems => {
            st.diag.clear_problems();
            st.refresh_marks();
        }
        PanelTab::Output => st.diag.clear_output(),
        PanelTab::Terminal | PanelTab::Compile => {}
    })
}

extern "C" fn on_problem(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<ProblemRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    ui::with_state(&mut app, &mut info, |st, info, app| {
        let target = st.diag.problems().get(index).map(|p| (p.file.clone(), p.line, p.column));
        let Some((Some(file), line, column)) = target else {
            return;
        };
        let Some(line) = line else {
            commands::open_file(st, info, app, &file);
            return;
        };
        // A place of a run: a key of the workspace, or a path outside it.
        let path = if Path::new(&file).is_absolute() { Some(PathBuf::from(&file)) } else { st.workspace_folder().map(|folder| folder.join(&file)) };
        if let Some(path) = path {
            commands::open_place(st, info, app, &path, line, column.unwrap_or(0));
        }
    })
}
