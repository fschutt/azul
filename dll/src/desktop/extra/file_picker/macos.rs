//! The file and colour dialogs of a Mac: `NSOpenPanel`, `NSSavePanel` and `NSColorPanel`.
//!
//! AppKit allows them on the main thread only, so a request from any thread is put into the main queue. `beginWithCompletionHandler:`
//! returns at once; the app's own event loop serves the panel, and the window behind it goes on painting.

use std::{cell::RefCell, ptr::NonNull, rc::Rc};

use azul_layout::desktop::{
    file_picker::{PickOp, PickRequest},
    native_dialog::{self, ColorRequest, DialogAnswer, DialogReply, PendingDialog},
};
use block2::RcBlock;
use objc2::{
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
    MainThreadMarker,
};
use objc2_app_kit::{NSColor, NSColorPanel, NSModalResponse, NSOpenPanel, NSSavePanel, NSWindowWillCloseNotification};
use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSString, NSURL};

const NOT_MAIN: &str = "The dialog could not open: the app is ending.";

/// Opens the panel for `request`.
pub fn pick(request: PickRequest) -> PendingDialog<Vec<String>> {
    let (reply, pending) = native_dialog::pending();
    dispatch2::DispatchQueue::main().exec_async(move || show(&request, reply));
    pending
}

/// The two kinds of panel. An open panel is a save panel with more settings, and only it has several addresses as its answer.
enum Panel {
    Open(Retained<NSOpenPanel>),
    Save(Retained<NSSavePanel>),
}

impl Panel {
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

fn show(request: &PickRequest, reply: DialogReply<Vec<String>>) {
    let Some(mtm) = MainThreadMarker::new() else {
        reply.give(DialogAnswer::Failed(NOT_MAIN.to_string()));
        return;
    };
    let open = |files: bool, several: bool| {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseFiles(files);
        panel.setCanChooseDirectories(!files);
        panel.setAllowsMultipleSelection(several);
        Panel::Open(panel)
    };
    let panel = match request.op {
        PickOp::Open => open(true, false),
        PickOp::OpenMultiple => open(true, true),
        PickOp::OpenDirectory => open(false, false),
        PickOp::Save => Panel::Save(NSSavePanel::savePanel(mtm)),
    };
    let common = panel.common();
    // newer systems draw no title bar on a panel; the message is the line that a person sees there
    common.setMessage(Some(&NSString::from_str(&request.title)));
    common.setCanCreateDirectories(true);
    let start = native_dialog::start_of(request.default_location.as_deref());
    if let Some(folder) = &start.folder {
        let folder = NSString::from_str(&folder.to_string_lossy());
        common.setDirectoryURL(Some(&NSURL::fileURLWithPath_isDirectory(&folder, true)));
    }
    if let (PickOp::Save, Some(name)) = (request.op, &start.name) {
        common.setNameFieldStringValue(&NSString::from_str(name));
    }
    let patterns = request.filters.iter().flat_map(|(_, patterns)| patterns.iter().cloned()).collect::<Vec<_>>();
    // AppKit knows only the last part of an ending: `gz` for `tar.gz`
    let endings: Vec<Retained<NSString>> = native_dialog::endings(&patterns)
        .iter()
        .map(|ending| NSString::from_str(ending.rsplit('.').next().unwrap_or(ending)))
        .collect();
    if !endings.is_empty() && request.op != PickOp::OpenDirectory {
        // the newer call wants `UTType`s, which do not exist for an ending that no app has registered
        #[allow(deprecated)]
        common.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&endings)));
        common.setAllowsOtherFileTypes(true);
    }
    let panel = Rc::new(panel);
    let answered = Rc::clone(&panel);
    let reply = RefCell::new(Some(reply));
    let done = RcBlock::new(move |response: NSModalResponse| {
        let Some(reply) = reply.borrow_mut().take() else { return };
        reply.give(answer(&answered, response));
    });
    panel.common().beginWithCompletionHandler(&done);
}

fn answer(panel: &Panel, response: NSModalResponse) -> DialogAnswer<Vec<String>> {
    if response != objc2_app_kit::NSModalResponseOK {
        return DialogAnswer::Cancelled;
    }
    let paths: Option<Vec<String>> = panel.chosen().iter().map(|url| url.path().map(|p| p.to_string())).collect();
    match paths {
        Some(paths) if !paths.is_empty() => DialogAnswer::Chosen(paths),
        _ => DialogAnswer::Failed("The dialog gave a place that is no file on this computer.".to_string()),
    }
}

/// Opens the colour panel. It has no OK button: closing it is the answer. The colour it started with counts as a cancel.
pub fn color(request: ColorRequest) -> PendingDialog<[u8; 3]> {
    let (reply, pending) = native_dialog::pending();
    dispatch2::DispatchQueue::main().exec_async(move || show_colors(&request, reply));
    pending
}

fn show_colors(request: &ColorRequest, reply: DialogReply<[u8; 3]>) {
    let Some(mtm) = MainThreadMarker::new() else {
        reply.give(DialogAnswer::Failed(NOT_MAIN.to_string()));
        return;
    };
    let panel = NSColorPanel::sharedColorPanel(mtm);
    let [r, g, b] = request.start.map(|c| f64::from(c) / 255.0);
    panel.setShowsAlpha(false);
    panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
    panel.setTitle(&NSString::from_str(&request.title));

    let start = request.start;
    let shown = panel.clone();
    let reply = RefCell::new(Some(reply));
    let observer: Rc<RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>> = Rc::default();
    let own = Rc::clone(&observer);
    let closed = RcBlock::new(move |_: NonNull<NSNotification>| {
        if let Some(own) = own.borrow_mut().take() {
            // SAFETY: the observer that this very block was registered with, on the main thread; it is removed once.
            unsafe { NSNotificationCenter::defaultCenter().removeObserver((*own).as_ref()) };
        }
        let Some(reply) = reply.borrow_mut().take() else { return };
        // SAFETY: the panel is a live object of the main thread, where AppKit sends this notification.
        let color = unsafe { crate::desktop::eyedropper::macos::srgb_components(&shown.color()) };
        reply.give(match color.map(|c| [c.r, c.g, c.b]) {
            Some(color) if color != start => DialogAnswer::Chosen(color),
            Some(_) => DialogAnswer::Cancelled,
            None => DialogAnswer::Failed("This colour cannot be written as red, green and blue.".to_string()),
        });
    });
    // SAFETY: the block runs on the thread that closes the panel, which is the main thread; without a queue it is called directly.
    let token = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowWillCloseNotification),
            Some(&panel),
            None,
            &closed,
        )
    };
    *observer.borrow_mut() = Some(token);
    panel.makeKeyAndOrderFront(None);
}
