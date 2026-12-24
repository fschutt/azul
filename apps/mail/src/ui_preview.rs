//! The message in azul's `Preview`: the mail ITSELF - who it is from and when, then its text or
//! its sanitized HTML on its paper - and nothing else. What the reading pane used to pile around
//! it is behind small (?) buttons in the Preview's header: the message's details (Sent, To, Cc),
//! its attachments and its people. What needs saying at once is the banner at the very top: the
//! pictures AzMail held back, with its own (?) holding the explanation and "Download pictures".
//!
//! On a desktop the Preview is docked at the right of the list; on a phone it is the bottom pane
//! (four detents, a tap on its grip toggles the peek and the half) and the SELECTION and the
//! Preview follow the message at the TOP EDGE of the list while the list scrolls
//! (`ui_main::on_list_event`, `nav::follow`); a tap holds them until the list is scrolled on, and
//! a message is marked read by a tap, never by scrolling past it.
//!
//! The sizes of the text written here are in `rem` (0.75 rem is 12 px at the default root size of
//! 16 px), never in px: they follow the root font size, so a system text size that the engine
//! applies at the root reaches them without a line of this file changing.

use azul::{
    callbacks::{ButtonOnClickCallbackType, PreviewOnEventCallbackType},
    prelude::*,
    shells::ShellEmptyState,
    str::String as AzString,
    widgets::{
        AlertKind, Button, ButtonType, InfoBar, Preview, PreviewBanner, PreviewBannerTone, PreviewDetail, PreviewEvent,
        PreviewEventKind,
    },
};
use azul_appkit::l10n::{label, t, t_args, Arg};

use crate::{
    ids,
    message::{self, Doubt, MessageView},
    ui_main::{self, action_ref, on_action, Action},
    ui_vouch::Mark,
    with_app, MailApp, OpenMessage,
};

/// The widest or tallest a Preview is taken to be from what a drag reported, px.
pub(crate) const PREVIEW_SIZE_MAX: f32 = 4_000.0;

/// A pane size a drag reported, held to what the app keeps: a number that is no size is 0 (the
/// widget's default), a size beyond [`PREVIEW_SIZE_MAX`] is the limit.
#[must_use]
pub(crate) fn clamped_preview_size(size: f32) -> f32 {
    if size.is_finite() && size > 0.0 {
        size.min(PREVIEW_SIZE_MAX)
    } else {
        0.0
    }
}

/// The width the reading pane opens with on a desktop, px: an HTML mail is laid out for about this width.
pub(crate) const READING_DEFAULT: f32 = 480.0;

/// The size the pane is asked for: what the person left it at; before that, [`READING_DEFAULT`] on a desktop and the widget's own first
/// height on a phone (0).
#[must_use]
pub(crate) fn reading_size(kept: f32, phone: bool) -> f32 {
    let kept = clamped_preview_size(kept);
    if kept > 0.0 || phone {
        kept
    } else {
        READING_DEFAULT
    }
}

/// The narrowest a drag makes the pane of a desktop, and what the list beside it keeps, px: the limits of azul's `Preview`, which holds a
/// drag to them. A size it is given is taken as it is.
const PANE_LEAST: f32 = 200.0;
const LIST_LEAST: f32 = 240.0;

/// `size` (of [`reading_size`]) in a desktop window with `room` px beside the sidebar: at most three fifths of it, and the list keeps
/// [`LIST_LEAST`].
#[must_use]
pub(crate) fn fitted_width(size: f32, room: f32) -> f32 {
    size.min(room * 0.6).min(room - LIST_LEAST).max(PANE_LEAST)
}

/// Whether the window has a Preview: the reading pane is on (View > Reading Pane), the mail
/// module is shown, and there is a mailbox to read from.
#[must_use]
pub(crate) const fn shows(reading_pane: bool, module: usize, has_mailbox: bool) -> bool {
    reading_pane && module == 0 && has_mailbox
}

/// Whether the window has a Preview now ([`shows`] for the app's state).
#[must_use]
pub(crate) fn is_shown(s: &MailApp) -> bool {
    shows(s.show_reading, s.module, !s.accounts.is_empty() || s.shows_local())
}

/// The Preview of the window now, for the frame's own slot (the frame puts its body beside it); `None` where it has none (the body is
/// the whole window). `size` is its width, on a phone its height.
pub(crate) fn preview(s: &MailApp, app: &RefAny, size: f32) -> Option<Preview> {
    is_shown(s).then(|| built(s, app, Dom::create_div(), size))
}

/// The Preview of the window now with `body` beside it, as one DOM: the body as it is where the window has no Preview. For a window
/// whose frame slot is not the Preview's (the To-Do bar is the column right of it).
pub(crate) fn docked(s: &MailApp, app: &RefAny, body: Dom, size: f32) -> Dom {
    if is_shown(s) {
        built(s, app, body, size).dom()
    } else {
        body
    }
}

/// The Preview, `size` px wide (on a phone: high), with `body` beside it.
fn built(s: &MailApp, app: &RefAny, body: Dom, size: f32) -> Preview {
    let mut preview = Preview::create(body, pane(s, app))
        .with_title(title(s).as_str())
        .with_size(size)
        .with_form(s.form)
        .with_dom_id(crate::ids::PREVIEW)
        .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType);
    if let Some(open) = &s.open {
        let view = open.view.clone().unwrap_or_default();
        preview = preview.with_detail(PreviewDetail::create(
            label("azmail-preview-details"),
            details_dom(open, &view),
        ));
        if !view.attachments.is_empty() {
            preview = preview.with_detail(
                PreviewDetail::create(label("azmail-preview-attachments"), attachments_dom(s, app, &view))
                    .with_icon("attach_file"),
            );
        }
        preview = preview.with_detail(
            PreviewDetail::create(label("azmail-preview-people"), people_dom(open)).with_icon("person"),
        );
        if let Some(held) = pictures_held(s, open) {
            preview = preview.with_banner(
                PreviewBanner::create(
                    t_args("azmail-preview-pictures-held", &[("held", Arg::from(held.clone()))]).as_str(),
                    PreviewBannerTone::Info,
                )
                .with_icon("image")
                .with_details(held_dom(&held, app)),
            );
        }
    }
    preview
}

/// The Preview's title: the open message's subject, else "Message".
fn title(s: &MailApp) -> String {
    match &s.open {
        Some(open) => {
            let subject = open.view.as_ref().map_or("", |v| v.subject.as_str());
            if subject.is_empty() {
                t("azmail-no-subject")
            } else {
                subject.to_string()
            }
        }
        None => t("azmail-preview-title"),
    }
}

/// Who the open message is from. The line of the list is asked only while the message is not here: it may be from
/// before the message was read as strictly as now.
fn sender_of(open: &OpenMessage) -> String {
    open.view.as_ref().map_or_else(|| open.entry.from.clone(), sender_line)
}

/// The sender of a message, or that nobody can say who it is.
pub(crate) fn sender_line(view: &MessageView) -> String {
    if view.from.is_empty() { t("azmail-unclear-sender") } else { view.from.clone() }
}

/// The warning above a message whose header programs read differently; `None` for every other one.
pub(crate) fn doubt_text(view: &MessageView) -> Option<String> {
    Some(match view.doubt.as_ref()? {
        Doubt::Sender(named) if named.is_empty() => t("azmail-doubt-sender"),
        Doubt::Sender(named) => t_args("azmail-doubt-sender-named", &[("names", Arg::from(named.join(", ")))]),
        Doubt::Unquoted(line) => t_args("azmail-doubt-sender-named", &[("names", Arg::from(line.as_str()))]),
        Doubt::Header => t("azmail-doubt-header"),
    })
}

/// The pane: who the message is from and when, then the message. With none open, the empty state.
fn pane(s: &MailApp, app: &RefAny) -> Dom {
    let Some(open) = &s.open else {
        return ShellEmptyState::create(label("azmail-select-item"))
            .with_icon("mail")
            .dom();
    };
    let sender = sender_of(open);
    let view = open.view.clone().unwrap_or_default();
    let date_source = if view.date.is_empty() {
        open.entry.date.as_str()
    } else {
        view.date.as_str()
    };
    let sent = message::short_date_in(date_source, &chrono::Local);
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; min-width: 0px;");
    if let Some(resend) = crate::ui_compose::resend_of_open(s) {
        column.add_child(
            InfoBar::create(resend.said.as_str())
                .with_kind(AlertKind::Danger)
                .with_icon("error")
                .with_action(label("azmail-compose-send-again"))
                .with_on_action(action_ref(app, Action::SendAgain), on_action as ButtonOnClickCallbackType)
                .dom(),
        );
    }
    // What the person writes is not finished: nobody forged it.
    let own = open.folder == crate::listing::OUTBOX_KEY || crate::folders::Role::of_key(&open.folder) == crate::folders::Role::Drafts;
    if let Some(text) = open.view.as_ref().filter(|_| !own).and_then(doubt_text) {
        column.add_child(InfoBar::create(text).with_kind(AlertKind::Warning).with_icon("warning").dom().with_id(ids::DOUBT_BAR));
    }
    let mark = crate::ui_vouch::mark_of(&s.contacts, open.entry.vouch.as_ref().filter(|_| !own), &sender);
    if let Mark::Denied(domain) = &mark {
        let text = t_args("azmail-vouch-denied", &[("domain", Arg::from(domain.as_str()))]);
        column.add_child(InfoBar::create(text).with_kind(AlertKind::Warning).with_icon("warning").dom().with_id(ids::DENIED_BAR));
    } else if open.view.as_ref().is_some_and(|view| view.doubt.is_none()) {
        // one sentence at a time: a sender nobody can name goes first, then what the domain itself says
        if let Some(bar) = crate::ui_fraud::bar(open, app) {
            column.add_child(bar);
        }
    }
    if let Some(bar) = crate::ui_fraud::note_bar(open, app) {
        column.add_child(bar);
    }
    if let Some(bar) = crate::ui_fraud::unchecked_bar(open, app) {
        column.add_child(bar);
    }
    if let Some(bar) = crate::ui_crypt::bar_dom(open) {
        column.add_child(bar);
    }
    let mut head = Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; align-items: baseline; gap: 10px; padding: 8px 14px 4px 14px; \
             font-size: 0.75rem; color: system:secondary-text; user-select: text;",
        )
        .with_child(
            Dom::create_span_with_text(ui_main::display_name(&sender))
                .with_css("font-weight: 700; color: system:text; flex-shrink: 1; min-width: 0px;"),
        );
    if let Some(mark) = crate::ui_vouch::beside(&mark) {
        head.add_child(mark);
    }
    head.add_child(Dom::create_span_with_text(sent.as_str()).with_css("flex-shrink: 0;"));
    column.with_child(head).with_child(crate::ui_fraud::with_links(ui_main::message_body(s, open, &view), &crate::ui_fraud::pages(s, open), app))
}

/// A row of a popover: a name and what it says.
fn fact(name: AzString, value: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; gap: 8px; font-size: 0.75rem;")
        .with_child(
            Dom::create_span_with_text(name.as_str())
                .with_css("flex-shrink: 0; width: 44px; color: system:secondary-text;"),
        )
        .with_child(Dom::create_span_with_text(value).with_css("flex-grow: 1; min-width: 0px; overflow-wrap: anywhere; user-select: text;"))
}

/// Behind the first (?): Sent, To, Cc.
fn details_dom(open: &OpenMessage, view: &MessageView) -> Dom {
    let date_source = if view.date.is_empty() {
        open.entry.date.as_str()
    } else {
        view.date.as_str()
    };
    let sent = message::short_date_in(date_source, &chrono::Local);
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(fact(label("azmail-field-from"), sender_of(open).as_str()))
        .with_child(fact(label("azmail-field-sent"), sent.as_str()));
    if !view.to.is_empty() {
        column.add_child(fact(label("azmail-field-to"), view.to.as_str()));
    }
    if !view.cc.is_empty() {
        column.add_child(fact(label("azmail-field-cc"), view.cc.as_str()));
    }
    column
}

/// The most attachments the popover lists; a message with more says how many it leaves out.
pub(crate) const MAX_ATTACHMENT_ROWS: usize = 50;

/// Behind the attachments' (?): their names and sizes, one to a line; where the platform has a
/// share sheet, each with "Open with..." and "Share" ("Save to Files" is a row of that sheet).
fn attachments_dom(s: &MailApp, app: &RefAny, view: &MessageView) -> Dom {
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; gap: 4px;");
    for (index, attachment) in view.attachments.iter().enumerate().take(MAX_ATTACHMENT_ROWS) {
        let size = azul_appkit::l10n::decimal(azul::file::DiskSpace::format_bytes(attachment.size as u64).as_str());
        let mut row = Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; gap: 8px;")
            .with_child(
                Dom::create_span_with_text(format!("{} ({size})", attachment.name))
                    .with_css("flex-grow: 1; min-width: 0px; overflow-wrap: anywhere; font-size: 0.75rem;"),
            );
        // A desktop has no share sheet: the attachment is saved in a file the user names.
        if s.form != azul::widgets::FormFactor::Phone {
            row.add_child(
                Button::with_type(label("azmail-cmd-save-attachment"), ButtonType::Secondary)
                    .with_on_click(
                        action_ref(app, Action::SaveAttachment(index)),
                        on_action as ButtonOnClickCallbackType,
                    )
                    .dom(),
            );
        }
        if s.can_share {
            for (text, action) in [
                ("azmail-cmd-open-with", Action::OpenAttachment(index)),
                ("azmail-cmd-share", Action::ShareAttachment(index)),
            ] {
                row.add_child(
                    Button::with_type(label(text), ButtonType::Secondary)
                        .with_on_click(action_ref(app, action), on_action as ButtonOnClickCallbackType)
                        .dom(),
                );
            }
        }
        column.add_child(row);
    }
    if view.attachments.len() > MAX_ATTACHMENT_ROWS {
        column.add_child(
            Dom::create_span_with_text(t_args(
                "azmail-more-attachments",
                &[("count", Arg::from(view.attachments.len() - MAX_ATTACHMENT_ROWS))],
            ))
            .with_css("font-size: 0.75rem;"),
        );
    }
    column
}

/// Behind the people's (?): the sender, with the initials the PIM apps show.
fn people_dom(open: &OpenMessage) -> Dom {
    let name = ui_main::display_name(&sender_of(open));
    let initials = azul_pim::initials::initials(&name);
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; gap: 10px;")
        .with_child(
            Dom::create_span_with_text(initials.as_str())
                .with_css("font-weight: 700; padding: 6px 8px; border-radius: 16px; background: rgba(127, 127, 127, 0.2);"),
        )
        .with_child(Dom::create_span_with_text(t_args("azmail-see-more-about", &[("name", Arg::from(name))])))
}

/// What the held-back pictures are called ("3 pictures and 1 font"), when the open message has
/// pictures held back and "Download pictures" was not clicked.
fn pictures_held(s: &MailApp, open: &OpenMessage) -> Option<String> {
    let sanitized = open.sanitized.as_ref().filter(|_| !s.plain_text)?;
    if sanitized.blocked_images == 0 || open.pictures || !crate::ui_crypt::may_fetch(open) {
        return None;
    }
    // what the pre-pass found on the web, else "some pictures" (pictures that are not on the web)
    Some(match sanitized.remote.summary() {
        summary if summary.is_empty() => t("azmail-some-pictures"),
        summary => summary,
    })
}

/// Behind the banner's (?): the explanation and the button that downloads them.
fn held_dom(held: &str, app: &RefAny) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 8px; max-width: 320px;")
        .with_child(
            Dom::create_span_with_text(t_args("azmail-pictures-held", &[("held", Arg::from(held))]))
                .with_css("font-size: 0.75rem;"),
        )
        .with_child(
            Button::with_type(label("azmail-download-pictures"), ButtonType::Primary)
                .with_on_click(action_ref(app, Action::LoadPictures), on_action as ButtonOnClickCallbackType)
                .dom(),
        )
}

/// The pane's size as a drag reports it: kept for the next build. The foot row "Collapse" switches the reading pane off as
/// View > Reading Pane > Off does.
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    if event.kind == PreviewEventKind::Collapsed {
        return ui_main::run_action(&mut data, &mut info, Action::ShowReading(false));
    }
    with_app(&mut data, |s, _| {
        s.preview_size = clamped_preview_size(event.size);
        // while the pane is dragged the widget moves it; a rebuild is for where it settled
        if event.kind == PreviewEventKind::Settled {
            Update::RefreshDom
        } else {
            Update::DoNothing
        }
    })
    .unwrap_or(Update::DoNothing)
}

#[cfg(test)]
#[path = "ui_preview_test.rs"]
mod ui_preview_test;
