//! iOS display geometry and system UI layout derived without private UIKit APIs.
//!
//! `UIView.safeAreaInsets` reports edge clearances, while notch/Dynamic Island shapes, corner radii,
//! and bar dimensions come from [`IOS_DISPLAY_CLASSES`] keyed by portrait point size (falling back
//! to [`UNKNOWN_CUTOUT_CLASS`] when a phone top/side inset is at least `CUTOUT_INSET_POINTS`), with
//! cutouts marked `approximate`. Measured insets supply home-indicator height (21 pt landscape,
//! 34 pt portrait) and iPad status-bar height.

/// The kind of cutout a class of iPhone has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IosCutout {
    /// A display without a cutout (the home button models, the iPads).
    None,
    /// The notch of the iPhone X to 14: open to the top edge.
    Notch,
    /// The Dynamic Island of the iPhone 14 Pro and later: a pill below the top edge.
    Island,
}

/// Device fingerprint sensor placement observable on iOS (`Front` for home-button iPhones,
/// `Unknown` when Touch ID is present on iPads, `None` for Face ID or no biometric sensor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IosFingerprint {
    /// No fingerprint sensor (Face ID or no Touch ID hardware).
    None,
    /// The Touch ID button below the display of a home button phone.
    Front,
    /// Touch ID, and the system does not say where or what kind (an iPad's top button or home button).
    Unknown,
}

/// A rectangle in the window's coordinates (points, origin top left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IosRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One class of display of an iPhone, found by the portrait size of the screen in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IosDisplayClass {
    /// The short side of the screen in points (the width, held upright).
    pub short: f32,
    /// The long side of the screen in points (the height, held upright).
    pub long: f32,
    /// What the display has in its top edge.
    pub cutout: IosCutout,
    /// Upright cutout `(width, height)` in points (uses the largest dimensions among models sharing
    /// a screen size so app content keeps a safe margin).
    pub cutout_size: (f32, f32),
    /// How far the cutout is from the top edge of the glass (0 for a notch).
    pub cutout_top: f32,
    /// The radius of the display's corners, points.
    pub corner_radius: f32,
    /// The height of the status bar upright, points.
    pub status_height: f32,
    /// Whether the phone has a home button with Touch ID (no Face ID, no cutout).
    pub home_button: bool,
}

/// One row of the table of display classes: the eight numbers read left to right in `IOS_DISPLAY_CLASSES`.
#[allow(clippy::too_many_arguments)]
const fn class(
    short: f32,
    long: f32,
    cutout: IosCutout,
    cutout_size: (f32, f32),
    cutout_top: f32,
    corner_radius: f32,
    status_height: f32,
    home_button: bool,
) -> IosDisplayClass {
    IosDisplayClass {
        short,
        long,
        cutout,
        cutout_size,
        cutout_top,
        corner_radius,
        status_height,
        home_button,
    }
}

/// Hardware display classes for iOS 17+ devices by portrait point dimensions (Dynamic Island,
/// notch, and home-button models), using community-measured cutout sizes and corner radii.
pub static IOS_DISPLAY_CLASSES: [IosDisplayClass; 12] = [
    // Dynamic Island
    class(440.0, 956.0, IosCutout::Island, (125.0, 37.0), 14.0, 62.0, 54.0, false), // 16 Pro Max
    class(402.0, 874.0, IosCutout::Island, (125.0, 37.0), 14.0, 62.0, 54.0, false), // 16 Pro
    class(430.0, 932.0, IosCutout::Island, (126.0, 37.0), 11.0, 55.0, 54.0, false), // 14 Pro Max, 15 Plus, 15 Pro Max, 16 Plus
    class(393.0, 852.0, IosCutout::Island, (126.0, 37.0), 11.0, 55.0, 54.0, false), // 14 Pro, 15, 15 Pro, 16
    // the notch
    class(428.0, 926.0, IosCutout::Notch, (209.0, 34.0), 0.0, 53.0, 47.0, false), // 12 Pro Max, 13 Pro Max, 14 Plus
    class(390.0, 844.0, IosCutout::Notch, (209.0, 34.0), 0.0, 47.0, 47.0, false), // 12, 12 Pro, 13, 13 Pro, 14
    class(375.0, 812.0, IosCutout::Notch, (209.0, 34.0), 0.0, 44.0, 44.0, false), // X, XS, 11 Pro, 12 mini, 13 mini
    class(414.0, 896.0, IosCutout::Notch, (209.0, 30.0), 0.0, 41.0, 48.0, false), // XR, 11, XS Max, 11 Pro Max
    // the home button (Touch ID)
    class(375.0, 667.0, IosCutout::None, (0.0, 0.0), 0.0, 0.0, 20.0, true), // SE (2nd, 3rd generation), 8, 7, 6s, 6
    class(414.0, 736.0, IosCutout::None, (0.0, 0.0), 0.0, 0.0, 20.0, true), // 8 Plus, 7 Plus, 6s Plus, 6 Plus
    class(320.0, 568.0, IosCutout::None, (0.0, 0.0), 0.0, 0.0, 20.0, true), // SE (1st generation), 5s
    class(320.0, 480.0, IosCutout::None, (0.0, 0.0), 0.0, 0.0, 20.0, true), // 4s and older: no longer run, kept for a simulator
];

/// A top inset of this many points or more on a phone says the display has a cutout whatever its size is.
pub const CUTOUT_INSET_POINTS: f32 = 40.0;

/// The tolerance of a size match: a Simulator window or a zoomed display differs by a fraction of a point.
const SIZE_TOLERANCE_POINTS: f32 = 0.6;

/// The class of an iPhone's display for a window of `width` x `height` points (either orientation), or `None` for a
/// size in no row.
#[must_use]
pub fn display_class(width: f32, height: f32) -> Option<&'static IosDisplayClass> {
    let (short, long) = if width <= height { (width, height) } else { (height, width) };
    IOS_DISPLAY_CLASSES
        .iter()
        .find(|c| (c.short - short).abs() <= SIZE_TOLERANCE_POINTS && (c.long - long).abs() <= SIZE_TOLERANCE_POINTS)
}

/// The class standing in for a phone whose size is in no row but whose safe area says it has a cutout: the island of
/// the common sizes, with the corner radius of the larger phones.
pub static UNKNOWN_CUTOUT_CLASS: IosDisplayClass =
    class(0.0, 0.0, IosCutout::Island, (126.0, 37.0), 11.0, 55.0, 54.0, false);

/// What the display has, in the window's coordinates, for the window's current orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IosDisplay {
    /// The cutout, when the display has one: its bounding rect and what it looks like. Always approximate.
    pub cutout: Option<(IosRect, IosCutout)>,
    /// The radius of every corner of the display, points (0: square corners, or not known).
    pub corner_radius: f32,
    /// Status bar bounds when visible (`None` in landscape on iPhone).
    pub status_bar: Option<IosRect>,
    /// The home indicator's rect (the bottom inset), `None` where there is none.
    pub home_indicator: Option<IosRect>,
    /// The fingerprint sensor: never a place on the glass.
    pub fingerprint: IosFingerprint,
}

/// How the window is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Upright (or upside down on an iPad).
    Portrait,
    /// Landscape with the top/cutout at the left edge (`UIInterfaceOrientationLandscapeRight`).
    CutoutLeft,
    /// Landscape with the top/cutout at the right edge (`UIInterfaceOrientationLandscapeLeft`).
    CutoutRight,
}

/// Determines [`Turn`] from window dimensions and `UIInterfaceOrientation` (`1` portrait,
/// `2` upside down, `3` landscape right, `4` landscape left; defaults landscape to `CutoutLeft`).
#[must_use]
pub const fn turn_of(width: f32, height: f32, interface_orientation: i64) -> Turn {
    if width <= height {
        return Turn::Portrait;
    }
    match interface_orientation {
        4 => Turn::CutoutRight,
        _ => Turn::CutoutLeft,
    }
}

/// Computes [`IosDisplay`] geometry from window dimensions, `safeAreaInsets` `(top, right, bottom,
/// left)` in points, `is_pad` idiom flag, `touch_id_hardware` capability, and [`Turn`].
#[must_use]
pub fn ios_display(
    width: f32,
    height: f32,
    insets: (f32, f32, f32, f32),
    is_pad: bool,
    touch_id_hardware: bool,
    turn: Turn,
) -> IosDisplay {
    let (top, right, bottom, left) = insets;
    let side = left.max(right);
    let inset_says_cutout = !is_pad && (top >= CUTOUT_INSET_POINTS || side >= CUTOUT_INSET_POINTS);
    let known = if is_pad { None } else { display_class(width, height) };
    let class = known.or(if inset_says_cutout { Some(&UNKNOWN_CUTOUT_CLASS) } else { None });
    let (cutout, corner_radius, status_height, home_button) = match class {
        Some(c) => (cutout_rect(c, width, height, turn), c.corner_radius, c.status_height, c.home_button),
        None => (None, 0.0, top, false),
    };
    let fingerprint = if home_button {
        IosFingerprint::Front
    } else if touch_id_hardware {
        IosFingerprint::Unknown
    } else {
        IosFingerprint::None
    };
    // The status bar: an iPhone's is only there upright (on its side it is hidden and the top inset is 0); an iPad's
    // is the top inset.
    let status_bar = if top > 0.0 {
        let height_of_bar = if is_pad { top } else { status_height };
        Some(IosRect { x: 0.0, y: 0.0, width, height: height_of_bar })
    } else {
        None
    };
    let home_indicator = if bottom > 0.0 {
        Some(IosRect { x: 0.0, y: (height - bottom).max(0.0), width, height: bottom })
    } else {
        None
    };
    IosDisplay { cutout, corner_radius, status_bar, home_indicator, fingerprint }
}

/// Computes the cutout bounding rectangle centered along the device's top edge in the current [`Turn`].
fn cutout_rect(class: &IosDisplayClass, width: f32, height: f32, turn: Turn) -> Option<(IosRect, IosCutout)> {
    if class.cutout == IosCutout::None {
        return None;
    }
    let (w, h) = class.cutout_size;
    let rect = match turn {
        Turn::Portrait => IosRect { x: width / 2.0 - w / 2.0, y: class.cutout_top, width: w, height: h },
        Turn::CutoutLeft => IosRect { x: class.cutout_top, y: height / 2.0 - w / 2.0, width: h, height: w },
        Turn::CutoutRight => IosRect {
            x: width - class.cutout_top - h,
            y: height / 2.0 - w / 2.0,
            width: h,
            height: w,
        },
    };
    Some((rect, class.cutout))
}

/// What the view controller answers UIKit with about the system's chrome (`prefersStatusBarHidden`,
/// `preferredStatusBarStyle`, `prefersHomeIndicatorAutoHidden`, `preferredScreenEdgesDeferringSystemGestures`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IosSystemUi {
    /// `prefersStatusBarHidden`.
    pub status_bar_hidden: bool,
    /// `preferredStatusBarStyle`: [`STATUS_BAR_STYLE_DEFAULT`], [`STATUS_BAR_STYLE_LIGHT`] or [`STATUS_BAR_STYLE_DARK`].
    pub status_bar_style: i64,
    /// `prefersHomeIndicatorAutoHidden`.
    pub home_indicator_hidden: bool,
    /// `preferredScreenEdgesDeferringSystemGestures`: a `UIRectEdge` bit set.
    pub deferred_edges: u64,
}

/// `UIStatusBarStyleDefault`: dark or light by the interface style, the system's choice.
pub const STATUS_BAR_STYLE_DEFAULT: i64 = 0;
/// `UIStatusBarStyleLightContent`: light icons, for a dark background.
pub const STATUS_BAR_STYLE_LIGHT: i64 = 1;
/// `UIStatusBarStyleDarkContent` (iOS 13): dark icons, for a light background.
pub const STATUS_BAR_STYLE_DARK: i64 = 3;
/// `UIRectEdgeTop`.
pub const EDGE_TOP: u64 = 1;
/// `UIRectEdgeBottom`.
pub const EDGE_BOTTOM: u64 = 4;

/// Maps bar visibility and icon style (`0` auto, `1` light, `2` dark) to [`IosSystemUi`],
/// deferring edge gestures on hidden bars so a second swipe is required to reveal system overlays.
#[must_use]
pub const fn system_ui_of(status_hidden: bool, navigation_hidden: bool, icons: u8) -> IosSystemUi {
    let mut deferred_edges = 0;
    if status_hidden {
        deferred_edges |= EDGE_TOP;
    }
    if navigation_hidden {
        deferred_edges |= EDGE_BOTTOM;
    }
    IosSystemUi {
        status_bar_hidden: status_hidden,
        status_bar_style: match icons {
            1 => STATUS_BAR_STYLE_LIGHT,
            2 => STATUS_BAR_STYLE_DARK,
            _ => STATUS_BAR_STYLE_DEFAULT,
        },
        home_indicator_hidden: navigation_hidden,
        deferred_edges,
    }
}

/// How deep a strip along an edge is where the system takes a swipe when the display says no better (points): the
/// width of the screen-edge recogniser strip UIKit documents for its own edge gestures is about this.
pub const SYSTEM_EDGE_STRIP_POINTS: f32 = 20.0;

/// Approximate system gesture inset zones in points from each screen edge for `SystemGestureInsets`.
///
/// Side edges have no reserved zone because the shell does not use `UINavigationController`
/// edge-back gestures.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct IosGestureZones {
    /// The band along the top edge where a swipe down is Notification Center or Control Center. The app may ask for a
    /// second swipe (`preferredScreenEdgesDeferringSystemGestures`), not take it away.
    pub top_normal: f32,
    /// Bottom edge strip on home-button devices where an upward swipe opens Control Center.
    pub bottom_normal: f32,
    /// The home indicator's band: a swipe up there is the home gesture and the app switcher, the system's whatever the
    /// app asks (an app may defer it to a second swipe and hide the indicator, it cannot have the swipe).
    pub bottom_mandatory: f32,
}

/// Derives [`IosGestureZones`] from [`IosDisplay`] (status bar height or edge strip at top,
/// home indicator or home-button Control Center strip at bottom).
#[must_use]
pub fn gesture_zones(display: &IosDisplay) -> IosGestureZones {
    let top_normal = display
        .status_bar
        .map_or(SYSTEM_EDGE_STRIP_POINTS, |bar| bar.height.max(SYSTEM_EDGE_STRIP_POINTS));
    let bottom_mandatory = display.home_indicator.map_or(0.0, |bar| bar.height);
    let bottom_normal = if display.home_indicator.is_none() && display.fingerprint == IosFingerprint::Front {
        SYSTEM_EDGE_STRIP_POINTS
    } else {
        0.0
    };
    IosGestureZones { top_normal, bottom_normal, bottom_mandatory }
}

#[cfg(test)]
#[path = "ios_display_test.rs"]
mod ios_display_test;
