//! The Preview (azul's `Preview`): the room ITSELF and nothing else. In a room's view it is the room:
//! its status, when it is, its link with "Copy link", and Join call and Leave room; behind small (?)
//! buttons in its header are the participants (their safety codes, "Mark verified") and the security
//! (this device's safety code, the room's key). In a call it is the call's chat (or the people, or
//! the statistics, as the View tab chose), with the people and the invite link behind (?). What
//! needs saying at once is the banner at the very top: the devices that ask to join, with "Admit"
//! behind its own (?).
//!
//! On a desktop the Preview is docked at the right of the screen; on a phone it is the bottom pane
//! (four detents, a tap on its grip toggles the peek and the half). It stands where there is a room
//! to show: the start page, the waiting room (its page holds the meeting already), the direct-call page
//! and the settings have none.
//!
//! The sizes of the text written here are in `rem` (0.875 rem is 14 px at the default root size of
//! 16 px), never in px: they follow the root font size, so a system text size that the engine
//! applies at the root reaches them without a line of this file changing.

use super::*;

use azul::{
    callbacks::PreviewOnEventCallbackType,
    shells::ShellEmptyState,
    widgets::{Preview, PreviewBanner, PreviewBannerTone, PreviewDetail, PreviewEvent, PreviewEventKind},
};
use azul_appkit::l10n::label;

use crate::ui::{self, Actions, CallView, PanelView, UiScreen};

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

/// Whether `screen` has a Preview at all (the View tab can still switch it off, and a call's pane
/// can be closed).
#[must_use]
pub(crate) const fn has_preview(screen: UiScreen) -> bool {
    matches!(screen, UiScreen::Room | UiScreen::Call)
}

/// The Preview of the window now; `None` where it has none.
pub(crate) fn preview(view: &CallView, app: &RefAny, actions: &Actions, _phone: bool) -> Option<Preview> {
    if !view.frame.show_preview || !has_preview(view.screen) {
        return None;
    }
    if view.screen == UiScreen::Call && view.panel == PanelView::Closed {
        return None;
    }
    let (title, pane) = match view.screen {
        UiScreen::Room => match &view.room_page {
            Some(page) => (page.title.clone(), ui::room_facts(page, app, actions, view.frame.phone)),
            None => (t("azmeet-preview-title"), empty()),
        },
        _ => (call_title(view), call_pane(view, app, actions)),
    };
    let mut preview = Preview::create(Dom::create_div(), pane)
        .with_title(title.as_str())
        .with_open(true)
        .with_size(clamped_preview_size(view.frame.preview_size))
        .with_form(view.frame.form)
        .with_dom_id(ids::PREVIEW_PANE)
        .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType);
    let knocks: &[ui::MemberRow] = match view.screen {
        UiScreen::Room => view.room_page.as_ref().map_or(&[], |p| p.knocks.as_slice()),
        _ => view.knocks.as_slice(),
    };
    match view.screen {
        UiScreen::Room => {
            if let Some(page) = &view.room_page {
                preview = preview
                    .with_detail(
                        PreviewDetail::create(label("azmeet-preview-participants"), ui::participants(page, app, actions))
                            .with_icon("group"),
                    )
                    .with_detail(
                        PreviewDetail::create(label("azmeet-preview-security"), ui::security(page)).with_icon("lock"),
                    );
            }
        }
        _ => {
            if view.panel != PanelView::People {
                preview = preview.with_detail(
                    PreviewDetail::create(label("azmeet-tab-people"), ui::people(view, app, actions)).with_icon("group"),
                );
            }
            if !view.link.is_empty() {
                preview = preview.with_detail(
                    PreviewDetail::create(
                        label("azmeet-preview-link"),
                        Dom::create_div()
                            .with_css("display: flex; flex-direction: column; max-width: 360px;")
                            .with_child(ui::link_row_with(
                                &view.link,
                                view.copied,
                                app,
                                actions.copy_link,
                                ids::COPY_LINK,
                                view.frame.phone,
                            )),
                    )
                    .with_icon("link"),
                );
            }
            // The transcript of the call: the button, and what it needs (behind a button of the header, like the link).
            if view.transcribe.shown {
                preview = preview.with_detail(
                    PreviewDetail::create(label("azmeet-transcribe-title"), crate::ui_transcribe::detail(view, app, actions))
                        .with_icon("subtitles"),
                );
            }
        }
    }
    if !knocks.is_empty() {
        preview = preview.with_banner(
            PreviewBanner::create(
                t_args("azmeet-preview-knocks", &[("count", Arg::from(knocks.len()))]).as_str(),
                PreviewBannerTone::Warning,
            )
            .with_icon("person_add")
            .with_details(ui::knocks_dom(knocks, app, actions)),
        );
    }
    Some(preview)
}

/// What the pane says with nothing to show.
fn empty() -> Dom {
    ShellEmptyState::create(label("azmeet-preview-empty"))
        .with_icon("forum")
        .with_detail(label("azmeet-preview-empty-detail"))
        .dom()
}

/// The call's pane title: the room's name, else what the pane shows.
fn call_title(view: &CallView) -> String {
    match &view.room_title {
        Some(title) => title.clone(),
        None => t(match view.panel {
            PanelView::People => "azmeet-tab-people",
            PanelView::Statistics => "azmeet-tab-statistics",
            PanelView::Chat | PanelView::Closed => "azmeet-tab-chat",
        }),
    }
}

/// The call's pane: the chat, the people or the statistics, as the View tab chose.
fn call_pane(view: &CallView, app: &RefAny, actions: &Actions) -> Dom {
    match view.panel {
        PanelView::People => ui::people(view, app, actions),
        PanelView::Statistics | PanelView::Closed => ui::statistics(view),
        PanelView::Chat => ui::chat(view, app, actions),
    }
}

/// The pane's size as a drag reports it: kept for the next build. The foot row "Collapse" hides the pane as the View tab's
/// Preview switch does (`ui_ribbon::on_toggle_preview`).
extern "C" fn on_preview(mut data: RefAny, _info: CallbackInfo, event: PreviewEvent) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if event.kind == PreviewEventKind::Collapsed {
        s.show_preview = false;
        return Update::RefreshDom;
    }
    s.preview_size = clamped_preview_size(event.size);
    // while the pane is dragged the widget moves it; a rebuild is for where it settled
    if event.kind == PreviewEventKind::Settled {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

#[cfg(test)]
#[path = "ui_preview_test.rs"]
mod ui_preview_test;
