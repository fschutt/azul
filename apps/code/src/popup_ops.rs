//! What the window does to the popup: where the caret stands on the screen, a row taken into the text, the keys of
//! an open list, the list narrowed as the word is typed, the popup put away when the editor moves on. The model
//! is [`crate::popup`], the boxes are [`crate::popup_view`].

use azul::{
    dom::{DomId, DomNodeId, KeyModifiers, VirtualKeyCode},
    prelude::*,
};

use crate::{
    app::AppState,
    buffer::{Edit, Pos},
    commands, ids, navigate, phone,
    popup::{self, Anchor, EditorBox, ListKey, Metrics, Popup},
    ui::TAB_WIDTH,
};

/// The box of the node with DOM id `id` in the window; `None` before the first layout.
fn editor_box(info: &mut CallbackInfo, id: &str) -> Option<EditorBox> {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, id);
    if node.into_raw() == 0 {
        return None;
    }
    let rect = info.get_node_rect(DomNodeId { dom, node }).into_option()?;
    Some(EditorBox { x: rect.origin.x, y: rect.origin.y, width: rect.size.width, height: rect.size.height })
}

/// Where the byte `column` of `line` of the file in front stands in the window; `None` when the line or the column
/// is out of the view, or the view has not been laid out.
pub fn anchor_for(st: &AppState, info: &mut CallbackInfo, line: usize, column: usize) -> Option<Anchor> {
    let doc = st.tabs.active()?;
    let metrics = Metrics {
        char_width: doc.view.char_width,
        font_size: phone::EDITOR_FONT * st.editor_scale,
        line_height: phone::EDITOR_LINE * st.editor_scale,
        top_line: doc.view.top_line,
        left_column: doc.view.left_column,
        line_count: doc.line_count,
    };
    let text = doc.with_text(|t| t.buffer.line(line)).unwrap_or_default();
    let cell = popup::visual_column(&text, column, TAB_WIDTH as usize);
    let editor = editor_box(info, ids::EDITOR.as_str())?;
    // The popup is a child of the window's root, which on a phone starts under the system's top bar.
    let root = if st.compact { editor_box(info, ids::PHONE_ROOT.as_str())? } else { EditorBox { x: 0.0, y: 0.0, width: st.window.0, height: st.window.1 } };
    popup::anchor_at(&editor, &root, &metrics, line, cell)
}

/// Where a popup stands when the caret cannot be found on the screen: the top left of the text.
#[must_use]
pub fn fallback_anchor(st: &AppState) -> Anchor {
    let lh = phone::EDITOR_LINE * st.editor_scale;
    Anchor { x: 80.0, y: 80.0, line: lh, area_width: st.window.0, area_height: st.window.1 }
}

/// The row `index` (the selected one when `None`) of the open list put into the text where the word starts, the
/// caret after it; the list is closed. `false` when there was nothing to put in.
pub fn take(st: &mut AppState, index: Option<usize>) -> bool {
    let Some(Popup::List(list)) = st.popup.shown.take() else {
        return false;
    };
    let Some(item) = list.items.get(index.unwrap_or(list.selected)) else {
        return false;
    };
    let Some(doc) = st.tabs.active_mut() else {
        return false;
    };
    let (_, head) = doc.selection();
    if doc.ident != list.ident || head.line != list.line || head.column < list.start {
        return false;
    }
    let edit = Edit { start: Pos::new(list.line, list.start), end: Pos::new(list.line, head.column), text: item.label.clone() };
    doc.apply_own(std::slice::from_ref(&edit));
    let at = Pos::new(list.line, list.start + item.label.len());
    doc.put_selection(at, at);
    true
}

/// [`take`], and the editor gets the keys back.
pub fn accept(st: &mut AppState, info: &mut CallbackInfo, index: Option<usize>) {
    if take(st, index) {
        commands::focus_soon(info, ids::EDITOR.as_str());
    }
}

/// A key of the window while a popup is open. A card goes at any key (Escape is all it takes); a list takes the
/// arrows, Tab, Return and Escape. `true` when the key was taken.
pub fn on_key(st: &mut AppState, info: &mut CallbackInfo, key: VirtualKeyCode, m: KeyModifiers) -> bool {
    let Some(shown) = st.popup.shown.as_ref() else {
        return false;
    };
    let any_modifier = m.ctrl || m.alt || m.shift || m.meta;
    // Shift alone is a capital letter typed: it narrows the list; a chord is another command.
    let chord = m.ctrl || m.alt || m.meta;
    let name = format!("{key:?}");
    match shown {
        Popup::Card(_) => {
            st.popup.dismiss();
            name == "Escape"
        }
        Popup::List(_) => {
            let Some(action) = popup::list_key(&name, any_modifier) else {
                // A chord of the window or the editor: the list is over (a letter typed is an edit, which narrows it).
                if chord {
                    st.popup.dismiss();
                }
                return false;
            };
            match action {
                ListKey::Close => st.popup.dismiss(),
                ListKey::Accept => accept(st, info, None),
                ListKey::Next | ListKey::Previous | ListKey::PageDown | ListKey::PageUp => {
                    if let Some(Popup::List(list)) = st.popup.shown.as_mut() {
                        match action {
                            ListKey::Next => list.step(1),
                            ListKey::Previous => list.step(-1),
                            ListKey::PageDown => list.page(true),
                            _ => list.page(false),
                        }
                        let row = list.selected;
                        scroll_to_row(info, row);
                    }
                }
            }
            true
        }
    }
}

/// The row `row` of the list in view (the list is rebuilt, then the row is looked for: a timer waits for it).
fn scroll_to_row(info: &mut CallbackInfo, row: usize) {
    commands::reveal_soon(info, &format!("__azcode_popup-row-{row}"));
}

/// An edit of the text: a card is over; a list is narrowed to what is typed since the word started, or closed when
/// the caret left the word or nothing is left to offer.
pub fn after_edit(st: &mut AppState) {
    let Some(Popup::List(list)) = st.popup.shown.clone() else {
        st.popup.dismiss();
        return;
    };
    let Some(doc) = st.tabs.active() else {
        st.popup.dismiss();
        return;
    };
    let (_, head) = doc.selection();
    let line_text = doc.with_text(|t| t.buffer.line(head.line)).unwrap_or_default();
    let typed = (doc.ident == list.ident && head.line == list.line)
        .then(|| popup::typed_since(&line_text, list.start, head.column).map(str::to_string))
        .flatten();
    let Some(word) = typed else {
        st.popup.dismiss();
        return;
    };
    let items = navigate::completion_rows(st, &word);
    if items.is_empty() {
        st.popup.dismiss();
        return;
    }
    st.popup.shown = Some(Popup::List(popup::List { items, selected: 0, ..list }));
}

/// The caret moved or the view scrolled: the popup is over.
pub fn after_move(st: &mut AppState) {
    st.popup.dismiss();
}

#[cfg(test)]
#[path = "popup_ops_test.rs"]
mod tests;
