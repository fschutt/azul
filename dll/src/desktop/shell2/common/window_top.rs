//! What a shell answers when the user takes hold of the top of a window ([`azul_layout::window_top`]).

/// What became of a move of the window that began with the pointer on its top.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMove {
    /// The system moves the window, and has the pointer until the button is up.
    BySystem,
    /// The window stays, and the pointer is still the page's.
    Refused(MoveRefusal),
}

/// Why a window is not moved.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveRefusal {
    /// It is none a user moves: a popup, or the one window of a phone.
    FixedWindow,
    /// The desktop moves no window for a program.
    NoSystemMove,
    /// The system wants the press the move began with, and there is none.
    NoPress,
}

/// Who has the pointer whose button is down.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointerHeldBy {
    /// The page.
    #[default]
    ThePage,
    /// The system, which moves the window with it and keeps the release of the button to itself.
    TheSystem,
}

/// What a drag of a box with `-azul-app-region: drag` moves.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionMoves {
    /// The window.
    TheWindow,
    /// The panel it is the grip of, which is torn off or is on its way already.
    APanel,
    /// Nothing: a popup stays where it is.
    Nothing,
}

/// Whether the system's menu of the window opened.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMenu {
    /// It is on the screen.
    Shown,
    /// The system has none for this window.
    None,
}

/// Where an event goes after the window looked at it.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventGoes {
    /// On to the callbacks of the page.
    ToThePage,
    /// Nowhere: the window did what it asks for.
    NoFurther,
}

/// What a user does with a title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleBarAct {
    /// Press and move.
    Move,
    /// Press twice.
    DoubleClick,
    /// Press the secondary button.
    Menu,
}
