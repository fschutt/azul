//! The frame of every flow: a thing the person wants that takes more than one page (the install of the apps, the email of a domain). There is no
//! second frame in this app. The sidebar stays where it is and the flow stands in the content area: the steps, the page, and at the
//! bottom Cancel at the left, Back and the main button at the right. It is azul's `WizardLayout`.
//!
//! ```text
//! desktop                                       phone
//! +-----------+-------------------------+      +------------------------+
//! | Overview  |  Install apps           |      | Install apps           |
//! | Servers   |-------------------------|      |------------------------|
//! | Domains   | (1)--(2)--(3)--( )--( ) |      | Apps                   |
//! | ..        | Apps                    |      | Step 3 of 5            |
//! |           | the page, it scrolls    |      | the page, it scrolls   |
//! |           |-------------------------|      |------------------------|
//! |           | Cancel      Back  Next  |      | Cancel     Back   Next |
//! +-----------+-------------------------+      +------------------------+
//! ```
//!
//! A flow says what is on its open page ([`FlowPage`]); [`frame`] draws it, [`on_event`] and [`on_key`] carry out what its buttons do
//! (Enter is the main button, Escape is Cancel). A flow is begun until it is ended ([`Flows`]): a press in the sidebar only puts it out
//! of sight, what was typed stays in the state of the flow, and the Overview has a card that goes on with it. A flow that is opened from
//! inside another one gives the window back to it at its end.
//!
//! The ids are the same for every flow: `workspace-flow-<name>` (the frame), `workspace-flow-page`, `workspace-flow-cancel`,
//! `workspace-flow-back`, `workspace-flow-main`.

use azul::{
    callbacks::WizardOnEventCallbackType,
    dom::VirtualKeyCode,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{WizardEvent, WizardEventKind, WizardLayout, WizardLayoutStyle},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::admin_model::Workspace;

use crate::{
    wizard,
    ws::{Sheet, Ws},
    ws_actions::{self, Act, Effect},
    ws_look::{muted, primary},
    ws_overview::CARD,
    Manager,
};

/// A flow of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Flow {
    /// The install of the Azlin apps on this computer.
    Apps,
    /// A server of one's own: where from, its key, its address, its code.
    Server,
    /// The mail of a domain on a server of one's own.
    Email,
    /// The DNS of a domain moves to Cloudflare.
    MoveDns,
}

impl Flow {
    /// The name that ids, scripts and scenes know it by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Flow::Apps => "apps",
            Flow::Server => "server",
            Flow::Email => "email",
            Flow::MoveDns => "move-dns",
        }
    }

    /// The key of its title: a verb and a thing.
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Flow::Apps => "azworkspace-install-title",
            Flow::Server => "azworkspace-server-add",
            Flow::Email => "azworkspace-guide-email",
            Flow::MoveDns => "azworkspace-move-title",
        }
    }
}

/// What a button of the frame does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Press {
    /// An action of the workspace.
    Act(Box<Act>),
    /// A step of the install of the apps, which needs the whole window.
    Apps(wizard::Press),
}

/// The main button.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Main {
    Go { label: String, press: Press },
    /// It waits, and `why` stands beside it.
    Held { label: String, why: String },
}

/// The open page of a flow.
pub(crate) struct FlowPage {
    pub(crate) flow: Flow,
    /// The names of the steps, in the language of the window.
    pub(crate) steps: Vec<String>,
    /// The open one, from 0.
    pub(crate) step: usize,
    /// What the page holds: no title, no buttons of the frame, no box that scrolls.
    pub(crate) page: Vec<Dom>,
    /// `None`: this step has no way back, and the frame has no Back.
    pub(crate) back: Option<Press>,
    pub(crate) main: Main,
    /// `None`: the step cannot be left (work that must not be cut in the middle).
    pub(crate) cancel: Option<Press>,
}

/// One flow that was begun and not ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Begun {
    flow: Flow,
    /// The flow that needed it: the window goes back there at its end.
    asked_by: Option<Flow>,
}

/// The flows that were begun, the newest last, and the one that stands in the content area.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flows {
    begun: Vec<Begun>,
    shown: Option<Flow>,
}

impl Flows {
    /// The flows that the saved workspace is in the middle of. None of them is shown.
    pub(crate) fn of(workspace: &Workspace) -> Flows {
        let email = workspace.onboarding.page().map(|_| Begun { flow: Flow::Email, asked_by: None });
        Flows { begun: email.into_iter().collect(), shown: None }
    }

    /// The flow in the content area.
    pub(crate) fn shown(&self) -> Option<Flow> {
        self.shown
    }

    pub(crate) fn is_begun(&self, flow: Flow) -> bool {
        self.begun.iter().any(|one| one.flow == flow)
    }

    /// The flows to go on with, the newest first.
    pub(crate) fn begun(&self) -> Vec<Flow> {
        self.begun.iter().rev().map(|one| one.flow).collect()
    }

    /// Shows `flow`, and begins it when it was not. One that is opened from inside another one goes back to it.
    pub(crate) fn open(&mut self, flow: Flow) {
        if !self.is_begun(flow) {
            let asked_by = self.shown;
            self.begun.push(Begun { flow, asked_by });
        }
        self.shown = Some(flow);
    }

    /// A flow that was open when the program ended is begun again and not shown: the Overview goes on with it.
    pub(crate) fn begin(&mut self, flow: Flow) {
        if !self.is_begun(flow) {
            self.begun.push(Begun { flow, asked_by: None });
        }
    }

    /// Another page is shown. The flow stays begun.
    pub(crate) fn hide(&mut self) {
        self.shown = None;
    }

    /// `flow` is done or was cancelled: the one that needed it is shown again.
    pub(crate) fn end(&mut self, flow: Flow) {
        let asked_by = self.begun.iter().find(|one| one.flow == flow).and_then(|one| one.asked_by);
        self.begun.retain(|one| one.flow != flow);
        if self.shown == Some(flow) {
            self.shown = asked_by.filter(|one| self.is_begun(*one));
        }
    }
}

/// What can be done with a flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlowAct {
    /// "Continue" on the Overview.
    Continue(Flow),
    /// It is left for good, and what was typed in it goes.
    Discard(Flow),
}

pub(crate) fn reduce(ws: &mut Ws, act: FlowAct, out: &mut Vec<Effect>) {
    match act {
        FlowAct::Continue(flow) => {
            // one that ended meanwhile is not begun a second time
            if ws.flows.is_begun(flow) {
                ws.close_sheet();
                ws.flows.open(flow);
                match flow {
                    Flow::Apps | Flow::MoveDns => {}
                    Flow::Server => crate::ws_vm_picker::resumed(ws, out),
                    Flow::Email => crate::ws_email::open(ws, out),
                }
            }
        }
        FlowAct::Discard(flow) => match flow {
            // it ends itself, and goes back to the flow that asked for a server
            Flow::Server => crate::ws_vm_picker::left(ws, out),
            Flow::Apps => ws.flows.end(flow),
            Flow::Email => {
                crate::ws_email::discard(ws, out);
                ws.flows.end(flow);
            }
            Flow::MoveDns => {
                crate::ws_move_dns::leave(ws);
                ws.flows.end(flow);
            }
        },
    }
    out.push(Effect::Say(format!("AZWORKSPACE_FLOW {}", ws.flows.shown().map_or("none", Flow::name))));
}

/// What Cancel does: the question comes first when something would be lost.
pub(crate) fn cancel(flow: Flow, loses: bool) -> Press {
    let discard = Act::Flow(FlowAct::Discard(flow));
    Press::Act(Box::new(if loses { Act::Ask(Box::new(discard)) } else { discard }))
}

/// The open page of `flow`.
pub(crate) fn page_of(m: &Manager, app: &RefAny, flow: Flow) -> FlowPage {
    match flow {
        Flow::Apps => wizard::flow_page(m, app),
        Flow::Server => crate::ws_vm_page::flow_page(m, app),
        Flow::Email => crate::ws_email::flow_page(m, app),
        Flow::MoveDns => crate::ws_move_dns_ui::flow_page(&m.ws, app),
    }
}

/// The flow in the content area, drawn.
pub(crate) fn on_show(m: &Manager, app: &RefAny) -> Option<Dom> {
    let flow = m.ws.flows.shown()?;
    Some(frame(app, m.ws.phone, page_of(m, app, flow)))
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

fn step_words(page: &FlowPage) -> String {
    t_args("azworkspace-flow-step", &[("step", Arg::from(page.step + 1)), ("steps", Arg::from(page.steps.len()))])
}

/// The frame round the open page of a flow.
pub(crate) fn frame(app: &RefAny, phone: bool, page: FlowPage) -> Dom {
    let step_name = page.steps.get(page.step).cloned().unwrap_or_default();
    let place = if page.steps.len() > 1 { step_words(&page) } else { String::new() };
    let (main, why) = match &page.main {
        Main::Go { label, .. } => (label.as_str(), ""),
        Main::Held { label, why } => (label.as_str(), why.as_str()),
    };
    let held = matches!(page.main, Main::Held { .. });
    let cancel = if page.cancel.is_some() { t("azworkspace-cancel") } else { String::new() };
    let content = pieces::column("gap: 14px; width: 100%; max-width: 760px; min-width: 0px; flex-shrink: 0; box-sizing: border-box; padding-bottom: 16px;", page.page);
    let scrolls = pieces::column("flex-grow: 1; min-height: 0px; min-width: 0px; overflow-y: auto;", vec![content]).with_id("workspace-flow-page");
    let steps: Vec<AzString> = page.steps.iter().map(|step| s(step)).collect();
    let mut layout = WizardLayout::create(s(&step_name), StringVec::from_vec(steps))
        .with_current_step(page.step)
        .with_page(scrolls)
        .with_labels(s(&t("azworkspace-flow-back")), s(main), s(main), s(&cancel))
        .with_validation(s(why))
        .with_on_event(app.clone(), on_event as WizardOnEventCallbackType);
    if held {
        layout = layout.with_can_go_next(false);
    }
    // the steps side by side need a wide window
    if phone {
        layout = layout.with_style(WizardLayoutStyle::Banner).with_subtitle(s(&place));
    }
    let mut dom = layout.dom();
    name_buttons(&mut dom, page.cancel.is_some(), page.back.is_some());
    // the phone's banner has the name of the step, a desktop's page its title
    pieces::column("flex-grow: 1; min-height: 0px; min-width: 0px;", vec![dom]).with_id(s(&format!("workspace-flow-{}", page.flow.name())))
}

/// The row of buttons of the widget.
const BUTTONS: &str = "__azul-native-wizard-layout-buttons";

/// Gives the buttons of the widget their ids, and takes Back away from a step that has no way back.
fn name_buttons(dom: &mut Dom, has_cancel: bool, has_back: bool) {
    if !dom.root.has_class(s(BUTTONS)) {
        for child in dom.children.as_mut() {
            name_buttons(child, has_cancel, has_back);
        }
        return;
    }
    let row: &mut [Dom] = dom.children.as_mut();
    let count = row.len();
    for (place, button) in row.iter_mut().enumerate() {
        let id = match (count - 1 - place, place) {
            (0, _) => "workspace-flow-main",
            (1, _) if has_back => "workspace-flow-back",
            (1, _) => {
                *button = Dom::create_div();
                continue;
            }
            (_, 0) if has_cancel => "workspace-flow-cancel",
            _ => continue,
        };
        // the button in its box: a script presses the middle of it
        let held: &mut [Dom] = button.children.as_mut();
        if let Some(inner) = held.first_mut() {
            let plain = inner.swap_with_default();
            *inner = plain.with_id(s(id));
        }
    }
}

/// A button of the frame, or a step of the rail.
extern "C" fn on_event(mut data: RefAny, mut info: CallbackInfo, event: WizardEvent) -> Update {
    match event.kind {
        WizardEventKind::Back => press(&mut data, &mut info, Button::Back),
        WizardEventKind::Next | WizardEventKind::Finish => press(&mut data, &mut info, Button::Main),
        WizardEventKind::Cancel => press(&mut data, &mut info, Button::Cancel),
        // a step that was passed is reached the way Back reaches it; one that is to come is not
        WizardEventKind::Step => {
            while step_of(&mut data).is_some_and(|step| step > event.step) {
                let before = step_of(&mut data);
                let _update = press(&mut data, &mut info, Button::Back); // drop: the window is drawn anew in any case
                if step_of(&mut data) >= before {
                    break;
                }
            }
            Update::RefreshDom
        }
    }
}

fn step_of(data: &mut RefAny) -> Option<usize> {
    let app = data.clone();
    let guard = data.downcast_ref::<Manager>()?;
    let m = &*guard;
    m.ws.flows.shown().map(|flow| page_of(m, &app, flow).step)
}

/// A button of the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Cancel,
    Back,
    Main,
}

/// What `button` does on the open page (`None`: no flow is shown, or the button is not there or waits).
pub(crate) fn press_of(m: &Manager, app: &RefAny, button: Button) -> Option<Press> {
    let page = page_of(m, app, m.ws.flows.shown()?);
    match (button, page.main) {
        (Button::Cancel, _) => page.cancel,
        (Button::Back, _) => page.back,
        (Button::Main, Main::Go { press, .. }) => Some(press),
        (Button::Main, Main::Held { .. }) => None,
    }
}

/// Presses `button` of the flow in the content area.
pub(crate) fn press(data: &mut RefAny, info: &mut CallbackInfo, button: Button) -> Update {
    let app = data.clone();
    let found = data.downcast_ref::<Manager>().and_then(|m| press_of(&m, &app, button));
    match found {
        Some(Press::Act(act)) => ws_actions::run(data, info, *act),
        Some(Press::Apps(press)) => wizard::press(data, info, press),
        None => Update::DoNothing,
    }
}

/// The button that a key presses while a flow is shown and nothing lies over it. The system's BACK of a phone goes one step back.
pub(crate) fn button_of(ws: &Ws, key: VirtualKeyCode, system_back: bool, has_focus: bool) -> Option<Button> {
    if ws.flows.shown().is_none() || ws.sheet != Sheet::None {
        return None;
    }
    match key {
        VirtualKeyCode::Escape if system_back => Some(Button::Back),
        VirtualKeyCode::Escape => Some(Button::Cancel),
        // a button that has the focus takes Enter for itself, and a field says when it is done
        VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter if !has_focus => Some(Button::Main),
        _ => None,
    }
}

/// The card of the Overview that goes on with `flow`: which one, and where it stands.
pub(crate) fn card(m: &Manager, app: &RefAny, flow: Flow) -> Dom {
    let page = page_of(m, app, flow);
    let place = t_args("azworkspace-flow-place", &[("step", Arg::from(step_words(&page))), ("name", Arg::from(page.steps.get(page.step).cloned().unwrap_or_default()))]);
    pieces::column(
        CARD,
        vec![
            pieces::block("font-weight: bold;", pieces::text(t(flow.title()))),
            muted(&place),
            primary(app, "azworkspace-flow-continue", &format!("workspace-flow-continue-{}", flow.name()), Act::Flow(FlowAct::Continue(flow))),
        ],
    )
    .with_id(format!("workspace-flow-card-{}", flow.name()).as_str())
}

#[cfg(test)]
#[path = "ws_flow_test.rs"]
mod ws_flow_test;
