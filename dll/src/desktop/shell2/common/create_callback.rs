//! Shared `WindowCreateOptions::create_callback` runner.
//!
//! Invoked once per window after creation and before its first layout across all shells
//! (desktop, headless, Android on first `InitWindow`, iOS when ready; verified by
//! `dll/tests/shells_reach_the_create_callback.rs`). Applies returned `CallbackChange`
//! entries and requests DOM regeneration when state changes.

use azul_layout::callbacks::OptionCallback;

use super::event::PlatformWindow;

/// Fires `callback` on `window` once and applies its resulting changes (no-op if `None`).
pub fn invoke_create_callback<W: PlatformWindow>(window: &mut W, callback: OptionCallback) {
    let Some(mut callback) = callback.into_option() else {
        return;
    };

    let app_data = window.get_app_data().clone();
    let (changes, _update) = {
        let borrows = window.prepare_callback_invocation();
        let mut app_data_ref = app_data.borrow_mut();
        let result = borrows.layout_window.invoke_single_callback(
            &mut callback,
            &mut *app_data_ref,
            &borrows.window_handle,
            borrows.gl_context_ptr,
            borrows.system_style.clone(),
            &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
            borrows.previous_window_state,
            borrows.current_window_state,
            borrows.renderer_resources,
        );
        result
    };

    for change in &changes {
        let result = window.apply_user_change(change);
        if result != azul_core::events::ProcessEventResult::DoNothing {
            window
                .get_common_mut()
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }
    }
}
