# E2E gap: `CallbackInfo` methods with no e2e op
458 methods on `CallbackInfo` (api.json + `impl CallbackInfo`); 399 are never called from `layout/src/e2e/full.rs`.
Each needs a named op (one `DebugEvent` variant, one dispatch arm, one `OP_POLICY` row, one corpus template), not a generic dispatcher.
`M` = mutating (`&mut self`), `R` = reader. The number is how many corpus lines name the method today (all are `pending` until the op exists).

## is (18)
`is_composing` R, `is_default_prevented` R, `is_dom_focused` R x6, `is_drag_active` R x6, `is_dragging` R x6, `is_file_drag_active` R x6, `is_key_repeat` R, `is_media_muted` R, `is_media_playing` R, `is_node_drag_active` R x6, `is_node_focused` R x6, `is_node_focused_for_seat` R, `is_node_visible` R, `is_pen_barrel_button_pressed` R x6, `is_pen_eraser` R x6, `is_pen_in_contact` R x6, `is_system_audio_active` R, `is_transient_window_open` R

## inspect (17)
`inspect_backspace` R x6, `inspect_copy_changeset` R x6, `inspect_cut_changeset` R x6, `inspect_delete` R x6, `inspect_delete_changeset` R x6, `inspect_move_cursor_down` R x6, `inspect_move_cursor_left` R x6, `inspect_move_cursor_right` R x6, `inspect_move_cursor_to_document_end` R x6, `inspect_move_cursor_to_document_start` R x6, `inspect_move_cursor_to_line_end` R x6, `inspect_move_cursor_to_line_start` R x6, `inspect_move_cursor_up` R x6, `inspect_paste_target_range` R x6, `inspect_redo_operation` R x6, `inspect_select_all_changeset` R x6, `inspect_undo_operation` R x6

## keyring (10)
`keyring_delete` M x7, `keyring_delete_in` R, `keyring_get` M x7, `keyring_get_in` M, `keyring_store` M x7, `keyring_store_in` R, `keyring_store_protected` R, `keyring_store_protected_in` R, `keyring_unlock` R, `keyring_unlock_in` R

## media (9)
`media_advance` M, `media_pause` M, `media_play` M, `media_report_error` M, `media_seek` M, `media_set_duration` M, `media_set_muted` M, `media_set_volume` M, `media_toggle` M

## move (9)
`move_cursor` M x8, `move_cursor_down` M x8, `move_cursor_left` M x8, `move_cursor_right` M x8, `move_cursor_to_document_end` M x8, `move_cursor_to_document_start` M x8, `move_cursor_to_line_end` M x8, `move_cursor_to_line_start` M x8, `move_cursor_up` M x8

## get_current (8)
`get_current_event_id` R x4, `get_current_hit_test` R, `get_current_keyboard_state` R x4, `get_current_monitor` R x4, `get_current_mouse_state` R x4, `get_current_time` R x2, `get_current_window_flags` R x4, `get_current_window_handle` R x4

## get (7)
`get_monitors` R x4, `get_pinch` R x4, `get_proximity` R, `get_rotation` R x4, `get_selection` R x6, `get_thread` R x4, `get_timer` R x4

## get_node (7)
`get_node_attribute` R x6, `get_node_child_index_path` R, `get_node_cursor_position` R x6, `get_node_id_by_id_attribute` R x6, `get_node_id_by_marker` M, `get_node_selection_ranges` R x6, `get_node_text_length` R x6

## format (6)
`format_date` R x2, `format_datetime` R x2, `format_decimal` R x2, `format_integer` R x2, `format_list` R x2, `format_time` R x2

## get_drag (6)
`get_drag_data` R x4, `get_drag_delta` R x6, `get_drag_delta_screen` R x6, `get_drag_delta_screen_incremental` R x6, `get_drag_state` R x6, `get_drag_types` R x4

## get_previous (6)
`get_previous_keyboard_state` R x4, `get_previous_mouse_state` R x4, `get_previous_sibling` R x6, `get_previous_sibling_node` R x6, `get_previous_window_flags` R x4, `get_previous_window_state` R x4

## get_scroll (6)
`get_scroll_delta` R x4, `get_scroll_input_queue` R, `get_scroll_manager` R, `get_scroll_momentum_phase` R, `get_scroll_offset` R x3, `get_scroll_phase` R

## stop (6)
`stop_cursor_blink_timer` M x8, `stop_e2e_json` M, `stop_http_server` M, `stop_immediate_propagation` M x7, `stop_propagation` M x7, `stop_thread` M

## clear (5)
`clear_focus` M x8, `clear_focus_for_seat` M, `clear_frame_tap` M, `clear_remote_selections` M, `clear_selection_owner_color` M

## get_hit (5)
`get_hit_node` R x6, `get_hit_node_layout_rect` R x3, `get_hit_node_rect` R x3, `get_hit_test_frame` R, `get_hit_test_history` R

## get_media (5)
`get_media_control_request` R, `get_media_duration` R, `get_media_position` R, `get_media_state` R, `get_media_volume` R

## get_pen (5)
`get_pen_hover_distance` R, `get_pen_pressure` R x4, `get_pen_state` R x4, `get_pen_tilt` R x4, `get_pen_tool_kind` R

## get_system (5)
`get_system_audio_change` R, `get_system_clipboard` R, `get_system_gesture_insets` R, `get_system_natural_scroll` R, `get_system_time_fn` R x2

## has (5)
`has_any_selection` R x6, `has_focus` R x6, `has_selection` R x6, `has_sufficient_history_for_gestures` R x6, `has_system_natural_scroll` R

## open (5)
`open_app_settings` R, `open_menu` M x8, `open_menu_at` M x8, `open_menu_for_hit_node` M x8, `open_menu_for_node` M x8

## take (5)
`take_changes` R x6, `take_native_screenshot_base64` R x4, `take_native_screenshot_bytes` R x4, `take_screenshot_base64` R x4, `take_screenshot_of_node` R

## focus (4)
`focus_first` M x8, `focus_last` M x8, `focus_next` M x8, `focus_previous` M x8

## get_cursor (4)
`get_cursor_position` R x3, `get_cursor_position_screen` R x3, `get_cursor_relative_to_node` R x3, `get_cursor_relative_to_viewport` R x3

## get_document (4)
`get_document_caret` R, `get_document_edit_clone` R, `get_document_selection` R, `get_document_text_revision` R

## get_text (4)
`get_text_cache` R, `get_text_changeset` R x6, `get_text_halo_stats` R, `get_text_input_manager` R

## record (4)
`record_counter` R, `record_document_edit` R, `record_gauge` R, `record_histogram` R

## request (4)
`request_biometric_auth` M x7, `request_hit_test_update` M x8, `request_notification_permission` M, `request_soft_keyboard` M

## add (3)
`add_cursor` R x8, `add_selection_range` R x8, `add_thread` M x7

## get_gpu (3)
`get_gpu_cache` R, `get_gpu_provision_hooks` R, `get_gpu_state_manager` R

## get_hovered (3)
`get_hovered_file` R x4, `get_hovered_nodes` R, `get_hovered_nodes_frames_ago` R

## get_last (3)
`get_last_child` R x6, `get_last_child_node` R x6, `get_last_input_sample` R

## get_pointer (3)
`get_pointer_device_id` R, `get_pointer_seat_state` R, `get_pointer_source` R

## get_webview (3)
`get_webview_event` R, `get_webview_title` R, `get_webview_url` R

## mark (3)
`mark_document_edit_applied` M, `mark_document_edit_applied_with_inverse` R, `mark_text_revision_synced` M

## play (3)
`play_haptic` R, `play_haptic_request` M, `play_system_sound` M

## scroll (3)
`scroll_active_cursor_into_view` M x8, `scroll_to_animated` M, `scroll_to_unclamped` R x8

## set_focus (3)
`set_focus_for_seat` M, `set_focus_to_node` M x8, `set_focus_to_path` M x8

## set (3)
`set_icon` M, `set_locale` M, `set_selection` M x8

## update (3)
`update_all_image_callbacks` M x8, `update_image_callback` M x8, `update_virtual_view` R

## webview (3)
`webview_go_back` M, `webview_navigate` M, `webview_reload` M

## can (2)
`can_redo` R x6, `can_undo` R x6

## change (2)
`change_node_image_mask` M x8, `change_node_image_rect` R

## find (2)
`find_scroll_parent` R x7, `find_scroll_target` R

## get_app (2)
`get_app_env` R, `get_app_light` R

## get_biometric (2)
`get_biometric_kind` R x4, `get_biometric_result` R x4

## get_composition (2)
`get_composition_cursor` R, `get_composition_text` R

## get_computed (2)
`get_computed_height` R x3, `get_computed_width` R x3

## get_dom (2)
`get_dom_ids` R x4, `get_dom_subtree` R

## get_dragged (2)
`get_dragged_file` R x6, `get_dragged_node` R x6

## get_first (2)
`get_first_child` R x6, `get_first_child_node` R x6

## get_global (2)
`get_global_hotkey_event` R, `get_global_hotkey_status` R

## get_hid (2)
`get_hid_devices` R, `get_hid_reports` R

## get_key (2)
`get_key_locks` R, `get_key_modifiers` R

## get_loaded (2)
`get_loaded_font_bytes` R x4, `get_loaded_fonts` R x4

## get_next (2)
`get_next_sibling` R x6, `get_next_sibling_node` R x6

## get_primary (2)
`get_primary_gamepad` R x4, `get_primary_selection` R x6

## get_route (2)
`get_route_param` R x4, `get_route_pattern` R x4

## get_selection (2)
`get_selection_count` R x6, `get_selection_ranges` R x6

## get_sound (2)
`get_sound_log` R, `get_sound_route` R

## get_tablet (2)
`get_tablet_devices` R, `get_tablet_pad` R

## get_undo (2)
`get_undo_redo_manager` R, `get_undo_text` R x6

## get_validity (2)
`get_validity_state` R, `get_validity_state_of` R

## measure (2)
`measure_dom` R x3, `measure_dom_shrink_to_fit` R

## override (2)
`override_css_property` M x8, `override_node_css_properties` R x8

## prevent (2)
`prevent_default` M x7, `prevent_window_close` M

## redo (2)
`redo_app_state` M x8, `redo_structural_edit` M

## register (2)
`register_font` R, `register_font_shared` R

## remove (2)
`remove_selection_by_id` R x8, `remove_thread` M x7

## reset (2)
`reset_cursor_blink` M x8, `reset_editor_content` M

## set_accessibility (2)
`set_accessibility_state` R, `set_accessibility_value` M

## set_drag (2)
`set_drag_data` M x7, `set_drag_image` M

## set_transient (2)
`set_transient_window_open` M, `set_transient_window_torn` M

## show (2)
`show_tooltip` M x8, `show_tooltip_at` M x8

## start (2)
`start_cursor_blink_timer` M x8, `start_http_server` M

## trigger (2)
`trigger_all_virtual_view_rerender` M x8, `trigger_virtual_view_rerender` M x8

## undo (2)
`undo_app_state` M x8, `undo_structural_edit` M

## accept (1)
`accept_drop` M x7

## begin (1)
`begin_interactive_move` M x8

## capture (1)
`capture_pointer` M

## check (1)
`check_for_updates` R

## commit (1)
`commit_undo_snapshot` M x7

## compare (1)
`compare_strings` R x2

## create (1)
`create_window` M

## delete (1)
`delete_forward` M x8

## execute (1)
`execute_e2e_json` R

## get_all (1)
`get_all_children_nodes` R x6

## get_animation (1)
`get_animation_momentum` R

## get_changes (1)
`get_changes_ptr` R

## get_children (1)
`get_children_count` R x6

## get_clipboard (1)
`get_clipboard_content` R x4

## get_coalesced (1)
`get_coalesced_touches` R

## get_deepest (1)
`get_deepest_hovered_node` R x6

## get_dial (1)
`get_dial_state` R

## get_dropped (1)
`get_dropped_file` R x4

## get_file (1)
`get_file_drop_manager` R

## get_focus (1)
`get_focus_manager` R

## get_focusable (1)
`get_focusable_areas` R

## get_focused (1)
`get_focused_node_for_seat` R

## get_font (1)
`get_font_cache_clone` R

## get_form (1)
`get_form_data` R

## get_frame (1)
`get_frame_timings` R

## get_gamepad (1)
`get_gamepad_state` R x4

## get_gesture (1)
`get_gesture_drag_manager` R

## get_gl (1)
`get_gl_context` R x4

## get_hover (1)
`get_hover_manager` R

## get_icu (1)
`get_icu_localizer` R x2

## get_image (1)
`get_image_cache_clone` R

## get_keyboard (1)
`get_keyboard_inset` R

## get_keyring (1)
`get_keyring_result` R x4

## get_layout (1)
`get_layout_result` R

## get_lifecycle (1)
`get_lifecycle_event` R

## get_location (1)
`get_location_fix` R x4

## get_long (1)
`get_long_press` R x4

## get_material (1)
`get_material_light` R

## get_multi (1)
`get_multi_cursor_selections` R x6

## get_natural (1)
`get_natural_scroll` R

## get_notification (1)
`get_notification_event` R

## get_parent (1)
`get_parent_node` R x6

## get_permission (1)
`get_permission_status` R x4

## get_physical (1)
`get_physical_key` R

## get_picked (1)
`get_picked_screen_color` R

## get_plural (1)
`get_plural_category` R x2

## get_predicted (1)
`get_predicted_touches` R

## get_raw (1)
`get_raw_mouse_motion` R

## get_redo (1)
`get_redo_text` R x6

## get_renderer (1)
`get_renderer_resources` R

## get_sensor (1)
`get_sensor_reading` R x4

## get_session (1)
`get_session_change` R

## get_spatial (1)
`get_spatial_navigation_container` R

## get_string (1)
`get_string_contents` R x2

## get_styled (1)
`get_styled_dom_clone` R

## get_swipe (1)
`get_swipe_direction` R x4

## get_thread (1)
`get_thread_ids` R x4

## get_timer (1)
`get_timer_ids` R x4

## get_transient (1)
`get_transient_window_zone` R

## get_tray (1)
`get_tray_event` R

## get_typing (1)
`get_typing_formats` R

## get_unsynced (1)
`get_unsynced_text_edits` R

## get_virtual (1)
`get_virtual_view_manager` R

## hide (1)
`hide_tooltip` M x8

## insert (1)
`insert_text` M x8

## invoke (1)
`invoke_system_dialog` M

## log (1)
`log` M

## node (1)
`node_has_selection` R x6

## paste (1)
`paste_from_clipboard` M

## pick (1)
`pick_screen_color` M

## pluralize (1)
`pluralize` R x2

## post (1)
`post_notification` M

## process (1)
`process_text_selection_click` M x8

## query (1)
`query_pagination` R

## raise (1)
`raise_window` M

## release (1)
`release_pointer_capture` M

## reload (1)
`reload_system_fonts` M x8

## retry (1)
`retry_global_hotkey` M

## set_animation (1)
`set_animation_momentum` M

## set_app (1)
`set_app_light` M

## set_clipboard (1)
`set_clipboard_content` M x7

## set_css (1)
`set_css_property` M x8

## set_cursor (1)
`set_cursor_visibility` M x8

## set_cut (1)
`set_cut_content` M x7

## set_drop (1)
`set_drop_effect` M x7

## set_frame (1)
`set_frame_tap` R

## set_lifecycle (1)
`set_lifecycle_handler` R

## set_material (1)
`set_material_light` M

## set_node (1)
`set_node_style` M

## set_now (1)
`set_now_playing` M

## set_pointer (1)
`set_pointer_lock` M

## set_remote (1)
`set_remote_selections` R

## set_route (1)
`set_route_param` M x7

## set_select (1)
`set_select_all_range` M x8

## set_selection (1)
`set_selection_owner_color` R

## set_sounds (1)
`set_sounds_muted` M

## set_system (1)
`set_system_audio_takeover` M

## set_tab (1)
`set_tab_index` M

## settle (1)
`settle_scroll_gesture` M

## sort (1)
`sort_strings` R x2

## spatial (1)
`spatial_navigation_search` R

## strings (1)
`strings_equal` R x2

## switch (1)
`switch_route` M x8

## text (1)
`text_image` R

## toggle (1)
`toggle_text_format` M

## translate (1)
`translate` R

## warn (1)
`warn` M

## was (1)
`was_double_clicked` R x6

## withdraw (1)
`withdraw_notification` M
