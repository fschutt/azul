//! ONE integration-test binary for `azul-layout` — every `tests/*.rs` file
//! listed below is a MODULE of this crate, not a crate of its own.
//!
//! # Why
//!
//! Cargo compiles and *links* every auto-discovered `tests/*.rs` as its own
//! binary, each statically pulling in all of `azul-layout` plus its dependency
//! graph. Measured on this tree at `[profile.release]` (`debug = 1`,
//! `strip = false`, both kept deliberately so samply can resolve symbols):
//! **129 test binaries totalling 11.2 GB, averaging 89 MB each.** That was the
//! single largest build cost in the repo — paid on every developer machine and
//! on every CI run of `cargo test -p azul-layout --lib --tests`, and worse on
//! the dev profile, where `debug = 2` applies and no `[profile.dev]` override
//! exists. It filled this machine's disk twice.
//!
//! Folding them links **once**: 14 binaries, 1.16 GB — 89% less linker output.
//! On an 8-core host a cold `cargo test --release -p azul-layout --tests
//! --no-run` drops from 947 s to ~270-315 s, and running the suite from 142 s
//! to ~40-46 s.
//!
//! No coverage moved: every distinct test that ran before still runs. The
//! headline count goes 8407 -> 8380 for two accounted reasons — `common/
//! fakefont.rs` carries 3 `selfcheck` tests and used to be compiled into 11
//! separate modules, so those 3 ran 11 times (-30); and this file's registry
//! guard adds 3.
//!
//! # Adding a test
//!
//! Drop the file in `layout/tests/` and add a `#[path]` line below, in
//! alphabetical order. `autotests = false` in `layout/Cargo.toml` means an
//! unregistered file is **silently not compiled** — it does not fail, it does
//! not warn, it simply never runs. That footgun is closed by
//! `tests/integration_test_registry_is_exhaustive.rs`, which goes red when a
//! `tests/*.rs` file is neither registered here nor declared as its own
//! `[[test]]` in `layout/Cargo.toml`. Do not delete that guard.
//!
//! # Running one file's tests
//!
//! `cargo test --test <file>` no longer addresses a folded test — the target is
//! gone. Filter by module instead, which is the same thing minus a link:
//!
//! ```bash
//! cargo test --release -p azul-layout --test all -- flexbox_integration::
//! ```
//!
//! # What is still its own target
//!
//! `layout/Cargo.toml` keeps a short list of `[[test]]` entries that cannot be
//! modules here:
//!
//! * `contenteditable_e2e`, `e2e_json`, `text3_suite` — `required-features` is a per-TARGET switch;
//!   a module cannot carry one.
//! * `icu_parity` — CI runs it as `cargo test --test icu_parity --no-default-features --features
//!   icu…` (`.github/workflows/rust.yml`, job `icu_parity`). Under `--no-default-features` the
//!   other ~116 modules do not compile, so it has to be a target Cargo can select on its own.
//! * `coretext_autoregression` — the coretext regression suite invokes it by name (`--test
//!   coretext_autoregression`).
//! * the subdirectory suites (`tests/solver3/`, `tests/managers/`, `tests/text3/`) plus four root
//!   files that were already declared by hand.
//!
//! On this host the two name-addressed ones cost ~6 MB each, because both are
//! `#![cfg]`-stripped to nothing off-platform — a rounding error against the
//! ~7.6 GB the fold removes.
//!
//! # Consequence: these tests now share ONE process
//!
//! Each file used to be its own process, so process-global state could not leak
//! between files. It can now, and libtest is multi-threaded by default. Anything
//! touching a `static`, an environment variable, a fixed output path, or its own
//! `current_exe()` has to serialise itself or scope its own state.
//!
//! Folding this tree surfaced three latent instances of exactly that — all of
//! them real defects the old one-process-per-file layout was hiding:
//!
//! 1. `web_flexbox_simple_ref` set `solver3::SKIP_DISPLAY_LIST` (a global `AtomicBool`) and never
//!    put it back, so every test that ran afterwards got an empty display list. `xml_dom_embed`
//!    measured zero text items. (The flag is `LayoutWindow::display_list_options.skip` now, a
//!    field of one window; so are the switches `dl_patch_golden` flipped.)
//! 2. `text3_shaping_cache_identity`'s negative control re-executes `current_exe()` with `--exact
//!    <test name>`. libtest names are now module-qualified, so the bare name matched nothing, the
//!    child ran zero tests and exited 0, and the control read that as "the defect did not
//!    reproduce" — a gate passing vacuously.
//! 3. `probe_gate` flipped the probe's recording flag, a process-wide switch, while `frame_perf` and the
//!    layout-cost tests drained spans beside it. Recording is now each thread's own choice
//!    (`Probe::record_on_this_thread`), so no test touches another's and nothing needs a lock.
//!
//! Each is fixed and documented at its site.

/// The deterministic synthetic-font builder in `tests/common/fakefont.rs`,
/// declared ONCE.
///
/// Eleven `text3_*` files used to carry their own
/// `#[path = "common/fakefont.rs"] mod fakefont;`. As eleven separate crates
/// that was eleven independent compilations of one file and nothing could
/// notice; in a single crate `clippy::duplicate_mod` correctly calls it what it
/// is — the same source compiled eleven times into eleven unrelated types. They
/// now `use crate::fakefont` instead.
///
/// Cfg'd to match its users, every one of which is `#![cfg(feature =
/// "text_layout")]`, so a `--no-default-features` build does not compile a
/// module nothing can reach.
#[cfg(feature = "text_layout")]
#[path = "common/fakefont.rs"]
mod fakefont;

/// The variable faces and the helpers the variable-font tests share (`tests/common/variable_fonts.rs`).
#[cfg(feature = "text_layout")]
#[path = "common/variable_fonts.rs"]
mod variable_fonts;

/// The mock faces and the helpers the tests of the text properties share (`tests/common/text_rig.rs`):
/// a page of one block of text under some CSS, and the glyphs its layout hands the renderers.
#[cfg(feature = "text_layout")]
#[path = "common/text_rig.rs"]
mod text_rig;

// --- the registered integration tests, alphabetically ---

#[path = "a_bold_request_draws_the_bold_instance_of_a_variable_font.rs"]
mod a_bold_request_draws_the_bold_instance_of_a_variable_font;
#[path = "a_callback_that_asks_for_hid_is_the_first_use_of_hid.rs"]
mod a_callback_that_asks_for_hid_is_the_first_use_of_hid;
#[path = "a_capture_tile_before_its_first_frame_has_a_ground_and_a_glyph.rs"]
mod a_capture_tile_before_its_first_frame_has_a_ground_and_a_glyph;
#[path = "a_caret_counts_bytes_in_its_own_block.rs"]
mod a_caret_counts_bytes_in_its_own_block;
#[path = "a_classic_thumb_stops_above_its_bottom_button.rs"]
mod a_classic_thumb_stops_above_its_bottom_button;
#[path = "a_context_menu_opens_from_a_secondary_press.rs"]
mod a_context_menu_opens_from_a_secondary_press;
#[path = "a_dialog_fits_the_screen.rs"]
mod a_dialog_fits_the_screen;
#[path = "a_dom_drawn_by_faces_in_memory_needs_no_system_font.rs"]
mod a_dom_drawn_by_faces_in_memory_needs_no_system_font;
#[path = "a_family_behind_a_matched_one_is_not_reported_missing.rs"]
mod a_family_behind_a_matched_one_is_not_reported_missing;
#[path = "a_drag_selection_owns_the_scroll_of_its_field.rs"]
mod a_drag_selection_owns_the_scroll_of_its_field;
#[path = "a_drag_shows_its_states_and_hands_their_colour_down.rs"]
mod a_drag_shows_its_states_and_hands_their_colour_down;
#[path = "a_grid_aligns_its_items_and_scrolls_its_rows.rs"]
mod a_grid_aligns_its_items_and_scrolls_its_rows;
#[path = "a_hundred_and_twenty_nested_blocks_lay_out_on_a_two_megabyte_thread.rs"]
mod a_hundred_and_twenty_nested_blocks_lay_out_on_a_two_megabyte_thread;
#[path = "a_numeric_font_weight_draws_the_variable_font_at_exactly_that_weight.rs"]
mod a_numeric_font_weight_draws_the_variable_font_at_exactly_that_weight;
#[path = "a_padded_flex_panel_in_a_scrolling_root_is_measured_whole.rs"]
mod a_padded_flex_panel_in_a_scrolling_root_is_measured_whole;
#[path = "a_paged_text_layout_names_the_dom_node_of_its_text.rs"]
mod a_paged_text_layout_names_the_dom_node_of_its_text;
#[path = "a_press_on_an_overflowing_field_selects.rs"]
mod a_press_on_an_overflowing_field_selects;
#[path = "a_scroll_box_scrolls_to_its_end_padding.rs"]
mod a_scroll_box_scrolls_to_its_end_padding;
#[path = "a_selection_drag_autoscrolls_the_box_its_text_scrolls_in.rs"]
mod a_selection_drag_autoscrolls_the_box_its_text_scrolls_in;
#[path = "a_selection_reveal_shows_its_focus_end.rs"]
mod a_selection_reveal_shows_its_focus_end;
#[path = "a_screen_reader_reads_a_host_with_paragraphs.rs"]
mod a_screen_reader_reads_a_host_with_paragraphs;
#[path = "a_variable_font_has_at_most_so_many_instances.rs"]
mod a_variable_font_has_at_most_so_many_instances;
#[path = "a_variable_font_never_reaches_shaping_as_a_variable_file.rs"]
mod a_variable_font_never_reaches_shaping_as_a_variable_file;
#[path = "a_variable_font_registered_in_memory_is_drawn_at_the_exact_weight.rs"]
mod a_variable_font_registered_in_memory_is_drawn_at_the_exact_weight;
#[path = "the_instances_of_all_stacks_of_a_variable_face_are_made_together.rs"]
mod the_instances_of_all_stacks_of_a_variable_face_are_made_together;
#[path = "a_vertical_block_gives_its_runs_the_writing_mode_and_combines_its_digits.rs"]
mod a_vertical_block_gives_its_runs_the_writing_mode_and_combines_its_digits;
#[path = "white_space_and_the_line_breaking_properties_decide_where_a_line_ends.rs"]
mod white_space_and_the_line_breaking_properties_decide_where_a_line_ends;
#[path = "abs_pos_anomalies.rs"]
mod abs_pos_anomalies;
#[path = "abspos_in_flex_containing_block.rs"]
mod abspos_in_flex_containing_block;
#[path = "accordion_animation.rs"]
mod accordion_animation;
#[path = "anonymous_nodes.rs"]
mod anonymous_nodes;
#[path = "app_caret_moves.rs"]
mod app_caret_moves;
#[path = "app_target.rs"]
mod app_target;
#[path = "azul_widgets_demo_follows_the_theme.rs"]
mod azul_widgets_demo_follows_the_theme;
#[path = "azul_widgets_toolbar_wraps_on_a_narrow_screen.rs"]
mod azul_widgets_toolbar_wraps_on_a_narrow_screen;
#[path = "azul_maps_drive_banner_fits_a_phone.rs"]
mod azul_maps_drive_banner_fits_a_phone;
#[path = "azul_maps_floating_layout_fits_a_phone.rs"]
mod azul_maps_floating_layout_fits_a_phone;
#[path = "azul_paint_toolbar_fits_a_phone.rs"]
mod azul_paint_toolbar_fits_a_phone;
#[path = "azul_widgets_mail_window_fits_a_phone.rs"]
mod azul_widgets_mail_window_fits_a_phone;
#[path = "azul_widgets_video_card_fits_a_phone.rs"]
mod azul_widgets_video_card_fits_a_phone;
#[path = "block_edge_keys.rs"]
mod block_edge_keys;
#[path = "block_merge_filter.rs"]
mod block_merge_filter;
#[path = "body_margin_vh.rs"]
mod body_margin_vh;
#[path = "break_token_pages.rs"]
mod break_token_pages;
#[path = "cache_and_dirty_propagation.rs"]
mod cache_and_dirty_propagation;
#[path = "caption_positioning.rs"]
mod caption_positioning;
#[path = "caret_follows_typing.rs"]
mod caret_follows_typing;
#[path = "caret_reveal_across_a_wrap.rs"]
mod caret_reveal_across_a_wrap;
#[path = "caret_reveal_and_session_identity.rs"]
mod caret_reveal_and_session_identity;
#[path = "caret_scroll_glide.rs"]
mod caret_scroll_glide;
#[path = "caret_tween.rs"]
mod caret_tween;
#[path = "carets_set_from_outside.rs"]
mod carets_set_from_outside;
#[path = "clean_pass_keeps_the_layout_cache.rs"]
mod clean_pass_keeps_the_layout_cache;
#[path = "click_into_a_virtual_view_page.rs"]
mod click_into_a_virtual_view_page;
#[path = "cpurender_image_probe.rs"]
mod cpurender_image_probe;
#[path = "cross_block_selection.rs"]
mod cross_block_selection;
#[path = "css_zoom_scales_flex_items_grid_items_and_blocks_alike.rs"]
mod css_zoom_scales_flex_items_grid_items_and_blocks_alike;
#[path = "css_zoom_scales_the_fixed_tracks_of_a_grid.rs"]
mod css_zoom_scales_the_fixed_tracks_of_a_grid;
#[path = "delete_keyed_to_caret_owner.rs"]
mod delete_keyed_to_caret_owner;
#[path = "damage_raster_reports_what_it_painted.rs"]
mod damage_raster_reports_what_it_painted;
#[path = "demo_layout_regressions.rs"]
mod demo_layout_regressions;
#[path = "direction_and_unicode_bidi_order_the_glyphs_of_a_line.rs"]
mod direction_and_unicode_bidi_order_the_glyphs_of_a_line;
#[path = "display_list_ids.rs"]
mod display_list_ids;
#[path = "display_preset_insets.rs"]
mod display_preset_insets;
#[path = "dl_patch_golden.rs"]
mod dl_patch_golden;
#[path = "document_edit_notify.rs"]
mod document_edit_notify;
#[path = "document_selection_api.rs"]
mod document_selection_api;
#[path = "drag_image_between_pages_e2e.rs"]
mod drag_image_between_pages_e2e;
#[path = "drag_selection_scroll.rs"]
mod drag_selection_scroll;
#[path = "e2e_pixel_diff.rs"]
mod e2e_pixel_diff;
#[path = "embedded_font_renders.rs"]
mod embedded_font_renders;
#[path = "font_feature_settings_font_variant_caps_and_font_variant_numeric_ask_the_font_for_their_features.rs"]
mod font_feature_settings_font_variant_caps_and_font_variant_numeric_ask_the_font_for_their_features;
#[path = "font_optical_sizing_sets_opsz_to_the_font_size_unless_it_is_none.rs"]
mod font_optical_sizing_sets_opsz_to_the_font_size_unless_it_is_none;
#[path = "font_stretch_and_font_style_reach_the_wdth_slnt_and_ital_axes.rs"]
mod font_stretch_and_font_style_reach_the_wdth_slnt_and_ital_axes;
#[path = "font_synthesis_switches_off_the_faked_bold_and_the_faked_small_capitals.rs"]
mod font_synthesis_switches_off_the_faked_bold_and_the_faked_small_capitals;
#[path = "font_variant_east_asian_asks_the_font_for_its_east_asian_forms.rs"]
mod font_variant_east_asian_asks_the_font_for_its_east_asian_forms;
#[path = "font_variant_ligatures_and_font_kerning_turn_the_features_off.rs"]
mod font_variant_ligatures_and_font_kerning_turn_the_features_off;
#[path = "font_variant_position_asks_the_font_for_its_subscript_and_superscript_forms.rs"]
mod font_variant_position_asks_the_font_for_its_subscript_and_superscript_forms;
#[path = "font_variation_settings_win_over_the_properties_they_overlap.rs"]
mod font_variation_settings_win_over_the_properties_they_overlap;
#[path = "text_ink_is_not_cut_at_its_line_box.rs"]
mod text_ink_is_not_cut_at_its_line_box;
#[path = "empty_cells.rs"]
mod empty_cells;
#[path = "flex_intrinsic_text.rs"]
mod flex_intrinsic_text;
#[path = "flex_text_width_bug.rs"]
mod flex_text_width_bug;
#[path = "flexbox_integration.rs"]
mod flexbox_integration;
#[path = "flexbox_stretch_bugs.rs"]
mod flexbox_stretch_bugs;
#[path = "float_and_scrollbar.rs"]
mod float_and_scrollbar;
#[path = "float_integration.rs"]
mod float_integration;
#[path = "focus_manager.rs"]
mod focus_manager;
#[path = "focus_ring_survives_full_relayout.rs"]
mod focus_ring_survives_full_relayout;
#[path = "focus_ring_tween.rs"]
mod focus_ring_tween;
#[path = "frame_perf.rs"]
mod frame_perf;
#[path = "global_hotkeys.rs"]
mod global_hotkeys;
#[path = "gpu_synchronize.rs"]
mod gpu_synchronize;
#[path = "h1_margin_em_resolution.rs"]
mod h1_margin_em_resolution;
#[path = "h1_p_margin_collapse.rs"]
mod h1_p_margin_collapse;
#[path = "hanging_punctuation_lets_a_mark_hang_outside_its_line.rs"]
mod hanging_punctuation_lets_a_mark_hang_outside_its_line;
#[path = "hover_manager.rs"]
mod hover_manager;
#[path = "initial_letter_makes_room_for_a_big_first_letter_in_the_first_lines.rs"]
mod initial_letter_makes_room_for_a_big_first_letter_in_the_first_lines;
#[path = "hostile_values_of_the_font_properties_cost_a_bounded_amount_of_work.rs"]
mod hostile_values_of_the_font_properties_cost_a_bounded_amount_of_work;
#[path = "icon_pipeline.rs"]
mod icon_pipeline;
#[path = "a_measured_dom_ends_where_its_scroll_box_ends.rs"]
mod a_measured_dom_ends_where_its_scroll_box_ends;
#[path = "a_table_column_is_as_wide_as_a_fit_content_box_of_the_same_text.rs"]
mod a_table_column_is_as_wide_as_a_fit_content_box_of_the_same_text;
#[path = "ifc_caching.rs"]
mod ifc_caching;
#[path = "ime_geometry_follows_the_fields_scroll.rs"]
mod ime_geometry_follows_the_fields_scroll;
#[path = "injected_chrome_takes_its_own_space.rs"]
mod injected_chrome_takes_its_own_space;
#[path = "inline_atomic_after_block.rs"]
mod inline_atomic_after_block;

#[path = "atomic_inline_paint_once.rs"]
mod atomic_inline_paint_once;

#[path = "a11y_consumer_contract.rs"]
mod a11y_consumer_contract;
#[path = "image_child_paint.rs"]
mod image_child_paint;
#[path = "image_flex_grow.rs"]
mod image_flex_grow;
#[path = "incremental_rendering.rs"]
mod incremental_rendering;
#[path = "inline_block_text.rs"]
mod inline_block_text;
#[path = "inline_gradient_border.rs"]
mod inline_gradient_border;
#[path = "integration_test_registry_is_exhaustive.rs"]
mod integration_test_registry_is_exhaustive;
#[path = "keyboard_selection_is_painted.rs"]
mod keyboard_selection_is_painted;
#[path = "keycode_table_manifest_is_exhaustive.rs"]
mod keycode_table_manifest_is_exhaustive;
#[path = "letter_spacing_word_spacing_and_tab_size_move_the_glyphs_of_a_line.rs"]
mod letter_spacing_word_spacing_and_tab_size_move_the_glyphs_of_a_line;
#[path = "list_item_editing.rs"]
mod list_item_editing;
#[path = "list_marker_counter.rs"]
mod list_marker_counter;
#[path = "loaded_font_introspection.rs"]
mod loaded_font_introspection;
#[path = "materialized_inline_layout.rs"]
mod materialized_inline_layout;
#[path = "map_widget_fill.rs"]
mod map_widget_fill;
#[path = "margin_collapse_integration.rs"]
mod margin_collapse_integration;
#[path = "margin_collapsing.rs"]
mod margin_collapsing;
#[path = "margin_collapsing_bug.rs"]
mod margin_collapsing_bug;
#[path = "margin_escape_regression.rs"]
mod margin_escape_regression;
#[path = "media_restyle_cost.rs"]
mod media_restyle_cost;
#[path = "menubar_item_clip.rs"]
mod menubar_item_clip;
#[path = "mock_font_metrics.rs"]
mod mock_font_metrics;
#[path = "multi_range_selection.rs"]
mod multi_range_selection;
#[path = "native_notifications.rs"]
mod native_notifications;
#[path = "drag_into_an_empty_line.rs"]
mod drag_into_an_empty_line;
#[path = "an_arrow_collapses_a_document_selection_like_a_click.rs"]
mod an_arrow_collapses_a_document_selection_like_a_click;
#[path = "an_svg_without_a_viewbox.rs"]
mod an_svg_without_a_viewbox;
#[path = "svg_transforms_place_their_shapes.rs"]
mod svg_transforms_place_their_shapes;
#[path = "svg_text_is_laid_out_through_its_svg.rs"]
mod svg_text_is_laid_out_through_its_svg;
#[path = "an_svg_draws_its_text_in_its_own_fonts.rs"]
mod an_svg_draws_its_text_in_its_own_fonts;
#[path = "an_svg_image_is_drawn_where_its_attributes_put_it.rs"]
mod an_svg_image_is_drawn_where_its_attributes_put_it;
#[path = "a_mask_clip_on_a_half_pixel.rs"]
mod a_mask_clip_on_a_half_pixel;
#[path = "a_padded_table_cell_stays_in_its_row.rs"]
mod a_padded_table_cell_stays_in_its_row;
#[path = "outline_in_the_display_list.rs"]
mod outline_in_the_display_list;
#[path = "column_rule_in_the_display_list.rs"]
mod column_rule_in_the_display_list;
#[path = "pagination_dom_breaks.rs"]
mod pagination_dom_breaks;
#[path = "pagination_fits_its_card.rs"]
mod pagination_fits_its_card;
#[path = "shaping_cache_keeps_the_run_it_is_hit_from.rs"]
mod shaping_cache_keeps_the_run_it_is_hit_from;
#[path = "caret_in_an_inline_editing_host.rs"]
mod caret_in_an_inline_editing_host;
#[path = "inline_media_follows_source_order.rs"]
mod inline_media_follows_source_order;
#[path = "fixed_size_widgets_sit_at_the_start.rs"]
mod fixed_size_widgets_sit_at_the_start;
#[path = "patched_opacity_reaches_the_paint.rs"]
mod patched_opacity_reaches_the_paint;
#[path = "pagination_perf.rs"]
mod pagination_perf;
#[path = "preedit_never_enters_the_text_store.rs"]
mod preedit_never_enters_the_text_store;
#[path = "probe_gate.rs"]
mod probe_gate;
#[path = "radio_group_geometry.rs"]
mod radio_group_geometry;
#[path = "regression_font_size_bugs.rs"]
mod regression_font_size_bugs;
#[path = "resize_relayout_bug.rs"]
mod resize_relayout_bug;
#[path = "restored_caret_lands_in_its_text.rs"]
mod restored_caret_lands_in_its_text;
#[path = "ribbon_group_overlap.rs"]
mod ribbon_group_overlap;
#[path = "ribbon_tab_whitespace.rs"]
mod ribbon_tab_whitespace;
#[path = "root_box_sizing_regression.rs"]
mod root_box_sizing_regression;
#[path = "run_remap.rs"]
mod run_remap;
#[path = "safe_area_inset.rs"]
mod safe_area_inset;
#[path = "scroll_box_reserves_its_gutter.rs"]
mod scroll_box_reserves_its_gutter;
#[path = "scroll_chain.rs"]
mod scroll_chain;
#[path = "scroll_degenerate_ifc.rs"]
mod scroll_degenerate_ifc;
#[path = "scroll_id_identity.rs"]
mod scroll_id_identity;
#[path = "scroll_shift_ghost.rs"]
mod scroll_shift_ghost;
#[path = "a_box_after_an_inserted_one_keeps_its_own_style.rs"]
mod a_box_after_an_inserted_one_keeps_its_own_style;
#[path = "scrollbar_fade_during_drag.rs"]
mod scrollbar_fade_during_drag;
#[path = "scrollbar_presence.rs"]
mod scrollbar_presence;
#[path = "seat_text_session.rs"]
mod seat_text_session;
#[path = "select_all_covers_its_host.rs"]
mod select_all_covers_its_host;
#[path = "selection_handles.rs"]
mod selection_handles;
#[path = "selection_skips_unselectable_text.rs"]
mod selection_skips_unselectable_text;
#[path = "session_regression.rs"]
mod session_regression;
#[path = "shift_arrows_extend_a_document_selection.rs"]
mod shift_arrows_extend_a_document_selection;
#[path = "single_block_copy.rs"]
mod single_block_copy;
#[path = "spatial_navigation.rs"]
mod spatial_navigation;
#[path = "stale_document_selection.rs"]
mod stale_document_selection;
#[path = "statusbar_live_label.rs"]
mod statusbar_live_label;
#[path = "streaming_pages.rs"]
mod streaming_pages;
#[path = "struct_sizes.rs"]
mod struct_sizes;
#[path = "static_opacity_paints.rs"]
mod static_opacity_paints;
#[path = "subtree_relayout.rs"]
mod subtree_relayout;
#[path = "svg_paint.rs"]
mod svg_paint;
#[path = "svg_tessellation.rs"]
mod svg_tessellation;
#[path = "switch_animation.rs"]
mod switch_animation;
#[path = "synthetic_events.rs"]
mod synthetic_events;
#[path = "system_colour_keywords.rs"]
mod system_colour_keywords;
#[path = "system_colours_in_every_colour_property.rs"]
mod system_colours_in_every_colour_property;
#[path = "table_cell_width.rs"]
mod table_cell_width;
#[path = "table_cell_width_diag.rs"]
mod table_cell_width_diag;
#[path = "table_layout.rs"]
mod table_layout;
#[path = "table_width_and_alignment.rs"]
mod table_width_and_alignment;
#[path = "taffy_stretch_test.rs"]
mod taffy_stretch_test;
#[path = "test_bytecode_decode.rs"]
mod test_bytecode_decode;
#[path = "test_coretext_compare.rs"]
mod test_coretext_compare;
#[path = "test_font_family_parsing.rs"]
mod test_font_family_parsing;
#[path = "test_glyph_cache_shaping.rs"]
mod test_glyph_cache_shaping;
#[path = "test_html_body_selector.rs"]
mod test_html_body_selector;
#[path = "test_ligature_shaping.rs"]
mod test_ligature_shaping;
#[path = "test_list_counters.rs"]
mod test_list_counters;
#[path = "test_scrollbar_detection.rs"]
mod test_scrollbar_detection;
#[path = "test_style_tag_parsing.rs"]
mod test_style_tag_parsing;
#[path = "test_text_layout.rs"]
mod test_text_layout;
#[path = "text_align_last_text_justify_and_text_indent_place_the_words_of_a_line.rs"]
mod text_align_last_text_justify_and_text_indent_place_the_words_of_a_line;
#[path = "inline_list_items_stay_in_the_line_of_their_list.rs"]
mod inline_list_items_stay_in_the_line_of_their_list;
#[path = "a_decorating_box_draws_its_line_on_its_own_baseline_and_in_its_own_size.rs"]
mod a_decorating_box_draws_its_line_on_its_own_baseline_and_in_its_own_size;
#[path = "from_font_takes_the_thickness_and_the_place_the_face_names.rs"]
mod from_font_takes_the_thickness_and_the_place_the_face_names;
#[path = "dotted_dashed_and_wavy_lines_are_drawn_as_rows_and_waves.rs"]
mod dotted_dashed_and_wavy_lines_are_drawn_as_rows_and_waves;
#[path = "an_italic_run_in_a_family_without_an_italic_face_is_marked_for_slanting.rs"]
mod an_italic_run_in_a_family_without_an_italic_face_is_marked_for_slanting;
#[path = "text_decoration_color_and_thickness_paint_the_lines_they_are_set_on.rs"]
mod text_decoration_color_and_thickness_paint_the_lines_they_are_set_on;
#[path = "text_decoration_shorthand_and_style_draw_the_lines_they_name.rs"]
mod text_decoration_shorthand_and_style_draw_the_lines_they_name;
#[path = "text_rendering_optimize_speed_turns_the_kerning_and_the_ligatures_off.rs"]
mod text_rendering_optimize_speed_turns_the_kerning_and_the_ligatures_off;
#[path = "text_shadow_wraps_the_text_it_shadows_in_the_display_list.rs"]
mod text_shadow_wraps_the_text_it_shadows_in_the_display_list;
#[path = "text_transform_changes_the_letters_that_are_drawn.rs"]
mod text_transform_changes_the_letters_that_are_drawn;
#[path = "text_underline_offset_and_position_place_the_underline_of_a_box.rs"]
mod text_underline_offset_and_position_place_the_underline_of_a_box;
#[path = "text_wrap_balances_and_pretty_breaks_a_paragraph_and_nowrap_keeps_it_on_one_line.rs"]
mod text_wrap_balances_and_pretty_breaks_a_paragraph_and_nowrap_keeps_it_on_one_line;
#[path = "text3_baseline_exact.rs"]
mod text3_baseline_exact;
#[path = "text3_brutal_selection.rs"]
mod text3_brutal_selection;
#[path = "text3_brutal_shaping.rs"]
mod text3_brutal_shaping;
#[path = "text3_brutal_solver3.rs"]
mod text3_brutal_solver3;
#[path = "text3_cluster_source_roundtrip.rs"]
mod text3_cluster_source_roundtrip;
#[path = "text3_cursor_exact.rs"]
mod text3_cursor_exact;
#[path = "text3_dense_equivalence.rs"]
mod text3_dense_equivalence;
#[path = "text3_dropcap_baseline_visual.rs"]
mod text3_dropcap_baseline_visual;
#[path = "text3_regression_bidi.rs"]
mod text3_regression_bidi;
#[path = "text3_regression_breaking.rs"]
mod text3_regression_breaking;
#[path = "text3_regression_metrics.rs"]
mod text3_regression_metrics;
#[path = "text3_regression_selection_edit.rs"]
mod text3_regression_selection_edit;
#[path = "text3_regression_solver3.rs"]
mod text3_regression_solver3;
#[path = "text3_regression_whitespace.rs"]
mod text3_regression_whitespace;
#[path = "text3_selection_exact.rs"]
mod text3_selection_exact;
#[path = "text3_shaping_cache_identity.rs"]
mod text3_shaping_cache_identity;
#[path = "text3_shaping_exact.rs"]
mod text3_shaping_exact;
#[path = "text3_visual.rs"]
mod text3_visual;
#[path = "text_ack_survives_relayout.rs"]
mod text_ack_survives_relayout;
#[path = "text_beside_a_block_is_selectable.rs"]
mod text_beside_a_block_is_selectable;
#[path = "text_block_resolver.rs"]
mod text_block_resolver;
#[path = "text_edit_seam_regressions.rs"]
mod text_edit_seam_regressions;
#[path = "textarea_enter_repaint.rs"]
mod textarea_enter_repaint;
#[path = "textinput_first_draw_and_focus.rs"]
mod textinput_first_draw_and_focus;
#[path = "textinput_resize_selection.rs"]
mod textinput_resize_selection;
#[path = "textinput_seed_style.rs"]
mod textinput_seed_style;
#[path = "the_apps_rebuild_outranks_a_widgets_own_restyle.rs"]
mod the_apps_rebuild_outranks_a_widgets_own_restyle;
#[path = "the_layout_of_a_broad_corpus_matches_its_golden_dumps.rs"]
mod the_layout_of_a_broad_corpus_matches_its_golden_dumps;
#[path = "the_macos_titlebar_lines_up_with_its_traffic_lights.rs"]
mod the_macos_titlebar_lines_up_with_its_traffic_lights;
#[path = "theme_conditional_stylesheet.rs"]
mod theme_conditional_stylesheet;
#[path = "token_vs_slicer_differential.rs"]
mod token_vs_slicer_differential;
#[path = "tray_events.rs"]
mod tray_events;
#[path = "two_runs_with_different_variations_never_share_a_chain_or_a_shaping.rs"]
mod two_runs_with_different_variations_never_share_a_chain_or_a_shaping;
#[path = "typed_script_font_fallback.rs"]
mod typed_script_font_fallback;
#[path = "typing_beside_a_block.rs"]
mod typing_beside_a_block;
#[path = "typing_into_a_formatted_paragraph.rs"]
mod typing_into_a_formatted_paragraph;
#[path = "typing_past_the_right_edge_reveals_the_newest_character.rs"]
mod typing_past_the_right_edge_reveals_the_newest_character;
#[path = "unresolved_family_render.rs"]
mod unresolved_family_render;
#[path = "variable_font_disk_path.rs"]
mod variable_font_disk_path;
#[path = "viewport_scroll_frame.rs"]
mod viewport_scroll_frame;
#[path = "viewport_scrollbar.rs"]
mod viewport_scrollbar;
#[path = "viewport_scrolls_its_overflow.rs"]
mod viewport_scrolls_its_overflow;
#[path = "virtual_view_natural_size.rs"]
mod virtual_view_natural_size;
#[path = "virtualized_view_manager.rs"]
mod virtualized_view_manager;
#[path = "visibility_collapse.rs"]
mod visibility_collapse;
#[path = "vview_contenteditable_e2e.rs"]
mod vview_contenteditable_e2e;
#[path = "web_events_repro.rs"]
mod web_events_repro;
#[path = "web_flexbox_simple_ref.rs"]
mod web_flexbox_simple_ref;
#[path = "web_lift_nested_text_repro.rs"]
mod web_lift_nested_text_repro;
#[path = "whitespace_processing.rs"]
mod whitespace_processing;
#[path = "widget_lint_manifest_is_exhaustive.rs"]
mod widget_lint_manifest_is_exhaustive;
#[path = "window_control_click.rs"]
mod window_control_click;
#[path = "window_tests.rs"]
mod window_tests;
#[path = "xml_dom_embed.rs"]
mod xml_dom_embed;
#[path = "xml_no_text_duplication.rs"]
mod xml_no_text_duplication;
#[path = "xml_self_closing.rs"]
mod xml_self_closing;
#[path = "zero_width_selection.rs"]
mod zero_width_selection;
#[path = "form_controls_become_widgets.rs"]
mod form_controls_become_widgets;
#[path = "flat_and_flora_widgets_follow_the_light_and_dark_theme.rs"]
mod flat_and_flora_widgets_follow_the_light_and_dark_theme;
#[path = "app_color_scheme_override.rs"]
mod app_color_scheme_override;
#[path = "app_theme_override.rs"]
mod app_theme_override;
#[path = "widgets_follow_the_app_theme.rs"]
mod widgets_follow_the_app_theme;
#[path = "a_theme_chain_ranks_its_blocks.rs"]
mod a_theme_chain_ranks_its_blocks;
#[path = "rice_styles_the_window.rs"]
mod rice_styles_the_window;
#[path = "a_tinted_raster_icon_is_tinted_inside_its_own_alpha.rs"]
mod a_tinted_raster_icon_is_tinted_inside_its_own_alpha;
#[path = "an_svg_icon_follows_the_colour_of_its_node.rs"]
mod an_svg_icon_follows_the_colour_of_its_node;
#[path = "an_svg_icon_resolves_at_the_size_it_is_shown.rs"]
mod an_svg_icon_resolves_at_the_size_it_is_shown;
#[path = "user_icon_rules_follow_the_theme_chain.rs"]
mod user_icon_rules_follow_the_theme_chain;
#[path = "a_scroll_box_keeps_its_blit_on_a_scrolled_page.rs"]
mod a_scroll_box_keeps_its_blit_on_a_scrolled_page;
#[path = "a_pane_that_gets_a_scrollbar_keeps_the_page_in_the_window.rs"]
mod a_pane_that_gets_a_scrollbar_keeps_the_page_in_the_window;
#[path = "a_layout_blit_repaints_the_scrollbar_it_dragged.rs"]
mod a_layout_blit_repaints_the_scrollbar_it_dragged;
#[path = "a_scrollbar_in_a_virtual_view_is_pressed_where_it_is_painted.rs"]
mod a_scrollbar_in_a_virtual_view_is_pressed_where_it_is_painted;
#[path = "a_grown_scroll_box_paints_its_thumb_from_the_layout_that_grew_it.rs"]
mod a_grown_scroll_box_paints_its_thumb_from_the_layout_that_grew_it;
#[path = "a_drag_autoscrolls_the_box_its_containing_block_scrolls_in.rs"]
mod a_drag_autoscrolls_the_box_its_containing_block_scrolls_in;
#[path = "a_thin_scrollbar_is_pressed_where_it_is_painted.rs"]
mod a_thin_scrollbar_is_pressed_where_it_is_painted;
#[path = "backdrop_follows_window_activation.rs"]
mod backdrop_follows_window_activation;
#[path = "a_box_shadow_paints_once.rs"]
mod a_box_shadow_paints_once;
#[path = "a_replaced_inline_style_follows_the_mode.rs"]
mod a_replaced_inline_style_follows_the_mode;
#[path = "a_clicked_control_takes_the_new_mode_after_a_scheme_switch.rs"]
mod a_clicked_control_takes_the_new_mode_after_a_scheme_switch;
#[path = "app_set_text_beats_typing.rs"]
mod app_set_text_beats_typing;
#[path = "an_app_names_itself_with_app_id.rs"]
mod an_app_names_itself_with_app_id;
#[path = "a_node_restyled_by_a_callback_resolves_its_hover_and_dark_rules.rs"]
mod a_node_restyled_by_a_callback_resolves_its_hover_and_dark_rules;
#[path = "ctrl_d_searches_for_the_whole_word.rs"]
mod ctrl_d_searches_for_the_whole_word;
#[path = "shift_down_off_a_paragraph_keeps_the_column.rs"]
mod shift_down_off_a_paragraph_keeps_the_column;
#[path = "text_after_a_line_break_is_edited_at_its_caret.rs"]
mod text_after_a_line_break_is_edited_at_its_caret;
#[path = "typing_after_collapsed_spaces_lands_at_the_caret.rs"]
mod typing_after_collapsed_spaces_lands_at_the_caret;
#[path = "typing_goes_on_after_the_app_renders_a_blank_line_back.rs"]
mod typing_goes_on_after_the_app_renders_a_blank_line_back;
#[path = "a_list_item_caret_moves_with_the_apps_text.rs"]
mod a_list_item_caret_moves_with_the_apps_text;
#[path = "a_screen_reader_reads_inline_text_where_it_stands.rs"]
mod a_screen_reader_reads_inline_text_where_it_stands;
#[path = "a_reveal_scrolls_only_the_boxes_that_move_its_target.rs"]
mod a_reveal_scrolls_only_the_boxes_that_move_its_target;
#[path = "an_arrow_reads_the_action_of_the_scroll_box_it_is_painted_in.rs"]
mod an_arrow_reads_the_action_of_the_scroll_box_it_is_painted_in;
#[path = "a_spatial_navigation_container_is_a_scroll_box_its_node_is_painted_in.rs"]
mod a_spatial_navigation_container_is_a_scroll_box_its_node_is_painted_in;
#[path = "the_ime_caret_rect_is_where_the_raster_paints_the_caret.rs"]
mod the_ime_caret_rect_is_where_the_raster_paints_the_caret;
#[path = "a_layout_blit_repaints_what_is_painted_over_its_mover.rs"]
mod a_layout_blit_repaints_what_is_painted_over_its_mover;
#[path = "a_scrollbar_in_a_transformed_virtual_view_is_pressed_where_it_is_painted.rs"]
mod a_scrollbar_in_a_transformed_virtual_view_is_pressed_where_it_is_painted;
#[path = "a_nodes_own_hover_block_applies_only_when_hovered.rs"]
mod a_nodes_own_hover_block_applies_only_when_hovered;
#[path = "a_node_restyled_to_other_variables_resolves_them.rs"]
mod a_node_restyled_to_other_variables_resolves_them;
#[path = "a_full_width_rule_in_a_spanning_table_cell_renders.rs"]
mod a_full_width_rule_in_a_spanning_table_cell_renders;
#[path = "a_linear_gradient_puts_its_colours_where_css_says.rs"]
mod a_linear_gradient_puts_its_colours_where_css_says;
#[path = "a_scroll_area_under_a_fixed_header_reaches_its_whole_content.rs"]
mod a_scroll_area_under_a_fixed_header_reaches_its_whole_content;
#[path = "a_receipts_price_column_sits_beside_its_labels_under_a_full_width_rule.rs"]
mod a_receipts_price_column_sits_beside_its_labels_under_a_full_width_rule;
#[path = "a_heading_and_paragraph_in_an_indented_table_cell_paint_their_text.rs"]
mod a_heading_and_paragraph_in_an_indented_table_cell_paint_their_text;
#[path = "quote_bars_from_one_gradient_paint_each_colour_at_its_length.rs"]
mod quote_bars_from_one_gradient_paint_each_colour_at_its_length;
#[path = "a_window_paces_at_its_monitors_refresh_rate.rs"]
mod a_window_paces_at_its_monitors_refresh_rate;
#[path = "the_resize_fast_path_paints_what_a_relayout_paints.rs"]
mod the_resize_fast_path_paints_what_a_relayout_paints;
#[path = "a_link_in_mail_markup_keeps_where_it_points.rs"]
mod a_link_in_mail_markup_keeps_where_it_points;
#[path = "the_named_entities_mail_uses_decode_to_their_characters.rs"]
mod the_named_entities_mail_uses_decode_to_their_characters;
#[path = "a_stylesheet_wrapped_in_comment_markers_keeps_its_rules.rs"]
mod a_stylesheet_wrapped_in_comment_markers_keeps_its_rules;
#[path = "a_webview_is_a_replaced_element_its_backend_is_told_where_it_is.rs"]
mod a_webview_is_a_replaced_element_its_backend_is_told_where_it_is;
#[path = "a_webview_in_a_virtual_view_follows_the_views_re_renders.rs"]
mod a_webview_in_a_virtual_view_follows_the_views_re_renders;
#[path = "a_transformed_webview_tells_its_backend_how_its_page_is_mapped.rs"]
mod a_transformed_webview_tells_its_backend_how_its_page_is_mapped;
#[path = "a_composited_webviews_frames_are_drawn_in_its_box.rs"]
mod a_composited_webviews_frames_are_drawn_in_its_box;
#[path = "a_composited_webview_gets_the_input_aimed_at_its_page.rs"]
mod a_composited_webview_gets_the_input_aimed_at_its_page;
#[path = "mail_markup_gets_the_html_rendering_defaults.rs"]
mod mail_markup_gets_the_html_rendering_defaults;
#[path = "a_block_holding_only_a_line_break_is_one_line_tall.rs"]
mod a_block_holding_only_a_line_break_is_one_line_tall;
#[path = "a_list_marker_is_painted_inside_its_text_clip.rs"]
mod a_list_marker_is_painted_inside_its_text_clip;
#[path = "an_underline_covers_the_last_letter_of_its_run.rs"]
mod an_underline_covers_the_last_letter_of_its_run;
#[path = "a_click_on_a_link_inside_a_paragraph_reaches_the_link.rs"]
mod a_click_on_a_link_inside_a_paragraph_reaches_the_link;
#[path = "a_components_declared_arguments_reach_its_render_fn.rs"]
mod a_components_declared_arguments_reach_its_render_fn;
#[path = "a_table_cell_with_loose_text_and_a_block_paints_both.rs"]
mod a_table_cell_with_loose_text_and_a_block_paints_both;
#[path = "a_narrow_table_wraps_its_cells_to_fit.rs"]
mod a_narrow_table_wraps_its_cells_to_fit;
#[path = "common/editing_harness.rs"]
mod editing_harness;
#[path = "a_format_toggle_at_a_caret_styles_what_is_typed_next.rs"]
mod a_format_toggle_at_a_caret_styles_what_is_typed_next;
#[path = "a_plain_arrow_crosses_the_blocks_of_its_editing_host.rs"]
mod a_plain_arrow_crosses_the_blocks_of_its_editing_host;
#[path = "a_delete_across_blocks_keeps_the_surviving_runs.rs"]
mod a_delete_across_blocks_keeps_the_surviving_runs;
#[path = "a_rich_paste_inserts_formatting_and_blocks.rs"]
mod a_rich_paste_inserts_formatting_and_blocks;
#[path = "a_reset_editor_takes_the_apps_new_content.rs"]
mod a_reset_editor_takes_the_apps_new_content;
#[path = "enter_in_a_nested_quote_splits_the_paragraph_not_the_quote.rs"]
mod enter_in_a_nested_quote_splits_the_paragraph_not_the_quote;
#[path = "a_scrolled_virtual_view_is_repainted_where_its_content_moved.rs"]
mod a_scrolled_virtual_view_is_repainted_where_its_content_moved;
#[path = "a_detected_pinch_has_no_padding.rs"]
mod a_detected_pinch_has_no_padding;
#[path = "a_mixed_box_is_told_to_the_phones_by_a_word.rs"]
mod a_mixed_box_is_told_to_the_phones_by_a_word;
#[path = "a_state_without_a_phone_flag_is_told_by_a_word.rs"]
mod a_state_without_a_phone_flag_is_told_by_a_word;
#[path = "flex_items_keep_the_size_their_container_gave_them.rs"]
mod flex_items_keep_the_size_their_container_gave_them;
#[path = "common/table_markup.rs"]
mod table_markup;
#[path = "a_table_is_as_wide_as_its_content_and_container_allow.rs"]
mod a_table_is_as_wide_as_its_content_and_container_allow;
#[path = "row_groups_are_boxes_stacked_in_order.rs"]
mod row_groups_are_boxes_stacked_in_order;
#[path = "presentational_table_attributes_style_the_table.rs"]
mod presentational_table_attributes_style_the_table;
#[path = "percentage_and_fixed_columns_share_the_table_like_browsers.rs"]
mod percentage_and_fixed_columns_share_the_table_like_browsers;
#[path = "a_nested_table_widens_the_cell_that_holds_it.rs"]
mod a_nested_table_widens_the_cell_that_holds_it;
#[path = "a_render_image_callback_with_unchanged_inputs_is_not_invoked_again.rs"]
mod a_render_image_callback_with_unchanged_inputs_is_not_invoked_again;
#[path = "real_mail_html_parses_like_a_browser.rs"]
mod real_mail_html_parses_like_a_browser;
#[path = "the_two_xml_loaders_build_one_tree.rs"]
mod the_two_xml_loaders_build_one_tree;
#[path = "html_pasted_from_word_and_browsers_keeps_its_formatting.rs"]
mod html_pasted_from_word_and_browsers_keeps_its_formatting;
#[path = "builtin_html_elements_take_their_presentational_arguments.rs"]
mod builtin_html_elements_take_their_presentational_arguments;
#[path = "the_list_style_shorthand_sets_the_marker_type_and_position.rs"]
mod the_list_style_shorthand_sets_the_marker_type_and_position;
#[path = "a_cells_specified_width_is_its_columns_width.rs"]
mod a_cells_specified_width_is_its_columns_width;
#[path = "a_collapsed_table_shares_each_border_between_its_cells.rs"]
mod a_collapsed_table_shares_each_border_between_its_cells;
#[path = "a_separated_table_spaces_its_cells_and_paints_its_own_border.rs"]
mod a_separated_table_spaces_its_cells_and_paints_its_own_border;
#[path = "a_rows_height_is_its_tallest_cell_or_its_own_height.rs"]
mod a_rows_height_is_its_tallest_cell_or_its_own_height;
#[path = "a_fixed_table_takes_its_column_widths_from_its_first_row.rs"]
mod a_fixed_table_takes_its_column_widths_from_its_first_row;
#[path = "a_spanning_cells_width_is_spread_over_the_columns_it_spans.rs"]
mod a_spanning_cells_width_is_spread_over_the_columns_it_spans;
#[path = "an_acked_split_of_a_list_item_resumes_past_the_new_items_marker.rs"]
mod an_acked_split_of_a_list_item_resumes_past_the_new_items_marker;
#[path = "a_chat_field_keeps_its_width_while_text_is_typed.rs"]
mod a_chat_field_keeps_its_width_while_text_is_typed;
#[path = "a_partial_image_change_leaves_its_rect_for_the_renderer.rs"]
mod a_partial_image_change_leaves_its_rect_for_the_renderer;
#[path = "an_img_from_markup_shows_the_image_the_app_cached_under_its_src.rs"]
mod an_img_from_markup_shows_the_image_the_app_cached_under_its_src;
#[path = "content_clipped_by_an_overflow_hidden_box_adds_no_pages.rs"]
mod content_clipped_by_an_overflow_hidden_box_adds_no_pages;
#[path = "a_multicol_block_flows_its_children_through_its_columns.rs"]
mod a_multicol_block_flows_its_children_through_its_columns;
#[path = "a_multicol_block_breaks_between_its_lines_at_a_page_break.rs"]
mod a_multicol_block_breaks_between_its_lines_at_a_page_break;
#[path = "a_footnote_is_drawn_at_the_bottom_of_the_page_of_its_anchor.rs"]
mod a_footnote_is_drawn_at_the_bottom_of_the_page_of_its_anchor;
#[path = "a_footnote_in_a_multicol_block_takes_its_room_from_the_columns_of_its_page.rs"]
mod a_footnote_in_a_multicol_block_takes_its_room_from_the_columns_of_its_page;
#[path = "the_footnote_area_is_the_box_its_page_rule_describes.rs"]
mod the_footnote_area_is_the_box_its_page_rule_describes;
#[path = "a_footnote_has_a_generated_call_and_marker.rs"]
mod a_footnote_has_a_generated_call_and_marker;
#[path = "a_percent_wide_inline_image_takes_its_share_of_the_line_box_container.rs"]
mod a_percent_wide_inline_image_takes_its_share_of_the_line_box_container;
#[path = "the_first_line_of_a_paragraph_starts_text_indent_further_in.rs"]
mod the_first_line_of_a_paragraph_starts_text_indent_further_in;
#[path = "a_line_height_in_points_sets_the_line_pitch.rs"]
mod a_line_height_in_points_sets_the_line_pitch;
#[path = "an_absolute_line_height_is_the_exact_line_pitch.rs"]
mod an_absolute_line_height_is_the_exact_line_pitch;
#[path = "a_line_height_in_em_or_percent_inherits_as_a_length.rs"]
mod a_line_height_in_em_or_percent_inherits_as_a_length;
#[path = "an_inline_block_inside_a_span_is_sized_by_its_own_css.rs"]
mod an_inline_block_inside_a_span_is_sized_by_its_own_css;
#[path = "a_text_edit_reports_the_formats_of_its_text.rs"]
mod a_text_edit_reports_the_formats_of_its_text;
#[path = "an_auto_height_block_stops_growing_at_its_max_height.rs"]
mod an_auto_height_block_stops_growing_at_its_max_height;
#[path = "a_gmail_quote_is_indented_by_its_ex_margin.rs"]
mod a_gmail_quote_is_indented_by_its_ex_margin;
#[path = "an_unresolved_img_from_markup_takes_no_space.rs"]
mod an_unresolved_img_from_markup_takes_no_space;
#[path = "a_blank_line_is_as_tall_as_a_line_of_text.rs"]
mod a_blank_line_is_as_tall_as_a_line_of_text;
#[path = "a_rich_text_editor_keeps_one_model_and_one_history.rs"]
mod a_rich_text_editor_keeps_one_model_and_one_history;
#[path = "text_beside_an_italic_or_bold_box_keeps_a_font.rs"]
mod text_beside_an_italic_or_bold_box_keeps_a_font;
#[path = "a_rows_stray_child_sits_in_an_anonymous_cell.rs"]
mod a_rows_stray_child_sits_in_an_anonymous_cell;
#[path = "an_inline_block_contributes_its_clamped_padded_width.rs"]
mod an_inline_block_contributes_its_clamped_padded_width;
#[path = "a_cells_vertical_align_counts_its_last_childs_bottom_margin.rs"]
mod a_cells_vertical_align_counts_its_last_childs_bottom_margin;
#[path = "a_line_break_ends_a_line_in_the_max_content.rs"]
mod a_line_break_ends_a_line_in_the_max_content;
#[path = "an_inline_block_in_a_cell_sits_where_its_line_puts_it.rs"]
mod an_inline_block_in_a_cell_sits_where_its_line_puts_it;
#[path = "a_space_between_a_tables_inline_children_is_kept.rs"]
mod a_space_between_a_tables_inline_children_is_kept;
#[path = "an_inline_tables_baseline_is_its_first_rows.rs"]
mod an_inline_tables_baseline_is_its_first_rows;
#[path = "a_captions_own_caption_side_places_it.rs"]
mod a_captions_own_caption_side_places_it;
#[path = "a_captured_pointer_outside_its_node_is_measured_through_the_transforms_around_it.rs"]
mod a_captured_pointer_outside_its_node_is_measured_through_the_transforms_around_it;
#[path = "a_spanning_cells_percentage_is_shared_by_its_columns.rs"]
mod a_spanning_cells_percentage_is_shared_by_its_columns;
#[path = "a_right_to_left_tables_columns_run_from_the_right.rs"]
mod a_right_to_left_tables_columns_run_from_the_right;
#[path = "an_apps_shell_body_fills_its_window.rs"]
mod an_apps_shell_body_fills_its_window;
#[path = "a_normal_line_is_as_tall_as_chromes.rs"]
mod a_normal_line_is_as_tall_as_chromes;
#[path = "a_cell_of_only_inline_boxes_aligns_them_like_text.rs"]
mod a_cell_of_only_inline_boxes_aligns_them_like_text;
#[path = "a_right_to_left_collapsed_border_stays_on_its_side.rs"]
mod a_right_to_left_collapsed_border_stays_on_its_side;
#[path = "an_atomic_inline_inside_a_span_keeps_its_box.rs"]
mod an_atomic_inline_inside_a_span_keeps_its_box;
#[path = "a_percentage_height_in_an_auto_height_block_is_auto.rs"]
mod a_percentage_height_in_an_auto_height_block_is_auto;
#[path = "an_overflowing_line_overflows_past_its_end_edge.rs"]
mod an_overflowing_line_overflows_past_its_end_edge;
#[path = "a_virtual_views_child_dom_state_goes_with_its_host.rs"]
mod a_virtual_views_child_dom_state_goes_with_its_host;
#[path = "a_transformed_box_is_hit_where_it_is_painted.rs"]
mod a_transformed_box_is_hit_where_it_is_painted;
#[path = "a_rebuild_transitions_only_what_its_window_sees_change.rs"]
mod a_rebuild_transitions_only_what_its_window_sees_change;
#[path = "a_text_rasterises_into_a_raw_image.rs"]
mod a_text_rasterises_into_a_raw_image;
#[path = "an_image_patched_in_place_survives_a_cached_relayout.rs"]
mod an_image_patched_in_place_survives_a_cached_relayout;
#[path = "the_undo_keys_are_a_default_action_an_editor_can_veto.rs"]
mod the_undo_keys_are_a_default_action_an_editor_can_veto;
#[path = "typing_stays_with_its_field_when_another_page_replaces_it.rs"]
mod typing_stays_with_its_field_when_another_page_replaces_it;
#[path = "text_inside_an_opacity_group_keeps_its_colour.rs"]
mod text_inside_an_opacity_group_keeps_its_colour;
#[path = "a_text_indent_narrows_the_first_line.rs"]
mod a_text_indent_narrows_the_first_line;
#[path = "bolder_and_lighter_are_relative_to_the_parent_weight.rs"]
mod bolder_and_lighter_are_relative_to_the_parent_weight;
#[path = "a_line_height_is_the_line_pitch_on_screen.rs"]
mod a_line_height_is_the_line_pitch_on_screen;
#[path = "a_line_height_in_rem_or_viewport_units_is_the_pitch_on_screen.rs"]
mod a_line_height_in_rem_or_viewport_units_is_the_pitch_on_screen;
#[path = "a_positioned_box_paints_in_tree_order_with_stacking_contexts.rs"]
mod a_positioned_box_paints_in_tree_order_with_stacking_contexts;
#[path = "the_incremental_raster_paints_a_transformed_box_where_the_compositor_does.rs"]
mod the_incremental_raster_paints_a_transformed_box_where_the_compositor_does;
#[path = "a_box_painted_after_a_layer_shows_over_it_in_the_cpu_compositor.rs"]
mod a_box_painted_after_a_layer_shows_over_it_in_the_cpu_compositor;
#[path = "a_node_mid_slide_is_hit_where_it_is_painted.rs"]
mod a_node_mid_slide_is_hit_where_it_is_painted;
#[path = "a_css_id_image_registration_rebuilds_the_display_list_itself.rs"]
mod a_css_id_image_registration_rebuilds_the_display_list_itself;
#[path = "a_clipped_box_inside_a_scrolled_frame_shows_all_of_its_lines.rs"]
mod a_clipped_box_inside_a_scrolled_frame_shows_all_of_its_lines;
#[path = "a_sliding_box_moves_its_sliding_children_once.rs"]
mod a_sliding_box_moves_its_sliding_children_once;
#[path = "the_animation_channel_holds_only_what_an_animation_drives.rs"]
mod the_animation_channel_holds_only_what_an_animation_drives;
#[path = "a_chart_paints_its_series_through_the_svg_path.rs"]
mod a_chart_paints_its_series_through_the_svg_path;
#[path = "a_text_field_takes_the_font_size_its_app_gives_it.rs"]
mod a_text_field_takes_the_font_size_its_app_gives_it;
#[path = "a_stretched_flex_container_keeps_its_min_height.rs"]
mod a_stretched_flex_container_keeps_its_min_height;
#[path = "a_rich_text_editor_sets_its_line_height_and_scales_its_indents_with_its_text.rs"]
mod a_rich_text_editor_sets_its_line_height_and_scales_its_indents_with_its_text;
#[path = "a_slide_rails_thumbnails_line_up_with_and_without_a_badge.rs"]
mod a_slide_rails_thumbnails_line_up_with_and_without_a_badge;
#[path = "an_absolutely_positioned_child_does_not_split_its_parents_line.rs"]
mod an_absolutely_positioned_child_does_not_split_its_parents_line;
#[path = "an_absolute_box_in_a_paragraph_stands_on_the_line_it_was_taken_from.rs"]
mod an_absolute_box_in_a_paragraph_stands_on_the_line_it_was_taken_from;
#[path = "an_absolutely_positioned_inline_element_takes_its_width_and_height.rs"]
mod an_absolutely_positioned_inline_element_takes_its_width_and_height;
#[path = "an_absolute_box_in_a_multicol_block_stands_in_the_column_of_its_place.rs"]
mod an_absolute_box_in_a_multicol_block_stands_in_the_column_of_its_place;
#[path = "a_margin_note_stands_outside_the_multicol_block_beside_its_column.rs"]
mod a_margin_note_stands_outside_the_multicol_block_beside_its_column;
#[path = "a_block_inside_an_inline_splits_the_inline_around_it.rs"]
mod a_block_inside_an_inline_splits_the_inline_around_it;
#[path = "a_border_box_min_width_bounds_the_border_box.rs"]
mod a_border_box_min_width_bounds_the_border_box;
#[path = "a_fit_content_width_shrinks_to_its_content.rs"]
mod a_fit_content_width_shrinks_to_its_content;
#[path = "an_anonymous_table_cell_keeps_its_blocks_margins.rs"]
mod an_anonymous_table_cell_keeps_its_blocks_margins;
#[path = "a_block_taller_than_a_page_is_split_across_pages.rs"]
mod a_block_taller_than_a_page_is_split_across_pages;
#[path = "css_zoom_scales_the_lengths_of_its_subtree.rs"]
mod css_zoom_scales_the_lengths_of_its_subtree;
#[path = "text_after_a_nested_block_is_not_indented.rs"]
mod text_after_a_nested_block_is_not_indented;
#[path = "a_vertical_align_in_viewport_units_resolves_against_the_viewport.rs"]
mod a_vertical_align_in_viewport_units_resolves_against_the_viewport;
#[path = "an_inline_date_picker_fits_its_pane.rs"]
mod an_inline_date_picker_fits_its_pane;
#[path = "a_long_list_of_avatar_rows_lays_out_in_linear_time.rs"]
mod a_long_list_of_avatar_rows_lays_out_in_linear_time;
#[path = "a_short_list_in_a_shell_pane_fills_its_pane_from_the_top.rs"]
mod a_short_list_in_a_shell_pane_fills_its_pane_from_the_top;
#[path = "focusing_a_search_field_by_its_id_focuses_its_text.rs"]
mod focusing_a_search_field_by_its_id_focuses_its_text;
#[path = "a_button_fades_into_its_hover_face.rs"]
mod a_button_fades_into_its_hover_face;
#[path = "a_button_is_a_touch_target_on_a_phone.rs"]
mod a_button_is_a_touch_target_on_a_phone;
// Every control of a desktop row is one step of the control scale: 24 px, in both themes.
#[path = "the_controls_of_a_row_are_one_height.rs"]
mod the_controls_of_a_row_are_one_height;
#[path = "a_break_of_the_reading_policy_falls_between_two_lines.rs"]
mod a_break_of_the_reading_policy_falls_between_two_lines;
#[path = "a_slider_thumb_follows_the_width_of_its_track.rs"]
mod a_slider_thumb_follows_the_width_of_its_track;
#[path = "an_apps_css_beats_a_widgets_layout_defaults.rs"]
mod an_apps_css_beats_a_widgets_layout_defaults;
#[path = "a_time_pickers_arrows_are_touch_targets_on_a_phone.rs"]
mod a_time_pickers_arrows_are_touch_targets_on_a_phone;
#[path = "a_date_pickers_cells_are_touch_targets_on_a_phone.rs"]
mod a_date_pickers_cells_are_touch_targets_on_a_phone;
#[path = "a_touch_beside_a_small_control_presses_it.rs"]
mod a_touch_beside_a_small_control_presses_it;
#[path = "a_segmented_item_is_a_touch_target_on_a_phone.rs"]
mod a_segmented_item_is_a_touch_target_on_a_phone;
#[path = "a_toolbar_tool_is_a_touch_target_on_a_phone.rs"]
mod a_toolbar_tool_is_a_touch_target_on_a_phone;
#[path = "a_buttons_label_never_loses_its_contrast_while_its_face_changes.rs"]
mod a_buttons_label_never_loses_its_contrast_while_its_face_changes;
#[path = "a_hovered_button_passes_through_the_faces_in_between.rs"]
mod a_hovered_button_passes_through_the_faces_in_between;
#[path = "a_rebuild_under_the_pointer_starts_no_transition.rs"]
mod a_rebuild_under_the_pointer_starts_no_transition;
#[path = "a_rebuild_slides_only_what_declares_a_move.rs"]
mod a_rebuild_slides_only_what_declares_a_move;
#[path = "a_rebuild_of_an_unchanged_page_costs_little.rs"]
mod a_rebuild_of_an_unchanged_page_costs_little;
#[path = "text_over_a_layer_is_not_stamped_on_its_ancestors_colour.rs"]
mod text_over_a_layer_is_not_stamped_on_its_ancestors_colour;
#[path = "an_inline_blocks_baseline_is_its_last_line_box.rs"]
mod an_inline_blocks_baseline_is_its_last_line_box;
#[path = "an_inline_block_is_as_tall_as_max_height_and_min_height_allow.rs"]
mod an_inline_block_is_as_tall_as_max_height_and_min_height_allow;
#[path = "a_percentage_height_inline_block_in_an_auto_height_body_is_as_tall_as_its_content.rs"]
mod a_percentage_height_inline_block_in_an_auto_height_body_is_as_tall_as_its_content;
#[path = "a_cells_row_is_as_tall_as_its_content_at_the_column_width.rs"]
mod a_cells_row_is_as_tall_as_its_content_at_the_column_width;
#[path = "a_line_of_small_text_is_as_tall_as_its_line_box.rs"]
mod a_line_of_small_text_is_as_tall_as_its_line_box;
#[path = "spaces_at_a_lines_edges_do_not_widen_its_max_content.rs"]
mod spaces_at_a_lines_edges_do_not_widen_its_max_content;
#[path = "inline_blocks_in_a_right_to_left_line_run_from_the_right.rs"]
mod inline_blocks_in_a_right_to_left_line_run_from_the_right;
#[path = "an_hr_is_a_two_pixel_inset_rule_as_wide_as_its_block.rs"]
mod an_hr_is_a_two_pixel_inset_rule_as_wide_as_its_block;
#[path = "sans_serif_is_helvetica_on_macos_as_in_chrome.rs"]
mod sans_serif_is_helvetica_on_macos_as_in_chrome;
#[path = "a_line_holding_only_an_inline_block_is_as_tall_as_its_strut.rs"]
mod a_line_holding_only_an_inline_block_is_as_tall_as_its_strut;
#[path = "an_atomic_inline_sits_on_the_baseline_of_its_content.rs"]
mod an_atomic_inline_sits_on_the_baseline_of_its_content;
#[path = "common/painted.rs"]
mod painted;
#[path = "the_root_background_covers_the_whole_canvas.rs"]
mod the_root_background_covers_the_whole_canvas;
#[path = "an_inline_box_paints_its_border_padding_and_margin.rs"]
mod an_inline_box_paints_its_border_padding_and_margin;
#[path = "an_inline_block_sits_on_its_last_lines_baseline.rs"]
mod an_inline_block_sits_on_its_last_lines_baseline;
#[path = "a_single_stop_gradient_is_a_solid_colour.rs"]
mod a_single_stop_gradient_is_a_solid_colour;
#[path = "a_border_defaults_to_a_medium_width_in_the_text_colour.rs"]
mod a_border_defaults_to_a_medium_width_in_the_text_colour;
#[path = "a_box_shadow_follows_its_box_outside_or_inside.rs"]
mod a_box_shadow_follows_its_box_outside_or_inside;
#[path = "a_background_is_painted_within_its_background_clip.rs"]
mod a_background_is_painted_within_its_background_clip;
#[path = "a_background_color_survives_a_later_background_image.rs"]
mod a_background_color_survives_a_later_background_image;
#[path = "a_one_box_slide_does_not_re_lay_out_the_page.rs"]
mod a_one_box_slide_does_not_re_lay_out_the_page;
#[path = "a_virtual_view_leaves_its_hosts_font_chains_in_place.rs"]
mod a_virtual_view_leaves_its_hosts_font_chains_in_place;
#[path = "a_transform_tween_moves_no_box_and_rebuilds_no_list.rs"]
mod a_transform_tween_moves_no_box_and_rebuilds_no_list;
#[path = "a_face_fade_frame_is_patched_in_place.rs"]
mod a_face_fade_frame_is_patched_in_place;
#[path = "a_gradient_face_fade_frame_is_patched_in_place.rs"]
mod a_gradient_face_fade_frame_is_patched_in_place;
#[path = "a_rebuild_mid_glide_keeps_the_running_transition.rs"]
mod a_rebuild_mid_glide_keeps_the_running_transition;
#[path = "a_switchs_fade_leaves_the_switches_after_it_alone.rs"]
mod a_switchs_fade_leaves_the_switches_after_it_alone;
#[path = "a_layout_tween_frame_reuses_the_tree_and_patches_the_list.rs"]
mod a_layout_tween_frame_reuses_the_tree_and_patches_the_list;
#[path = "a_relayout_keeps_the_virtual_views_of_an_unchanged_host.rs"]
mod a_relayout_keeps_the_virtual_views_of_an_unchanged_host;
#[path = "an_animation_frame_sends_assistive_technology_only_what_moved.rs"]
mod an_animation_frame_sends_assistive_technology_only_what_moved;
// Needs the `telemetry` feature (the profiler buffer it checks lives there):
// cargo test -p azul-layout --features telemetry --test all a_frame_pump
#[cfg(feature = "telemetry")]
#[path = "a_frame_pump_leaves_the_cpu_profiles_spans_for_its_report.rs"]
mod a_frame_pump_leaves_the_cpu_profiles_spans_for_its_report;
#[path = "system_ui_is_the_system_font_at_its_optical_size.rs"]
mod system_ui_is_the_system_font_at_its_optical_size;
#[path = "an_svg_paints_any_css_colour_and_nests_its_transforms.rs"]
mod an_svg_paints_any_css_colour_and_nests_its_transforms;
#[path = "an_svg_renders_at_the_size_its_fit_asks_for.rs"]
mod an_svg_renders_at_the_size_its_fit_asks_for;
#[path = "a_zoomed_box_paints_its_border_corners_and_shadow_zoomed.rs"]
mod a_zoomed_box_paints_its_border_corners_and_shadow_zoomed;
#[path = "hyphens_auto_hyphenates_in_the_language_of_the_lang_attribute.rs"]
mod hyphens_auto_hyphenates_in_the_language_of_the_lang_attribute;
#[path = "a_relatively_positioned_inline_box_moves_its_text.rs"]
mod a_relatively_positioned_inline_box_moves_its_text;

#[path = "a_presentational_attribute_loses_to_any_author_css.rs"]
mod a_presentational_attribute_loses_to_any_author_css;

#[path = "an_hvif_icon_is_drawn_at_its_size.rs"]
mod an_hvif_icon_is_drawn_at_its_size;
#[path = "an_hvif_icon_resolves_at_the_size_it_is_shown.rs"]
mod an_hvif_icon_resolves_at_the_size_it_is_shown;
#[path = "a_flora_icon_pack_draws_haiku_under_flora_and_material_under_flat.rs"]
mod a_flora_icon_pack_draws_haiku_under_flora_and_material_under_flat;

#[path = "a_flora_spin_recolours_only_the_accent.rs"]
mod a_flora_spin_recolours_only_the_accent;

#[path = "a_node_that_comes_in_is_drawn_from_its_first_keyframe.rs"]
mod a_node_that_comes_in_is_drawn_from_its_first_keyframe;
#[path = "a_virtual_views_content_inherits_from_its_host.rs"]
mod a_virtual_views_content_inherits_from_its_host;
#[path = "a_long_status_text_leaves_the_zoom_in_its_bar.rs"]
mod a_long_status_text_leaves_the_zoom_in_its_bar;
#[path = "a_line_too_long_for_its_box_ends_in_an_ellipsis.rs"]
mod a_line_too_long_for_its_box_ends_in_an_ellipsis;
#[path = "a_blocks_text_decoration_decorates_the_text_in_it.rs"]
mod a_blocks_text_decoration_decorates_the_text_in_it;
#[path = "an_inline_blocks_paint_belongs_to_its_own_node.rs"]
mod an_inline_blocks_paint_belongs_to_its_own_node;
#[path = "a_wheel_notch_scrolls_a_code_view_without_rebuilding_the_window.rs"]
mod a_wheel_notch_scrolls_a_code_view_without_rebuilding_the_window;
#[path = "the_first_background_layer_is_painted_on_top.rs"]
mod the_first_background_layer_is_painted_on_top;
#[path = "each_background_layer_is_clipped_to_its_own_box.rs"]
mod each_background_layer_is_clipped_to_its_own_box;
#[path = "a_flora_tab_in_a_narrow_column_holds_its_capitals.rs"]
mod a_flora_tab_in_a_narrow_column_holds_its_capitals;
#[path = "a_flora_tab_row_is_cut_from_the_websites_metal.rs"]
mod a_flora_tab_row_is_cut_from_the_websites_metal;
#[path = "a_flex_items_negative_margin_overhangs_its_row_without_growing_it.rs"]
mod a_flex_items_negative_margin_overhangs_its_row_without_growing_it;
#[path = "a_node_mounted_inside_a_virtual_view_hears_its_after_mount.rs"]
mod a_node_mounted_inside_a_virtual_view_hears_its_after_mount;
#[path = "a_ribbon_tab_wider_than_its_window_keeps_every_control_inside_it.rs"]
mod a_ribbon_tab_wider_than_its_window_keeps_every_control_inside_it;
#[path = "a_facts_row_in_a_card_keeps_its_words.rs"]
mod a_facts_row_in_a_card_keeps_its_words;
#[path = "an_absolutely_positioned_child_adds_nothing_to_its_paragraphs_width.rs"]
mod an_absolutely_positioned_child_adds_nothing_to_its_paragraphs_width;
#[path = "a_letter_spaced_line_is_aligned_by_its_spaced_width.rs"]
mod a_letter_spaced_line_is_aligned_by_its_spaced_width;
#[path = "a_clipped_or_covered_scroll_box_takes_no_pointer.rs"]
mod a_clipped_or_covered_scroll_box_takes_no_pointer;
#[path = "a_dump_of_a_big_accessibility_tree_reads_the_tree_once.rs"]
mod a_dump_of_a_big_accessibility_tree_reads_the_tree_once;
#[path = "a_screen_reader_walks_the_tree_both_ways.rs"]
mod a_screen_reader_walks_the_tree_both_ways;
#[path = "a_screen_reader_reads_only_what_is_rendered.rs"]
mod a_screen_reader_reads_only_what_is_rendered;
#[path = "an_assistive_technology_never_sees_a_stale_tree.rs"]
mod an_assistive_technology_never_sees_a_stale_tree;
#[path = "the_accessibility_settings_change_the_widgets.rs"]
mod the_accessibility_settings_change_the_widgets;
#[path = "the_accessibility_tree_speaks_the_apps_language.rs"]
mod the_accessibility_tree_speaks_the_apps_language;
#[path = "the_engines_own_words_name_its_controls.rs"]
mod the_engines_own_words_name_its_controls;
#[path = "the_sidebar_family_names_its_controls_in_the_windows_language.rs"]
mod the_sidebar_family_names_its_controls_in_the_windows_language;
#[path = "the_accessibility_tree_has_one_unit_when_the_density_changes.rs"]
mod the_accessibility_tree_has_one_unit_when_the_density_changes;
#[path = "a_screen_reader_announces_a_controls_declared_name.rs"]
mod a_screen_reader_announces_a_controls_declared_name;
#[path = "tab_and_shift_tab_walk_the_rendered_stops_in_reading_order.rs"]
mod tab_and_shift_tab_walk_the_rendered_stops_in_reading_order;
#[path = "a_label_names_the_control_it_is_for.rs"]
mod a_label_names_the_control_it_is_for;
#[path = "a_screen_reader_reaches_the_controls_of_an_open_popover.rs"]
mod a_screen_reader_reaches_the_controls_of_an_open_popover;
#[path = "a_popover_fits_the_room_it_has.rs"]
mod a_popover_fits_the_room_it_has;
#[path = "a_list_in_a_popup_stays_as_tall_as_its_own_cap.rs"]
mod a_list_in_a_popup_stays_as_tall_as_its_own_cap;
#[path = "a_window_with_one_surface_shows_its_popups_inside_itself.rs"]
mod a_window_with_one_surface_shows_its_popups_inside_itself;
#[path = "a_menu_window_is_as_large_as_its_menu.rs"]
mod a_menu_window_is_as_large_as_its_menu;
#[path = "a_menu_of_a_window_with_one_surface_opens_inside_it.rs"]
mod a_menu_of_a_window_with_one_surface_opens_inside_it;
#[path = "a_view_pushed_over_a_window_has_its_app_bar.rs"]
mod a_view_pushed_over_a_window_has_its_app_bar;
#[path = "a_rebuild_whose_view_shows_the_same_keeps_its_child.rs"]
mod a_rebuild_whose_view_shows_the_same_keeps_its_child;
#[path = "a_frame_does_not_hand_freed_memory_back_to_the_system.rs"]
mod a_frame_does_not_hand_freed_memory_back_to_the_system;
#[path = "an_auto_height_scroll_box_is_as_tall_as_its_content.rs"]
mod an_auto_height_scroll_box_is_as_tall_as_its_content;
#[path = "the_file_menu_sets_its_own_type_and_its_rows_grow_with_their_words.rs"]
mod the_file_menu_sets_its_own_type_and_its_rows_grow_with_their_words;
#[path = "a_collapsed_navigation_pane_leaves_no_space_behind.rs"]
mod a_collapsed_navigation_pane_leaves_no_space_behind;
#[path = "an_accordion_frame_does_not_re_lay_out_the_page.rs"]
mod an_accordion_frame_does_not_re_lay_out_the_page;
#[path = "a_date_pickers_rows_are_one_cell_tall.rs"]
mod a_date_pickers_rows_are_one_cell_tall;
#[path = "a_button_focused_by_a_click_shows_no_focus_ring.rs"]
mod a_button_focused_by_a_click_shows_no_focus_ring;
#[path = "a_dragged_thumb_scrolls_a_virtual_views_content.rs"]
mod a_dragged_thumb_scrolls_a_virtual_views_content;
#[path = "a_virtual_views_compositor_frame_scrolls_with_its_offset.rs"]
mod a_virtual_views_compositor_frame_scrolls_with_its_offset;
#[path = "a_max_width_capped_flex_column_holds_its_wrapped_content.rs"]
mod a_max_width_capped_flex_column_holds_its_wrapped_content;
#[path = "a_sliding_box_carries_its_positioned_children.rs"]
mod a_sliding_box_carries_its_positioned_children;
#[path = "an_em_size_on_a_flex_item_follows_its_own_font_size.rs"]
mod an_em_size_on_a_flex_item_follows_its_own_font_size;
#[path = "an_icons_own_stylesheet_sizes_its_picture.rs"]
mod an_icons_own_stylesheet_sizes_its_picture;
#[path = "a_reader_draws_its_pages_ahead_as_pictures.rs"]
mod a_reader_draws_its_pages_ahead_as_pictures;
#[path = "a_padded_span_in_a_flex_row_fits_its_text.rs"]
mod a_padded_span_in_a_flex_row_fits_its_text;
#[path = "a_press_on_an_image_over_text_selects_nothing.rs"]
mod a_press_on_an_image_over_text_selects_nothing;
#[path = "no_box_is_longer_than_the_longest_length.rs"]
mod no_box_is_longer_than_the_longest_length;
#[path = "no_caret_is_painted_over_selected_text.rs"]
mod no_caret_is_painted_over_selected_text;
#[path = "a_press_beside_text_selects_from_the_nearest_character.rs"]
mod a_press_beside_text_selects_from_the_nearest_character;
#[path = "text_selection_follows_the_pointer_in_both_directions.rs"]
mod text_selection_follows_the_pointer_in_both_directions;
#[path = "a_column_of_cards_keeps_each_card_as_tall_as_its_content.rs"]
mod a_column_of_cards_keeps_each_card_as_tall_as_its_content;
#[path = "a_callback_image_in_a_background_layer_is_drawn_for_the_layers_rect.rs"]
mod a_callback_image_in_a_background_layer_is_drawn_for_the_layers_rect;
#[path = "a_leather_background_is_lit_leather_over_its_whole_box.rs"]
mod a_leather_background_is_lit_leather_over_its_whole_box;
#[path = "a_stylesheet_focus_visible_rule_rings_only_a_keyboard_focus.rs"]
mod a_stylesheet_focus_visible_rule_rings_only_a_keyboard_focus;
#[path = "a_widget_focused_by_a_click_shows_no_focus_ring.rs"]
mod a_widget_focused_by_a_click_shows_no_focus_ring;
#[path = "a_pressed_app_button_sinks_its_curves_with_its_face.rs"]
mod a_pressed_app_button_sinks_its_curves_with_its_face;
#[path = "a_tab_bar_takes_the_style_it_is_given.rs"]
mod a_tab_bar_takes_the_style_it_is_given;
#[path = "a_widget_page_rebuilt_unchanged_costs_less_than_a_fresh_layout.rs"]
mod a_widget_page_rebuilt_unchanged_costs_less_than_a_fresh_layout;
#[path = "a_marker_stands_where_the_ground_shows_its_place.rs"]
mod a_marker_stands_where_the_ground_shows_its_place;
#[path = "a_closing_window_hands_its_app_threads_to_a_window_that_stays_open.rs"]
mod a_closing_window_hands_its_app_threads_to_a_window_that_stays_open;
#[path = "a_rebuild_after_a_runtime_style_write_compares_only_the_written_node.rs"]
mod a_rebuild_after_a_runtime_style_write_compares_only_the_written_node;
#[path = "thread_cpu_clock.rs"]
mod thread_cpu_clock;
#[path = "a_rebuild_draws_a_waiting_entrance_without_a_second_display_list.rs"]
mod a_rebuild_draws_a_waiting_entrance_without_a_second_display_list;
#[path = "a_picture_scaled_down_by_max_width_and_max_height_keeps_its_proportions.rs"]
mod a_picture_scaled_down_by_max_width_and_max_height_keeps_its_proportions;
#[path = "a_padded_full_width_button_fills_its_column_and_no_more.rs"]
mod a_padded_full_width_button_fills_its_column_and_no_more;
#[path = "a_material_is_lit_per_device_pixel.rs"]
mod a_material_is_lit_per_device_pixel;
#[path = "a_material_the_gpu_draws_is_never_black.rs"]
mod a_material_the_gpu_draws_is_never_black;
#[path = "a_window_is_lit_by_the_app_light.rs"]
mod a_window_is_lit_by_the_app_light;
#[path = "a_metal_reflects_the_desktop_and_a_bevel_follows_its_shape.rs"]
mod a_metal_reflects_the_desktop_and_a_bevel_follows_its_shape;
#[path = "calmet_ui_falls_back_per_code_point.rs"]
mod calmet_ui_falls_back_per_code_point;
#[path = "opentype_features_reach_the_shaper.rs"]
mod opentype_features_reach_the_shaper;
#[path = "small_capitals_are_synthesized_like_chrome.rs"]
mod small_capitals_are_synthesized_like_chrome;
#[path = "a_tracked_label_centres_once_its_last_tracking_is_given_back.rs"]
mod a_tracked_label_centres_once_its_last_tracking_is_given_back;
#[path = "line_clamp_ends_its_last_line_with_an_ellipsis.rs"]
mod line_clamp_ends_its_last_line_with_an_ellipsis;
#[path = "a_sticky_header_holds_while_its_list_scrolls.rs"]
mod a_sticky_header_holds_while_its_list_scrolls;
#[path = "a_drag_image_follows_the_pointer.rs"]
mod a_drag_image_follows_the_pointer;
#[path = "a_pane_and_the_ribbon_animate_their_size.rs"]
mod a_pane_and_the_ribbon_animate_their_size;
#[path = "tab_labels_sit_evenly_apart_in_every_tab_style.rs"]
mod tab_labels_sit_evenly_apart_in_every_tab_style;
#[path = "tab_buttons_are_22px_flora_buttons_in_a_28px_row.rs"]
mod tab_buttons_are_22px_flora_buttons_in_a_28px_row;
#[path = "a_ribbon_of_tab_buttons_is_one_leather_area_closed_by_a_golden_line.rs"]
mod a_ribbon_of_tab_buttons_is_one_leather_area_closed_by_a_golden_line;
#[path = "a_tab_bar_with_a_reveal_draws_no_tab_selected_while_its_panel_is_closed.rs"]
mod a_tab_bar_with_a_reveal_draws_no_tab_selected_while_its_panel_is_closed;
#[path = "a_painted_row_of_tab_buttons_edges_only_the_selected_one_in_gold_and_shows_the_stone.rs"]
mod a_painted_row_of_tab_buttons_edges_only_the_selected_one_in_gold_and_shows_the_stone;
#[path = "tab_buttons_and_leather_commands_answer_every_state.rs"]
mod tab_buttons_and_leather_commands_answer_every_state;
#[path = "a_pie_marker_paints_its_disc_and_wedge.rs"]
mod a_pie_marker_paints_its_disc_and_wedge;
#[path = "a_closing_window_never_waits_for_its_workers.rs"]
mod a_closing_window_never_waits_for_its_workers;
#[path = "an_accordion_tween_frame_builds_its_display_list_once.rs"]
mod an_accordion_tween_frame_builds_its_display_list_once;
#[path = "a_virtual_views_child_dom_lays_out_warm.rs"]
mod a_virtual_views_child_dom_lays_out_warm;
#[path = "a_workers_send_wakes_the_ui_thread.rs"]
mod a_workers_send_wakes_the_ui_thread;
#[path = "a_node_in_a_virtual_view_comes_in_with_its_animation.rs"]
mod a_node_in_a_virtual_view_comes_in_with_its_animation;
#[path = "a_layout_tween_frame_patches_its_nodes_compact_entry.rs"]
mod a_layout_tween_frame_patches_its_nodes_compact_entry;
#[path = "bold_text_in_a_face_without_a_bold_cut_is_drawn_bolder.rs"]
mod bold_text_in_a_face_without_a_bold_cut_is_drawn_bolder;
#[path = "a_background_image_is_sized_placed_and_repeated_as_css_says.rs"]
mod a_background_image_is_sized_placed_and_repeated_as_css_says;
#[path = "a_span_is_one_box_around_all_of_its_text.rs"]
mod a_span_is_one_box_around_all_of_its_text;
#[path = "a_parent_grows_with_its_restyled_child.rs"]
mod a_parent_grows_with_its_restyled_child;
#[path = "a_tweened_block_margin_moves_its_box_on_the_retained_tree.rs"]
mod a_tweened_block_margin_moves_its_box_on_the_retained_tree;
#[path = "a_superscript_rises_by_its_parent_inline_boxs_font_size.rs"]
mod a_superscript_rises_by_its_parent_inline_boxs_font_size;
#[path = "an_inline_boxs_edges_resolve_their_units_and_zoom.rs"]
mod an_inline_boxs_edges_resolve_their_units_and_zoom;
#[path = "an_inline_block_of_two_blocks_is_as_wide_as_the_wider_one.rs"]
mod an_inline_block_of_two_blocks_is_as_wide_as_the_wider_one;
#[path = "a_page_that_starts_inside_a_paragraph_names_its_text_node_and_byte.rs"]
mod a_page_that_starts_inside_a_paragraph_names_its_text_node_and_byte;
#[path = "a_font_registered_at_runtime_draws_the_text_that_names_it.rs"]
mod a_font_registered_at_runtime_draws_the_text_that_names_it;
#[path = "set_text_wraps_aligns_and_runs_right_to_left.rs"]
mod set_text_wraps_aligns_and_runs_right_to_left;
#[path = "focus_within_holds_on_every_ancestor_of_the_focused_node.rs"]
mod focus_within_holds_on_every_ancestor_of_the_focused_node;
#[path = "a_pseudo_class_on_an_ancestor_restyles_its_descendants.rs"]
mod a_pseudo_class_on_an_ancestor_restyles_its_descendants;
#[path = "before_and_after_generate_content.rs"]
mod before_and_after_generate_content;
#[path = "inline_list_items_carry_their_marker.rs"]
mod inline_list_items_carry_their_marker;
#[path = "an_svg_stroke_without_a_width_is_one_unit_wide.rs"]
mod an_svg_stroke_without_a_width_is_one_unit_wide;
#[path = "a_span_broken_around_a_block_draws_its_edges_on_its_first_and_last_part.rs"]
mod a_span_broken_around_a_block_draws_its_edges_on_its_first_and_last_part;
#[path = "a_relayout_that_changes_nothing_takes_the_retained_tree.rs"]
mod a_relayout_that_changes_nothing_takes_the_retained_tree;
#[path = "a_disabled_command_on_the_leather_has_grey_words_and_no_gold.rs"]
mod a_disabled_command_on_the_leather_has_grey_words_and_no_gold;
#[path = "a_virtual_views_child_dom_that_shrinks_lays_out_from_its_own_cache.rs"]
mod a_virtual_views_child_dom_that_shrinks_lays_out_from_its_own_cache;
#[path = "a_material_is_drawn_only_when_what_it_is_drawn_from_changes.rs"]
mod a_material_is_drawn_only_when_what_it_is_drawn_from_changes;
#[path = "a_cursor_over_the_leather_ribbon_costs_a_cpu_frame_nothing.rs"]
mod a_cursor_over_the_leather_ribbon_costs_a_cpu_frame_nothing;
#[path = "a_seek_bars_hover_tip_shows_while_the_pointer_is_over_its_trough.rs"]
mod a_seek_bars_hover_tip_shows_while_the_pointer_is_over_its_trough;
#[path = "common/calmet_lines.rs"]
mod calmet_lines;
#[path = "a_hyphenated_word_breaks_where_its_dictionary_breaks_it.rs"]
mod a_hyphenated_word_breaks_where_its_dictionary_breaks_it;
#[path = "a_word_beside_punctuation_breaks_where_the_bare_word_breaks.rs"]
mod a_word_beside_punctuation_breaks_where_the_bare_word_breaks;
#[path = "a_word_with_a_soft_hyphen_breaks_only_at_its_soft_hyphen.rs"]
mod a_word_with_a_soft_hyphen_breaks_only_at_its_soft_hyphen;
#[path = "a_balanced_paragraph_fits_wherever_the_wrapped_one_fits.rs"]
mod a_balanced_paragraph_fits_wherever_the_wrapped_one_fits;
#[path = "a_line_broken_at_a_soft_hyphen_ends_in_a_hyphen.rs"]
mod a_line_broken_at_a_soft_hyphen_ends_in_a_hyphen;
#[path = "a_line_breaks_after_a_hyphen_and_not_at_a_solidus.rs"]
mod a_line_breaks_after_a_hyphen_and_not_at_a_solidus;
#[path = "an_edit_re_wraps_its_paragraph_as_a_fresh_layout_does.rs"]
mod an_edit_re_wraps_its_paragraph_as_a_fresh_layout_does;
#[path = "a_hyphenated_words_min_content_is_its_widest_fragment_with_its_hyphen.rs"]
mod a_hyphenated_words_min_content_is_its_widest_fragment_with_its_hyphen;
#[path = "an_edit_in_a_vertical_paragraph_lays_out_as_a_fresh_layout_does.rs"]
mod an_edit_in_a_vertical_paragraph_lays_out_as_a_fresh_layout_does;
#[path = "an_edit_in_a_bidi_paragraph_lays_out_as_a_fresh_layout_does.rs"]
mod an_edit_in_a_bidi_paragraph_lays_out_as_a_fresh_layout_does;
#[path = "an_edit_before_an_inline_block_moves_it_as_a_fresh_layout_does.rs"]
mod an_edit_before_an_inline_block_moves_it_as_a_fresh_layout_does;
#[path = "an_edit_keeps_the_generated_content_of_its_paragraph.rs"]
mod an_edit_keeps_the_generated_content_of_its_paragraph;
#[path = "an_edit_replacing_a_letter_lays_out_as_a_fresh_layout_does.rs"]
mod an_edit_replacing_a_letter_lays_out_as_a_fresh_layout_does;
#[path = "an_edit_keeps_an_empty_inline_box_with_edges.rs"]
mod an_edit_keeps_an_empty_inline_box_with_edges;
#[path = "an_edit_in_an_svg_text_lays_it_out_at_its_svgs_scale.rs"]
mod an_edit_in_an_svg_text_lays_it_out_at_its_svgs_scale;
#[path = "an_edit_in_a_shrink_to_fit_editable_lays_it_out_at_its_fresh_width.rs"]
mod an_edit_in_a_shrink_to_fit_editable_lays_it_out_at_its_fresh_width;
#[path = "a_justified_line_with_letter_or_word_spacing_ends_on_its_box_edge.rs"]
mod a_justified_line_with_letter_or_word_spacing_ends_on_its_box_edge;
#[path = "a_paragraph_starting_with_a_word_another_paragraph_has_after_an_inline_draws_its_text.rs"]
mod a_paragraph_starting_with_a_word_another_paragraph_has_after_an_inline_draws_its_text;
#[path = "an_inline_block_inside_a_word_is_never_lost_to_hyphenation.rs"]
mod an_inline_block_inside_a_word_is_never_lost_to_hyphenation;
#[path = "common/paged_payload.rs"]
mod paged_payload;
#[path = "a_superscript_and_a_subscript_are_drawn_off_the_baseline_in_the_pdf_payload.rs"]
mod a_superscript_and_a_subscript_are_drawn_off_the_baseline_in_the_pdf_payload;
#[path = "a_balanced_paragraph_spaces_its_letters_and_words_as_any_paragraph.rs"]
mod a_balanced_paragraph_spaces_its_letters_and_words_as_any_paragraph;
#[path = "a_virtual_view_follows_its_windows_mode.rs"]
mod a_virtual_view_follows_its_windows_mode;
#[path = "focus_within_reaches_the_host_of_a_virtual_view.rs"]
mod focus_within_reaches_the_host_of_a_virtual_view;
#[path = "a_card_that_faded_into_its_hover_look_drops_it_with_the_pointer.rs"]
mod a_card_that_faded_into_its_hover_look_drops_it_with_the_pointer;
#[path = "a_row_as_wide_as_its_content_counts_the_items_that_start_from_nothing.rs"]
mod a_row_as_wide_as_its_content_counts_the_items_that_start_from_nothing;
#[path = "a_mail_wider_than_its_pane_scrolls_sideways_and_shows_it.rs"]
mod a_mail_wider_than_its_pane_scrolls_sideways_and_shows_it;
#[path = "a_block_that_is_not_stretched_is_as_wide_as_its_content.rs"]
mod a_block_that_is_not_stretched_is_as_wide_as_its_content;
#[path = "a_box_as_tall_as_its_content_has_room_for_the_bar_at_its_foot.rs"]
mod a_box_as_tall_as_its_content_has_room_for_the_bar_at_its_foot;
#[path = "a_box_with_a_stable_gutter_keeps_its_content_still.rs"]
mod a_box_with_a_stable_gutter_keeps_its_content_still;
#[path = "a_descendant_restyled_by_its_ancestors_hover_fades.rs"]
mod a_descendant_restyled_by_its_ancestors_hover_fades;
#[path = "a_laid_out_tree_is_shared_with_the_layout_cache.rs"]
mod a_laid_out_tree_is_shared_with_the_layout_cache;
#[path = "closing_the_last_window_never_waits_for_its_workers.rs"]
mod closing_the_last_window_never_waits_for_its_workers;
#[path = "a_css_wide_keyword_resolves_on_every_property.rs"]
mod a_css_wide_keyword_resolves_on_every_property;
#[path = "a_state_rule_wins_only_where_the_cascade_ranks_it.rs"]
mod a_state_rule_wins_only_where_the_cascade_ranks_it;
#[path = "an_appended_dom_keeps_its_stylesheet.rs"]
mod an_appended_dom_keeps_its_stylesheet;
#[path = "an_inline_flow_root_list_item_is_an_inline_block_with_a_marker.rs"]
mod an_inline_flow_root_list_item_is_an_inline_block_with_a_marker;
#[path = "a_rebuild_compares_a_changed_container_alone_by_its_own_types.rs"]
mod a_rebuild_compares_a_changed_container_alone_by_its_own_types;
#[path = "a_flex_gap_in_em_is_that_many_font_sizes.rs"]
mod a_flex_gap_in_em_is_that_many_font_sizes;
#[path = "one_counter_property_names_several_counters.rs"]
mod one_counter_property_names_several_counters;
#[path = "the_quotes_property_picks_the_quotation_marks.rs"]
mod the_quotes_property_picks_the_quotation_marks;
#[path = "the_search_hint_lies_inside_the_address_bars_search_box_in_every_theme.rs"]
mod the_search_hint_lies_inside_the_address_bars_search_box_in_every_theme;
#[path = "the_system_ui_font_is_looked_for_where_text_looks_for_it.rs"]
mod the_system_ui_font_is_looked_for_where_text_looks_for_it;
#[path = "a_narrow_settings_window_keeps_every_control_whole_and_inside.rs"]
mod a_narrow_settings_window_keeps_every_control_whole_and_inside;
#[path = "a_string_list_style_type_is_the_marker.rs"]
mod a_string_list_style_type_is_the_marker;
#[path = "a_node_inserted_at_runtime_gets_its_generated_content.rs"]
mod a_node_inserted_at_runtime_gets_its_generated_content;
#[path = "a_marker_rule_styles_the_list_items_marker.rs"]
mod a_marker_rule_styles_the_list_items_marker;
#[path = "background_origin_places_the_image_in_its_box.rs"]
mod background_origin_places_the_image_in_its_box;
#[path = "a_scrolling_view_keeps_its_rows_when_its_box_gets_shorter.rs"]
mod a_scrolling_view_keeps_its_rows_when_its_box_gets_shorter;
#[path = "a_restyle_that_starts_many_fades_rebuilds_the_cascade_once.rs"]
mod a_restyle_that_starts_many_fades_rebuilds_the_cascade_once;
#[path = "a_resize_that_crosses_no_breakpoint_restyles_nothing.rs"]
mod a_resize_that_crosses_no_breakpoint_restyles_nothing;
#[path = "a_change_inside_a_transformed_box_is_damaged_where_it_is_painted.rs"]
mod a_change_inside_a_transformed_box_is_damaged_where_it_is_painted;
#[path = "a_box_that_pushes_a_list_down_sends_assistive_technology_one_node.rs"]
mod a_box_that_pushes_a_list_down_sends_assistive_technology_one_node;
#[path = "a_background_colour_fade_is_a_property_not_a_display_list.rs"]
mod a_background_colour_fade_is_a_property_not_a_display_list;
#[path = "an_incremental_cpu_frame_matches_a_full_redraw.rs"]
mod an_incremental_cpu_frame_matches_a_full_redraw;
#[path = "a_card_leaving_a_transformed_column_starts_where_it_was_painted.rs"]
mod a_card_leaving_a_transformed_column_starts_where_it_was_painted;
#[path = "a_box_sliding_inside_a_transformed_column_is_repainted_where_it_is.rs"]
mod a_box_sliding_inside_a_transformed_column_is_repainted_where_it_is;
#[path = "a_fixed_size_pane_keeps_its_width_through_a_resize.rs"]
mod a_fixed_size_pane_keeps_its_width_through_a_resize;
#[path = "a_hover_that_moves_no_text_style_keeps_the_labels_shaped.rs"]
mod a_hover_that_moves_no_text_style_keeps_the_labels_shaped;
#[path = "a_height_tween_re_emits_its_box_not_what_it_holds.rs"]
mod a_height_tween_re_emits_its_box_not_what_it_holds;
#[path = "a_growing_ribbon_lays_out_only_the_boxes_it_resizes.rs"]
mod a_growing_ribbon_lays_out_only_the_boxes_it_resizes;
#[path = "a_measured_label_flows_its_text_only_at_a_new_width.rs"]
mod a_measured_label_flows_its_text_only_at_a_new_width;
#[path = "a_label_re_wraps_when_a_line_breaking_style_it_inherits_changes.rs"]
mod a_label_re_wraps_when_a_line_breaking_style_it_inherits_changes;
#[path = "a_block_lays_its_lines_out_again_when_a_style_it_inherits_moves_them.rs"]
mod a_block_lays_its_lines_out_again_when_a_style_it_inherits_moves_them;
#[path = "a_paragraph_hyphenates_again_when_its_language_changes.rs"]
mod a_paragraph_hyphenates_again_when_its_language_changes;
#[path = "an_anonymous_block_around_other_words_is_laid_out_anew.rs"]
mod an_anonymous_block_around_other_words_is_laid_out_anew;
#[path = "a_row_of_words_that_gets_a_block_becomes_a_stack.rs"]
mod a_row_of_words_that_gets_a_block_becomes_a_stack;
#[path = "the_words_beside_a_check_box_stay_when_the_page_above_them_changes.rs"]
mod the_words_beside_a_check_box_stay_when_the_page_above_them_changes;
#[path = "an_svg_with_absurd_geometry_renders_in_bounded_time.rs"]
mod an_svg_with_absurd_geometry_renders_in_bounded_time;
#[path = "an_arabic_letter_keeps_its_dots_and_marks.rs"]
mod an_arabic_letter_keeps_its_dots_and_marks;
#[path = "a_dotted_circle_the_shaper_inserts_stands_for_no_text.rs"]
mod a_dotted_circle_the_shaper_inserts_stands_for_no_text;
#[path = "a_vowel_sign_in_two_parts_is_shaped_around_its_consonant.rs"]
mod a_vowel_sign_in_two_parts_is_shaped_around_its_consonant;
#[path = "arabic_marks_are_reordered_before_shaping.rs"]
mod arabic_marks_are_reordered_before_shaping;
#[path = "a_right_to_left_paragraph_breaks_its_lines_in_reading_order.rs"]
mod a_right_to_left_paragraph_breaks_its_lines_in_reading_order;
#[path = "a_noncharacter_in_html_text_keeps_its_page.rs"]
mod a_noncharacter_in_html_text_keeps_its_page;
#[path = "typed_and_pasted_text_is_read_by_the_input_rule.rs"]
mod typed_and_pasted_text_is_read_by_the_input_rule;
#[path = "an_attribute_change_lays_out_like_a_fresh_window.rs"]
mod an_attribute_change_lays_out_like_a_fresh_window;
#[path = "every_attribute_the_layout_reads_is_a_row_of_its_table.rs"]
mod every_attribute_the_layout_reads_is_a_row_of_its_table;
#[path = "a_text_in_a_generic_family_is_drawn_in_a_face_that_has_its_letters.rs"]
mod a_text_in_a_generic_family_is_drawn_in_a_face_that_has_its_letters;
#[path = "a_rebuild_that_changes_who_listens_hits_and_tags_like_a_fresh_window.rs"]
mod a_rebuild_that_changes_who_listens_hits_and_tags_like_a_fresh_window;
#[path = "common/mono_lines.rs"]
mod mono_lines;
#[path = "a_line_keeps_off_an_exclusion_over_its_whole_height.rs"]
mod a_line_keeps_off_an_exclusion_over_its_whole_height;
#[path = "a_shape_inside_frame_holds_its_text_inside_the_shape.rs"]
mod a_shape_inside_frame_holds_its_text_inside_the_shape;
#[path = "a_frames_last_line_ends_inside_the_frame.rs"]
mod a_frames_last_line_ends_inside_the_frame;
#[path = "a_shapes_lengths_are_measured_against_its_box.rs"]
mod a_shapes_lengths_are_measured_against_its_box;
#[path = "a_line_beside_a_hole_breaks_on_each_side_of_it.rs"]
mod a_line_beside_a_hole_breaks_on_each_side_of_it;
#[path = "a_floats_shape_outside_shapes_the_text_beside_it.rs"]
mod a_floats_shape_outside_shapes_the_text_beside_it;
#[path = "a_shape_margin_grows_the_float_area.rs"]
mod a_shape_margin_grows_the_float_area;
#[path = "a_text_column_keeps_off_the_exclusions_in_it.rs"]
mod a_text_column_keeps_off_the_exclusions_in_it;
#[path = "a_paragraph_split_across_frames_reads_as_one.rs"]
mod a_paragraph_split_across_frames_reads_as_one;
#[path = "a_break_that_is_no_page_break_starts_no_page.rs"]
mod a_break_that_is_no_page_break_starts_no_page;
#[path = "a_named_flow_runs_through_its_regions.rs"]
mod a_named_flow_runs_through_its_regions;
#[path = "a_right_to_left_initial_letter_stands_at_the_right.rs"]
mod a_right_to_left_initial_letter_stands_at_the_right;
#[path = "a_column_full_paragraph_runs_on_into_overflow_columns.rs"]
mod a_column_full_paragraph_runs_on_into_overflow_columns;
#[path = "a_paragraph_away_from_floats_breaks_across_columns.rs"]
mod a_paragraph_away_from_floats_breaks_across_columns;
#[path = "balanced_text_columns_balance_their_heights.rs"]
mod balanced_text_columns_balance_their_heights;
#[path = "an_exclusion_box_shapes_the_lines_of_the_regions_under_it.rs"]
mod an_exclusion_box_shapes_the_lines_of_the_regions_under_it;
#[path = "a_sidebar_follows_the_title_bar_area.rs"]
mod a_sidebar_follows_the_title_bar_area;
#[path = "a_toggled_class_keeps_the_nodes_state_and_focus.rs"]
mod a_toggled_class_keeps_the_nodes_state_and_focus;
#[path = "a_class_swap_applies_the_rules_of_the_new_class.rs"]
mod a_class_swap_applies_the_rules_of_the_new_class;
#[path = "a_scrollbar_fades_by_the_fade_css_of_its_box.rs"]
mod a_scrollbar_fades_by_the_fade_css_of_its_box;
#[path = "a_line_before_a_forced_break_is_not_justified.rs"]
mod a_line_before_a_forced_break_is_not_justified;
#[path = "ignored_tests_are_conditional_and_say_why.rs"]
mod ignored_tests_are_conditional_and_say_why;
#[path = "a_typed_field_keeps_laying_out_when_the_page_shrinks_before_it.rs"]
mod a_typed_field_keeps_laying_out_when_the_page_shrinks_before_it;
#[path = "a_rotated_window_paints_its_canvas_across_its_new_width.rs"]
mod a_rotated_window_paints_its_canvas_across_its_new_width;
#[path = "a_gpu_frame_is_put_on_the_frame_report_with_what_it_drew.rs"]
mod a_gpu_frame_is_put_on_the_frame_report_with_what_it_drew;
#[path = "the_gesture_config_is_one_struct_a_shell_sets_and_the_engine_keeps_usable.rs"]
mod the_gesture_config_is_one_struct_a_shell_sets_and_the_engine_keeps_usable;
#[path = "a_touch_the_system_cancelled_fires_no_click_no_long_press_no_drag.rs"]
mod a_touch_the_system_cancelled_fires_no_click_no_long_press_no_drag;
#[path = "the_system_gesture_regions_and_the_rects_an_app_excludes.rs"]
mod the_system_gesture_regions_and_the_rects_an_app_excludes;
#[path = "the_thread_that_asked_for_a_layout_pass_is_named.rs"]
mod the_thread_that_asked_for_a_layout_pass_is_named;
#[path = "a_step_of_text_editing_builds_no_list_of_the_page.rs"]
mod a_step_of_text_editing_builds_no_list_of_the_page;
#[path = "every_css_string_of_the_widget_family_keeps_all_its_declarations.rs"]
mod every_css_string_of_the_widget_family_keeps_all_its_declarations;
#[path = "an_edit_of_text_paints_only_the_boxes_it_changed.rs"]
mod an_edit_of_text_paints_only_the_boxes_it_changed;
#[path = "the_keyboard_never_covers_the_focused_field_of_a_scrolling_page.rs"]
mod the_keyboard_never_covers_the_focused_field_of_a_scrolling_page;
#[path = "a_window_that_resizes_by_the_keyboard_ends_its_root_above_it.rs"]
mod a_window_that_resizes_by_the_keyboard_ends_its_root_above_it;
#[path = "a_caret_that_follows_typing_stays_above_the_keyboard.rs"]
mod a_caret_that_follows_typing_stays_above_the_keyboard;
#[path = "a_caret_in_a_view_stays_above_the_keyboard.rs"]
mod a_caret_in_a_view_stays_above_the_keyboard;
#[path = "a_pill_the_scrolled_strip_shows_leaves_a_page_that_scrolls_sideways_alone.rs"]
mod a_pill_the_scrolled_strip_shows_leaves_a_page_that_scrolls_sideways_alone;
#[path = "the_ellipsis_does_not_lie_over_the_letter_it_follows.rs"]
mod the_ellipsis_does_not_lie_over_the_letter_it_follows;
#[path = "a_commit_of_text_into_a_field_is_cut_at_the_limit.rs"]
mod a_commit_of_text_into_a_field_is_cut_at_the_limit;
#[path = "on_a_screen_the_optical_size_is_drawn_at_the_nearest_step.rs"]
mod on_a_screen_the_optical_size_is_drawn_at_the_nearest_step;
#[path = "a_box_that_scrolls_its_own_text_shows_the_text_it_scrolled_to.rs"]
mod a_box_that_scrolls_its_own_text_shows_the_text_it_scrolled_to;
#[path = "a_widget_hugs_its_content_or_fills_its_parent_as_its_kind_says.rs"]
mod a_widget_hugs_its_content_or_fills_its_parent_as_its_kind_says;
#[path = "a_list_cell_runs_the_height_of_its_row_and_stands_under_its_title.rs"]
mod a_list_cell_runs_the_height_of_its_row_and_stands_under_its_title;
#[path = "a_stepper_connector_meets_the_next_one_at_the_cell_edge.rs"]
mod a_stepper_connector_meets_the_next_one_at_the_cell_edge;
#[path = "a_length_of_the_window_is_the_same_in_every_layout.rs"]
mod a_length_of_the_window_is_the_same_in_every_layout;
#[path = "text_in_a_unit_of_the_window_grows_with_it.rs"]
mod text_in_a_unit_of_the_window_grows_with_it;
#[path = "a_scroll_box_reaches_what_overflows_out_of_its_children.rs"]
mod a_scroll_box_reaches_what_overflows_out_of_its_children;
