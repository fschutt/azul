//! The tools of a message: react, reply, thread, more. There is ONE bar for the list and one for the open thread. It is moved to the
//! message the pointer comes on, without building the window again: a bar in every row was most of what a long list cost, and a rule
//! that shows it while its row is hovered made the engine style the whole window twice.

use azul::{
    css::{Css, CssDeclaration, EventFilter as Events},
    dom::{DomId, DomNodeId},
    prelude::*,
    str::String as AzString,
};
use azul_appkit::pieces::text;
use azul_chat_core::limits;

use crate::{
    actions::{Action, MsgAction, MsgRef},
    ids,
    look::{div, icon_button},
    ui::{self, ChatApp},
};

const ROOT: DomId = DomId { inner: 0 };
/// How far the bar stands above the top of its message, px.
const ABOVE: f32 = 13.0;

/// The message the pointer is on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hover {
    pub id: String,
    /// It is a row of the open thread.
    pub thread: bool,
    /// Where the bar stands in its pane, px.
    pub top: f32,
    /// When the message was written, as the clock says it.
    pub time: String,
}

/// The bar of the list, or of the thread; hidden while the pointer is on no message there. None on a phone: a long press opens a sheet.
pub(crate) fn bar(s: &ChatApp, app: &RefAny, thread: bool) -> Option<Dom> {
    if s.phone {
        return None;
    }
    let here = s.hover.as_ref().filter(|h| h.thread == thread);
    let tool = |icon: &str, key: &str, name: &str, action: MsgAction| icon_button(app, icon, key, "", ids::tool(thread, name), Action::OnHovered(Box::new(action)));
    let mut all = vec![
        text(here.map_or("", |h| h.time.as_str())).with_class("c-toolstime").with_id(ids::tools_time(thread)),
        tool("add_reaction", "azchat-tool-react", "react", MsgAction::ReactionPicker),
    ];
    if !thread {
        all.push(tool("reply", "azchat-tool-quote", "quote", MsgAction::Quote));
        all.push(tool("forum", "azchat-tool-reply", "thread", MsgAction::Thread));
    }
    all.push(tool("more_horiz", "azchat-more", "more", MsgAction::More));
    Some(div("c-tools", all).with_id(ids::tools(thread)).with_css(place(here.map(|h| h.top))))
}

/// The css of the bar at `top`, or of a hidden one.
fn place(top: Option<f32>) -> String {
    top.map_or_else(|| String::from("display: none;"), |top| format!("display: flex; top: {top:.0}px;"))
}

/// Writes `css` to a node that is there, without a rebuild.
fn restyle(info: &mut CallbackInfo, node: DomNodeId, css: &str) {
    for rule in Css::parse_inline(css).rules.as_ref() {
        for declaration in rule.declarations.as_ref() {
            if let CssDeclaration::Static(property) = declaration {
                info.set_css_property(node, property.clone());
            }
        }
    }
}

fn node_of(info: &CallbackInfo, id: AzString) -> Option<DomNodeId> {
    let node = info.get_node_id_by_id_attribute(ROOT, id);
    (node.into_raw() != 0).then_some(DomNodeId { dom: ROOT, node })
}

/// The pointer came on a message: the bar comes to it.
pub(crate) extern "C" fn on_row_entered(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id, thread)) = data.downcast_ref::<MsgRef>().map(|r| (r.app.clone(), r.id.clone(), r.action == MsgAction::HoverInThread)) else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<ChatApp>() else { return Update::DoNothing };
    // under an open menu nothing moves
    if s.over.is_open() || s.hover.as_ref().is_some_and(|h| h.id == id && h.thread == thread) {
        return Update::DoNothing;
    }
    let pane = if thread { ids::THREAD } else { ids::MESSAGES };
    let (Some(row), Some(pane)) = (info.get_node_position(info.get_hit_node()).into_option(), node_of(&info, pane)) else {
        return Update::DoNothing;
    };
    let Some(pane_at) = info.get_node_position(pane).into_option() else { return Update::DoNothing };
    let scrolled = pane.node.into_raw().checked_sub(1).map(azul::dom::NodeId::create).and_then(|node| info.get_scroll_node_info(ROOT, node).into_option());
    let top = row.y - pane_at.y - scrolled.map_or(0.0, |list| list.current_offset.y) - ABOVE;
    let time = s.current_log().and_then(|l| l.get(&id)).map(|m| ui::clock_text(m.ts, s.clock.offset(m.ts))).unwrap_or_default();
    hide(&mut s, &mut info);
    let hover = Hover { id, thread, top: top.max(2.0), time };
    if let Some(node) = node_of(&info, ids::tools(thread)) {
        restyle(&mut info, node, &place(Some(hover.top)));
    }
    if let Some(leaf) = node_of(&info, ids::tools_time(thread)).and_then(|node| info.get_first_child(node).into_option()) {
        info.change_node_text(leaf, hover.time.as_str());
    }
    s.hover = Some(hover);
    Update::DoNothing
}

/// The bar goes: the pointer left the messages, or they were scrolled away under it.
pub(crate) fn hide(s: &mut ChatApp, info: &mut CallbackInfo) {
    let Some(was) = s.hover.take() else { return };
    if let Some(node) = node_of(info, ids::tools(was.thread)) {
        restyle(info, node, &place(None));
    }
}

/// The list was moved or built anew: the bar goes on standing at its message, or goes when that is no longer seen. The pointer may rest
/// where another message is now, and the tools must not act on one nobody sees.
pub(crate) fn follow(s: &mut ChatApp, info: &mut CallbackInfo) {
    let Some(hover) = s.hover.clone().filter(|h| !h.thread) else { return };
    let row = s.current_log().and_then(|log| {
        let rows = log.top_level(limits::MAX_LISTED);
        (s.win.first..s.win.end.min(rows.len())).find(|i| rows[*i].id == hover.id)
    });
    let places = (row.and_then(|row| ui::place_of(info, ids::message_row(row))), ui::place_of(info, ids::MESSAGES));
    let (Some((y, height)), Some((pane, view))) = places else { return hide(s, info) };
    let y = y - pane - ui::scrolled(info);
    if y + height <= 0.0 || y >= view {
        return hide(s, info);
    }
    let top = (y - ABOVE).max(2.0);
    if (top - hover.top).abs() >= 1.0 {
        if let Some(node) = node_of(info, ids::tools(false)) {
            restyle(info, node, &place(Some(top)));
        }
        s.hover = Some(Hover { top, ..hover });
    }
}

/// The pointer left the pane of the messages. The bar of a message whose menu is open stays with it.
pub(crate) extern "C" fn on_left(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<ChatApp>() {
        if !s.over.is_open() {
            hide(&mut s, &mut info);
        }
    }
    Update::DoNothing
}

/// The filter of [`on_left`], for the thread's pane.
pub(crate) const LEFT: Events = Events::Hover(HoverEventFilter::MouseLeave);
