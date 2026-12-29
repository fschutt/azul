//! The alerts of the watch as one list, for the windows of every program that has them: the servers with their state, then the alerts, each with
//! "Copy prompt" and "Seen". The text of an alert may hold words of an attacker: [`azlin_watch::prompt::plain`] made it safe when the board was
//! made, and it is always drawn as plain text.

use azlin_watch::{
    alert::Weight,
    board::{AlertRow, Board, Life, MoreRow, ServerRow},
};
use azul::{
    prelude::*,
    widgets::{Button, ButtonType},
};

mod words;
pub use words::Word;

/// The most alerts that are drawn; the command line lists all.
pub const SHOWN: usize = 100;

/// What a button of the list asks for: the program does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    /// Copies the prompt of this alert to the clipboard.
    CopyPrompt { alert: String },
    /// A person has looked at this alert.
    Seen { alert: String },
}

/// What a click runs.
pub type Click = extern "C" fn(RefAny, CallbackInfo) -> Update;

fn text(content: &str, css: &str) -> Dom {
    Dom::create_p_with_text(content).with_css(format!("margin: 0px; min-width: 0px; {css}").as_str())
}

fn flex(direction: &str, css: &str) -> Dom {
    Dom::create_div().with_css(format!("display: flex; flex-direction: {direction}; min-width: 0px; flex-shrink: 0; {css}").as_str())
}

/// The list. `say` gives the words, `on` what a button carries and runs.
#[must_use]
pub fn list(board: &Board, say: &dyn Fn(Word) -> String, on: &dyn Fn(Wish) -> (RefAny, Click)) -> Dom {
    let mut out = flex("column", "gap: 8px;").with_id("watch-list");
    for server in &board.servers {
        out.add_child(server_row(server, say));
    }
    if board.alerts.is_empty() {
        out.add_child(text(&say(Word::NoAlerts), "").with_id("watch-none"));
    }
    for more in &board.more {
        out.add_child(more_row(more, say));
    }
    let page = board.page(SHOWN);
    for alert in page.shown {
        out.add_child(alert_row(alert, say, on));
    }
    if page.left > 0 {
        out.add_child(text(&format!("{} {}", page.left, say(Word::NotShown)), "opacity: 0.75;").with_id("watch-not-shown"));
    }
    out
}

fn server_row(server: &ServerRow, say: &dyn Fn(Word) -> String) -> Dom {
    let (life, approved) = Word::of_server(server);
    let loud = match server.life {
        Life::Silent { .. } | Life::Off => "font-weight: bold;",
        Life::ThisServer | Life::Heard { .. } | Life::NeverHeard | Life::NotKnown => "",
    };
    flex("row", "gap: 12px; align-items: center;")
        .with_child(text(&server.name, "flex: 1 1 0px; font-weight: bold;"))
        .with_child(text(&say(life), loud))
        .with_child(text(&say(approved), "opacity: 0.75;"))
}

const fn color(weight: Weight) -> &'static str {
    match weight {
        Weight::Critical => "border-left: 4px solid #c62828;",
        Weight::Warning => "border-left: 4px solid #ef8f00;",
        Weight::Note => "border-left: 4px solid #8888;",
    }
}

/// The alerts of a server that were only counted. The row goes when the other alerts of the server are seen.
fn more_row(more: &MoreRow, say: &dyn Fn(Word) -> String) -> Dom {
    let head = format!("{}: {}", say(Word::of_weight(more.weight)), more.server);
    flex("column", &format!("gap: 2px; padding: 6px 8px; {}", color(more.weight)))
        .with_child(text(&head, "font-weight: bold;"))
        .with_child(text(&more.sentence(&say(Word::MoreSince)), ""))
}

fn alert_row(alert: &AlertRow, say: &dyn Fn(Word) -> String, on: &dyn Fn(Wish) -> (RefAny, Click)) -> Dom {
    let color = color(alert.weight);
    let button = |word: Word, kind: ButtonType, wish: Wish| {
        let (data, click) = on(wish);
        let mut button = Button::create(say(word).as_str()).with_button_type(kind);
        button.set_on_click(data, click);
        button.dom()
    };
    let times = if alert.times > 1 { format!(" ({}x)", alert.times) } else { String::new() };
    let head = format!("{}: {}{times}", say(Word::of_weight(alert.weight)), alert.server);
    let said = flex("column", "flex: 1 1 0px; gap: 2px;").with_child(text(&head, "font-weight: bold;")).with_child(text(&alert.sentence, ""));
    let mut row = flex("row", &format!("gap: 8px; align-items: center; padding: 6px 8px; {color}")).with_child(said);
    row.add_child(button(Word::CopyPrompt, ButtonType::Default, Wish::CopyPrompt { alert: alert.id.clone() }));
    if !alert.is_seen {
        row.add_child(button(Word::Seen, ButtonType::Default, Wish::Seen { alert: alert.id.clone() }));
    }
    row
}
