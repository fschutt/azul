//! The window of AzReview closes. The review session ends and the microphone closes at the first request, and the marks that are not on
//! the disk are written in the same moment (`session_io::write_before_close`). Two things hold the window ([`CloseHold`], the same as in the
//! other apps):
//! - the board is being written on its Thread: the window closes when that is done ([`board_written`]);
//! - the disk refused something: the window says so and stays; the next close goes ahead.

use azul::prelude::*;
use azul_appkit::{
    files::MainClose,
    l10n::{t_args, Arg},
};

use crate::{review_session::Event, session_io, whiteboard_plug, AppState};

/// Whether the disk has what a person made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    Yes,
    /// A Thread writes it at this moment.
    OnItsWay,
    /// The disk refused it: why.
    No(String),
}

/// The window is asked to close (its close button, Cmd+W, or the close Cmd+Q asks of every window).
pub extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let told = data.downcast_ref::<AppState>().is_some_and(|s| s.close.told);
    if !told {
        // a change of the board that is in no file yet, or that the disk refused before
        whiteboard_plug::on_changed(&mut data, &mut info);
    }
    let board = whiteboard_plug::kept(&data);
    let Some(mut s) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    s.voice.review_event(Event::WindowClose);
    let session = session_io::write_before_close(&mut s);
    match s.asked_to_close(&session, &board) {
        MainClose::Close => Update::DoNothing,
        MainClose::Wait => {
            println!("AZREVIEW_CLOSE waits");
            info.prevent_window_close();
            Update::DoNothing
        }
        MainClose::Tell => {
            info.prevent_window_close();
            Update::RefreshDom
        }
    }
}

/// A write of the board is over: a close that waited for it goes on (and is asked again, so what was marked meanwhile is written too).
pub(crate) fn board_written(data: &mut RefAny, info: &mut CallbackInfo) {
    let board = whiteboard_plug::kept(data);
    let step = data.downcast_mut::<AppState>().and_then(|mut s| s.board_landed(&board));
    match step {
        Some(MainClose::Close) => info.close_window(),
        Some(MainClose::Wait | MainClose::Tell) | None => {}
    }
}

impl AppState {
    /// What a close request does when this is what the disk has of the session and of the board.
    pub(crate) fn asked_to_close(&mut self, session: &Kept, board: &Kept) -> MainClose {
        let refused = [session, board].into_iter().find_map(Kept::refusal);
        // (what the disk refused is said at once, not when the board is written)
        let waits = *board == Kept::OnItsWay && (refused.is_none() || self.close.told);
        let step = self.close.request(waits, usize::from(refused.is_some()));
        self.tell(step, refused);
        step
    }

    /// The board is written, or was refused. `None`: no close waited for it, or it is written once more.
    fn board_landed(&mut self, board: &Kept) -> Option<MainClose> {
        let refused = board.refusal();
        let step = self.close.landed(*board == Kept::OnItsWay, usize::from(refused.is_some()))?;
        self.tell(step, refused);
        Some(step)
    }

    /// A window that stays says why.
    fn tell(&mut self, step: MainClose, refused: Option<&str>) {
        match step {
            MainClose::Tell => self.problem = refused.map(|why| t_args("azreview-close-not-saved", &[("why", Arg::from(why))])),
            MainClose::Wait | MainClose::Close => {}
        }
    }
}

impl Kept {
    /// Why the disk does not have it.
    fn refusal(&self) -> Option<&str> {
        match self {
            Kept::No(why) => Some(why),
            Kept::Yes | Kept::OnItsWay => None,
        }
    }
}

#[cfg(test)]
#[path = "closing_test.rs"]
mod closing_test;
