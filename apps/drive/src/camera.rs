//! The camera on a page: it reads from the screen of another computer what the person would have to copy by hand otherwise.
//!
//! Two pages have it. When a new computer comes into an account, the old one reads its code: a row of squares ([`crate::code_squares`]), in any
//! order. Afterwards the new one reads the one square with the line `azlin://…` from the screen of the old one. What was read goes into the field
//! that is on the page anyway, and from there on it is the same as a text that somebody has pasted.
//!
//! Without a camera, and when the person or a rule of her company says no to it, the page is the one with the field alone.
//!
//! What a square says stands in no log: [`Camera`] and [`Saw`] print without it.

use std::time::{Duration as StdDuration, Instant};

use azcloud_kit::devices::AzlinText;
use azlin_enroll::squares::{cut, NoSquare, Reader as Squares, Taken, What};
use azlin_qr_read::frame::{Luma, Reader, Scan};
use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    camera::CameraConfig,
    misc::{Capability, PermissionState},
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    video::VideoFrame,
    widgets::CameraWidget,
};
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    account_devices::{self, DeviceEvent},
    add_flow,
    storage_page::StorageEvent,
    ui_add_drive::everywhere,
    with_state, DriveState, Popup,
};

pub(crate) const BUTTON: AzString = AzString::from_const_str("__azdrive_camera");
pub(crate) const PICTURE: AzString = AzString::from_const_str("__azdrive_camera_picture");

/// How often the page looks whether the camera was refused, ms.
const LOOK_EVERY_MS: u64 = 500;

/// A camera that has given no picture for so long gives none. The person can press the button again.
const NO_PICTURE: StdDuration = StdDuration::from_secs(10);

/// The side of the picture on the page, px.
const SIDE_PX: usize = 300;

/// What a page waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum For {
    /// The code of a new computer, with all its squares.
    NewComputer,
    /// The line with the account, from the screen of the computer that is in it.
    Line,
}

/// Whether a page shows what the camera sees.
#[derive(Debug, Default)]
pub(crate) enum Lens {
    /// The page has a button for it.
    #[default]
    Off,
    On(Box<Camera>),
    /// Somebody has refused it. The page has no button for it any more, and says nothing about it.
    Refused,
}

/// What the page says below the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Says {
    /// Where to point the camera. Nothing was read yet.
    PointIt,
    /// "11 of 18".
    Squares { have: usize, of: usize },
    /// The other computer has a newer version, whose squares this one does not know.
    Newer,
}

/// What a frame has brought.
#[derive(PartialEq, Eq)]
pub(crate) enum Saw {
    Nothing,
    /// The page says something else now.
    More,
    /// All that the page waits for.
    Text(String),
}

impl std::fmt::Debug for Saw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Saw::Nothing => "Nothing",
            Saw::More => "More",
            Saw::Text(_) => "Text",
        })
    }
}

/// The camera of a page.
pub(crate) struct Camera {
    waits_for: For,
    squares: Squares,
    says: Says,
    /// The clock of `scan` begins here. It never goes back, or no frame would be read until it is where it was.
    opened: Instant,
    /// It has had no picture since then. The time in which the system asks the person does not count.
    began: Instant,
    /// A picture has come.
    works: bool,
    scan: Scan,
    reader: Reader,
}

impl std::fmt::Debug for Camera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Camera").field("waits_for", &self.waits_for).field("says", &self.says).finish_non_exhaustive()
    }
}

impl Lens {
    /// The button was pressed.
    pub(crate) fn turn(&mut self, waits_for: For) {
        *self = match self {
            Lens::Off => Lens::On(Box::new(Camera::new(waits_for))),
            Lens::On(_) => Lens::Off,
            Lens::Refused => Lens::Refused,
        };
    }

    /// The page does not need it any more.
    pub(crate) fn close(&mut self) {
        if let Lens::On(_) = self {
            *self = Lens::Off;
        }
    }

    /// The words of its button. `None`: the page has none.
    pub(crate) const fn button(&self) -> Option<&'static str> {
        match self {
            Lens::Off => Some("azdrive-camera-use"),
            Lens::On(_) => Some("azdrive-camera-stop"),
            Lens::Refused => None,
        }
    }

    /// Looks whether it goes on. The answer: whether the page looks another way now.
    fn looks_after(&mut self, state: PermissionState, now: Instant) -> bool {
        let Lens::On(camera) = self else {
            return false;
        };
        match state {
            PermissionState::Denied | PermissionState::Restricted => *self = Lens::Refused,
            // The question of the system stands on the screen.
            PermissionState::Requested => {
                camera.began = now;
                return false;
            }
            // A system that asks nobody about a camera stays at the first of these.
            PermissionState::NotDetermined | PermissionState::Granted(_) | PermissionState::EphemeralGranted(_) => {
                if camera.works || now.saturating_duration_since(camera.began) < NO_PICTURE {
                    return false;
                }
                *self = Lens::Off;
            }
        }
        true
    }
}

impl Camera {
    pub(crate) fn new(waits_for: For) -> Camera {
        let now = Instant::now();
        Camera {
            waits_for,
            squares: Squares::new(What::Device),
            says: Says::PointIt,
            opened: now,
            began: now,
            works: false,
            scan: Scan::default(),
            reader: Reader::default(),
        }
    }

    pub(crate) const fn says(&self) -> Says {
        self.says
    }

    /// The time on the clock of `scan`, ms.
    fn clock(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.opened).as_millis()).unwrap_or(u64::MAX)
    }

    /// Takes a frame. A few times in a second one of them is read, on a thread of its own, and a later frame brings what stood in it.
    fn frame(&mut self, frame: &VideoFrame) -> Saw {
        self.works = true;
        let texts = self.reader.take();
        let now = self.clock(Instant::now());
        if !self.reader.is_busy() && self.scan.looks_at(now) {
            if let Some(picture) = Luma::of_video(frame) {
                self.reader.start(picture);
            }
        }
        texts.map_or(Saw::Nothing, |texts| self.reads(&texts))
    }

    /// Takes the texts of the squares in one picture. The camera sees others too, for example the one on a parcel: they change nothing.
    pub(crate) fn reads(&mut self, texts: &[String]) -> Saw {
        let before = self.says;
        for text in texts {
            let all = match self.waits_for {
                For::NewComputer => self.square(text),
                For::Line => is_line(text).then(|| text.trim().to_string()),
            };
            if let Some(all) = all {
                return Saw::Text(all);
            }
        }
        if self.says == before {
            Saw::Nothing
        } else {
            Saw::More
        }
    }

    /// Takes one square of the code. The answer: the whole code as the text that a person would copy, when this was the last one.
    fn square(&mut self, text: &str) -> Option<String> {
        match self.squares.take(text) {
            Ok(Taken::All(bytes)) => return cut(What::Device, &bytes).ok().map(|lines| lines.join("\n")),
            Ok(Taken::More { have, of }) => self.says = Says::Squares { have, of },
            Err(NoSquare::Newer) => self.says = Says::Newer,
            // The reading begins again.
            Err(NoSquare::ReadWrongly) => self.says = Says::PointIt,
            Err(NoSquare::SomethingElse | NoSquare::Damaged) => {}
        }
        None
    }
}

/// Whether a text is the address of an account, as the computer in it shows it.
fn is_line(text: &str) -> bool {
    matches!(AzlinText::read(text.trim()), Ok(AzlinText::Account(_)))
}

// ==== On the page ====

fn words(says: Says) -> String {
    match says {
        Says::PointIt => t("azdrive-camera-point"),
        Says::Squares { have, of } => t_args("azdrive-camera-squares", &[("have", Arg::from(have.to_string())), ("of", Arg::from(of.to_string()))]),
        Says::Newer => t("azdrive-camera-newer"),
    }
}

/// What the camera sees, and the words below it. `None` while it is off.
pub(crate) fn picture(lens: &Lens, app: &RefAny) -> Option<Dom> {
    let Lens::On(camera) = lens else {
        return None;
    };
    // Every camera has this size, and a square that fills two thirds of its height has points of three pixels in it.
    let config = CameraConfig { width: 1280, height: 720, fps: 15, ..CameraConfig::default() };
    let seen = CameraWidget::create(config).with_on_frame(app.clone(), on_frame).dom().with_css("width: 100%; height: 100%; object-fit: cover;");
    let frame = Dom::create_div()
        .with_css(format!("width: {SIDE_PX}px; height: {SIDE_PX}px; border-radius: 8px; overflow: hidden; background: #000000; flex-shrink: 0;"))
        .with_child(seen);
    Some(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; align-items: center; margin-top: 8px;")
            .with_child(frame)
            .with_child(Dom::create_span_with_text(AzString::from(words(camera.says()))).with_css("margin-top: 6px;"))
            .with_id(PICTURE)
            // It stands where something else stood a moment ago. With a key of its own it is a new part of the page, so `on_picture` is called.
            .with_key(PICTURE)
            .with_callback(EventFilter::Component(ComponentEventFilter::AfterMount), app.clone(), on_picture),
    )
}

/// The camera of the page that is open.
fn lens_of(s: &mut DriveState) -> Option<&mut Lens> {
    match s.popup.as_mut()? {
        Popup::Devices(d) => Some(&mut d.lens),
        Popup::AddDrive(d) => Some(&mut d.storage.lens),
        _ => None,
    }
}

/// The picture is on the page: from now on the page looks whether the camera is refused. The timer ends with the picture.
extern "C" fn on_picture(data: RefAny, mut info: CallbackInfo) -> Update {
    let get_time = info.get_system_time_fn();
    let every = Duration::System(SystemTimeDiff::from_millis(LOOK_EVERY_MS));
    info.add_timer(TimerId::unique(), Timer::create(data, on_look, get_time).with_interval(every));
    Update::DoNothing
}

extern "C" fn on_look(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let state = info.callback_info.get_permission_status(Capability::Camera);
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    match lens_of(&mut s) {
        Some(lens @ Lens::On(_)) => {
            if lens.looks_after(state, Instant::now()) {
                TimerCallbackReturn::terminate_and_refresh_dom()
            } else {
                TimerCallbackReturn::continue_unchanged()
            }
        }
        Some(Lens::Off | Lens::Refused) | None => TimerCallbackReturn::terminate_unchanged(),
    }
}

extern "C" fn on_frame(mut data: RefAny, mut info: CallbackInfo, frame: VideoFrame) -> Update {
    let saw = {
        let Some(mut s) = data.downcast_mut::<DriveState>() else {
            return Update::DoNothing;
        };
        match lens_of(&mut s) {
            Some(Lens::On(camera)) => camera.frame(&frame),
            Some(Lens::Off | Lens::Refused) | None => return Update::DoNothing,
        }
    };
    match saw {
        Saw::Nothing => Update::DoNothing,
        Saw::More => Update::RefreshDom,
        Saw::Text(text) => everywhere(with_state(&mut data, &mut info, |info, app, s| puts_in(info, app, s, &text))),
    }
}

/// Puts what the camera has read into the field of its page and presses the button below it. Nobody is let in by that: the next page of the one shows
/// the six words, and the other asks the servers for an account that has let this computer in already.
fn puts_in(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, text: &str) {
    if let Some(lens) = lens_of(s) {
        lens.close();
    }
    match s.popup.as_ref() {
        Some(Popup::Devices(_)) => {
            account_devices::press(info, app, s, DeviceEvent::Typed(text.to_string()));
            account_devices::press(info, app, s, DeviceEvent::Compare);
        }
        Some(Popup::AddDrive(_)) => {
            add_flow::storage(info, app, s, StorageEvent::Line(text.to_string()));
            add_flow::storage(info, app, s, StorageEvent::Continue);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "camera_test.rs"]
mod camera_test;
