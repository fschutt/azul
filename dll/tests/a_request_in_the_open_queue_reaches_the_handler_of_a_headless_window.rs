//! What the system asks the app to open reaches the app's open handler in a headless window.
//!
//! `simulate_open` of the e2e scripting (and a phone's shell) puts the request into the App's open
//! queue; the app's handler (`CallbackInfo::set_open_handler`, installed in the create callback)
//! runs when a loop turn pumps the queue. The headless shell's turn did not: only the phone shells'
//! loops called `extra::open_files::pump`, so under `AZ_BACKEND=headless` a request waited in the
//! queue for ever and no scenario of an app that opens links or files could reach its handler.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex, PoisonError},
};

use azul::desktop::{
    process_app,
    shell2::{common::event::{PlatformWindow, SharedUndoManager}, headless::HeadlessWindow},
};
use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, Update},
    dom::Dom,
    icon::{IconProviderHandle, SharedIconProvider},
    open_files::{OpenAction, OpenRequest, OpenedItem, OpenedItemVec},
    refany::RefAny,
    resources::AppConfig,
};
use azul_layout::{
    callbacks::{Callback, CallbackInfo},
    managers::app_services::AppServices,
    window_state::WindowCreateOptions,
};
use rust_fontconfig::FcFontCache;

/// What the handler was told, the text of every item in the order it came.
#[derive(Clone, Default)]
struct Opened(Arc<Mutex<Vec<String>>>);

impl Opened {
    fn items(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

extern "C" fn on_open(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request() else {
        return Update::DoNothing;
    };
    if let Some(opened) = data.downcast_ref::<Opened>() {
        let mut items = opened.0.lock().unwrap_or_else(PoisonError::into_inner);
        for item in request.items.as_ref() {
            items.push(item.text.as_str().to_string());
        }
    }
    Update::DoNothing
}

/// The window is up: the app installs its open handler, once.
extern "C" fn on_created(data: RefAny, info: CallbackInfo) -> Update {
    info.set_open_handler(data.clone(), Callback::from_ptr(on_open));
    Update::DoNothing
}

extern "C" fn layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
}

/// A window of the app whose services are `services`: it joins them when it is built, as every
/// window the app's loop builds does.
fn make_window(opened: &Opened, services: &AppServices) -> HeadlessWindow {
    let mut options = WindowCreateOptions::default();
    let cb: extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom = layout;
    options.window_state.layout_callback = LayoutCallback::create(cb);
    options.create_callback = Some(Callback::from_ptr(on_created)).into();
    HeadlessWindow::new(
        options,
        Arc::new(RefCell::new(RefAny::new(opened.clone()))),
        SharedUndoManager::with_services(services.clone()),
        AppConfig::default(),
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("HeadlessWindow construction must succeed")
}

#[test]
fn a_request_in_the_open_queue_reaches_the_handler_of_a_headless_window() {
    let services = AppServices::new();
    // the App of this process: what the loops' collectors reach
    process_app::register(&services);
    let opened = Opened::default();
    let mut window = make_window(&opened, &services);
    window.regenerate_layout().expect("first layout");
    window.invoke_create_callback();

    let request = OpenRequest {
        action: OpenAction::View,
        items: OpenedItemVec::from_vec(vec![
            OpenedItem::url("mailto:ada@example.org".into()),
            OpenedItem::text("a line somebody shared".into()),
        ]),
        launched_app: false,
        skipped: 0,
    };
    assert!(services.open.push(request), "the queue takes the request");
    assert_eq!(services.open.held(), 1, "it waits for a turn of the loop");
    assert!(opened.items().is_empty(), "nothing runs before the turn");

    window.pump_once(true);
    assert_eq!(
        opened.items(),
        vec!["mailto:ada@example.org", "a line somebody shared"],
        "the turn runs the handler with the request"
    );
    assert_eq!(services.open.held(), 0);

    // once: the turns that follow bring nothing again
    window.pump_once(true);
    assert_eq!(opened.items().len(), 2);
}
