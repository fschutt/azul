//! Shell integration layer for `<webview>`: the [`WebViewBackend`] trait and [`pump`]/[`sync`].
//!
//! `azul_layout::managers::webview` owns logical view state, placements, and events;
//! platform backends (`HeadlessWebViews`, `WKWebView` on Apple, WPE `WebKit` on Linux,
//! `WebView2` on Windows, `android.webkit.WebView` via JNI) execute queued ops and emit
//! reports. Native backends draw over the window clipped to visible bounds; composited Linux
//! views stream frames back via `poll_frames` and receive input through `WebViewInput`.
//!
//! Navigation requests wait for app callbacks (`prevent_default` blocks navigation; `file://`
//! is blocked). If backend creation fails, `WebViewManager::set_absent` fails pending views
//! and triggers a DOM rebuild showing the error. OAuth flows use `AuthSession` instead.

use alloc::{string::String, vec::Vec};

use azul_core::{
    callbacks::{RelayoutReason, Update},
    events::ProcessEventResult,
    resources::ImageRef,
    webview::WebViewConfig,
};
use azul_css::AzString;
use azul_layout::managers::webview::{
    WebViewId, WebViewInput, WebViewOp, WebViewPlacement, WebViewRecorder, WebViewReport,
    WebViewTransform,
};

use super::event::PlatformWindow;

/// How many op/report rounds one pump runs: a callback's command makes ops
/// that make reports; the cap keeps a callback that navigates on every
/// report from hanging the loop.
const MAX_ROUNDS: usize = 64;

/// One platform's native web views. Every method is for one view, named by
/// the engine's [`WebViewId`]; an id the backend does not know is ignored.
pub trait WebViewBackend {
    /// Creates hidden view `id` using `config`'s isolated storage (no script bridge or `file://`
    /// access) and starts loading `src` if non-empty. Top-level navigations must emit
    /// `NavigationRequested` and await [`Self::decide_navigation`]; `Err(reason)` marks web
    /// views unavailable for this window.
    fn create(&mut self, id: WebViewId, config: WebViewConfig, src: &str) -> Result<(), String>;
    /// Move, resize, clip, show or hide view `id` (window logical px).
    fn place(&mut self, id: WebViewId, placement: &WebViewPlacement);
    /// Updates the CSS transform mapping for view `id` (`size` and scale/rotation relative to
    /// its placement); default implementation is a no-op.
    fn transform(&mut self, id: WebViewId, transform: &WebViewTransform) {
        let _ = (id, transform);
    }
    /// Input aimed at view `id`'s page - only for a backend whose window
    /// composites its pages (`WebViewPlatform::Composited`); a native view
    /// takes its input itself.
    fn input(&mut self, id: WebViewId, input: &WebViewInput) {
        let _ = (id, input);
    }
    /// Load `url` in view `id`.
    fn navigate(&mut self, id: WebViewId, url: &str);
    /// Load view `id`'s page again.
    fn reload(&mut self, id: WebViewId);
    /// One entry back in view `id`'s history.
    fn go_back(&mut self, id: WebViewId);
    /// The app's answer to the `NavigationRequested` report with handle
    /// `request`. Every request is answered exactly once.
    fn decide_navigation(&mut self, id: WebViewId, request: u64, allow: bool);
    /// Destroy view `id`.
    fn destroy(&mut self, id: WebViewId);
    /// What the views reported since the last call, oldest first.
    fn poll_reports(&mut self) -> Vec<WebViewReport>;
    /// The newest frame of each composited view since the last call, for
    /// the window to draw (`LayoutWindow::set_webview_frame`). A native
    /// view draws itself: none.
    fn poll_frames(&mut self) -> Vec<(WebViewId, ImageRef)> {
        Vec::new()
    }

    /// Apply one engine op. `Err` only from [`Self::create`].
    fn apply(&mut self, op: &WebViewOp) -> Result<(), String> {
        match op {
            WebViewOp::Create { id, config, src } => return self.create(*id, *config, src.as_str()),
            WebViewOp::Navigate { id, url } => self.navigate(*id, url.as_str()),
            WebViewOp::Reload { id } => self.reload(*id),
            WebViewOp::GoBack { id } => self.go_back(*id),
            WebViewOp::Place { id, placement } => self.place(*id, placement),
            WebViewOp::Transform { id, transform } => self.transform(*id, transform),
            WebViewOp::Input { id, input } => self.input(*id, input),
            WebViewOp::Destroy { id } => self.destroy(*id),
        }
        Ok(())
    }
}

/// The headless backend: no browser, the shared recorder
/// (`WebViewRecorder` - the in-crate E2E runner drives the same one), so
/// `AZ_BACKEND=headless` and the runner mean the same thing by a scenario.
#[derive(Debug, Default)]
pub struct HeadlessWebViews {
    recorder: WebViewRecorder,
}

impl HeadlessWebViews {
    /// What the backend was told: its views, their placements and history.
    #[must_use]
    pub const fn recorder(&self) -> &WebViewRecorder {
        &self.recorder
    }
}

impl WebViewBackend for HeadlessWebViews {
    fn create(&mut self, id: WebViewId, config: WebViewConfig, src: &str) -> Result<(), String> {
        self.recorder.apply(&WebViewOp::Create {
            id,
            config,
            src: AzString::from(src),
        });
        Ok(())
    }
    fn place(&mut self, id: WebViewId, placement: &WebViewPlacement) {
        self.recorder.apply(&WebViewOp::Place {
            id,
            placement: *placement,
        });
    }
    fn transform(&mut self, id: WebViewId, transform: &WebViewTransform) {
        self.recorder.apply(&WebViewOp::Transform {
            id,
            transform: *transform,
        });
    }
    fn input(&mut self, id: WebViewId, input: &WebViewInput) {
        self.recorder.apply(&WebViewOp::Input {
            id,
            input: *input,
        });
    }
    fn navigate(&mut self, id: WebViewId, url: &str) {
        self.recorder.apply(&WebViewOp::Navigate {
            id,
            url: AzString::from(url),
        });
    }
    fn reload(&mut self, id: WebViewId) {
        self.recorder.apply(&WebViewOp::Reload { id });
    }
    fn go_back(&mut self, id: WebViewId) {
        self.recorder.apply(&WebViewOp::GoBack { id });
    }
    fn decide_navigation(&mut self, id: WebViewId, request: u64, allow: bool) {
        self.recorder.decide(id, request, allow);
    }
    fn destroy(&mut self, id: WebViewId) {
        self.recorder.apply(&WebViewOp::Destroy { id });
    }
    fn poll_reports(&mut self) -> Vec<WebViewReport> {
        self.recorder.take_reports()
    }
    fn apply(&mut self, op: &WebViewOp) -> Result<(), String> {
        self.recorder.apply(op);
        Ok(())
    }
}

/// Syncs frame placements and applies queued [`WebViewOp`]s without running callbacks.
///
/// Returns `true` if backend initialization failed and triggered an error DOM rebuild.
pub fn sync<W: PlatformWindow + ?Sized>(window: &mut W) -> bool {
    let ops = match window.get_layout_window_mut() {
        Some(lw) => {
            if lw.webviews.views().is_empty() && !lw.webviews.has_pending_work() {
                return false;
            }
            lw.sync_webview_placements();
            lw.webviews.take_ops()
        }
        None => return false,
    };
    if ops.is_empty() {
        return false;
    }
    let failure = match window.webview_backend() {
        Some(backend) => ops.iter().find_map(|op| backend.apply(op).err()),
        None => Some(String::from("this window's shell has no web view backend")),
    };
    let Some(reason) = failure else {
        return false;
    };
    crate::plog_warn!("[webview] no web views in this window: {reason}");
    let now = azul_core::task::Instant::from(std::time::Instant::now());
    if let Some(lw) = window.get_layout_window_mut() {
        // Delivered with the other lifecycle events after the rebuild below,
        // which also puts the reason into every view's box.
        let events = lw.webviews.set_absent(&AzString::from(reason.as_str()), &now);
        lw.pending_lifecycle_events.extend(events);
    }
    window
        .get_common_mut()
        .request_regeneration(RelayoutReason::RefreshDom);
    true
}

/// Runs one webview pump cycle: [`sync`], dispatches backend and simulated reports to node
/// callbacks (up to `MAX_ROUNDS`), polls composited frames, and queues any requested rebuilds.
pub fn pump<W: PlatformWindow + ?Sized>(window: &mut W) -> ProcessEventResult {
    let mut result = ProcessEventResult::DoNothing;
    for _ in 0..MAX_ROUNDS {
        if sync(window) {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        let mut reports = window
            .webview_backend()
            .map(|backend| backend.poll_reports())
            .unwrap_or_default();
        if let Some(lw) = window.get_layout_window_mut() {
            reports.extend(lw.webviews.take_simulated());
        }
        if reports.is_empty() {
            break;
        }
        for report in reports {
            result = result.max(deliver(window, &report));
        }
    }
    // A composited backend's new frames, drawn by the window: what each
    // costs is a content change's (a repaint; the first frame a display
    // list), never a layout.
    let frames = window
        .webview_backend()
        .map(|backend| backend.poll_frames())
        .unwrap_or_default();
    if !frames.is_empty() {
        let tier = window.get_layout_window_mut().and_then(|lw| {
            frames
                .iter()
                .map(|(id, frame)| lw.set_webview_frame(*id, frame))
                .max()
        });
        result = result.max(window.content_change_result(tier));
    }
    request_rebuilds(window, result);
    result
}

/// Immediately dispatches `report` (used when a platform callback such as `WebView2`'s
/// `NavigationStarting` must decide synchronously) and requests any resulting DOM rebuild.
pub fn deliver_now<W: PlatformWindow + ?Sized>(
    window: &mut W,
    report: &WebViewReport,
) -> ProcessEventResult {
    let result = deliver(window, report);
    request_rebuilds(window, result);
    result
}

/// Queues DOM/layout rebuilds requested by webview callbacks, propagating across windows on
/// `ShouldRegenerateDomAllWindows` or when this window is a popup whose owner owns its subtree.
fn request_rebuilds<W: PlatformWindow + ?Sized>(window: &mut W, result: ProcessEventResult) {
    if !matches!(
        result,
        ProcessEventResult::ShouldRegenerateDomCurrentWindow
            | ProcessEventResult::ShouldRegenerateDomAllWindows
            | ProcessEventResult::ShouldIncrementalRelayout
            | ProcessEventResult::UpdateHitTesterAndProcessAgain
    ) {
        return;
    }
    window
        .get_common_mut()
        .request_regeneration(RelayoutReason::RefreshDom);
    let rebuilt = result >= ProcessEventResult::ShouldRegenerateDomCurrentWindow;
    if result == ProcessEventResult::ShouldRegenerateDomAllWindows
        || (rebuilt && super::transient::mailbox_of(window.get_current_window_state()).is_some())
    {
        window.request_regeneration_all_windows();
    }
}

/// Dispatch one report at its view's node and answer it.
fn deliver<W: PlatformWindow + ?Sized>(
    window: &mut W,
    report: &WebViewReport,
) -> ProcessEventResult {
    let now = azul_core::task::Instant::from(std::time::Instant::now());
    let event = window
        .get_layout_window_mut()
        .and_then(|lw| lw.webviews.begin_report(report, &now));
    let dispatched = event.is_some();
    let mut prevented = false;
    let mut result = ProcessEventResult::DoNothing;
    if let Some(event) = event {
        let (r, update, any_prevented, _) = window.dispatch_events_propagated(&[event]);
        result = r;
        match update {
            Update::RefreshDomAllWindows => {
                result = result.max(ProcessEventResult::ShouldRegenerateDomAllWindows);
            }
            Update::RefreshDom => {
                result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
            }
            _ => {}
        }
        prevented = any_prevented;
    }
    let allowed = window
        .get_layout_window_mut()
        .and_then(|lw| lw.webviews.finish_report(report, dispatched, prevented));
    if let (Some(allow), true) = (allowed, report.request != 0) {
        if let Some(backend) = window.webview_backend() {
            backend.decide_navigation(report.id, report.request, allow);
        }
    }
    result
}
