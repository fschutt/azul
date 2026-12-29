//! The system's notifications of AzMeet: someone calls directly, somebody records the call, a device asks to join, a message arrived. Only while the window is
//! not the one in use, and each thing once. What is due is found here from plain facts; [`post`] hands it to the system.

use azul::notification::Notification;

use super::*;

/// What has been announced, so that nothing is said twice.
#[derive(Debug, Default)]
pub(crate) struct Announced {
    /// The direct call that rang last, by the safety words: they are of two people, and stay when a name changes while it asks.
    call: Option<String>,
    /// The devices that asked to join, `<room> <device>`.
    knocks: BTreeSet<String>,
    /// The recordings of others that were announced: the person and the number.
    recorders: BTreeSet<(u64, u32)>,
    /// How many messages were unread in each room.
    unread: BTreeMap<String, usize>,
    /// The system was asked whether AzMeet may notify.
    asked: bool,
}

/// What stands now.
#[derive(Debug, Default, Clone)]
pub(crate) struct Facts {
    /// The window is in use: nothing is announced, all of it counts as seen.
    pub focused: bool,
    /// The question on the screen: a direct call coming in, or a person somebody brings into it.
    pub call: Option<Asking>,
    /// The devices asking to join: what tells each apart, its name, the room's title.
    pub knocks: Vec<(String, String, String)>,
    /// The rooms: the id, the title, how many messages are unread, the last one ("Ben: Hello").
    pub rooms: Vec<(String, String, usize, String)>,
    /// Who records the call this person is in: the person, the number of the recording and the name.
    pub recorders: Vec<(u64, u32, String)>,
}

/// A question that waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asking {
    /// What tells it apart.
    pub id: String,
    /// The key of its title.
    pub title: &'static str,
    /// What is asked: "Ben calls you directly".
    pub body: String,
}

/// One notification: its id (a later one of the same id takes its place), its title, its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Alert {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// The longest text of a message a notification shows.
const BODY_CHARS: usize = 160;

impl Announced {
    /// What is new in `facts` since the last look.
    pub(crate) fn due(&mut self, facts: &Facts) -> Vec<Alert> {
        let mut alerts = Vec::new();
        let call = facts.call.as_ref().map(|asking| asking.id.clone());
        if let Some(asking) = facts.call.as_ref().filter(|_| call != self.call) {
            alerts.push(Alert {
                id: String::from("azmeet_call"),
                title: t(asking.title),
                body: asking.body.clone(),
            });
        }
        self.call = call;
        for (id, name, room) in facts.knocks.iter().filter(|(id, ..)| !self.knocks.contains(id)) {
            alerts.push(Alert {
                id: format!("azmeet_knock_{id}"),
                title: room.clone(),
                body: t_args("azmeet-asks-to-join", &[("name", Arg::from(name.as_str()))]),
            });
        }
        self.knocks = facts.knocks.iter().map(|(id, ..)| id.clone()).collect();
        for (who, _, name) in facts.recorders.iter().filter(|(who, number, _)| !self.recorders.contains(&(*who, *number))) {
            alerts.push(Alert {
                // (a second recording of one person takes the place of the first notice)
                id: format!("azmeet_recording_{who}"),
                title: t("azmeet-record-alert"),
                body: t_args("azmeet-record-ask", &[("name", Arg::from(name.as_str()))]),
            });
        }
        self.recorders = facts.recorders.iter().map(|(who, number, _)| (*who, *number)).collect();
        for (id, title, unread, last) in &facts.rooms {
            // a room seen for the first time (the start) is not news
            if self.unread.get(id).is_some_and(|before| unread > before) {
                alerts.push(Alert {
                    id: format!("azmeet_room_{id}"),
                    title: title.clone(),
                    body: last.chars().take(BODY_CHARS).collect(),
                });
            }
        }
        self.unread = facts.rooms.iter().map(|(id, _, unread, _)| (id.clone(), *unread)).collect();
        if facts.focused {
            alerts.clear();
        }
        alerts
    }
}

/// What stands now in `s`; `focused`: the window is in use.
fn facts(s: &MeetState, focused: bool) -> Facts {
    let mut facts = Facts { focused, ..Facts::default() };
    facts.call = direct_call::incoming_view(s).and_then(|call| match call.comes {
        ui::Comes::Calls | ui::Comes::BroughtBy(_) => Some(Asking {
            title: call.title(),
            body: call.headline(),
            id: call.words,
        }),
        // (it comes up right after a click in the window: nobody has to be called to it)
        ui::Comes::UsesRelay(_) | ui::Comes::AddressUsesRelay(_) => None,
    });
    facts.recorders = record_run::recorders(s);
    for (id, chat) in &s.chats {
        let title = room_title(chat.kind, &chat.code);
        for knock in knock_rows(s, chat) {
            facts.knocks.push((format!("{id} {}", knock.device), ui::person_name(&knock.name), title.clone()));
        }
        let last = chat.messages().iter().rev().find(|m| !m.mine);
        let last = last.map_or_else(String::new, |m| format!("{}: {}", ui::person_name(&m.name), m.text));
        facts.rooms.push((id.clone(), title, chat.unread(), last));
    }
    facts
}

/// Asks the system once a run whether AzMeet may notify, when the setting allows it: with the first meeting that is joined, not
/// at the start.
pub(crate) fn ask(data: &mut RefAny, info: &mut CallbackInfo) {
    let due = data
        .downcast_mut::<MeetState>()
        .is_some_and(|mut s| s.notifications && !std::mem::replace(&mut s.announced.asked, true));
    if due {
        info.request_notification_permission();
    }
}

/// Looks at what is new and tells the system, when the setting allows it.
pub(crate) fn post(s: &mut MeetState, info: &mut CallbackInfo) {
    let focused = info.get_current_window_state().window_focused;
    let facts = facts(s, focused);
    let due = s.announced.due(&facts);
    if !s.notifications {
        return;
    }
    for alert in due {
        info.post_notification(Notification::create(alert.id.as_str(), alert.title.as_str()).with_body(alert.body.as_str()));
    }
}

#[cfg(test)]
#[path = "alerts_test.rs"]
mod alerts_test;
