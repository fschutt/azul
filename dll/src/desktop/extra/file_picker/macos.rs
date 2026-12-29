//! The dialogs of a Mac: `NSOpenPanel`, `NSSavePanel`, `NSColorPanel`, and the alert of `CoreFoundation` for a message.
//!
//! A file dialog is a sheet on the window that asked. The app's own event loop serves it, so the window behind it goes on painting,
//! and it cannot end up behind the app. Without a window (an app that has only an icon in the menu bar) it is a window of its own.
//!
//! AppKit allows panels on the main thread only, so a request from any thread is put into the main queue. Before a function of AppKit
//! that is newer or older than some system is called, the object is asked whether it has it. A Mac that lacks one is answered with
//! [`DialogAnswer::NoDialog`] and the name of what it lacks.

use core::ffi::{c_void, CStr};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
};

use azul_layout::desktop::{
    dialogs::MsgBoxIcon,
    file_picker::{PickOp, PickRequest},
    message_box::{Buttons, Message},
    native_dialog::{self, ColorRequest, DialogAnswer, DialogReply, PendingDialog},
};
use block2::RcBlock;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel},
    sel, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSApplication, NSButton, NSColor, NSColorPanel, NSModalResponse, NSModalResponseOK, NSOpenPanel, NSPanel, NSSavePanel,
    NSView, NSWindow, NSWindowWillCloseNotification,
};
use objc2_foundation::{
    NSArray, NSDefaultRunLoopMode, NSNotification, NSNotificationCenter, NSNotificationName, NSPoint, NSRect, NSRunLoop, NSSize,
    NSString, NSURL,
};

const NOT_MAIN: &str = "The dialog could not open: the app is ending.";

/// Runs `show` on the main thread as soon as the app waits for its next event. While a menu is open the run loop is in another mode,
/// and a sheet that comes up then stays behind the menu, so the work waits until the menu is closed.
fn on_the_main_thread<T: Send + 'static>(
    reply: DialogReply<T>,
    show: impl FnOnce(MainThreadMarker, DialogReply<T>) + Send + 'static,
) {
    dispatch2::DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            reply.give(DialogAnswer::Failed(NOT_MAIN.to_string()));
            return;
        };
        let run_loop = NSRunLoop::mainRunLoop();
        // SAFETY: a constant of Foundation.
        let at_rest = unsafe { NSDefaultRunLoopMode };
        let resting = run_loop.currentMode().is_none_or(|mode| *mode == *at_rest);
        if resting || !run_loop.respondsToSelector(sel!(performInModes:block:)) {
            show(mtm, reply);
            return;
        }
        let once = Cell::new(Some((show, reply)));
        let later = RcBlock::new(move || {
            if let Some((show, reply)) = once.take() {
                show(mtm, reply);
            }
        });
        // SAFETY: the block runs on this thread, the main thread, whose loop it is given to.
        unsafe { run_loop.performInModes_block(&NSArray::from_slice(&[at_rest]), &later) };
    });
}

/// The first of `needed` that `object` does not have, as the sentence for the person.
fn lacks(object: &NSObject, needed: &[Sel]) -> Option<String> {
    needed
        .iter()
        .find(|selector| !object.respondsToSelector(**selector))
        .map(|selector| format!("The file dialog of this Mac has no \u{201c}{selector}\u{201d}."))
}

/// The window that a dialog belongs to: the one that the person works in, or the front one when another app is in front. A menu or a
/// list of ours is none, because it closes with the click that asked for the dialog.
fn window_that_asks(mtm: MainThreadMarker) -> Option<Retained<NSWindow>> {
    let app = NSApplication::sharedApplication(mtm);
    let fits = |window: &Retained<NSWindow>| {
        let class = window.class().name();
        let closes_by_itself = class == c"AzulPopupWindow" || class == c"AzulListPopupWindow";
        window.isVisible() && !window.isMiniaturized() && !closes_by_itself && window.downcast_ref::<NSPanel>().is_none()
    };
    let front = [app.mainWindow(), app.keyWindow()]
        .into_iter()
        .flatten()
        .find(|window| fits(window));
    front.or_else(|| app.orderedWindows().to_vec().into_iter().find(fits))
}

/// Calls `then` when a window closes, until it is dropped.
struct WhenClosed(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl WhenClosed {
    fn new(window: &NSWindow, then: impl Fn() + 'static) -> Self {
        let block = RcBlock::new(move |_: NonNull<NSNotification>| then());
        // SAFETY: AppKit sends this notification on the main thread, where the block was made; without a queue it is called directly.
        let token = unsafe {
            let name: &NSNotificationName = NSWindowWillCloseNotification;
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(name),
                Some(window),
                None,
                &block,
            )
        };
        Self(token)
    }
}

impl Drop for WhenClosed {
    fn drop(&mut self) {
        // SAFETY: the observer that `new` was given, removed once.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.0).as_ref()) };
    }
}

/// Opens the panel for `request`.
pub fn pick(request: PickRequest) -> PendingDialog<Vec<String>> {
    let (reply, pending) = native_dialog::pending();
    on_the_main_thread(reply, move |mtm, reply| show(&request, mtm, reply));
    pending
}

/// The two kinds of panel. An open panel is a save panel with more settings, and only it has several addresses as its answer.
enum Panel {
    Open(Retained<NSOpenPanel>),
    Save(Retained<NSSavePanel>),
}

impl Panel {
    fn new(op: PickOp, mtm: MainThreadMarker) -> Result<Self, String> {
        let class = if op == PickOp::Save { c"NSSavePanel" } else { c"NSOpenPanel" };
        if AnyClass::get(class).is_none() {
            return Err(format!("This Mac has no \u{201c}{}\u{201d}.", class.to_string_lossy()));
        }
        let panel = match op {
            PickOp::Save => Self::Save(NSSavePanel::savePanel(mtm)),
            PickOp::Open | PickOp::OpenMultiple | PickOp::OpenDirectory => {
                let panel = NSOpenPanel::openPanel(mtm);
                let needed = [
                    sel!(setCanChooseFiles:),
                    sel!(setCanChooseDirectories:),
                    sel!(setAllowsMultipleSelection:),
                    sel!(URLs),
                ];
                if let Some(why) = lacks(&panel, &needed) {
                    return Err(why);
                }
                panel.setCanChooseFiles(op != PickOp::OpenDirectory);
                panel.setCanChooseDirectories(op == PickOp::OpenDirectory);
                panel.setAllowsMultipleSelection(op == PickOp::OpenMultiple);
                Self::Open(panel)
            }
        };
        let needed = [
            sel!(setMessage:),
            sel!(setCanCreateDirectories:),
            sel!(setDirectoryURL:),
            sel!(setNameFieldStringValue:),
            sel!(URL),
            sel!(beginSheetModalForWindow:completionHandler:),
            sel!(beginWithCompletionHandler:),
            sel!(cancel:),
        ];
        match lacks(panel.common(), &needed) {
            Some(why) => Err(why),
            None => Ok(panel),
        }
    }

    fn common(&self) -> &NSSavePanel {
        match self {
            Self::Open(panel) => panel,
            Self::Save(panel) => panel,
        }
    }

    fn chosen(&self) -> Vec<Retained<NSURL>> {
        match self {
            Self::Open(panel) => panel.URLs().to_vec(),
            Self::Save(panel) => panel.URL().into_iter().collect(),
        }
    }
}

fn show(request: &PickRequest, mtm: MainThreadMarker, reply: DialogReply<Vec<String>>) {
    let panel = match Panel::new(request.op, mtm) {
        Ok(panel) => Rc::new(panel),
        Err(why) => {
            reply.give(DialogAnswer::NoDialog(why));
            return;
        }
    };
    let common = panel.common();
    // a sheet has no title bar; the message is the line that a person sees there
    common.setMessage(Some(&NSString::from_str(&request.title)));
    common.setCanCreateDirectories(true);
    let start = native_dialog::start_of(request.default_location.as_deref());
    if let Some(folder) = &start.folder {
        let folder = NSString::from_str(&folder.to_string_lossy());
        common.setDirectoryURL(Some(&NSURL::fileURLWithPath_isDirectory(&folder, true)));
    }
    if request.op == PickOp::Save {
        // `invoice.pdf.exe` is shown with its last ending
        if common.respondsToSelector(sel!(setExtensionHidden:)) {
            common.setExtensionHidden(false);
        }
        if let Some(name) = &start.name {
            common.setNameFieldStringValue(&NSString::from_str(name));
        }
    }
    if request.op != PickOp::OpenDirectory {
        let patterns = request
            .filters
            .iter()
            .flat_map(|(_, patterns)| patterns.iter().cloned())
            .collect::<Vec<_>>();
        show_only(common, &native_dialog::endings(&patterns));
    }

    let parent = window_that_asks(mtm);
    // The panel is taken down with its window; that is a cancel.
    let watch = parent.as_ref().map(|window| {
        let panel = Rc::clone(&panel);
        // SAFETY: `cancel:` takes any sender, also none. It runs where the window closes, on the thread of the windows.
        WhenClosed::new(window, move || unsafe { panel.common().cancel(None) })
    });
    let answered = Rc::clone(&panel);
    let open = RefCell::new(Some((reply, watch)));
    let done = RcBlock::new(move |response: NSModalResponse| {
        let Some((reply, watch)) = open.borrow_mut().take() else {
            return;
        };
        drop(watch);
        reply.give(answer(&answered, response));
    });
    if let Some(window) = &parent {
        common.beginSheetModalForWindow_completionHandler(window, &done);
    } else {
        common.beginWithCompletionHandler(&done);
        #[allow(deprecated)] // its successor asks the other app to give way, which it may refuse
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        common.makeKeyAndOrderFront(None);
    }
}

/// Lets the panel offer only files with these endings; none means every file. The panel knows only the last part of an ending: `gz`
/// for `tar.gz`. A Mac that has neither of the two functions for this offers every file.
fn show_only(panel: &NSSavePanel, endings: &[String]) {
    let endings: Vec<Retained<NSString>> = endings
        .iter()
        .map(|ending| NSString::from_str(ending.rsplit('.').next().unwrap_or(ending)))
        .collect();
    if endings.is_empty() {
        return;
    }
    if panel.respondsToSelector(sel!(setAllowsOtherFileTypes:)) {
        panel.setAllowsOtherFileTypes(true);
    }
    if panel.respondsToSelector(sel!(setAllowedFileTypes:)) {
        #[allow(deprecated)] // it takes an ending that no app has registered
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&endings)));
        return;
    }
    let Some(types) = AnyClass::get(c"UTType") else { return };
    if types.class_method(sel!(typeWithFilenameExtension:)).is_none() || !panel.respondsToSelector(sel!(setAllowedContentTypes:))
    {
        return;
    }
    let types: Vec<Retained<AnyObject>> = endings
        .iter()
        .filter_map(|ending| {
            // SAFETY: the class has this method; it takes a string and gives an object or nil.
            unsafe { msg_send![types, typeWithFilenameExtension: &**ending] }
        })
        .collect();
    // fewer types than endings would hide files that the app can read
    if types.len() == endings.len() {
        let types = NSArray::from_retained_slice(&types);
        // SAFETY: the panel has this method, and every object in the array is a `UTType`.
        let () = unsafe { msg_send![panel, setAllowedContentTypes: &*types] };
    }
}

fn answer(panel: &Panel, response: NSModalResponse) -> DialogAnswer<Vec<String>> {
    if response != NSModalResponseOK {
        return DialogAnswer::Cancelled;
    }
    let paths: Option<Vec<String>> = panel.chosen().iter().map(|url| url.path().map(|p| p.to_string())).collect();
    match paths {
        Some(paths) if !paths.is_empty() => DialogAnswer::Chosen(paths),
        _ => DialogAnswer::Failed("The dialog gave a place that is no file on this computer.".to_string()),
    }
}

/// Opens the colour panel, with the buttons that it lacks: OK and Cancel. Closing it is a cancel.
pub fn color(request: ColorRequest) -> PendingDialog<[u8; 3]> {
    let (reply, pending) = native_dialog::pending();
    on_the_main_thread(reply, move |mtm, reply| show_colors(&request, mtm, reply));
    pending
}

define_class!(
    /// What the two buttons under the colours do. The value is whether OK was pressed.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulColorButtons"]
    #[ivars = Cell<bool>]
    struct ColorButtons;

    impl ColorButtons {
        #[unsafe(method(azulTakeColor:))]
        fn take_color(&self, _sender: Option<&AnyObject>) {
            self.ivars().set(true);
            NSColorPanel::sharedColorPanel(self.mtm()).close();
        }

        #[unsafe(method(azulLeaveColor:))]
        fn leave_color(&self, _sender: Option<&AnyObject>) {
            NSColorPanel::sharedColorPanel(self.mtm()).close();
        }
    }
);

impl ColorButtons {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(Cell::new(false));
        // SAFETY: the plain initialiser of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    /// The row with both buttons.
    fn row(&self, mtm: MainThreadMarker) -> Retained<NSView> {
        let size = |width: f64| NSSize::new(width, 32.0);
        let row = NSView::initWithFrame(mtm.alloc(), NSRect::new(NSPoint::new(0.0, 0.0), size(200.0)));
        let buttons = [
            ("Cancel", sel!(azulLeaveColor:), "\u{1b}", 8.0),
            ("OK", sel!(azulTakeColor:), "\r", 104.0),
        ];
        for (title, action, key, left) in buttons {
            // SAFETY: this object has both methods, and it lives as long as the panel shows the row (`Colors`).
            let button =
                unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(self), Some(action), mtm) };
            button.setKeyEquivalent(&NSString::from_str(key));
            button.setFrame(NSRect::new(NSPoint::new(left, 0.0), size(88.0)));
            row.addSubview(&button);
        }
        row
    }
}

/// An open colour dialog.
struct Colors {
    reply: DialogReply<[u8; 3]>,
    buttons: Retained<ColorButtons>,
    _watch: WhenClosed,
}

fn show_colors(request: &ColorRequest, mtm: MainThreadMarker, reply: DialogReply<[u8; 3]>) {
    // the system has one colour panel for the whole app
    let panel = NSColorPanel::sharedColorPanel(mtm);
    if panel.isVisible() {
        panel.makeKeyAndOrderFront(None);
        reply.give(DialogAnswer::Failed("A colour dialog is open already.".to_string()));
        return;
    }
    let [r, g, b] = request.start.map(|c| f64::from(c) / 255.0);
    panel.setShowsAlpha(false);
    panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
    panel.setTitle(&NSString::from_str(&request.title));
    let buttons = ColorButtons::new(mtm);
    panel.setAccessoryView(Some(&buttons.row(mtm)));

    let open: Rc<RefCell<Option<Colors>>> = Rc::default();
    let (closed, shown) = (Rc::clone(&open), panel.clone());
    let watch = WhenClosed::new(&panel, move || {
        let Some(Colors { reply, buttons, _watch }) = closed.borrow_mut().take() else {
            return;
        };
        shown.setAccessoryView(None);
        if !buttons.ivars().get() {
            reply.give(DialogAnswer::Cancelled);
            return;
        }
        // SAFETY: the panel is a live object of the main thread, where AppKit sends this notification.
        let color = unsafe { crate::desktop::eyedropper::macos::srgb_components(&shown.color()) };
        reply.give(color.map_or_else(
            || DialogAnswer::Failed("This colour cannot be written as red, green and blue.".to_string()),
            |c| DialogAnswer::Chosen([c.r, c.g, c.b]),
        ));
    });
    *open.borrow_mut() = Some(Colors {
        reply,
        buttons,
        _watch: watch,
    });
    panel.makeKeyAndOrderFront(None);
}

type Ref = *const c_void;
const UTF8: u32 = 0x0800_0100;

/// The functions of `CoreFoundation` for a message, looked up when one is shown.
struct Alerts {
    make_string: unsafe extern "C" fn(Ref, *const u8, isize, u32, u8) -> Ref,
    release: unsafe extern "C" fn(Ref),
    show: ShowAlert,
}

/// Time limit, flags, icon, sound, translations, title, text, three buttons, and where the pressed one goes.
type ShowAlert = unsafe extern "C" fn(f64, usize, Ref, Ref, Ref, Ref, Ref, Ref, Ref, Ref, *mut usize) -> i32;

impl Alerts {
    fn load() -> Result<Self, String> {
        let path = c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
        // SAFETY: a path that ends with a zero. The library belongs to the system and is never unloaded.
        let library = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) };
        if library.is_null() {
            return Err("This Mac has no \u{201c}CoreFoundation\u{201d}.".to_string());
        }
        let find = |name: &CStr| {
            // SAFETY: a library that was opened above and a name that ends with a zero.
            let found = unsafe { libc::dlsym(library, name.as_ptr()) };
            NonNull::new(found).ok_or_else(|| format!("This Mac has no \u{201c}{}\u{201d}.", name.to_string_lossy()))
        };
        // SAFETY: each type is the one that Apple's header gives the function of this name.
        unsafe {
            Ok(Self {
                make_string: core::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(Ref, *const u8, isize, u32, u8) -> Ref>(
                    find(c"CFStringCreateWithBytes")?,
                ),
                release: core::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(Ref)>(find(c"CFRelease")?),
                show: core::mem::transmute::<NonNull<c_void>, ShowAlert>(find(c"CFUserNotificationDisplayAlert")?),
            })
        }
    }

    /// Null for no text, which the alert takes as "leave it out".
    fn string(&self, text: Option<&str>) -> Ref {
        text.map_or(core::ptr::null(), |text| {
            // SAFETY: the pointer and the length are those of `text`, which the call copies.
            unsafe { (self.make_string)(core::ptr::null(), text.as_ptr(), text.len().cast_signed(), UTF8, 0) }
        })
    }
}

/// Shows a message in front of every window, and waits. It works on any thread and also while the app ends after a panic: another
/// process of the system draws the box.
pub fn message(message: Message<'_>) -> DialogAnswer<()> {
    let alerts = match Alerts::load() {
        Ok(alerts) => alerts,
        Err(why) => return DialogAnswer::NoDialog(why),
    };
    let level = match message.icon {
        MsgBoxIcon::Error => 0,
        MsgBoxIcon::Info | MsgBoxIcon::Question => 1,
        MsgBoxIcon::Warning => 2,
    };
    let (agree, refuse) = match message.buttons {
        Buttons::Ok => ("OK", None),
        Buttons::OkCancel => ("OK", Some("Cancel")),
        Buttons::YesNo => ("Yes", Some("No")),
    };
    let texts = [Some(message.title), Some(message.text), Some(agree), refuse].map(|text| alerts.string(text));
    let [title, text, agree, refuse] = texts;
    let mut pressed = 0_usize;
    let null: Ref = core::ptr::null();
    // SAFETY: every string is null or lives until it is released below; `pressed` is written before the call returns.
    let failed = unsafe {
        (alerts.show)(
            0.0,
            level,
            null,
            null,
            null,
            title,
            text,
            agree,
            refuse,
            null,
            &raw mut pressed,
        )
    };
    for text in texts.into_iter().filter(|text| !text.is_null()) {
        // SAFETY: made by `CFStringCreateWithBytes`, and released once.
        unsafe { (alerts.release)(text) };
    }
    if failed != 0 {
        return DialogAnswer::NoDialog(format!("The system could not show a message (code {failed})."));
    }
    // the two lowest bits name the button; 0 is the one that agrees
    if pressed & 3 == 0 {
        DialogAnswer::Chosen(())
    } else {
        DialogAnswer::Cancelled
    }
}
