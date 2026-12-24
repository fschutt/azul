//! Built-in widgets for the Azul GUI system

use azul_css::system::DarkLightMode;
/// Implements `Display, Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Hash`
/// for a Callback with a `.cb` field.
///
/// This is necessary to work around for <https://github.com/rust-lang/rust/issues/54508>
///
/// # Host-invoker plumbing for managed-FFI bindings
///
/// Widget callbacks have varying shapes — some are
/// `(RefAny, CallbackInfo) -> Update` (Button), others add a state
/// struct (CheckBox/Tab/etc.), a few have two extras (`ListView`). The
/// macro therefore does **not** auto-emit an `impl_managed_callback!`
/// invocation; per-widget files apply it themselves with the right
/// extras list. The base invocation still produces the standard
/// `Display`/`Debug`/`Clone`/`From<CallbackType>`/`From<Callback>` impls
/// that all widget callbacks share.
#[macro_export]
macro_rules! impl_widget_callback {
    (
        $callback_wrapper:ident,
        $option_callback_wrapper:ident,
        $callback_value:ident,
        $callback_ty:ident
    ) => {
        #[derive(Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
        #[repr(C)]
        pub struct $callback_wrapper {
            pub refany: azul_core::refany::RefAny,
            pub callback: $callback_value,
        }

        #[repr(C)]
        pub struct $callback_value {
            pub cb: $callback_ty,
            /// For FFI: stores the foreign callable (e.g., `PyFunction`)
            /// Native Rust code sets this to None
            pub ctx: azul_core::refany::OptionRefAny,
        }

        azul_css::impl_option!(
            $callback_wrapper,
            $option_callback_wrapper,
            copy = false,
            [Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash]
        );

        impl $callback_value {
            /// Create a new callback with just a function pointer (for native Rust code)
            pub fn create<I: Into<$callback_value>>(cb: I) -> $callback_value {
                cb.into()
            }
        }

        impl $callback_wrapper {
            /// The hook a widget stores: `callback`, called with `refany`.
            /// What the widgets' `with_on_*(data, callback)` setters build,
            /// for a field that takes a ready hook (a `StatusBarZoom`
            /// button, a `RibbonGroup` launcher) - no caller needs to fill
            /// the callback's foreign-callable slot by hand.
            pub fn create<I: Into<$callback_value>>(
                refany: azul_core::refany::RefAny,
                callback: I,
            ) -> $callback_wrapper {
                $callback_wrapper {
                    refany,
                    callback: callback.into(),
                }
            }
        }

        impl ::core::fmt::Display for $callback_value {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                write!(f, "{:?}", self)
            }
        }

        impl ::core::fmt::Debug for $callback_value {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                let callback = stringify!($callback_value);
                write!(f, "{} @ 0x{:x}", callback, self.cb as *const () as usize)
            }
        }

        impl Clone for $callback_value {
            fn clone(&self) -> Self {
                $callback_value {
                    cb: self.cb.clone(),
                    ctx: self.ctx.clone(),
                }
            }
        }

        impl core::hash::Hash for $callback_value {
            fn hash<H>(&self, state: &mut H)
            where
                H: ::core::hash::Hasher,
            {
                state.write_usize(self.cb as *const () as usize);
            }
        }

        impl PartialEq for $callback_value {
            fn eq(&self, rhs: &Self) -> bool {
                self.cb as *const () as usize == rhs.cb as usize
            }
        }

        impl PartialOrd for $callback_value {
            fn partial_cmp(&self, other: &Self) -> Option<::core::cmp::Ordering> {
                // Defer to Ord below: the two bodies were identical, and one
                // copy per widget callback type is 55 chances to diverge.
                Some(self.cmp(other))
            }
        }

        impl Ord for $callback_value {
            fn cmp(&self, other: &Self) -> ::core::cmp::Ordering {
                (self.cb as *const () as usize).cmp(&(other.cb as usize))
            }
        }

        impl Eq for $callback_value {}

        /// Allow creating callback from a raw function pointer
        /// Sets callable to None (for native Rust/C usage)
        impl From<$callback_ty> for $callback_value {
            fn from(cb: $callback_ty) -> $callback_value {
                $callback_value {
                    cb,
                    ctx: azul_core::refany::OptionRefAny::None,
                }
            }
        }

        /// Allow creating widget callback from a generic Callback
        /// This enables Python/FFI code to pass generic callbacks to widget methods
        impl From<$crate::callbacks::Callback> for $callback_value {
            // transmute target ($callback_value's cb fn-ptr type) varies per macro
            // instantiation, so an explicit annotation can't be written generically here.
            #[allow(clippy::missing_transmute_annotations, clippy::useless_transmute)]
            fn from(cb: $crate::callbacks::Callback) -> $callback_value {
                $callback_value {
                    cb: unsafe { core::mem::transmute(cb.cb) },
                    ctx: cb.ctx,
                }
            }
        }
    };
}

/// Accordion / expander widget.
///
/// One or more collapsible titled sections; see `accordion.rs`.
pub mod accordion;
/// Address bar widget.
///
/// A file manager's Back / Forward / Up, path trail, Refresh and search box;
/// see `address_bar.rs`.
pub mod address_bar;
/// Alert / banner widget.
///
/// A coloured inline message box with an optional dismissible close button; see `alert.rs`.
pub mod alert;
/// Avatar widget.
///
/// A circular image/initials badge (stateless); see `avatar.rs`.
pub mod avatar;
/// Office-style backstage view (the full-window "FILE" screen): accent nav
/// column + back ring + app-provided pane content. the Office-2013-era look look by default;
/// pairs with the ribbon's `RibbonAppButton`. See `backstage.rs`.
pub mod backstage;
/// Badge widget.
///
/// A small rounded count/status pill (stateless); see `badge.rs`.
pub mod badge;
/// Bottom sheet widget.
///
/// A panel that floats over the lower part of its container (an overlay, not a split) and is
/// dragged between detents - collapsed, peek, half, full - by its grip, a tap on it or the keys
/// on it: a map's place card and results, a code editor's terminal panel; see `bottom_sheet.rs`.
pub mod bottom_sheet;
/// Detents: the pure part of a pane that rests at a few heights (collapsed, peek, half, full) - the heights, where a drag
/// settles, what the keys on a grip do - shared by the bottom sheet and the Preview's bottom pane; see `detents.rs`.
pub mod detents;
/// Breadcrumb widget.
///
/// A horizontal trail of clickable crumb links separated by "/", ending in the current
/// (non-clickable) page; see `breadcrumb.rs`.
pub mod breadcrumb;
/// Button widget
pub mod button;
/// Camera-preview widget (P6) — a "dumb widget" owning a background capture
/// thread + a GL-texture ImageRef; no camera logic in core.
///
/// Same RefAny-
/// dataset + merge-callback design as the map widget. See `camera.rs`.
pub mod camera;
/// Shared core for the video-ish widgets (camera/screencap/video): the
/// `VideoFrame` type + the GL-texture `present_frame` writeback.
///
/// See
/// `capture_common.rs`.
pub mod capture_common;
/// Card container widget.
///
/// Elevated/bordered content box (no title); see `card.rs`.
pub mod card;
/// Checkbox widget
pub mod check_box;
/// Chip / tag widget.
///
/// A compact rounded pill with a label + optional removable "x" (stateful when removable, mirrors
/// alert's dismiss); see `chip.rs`.
pub mod chip;
/// Box displaying a color with a callback for value changes
pub mod color_input;
/// Combobox widget.
///
/// An editable text field with a click-toggled drop-down list of options (drop_down's select +
/// text_input's editable field); see `combobox.rs`.
pub mod combobox;
/// Calendar date picker widget.
///
/// A month header (‹ / `Month YYYY` / ›) above a weekday-labelled 7-column day grid computed from
/// real calendar math; clicking a day selects + restyles it (segmented-style), and the per-cell day
/// number is carried drop_down-style. Month nav fires on_change but cannot rebuild the grid
/// in-widget (prominent module TODO2); see `date_picker.rs`.
pub mod date_picker;
/// `<input type=datetime-local>`: a `DatePicker` and a `TimePicker` composed
/// into one control with one combined state; see `datetime_local.rs`.
pub mod datetime_local;
/// Details pane widget.
///
/// A file manager's description of the selected item: icon, name, kind and
/// key / value rows; see `details_pane.rs`.
pub mod details_pane;
/// Dialog widget: HTML `<dialog>` semantics (`show` / `show_modal` / `close`,
/// `returnValue`, a cancelable `cancel`, `closedby`, focus in and back, a
/// modal `::backdrop` in the top layer) on a `<transient-window>`. Popover
/// and Modal are front-ends over it; see `dialog.rs`.
pub mod dialog;
/// Divider / separator rule widget (horizontal or vertical).
///
/// See `divider.rs`.
pub mod divider;
/// Drop-down select widget
pub mod drop_down;
/// File input widget
pub mod file_input;
/// `<form>`: a container whose submit collects its NAMED controls into a
/// `FormData` for the app and whose reset restores their initial values;
/// submit / reset / image buttons act on it. See `form.rs`.
pub mod form;
/// Frame container widget
pub mod frame;
/// Info bar widget.
///
/// The notice strip across the top of a mail's reading pane: a glyph, a line
/// of text and an action link (Outlook's blue "i" bar); see `info_bar.rs`.
pub mod info_bar;
/// Label widget (centered text)
pub mod label;
/// List view widget
pub mod list_view;
/// Map widget — MVT tile + MapCSS → SVG → DOM (AzulMaps goal app, P3).
///
/// Cache lives in a dataset RefAny owned by a merge callback so it
/// survives relayout. See `layout/src/widgets/map.rs` for the design.
pub mod map;
/// Built-in map themes (vendored `MapCSS` palettes, see the file header for licences).
pub mod map_themes;
/// Software menu-bar widget (Linux fallback when there is no native global menu).
///
/// Renders a window's `Menu` as a horizontal bar; items open dropdowns via the
/// unified `WindowPosition::RelativeToParentWindow` popup path.
pub mod menubar;
/// Summary list widget (was `SummaryList`).
///
/// A mail window's middle pane, a notes app's note list: a search row, the
/// sort header and the virtualised, grouped rows; see `summary_list.rs`.
pub mod summary_list;
/// Microphone-capture widget (P7) — same "dumb widget" architecture as the
/// capture widgets, audio instead of video (no GL): a background thread feeds
/// each `AudioFrame` to the user's `on_frame` hook.
///
/// See `microphone.rs`.
pub mod microphone;
/// Modal widget.
///
/// HTML `showModal()`: a titled panel over a dimmed backdrop covering the window, Escape closes
/// it; a front-end over `dialog`; see `modal.rs`.
pub mod modal;
/// Node graph widget
pub mod node_graph;
/// Same as text input, but only allows numeric input
pub mod number_input;
/// Pagination widget.
///
/// A `Prev` / page-numbers / `Next` page navigator with an active-page restyle (segmented-style);
/// see `pagination.rs`.
pub mod pagination;
/// Popover widget.
///
/// HTML `popover="auto"`: a floating panel holding arbitrary content, shown below its anchor on
/// a click and light-dismissed; a front-end over `dialog`; see `popover.rs`.
pub mod popover;
/// Progress bar widget
pub mod progressbar;
/// Office-style title band with a Quick Access Toolbar (save/undo/redo),
/// centered title and window buttons, drawn as DOM. the Office-2013-era look look by
/// default; use `titlebar` instead for native-caption windows. See
/// `quick_access.rs`.
pub mod quick_access;
/// Radio-group widget.
///
/// Vertical/horizontal group of mutually-exclusive options (exactly one selected) with a circular
/// indicator; see `radio_group.rs`.
pub mod radio_group;
/// Reading pane widget.
///
/// A mail window's open message: header, notice strip, fields,
/// attachments, the body on paper and the people footer; see
/// `reading_pane.rs`.
pub mod reading_pane;
/// Ribbon widget
pub mod ribbon;
/// Ribbon file menu widget.
///
/// Windows 8 Explorer's File menu: the drop-down the ribbon's File tab opens
/// (a "mini backstage" in a transient window) - commands with large icons,
/// their sub-commands and the frequent places with pins; see
/// `ribbon_file_menu.rs`.
pub mod ribbon_file_menu;
/// WAI-ARIA "roving tabindex" shared by the composite widgets (radio group,
/// segmented control, tabs, list view, tree view, date grid): one Tab stop per
/// group, arrow keys move within it; see `roving.rs`.
pub(crate) mod roving;
pub(crate) mod ua_layout;
/// Screen-capture widget (P6) — identical "dumb widget" architecture to the
/// camera widget, capturing a display/window instead.
///
/// See `screencap.rs`.
pub mod screencap;
/// The app shells: the eleven window layouts the Azlin apps share
/// (OfficeShell, the navigation pane, the command palette, S1..S11) in one
/// Office-like design; see `shells/mod.rs`. Their own api.json module,
/// `shells`, apart from the smaller widgets.
pub mod shells;
/// Segmented control widget.
///
/// Joined row of mutually-exclusive buttons; see `segmented.rs`.
pub mod segmented;
/// Slider / range widget.
///
/// Draggable thumb on a track → numeric value; see `slider.rs`.
pub mod slider;
/// Spinner / activity widget.
///
/// A static indeterminate busy ring (stateless; no animation — see the file's PARTIAL/TODO2 note);
/// see `spinner.rs`.
pub mod spinner;
/// Split-pane / splitter widget.
///
/// A two-pane (horizontal/vertical) container with a draggable divider that live-resizes the panes
/// via `set_css_property` (the frame two-box layout + the map/slider pointer-drag state machine);
/// see `split_pane.rs`.
pub mod split_pane;
/// Office-style status bar: left text segments, view switcher, zoom cluster
/// (embeds the `slider` widget). the Office-2013-era look look by default. See `statusbar.rs`.
pub mod statusbar;
/// Stepper / wizard widget.
///
/// A horizontal numbered-step progress indicator with connector lines and an accent/muted restyle
/// on step change (segmented-style + progressbar-style filled connector); see `stepper.rs`.
pub mod stepper;
/// Switch / toggle widget.
///
/// Boolean on/off with a sliding knob; see `switch.rs`.
pub mod switch;
/// Tab container widgets
pub mod tabs;
/// Pie marker widget.
///
/// How far something has got (a sync, a drive's fullness) as an 11px disc
/// with a wedge, coloured by what the number means, breathing while busy,
/// in a 15 x 25 hit area that is a button; see `pie_marker.rs`.
pub mod pie_marker;
/// Where the pointer is while a drag runs: the position of a finger or the mouse in the window, where a node is drawn, the
/// widget's root from a node of it; what the drags of the sidebar family share; see `pointer.rs`.
pub(crate) mod pointer;
/// The numbers of the sidebar family.
///
/// How wide the left sidebar is in each state (rail, expanded, 16 px handle), how a phone's
/// drawer pushes the main view aside, the OS window controls' room, the Preview's limits and
/// where its pane settles, as plain functions with their tests; see `sidebar_layout.rs`.
pub mod sidebar_layout;
/// The standard Sidebar: the full-height left column every heavy app shares.
///
/// Sections with small titles, rows (icon, label, count, disclosure triangles, a selected row as a
/// rounded highlight), a status slot (pies, badges) with a short popover above the toggle, an
/// 18 px icon rail as its collapsed state (navigation icons at the top, the app's quick-access
/// buttons at the bottom), a 16 px handle, and on a phone a drawer that pushes the main view
/// aside; see `sidebar.rs`.
pub mod sidebar;
/// The Preview: one widget with two docks.
///
/// Opt-in. Docked at the right below the tab ribbon on a desktop (resized by dragging its left
/// border), at the bottom on a phone as a pane with a grip bar and four detents; it shows the item
/// itself, everything else is behind (?) buttons, a banner appears only when something needs
/// saying; see `preview.rs`.
pub mod preview;
/// The phone's quick-action sheet.
///
/// An overlay list of icon + label rows under a grab handle, over a light scrim; see
/// `action_sheet.rs`.
pub mod action_sheet;
/// The location block of the first tab.
///
/// The parent folders as one breadcrumb line, the current name big and bold on the next line with a
/// pen to edit it; see `location_bar.rs`.
pub mod location_bar;
/// The frame every heavy app shares.
///
/// The full-height left sidebar, the tab ribbon over the full width, the body with the Preview
/// beside it (right on a desktop) or under it (bottom pane on a phone), the footer line; see
/// `app_frame.rs`.
pub mod app_frame;
/// Tab overview widget.
///
/// A window's location tabs as a list over a grey scrim, anchored under
/// the tab button at the top right of the tab row (`TabOverviewButton`,
/// with their count): rows to pick or close, a New tab row, the arrows,
/// Return, Ctrl+W and Escape; see `tab_overview.rs`.
pub mod tab_overview;
/// The tab strip's chevron: one per window, at the top-left corner of the tab row, that folds the
/// content of the tabs away (`WindowFlags::tab_content_hidden`); see `tab_content_toggle.rs`.
pub mod tab_content_toggle;
/// What a vertical gesture on a tab panel does: scroll the content, pull towards the next or the
/// previous tab, or flip to it.
///
/// `TabFlip` (off, at the edges, always), the rubber band, the hint and the pull gesture as plain
/// numbers (`FlipGesture`, `WheelPush`) that the panel feeds from the touch and wheel events; see
/// `tab_flip.rs`.
pub mod tab_flip;
/// How a tab strip shows its content.
///
/// `TabClickBehaviour` (hover reveal with a double-click lock, open on a
/// click, always open), its state machine and `TabReveal`, the handle an
/// app keeps between rebuilds so the content shows as it did; see
/// `tab_reveal.rs`.
pub mod tab_reveal;
/// The geometry of a tab strip that scrolls sideways without a scrollbar and goes around the
/// cutouts of a phone's display in the status bar's band.
///
/// `StatusBarBand` (the band and its lanes, made from what the shell reports), and the plain
/// number rules: where the selected pill stands whole inside a lane, what a pill shows of itself,
/// the covers over the gaps; see `tab_strip.rs`.
pub mod tab_strip;
/// Multi-line text input (text area) widget.
///
/// See `text_area.rs`.
pub mod text_area;
/// Single line text input widget
pub mod text_input;
pub(crate) mod text_mirror;
/// Tile widget.
///
/// One item of a file manager's tile view: icon, title, capacity bar,
/// detail; see `tile.rs`.
pub mod tile;
/// Time picker widget.
///
/// Two clamped numeric up/down spinners (hour + minute) side by side with an optional AM/PM toggle
/// for 12-hour mode (the number_input clamp/retext path + segmented's clickable-cell navigation);
/// see `time_picker.rs`.
pub mod time_picker;
/// Titlebar widget for custom window chrome
pub mod titlebar;
/// Toast / snackbar widget.
///
/// A transient floating notification banner pinned to a corner, manually dismissed via "x"
/// (auto-timeout needs a host timer — see the file's TODO2); a near-clone of `alert.rs` positioned
/// as an overlay; see `toast.rs`.
pub mod toast;
/// To-Do bar widget.
///
/// A mail window's right column: the mini calendar, the appointments, a
/// task line and the task list; see `todo_bar.rs`.
pub mod todo_bar;
/// Tooltip widget.
///
/// Shows a small text popup near an anchor on hover; see `tooltip.rs`.
pub mod tooltip;
/// Tree view widget
pub mod tree_view;
/// Video-playback widget (P6) — same "dumb widget" architecture, decoding a
/// video source (vk-video) into a GL texture.
///
/// See `video.rs`.
pub mod video;
/// How a film's picture fits the box that shows it.
pub mod video_fit;
/// Wizard layout widget.
///
/// The frame of a multi-page dialog: the steps rail, the current page and
/// the Back / Next / Finish buttons; see `wizard_layout.rs`.
pub mod wizard_layout;
/// Dialog kit: the look and the parts the dialog-shaped widgets share (the
/// wizard pages, the path input, the shortcut recorder, the settings rows,
/// the standard dialogs); see `dialog_kit.rs`.
pub mod dialog_kit;
/// The keys of a shortcut hint drawn as icons of the icon font; see `key_hint.rs`.
pub mod key_hint;
#[cfg(test)]
#[path = "key_hint_test.rs"]
mod key_hint_test;
/// Path input widget.
///
/// A path field with a "Browse..." button that opens the folder (or file)
/// picker; see `path_input.rs`.
pub mod path_input;
/// Wizard pages.
///
/// The reusable pages of an install wizard (welcome, license, destination,
/// components, options, summary, progress, finish) for the wizard layout;
/// see `wizard_pages.rs`.
pub mod wizard_pages;
/// Shortcut recorder widget.
///
/// The field a settings page records a keyboard shortcut with (a
/// `GlobalHotkey`): click or Enter listens, the next chord is the shortcut;
/// see `shortcut_recorder.rs`.
pub mod shortcut_recorder;
/// Standard dialogs.
///
/// The bodies of the dialogs every app shows: message box (with "Don't ask
/// again"), About box, progress dialog, login, find / replace; see
/// `standard_dialogs.rs`.
pub mod standard_dialogs;
/// Timeline widget.
///
/// Tracks of clips under a time ruler, the playhead, zoom, snapping and the
/// keyboard, only the clips in view rendered (a video editor's timeline, a
/// calendar's day lanes, a slide show's animation pane); see `timeline.rs`.
pub mod timeline;
/// Selection adorner widget.
///
/// The editing layer of a canvas of objects (a slide, a page, a drawing):
/// the selection's frame, its resize and rotate handles, the snapping guides
/// and the marquee over the app's content, and the pointer and keyboard turned
/// into select / move / resize / rotate / nudge events; see
/// `selection_adorner.rs`.
pub mod selection_adorner;
/// Thumbnail strip widget.
///
/// A column (a slide rail) or a wrapping grid (a slide sorter) of previews
/// with numbers, badges and folding section headers: click / arrow selection,
/// drag and Ctrl+arrow reorder, activate, delete; see `thumbnail_strip.rs`.
pub mod thumbnail_strip;
// /// Spreadsheet (virtualized view) widget
// pub mod spreadsheet;
/// Cell grid widget.
///
/// The surface of a spreadsheet: column letters and row numbers, frozen
/// panes, a cell cursor, ranges, in-cell editing, the fill handle and
/// resizable columns and rows; only the cells in view are in the DOM, their
/// content and looks asked from the app's data and style callbacks. See
/// `cell_grid.rs`.
pub mod cell_grid;
/// List selection model.
///
/// The selected items of a list, a tile grid, a slide rail or a canvas with
/// the anchor and the focus: click, Ctrl / Shift / Ctrl+Shift click, the
/// arrows, select all / none / invert - Explorer's rules written once; see
/// `list_selection.rs`.
pub mod list_selection;
/// Close guard.
///
/// "Save changes?" before a window with unsaved work closes: the close
/// request is held while the app's document is dirty, the standard
/// question (a message box in a modal) asks, the answer comes back as one
/// event; see `close_guard.rs`.
pub mod close_guard;
/// The shared rich-text model: one document type for every rich editor
/// (blocks of styled runs), its edits, its Markdown / HTML / plain-text
/// forms and its undo history; see `rich_text/`.
pub mod rich_text;
/// Rich-text editor widget.
///
/// ONE editor for notes, mail compose and documents: a `contenteditable`
/// host over a [`rich_text::RichTextDoc`], formats, headings, nested lists,
/// check items, quotes, code, tables, Markdown shortcuts, one undo history;
/// see `rich_text_editor.rs`.
pub mod rich_text_editor;
/// Date repeat picker widget.
///
/// How an appointment or a to-do repeats: daily / weekly on chosen days /
/// monthly on a day or a weekday / yearly, every N, ending never / after N
/// times / on a date (and "from completion" for a to-do), producing an
/// RFC 5545 RRULE; see `date_repeat_picker.rs`.
pub mod date_repeat_picker;
/// Data table widget.
///
/// Records under a header of column titles over as many rows as the app has
/// (500,000 is the yardstick): only the rows in view are built, a header
/// click sorts (Shift adds a key), a filter row filters, cells edit in place
/// (the app validates), the keyboard moves a cell cursor and selects rows;
/// a big table is sorted off the UI thread. See `data_table.rs`.
pub mod data_table;
/// Chart widget.
///
/// Line, area, bar (grouped / stacked), scatter, pie and donut charts over
/// series of numbers: nice 1-2-5 axes, gridlines, a legend, a tooltip under
/// the pointer, a click that reports the point, a text summary and a table
/// view for screen readers; a long line decimated per pixel column. Drawn
/// with the engine's SVG path; see `chart.rs`.
pub mod chart;
/// Toolbar widget.
///
/// A row of tool buttons, toggles, drop-down buttons, separators, spacers
/// and embedded app controls; the items that do not fit move into a "more"
/// menu when the bar is narrow; one Tab stop, the arrows walk the tools
/// (WAI-ARIA APG toolbar); see `toolbar.rs`.
pub mod toolbar;
/// Token input widget.
///
/// Chips in a text field (mail recipients, attendees, tags): the tokens are
/// removable `Chip`s, the entry follows them, suggestions show under the
/// field; Enter / Tab / `,` commit, Backspace removes the last chip, a
/// pasted list splits, the app validates each token; see `token_input.rs`.
pub mod token_input;
/// Icon grid widget.
///
/// Icons or thumbnails with labels in rows (a file manager's icon view, a
/// photo library, an e-reader's shelf) over as many items as the app has:
/// only the items in view are asked for and built, thumbnails arrive
/// later, Explorer's selection with a rubber band, drag out, activate,
/// context menu, the keyboard; see `icon_grid.rs`.
pub mod icon_grid;
/// Money input widget.
///
/// An amount in a currency, typed the way the locale writes numbers
/// (decimal point, grouping, the currency's side), held as integer minor
/// units - never a float; a text field underneath. See `money_input.rs`.
pub mod money_input;
/// Gauge widget.
///
/// One value in a range as a dial, a ring or a bar, with ok / warning /
/// critical bands colouring it; a meter for assistive technology, drawn
/// with the engine's vector path. See `gauge.rs`.
pub mod gauge;
/// Date range picker widget.
///
/// A span of days picked on two months side by side - anchor, previewed
/// span, pick - with presets (today, last 7 days, this month ...), on the
/// date picker's calendars; see `date_range_picker.rs`.
pub mod date_range_picker;
/// Reference picker widget.
///
/// Type to find one record of a large list and pick it - ids, detail
/// lines, a debounced query for the app's (async) search, a "create" row -
/// built on the combobox; see `reference_picker.rs`.
pub mod reference_picker;
/// Terminal view widget.
///
/// The surface of a terminal emulator: a grid of styled cells (16 / 256 /
/// true colours, attributes), a cursor, a selection and a scrollback of any
/// length - the app's VT engine answers a data callback with the rows in
/// view, the view is a `VirtualView` host scrolled in whole lines, and keys,
/// typed text, pastes and the pointer come back as bytes for the program
/// (xterm encodings). See `terminal_view.rs`.
pub mod terminal_view;
/// Waveform widget.
///
/// An audio file's loudness over time as bars (the peaks of each slice),
/// the part already played in the accent; a click or a drag seeks. The
/// peaks come from `AudioFileDecoder::waveform` or the app's own samples
/// (`WaveformPeaks`, `resample_peaks`); see `waveform.rs`.
pub mod waveform;
/// Level meter widget.
///
/// How loud something is now (a microphone, the music playing): a trough
/// filled on the dB scale, green, amber past -18 dB, red past -6 dB,
/// horizontal or vertical, moved in place without a rebuild
/// (`LevelMeter::update_level`, `LevelMeterThrottle`); see `level_meter.rs`.
pub mod level_meter;
/// Seek bar widget.
///
/// Where a track or a video is: the time played, a trough with the played
/// and buffered parts and a thumb, the length, chapter ticks; press, drag,
/// keys seek; moved in place by a player (`SeekBar::update_position`);
/// `media_time` is the one media clock format; see `seek_bar.rs`.
pub mod seek_bar;
/// Media controls widget.
///
/// A player's transport: previous, play / pause, next, the podcast skips,
/// shuffle and repeat toggles, a volume slider - icon buttons named by what
/// they do now, one `on_action` hook; see `media_controls.rs`.
pub mod media_controls;
/// Code view widget.
///
/// The editing surface of a code editor over as many lines as the app has
/// (a million is the yardstick): only the lines in view are built, a gutter
/// of line numbers, syntax colours from the app's spans, several cursors
/// with selections, the keys and the pointer of a code editor; the app
/// owns the text (edits come back as replacements). See `code_view.rs`.
pub mod code_view;

/// Every shipped widget's `dom()` with reasonable defaults, for lints that
/// must hold across the whole widget set (the label-convention test below and
/// `dom_lint`'s runtime-warning twin). Test-only.
#[cfg(test)]
pub(crate) fn all_widget_doms_for_lint() -> Vec<(&'static str, azul_core::dom::Dom)> {
    label_convention::every_widget_dom()
}

/// The text the widgets write is drawn by the faces azul bundles (no wait for the scan of the machine's fonts): see the file.
#[cfg(test)]
#[path = "bundled_glyphs_test.rs"]
mod bundled_glyphs_test;

/// Reading a rendered node's inline style apart from the theme's contribution.
///
/// A widget resolves its own style; the theme module then appends the
/// declarations only it can write — the dark twin of a colour, the hover and
/// pressed faces — on top of that. So a test that compares a rendered node
/// against the widget's own style cannot use raw equality: it has to say which
/// half it is looking at. These two helpers are that distinction, shared so
/// each widget's suite does not grow its own copy of the predicate.
#[cfg(test)]
pub(crate) mod theme_probe {
    use azul_core::dom::Dom;
    use azul_css::{
        dynamic_selector::{DynamicSelector, DynamicSelectorVec, ThemeCondition},
        props::property::CssProperty,
    };

    /// True if a declaration is gated on a theme, i.e. it is one half of a
    /// light/dark pair rather than something that applies in every mode.
    fn is_theme_gated(conditions: &DynamicSelectorVec) -> bool {
        conditions
            .as_ref()
            .iter()
            .any(|c| matches!(c, DynamicSelector::Theme(_) | DynamicSelector::Mode(_)))
    }

    /// The node's inline declarations that apply in EVERY theme, in declaration
    /// order — what the widget itself resolved, with the theme's mode-specific
    /// additions left out. Pair it with [`dark`] so skipping them here cannot
    /// hide a theme that forgot its dark half.
    pub(crate) fn unthemed(dom: &Dom) -> Vec<CssProperty> {
        live(dom)
            .into_iter()
            .filter(|(_, c)| !is_theme_gated(c))
            .map(|(p, _)| p)
            .collect()
    }

    /// The node's inline declarations that apply in EVERY state and theme, in
    /// declaration order — the widget's resting style.
    ///
    /// Distinct from [`unthemed`], which keeps `:hover`-style rules and drops only
    /// the theme-gated ones. Phase 2 of the widget theme migration moves hover,
    /// pressed and focus rules into the theme modules, so a rendered node now
    /// carries conditional declarations the widget itself never declared; a test
    /// comparing "what landed on this node" against a widget's style wants this.
    pub(crate) fn unconditional(dom: &Dom) -> Vec<CssProperty> {
        live(dom)
            .into_iter()
            .filter(|(_, c)| c.as_ref().is_empty())
            .map(|(p, _)| p)
            .collect()
    }

    /// The node's inline declarations that apply only in dark mode.
    pub(crate) fn dark(dom: &Dom) -> Vec<CssProperty> {
        live(dom)
            .into_iter()
            .filter(|(_, c)| {
                c.as_ref()
                    .iter()
                    .any(|s| matches!(s, DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark)))
            })
            .map(|(p, _)| p)
            .collect()
    }

    /// The node's inline declarations as the app theme the probes evaluate
    /// under sees them (`themes::theme_checks::probe_theme`, the one rule
    /// every probe shares): a declaration inside another app theme's block
    /// (`@theme(<name>)`) is dropped and the live theme's name is stripped
    /// from the rest. A widget that follows the app theme carries every
    /// theme's block; read through here it is exactly the widget pinned to the
    /// live theme, so the probes above answer the same for both.
    fn live(dom: &Dom) -> Vec<(CssProperty, DynamicSelectorVec)> {
        crate::widgets::themes::theme_blocks::checks::live_inline(dom)
    }
}

// ---------------------------------------------------------------------------
// Widget-owned text carriers
// ---------------------------------------------------------------------------
//
// The label convention (see `label_convention` below) puts every widget's own
// text — a label, a value, a placeholder, a `×` glyph — inside a `<p>`, because
// a bare text node is box-less. But the UA stylesheet gives every `<p>`
// `margin: 1em 0`, which is right for a paragraph of prose and wrong for a
// control's text: it is what made a NumberInput holding "42" 39 px tall
// against a 26 px empty TextInput, pushed the TextArea placeholder 13 px down,
// and grew hello-world's counter by two font-sizes (demo test, 2026-08-21).
//
// The reset cannot live in the per-site inline props: `with_css_props`
// REPLACES a node's inline style, and half the call sites apply their style
// after constructing the `<p>`. It lives on the `<p>`'s own component sheet
// instead (`Dom::css`), which `with_css_props` never touches, at AUTHOR
// priority — above the UA default, below an explicit inline margin, so a
// widget that deliberately sets one still wins. It is scoped to the `<p>`
// itself (`*` over a `<p>` whose only child is text), NOT to the widget's
// subtree: a container widget's user content must keep its paragraph margins.
//
// `widget_text_carriers_do_not_inherit_the_ua_paragraph_margin` below fails
// for any widget `<p>` built without these helpers.

/// The component sheet [`widget_p`] attaches: `margin-top: 0; margin-bottom: 0`
/// at AUTHOR priority on a `*` path, plus whatever `extra` the caller adds.
fn widget_p_sheet(extra: Vec<azul_css::css::CssDeclaration>) -> azul_css::css::Css {
    use azul_css::{
        css::{rule_priority, Css, CssDeclaration, CssPath, CssPathSelector, CssRuleBlock},
        props::{
            layout::{LayoutMarginBottom, LayoutMarginTop},
            property::CssProperty,
        },
    };
    let mut declarations = vec![
        CssDeclaration::Static(CssProperty::const_margin_top(LayoutMarginTop::const_px(0))),
        CssDeclaration::Static(CssProperty::const_margin_bottom(
            LayoutMarginBottom::const_px(0),
        )),
    ];
    declarations.extend(extra);
    Css {
        rules: vec![CssRuleBlock {
            path: CssPath {
                selectors: vec![CssPathSelector::Global].into(),
            },
            declarations: declarations.into(),
            conditions: Vec::new().into(),
            priority: rule_priority::AUTHOR,
        }]
        .into(),
        ..Css::default()
    }
}

/// The component sheet [`widget_p`] attaches: `margin-top: 0; margin-bottom: 0`
/// at AUTHOR priority on a `*` path.
pub(crate) fn widget_p_margin_reset() -> azul_css::css::Css {
    widget_p_sheet(Vec::new())
}

/// [`widget_p_margin_reset`] plus `user-select: none` — the sheet a CHROME text
/// carrier gets.
///
/// A widget's OWN text is chrome: a button's label, a tab's caption, a menu
/// item, a dropdown's current value, a stepper's step name. No toolkit lets a
/// drag across those paint a text selection, and azul's default is the
/// opposite — `is_text_selectable` answers "selectable" for anything that does
/// not say otherwise — so every widget label in the tree was draggable text.
/// The rule is stated once, here, because every widget-owned carrier goes
/// through [`widget_p_with_text`] / [`widget_p_chrome`].
///
/// AUTHOR priority, like the margin reset, so a widget that deliberately wants
/// its text selectable can still say so inline. The `*` path scopes to the
/// `<p>`'s subtree — the `<p>` and the text node under it — which is what the
/// pointer path asks about: it tests the HIT node, deepest first.
///
/// NOT on [`widget_p`] itself: that is what `TextInput` and `TextArea` build their
/// editable text on, and the user's own content is selectable by definition.
pub(crate) fn widget_p_chrome_sheet() -> azul_css::css::Css {
    widget_p_selectable_sheet(azul_css::props::style::text::StyleUserSelect::None)
}

/// [`widget_p_margin_reset`] and whether the text can be selected.
fn widget_p_selectable_sheet(select: azul_css::props::style::text::StyleUserSelect) -> azul_css::css::Css {
    use azul_css::{css::CssDeclaration, props::property::CssProperty};
    widget_p_sheet(vec![CssDeclaration::Static(CssProperty::user_select(select))])
}

/// `width: fit-content`: a widget that hugs its content in a block parent as well as in a flex one. `align-self: start`
/// hugs only on a flex parent's cross axis, so a block-level pill or calendar in a plain block stretched over the
/// whole line; with this width it is as wide as its content and no wider than its parent.
#[must_use]
pub(crate) const fn hug_content() -> azul_css::dynamic_selector::CssPropertyWithConditions {
    azul_css::dynamic_selector::CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_width(
        azul_css::props::layout::LayoutWidth::FitContent(azul_css::props::basic::pixel::PixelValue::const_percent(100)),
    ))
}

/// A `<p>` that carries a widget's OWN text (not a paragraph of the app's
/// prose): `Dom::create_p()` with the UA paragraph margin reset attached as
/// the node's component sheet. Set the rest of the style as usual —
/// `with_css_props` replaces the inline style and leaves the sheet alone.
#[must_use]
pub(crate) fn widget_p() -> azul_core::dom::Dom {
    azul_core::dom::Dom::create_p().with_component_css(widget_p_margin_reset())
}

/// [`widget_p`] for text the WIDGET owns rather than text the user typed: the
/// same margin reset plus `user-select: none` (see [`widget_p_chrome_sheet`]).
///
/// Every widget label goes through this or through [`widget_p_with_text`]; the
/// only carriers that deliberately keep plain [`widget_p`] are `TextInput`'s and
/// `TextArea`'s, whose text is the user's content.
#[must_use]
pub(crate) fn widget_p_chrome() -> azul_core::dom::Dom {
    azul_core::dom::Dom::create_p().with_component_css(widget_p_chrome_sheet())
}

/// The heights of the boxes that stand in for `total` px of the rows a long list does not draw: one, or as many as it takes to keep
/// each within `longest` (one length of the engine is held at `MAX_LENGTH_PX`, and a list of two million rows is taller than that).
/// At most 64: with the longest length that is two thousand million px, where an `f32` tells no rows apart any more.
#[must_use]
pub(crate) fn spacer_heights_within(total: f64, longest: f64) -> Vec<f64> {
    const MOST: usize = 64;
    let mut left = if total.is_finite() { total.max(0.0) } else { 0.0 };
    let mut pieces = Vec::with_capacity(1);
    while left > longest && pieces.len() + 1 < MOST {
        pieces.push(longest);
        left -= longest;
    }
    pieces.push(left.min(longest));
    pieces
}

/// A spacer of a windowed list, `total` tall in the unit of `height`: one box of `style`, or one that holds several boxes under each
/// other where a single one would be longer than `longest` ([`spacer_heights_within`]). Either way it is one child of the list.
#[must_use]
pub(crate) fn window_spacer(
    mut style: Vec<azul_css::dynamic_selector::CssPropertyWithConditions>,
    total: f64,
    longest: f64,
    height: impl Fn(f64) -> azul_css::dynamic_selector::CssPropertyWithConditions,
) -> azul_core::dom::Dom {
    use azul_core::dom::Dom;

    let pieces = spacer_heights_within(total, longest);
    if let [only] = pieces[..] {
        style.push(height(only));
        return Dom::create_div().with_css_props(style.into());
    }
    let boxes: Vec<Dom> = pieces
        .into_iter()
        .map(|piece| Dom::create_div().with_css_props(vec![height(piece)].into()))
        .collect();
    Dom::create_div().with_css_props(style.into()).with_children(boxes.into())
}

/// `text` as this window says it: a key of the engine's words, or of the app's own messages (`AzString::tr`), in the window's
/// language; any other text as it is. For what a callback hands on by itself (a tooltip, the title of a file dialog, a text it
/// writes into a node): the strings of a DOM are said by the layout pass.
pub(crate) fn said_by(info: &crate::callbacks::CallbackInfo, text: azul_css::AzString) -> azul_css::AzString {
    if !text.is_localizable() {
        return text;
    }
    let said = info.translate(text.clone(), azul_core::dom::FluentArgKVVec::from_vec(Vec::new()));
    if said.as_str() != text.as_str() {
        return said;
    }
    // A build without Fluent translates no key, and still says the engine's own words.
    let language = info.get_layout_window().active_language();
    crate::engine_words::engine_text(text.as_str(), language.id.as_str(), &[]).map_or(said, azul_css::AzString::from)
}

/// [`widget_p_chrome`] with a text child — the widget-owned twin of
/// `Dom::create_p_with_text`.
#[must_use]
pub(crate) fn widget_p_with_text<S: Into<azul_css::AzString>>(text: S) -> azul_core::dom::Dom {
    widget_p_chrome()
        .with_child(azul_core::dom::Dom::create_text_do_not_use_without_block_level_wrapper(text))
}

/// [`widget_p_with_text`] for words a person copies out of a widget: what a message says went wrong, an address, the value
/// of a property. They can be selected, also where the frame around them cannot.
#[must_use]
pub(crate) fn widget_p_content_with_text<S: Into<azul_css::AzString>>(text: S) -> azul_core::dom::Dom {
    azul_core::dom::Dom::create_p()
        .with_component_css(widget_p_selectable_sheet(azul_css::props::style::text::StyleUserSelect::Text))
        .with_child(azul_core::dom::Dom::create_text_do_not_use_without_block_level_wrapper(text))
}

#[allow(clippy::too_many_lines)]
#[cfg(test)]
mod ua_paragraph_margin {
    //! Workspace-level guard for the bug class "a widget's text carrier inherits
    //! the UA paragraph margin" (demo test 2026-08-21: NumberInput 26 → 39 px,
    //! TextArea placeholder 13 px low, hello-world's counter two font-sizes
    //! tall). Every `<p>` a widget emits must either go through
    //! `widgets::widget_p` / `widget_p_with_text` (the reset rides on the
    //! node's own component sheet) or set both margins inline itself.
    //!
    //! Scoped to widget-OWNED `<p>`s by construction: `every_widget_dom` builds
    //! the widgets with their default content, so a `<p>` the walk finds is one
    //! the widget created. User prose placed inside a container widget keeps
    //! its margins — that is the reason the reset is per node, not per subtree.

    use azul_core::dom::{Dom, NodeType};
    use azul_css::{
        css::{CssDeclaration, CssPathSelector},
        props::property::CssPropertyType,
    };

    fn inline_sets(node: &Dom, ty: CssPropertyType) -> bool {
        node.root
            .style
            .iter_inline_properties()
            .any(|(p, _)| p.get_type() == ty)
    }

    /// The node's OWN component sheet (attached to this `Dom`, `*` path)
    /// declares `ty`.
    fn own_sheet_sets(node: &Dom, ty: CssPropertyType) -> bool {
        node.css.as_ref().iter().any(|sheet| {
            sheet.rules.as_ref().iter().any(|rule| {
                let global = matches!(
                    rule.path.selectors.as_ref().first(),
                    None | Some(CssPathSelector::Global)
                );
                global
                    && rule.declarations.as_ref().iter().any(|d| match d {
                        CssDeclaration::Static(p) => p.get_type() == ty,
                        CssDeclaration::Dynamic(_) | CssDeclaration::CustomProperty(_) => false,
                    })
            })
        })
    }

    fn walk(node: &Dom, widget: &str, path: &str, bad: &mut Vec<String>) {
        if matches!(node.root.get_node_type(), NodeType::P) {
            let top = inline_sets(node, CssPropertyType::MarginTop)
                || own_sheet_sets(node, CssPropertyType::MarginTop);
            let bottom = inline_sets(node, CssPropertyType::MarginBottom)
                || own_sheet_sets(node, CssPropertyType::MarginBottom);
            if !(top && bottom) {
                let text = node
                    .children
                    .as_ref()
                    .first()
                    .and_then(|c| match c.root.get_node_type() {
                        NodeType::Text(t) => Some(crate::engine_words::in_english(t.as_ref())),
                        _ => None,
                    })
                    .unwrap_or_default();
                bad.push(format!(
                    "{widget}: <p> at {path} ({text:?}) inherits the UA `margin: 1em 0` — build \
                     it with widgets::widget_p_with_text / widget_p, or set margin-top AND \
                     margin-bottom inline"
                ));
            }
        }
        for (i, child) in node.children.as_ref().iter().enumerate() {
            walk(child, widget, &format!("{path}/{i}"), bad);
        }
    }

    #[test]
    fn widget_text_carriers_do_not_inherit_the_ua_paragraph_margin() {
        let mut bad = Vec::new();
        for (widget, dom) in super::label_convention::every_widget_dom() {
            walk(&dom, widget, "root", &mut bad);
        }
        assert!(
            bad.is_empty(),
            "{} widget <p> node(s) inherit the UA paragraph margin:\n  {}",
            bad.len(),
            bad.join("\n  ")
        );
    }

    /// The helper's own contract: the reset is on the node's sheet (so a later
    /// `with_css_props` cannot wipe it), at AUTHOR priority (so an explicit
    /// inline margin still wins), and the node is still a `<p>` with its text.
    #[test]
    fn widget_p_carries_the_reset_on_its_own_sheet_and_survives_with_css_props() {
        use azul_css::{
            css::rule_priority,
            dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
            props::{basic::StyleFontSize, property::CssProperty},
        };
        let p = super::widget_p_with_text("label").with_css_props(
            CssPropertyWithConditionsVec::from_vec(vec![CssPropertyWithConditions::simple(
                CssProperty::const_font_size(StyleFontSize::const_px(12)),
            )]),
        );
        assert!(matches!(p.root.get_node_type(), NodeType::P));
        assert_eq!(p.children.as_ref().len(), 1);
        assert!(own_sheet_sets(&p, CssPropertyType::MarginTop));
        assert!(own_sheet_sets(&p, CssPropertyType::MarginBottom));
        assert!(
            !inline_sets(&p, CssPropertyType::MarginTop),
            "the reset must not live in the inline style `with_css_props` replaces"
        );
        let sheet = &p.css.as_ref()[0];
        assert_eq!(sheet.rules.as_ref()[0].priority, rule_priority::AUTHOR);
    }

    // An explicit inline margin wins over the reset: checked at compile time.
    const _: () =
        assert!(azul_css::css::rule_priority::AUTHOR < azul_css::css::rule_priority::INLINE);
}

#[cfg(test)]
mod label_convention {
    //! Workspace-level enforcement of the widget label convention (USER ruling,
    //! 2026-08-12): a widget must never attach state to a raw text node.
    //!
    //! `NodeType::Text` is unconditionally inline-level
    //! (`solver3::layout_tree`): it is given no rect and no `UnifiedLayout` of
    //! its own — the wrapping block box carries those. Anything attached to a
    //! text node is therefore attached to a box-less node and is silently
    //! INERT: box-model properties never paint, callbacks and `tab_index` have
    //! no hit area, and a dataset has no node to be found on.
    //!
    //! The canonical shape is `Dom::create_p_with_text(label)` (or
    //! `create_p().with_children([create_text_do_not_use_without_block_level_wrapper(label)])`)
    //! with every property on the `<p>`, or — where a dedicated styled `<div>` already is the
    //! box — a bare `create_text` leaf with the properties on that `<div>`.
    //!
    //! This generalises `ribbon`'s per-widget invariant test to every widget in
    //! the crate. Widgets that emit no text at all are still instantiated, so
    //! the list doubles as a smoke test that every `dom()` builds.

    use azul_core::dom::{Dom, NodeType};
    use azul_css::{props::basic::color::ColorU, AzString, OptionString, StringVec};

    /// Everything a node can carry that only a real box can honour, in the
    /// order the failure message lists it.
    fn inert_state_on(node: &Dom) -> Vec<&'static str> {
        let mut found = Vec::new();
        if !node.root.style.rules.as_ref().is_empty() {
            found.push("css props");
        }
        // A subtree stylesheet on a childless text node can only target the text
        // node itself (`with_css("width: …")` parses to `* { … }`), so it is the
        // same violation wearing the other API.
        if !node.css.as_ref().is_empty() {
            found.push("subtree css");
        }
        if !node.root.get_callbacks().as_ref().is_empty() {
            found.push("callbacks");
        }
        if node.root.get_tab_index().is_some() {
            found.push("tab_index");
        }
        if node.root.get_dataset().is_some() {
            found.push("dataset");
        }
        if !node.children.as_ref().is_empty() {
            found.push("children");
        }
        found
    }

    fn walk(node: &Dom, widget: &str, bad: &mut Vec<String>) {
        if let NodeType::Text(text) = node.root.get_node_type() {
            let found = inert_state_on(node);
            if !found.is_empty() {
                bad.push(format!(
                    "{widget}: text node {:?} carries {} — move it onto a wrapping <p> (or onto \
                     the styled <div> that already boxes it)",
                    text.as_ref().as_str(),
                    found.join(" + "),
                ));
            }
        }
        for child in node.children.as_ref() {
            walk(child, widget, bad);
        }
    }

    fn labels(items: &[&str]) -> StringVec {
        StringVec::from_vec(items.iter().map(|s| AzString::from(*s)).collect::<Vec<_>>())
    }

    /// A user-content placeholder for the widgets that embed an arbitrary
    /// caller-supplied `Dom`. Deliberately property-free: this test governs
    /// what *widgets* emit, not what an application passes in.
    fn user_content() -> Dom {
        Dom::create_div()
    }

    fn node_graph_fixture() -> super::node_graph::NodeGraph {
        use super::node_graph::{
            InputConnectionVec, InputOutputInfo, InputOutputTypeId, InputOutputTypeIdInfoMap,
            InputOutputTypeIdInfoMapVec, InputOutputTypeIdVec, NodeGraph, NodeGraphNode, NodeGraphNodeId,
            NodeGraphNodePosition, NodeIdNodeMap, NodeIdNodeMapVec, NodeTypeField,
            NodeTypeFieldValue, NodeTypeFieldVec, NodeTypeId, NodeTypeIdInfoMap,
            NodeTypeIdInfoMapVec, NodeTypeInfo, OutputConnectionVec,
        };

        const TYPE_A: NodeTypeId = NodeTypeId { inner: 1 };
        const IO_A: InputOutputTypeId = InputOutputTypeId { inner: 1 };

        NodeGraph {
            node_types: NodeTypeIdInfoMapVec::from_vec(vec![NodeTypeIdInfoMap {
                node_type_id: TYPE_A,
                node_type_info: NodeTypeInfo {
                    is_root: true,
                    node_type_name: AzString::from("Add"),
                    inputs: InputOutputTypeIdVec::from_vec(vec![IO_A]),
                    outputs: InputOutputTypeIdVec::from_vec(vec![IO_A]),
                },
            }]),
            input_output_types: InputOutputTypeIdInfoMapVec::from_vec(vec![
                InputOutputTypeIdInfoMap {
                    io_type_id: IO_A,
                    io_info: InputOutputInfo {
                        data_type: AzString::from("number"),
                        color: ColorU {
                            r: 0,
                            g: 0,
                            b: 0,
                            a: 255,
                        },
                    },
                },
            ]),
            nodes: NodeIdNodeMapVec::from_vec(vec![NodeIdNodeMap {
                node_id: NodeGraphNodeId { inner: 1 },
                node: NodeGraphNode {
                    node_type: TYPE_A,
                    position: NodeGraphNodePosition { x: 0.0, y: 0.0 },
                    fields: NodeTypeFieldVec::from_vec(vec![NodeTypeField {
                        key: AzString::from("enabled"),
                        value: NodeTypeFieldValue::CheckBox(false),
                    }]),
                    connect_in: InputConnectionVec::from_const_slice(&[]),
                    connect_out: OutputConnectionVec::from_const_slice(&[]),
                },
            }]),
            add_node_str: AzString::from("Add node"),
            ..NodeGraph::default()
        }
    }

    /// A sidebar with what an app gives it: a section of rows, a quick-access button, a status pie and
    /// a badge, in `state`.
    fn family_sidebar(state: super::sidebar_layout::SidebarState) -> super::sidebar::Sidebar {
        use super::{
            pie_marker::PieTone,
            sidebar::{Sidebar, SidebarQuickAction, SidebarRow, SidebarSection, SidebarStatus},
            sidebar_layout::FormFactor,
        };
        Sidebar::create()
            .with_section(
                SidebarSection::create(AzString::from("Favourites"))
                    .with_row(SidebarRow::create(AzString::from("Inbox")).with_icon(AzString::from("inbox")).with_badge(AzString::from("3")))
                    .with_row(SidebarRow::create(AzString::from("Sent")).with_icon(AzString::from("send")).with_selected(true)),
            )
            .with_quick_action(SidebarQuickAction::create(AzString::from("Bold"), AzString::from("format_bold")))
            .with_status(SidebarStatus::create(AzString::from("Sync"), 0.5, PieTone::Busy).with_text(AzString::from("50 %")))
            .with_status(SidebarStatus::badge(AzString::from("Unread"), AzString::from("3"), PieTone::Danger))
            .with_help(AzString::from("Help"))
            .with_state(state)
            .with_form(FormFactor::Desktop)
    }

    /// A Preview with a (?) button and a banner, docked for `form`.
    fn family_preview(form: super::sidebar_layout::FormFactor) -> Dom {
        use super::preview::{Preview, PreviewBanner, PreviewBannerTone, PreviewDetail};
        Preview::create(user_content(), user_content())
            .with_detail(PreviewDetail::create(AzString::from("Properties"), user_content()))
            .with_banner(
                PreviewBanner::create(AzString::from("Unverified signer"), PreviewBannerTone::Warning)
                    .with_details(user_content()),
            )
            .with_form(form)
            .dom()
    }

    /// Every widget in the crate, built with defaults that actually exercise
    /// its label paths (a widget with no labels proves nothing).
    ///
    /// NOT in this list, and why:
    /// * `camera` / `microphone` / `screencap` / `video` — each `dom()` emits a single replaced
    ///   `<img>` (or nothing) fed by a background worker and needs a device/GL config to construct;
    ///   they contain no text node at all, so there is nothing for this convention to govern.
    /// * `menubar` — a free function over a window `Menu`, not a `dom()` widget; its bar items are
    ///   already `div > bare text`.
    /// * `map`'s tile labels — emitted from the `VirtualView` render callback, not from `dom()`, so
    ///   the walk cannot reach them; they were converted by hand and are pinned by the map widget's
    ///   own tests.
    pub(super) fn every_widget_dom() -> Vec<(&'static str, Dom)> {
        use super::{
            accordion::{Accordion, AccordionSection, AccordionSectionVec},
            alert::Alert,
            avatar::Avatar,
            backstage::{Backstage, BackstageNavItem, BackstageNavItemVec},
            badge::Badge,
            bottom_sheet::BottomSheet,
            breadcrumb::Breadcrumb,
            button::Button,
            card::Card,
            check_box::CheckBox,
            chip::Chip,
            color_input::ColorInput,
            combobox::ComboBox,
            date_picker::DatePicker,
            dialog::Dialog,
            divider::Divider,
            drop_down::DropDown,
            file_input::FileInput,
            frame::Frame,
            label::Label,
            list_view::ListView,
            map::{MapTileLayer, MapWidget},
            menubar::build_menubar_dom,
            modal::Modal,
            number_input::NumberInput,
            pagination::Pagination,
            popover::Popover,
            progressbar::ProgressBar,
            quick_access::QuickAccessBar,
            radio_group::RadioGroup,
            ribbon::{
                Ribbon, RibbonAppButton, RibbonButton, RibbonGroup, RibbonItem, RibbonTab,
                RibbonTabVec,
            },
            segmented::Segmented,
            slider::Slider,
            spinner::Spinner,
            split_pane::{SplitDirection, SplitPane},
            statusbar::{StatusBar, StatusBarSegment, StatusBarSegmentVec},
            stepper::Stepper,
            switch::Switch,
            tabs::{TabContent, TabHeader},
            text_area::TextArea,
            text_input::TextInput,
            time_picker::TimePicker,
            titlebar::Titlebar,
            toast::Toast,
            tooltip::Tooltip,
            tree_view::{TreeView, TreeViewNode},
        };

        let mut all: Vec<(&'static str, Dom)> = vec![
            (
                "accordion",
                Accordion::new(AccordionSectionVec::from_vec(vec![
                    AccordionSection::new("Open section", user_content()).with_open(true),
                    AccordionSection::new("Closed section", user_content()),
                ]))
                .dom(),
            ),
            (
                "alert",
                Alert::create(AzString::from("Something happened"))
                    .with_dismissible(true)
                    .dom(),
            ),
            ("avatar", Avatar::create(AzString::from("AB")).dom()),
            (
                "backstage",
                Backstage::new(BackstageNavItemVec::from_vec(vec![
                    BackstageNavItem::new(AzString::from("Info")),
                    BackstageNavItem::new(AzString::from("Save")),
                ]))
                .dom(),
            ),
            ("badge", Badge::create(AzString::from("99+")).dom()),
            (
                "bottom_sheet",
                BottomSheet::create(user_content())
                    .with_label(AzString::from("Place"))
                    .dom(),
            ),
            (
                "breadcrumb",
                Breadcrumb::create(labels(&["Home", "Docs", "Page"])).dom(),
            ),
            ("button", Button::create(AzString::from("Click me")).dom()),
            ("card", Card::create(user_content()).dom()),
            ("check_box", CheckBox::create(true).dom()),
            (
                "chip",
                Chip::create(AzString::from("tag"))
                    .with_removable(true)
                    .dom(),
            ),
            (
                "color_input",
                ColorInput::create(ColorU {
                    r: 1,
                    g: 2,
                    b: 3,
                    a: 255,
                })
                .dom(),
            ),
            ("combobox", ComboBox::new(labels(&["one", "two"])).dom()),
            ("date_picker", DatePicker::create(2024, 2, 15).dom()),
            (
                "dialog",
                Dialog::create(user_content())
                    .with_title(AzString::from("Dialog"))
                    .show_modal()
                    .dom(),
            ),
            ("divider", Divider::create().dom()),
            ("drop_down", DropDown::new(labels(&["one", "two"])).dom()),
            ("file_input", FileInput::create(OptionString::None).dom()),
            (
                "frame",
                Frame::create(AzString::from("Frame title"), user_content()).dom(),
            ),
            ("label", Label::create(AzString::from("A label")).dom()),
            (
                "list_view",
                ListView::create(labels(&["Name", "Size"])).dom(),
            ),
            ("map", MapWidget::create(MapTileLayer::default()).dom()),
            (
                "menubar",
                build_menubar_dom(&azul_core::menu::Menu::create(
                    azul_core::menu::MenuItemVec::from_vec(vec![
                        azul_core::menu::MenuItem::String(azul_core::menu::StringMenuItem::create(
                            "File".into(),
                        )),
                        azul_core::menu::MenuItem::String(azul_core::menu::StringMenuItem::create(
                            "Edit".into(),
                        )),
                    ]),
                )),
            ),
            (
                "modal",
                Modal::create(user_content())
                    .with_title(AzString::from("Dialog"))
                    .with_open(true)
                    .dom(),
            ),
            ("node_graph", node_graph_fixture().dom()),
            ("number_input", NumberInput::create(4.0).dom()),
            ("pagination", Pagination::create(2, 5).dom()),
            (
                "popover",
                Popover::new(user_content(), user_content())
                    .with_open(true)
                    .dom(),
            ),
            ("progressbar", ProgressBar::create(40.0).dom()),
            (
                "quick_access",
                QuickAccessBar::new(AzString::from("Document1")).dom(),
            ),
            (
                "radio_group",
                RadioGroup::create(labels(&["First", "Second"])).dom(),
            ),
            (
                "ribbon",
                Ribbon::new(RibbonTabVec::from_vec(vec![
                    RibbonTab::new(AzString::from("HOME")).with_group(
                        RibbonGroup::new(AzString::from("Clipboard")).with_item(
                            RibbonItem::LargeButton(RibbonButton::new(
                                AzString::from("content_paste"),
                                AzString::from("Paste"),
                            )),
                        ),
                    ),
                    RibbonTab::new(AzString::from("PAGE LAYOUT")),
                ]))
                .with_app_button(RibbonAppButton::new(AzString::from("FILE")))
                .dom(),
            ),
            (
                "ribbon_file_menu",
                super::ribbon_file_menu::RibbonFileMenu::create(
                    super::ribbon_file_menu::RibbonFileMenuCommandVec::from_vec(vec![
                        super::ribbon_file_menu::RibbonFileMenuCommand::create(
                            AzString::from("open_in_new"),
                            AzString::from("Open new window"),
                        ),
                        super::ribbon_file_menu::RibbonFileMenuCommand::create(
                            AzString::from("help"),
                            AzString::from("Help"),
                        )
                        .with_separator_before(true)
                        .with_child(
                            super::ribbon_file_menu::RibbonFileMenuCommand::create(
                                AzString::from("info"),
                                AzString::from("About"),
                            )
                            .with_description(AzString::from("The version and the licence")),
                        ),
                        super::ribbon_file_menu::RibbonFileMenuCommand::create(
                            AzString::from("close"),
                            AzString::from("Close"),
                        )
                        .with_separator_before(true),
                    ]),
                )
                .with_places(
                    AzString::from("Frequent places"),
                    super::ribbon_file_menu::RibbonFileMenuPlaceVec::from_vec(vec![
                        super::ribbon_file_menu::RibbonFileMenuPlace::create(AzString::from(
                            "Downloads",
                        ))
                        .with_pinned(true),
                        super::ribbon_file_menu::RibbonFileMenuPlace::create(AzString::from(
                            "Documents",
                        )),
                    ]),
                )
                .dom(),
            ),
            (
                "segmented",
                Segmented::create(labels(&["Day", "Week", "Month"])).dom(),
            ),
            // the sidebar family: every part in both form factors, with what an app gives it
            (
                "action_sheet",
                super::action_sheet::ActionSheet::create()
                    .with_title(AzString::from("a.pdf"), AzString::from("1.2 MB"))
                    .with_item(super::action_sheet::ActionSheetItem::create(
                        AzString::from("Rename"),
                        AzString::from("edit"),
                        1,
                    ))
                    .with_open(true)
                    .with_form(super::sidebar_layout::FormFactor::Phone)
                    .dom(),
            ),
            (
                "app_frame",
                super::app_frame::AppFrame::create(user_content(), user_content())
                    .with_sidebar(family_sidebar(super::sidebar_layout::SidebarState::Rail))
                    .with_preview(super::preview::Preview::create(user_content(), user_content()))
                    .with_footer(user_content())
                    .with_form(super::sidebar_layout::FormFactor::Desktop)
                    .dom(),
            ),
            (
                "location_bar",
                super::location_bar::LocationBar::create(AzString::from("Fonts"))
                    .with_parent(super::location_bar::LocationCrumb::create(AzString::from("azul"), 1))
                    .with_more(true)
                    .with_form(super::sidebar_layout::FormFactor::Desktop)
                    .dom(),
            ),
            (
                "preview (right)",
                family_preview(super::sidebar_layout::FormFactor::Desktop),
            ),
            (
                "preview (bottom)",
                family_preview(super::sidebar_layout::FormFactor::Phone),
            ),
            (
                "sidebar (expanded)",
                family_sidebar(super::sidebar_layout::SidebarState::Expanded).dom(),
            ),
            (
                "sidebar (rail)",
                family_sidebar(super::sidebar_layout::SidebarState::Rail).dom(),
            ),
            ("slider", Slider::create(0.5, 0.0, 1.0).dom()),
            ("spinner", Spinner::create().dom()),
            (
                "split_pane",
                SplitPane::create(SplitDirection::Horizontal, user_content(), user_content()).dom(),
            ),
            (
                "statusbar",
                StatusBar::new(StatusBarSegmentVec::from_vec(vec![StatusBarSegment::new(
                    AzString::from("Page 1 of 3"),
                )]))
                .dom(),
            ),
            (
                "stepper",
                Stepper::create(labels(&["Start", "Details", "Done"])).dom(),
            ),
            ("switch", Switch::create(true).dom()),
            (
                "tabs (header)",
                TabHeader::create(labels(&["One", "Two"])).dom(),
            ),
            ("tabs (content)", TabContent::new(user_content()).dom()),
            ("text_area", TextArea::create().dom()),
            ("text_input", TextInput::create().dom()),
            (
                "time_picker",
                TimePicker::create(9, 30).with_24h(false).dom(),
            ),
            ("titlebar", Titlebar::create(AzString::from("Window")).dom()),
            ("toast", Toast::create(AzString::from("Saved")).dom()),
            (
                "tooltip",
                Tooltip::new(user_content(), AzString::from("Explains it")).dom(),
            ),
            (
                "tree_view",
                TreeView::new(
                    TreeViewNode::new("root")
                        .with_expanded(true)
                        .with_child(TreeViewNode::new("child")),
                )
                .dom(),
            ),
            // The HTML input types built on existing widgets (W1): the same
            // lints hold for every mode.
            (
                "text_input (password)",
                TextInput::create_password()
                    .with_text(AzString::from("hunter2"))
                    .dom(),
            ),
            (
                "text_input (search)",
                TextInput::create_search()
                    .with_text(AzString::from("query"))
                    .dom(),
            ),
            (
                "text_input (search, flora)",
                TextInput::create_search()
                    .with_theme(super::themes::UiTheme::Flora)
                    .with_text(AzString::from("query"))
                    .dom(),
            ),
            (
                "text_input (email)",
                TextInput::create_email()
                    .with_text(AzString::from("someone@example.com"))
                    .dom(),
            ),
            ("date_picker (month)", DatePicker::create_month(2026, 9).dom()),
            ("date_picker (week)", DatePicker::create_week(2026, 40).dom()),
            (
                "datetime_local",
                super::datetime_local::DateTimeLocalPicker::create(2026, 9, 29, 14, 5).dom(),
            ),
            (
                "button (submit)",
                Button::create_submit(AzString::from("Send")).dom(),
            ),
            (
                "drop_down (optgroup)",
                DropDown::new(labels(&["None"]))
                    .with_optgroup(AzString::from("Fruit"), labels(&["Apple", "Pear"]))
                    .dom(),
            ),
            (
                "hidden_input",
                super::form::HiddenInput::create(AzString::from("token"), AzString::from("x"))
                    .dom(),
            ),
            (
                "form",
                super::form::Form::create(azul_core::dom::DomVec::from_vec(vec![
                    TextInput::create()
                        .with_name(AzString::from("user"))
                        .dom(),
                    Button::create_submit(AzString::from("Send")).dom(),
                ]))
                .dom(),
            ),
            (
                "accordion (groups)",
                Accordion::new(AccordionSectionVec::from_vec(vec![
                    AccordionSection::new("Local", user_content())
                        .with_count(1)
                        .with_open(true),
                    AccordionSection::new("Cloud / S3", user_content()).with_count(2),
                ]))
                .with_variant(super::accordion::AccordionVariant::Groups)
                .dom(),
            ),
            (
                "address_bar",
                super::address_bar::AddressBar::create(labels(&["This PC", "Home"]))
                    .with_can_go(true, true, true)
                    .dom(),
            ),
            (
                "address_bar (editing)",
                super::address_bar::AddressBar::create(labels(&["This PC"]))
                    .with_path(AzString::from("/home"))
                    .with_editing(true)
                    .dom(),
            ),
            (
                "details_pane",
                super::details_pane::DetailsPane::create(AzString::from("Home"))
                    .with_icon(AzString::from("home"))
                    .with_subtitle(AzString::from("Local Disk"))
                    .with_property(AzString::from("Total size"), AzString::from("456 GB"))
                    .dom(),
            ),
            (
                "tile",
                super::tile::Tile::create(AzString::from("Home"))
                    .with_icon(AzString::from("home"))
                    .with_capacity(super::tile::TileCapacity::create(456, 324))
                    .dom(),
            ),
            (
                "tile (detail)",
                super::tile::Tile::create(AzString::from("S3 Drive"))
                    .with_detail(AzString::from("S3 bucket"))
                    .with_selected(true)
                    .dom(),
            ),
            (
                "info_bar",
                super::info_bar::InfoBar::create(AzString::from(
                    "Click here to download pictures.",
                ))
                .with_icon(AzString::from("info"))
                .with_action(AzString::from("Download pictures"))
                .dom(),
            ),
            (
                "date_picker (inline)",
                DatePicker::create(2026, 9, 12)
                    .with_inline(true)
                    .with_today(2026, 9, 30)
                    // The lit range (a calendar's week): the lints read its wash too.
                    .with_range(
                        super::date_picker::DatePickerState { year: 2026, month: 9, day: 28 },
                        super::date_picker::DatePickerState { year: 2026, month: 10, day: 4 },
                    )
                    .with_accessibility_name("Calendar")
                    .dom(),
            ),
            (
                "statusbar (sync)",
                super::statusbar::StatusBar::new(
                    super::statusbar::StatusBarSegmentVec::from_vec(vec![
                        super::statusbar::StatusBarSegment::new(AzString::from("Filter applied")),
                    ]),
                )
                .with_sync(super::statusbar::StatusBarSync::create(
                    AzString::from("Send/Receive error"),
                    super::statusbar::StatusBarSyncKind::Error,
                ))
                .dom(),
            ),
            (
                "summary_list",
                super::summary_list::SummaryList::create(
                    super::summary_list::SummaryRowVec::from_vec(vec![
                        super::summary_list::SummaryRow::create_group(AzString::from("Today")),
                        super::summary_list::SummaryRow::create(
                            1,
                            AzString::from("Google Mail-Team"),
                            AzString::from("Welcome"),
                        )
                        .with_date(AzString::from("21:12"))
                        .with_unread(true)
                        .with_selected(true),
                        super::summary_list::SummaryRow::create(
                            2,
                            AzString::from("Alice"),
                            AzString::from("Invoice"),
                        )
                        .with_attachment(true),
                    ]),
                )
                .with_scopes(labels(&["All", "Unread"]), 0)
                .dom(),
            ),
            (
                "reading_pane",
                super::reading_pane::ReadingPane::create(
                    AzString::from("Welcome"),
                    AzString::from("Google Mail-Team <mail-noreply@google.com>"),
                )
                .with_date(AzString::from("21:12"))
                .with_field(AzString::from("To"), AzString::from("felix@example.com"))
                .with_attachments(labels(&["invoice.pdf"]))
                .with_info_bar(
                    super::info_bar::InfoBar::create(AzString::from(
                        "Click here to download pictures.",
                    ))
                    .with_action(AzString::from("Download pictures")),
                )
                .with_body(user_content())
                .with_people(labels(&["GM"]), AzString::from("More about: Google Mail-Team"))
                .dom(),
            ),
            (
                "todo_bar",
                super::todo_bar::ToDoBar::create(2026, 9, 12)
                    .with_today(2026, 9, 30)
                    .with_tasks(super::todo_bar::ToDoTaskVec::from_vec(vec![
                        super::todo_bar::ToDoTask::create(1, AzString::from("Reply to Alice"))
                            .with_due(AzString::from("Today")),
                        super::todo_bar::ToDoTask::create(2, AzString::from("Book flights"))
                            .with_done(true),
                    ]))
                    .dom(),
            ),
            (
                "wizard_layout",
                super::wizard_layout::WizardLayout::create(
                    AzString::from("Add account"),
                    labels(&["Address", "Server", "Done"]),
                )
                .with_current_step(1)
                .with_page(user_content())
                .dom(),
            ),
            (
                "wizard_layout (banner)",
                super::wizard_layout::WizardLayout::create(
                    AzString::from("AzOffice Setup"),
                    labels(&["License", "Folder", "Install"]),
                )
                .with_current_step(1)
                .with_style(super::wizard_layout::WizardLayoutStyle::Banner)
                .with_subtitle(AzString::from("Where should AzOffice be installed?"))
                .with_icon(AzString::from("install_desktop"))
                .with_validation(AzString::from("Choose a folder to install into."))
                .with_page(user_content())
                .dom(),
            ),
            (
                "wizard_layout (side panel)",
                super::wizard_layout::WizardLayout::create(
                    AzString::from("AzOffice Setup"),
                    labels(&["Introduction", "License", "Installation", "Summary"]),
                )
                .with_current_step(2)
                .with_style(super::wizard_layout::WizardLayoutStyle::SidePanel)
                .with_icon(AzString::from("install_desktop"))
                .with_can_go_back(false)
                .with_page(user_content())
                .dom(),
            ),
            (
                "path_input",
                super::path_input::PathInput::create(AzString::from("/opt/AzOffice"))
                    .with_accessibility_name(AzString::from("Destination folder"))
                    .dom(),
            ),
            (
                "wizard_pages (welcome)",
                super::wizard_pages::WizardWelcomePage::create(
                    AzString::from("Welcome to the AzOffice Setup Wizard"),
                    AzString::from("This will install AzOffice on your computer."),
                )
                .with_logo(AzString::from("install_desktop"))
                .dom(),
            ),
            (
                "wizard_pages (license)",
                super::wizard_pages::WizardLicensePage::create(AzString::from(
                    "Permission is hereby granted.\n\nThe software is provided as is.",
                ))
                .dom(),
            ),
            (
                "wizard_pages (destination)",
                super::wizard_pages::WizardDestinationPage::create(
                    AzString::from("/opt/AzOffice"),
                    1 << 30,
                )
                .with_available(1 << 29)
                .dom(),
            ),
            (
                "wizard_pages (components)",
                super::wizard_pages::WizardComponentsPage::create(
                    super::wizard_pages::WizardComponentVec::from_vec(vec![
                        super::wizard_pages::WizardComponent::create(
                            AzString::from("Program files"),
                            300 << 20,
                        )
                        .with_required(true),
                        super::wizard_pages::WizardComponent::create(
                            AzString::from("Writer"),
                            120 << 20,
                        )
                        .with_depth(1)
                        .with_description(AzString::from("Documents and letters")),
                    ]),
                )
                .dom(),
            ),
            (
                "wizard_pages (options)",
                super::wizard_pages::WizardOptionsPage::create(
                    super::wizard_pages::WizardOptionVec::from_vec(vec![
                        super::wizard_pages::WizardOption::create(
                            AzString::from("Create a desktop shortcut"),
                            true,
                        )
                        .with_description(AzString::from("On every user's desktop")),
                        super::wizard_pages::WizardOption::create(AzString::from("For me only"), true)
                            .with_group(1),
                        super::wizard_pages::WizardOption::create(AzString::from("For all users"), false)
                            .with_group(1),
                    ]),
                )
                .dom(),
            ),
            (
                "wizard_pages (summary)",
                super::wizard_pages::WizardSummaryPage::create(
                    azul_core::window::StringPairVec::from_const_slice(&[]),
                )
                .with_row(AzString::from("Destination folder"), AzString::from("/opt/AzOffice"))
                .dom(),
            ),
            (
                "wizard_pages (progress)",
                super::wizard_pages::WizardProgressPage::create(42.0)
                    .with_current_item(AzString::from("Copying azword.dll"))
                    .with_log(labels(&["Created /opt/AzOffice"]))
                    .with_show_log(true)
                    .dom(),
            ),
            (
                "wizard_pages (finish)",
                super::wizard_pages::WizardFinishPage::create(
                    AzString::from("Completing the AzOffice Setup Wizard"),
                    AzString::from("Setup has installed AzOffice."),
                )
                .with_options(super::wizard_pages::WizardOptionVec::from_vec(vec![
                    super::wizard_pages::WizardOption::create(AzString::from("Launch AzOffice now"), true),
                ]))
                .dom(),
            ),
            (
                "shortcut_recorder",
                super::shortcut_recorder::ShortcutRecorder::create()
                    .with_accessibility_name(AzString::from("Command palette"))
                    .with_hotkey(azul_core::global_hotkey::GlobalHotkey::create(
                        azul_core::global_hotkey::HotkeyModifiers {
                            ctrl: true,
                            alt: false,
                            shift: true,
                            meta: false,
                        },
                        azul_core::window::VirtualKeyCode::P,
                    ))
                    .dom(),
            ),
            (
                "shortcut_recorder (recording)",
                super::shortcut_recorder::ShortcutRecorder::create()
                    .with_recording(true)
                    .dom(),
            ),
            (
                "standard_dialogs (message box)",
                super::standard_dialogs::MessageBox::create(
                    super::standard_dialogs::MessageBoxKind::Warning,
                    AzString::from("Replace the existing file?"),
                    AzString::from("A file named Report.docx already exists."),
                )
                .with_buttons(labels(&["Replace", "Cancel"]), 1)
                .with_dont_ask(AzString::from("Don't ask again"), false)
                .dom(),
            ),
            (
                "standard_dialogs (message box with steps)",
                super::standard_dialogs::MessageBox::create(
                    super::standard_dialogs::MessageBoxKind::Warning,
                    AzString::from("Order 3 servers at Hetzner?"),
                    AzString::from("Hetzner bills from the order on."),
                )
                .with_steps(labels(&["Order 3 x SX65-2", "Provision each into a slot"]))
                .with_buttons(labels(&["Cancel", "Order"]), 1)
                .with_destructive_button(1, AzString::from("Costs money."))
                .dom(),
            ),
            (
                "standard_dialogs (about)",
                super::standard_dialogs::AboutDialog::create(
                    AzString::from("AzOffice"),
                    AzString::from("Version 1.0.0"),
                )
                .with_icon(AzString::from("apps"))
                .with_copyright(AzString::from("Copyright 2026 Azul contributors"))
                .with_credit(AzString::from("azul"), AzString::from("MIT"))
                .dom(),
            ),
            (
                "standard_dialogs (progress)",
                super::standard_dialogs::ProgressDialog::create(AzString::from("Copying 12 files"), 42.0)
                    .with_detail(AzString::from("report.docx"))
                    .dom(),
            ),
            (
                "standard_dialogs (login)",
                super::standard_dialogs::LoginDialog::create(AzString::from("Sign in to AzOffice"))
                    .with_error(AzString::from("The password is wrong."))
                    .with_remember(AzString::from("Remember me"), false)
                    .dom(),
            ),
            (
                "standard_dialogs (find / replace)",
                super::standard_dialogs::FindReplaceDialog::create(AzString::from("azul"))
                    .with_replace(AzString::from("Azul"))
                    .with_status(AzString::from("3 of 12"))
                    .dom(),
            ),
            (
                "timeline",
                super::timeline::Timeline::create(
                    super::timeline::TimelineTrackVec::from_vec(vec![
                        super::timeline::TimelineTrack::create(
                            1,
                            AzString::from("V1"),
                            super::timeline::TimelineTrackKind::Video,
                        )
                        .with_clip(
                            super::timeline::TimelineClip::create(
                                11,
                                0.0,
                                2.0,
                                AzString::from("pier.mp4"),
                            )
                            .with_selected(true),
                        ),
                        super::timeline::TimelineTrack::create(
                            2,
                            AzString::from("A1"),
                            super::timeline::TimelineTrackKind::Audio,
                        )
                        .with_clip(
                            super::timeline::TimelineClip::create(
                                21,
                                0.5,
                                3.0,
                                AzString::from("voice.wav"),
                            )
                            .with_tint(super::timeline::TimelineClipTint::Audio),
                        ),
                    ]),
                    10.0,
                )
                .with_playhead(1.0)
                .with_view(0.0, 80.0)
                .with_view_width(800.0)
                .dom(),
            ),
            (
                "selection_adorner",
                super::selection_adorner::SelectionAdorner::create(user_content(), 400.0, 300.0)
                    .with_item(
                        super::selection_adorner::AdornerItem::create(
                            super::selection_adorner::AdornerFrame::create(20.0, 20.0, 100.0, 60.0),
                        )
                        .with_selected(true),
                    )
                    .with_accessibility_name(AzString::from("Slide 1"))
                    .dom(),
            ),
            (
                "thumbnail_strip",
                super::thumbnail_strip::ThumbnailStrip::create(
                    super::thumbnail_strip::ThumbnailItemVec::from_vec(vec![
                        super::thumbnail_strip::ThumbnailItem::create(
                            user_content(),
                            AzString::from("1"),
                            AzString::from("Slide 1"),
                        )
                        .with_section(AzString::from("Intro"))
                        .with_selected(true),
                        super::thumbnail_strip::ThumbnailItem::create(
                            user_content(),
                            AzString::from("2"),
                            AzString::from("Slide 2"),
                        )
                        .with_badge(AzString::from("star")),
                    ]),
                )
                .with_accessibility_name(AzString::from("Slides"))
                .dom(),
            ),
        
        ];
        // The app shells, each with placeholder content (`shells::fixtures`).
        all.extend(super::shells::fixtures::every_shell());
        // The tab buttons and their revealing ribbon, the pies and the tab
        // overview with its button.
        all.push((
            "tabs (buttons, revealing)",
            TabHeader::create(labels(&["One", "Two"]))
                .with_style(super::tabs::TabStyle::Pills)
                .with_reveal(super::tab_reveal::TabReveal::create(
                    super::tab_reveal::TabClickBehaviour::HoverRevealDoubleClickLock,
                ))
                .dom(),
        ));
        all.push((
            "ribbon (buttons on leather, revealing)",
            super::ribbon::Ribbon::new(super::ribbon::RibbonTabVec::from_vec(vec![
                super::ribbon::RibbonTab::new(AzString::from("Home")),
                super::ribbon::RibbonTab::new(AzString::from("View")),
            ]))
            .with_tab_style(super::tabs::TabStyle::Pills)
            .with_reveal(super::tab_reveal::TabReveal::create(
                super::tab_reveal::TabClickBehaviour::HoverRevealDoubleClickLock,
            ))
            .with_strip_end(super::tab_overview::TabOverviewButton::create(3).dom())
            .dom_desktop(),
        ));
        all.push((
            "pie_marker",
            super::pie_marker::PieMarker::create(0.4, super::pie_marker::PieTone::Busy)
                .with_label(AzString::from("Syncing"))
                .dom(),
        ));
        all.push((
            "tab_overview",
            super::tab_overview::TabOverview::create(
                super::tab_overview::TabOverviewItemVec::from_vec(vec![
                    super::tab_overview::TabOverviewItem::create(
                        AzString::from("folder"),
                        AzString::from("Documents"),
                        AzString::from("Home / Documents"),
                        AzString::from("\u{2303}1"),
                    ),
                ]),
                0,
            )
            .dom(),
        ));
        // The spreadsheet grid, with a block of numbers as its data.
        all.push(("cell_grid", super::cell_grid::fixtures::small().dom()));
        // The rich-text editor with its toolbar and a block of every kind.
        all.push((
            "rich_text_editor",
            super::rich_text_editor::fixtures::sample().dom(),
        ));
        // The close guard around a window's content, asking its "Save
        // changes?" question (a message box in a modal).
        all.push((
            "close_guard",
            super::close_guard::CloseGuard::create(user_content(), AzString::from("Report"))
                .with_title(AzString::from("Notes"))
                .with_dirty(true)
                .with_asking(true)
                .dom(),
        ));
        // The date repeat picker: weekly on two days, ending after ten times.
        all.push((
            "date_repeat_picker",
            super::date_repeat_picker::fixtures::sample().dom(),
        ));
        // The data table: 1,000 rows of five columns, a 400 x 300 window.
        all.push(("data_table", super::data_table::fixtures::small().dom()));
        // The chart: three series of bars over four categories, a legend and
        // the table view.
        all.push(("chart", super::chart::fixtures::sample().dom()));
        // The toolbar: a labelled button, toggles, a separator, a menu
        // button, a disabled tool, a spacer and an embedded control; and the
        // same bar too narrow for them (the more button).
        all.push(("toolbar", super::toolbar::fixtures::sample().dom()));
        all.push((
            "toolbar (overflow)",
            super::toolbar::fixtures::sample().with_available_width(240.0).dom(),
        ));
        // The token input: two chips, "al" typed, three suggestions showing
        // (one highlighted).
        all.push(("token_input", super::token_input::fixtures::sample().dom()));
        // The icon grid: 40 files in a 400 x 300 viewport (the rows in view
        // only), two selected, the scroll bar.
        all.push(("icon_grid", super::icon_grid::fixtures::sample().dom()));
        // The money input: 1.234,56 EUR in German (the code after the
        // field), and an empty dollar field (the code before it).
        all.push((
            "money_input",
            super::money_input::fixtures::sample().dom(),
        ));
        all.push((
            "money_input (empty, en)",
            super::money_input::fixtures::empty_dollars().dom(),
        ));
        // The key hint: the words of a shortcut hint as paragraphs and one icon for each key
        // symbol (control, command, an arrow), and a hint with no key symbol (one paragraph).
        all.push((
            "key_hint",
            super::key_hint::key_hint_dom("\u{2303}T new tab \u{b7} \u{2318}W close \u{2191}\u{2193}"),
        ));
        all.push(("key_hint (words only)", super::key_hint::key_hint_dom("Ctrl+T new tab")));
        // The gauge: a CPU dial at 73% (the warning band), and as a bar.
        all.push(("gauge", super::gauge::fixtures::sample().dom()));
        all.push(("gauge (linear)", super::gauge::fixtures::linear().dom()));
        // The date range picker: 4 - 10 March 2026 picked, March and April
        // shown, the default presets.
        all.push((
            "date_range_picker",
            super::date_range_picker::fixtures::sample().dom(),
        ));
        // The reference picker: "acme" typed - two customers and the
        // "create" row, on the combobox.
        all.push((
            "reference_picker",
            super::reference_picker::fixtures::sample().dom(),
        ));
        // The terminal view: a prompt, a listing, a selection, a cursor
        // (rendered by its VirtualView; the manifest sees the host).
        all.push((
            "terminal_view",
            super::terminal_view::fixtures::sample().dom(),
        ));
        // The seek bar: a minute into a nine-minute track, loaded to five,
        // three chapters.
        all.push((
            "seek_bar",
            super::seek_bar::SeekBar::create(72.0, 562.0)
                .with_buffered(300.0)
                .with_chapters(azul_css::F32Vec::from_vec(alloc::vec![0.0, 120.0, 400.0]))
                .with_accessibility_name("Playback position")
                .dom(),
        ));
        // The media controls: playing, shuffle and repeat, a volume.
        all.push((
            "media_controls",
            super::media_controls::MediaControls::create(true)
                .with_shuffle_repeat(true, super::media_controls::MediaRepeat::All)
                .with_volume(0.8)
                .with_accessibility_name("Player")
                .dom(),
        ));
        // The waveform: sixteen peaks, a quarter played.
        all.push((
            "waveform",
            super::waveform::Waveform::create(
                azul_css::F32Vec::from_vec(alloc::vec![
                    0.2, 0.5, 0.9, 0.4, 0.7, 0.3, 1.0, 0.6, 0.2, 0.8, 0.5, 0.1, 0.6, 0.9, 0.3, 0.4,
                ]),
                30.0,
                120.0,
            )
            .with_accessibility_name("Position")
            .dom(),
        ));
        // The level meter: well into the amber, named.
        all.push((
            "level_meter",
            super::level_meter::LevelMeter::create(80.0)
                .with_accessibility_name("Level")
                .dom(),
        ));
        // The code view: a short function, the caret on its second line -
        // its lines (the DOM of its VirtualView) drawn in place, so their
        // inks are read on the view's own ground.
        all.push(("code_view", super::code_view::fixtures::sample_with_lines()));
        all
    }

    /// THE convention. A widget that trips this has attached box-model CSS, a
    /// callback, a `tab_index`, a dataset or children to a node that owns no
    /// rect — all of which the layout engine silently discards.
    #[test]
    fn no_widget_attaches_state_to_a_rect_less_text_node() {
        let mut bad = Vec::new();
        for (name, dom) in every_widget_dom() {
            walk(&dom, name, &mut bad);
        }
        assert!(
            bad.is_empty(),
            "widget label convention violated ({} site(s)):\n{}",
            bad.len(),
            bad.join("\n"),
        );
    }

    /// A guard on the guard: the walk must be able to SEE a violation, or the
    /// test above would pass vacuously the day someone breaks `inert_state_on`.
    #[test]
    fn the_walk_reports_a_deliberately_broken_text_node() {
        use azul_core::dom::TabIndex;

        let mut leaf =
            Dom::create_text_do_not_use_without_block_level_wrapper(AzString::from("bare"));
        leaf.root.set_css("width: 10px;");
        let broken = Dom::create_div().with_child(leaf.with_tab_index(TabIndex::Auto));

        let mut bad = Vec::new();
        walk(&broken, "fixture", &mut bad);

        assert_eq!(bad.len(), 1, "the walk missed a hand-broken text node");
        assert!(bad[0].contains("css props"), "{}", bad[0]);
        assert!(bad[0].contains("tab_index"), "{}", bad[0]);
    }
}
#[cfg(test)]
mod no_italic {
    //! No widget sets its words in italic: the UI's words are upright, its
    //! placeholders and snippets too. Italic is for document content, which
    //! the app sets (a rich text's emphasis, a map's water names).

    use azul_core::dom::Dom;
    use azul_css::props::{basic::font::StyleFontStyle, property::CssProperty};

    /// The paths of the nodes under `dom` that declare an italic or oblique
    /// face, in any state.
    fn italic_nodes(dom: &Dom, path: &str, out: &mut Vec<String>) {
        let italic = dom.root.style.iter_inline_properties().any(|(p, _)| {
            matches!(
                p,
                CssProperty::FontStyle(v)
                    if matches!(v.get_property(), Some(StyleFontStyle::Italic | StyleFontStyle::Oblique(_)))
            )
        });
        if italic {
            out.push(path.to_string());
        }
        for (i, child) in dom.children.as_ref().iter().enumerate() {
            italic_nodes(child, &alloc::format!("{path}/{i}"), out);
        }
    }

    #[test]
    fn no_widget_sets_its_words_in_italic() {
        let mut found = Vec::new();
        for (name, dom) in super::label_convention::every_widget_dom() {
            let mut nodes = Vec::new();
            italic_nodes(&dom, name, &mut nodes);
            found.extend(nodes);
        }
        assert!(found.is_empty(), "italic in widget styles: {found:?}");
    }
}

#[cfg(test)]
mod theme_pairs {
    //! Workspace-level guard for invariant I8 of the theme-chain analysis
    //! (2026-09-12): a dark twin never ships without its light half, and
    //! never BEFORE it.
    //!
    //! Inline declarations resolve last-match-wins (`prop_cache.rs`,
    //! `get_property_slow`), and the widgets rely on that ordering: the
    //! widget declares its light face, the theme module appends the
    //! `dark_theme(..)` twins after it. Two things can go wrong by hand and
    //! nothing else catches either: a twin whose light counterpart was
    //! never declared (the light window gets the UA default, the dark one a
    //! widget colour — the halves come from different files), and a twin
    //! pushed before its light value (dead under the dark theme: the later
    //! unconditional value wins there too). Build pairs with
    //! `CssPropertyWithConditions::themed*` and neither can happen; this
    //! walk catches whatever is still built by hand.
    //!
    //! Scope, mechanically: every node of every widget `dom()` in the lint
    //! manifest (`label_convention::every_widget_dom`), its inline
    //! declarations only (the theme module writes them there). For each
    //! declaration carrying a `Theme(Dark)` condition, there must be an
    //! EARLIER declaration of the same property type whose conditions are the
    //! same pseudo-states (in the same order) and no `Theme(Dark)` — the
    //! unconditional light value, the `light_theme(..)` value, or the
    //! `on_hover(..)` to a `dark_on_hover(..)`. The "vice versa" (a light
    //! colour with no twin) is NOT a violation: a surface that is its own
    //! colour keeps it in dark mode by design (see `hover_bg_both`).
    use azul_core::dom::Dom;
    use azul_css::dynamic_selector::CssPropertyWithConditions;

    /// Sites the walk flags that are KNOWN and being fixed elsewhere: one
    /// `(widget name, message prefix, reason)` per entry. Empty means every
    /// widget is clean; an entry masks every finding of that widget whose
    /// message contains the prefix (`the_known_list_masks_only_live_findings`
    /// rejects an entry that masks nothing).
    const KNOWN_HALF_PAIRS: &[(&str, &str, &str)] = &[
        // The list view's root used to be listed here (a dark ink with no
        // light half): it follows the app theme now, every theme's ink with
        // its twin (`themes::flat::list_view_look`, `flora::list_view_look`).
        // The tree view's label used to be listed here twice (its root row's
        // and its first child's label): the label now declares its light ink
        // beside the dark twin (`themes::flat::TREE_LABEL_STYLE`), so the pair is
        // whole wherever the tree is built - the shells' navigation pane
        // embeds it at paths no mask could name.
    ];

    /// Every half-pair in one node's inline declarations, as messages. The
    /// ONE message builder: the walk, the self-test and the known-list
    /// staleness check all read these, so a prefix that matched a reported
    /// finding matches here too.
    fn findings(props: &[CssPropertyWithConditions], widget: &str, path: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (i, twin) in props.iter().enumerate() {
            if !twin.is_dark_twin() {
                continue;
            }
            let ty = twin.property.get_type();
            let states = twin.pseudo_state_conditions();
            // A dark twin's light half is the same property, in the same
            // states AND the same app theme: a flora dark value paired with
            // a flat light one is no pair.
            let themes = twin.theme_names();
            let counterpart_at = props.iter().position(|p| {
                p.property.get_type() == ty
                    && p.is_light_half()
                    && p.pseudo_state_conditions() == states
                    && p.theme_names() == themes
            });
            match counterpart_at {
                None => out.push(format!(
                    "{widget}: node {path} declares a dark twin for {ty:?} (states {states:?}) \
                     with NO light counterpart — the light window gets the UA default here"
                )),
                Some(j) if j > i => out.push(format!(
                    "{widget}: node {path} pushes the dark twin for {ty:?} (states {states:?}) \
                     at #{i}, BEFORE its light value at #{j} — dead under the dark theme \
                     (last match wins)"
                )),
                Some(_) => {}
            }
        }
        out
    }

    fn is_known(widget: &str, msg: &str) -> bool {
        KNOWN_HALF_PAIRS
            .iter()
            .any(|(w, prefix, _)| *w == widget && msg.contains(prefix))
    }

    fn inline_props(node: &Dom) -> Vec<CssPropertyWithConditions> {
        node.root
            .style
            .iter_inline_properties()
            .map(|(p, conds)| CssPropertyWithConditions {
                property: p.clone(),
                apply_if: conds.clone(),
            })
            .collect()
    }

    /// Every finding in the widget's tree, known ones included.
    fn walk_raw(node: &Dom, widget: &str, path: &str, out: &mut Vec<String>) {
        out.extend(findings(&inline_props(node), widget, path));
        for (i, child) in node.children.as_ref().iter().enumerate() {
            walk_raw(child, widget, &format!("{path}/{i}"), out);
        }
    }

    /// The findings of every widget in the manifest, known ones included.
    fn all_raw_findings() -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for (widget, dom) in super::label_convention::every_widget_dom() {
            let mut raw = Vec::new();
            walk_raw(&dom, widget, "root", &mut raw);
            out.extend(raw.into_iter().map(|m| (widget, m)));
        }
        out
    }

    #[test]
    fn every_widget_dark_twin_has_a_light_half_declared_before_it() {
        let bad: Vec<String> = all_raw_findings()
            .into_iter()
            .filter(|(widget, msg)| !is_known(widget, msg))
            .map(|(_, msg)| msg)
            .collect();
        assert!(
            bad.is_empty(),
            "{} half-pair(s) in the widget styles:\n  {}\n\nBuild the pair with \
             CssPropertyWithConditions::themed / themed_on_hover / themed_on_active (light \
             value first), or list the site in KNOWN_HALF_PAIRS with the reason.",
            bad.len(),
            bad.join("\n  ")
        );
    }

    /// A guard on the guard: the walk must SEE both failure shapes, and the
    /// builder's shape must be clean.
    #[test]
    fn the_walk_reports_a_missing_half_and_a_reversed_pair() {
        use azul_css::props::{basic::color::ColorU, property::CssProperty, style::StyleTextColor};
        let c = |v: u8| {
            CssProperty::const_text_color(StyleTextColor {
                inner: ColorU::rgb(v, v, v),
            })
        };
        // Missing half.
        let bad = findings(&[CssPropertyWithConditions::dark_mode(c(1))], "fixture", "root");
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad[0].contains("NO light counterpart"), "{}", bad[0]);
        // Reversed pair.
        let bad = findings(
            &[
                CssPropertyWithConditions::dark_mode(c(1)),
                CssPropertyWithConditions::simple(c(2)),
            ],
            "fixture",
            "root",
        );
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad[0].contains("BEFORE its light value"), "{}", bad[0]);
        // The builder's shape is clean, in every state.
        let mut props: Vec<_> = CssPropertyWithConditions::themed(c(1), c(2)).into();
        props.extend(CssPropertyWithConditions::themed_on_hover(c(3), c(4)));
        props.extend(CssPropertyWithConditions::themed_on_active(c(5), c(6)));
        let bad = findings(&props, "fixture", "root");
        assert!(bad.is_empty(), "{bad:?}");
        // A hover twin is NOT paired by a resting light value.
        let bad = findings(
            &[
                CssPropertyWithConditions::simple(c(1)),
                CssPropertyWithConditions::dark_on_hover(c(2)),
            ],
            "fixture",
            "root",
        );
        assert_eq!(bad.len(), 1, "{bad:?}");
    }

    /// An entry in `KNOWN_HALF_PAIRS` that masks nothing is stale and must
    /// go: the finding it parked was fixed, so the parking is now hiding
    /// whatever appears next under the same prefix.
    #[test]
    fn the_known_list_masks_only_live_findings() {
        let raw = all_raw_findings();
        for (w, prefix, reason) in KNOWN_HALF_PAIRS {
            assert!(
                raw.iter().any(|(widget, msg)| widget == w && msg.contains(prefix)),
                "KNOWN_HALF_PAIRS entry ({w}, {prefix:?}) masks nothing any more — delete it \
                 (reason on file: {reason})"
            );
        }
    }
}

#[cfg(test)]
mod var_fallbacks {
    //! Every `var()` declares a fallback, so an unknown or mistyped variable
    //! always degrades to a working value - there is no manifest of a theme's
    //! variables to check a name against, only this rule. The parser warns at
    //! runtime (`CssParseWarnMsgInner::VarWithoutFallback`); for the widgets
    //! it is an ERROR, here, over the same manifest the pair lint walks: every
    //! node's own declarations and every stylesheet attached to its subtree.
    use azul_core::dom::Dom;
    use azul_css::css::Css;

    /// Every fallback-less `var()` in `css`, as messages.
    fn findings(css: &Css, widget: &str, path: &str) -> Vec<String> {
        css.rules()
            .flat_map(|r| r.declarations.as_ref().iter())
            .filter_map(azul_css::css::CssDeclaration::var_without_fallback)
            .map(|name| {
                format!("{widget}: node {path} reads var(--{name}) without a fallback")
            })
            .collect()
    }

    fn walk(node: &Dom, widget: &str, path: &str, out: &mut Vec<String>) {
        out.extend(findings(&node.root.style, widget, path));
        for sheet in node.css.as_ref() {
            out.extend(findings(sheet, widget, path));
        }
        for (i, child) in node.children.as_ref().iter().enumerate() {
            walk(child, widget, &format!("{path}/{i}"), out);
        }
    }

    #[test]
    fn every_widget_var_declares_a_fallback() {
        let mut bad = Vec::new();
        for (widget, dom) in super::label_convention::every_widget_dom() {
            walk(&dom, widget, "root", &mut bad);
        }
        assert!(
            bad.is_empty(),
            "{} var() without a fallback in the widget styles:\n  {}\n\nWrite \
             `var(--name, <fallback>)`, e.g. `var(--azul-button-face, system:button-face)`.",
            bad.len(),
            bad.join("\n  ")
        );
    }

    /// A guard on the guard: the walk sees both channels, and a fallback
    /// (even one that is itself a variable with a fallback) is clean.
    #[test]
    fn the_walk_reports_a_var_without_a_fallback() {
        let fixture = Dom::create_div()
            .with_style(Css::parse_inline("color: var(--fg);"))
            .with_child(Dom::create_div().with_css(".x { width: var(--w); }"))
            .with_child(Dom::create_div().with_style(Css::parse_inline(
                "color: var(--fg, var(--accent, #000000)); background: var(--bg, #ffffff);",
            )));
        let mut bad = Vec::new();
        walk(&fixture, "fixture", "root", &mut bad);
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad[0].contains("node root reads var(--fg)"), "{}", bad[0]);
        assert!(bad[1].contains("node root/0 reads var(--w)"), "{}", bad[1]);
    }
}

#[cfg(test)]
mod wheel_ownership {
    //! Workspace-level guard for the wheel rule (bug W1, 2026-09-21): a wheel
    //! over a CLOSED control belongs to the page, not to the control.
    //!
    //! Every platform toolkit and every browser agrees: wheeling over a
    //! closed `<select>`, over a slider or over a colour swatch scrolls the
    //! nearest scrollable ancestor and leaves the control's value alone
    //! (Chrome and Firefox both dropped wheel-to-change on `<select>`; a
    //! range input never had it). A control that listens for `Scroll` cannot
    //! honour that rule for free — the listener fires whether or not the
    //! control is focused or open — so the rule is enforced here, over the
    //! widget set as a whole: only a widget whose whole purpose IS the
    //! gesture may register a `Scroll` handler at all.
    //!
    //! Scope: the widget DOMs of the lint manifest
    //! (`all_widget_doms_for_lint`), i.e. what `dom()` emits. The map's
    //! wheel-to-zoom handler is registered inside its `VirtualView` render
    //! callback (`map::map_widget_render`, map.rs ~2802) and is therefore out
    //! of this walk's reach; the rule it obeys is the other half of W1 — a
    //! widget that DOES take the wheel must veto the page scroll — which the
    //! wheel handlers assert for themselves.
    use azul_core::{
        dom::Dom,
        events::{EventFilter, FocusEventFilter, HoverEventFilter, WindowEventFilter},
    };

    /// Names of the manifest widgets whose `dom()` registers a `Scroll`
    /// handler anywhere in its tree, in manifest order, each named once.
    fn wheel_takers() -> Vec<String> {
        fn takes_the_wheel(node: &Dom) -> bool {
            node.root.get_callbacks().as_ref().iter().any(|cb| {
                matches!(
                    cb.event,
                    EventFilter::Hover(HoverEventFilter::Scroll)
                        | EventFilter::Focus(FocusEventFilter::Scroll)
                        | EventFilter::Window(WindowEventFilter::Scroll)
                )
            })
        }
        fn walk(node: &Dom, widget: &str, out: &mut Vec<String>) {
            if takes_the_wheel(node) && !out.iter().any(|w| w == widget) {
                out.push(widget.to_string());
            }
            for child in node.children.as_ref() {
                walk(child, widget, out);
            }
        }

        let mut out = Vec::new();
        for (widget, dom) in super::all_widget_doms_for_lint() {
            walk(&dom, widget, &mut out);
        }
        out
    }

    #[test]
    fn a_closed_control_leaves_the_wheel_to_the_page() {
        // The time picker's two spinner columns are the one sanctioned
        // exception: a stepper column IS a wheel affordance, the way a native
        // time field is. Everything else — the drop-down trigger, the slider,
        // the colour swatch, the number input, the segmented control — stays
        // deaf to the wheel so the gesture reaches the scrollable ancestor.
        // `datetime_local` is not a second exception: its time half IS the
        // time picker, spinner columns and all. The cell grid is not a
        // closed control but a scroll surface: it scrolls by whole rows
        // (`cell_grid::on_grid_wheel`) and claims the gesture, as a scroll
        // box would.
        assert_eq!(
            wheel_takers(),
            vec![
                "time_picker".to_string(),
                "datetime_local".to_string(),
                "cell_grid".to_string(),
                // The data table scrolls by whole rows too.
                "data_table".to_string(),
                // So does the icon grid.
                "icon_grid".to_string(),
                // The terminal view scrolls its scrollback (by pixels, or
                // reports the wheel to the program in it).
                "terminal_view".to_string(),
                // The code view scrolls by whole lines.
                "code_view".to_string(),
            ],
            "a widget started listening for the wheel: a closed control must leave the gesture to \
             the page under it",
        );
    }
}

pub mod themes;

#[cfg(test)]
mod chrome_text_is_not_selectable {
    //! A widget's OWN text - a button's label, a tab's caption, a menu item, a
    //! dropdown's current value - is chrome, not content. No toolkit lets a
    //! drag across it paint a text selection, and azul's default (`user-select`
    //! unset means selectable, `solver3::getters::is_text_selectable`) makes
    //! every one of them selectable.
    //!
    //! The rule this pins: text a WIDGET wrote is not selectable; text the USER
    //! put in is. The widget-owned carriers all go through
    //! `widgets::widget_p_with_text` / `widget_p_chrome`, so the rule rides on
    //! that one sheet — an editable carrier (TextInput, TextArea) deliberately
    //! keeps plain `widget_p`.

    use azul_core::{
        dom::{Dom, NodeId, NodeType},
        styled_dom::StyledDom,
    };
    use azul_css::{
        css::{Css, CssDeclaration, CssPathSelector},
        props::property::CssPropertyType,
    };

    /// The node's OWN component sheet (attached to this `Dom`, `*` path)
    /// declares `ty`.
    fn own_sheet_sets(node: &Dom, ty: CssPropertyType) -> bool {
        node.css.as_ref().iter().any(|sheet| {
            sheet.rules.as_ref().iter().any(|rule| {
                let global = matches!(
                    rule.path.selectors.as_ref().first(),
                    None | Some(CssPathSelector::Global)
                );
                global
                    && rule.declarations.as_ref().iter().any(|d| match d {
                        CssDeclaration::Static(p) => p.get_type() == ty,
                        CssDeclaration::Dynamic(_) | CssDeclaration::CustomProperty(_) => false,
                    })
            })
        })
    }

    /// Is `node_id` selectable, asked exactly the way the pointer path asks it
    /// (`LayoutWindow::process_mouse_click_for_selection` and the shell's
    /// drag-arming check both call this with the HIT node).
    fn selectable(sd: &StyledDom, node_id: NodeId) -> bool {
        let states = sd.styled_nodes.as_container();
        crate::solver3::getters::is_text_selectable(
            sd,
            node_id,
            &states[node_id].styled_node_state,
        )
    }

    /// `body(0) > p(1) > text(2)` out of whatever builder is handed in.
    fn styled(p: Dom) -> StyledDom {
        let mut dom = Dom::create_body().with_child(p);
        StyledDom::create(&mut dom, Css::empty())
    }

    /// Every `<p>` in the subtree, in pre-order.
    fn paragraphs<'a>(node: &'a Dom, out: &mut Vec<&'a Dom>) {
        if matches!(node.root.get_node_type(), NodeType::P) {
            out.push(node);
        }
        for child in node.children.as_ref() {
            paragraphs(child, out);
        }
    }

    /// The builder's contract: the rule rides on the node's own component
    /// sheet, where `with_css_props` (which every call site uses for its own
    /// style) cannot wipe it.
    ///
    /// EXPECTED TO FAIL TODAY: `widget_p_with_text`'s sheet declares only
    /// `margin-top` and `margin-bottom`, so `own_sheet_sets(.., UserSelect)`
    /// is `false`.
    #[test]
    fn a_widget_text_carrier_declares_user_select_on_its_own_sheet() {
        assert!(
            own_sheet_sets(
                &super::widget_p_with_text("Click me"),
                CssPropertyType::UserSelect
            ),
            "a widget's own text carrier must say it is not selectable"
        );
    }

    /// The same law through the REAL predicate, after the cascade — the
    /// question the hit path actually asks, of the `<p>` and of the text node
    /// under it.
    ///
    /// EXPECTED TO FAIL TODAY: both asserts see `true`, because nothing sets
    /// `user-select` and `is_text_selectable` defaults to selectable.
    #[test]
    fn a_widget_text_carrier_is_not_selectable_after_the_cascade() {
        let sd = styled(super::widget_p_with_text("Click me"));
        assert_eq!(sd.node_data.len(), 3, "premise: body > p > text");
        assert!(
            !selectable(&sd, NodeId::new(1)),
            "a widget's label block is chrome, not selectable text"
        );
        assert!(
            !selectable(&sd, NodeId::new(2)),
            "the glyphs under it are the thing a drag would highlight"
        );
    }

    /// Words one copies out of a widget are content, also in a window whose interface is a frame.
    #[test]
    fn the_words_of_a_message_can_be_selected_in_a_frame() {
        let sd = styled(
            Dom::create_div()
                .with_css("user-select: none;")
                .with_child(super::widget_p_content_with_text("The disk is full"))
                .with_child(super::widget_p_with_text("Try again")),
        );
        let can: Vec<bool> = (1..6).map(|node| selectable(&sd, NodeId::new(node))).collect();
        assert_eq!(can, [false, true, true, false, false], "div, message and its letters, button and its letters");
    }

    /// The other half: ordinary prose the APP wrote stays selectable, so the
    /// fix cannot be "nothing is selectable any more".
    #[test]
    fn an_app_paragraph_is_still_selectable() {
        let sd = styled(Dom::create_p_with_text("user prose"));
        assert!(selectable(&sd, NodeId::new(1)));
        assert!(selectable(&sd, NodeId::new(2)));
    }

    /// And on a real widget, end to end: every `<p>` a Button emits is its
    /// label.
    ///
    /// EXPECTED TO FAIL TODAY for the same reason — the Button label is built
    /// with bare `widget_p()` (`themes/flat.rs`, `themes/flora.rs`), whose
    /// sheet carries the margin reset and nothing else.
    #[test]
    fn a_buttons_label_is_not_selectable() {
        let (_, dom) = super::label_convention::every_widget_dom()
            .into_iter()
            .find(|(name, _)| *name == "button")
            .expect("every_widget_dom must build a button");
        let mut ps = Vec::new();
        paragraphs(&dom, &mut ps);
        assert!(!ps.is_empty(), "premise: a Button emits a label <p>");
        for p in ps {
            assert!(
                own_sheet_sets(p, CssPropertyType::UserSelect),
                "a button's label must not be selectable"
            );
        }
    }

    /// The exception, stated so it cannot be optimised away: `widget_p` is what
    /// the EDITABLE carriers (TextInput, TextArea) build on, and their text is
    /// the user's content.
    #[test]
    fn the_plain_carrier_editables_use_stays_selectable() {
        let sd = styled(super::widget_p().with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper("typed by the user"),
        ));
        assert!(
            selectable(&sd, NodeId::new(1)),
            "widget_p is the editable carriers' base and must not forbid selection"
        );
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
pub(crate) mod theme_contrast {
    //! Every widget follows the theme it is rendered in.
    //!
    //! The widget demo on a dark desktop painted a dark text field on a white
    //! card: the flat theme's fields had dark twins, most other widgets kept
    //! their light colours, and nothing noticed - every widget test asks for
    //! the widget's DECLARATIONS, none asks what a user sees.
    //!
    //! This asks the user's question. Each widget is styled under the macOS
    //! light and dark presets the way a window does it (the cascade runs
    //! under the window's context from the first pass), and for every visible
    //! text node the text colour is composited over the stack of backgrounds
    //! behind it, down to the window canvas. Two findings, both "this widget
    //! did not follow the theme":
    //!
    //! * CONTRAST below 2:1 - dark text on a dark surface, or light on light;
    //! * in the DARK theme, text on a light NEUTRAL surface (relative luminance
    //!   above 0.45, chroma below 0.25) - a light island: legible, and exactly
    //!   the white card on the dark page. A saturated surface (an accent
    //!   button, a yellow warning badge) is the widget's own colour in both
    //!   themes and does not count.
    //!
    //! The 2:1 floor separates "follows the theme" from "does not"; it is not
    //! a WCAG grade, because light values never move and some light-theme
    //! greys are deliberately quiet.
    use std::sync::Arc;

    use azul_core::{
        dom::{Dom, NodeId, NodeType},
        styled_dom::StyledDom,
    };
    use azul_css::{
        dynamic_selector::DynamicSelectorContext,
        props::{
            basic::{
                color::{ColorOrSystem, ColorU, SystemColorRef},
                PhysicalSize,
            },
            layout::LayoutDisplay,
            style::StyleBackgroundContent,
        },
        system::{defaults, SystemStyle, DarkLightMode},
        AzString,
    };

    use crate::solver3::getters;

    /// One theme to render under: its preset and the context a window
    /// builds from it.
    struct Probe {
        theme: DarkLightMode,
        style: Arc<SystemStyle>,
        ctx: DynamicSelectorContext,
    }

    fn probe(theme: DarkLightMode) -> Probe {
        let style = Arc::new(match theme {
            DarkLightMode::Light => defaults::macos_modern_light(),
            DarkLightMode::Dark => defaults::macos_modern_dark(),
        });
        let ctx = DynamicSelectorContext::from_system_style(&style).with_viewport(800.0, 600.0);
        Probe { theme, style, ctx }
    }

    type Rgb = [f32; 3];

    fn rgb(c: ColorU) -> Rgb {
        [f32::from(c.r), f32::from(c.g), f32::from(c.b)]
    }

    fn to_color(c: Rgb) -> ColorU {
        ColorU {
            r: c[0].round() as u8,
            g: c[1].round() as u8,
            b: c[2].round() as u8,
            a: 255,
        }
    }

    /// `top` (straight alpha) over an opaque `base`.
    fn over(top: ColorU, base: Rgb) -> Rgb {
        let a = f32::from(top.a) / 255.0;
        let t = rgb(top);
        [
            t[0] * a + base[0] * (1.0 - a),
            t[1] * a + base[1] * (1.0 - a),
            t[2] * a + base[2] * (1.0 - a),
        ]
    }

    /// WCAG 2 relative luminance of an sRGB colour.
    fn luminance(c: Rgb) -> f32 {
        let lin = |v: f32| {
            let v = v / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    }

    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    fn chroma(c: Rgb) -> f32 {
        let max = c[0].max(c[1]).max(c[2]);
        let min = c[0].min(c[1]).min(c[2]);
        (max - min) / 255.0
    }

    /// The colour one background layer contributes. A gradient counts as the
    /// average of its stops; an image is unknowable here and contributes
    /// nothing.
    fn layer_color(layer: &StyleBackgroundContent, p: &Probe) -> Option<ColorU> {
        let stop = |c: &ColorOrSystem| match c {
            ColorOrSystem::Color(c) => *c,
            ColorOrSystem::System(r) => p.ctx.system_color(*r),
        };
        let average = |colors: Vec<ColorU>| -> Option<ColorU> {
            if colors.is_empty() {
                return None;
            }
            let n = colors.len() as f32;
            let sum = colors.iter().fold([0.0_f32; 4], |acc, c| {
                [
                    acc[0] + f32::from(c.r),
                    acc[1] + f32::from(c.g),
                    acc[2] + f32::from(c.b),
                    acc[3] + f32::from(c.a),
                ]
            });
            Some(ColorU {
                r: (sum[0] / n).round() as u8,
                g: (sum[1] / n).round() as u8,
                b: (sum[2] / n).round() as u8,
                a: (sum[3] / n).round() as u8,
            })
        };
        match layer {
            StyleBackgroundContent::Color(c) => Some(*c),
            StyleBackgroundContent::SystemColor(r) => Some(p.ctx.system_color(*r)),
            StyleBackgroundContent::LinearGradient(g) => {
                average(g.stops.as_ref().iter().map(|s| stop(&s.color)).collect())
            }
            StyleBackgroundContent::RadialGradient(g) => {
                average(g.stops.as_ref().iter().map(|s| stop(&s.color)).collect())
            }
            StyleBackgroundContent::ConicGradient(g) => {
                average(g.stops.as_ref().iter().map(|s| stop(&s.color)).collect())
            }
            StyleBackgroundContent::Image(_) => None,
        }
    }

    /// `node` and its ancestors, root first.
    fn root_path(sd: &StyledDom, node: NodeId) -> Vec<NodeId> {
        let hierarchy = sd.node_hierarchy.as_container();
        let mut path = vec![node];
        let mut cur = hierarchy[node].parent_id();
        while let Some(n) = cur {
            path.push(n);
            cur = hierarchy[n].parent_id();
        }
        path.reverse();
        path
    }

    /// Nothing on `path` is `display: none` or fully transparent.
    fn is_visible(sd: &StyledDom, path: &[NodeId]) -> bool {
        let states = sd.styled_nodes.as_container();
        path.iter().all(|&n| {
            !matches!(
                getters::get_display_property(sd, Some(n)),
                getters::MultiValue::Exact(LayoutDisplay::None)
            ) && getters::get_opacity(sd, n, &states[n].styled_node_state) > 0.0
        })
    }

    /// `body > dom`, cascaded under the probe's context from the first pass.
    fn styled(dom: Dom, p: &Probe) -> StyledDom {
        StyledDom::create_from_dom_with_context(
            Dom::create_body().with_child(dom),
            Some(p.ctx.clone()),
        )
    }

    /// What a user sees at a text node: the composited ink and background.
    fn seen(sd: &StyledDom, text: NodeId, p: &Probe) -> (Rgb, Rgb) {
        let states = sd.styled_nodes.as_container();
        let mut bg = rgb(p.ctx.system_color(SystemColorRef::WindowBackground));
        for n in root_path(sd, text) {
            for layer in getters::get_background_contents(sd, n, &states[n].styled_node_state) {
                if let Some(c) = layer_color(&layer, p) {
                    bg = over(c, bg);
                }
            }
        }
        let ink = getters::get_style_properties(
            sd,
            text,
            Some(&p.style),
            PhysicalSize::new(800.0, 600.0),
        )
        .color;
        (over(ink, bg), bg)
    }

    /// Every finding for one widget under one theme, as messages.
    fn findings(name: &str, dom: Dom, p: &Probe) -> Vec<String> {
        let sd = styled(dom, p);
        let nodes = sd.node_data.as_container();
        let mut out = Vec::new();
        for i in 0..nodes.len() {
            let id = NodeId::new(i);
            let NodeType::Text(text) = nodes[id].get_node_type() else {
                continue;
            };
            let label = text.as_str();
            if label.trim().is_empty() || !is_visible(&sd, &root_path(&sd, id)) {
                continue;
            }
            let (fg, bg) = seen(&sd, id, p);
            let ratio = contrast(fg, bg);
            if ratio < 2.0 {
                out.push(format!(
                    "{name} ({:?}): {label:?} reads {ratio:.2}:1 - ink {:?} on {:?}",
                    p.theme,
                    to_color(fg),
                    to_color(bg),
                ));
            } else if p.theme == DarkLightMode::Dark && luminance(bg) > 0.45 && chroma(bg) < 0.25 {
                out.push(format!(
                    "{name} (Dark): {label:?} sits on the light surface {:?} - a light island",
                    to_color(bg),
                ));
            }
        }
        out
    }

    /// [`findings`] in ONE of the four combinations a user can run: the
    /// widget `build`s for the app theme `theme` (its `ThemeScope`, so a
    /// widget that follows the app theme builds that theme's structure) and
    /// is cascaded the way a window running `theme` in `mode` cascades it -
    /// the theme's `@theme(<name>)` blocks live, the others dropped. The
    /// probes above ask the default theme only; this asks flora too.
    pub(crate) fn findings_under(
        theme: crate::widgets::themes::UiTheme,
        mode: DarkLightMode,
        name: &str,
        build: impl FnOnce() -> Dom,
    ) -> Vec<String> {
        let mut p = probe(mode);
        p.ctx = p.ctx.with_app_theme(theme.name());
        let dom = crate::widgets::themes::theme_blocks::checks::under(theme, build);
        findings(&format!("{name} [{}]", theme.name()), dom, &p)
    }

    fn assert_follow_the_theme(widgets: Vec<(&'static str, Dom)>) {
        let (light, dark) = (probe(DarkLightMode::Light), probe(DarkLightMode::Dark));
        let mut bad = Vec::new();
        for (name, dom) in widgets {
            bad.extend(findings(name, dom.clone(), &light));
            bad.extend(findings(name, dom, &dark));
        }
        assert!(
            bad.is_empty(),
            "{} widget text(s) do not follow the theme:\n  {}",
            bad.len(),
            bad.join("\n  ")
        );
    }

    /// The manifest widgets named in `names`.
    fn manifest(names: &[&str]) -> Vec<(&'static str, Dom)> {
        super::all_widget_doms_for_lint()
            .into_iter()
            .filter(|(n, _)| names.contains(n))
            .collect()
    }

    /// Feedback and tags: the widgets with a semantic colour per kind.
    const STATUS: &[&str] = &[
        "alert",
        "badge",
        "chip",
        "toast",
        "spinner",
        "info_bar",
        "gauge",
        "gauge (linear)",
    ];
    /// Surfaces that hold the application's own content.
    const CONTAINERS: &[&str] = &[
        "accordion",
        "accordion (groups)",
        "bottom_sheet",
        "card",
        "details_pane",
        "tile",
        "tile (detail)",
        "dialog",
        "divider",
        "frame",
        "modal",
        "popover",
        "split_pane",
        "tabs (content)",
        "tooltip",
        "form",
        "reading_pane",
        "todo_bar",
        "wizard_layout",
        "wizard_layout (banner)",
        "wizard_layout (side panel)",
        "wizard_pages (welcome)",
        "wizard_pages (license)",
        "wizard_pages (destination)",
        "wizard_pages (components)",
        "wizard_pages (options)",
        "wizard_pages (summary)",
        "wizard_pages (progress)",
        "wizard_pages (finish)",
        "standard_dialogs (message box)",
        "standard_dialogs (message box with steps)",
        "standard_dialogs (about)",
        "standard_dialogs (progress)",
        "standard_dialogs (login)",
        "standard_dialogs (find / replace)",
        // The rich-text editor: a page of the user's own text.
        "rich_text_editor",
        // The close guard: the window's content and the modal question over it.
        "close_guard",
    ];
    /// Controls a user types into, picks from or toggles.
    const INPUTS: &[&str] = &[
        "avatar",
        "button",
        "check_box",
        "color_input",
        "combobox",
        "date_picker",
        "drop_down",
        "file_input",
        "label",
        "number_input",
        "progressbar",
        "radio_group",
        "segmented",
        "slider",
        "switch",
        "text_area",
        "text_input",
        "time_picker",
        "text_input (password)",
        "text_input (search)",
        "text_input (search, flora)",
        "text_input (email)",
        "date_picker (month)",
        "date_picker (week)",
        "datetime_local",
        "button (submit)",
        "drop_down (optgroup)",
        "hidden_input",
        "date_picker (inline)",
        "path_input",
        "shortcut_recorder",
        "shortcut_recorder (recording)",
        "date_repeat_picker",
        // The token input: chips, the entry and its suggestions.
        "token_input",
        "money_input",
        "money_input (empty, en)",
        "date_range_picker",
        "reference_picker",
        // A meter: a value shown like the progress bar.
        "level_meter",
        // A seek bar: a slider over time.
        "seek_bar",
        // A transport: a row of buttons and a slider.
        "media_controls",
        // A waveform: a slider drawn as the audio.
        "waveform",
    ];
    /// Navigation and application chrome.
    const CHROME: &[&str] = &[
        // The sidebar family (`sidebar.rs`, `preview.rs`, `location_bar.rs`, `action_sheet.rs`,
        // `app_frame.rs`): the app frame every heavy app shares, on the theme's own grounds.
        "action_sheet",
        "app_frame",
        "location_bar",
        "preview (bottom)",
        "preview (right)",
        "sidebar (expanded)",
        "sidebar (rail)",
        "address_bar",
        "address_bar (editing)",
        "backstage",
        "breadcrumb",
        "list_view",
        "map",
        "menubar",
        "node_graph",
        "pagination",
        // The pie marker: a disc and its wedge in the tone's colour.
        "pie_marker",
        "quick_access",
        "ribbon",
        "ribbon (buttons on leather, revealing)",
        // The ribbon's File menu: its commands and places on the menu's paper.
        "ribbon_file_menu",
        "statusbar",
        "statusbar (sync)",
        "stepper",
        // The location tabs listed on a scrim.
        "tab_overview",
        "tabs (buttons, revealing)",
        "tabs (header)",
        "titlebar",
        "tree_view",
        "summary_list",
        // The app shells (`shells::fixtures::every_shell`): window chrome.
        "office_shell",
        "navigation_pane",
        "navigation_pane (collapsed)",
        "command_palette",
        "settings_layout",
        "settings_dialog",
        "empty_state",
        "theme_scope",
        "document_shell",
        "canvas_shell",
        "timeline_shell",
        "pim_shell",
        "browser_shell",
        "records_shell",
        "media_shell",
        "developer_shell",
        "utility_shell",
        "call_shell",
        "mobile_shell",
        "timeline",
        "selection_adorner",
        "thumbnail_strip",
        "call_shell_stage",
        // The spreadsheet grid: the surface of a document window.
        "cell_grid",
        // The data table: a records window's table.
        "data_table",
        // A chart: a data surface like the grid (its title, ticks, legend
        // and table text on the chart's own sheet).
        "chart",
        // The toolbar: application chrome (its labels on the bar's strip).
        "toolbar",
        "toolbar (overflow)",
        // The key hint: the words and key icons of a shortcut, in the ink of the row it sits in
        // (a menu entry, a tooltip, the toolbar).
        "key_hint",
        "key_hint (words only)",
        // The icon grid: a file manager's / photo library's surface.
        "icon_grid",
        // The terminal view: a developer window's surface (its rows are
        // drawn in the terminal palette inside its VirtualView).
        "terminal_view",
        // The code view: an editing surface like the grid (its lines and
        // their numbers on the view's own page).
        "code_view",
    ];

    /// A widget added to the manifest must land in a group, or it is simply
    /// not checked.
    #[test]
    fn every_manifest_widget_is_checked_by_exactly_one_group() {
        for (name, _) in super::all_widget_doms_for_lint() {
            let groups = [STATUS, CONTAINERS, INPUTS, CHROME]
                .iter()
                .filter(|g| g.contains(&name))
                .count();
            assert_eq!(groups, 1, "{name} is in {groups} theme-contrast group(s)");
        }
    }

    #[test]
    fn status_widgets_follow_the_theme() {
        use super::{
            alert::{Alert, AlertKind},
            badge::{Badge, BadgeKind},
            chip::{Chip, ChipKind},
            toast::{Toast, ToastKind},
        };

        let mut widgets = manifest(STATUS);
        for (name, kind) in [
            ("alert success", AlertKind::Success),
            ("alert warning", AlertKind::Warning),
            ("alert danger", AlertKind::Danger),
        ] {
            widgets.push((
                name,
                Alert::with_kind(AzString::from("Message"), kind)
                    .with_dismissible(true)
                    .dom(),
            ));
        }
        for (name, kind) in [
            ("badge primary", BadgeKind::Primary),
            ("badge success", BadgeKind::Success),
            ("badge danger", BadgeKind::Danger),
            ("badge warning", BadgeKind::Warning),
            ("badge info", BadgeKind::Info),
        ] {
            widgets.push((name, Badge::with_kind(AzString::from("New"), kind).dom()));
        }
        for (name, kind) in [
            ("chip primary", ChipKind::Primary),
            ("chip success", ChipKind::Success),
            ("chip danger", ChipKind::Danger),
            ("chip warning", ChipKind::Warning),
            ("chip info", ChipKind::Info),
        ] {
            widgets.push((
                name,
                Chip::with_kind(AzString::from("Rust"), kind)
                    .with_removable(true)
                    .dom(),
            ));
        }
        for (name, kind) in [
            ("toast success", ToastKind::Success),
            ("toast warning", ToastKind::Warning),
            ("toast danger", ToastKind::Danger),
        ] {
            widgets.push((
                name,
                Toast::with_kind(AzString::from("Saved"), kind)
                    .with_dismissible(true)
                    .dom(),
            ));
        }
        assert_follow_the_theme(widgets);
    }

    #[test]
    fn container_widgets_follow_the_theme() {
        use super::{
            accordion::{Accordion, AccordionSection, AccordionSectionVec},
            card::Card,
            frame::Frame,
            modal::Modal,
            popover::Popover,
            split_pane::{SplitDirection, SplitPane},
            tabs::TabContent,
        };

        // The manifest's containers hold an empty div; the application's own
        // text is what shows whether the SURFACE followed the theme.
        let body = || Dom::create_p_with_text("Body text");
        let mut widgets = manifest(CONTAINERS);
        widgets.push(("card + text", Card::create(body()).dom()));
        widgets.push((
            "frame + text",
            Frame::create(AzString::from("Frame title"), body()).dom(),
        ));
        widgets.push((
            "modal + text",
            Modal::create(body())
                .with_title(AzString::from("Dialog"))
                .with_open(true)
                .dom(),
        ));
        widgets.push((
            "popover + text",
            Popover::new(Dom::create_p_with_text("Anchor"), body())
                .with_open(true)
                .dom(),
        ));
        widgets.push((
            "split_pane + text",
            SplitPane::create(SplitDirection::Horizontal, body(), body()).dom(),
        ));
        widgets.push(("tabs (content) + text", TabContent::new(body()).dom()));
        widgets.push((
            "accordion + text",
            Accordion::new(AccordionSectionVec::from_vec(vec![
                AccordionSection::new("Open section", body()).with_open(true),
                AccordionSection::new("Closed section", body()),
            ]))
            .dom(),
        ));
        assert_follow_the_theme(widgets);
    }

    #[test]
    fn input_widgets_follow_the_theme() {
        use super::button::{Button, ButtonType};

        let mut widgets = manifest(INPUTS);
        for (name, kind) in [
            ("button primary", ButtonType::Primary),
            ("button secondary", ButtonType::Secondary),
            ("button success", ButtonType::Success),
            ("button danger", ButtonType::Danger),
            ("button warning", ButtonType::Warning),
            ("button info", ButtonType::Info),
            ("button link", ButtonType::Link),
        ] {
            widgets.push((name, Button::with_type(AzString::from("Go"), kind).dom()));
        }
        assert_follow_the_theme(widgets);
    }

    #[test]
    fn chrome_widgets_follow_the_theme() {
        assert_follow_the_theme(manifest(CHROME));
    }

    /// The text fields the demo showed dark-on-white: in the dark theme they
    /// sit on the desktop's FIELD colour and write in its LABEL colour, like
    /// the native fields around them - not on a hand-picked bluish grey that
    /// agrees with nothing else on the page.
    #[test]
    fn the_flat_fields_take_the_system_palette_in_the_dark_theme() {
        use super::{number_input::NumberInput, text_area::TextArea, text_input::TextInput};

        let p = probe(DarkLightMode::Dark);
        let field = p.ctx.system_color(SystemColorRef::ControlBackground);
        let label = p.ctx.system_color(SystemColorRef::Text);
        for (name, dom) in [
            (
                "text_input",
                TextInput::create().with_text(AzString::from("abc")).dom(),
            ),
            ("number_input", NumberInput::create(4.0).dom()),
            (
                "text_area",
                TextArea::create().with_text(AzString::from("abc")).dom(),
            ),
        ] {
            let sd = styled(dom, &p);
            let states = sd.styled_nodes.as_container();
            let nodes = sd.node_data.as_container();
            // The field is the first node under the body that paints a
            // surface; the ink is its first text.
            let surface = (1..nodes.len())
                .map(NodeId::new)
                .map(|n| getters::get_background_color(&sd, n, &states[n].styled_node_state))
                .find(|c| c.a > 0);
            assert_eq!(surface, Some(field), "{name}: the field surface in the dark theme");
            let ink = (1..nodes.len())
                .map(NodeId::new)
                .find(|n| matches!(nodes[*n].get_node_type(), NodeType::Text(_)))
                .map(|n| {
                    getters::get_style_properties(
                        &sd,
                        n,
                        Some(&p.style),
                        PhysicalSize::new(800.0, 600.0),
                    )
                    .color
                });
            assert_eq!(ink, Some(label), "{name}: the field's text in the dark theme");
        }
    }
}
