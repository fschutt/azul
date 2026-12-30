//! Every DOM id and class AzDrive names, defined ONCE, each with the app's prefix `__azdrive_`
//! (the widgets' own names carry `__azul_`): the scripts and the theme find them by these names,
//! and no string literal repeats (wave-6 prefix ruling). Callers pass the constants as they are
//! (`.with_id(ids::INFO_BAR)`); `AzString::from_const_str` borrows the static bytes.

use azul::str::String as AzString;

use crate::model::ViewLayout;

// ==== ids ====

/// The band of the File tab: the location, four buttons and the bar.
pub const BAND: AzString = AzString::from_const_str("__azdrive_band");
/// What the place holds (the items, the selection, its size): at the end of the band's crumb line.
pub const PLACE_STATUS: AzString = AzString::from_const_str("__azdrive_place_status");

/// The InfoBar over the content (an error, until it is dismissed).
pub const INFO_BAR: AzString = AzString::from_const_str("__azdrive_info_bar");
/// The notices' toast stack at the window's foot.
pub const TOASTS: AzString = AzString::from_const_str("__azdrive_toasts");
/// What the open folder is offered for ([`crate::offers`]), and its buttons.
pub const OFFER: AzString = AzString::from_const_str("__azdrive_offer");
#[must_use]
pub fn offer(label: &str) -> AzString {
    AzString::from(format!("__{}", label.replace('-', "_")))
}
/// A picker's strip (`--pick`): the strip, the file name, the type filter, Open (Save, Select
/// folder) and Cancel.
pub const PICK_STRIP: AzString = AzString::from_const_str("__azdrive_pick_strip");
pub const PICK_NAME: AzString = AzString::from_const_str("__azdrive_pick_name");
pub const PICK_FILTER: AzString = AzString::from_const_str("__azdrive_pick_filter");
pub const PICK_OK: AzString = AzString::from_const_str("__azdrive_pick_ok");
pub const PICK_CANCEL: AzString = AzString::from_const_str("__azdrive_pick_cancel");
/// The content column (the InfoBar and the view).
pub const CONTENT: AzString = AzString::from_const_str("__azdrive_content");
/// The scrolling view of the place.
pub const VIEW: AzString = AzString::from_const_str("__azdrive_view");
/// The folder's rows: the virtual view under the Details header (every layout but the
/// IconGrid's) - its own DOM, which holds the rows in view and a screen either side.
pub const FOLDER_ROWS: AzString = AzString::from_const_str("__azdrive_folder_rows");
/// This PC's drive groups.
pub const THIS_PC: AzString = AzString::from_const_str("__azdrive_this_pc");
/// Quick access's pins and recent places.
pub const QUICK_ACCESS: AzString = AzString::from_const_str("__azdrive_quick_access");
/// The in-place rename field (F2, a new folder).
pub const RENAME_FIELD: AzString = AzString::from_const_str("__azdrive_rename_field");
/// The Details layout's column header row.
pub const DETAILS_HEADER: AzString = AzString::from_const_str("__azdrive_details_header");
/// "This folder is empty."
pub const EMPTY_FOLDER: AzString = AzString::from_const_str("__azdrive_empty_folder");
/// The folder's items in their layout.
pub const FOLDER_VIEW: AzString = AzString::from_const_str("__azdrive_folder_view");
/// The icon layouts' grid (azul's IconGrid); its items are `__azdrive_icon_grid-<index>`.
pub const ICON_GRID: AzString = AzString::from_const_str("__azdrive_icon_grid");
/// The search's results: their column header (Name, Match, Date modified, Size).
pub const FIND_HEADER: AzString = AzString::from_const_str("__azdrive_find_header");
/// The note over a cloud drive's results: searched by name, slower.
pub const FIND_NOTE: AzString = AzString::from_const_str("__azdrive_find_note");
/// "Searching..." / "No items match your search." where the results would be.
pub const FIND_EMPTY: AzString = AzString::from_const_str("__azdrive_find_empty");
/// The search's bar over its results: the scope chips, the refine chips, File contents, how
/// many were found, Save search.
pub const FIND_BAR: AzString = AzString::from_const_str("__azdrive_find_bar");
/// The search bar's count ("3 items found", "Searching...").
pub const FIND_STATUS: AzString = AzString::from_const_str("__azdrive_find_status");
/// The search bar's Save search button.
pub const FIND_SAVE: AzString = AzString::from_const_str("__azdrive_find_save");
/// The search view with an empty box: the recent and saved searches as chips.
pub const FIND_START: AzString = AzString::from_const_str("__azdrive_find_start");
/// The suggestions when nothing was found (did you mean, all drives, contents, no filters).
pub const FIND_SUGGESTIONS: AzString = AzString::from_const_str("__azdrive_find_suggestions");
/// The tab overview: the open location tabs over a grey scrim.
pub const TAB_OVERVIEW: AzString = AzString::from_const_str("__azdrive_tab_overview");
/// Quick Look's scrim (Space): the selected item's preview, large.
pub const QUICK_LOOK: AzString = AzString::from_const_str("__azdrive_quick_look");

/// Windows 8's ribbon (its tab strip is the window's title bar; its first tab is the location).
pub const RIBBON: AzString = AzString::from_const_str("__azdrive_ribbon");

// ==== The status slot of the sidebar (ui_pies.rs) ====

/// The sync popover: the sync's state and numbers, the drive's usage, the health line, actions.
pub const SYNC_POPOVER: AzString = AzString::from_const_str("__azdrive_sync_popover");

// ==== The rows of the source list (ui_sidebar.rs) ====
//
// A row's node carries its id - the rail's button of the row too - so that a scenario or a script
// addresses the row by it, in the rail as in the open list; a section's title and a folder under a
// drive carry none.

/// "Quick access".
pub const SIDE_QUICK_ACCESS: AzString = AzString::from_const_str("__azdrive_side_quick_access");
/// "This PC".
pub const SIDE_THIS_PC: AzString = AzString::from_const_str("__azdrive_side_this_pc");
/// Cloud's "Add drive".
pub const SIDE_ADD_DRIVE: AzString = AzString::from_const_str("__azdrive_side_add_drive");

/// A favourite's row by its folder's name: `__azdrive_side_fav_documents`.
#[must_use]
pub fn side_favorite(name: &str) -> AzString {
    AzString::from(format!("__azdrive_side_fav_{}", id_part(name)))
}

/// A pinned folder's row by its place in the pins: `__azdrive_side_pin_0`.
#[must_use]
pub fn side_pin(index: usize) -> AzString {
    AzString::from(format!("__azdrive_side_pin_{index}"))
}

/// A drive's row by its id: `__azdrive_side_drive_home`.
#[must_use]
pub fn side_drive(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_side_drive_{}", id_part(drive_id)))
}

/// A part of an id: the characters a script's `#id` selector takes as they are (letters,
/// digits, `-`, `_`), every other one as `_`.
fn id_part(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

// ==== The content's leaf ====

/// The leaf the view lies on (the InfoBar, the view).
pub const LEAF: AzString = AzString::from_const_str("__azdrive_leaf");

/// The "Add drive" dialog (ui_add_drive.rs): its content on every page, the pages, their
/// controls. A source's row is `__azdrive_add_service_<source id>`, a form's field
/// `__azdrive_add_field_<key>`, a tier `__azdrive_add_tier_<index>` (the functions below).
pub const ADD_DRIVE: AzString = AzString::from_const_str("__azdrive_add_drive");
pub const ADD_CHOOSE: AzString = AzString::from_const_str("__azdrive_add_choose");
pub const ADD_BUY: AzString = AzString::from_const_str("__azdrive_add_buy");
pub const ADD_SOURCES: AzString = AzString::from_const_str("__azdrive_add_sources");
pub const ADD_FORM: AzString = AzString::from_const_str("__azdrive_add_form");
pub const ADD_CHOICE_BUY: AzString = AzString::from_const_str("__azdrive_add_choice_buy");
pub const ADD_CHOICE_CONNECT: AzString = AzString::from_const_str("__azdrive_add_choice_connect");
pub const ADD_BACK: AzString = AzString::from_const_str("__azdrive_add_back");
/// The drive's name (a form's, and Buy storage's).
pub const ADD_NAME: AzString = AzString::from_const_str("__azdrive_add_name");
pub const ADD_TEST: AzString = AzString::from_const_str("__azdrive_add_test");
/// A consumer cloud's "Sign in" (Google Drive, Dropbox, OneDrive) and its status line.
pub const ADD_SIGN_IN: AzString = AzString::from_const_str("__azdrive_add_sign_in");
pub const ADD_SIGN_IN_STATUS: AzString = AzString::from_const_str("__azdrive_add_sign_in_status");
pub const ADD_SAVE: AzString = AzString::from_const_str("__azdrive_add_save");
pub const ADD_CANCEL: AzString = AzString::from_const_str("__azdrive_add_cancel");
pub const ADD_YEARLY: AzString = AzString::from_const_str("__azdrive_add_yearly");
pub const ADD_CREATE_TEST: AzString = AzString::from_const_str("__azdrive_add_create_test");
pub const ADD_BUY_BUTTON: AzString = AzString::from_const_str("__azdrive_add_buy_button");
pub const ADD_STOP: AzString = AzString::from_const_str("__azdrive_add_stop");
pub const ADD_RETRY: AzString = AzString::from_const_str("__azdrive_add_retry");
pub const ADD_RETRY_OPTIONS: AzString = AzString::from_const_str("__azdrive_add_retry_options");
pub const ADD_STATUS: AzString = AzString::from_const_str("__azdrive_add_status");
pub const ADD_ERROR: AzString = AzString::from_const_str("__azdrive_add_error");

/// A source's row of the Add drive dialog: `__azdrive_add_service_webdav`.
#[must_use]
pub fn add_service(id: &str) -> AzString {
    AzString::from(format!("__azdrive_add_service_{}", id_part(id)))
}

/// A form's field: `__azdrive_add_field_endpoint`.
#[must_use]
pub fn add_field(key: &str) -> AzString {
    AzString::from(format!("__azdrive_add_field_{}", id_part(key)))
}

/// A path field's "Choose..." button: `__azdrive_add_choose_root`.
#[must_use]
pub fn add_choose(key: &str) -> AzString {
    AzString::from(format!("__azdrive_add_choose_{}", id_part(key)))
}

/// "Notify me" of a closed tier of Buy storage: `__azdrive_add_tier_wait_0`.
#[must_use]
pub fn add_tier_wait(index: usize) -> AzString {
    AzString::from(format!("__azdrive_add_tier_wait_{index}"))
}

/// A tier of Buy storage: `__azdrive_add_tier_0`.
#[must_use]
pub fn add_tier(index: usize) -> AzString {
    AzString::from(format!("__azdrive_add_tier_{index}"))
}

/// Buy storage's payment: the country's "Change", the provider switch of a pill, the chosen
/// pill's notes, the price line, the consent, "Check again" and "Open page again"; a pill
/// is `__azdrive_add_pill_<method>` (`card`, `sepa_debit`, ...), a payer's detail
/// `__azdrive_add_payer_<field>` (`name`, `email`, `national_id`).
pub const ADD_COUNTRY: AzString = AzString::from_const_str("__azdrive_add_country");
/// The country line of Buy storage ("You live in Poland.").
pub const ADD_COUNTRY_LINE: AzString = AzString::from_const_str("__azdrive_add_country_line");
/// The VAT number of a business, and the line that says it is none.
pub const ADD_VAT_ID: AzString = AzString::from_const_str("__azdrive_add_vat_id");
pub const ADD_VAT_ID_WRONG: AzString = AzString::from_const_str("__azdrive_add_vat_id_wrong");
pub const ADD_PILL_NOTE: AzString = AzString::from_const_str("__azdrive_add_pill_note");
/// The country picker ("Where do you live?"): its page, its search, its list, Continue; a
/// country of the list is `__azdrive_add_country_option_<code>` (`pl`).
pub const ADD_COUNTRY_PAGE: AzString = AzString::from_const_str("__azdrive_add_country_page");
pub const ADD_COUNTRY_SEARCH: AzString =
    AzString::from_const_str("__azdrive_add_country_search");
pub const ADD_COUNTRY_LIST: AzString = AzString::from_const_str("__azdrive_add_country_list");
pub const ADD_COUNTRY_CONTINUE: AzString =
    AzString::from_const_str("__azdrive_add_country_continue");
pub const ADD_PROVIDER: AzString = AzString::from_const_str("__azdrive_add_provider");
pub const ADD_PRICE: AzString = AzString::from_const_str("__azdrive_add_price");
pub const ADD_CONSENT: AzString = AzString::from_const_str("__azdrive_add_consent");
/// The line of the order that names the page about money back.
pub const ADD_REFUND: AzString = AzString::from_const_str("__azdrive_add_refund");
pub const ADD_CHECK_AGAIN: AzString = AzString::from_const_str("__azdrive_add_check_again");
pub const ADD_OPEN_AGAIN: AzString = AzString::from_const_str("__azdrive_add_open_again");

/// A country of the picker's list: `__azdrive_add_country_option_pl`.
#[must_use]
pub fn add_country_option(code: &str) -> AzString {
    AzString::from(format!(
        "__azdrive_add_country_option_{}",
        id_part(&code.to_ascii_lowercase())
    ))
}

/// A payer's detail a provider wants from the app: `__azdrive_add_payer_national_id`.
#[must_use]
pub fn add_payer(field: &str) -> AzString {
    AzString::from(format!("__azdrive_add_payer_{}", id_part(field)))
}

/// A payment pill of Buy storage: `__azdrive_add_pill_card`.
#[must_use]
pub fn add_pill(method: &str) -> AzString {
    AzString::from(format!("__azdrive_add_pill_{}", id_part(method)))
}

/// The payment popover (its own window, a `<transient-window>` of the dialog): its content, the
/// verified-origin chip and its host, the card artwork and its brand, the cardholder name, the
/// provider's page in the web view, Pay, "Open in browser instead", the provider's message.
pub const PAY_POPOVER: AzString = AzString::from_const_str("__azdrive_pay_popover");
pub const PAY_CHIP: AzString = AzString::from_const_str("__azdrive_pay_chip");
pub const PAY_HOST: AzString = AzString::from_const_str("__azdrive_pay_host");
pub const PAY_CARD: AzString = AzString::from_const_str("__azdrive_pay_card");
pub const PAY_BRAND: AzString = AzString::from_const_str("__azdrive_pay_brand");
pub const PAY_NAME: AzString = AzString::from_const_str("__azdrive_pay_name");
pub const PAY_WEBVIEW: AzString = AzString::from_const_str("__azdrive_pay_webview");
pub const PAY_CONFIRM: AzString = AzString::from_const_str("__azdrive_pay_confirm");
pub const PAY_BROWSER: AzString = AzString::from_const_str("__azdrive_pay_browser");
pub const PAY_NOTICE: AzString = AzString::from_const_str("__azdrive_pay_notice");
/// The web view's marker: how Pay's callback (in the popover's window) finds the web view to
/// tell the fields page to confirm.
pub const PAY_WEBVIEW_MARKER: &str = "__azdrive_pay_webview_marker";
/// The "delete for good?" question.
pub const CONFIRM_DELETE: AzString = AzString::from_const_str("__azdrive_confirm_delete");
/// "Move to / Copy to > Choose location" and its typed path.
pub const CHOOSE_LOCATION: AzString = AzString::from_const_str("__azdrive_choose_location");
pub const LOCATION_PATH: AzString = AzString::from_const_str("__azdrive_location_path");
/// The bar over the drive in view while a recovery-key lockdown of it is pending, and its
/// Cancel.
pub const LOCKDOWN_BAR: AzString = AzString::from_const_str("__azdrive_lockdown_bar");
pub const RENEWAL_BAR: AzString = AzString::from_const_str("__azdrive_renewal_bar");
pub const RENEWAL_RENEW: AzString = AzString::from_const_str("__azdrive_renewal_renew");
pub const RENEWAL_CANCEL_PLAN: AzString = AzString::from_const_str("__azdrive_renewal_cancel_plan");
/// The bank wants a renewal confirmed: opens the provider's page.
pub const RENEWAL_CONFIRM_PAYMENT: AzString = AzString::from_const_str("__azdrive_renewal_confirm_payment");
pub const LOCKDOWN_CANCEL: AzString = AzString::from_const_str("__azdrive_lockdown_cancel");
/// The cancel dialog's recovery code and its "Cancel lockdown" (F12: the code signs).
pub const LOCKDOWN_CANCEL_CODE: AzString =
    AzString::from_const_str("__azdrive_lockdown_cancel_code");
pub const LOCKDOWN_CANCEL_CONFIRM: AzString =
    AzString::from_const_str("__azdrive_lockdown_cancel_confirm");
/// "I was hacked: new keys": the current recovery code, which signs the new one.
pub const ROTATE_CODE: AzString = AzString::from_const_str("__azdrive_rotate_code");
/// The name check that stands in for a presence check on a computer with no way to make one
/// (`presence.rs`): the dialog, the field for the drive's name and Confirm.
pub const PRESENCE: AzString = AzString::from_const_str("__azdrive_presence");
pub const PRESENCE_NAME: AzString = AzString::from_const_str("__azdrive_presence_name");
pub const PRESENCE_CONFIRM: AzString = AzString::from_const_str("__azdrive_presence_confirm");
/// The voucher dialog of a drive (Options > Drives): its code and Redeem.
pub const VOUCHER: AzString = AzString::from_const_str("__azdrive_voucher");
pub const VOUCHER_CODE: AzString = AzString::from_const_str("__azdrive_voucher_code");
pub const VOUCHER_REDEEM: AzString = AzString::from_const_str("__azdrive_voucher_redeem");
/// "Backup servers..." of a drive: the dialog, its fields, its button, the line of the saved files.
pub const HOSTS: AzString = AzString::from_const_str("__azdrive_hosts");
pub const HOSTS_NAME: AzString = AzString::from_const_str("__azdrive_hosts_name");
pub const HOSTS_KEY_ID: AzString = AzString::from_const_str("__azdrive_hosts_key_id");
pub const HOSTS_SECRET: AzString = AzString::from_const_str("__azdrive_hosts_secret");
pub const HOSTS_TERM: AzString = AzString::from_const_str("__azdrive_hosts_term");
pub const HOSTS_ADD: AzString = AzString::from_const_str("__azdrive_hosts_add");
pub const HOSTS_SAVED: AzString = AzString::from_const_str("__azdrive_hosts_saved");
/// Share on an encrypted drive and "My links" (`links.rs`): the dialog, its fields, its buttons, the made link.
pub const LINKS: AzString = AzString::from_const_str("__azdrive_links");
pub const LINKS_ENDS: AzString = AzString::from_const_str("__azdrive_links_ends");
pub const LINKS_PASSWORD: AzString = AzString::from_const_str("__azdrive_links_password");
pub const LINKS_MAKE: AzString = AzString::from_const_str("__azdrive_links_make");
pub const LINKS_COPIED: AzString = AzString::from_const_str("__azdrive_links_copied");
pub const LINKS_URL: AzString = AzString::from_const_str("__azdrive_links_url");
pub const LINKS_MINE: AzString = AzString::from_const_str("__azdrive_links_mine");
pub const LINKS_NONE: AzString = AzString::from_const_str("__azdrive_links_none");
pub const LINKS_STOP_ALL: AzString = AzString::from_const_str("__azdrive_links_stop_all");
pub const LINKS_ERROR: AzString = AzString::from_const_str("__azdrive_links_error");
/// The bridge for other programs.
pub const BRIDGE_ADDRESS: AzString = AzString::from_const_str("__azdrive_bridge_address");
pub const BRIDGE_DRIVE: AzString = AzString::from_const_str("__azdrive_bridge_drive");
pub const BRIDGE_SET_UP: AzString = AzString::from_const_str("__azdrive_bridge_set_up");
pub const BRIDGE_START: AzString = AzString::from_const_str("__azdrive_bridge_start");
pub const BRIDGE_OFF: AzString = AzString::from_const_str("__azdrive_bridge_off");
pub const BRIDGE_QUESTION: AzString = AzString::from_const_str("__azdrive_bridge_question");
pub const BRIDGE_SEND_FIRST: AzString = AzString::from_const_str("__azdrive_bridge_send_first");
pub const BRIDGE_OFF_KEEP: AzString = AzString::from_const_str("__azdrive_bridge_off_keep");
pub const BRIDGE_OFF_CANCEL: AzString = AzString::from_const_str("__azdrive_bridge_off_cancel");
pub const BRIDGE_REMOVE: AzString = AzString::from_const_str("__azdrive_bridge_remove");
pub const BRIDGE_REMOVE_NOW: AzString = AzString::from_const_str("__azdrive_bridge_remove_now");
pub const BRIDGE_COPY_ALL: AzString = AzString::from_const_str("__azdrive_bridge_copy_all");
pub const BRIDGE_COPY_PASSWORD: AzString = AzString::from_const_str("__azdrive_bridge_copy_password");
pub const BRIDGE_STILL_IN: AzString = AzString::from_const_str("__azdrive_bridge_still_in");
pub const BRIDGE_LEAVE_AGAIN: AzString = AzString::from_const_str("__azdrive_bridge_leave_again");
pub const BRIDGE_CHANGE: AzString = AzString::from_const_str("__azdrive_bridge_change");
pub const BRIDGE_PASSWORD: AzString = AzString::from_const_str("__azdrive_bridge_password");
pub const BRIDGE_ERROR: AzString = AzString::from_const_str("__azdrive_bridge_error");
/// The versions of a file.
pub const VERSIONS: AzString = AzString::from_const_str("__azdrive_versions");
pub const VERSIONS_NONE: AzString = AzString::from_const_str("__azdrive_versions_none");
pub const VERSIONS_ERROR: AzString = AzString::from_const_str("__azdrive_versions_error");
/// Options > Drives: the address of the page that opens links.
pub const SETTING_LINK_PAGE: AzString = AzString::from_const_str("__azdrive_setting_link_page");
/// Add drive > Buy storage's "Redeem voucher", its code and Redeem.
pub const ADD_VOUCHER: AzString = AzString::from_const_str("__azdrive_add_voucher");
pub const ADD_VOUCHER_CODE: AzString = AzString::from_const_str("__azdrive_add_voucher_code");
pub const ADD_VOUCHER_REDEEM: AzString =
    AzString::from_const_str("__azdrive_add_voucher_redeem");

/// A banned drive (ban contract v1): its banner, the banner's text, Copy everything, the closed
/// drive's message.
pub const BAN_BAR: AzString = AzString::from_const_str("__azdrive_ban_bar");
pub const BAN_TEXT: AzString = AzString::from_const_str("__azdrive_ban_text");
pub const BAN_COPY: AzString = AzString::from_const_str("__azdrive_ban_copy");
pub const BAN_CLOSED: AzString = AzString::from_const_str("__azdrive_ban_closed");
pub const ARCHIVE_BAR: AzString = AzString::from_const_str("__azdrive_archive_bar");
pub const ARCHIVE_TEXT: AzString = AzString::from_const_str("__azdrive_archive_text");
/// The promise under it: what happens to an unpaid drive, by the contract's days.
pub const ARCHIVE_PROMISE: AzString = AzString::from_const_str("__azdrive_archive_promise");
pub const ARCHIVE_RESCUE: AzString = AzString::from_const_str("__azdrive_archive_rescue");
pub const ARCHIVE_RENEW: AzString = AzString::from_const_str("__azdrive_archive_renew");
pub const ARCHIVE_OPEN_COPY: AzString = AzString::from_const_str("__azdrive_archive_open_copy");
pub const ARCHIVE_COPY: AzString = AzString::from_const_str("__azdrive_archive_copy");
pub const ARCHIVE_LOCKED: AzString = AzString::from_const_str("__azdrive_archive_locked");
pub const ARCHIVE_GET_BACK: AzString = AzString::from_const_str("__azdrive_archive_get_back");
pub const ARCHIVE_PAY: AzString = AzString::from_const_str("__azdrive_archive_pay");
pub const ARCHIVE_CODE: AzString = AzString::from_const_str("__azdrive_archive_code");
pub const ARCHIVE_CODE_CONFIRM: AzString = AzString::from_const_str("__azdrive_archive_code_confirm");

/// Why the drive of a space in view did not open, and "Try again" (`unlock.rs`).
pub const CLOSED_VIEW: AzString = AzString::from_const_str("__azdrive_closed_view");
/// What a person has to hear about the space in view, and what she can do (`space_state.rs`).
pub const SPACE_BAR: AzString = AzString::from_const_str("__azdrive_space_bar");
pub const SPACE_BAR_BUTTON: AzString = AzString::from_const_str("__azdrive_space_bar_button");
/// The bar over the content while drives wait for the user's Unlock, its button, and the
/// content of a locked drive's folder (`unlock.rs`).
pub const UNLOCK_BAR: AzString = AzString::from_const_str("__azdrive_unlock_bar");
pub const UNLOCK_BUTTON: AzString = AzString::from_const_str("__azdrive_unlock_button");
pub const UNLOCK_VIEW: AzString = AzString::from_const_str("__azdrive_unlock_view");
/// The content of a drive whose keys are not on this computer (`unlock.rs`).
pub const KEYS_GONE_VIEW: AzString = AzString::from_const_str("__azdrive_keys_gone_view");

/// Cash by post: Add drive's "Pick up a paid drive with a claim code" (the first page's
/// tile, the code's box, Pick up), the posted order's waiting line and claim code, its pages'
/// buttons.
pub const ADD_CHOICE_CLAIM: AzString = AzString::from_const_str("__azdrive_add_choice_claim");
pub const ADD_CHOICE_STORAGE: AzString = AzString::from_const_str("__azdrive_add_choice_storage");
pub const ADD_CHOICE_OPERATORS: AzString = AzString::from_const_str("__azdrive_add_choice_operators");
/// Buy storage's line with the storage operator that sells, when it is not Azlin.
pub const ADD_SELLER: AzString = AzString::from_const_str("__azdrive_add_seller");
pub const ADD_CLAIM_CODE: AzString = AzString::from_const_str("__azdrive_add_claim_code");
pub const ADD_PICK_UP: AzString = AzString::from_const_str("__azdrive_add_pick_up");
/// "Pay with cash by post" (the token server's tier list names cash, no pill offers it).
pub const ADD_PAY_CASH: AzString = AzString::from_const_str("__azdrive_add_pay_cash");
pub const ADD_CASH_WAITING: AzString = AzString::from_const_str("__azdrive_add_cash_waiting");
pub const ADD_CASH_CLAIM_CODE: AzString =
    AzString::from_const_str("__azdrive_add_cash_claim_code");
pub const CASH_COPY_SAVE: AzString = AzString::from_const_str("__azdrive_cash_copy_save");
pub const CASH_COPY_PRINT: AzString = AzString::from_const_str("__azdrive_cash_copy_print");
pub const CASH_SLIP_SAVE: AzString = AzString::from_const_str("__azdrive_cash_slip_save");
pub const CASH_SLIP_PRINT: AzString = AzString::from_const_str("__azdrive_cash_slip_print");
/// The drive list's cash orders, and each one's parts: `__azdrive_side_cash_<n>_<line|copy|slip|
/// dismiss>`.
pub const SIDE_CASH: AzString = AzString::from_const_str("__azdrive_side_cash");
#[must_use]
pub fn side_cash(index: usize, what: &str) -> AzString {
    AzString::from(format!("__azdrive_side_cash_{index}_{what}"))
}

/// "Restore as of..." of a drive: its dialog, the time and Restore.
pub const RESTORE: AzString = AzString::from_const_str("__azdrive_restore");
pub const RESTORE_TIME: AzString = AzString::from_const_str("__azdrive_restore_time");
pub const RESTORE_GO: AzString = AzString::from_const_str("__azdrive_restore_go");
/// Options > Drives' "Restore as of..." of a drive: `__azdrive_restore_<id>`.
#[must_use]
pub fn restore_button(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_restore_{}", id_part(drive_id)))
}

/// Options > Drives > Sync's "Sync anyway on this network" of a synced drive:
/// `__azdrive_sync_metered_<id>`.
#[must_use]
pub fn sync_on_metered(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_sync_metered_{}", id_part(drive_id)))
}

/// Options > Drives' "Redeem voucher" of a drive: `__azdrive_voucher_<id>`.
#[must_use]
pub fn voucher_button(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_voucher_{}", id_part(drive_id)))
}

/// Options > Drives' "Copy account key" of the Azlin drive `drive_id`.
pub fn account_key_button(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_account_key_{}", id_part(drive_id)))
}

/// Options > Drives > Receipts' one button, which shows everything this computer paid:
/// `__azdrive_receipts_open`.
pub const RECEIPTS_OPEN: AzString = AzString::from_const_str("__azdrive_receipts_open");

/// The receipts dialog, and the Save of the receipt of a checkout: `__azdrive_receipt_save_<id>`.
pub const RECEIPTS: AzString = AzString::from_const_str("__azdrive_receipts");
#[must_use]
pub fn receipt_save(checkout_id: &str) -> AzString {
    AzString::from(format!("__azdrive_receipt_save_{}", id_part(checkout_id)))
}
/// "Replace or Skip Files" and its three answers.
pub const CONFLICT: AzString = AzString::from_const_str("__azdrive_conflict");
pub const CONFLICT_REPLACE: AzString = AzString::from_const_str("__azdrive_conflict_replace");
pub const CONFLICT_SKIP: AzString = AzString::from_const_str("__azdrive_conflict_skip");
pub const CONFLICT_KEEP_BOTH: AzString = AzString::from_const_str("__azdrive_conflict_keep_both");
/// The folder sync's dialogs: pairing a drive with a folder (the folder here, the drive's
/// folder, Sync), a conflict (D52: keep mine, take theirs, keep both); its Options section.
pub const SYNC_PAIR: AzString = AzString::from_const_str("__azdrive_sync_pair");
pub const SYNC_FOLDER: AzString = AzString::from_const_str("__azdrive_sync_folder");
pub const SYNC_PREFIX: AzString = AzString::from_const_str("__azdrive_sync_prefix");
pub const SYNC_PAIR_OK: AzString = AzString::from_const_str("__azdrive_sync_pair_ok");
pub const SYNC_CONFLICT: AzString = AzString::from_const_str("__azdrive_sync_conflict");
pub const SYNC_KEEP_MINE: AzString = AzString::from_const_str("__azdrive_sync_keep_mine");
pub const SYNC_TAKE_THEIRS: AzString = AzString::from_const_str("__azdrive_sync_take_theirs");
pub const SYNC_KEEP_BOTH: AzString = AzString::from_const_str("__azdrive_sync_keep_both");
pub const SYNC_OPTIONS: AzString = AzString::from_const_str("__azdrive_sync_options");
/// A pairing's problem list in Options > Drives > Sync.
#[must_use]
pub fn sync_problems(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_sync_problems_{drive_id}"))
}
/// Options > Drives > Sync's line about this computer (its client health).
pub const SYNC_HEALTH: AzString = AzString::from_const_str("__azdrive_sync_health");
pub const SYNC_DELETE: AzString = AzString::from_const_str("__azdrive_sync_delete");
pub const SYNC_DELETE_OK: AzString = AzString::from_const_str("__azdrive_sync_delete_ok");
/// The burst guard's question, "I was hacked", the mass delete's question.
pub const SYNC_BURST: AzString = AzString::from_const_str("__azdrive_sync_burst");
pub const SYNC_BURST_MINE: AzString = AzString::from_const_str("__azdrive_sync_burst_mine");
pub const SYNC_BURST_HACKED: AzString = AzString::from_const_str("__azdrive_sync_burst_hacked");
pub const SYNC_HACKED: AzString = AzString::from_const_str("__azdrive_sync_hacked");
pub const SYNC_HACKED_LOCKDOWN: AzString =
    AzString::from_const_str("__azdrive_sync_hacked_lockdown");
pub const SYNC_HACKED_RESTORE: AzString = AzString::from_const_str("__azdrive_sync_hacked_restore");
pub const SYNC_MASS: AzString = AzString::from_const_str("__azdrive_sync_mass");
/// The folder's trash: the dialog, a row's Restore (`__azdrive_sync_trash_restore_<n>`, the
/// rows in their order) and Restore all.
pub const SYNC_TRASH: AzString = AzString::from_const_str("__azdrive_sync_trash");
#[must_use]
pub fn sync_trash_restore(row: usize) -> AzString {
    AzString::from(format!("__azdrive_sync_trash_restore_{row}"))
}
pub const SYNC_TRASH_RESTORE_ALL: AzString =
    AzString::from_const_str("__azdrive_sync_trash_restore_all");
pub const SYNC_MASS_KEEP: AzString = AzString::from_const_str("__azdrive_sync_mass_keep");
pub const SYNC_MASS_DELETE: AzString = AzString::from_const_str("__azdrive_sync_mass_delete");
/// The Properties dialog.
pub const PROPERTIES: AzString = AzString::from_const_str("__azdrive_properties");
/// The transfer queue.
pub const TRANSFERS: AzString = AzString::from_const_str("__azdrive_transfers");
/// A dialog shown as a sheet inside the window (`--dialogs inline`).
pub const SHEET: AzString = AzString::from_const_str("__azdrive_sheet");
/// The window's dialog (its modal window's node in the page): the node keeps its window by this
/// id while the dialog turns into another, wherever the rebuild moved it among its siblings.
pub const POPUP: AzString = AzString::from_const_str("__azdrive_popup");
/// The Options page and two of its controls.
pub const SETTINGS: AzString = AzString::from_const_str("__azdrive_settings");
pub const SETTING_LAYOUT: AzString = AzString::from_const_str("__azdrive_setting_layout");
pub const SETTING_START: AzString = AzString::from_const_str("__azdrive_setting_start");
/// The About page.
pub const ABOUT: AzString = AzString::from_const_str("__azdrive_about");
/// One of the File pages (`ui_dialogs::backstage`): `__azdrive_backstage-options`, `__azdrive_backstage-about`,
/// `__azdrive_backstage-close`.
#[must_use]
pub fn backstage_page(name: &str) -> AzString {
    AzString::from(format!("__azdrive_backstage-{name}"))
}

/// The preview pane and what it shows.
pub const PREVIEW_PANE: AzString = AzString::from_const_str("__azdrive_preview_pane");
/// A phone's preview pane as a virtual view of its own (it draws the item at the list's top edge).
pub const PREVIEW_VIEW: AzString = AzString::from_const_str("__azdrive_preview_view");
/// The pane's cross, and the handle at the edge that brings it back.
pub const PREVIEW_CLOSE: AzString = AzString::from_const_str("__azdrive_preview_close");
pub const PREVIEW_HANDLE: AzString = AzString::from_const_str("__azdrive_preview_handle");
/// Under the preview: the item's name, kind, what it is, Open and Copy link.
pub const PREVIEW_INFO: AzString = AzString::from_const_str("__azdrive_preview_info");
pub const PREVIEW_TEXT: AzString = AzString::from_const_str("__azdrive_preview_text");
pub const PREVIEW_IMAGE: AzString = AzString::from_const_str("__azdrive_preview_image");
pub const PREVIEW_AUDIO: AzString = AzString::from_const_str("__azdrive_preview_audio");
pub const PREVIEW_PLAY: AzString = AzString::from_const_str("__azdrive_preview_play");
pub const PREVIEW_VIDEO: AzString = AzString::from_const_str("__azdrive_preview_video");
/// The details pane.
pub const DETAILS: AzString = AzString::from_const_str("__azdrive_details");

// ==== classes ====

/// A drive tile of This PC.
pub const DRIVE_CLASS: AzString = AzString::from_const_str("__azdrive_drive");
/// An item of a folder (any layout).
pub const ITEM_CLASS: AzString = AzString::from_const_str("__azdrive_item");
/// An item that is a folder (a drop target).
pub const FOLDER_CLASS: AzString = AzString::from_const_str("__azdrive_folder");
/// An item's name.
pub const NAME_CLASS: AzString = AzString::from_const_str("__azdrive_name");
/// A Details column header.
pub const COLUMN_CLASS: AzString = AzString::from_const_str("__azdrive_column");
/// The draggable edge of a Details column header.
pub const COLUMN_EDGE_CLASS: AzString = AzString::from_const_str("__azdrive_column_edge");
/// A picture drawn as a thumbnail.
pub const THUMBNAIL_CLASS: AzString = AzString::from_const_str("__azdrive_thumbnail");
/// A Details row on an odd line (Explorer's alternate shade).
pub const ROW_ALT_CLASS: AzString = AzString::from_const_str("__azdrive_row_alt");
/// A group's header line in a grouped folder view (a click opens or closes the group).
pub const GROUP_HEADER_CLASS: AzString = AzString::from_const_str("__azdrive_group_header");
/// The header of a folder's search results ("Home › Documents · 2 items").
pub const FIND_GROUP_CLASS: AzString = AzString::from_const_str("__azdrive_find_group");
/// A search result's Match cell (two lines of the text its contents matched on).
pub const FIND_MATCH_CLASS: AzString = AzString::from_const_str("__azdrive_find_match");
/// The sync state icon after an item's name (its accessible name says the state).
pub const SYNC_STATE_CLASS: AzString = AzString::from_const_str("__azdrive_sync_state");
/// The search index's overlay after an item's name: indexed, or not indexable.
pub const INDEX_STATE_CLASS: AzString = AzString::from_const_str("__azdrive_index_state");

/// The folder view's class for its layout: `__azdrive_layout_<name>` (the scripts read which
/// layout is showing from it).
pub const fn layout_class(layout: ViewLayout) -> AzString {
    match layout {
        ViewLayout::ExtraLargeIcons => {
            AzString::from_const_str("__azdrive_layout_extra_large_icons")
        }
        ViewLayout::LargeIcons => AzString::from_const_str("__azdrive_layout_large_icons"),
        ViewLayout::MediumIcons => AzString::from_const_str("__azdrive_layout_medium_icons"),
        ViewLayout::SmallIcons => AzString::from_const_str("__azdrive_layout_small_icons"),
        ViewLayout::List => AzString::from_const_str("__azdrive_layout_list"),
        ViewLayout::Details => AzString::from_const_str("__azdrive_layout_details"),
        ViewLayout::Tiles => AzString::from_const_str("__azdrive_layout_tiles"),
        ViewLayout::Content => AzString::from_const_str("__azdrive_layout_content"),
    }
}

// ==== An encrypted drive's recovery methods (recovery.rs) ====

/// The emergency kit's buttons on the recovery sheet: Print, Save as PDF, Save to a USB stick.
pub const KIT_PRINT: AzString = AzString::from_const_str("__azdrive_kit_print");
pub const KIT_SAVE: AzString = AzString::from_const_str("__azdrive_kit_save");
pub const KIT_USB: AzString = AzString::from_const_str("__azdrive_kit_usb");
/// "Add device": the join code's text and its Save button.
pub const INVITE_CODE: AzString = AzString::from_const_str("__azdrive_invite_code");
pub const INVITE_SAVE: AzString = AzString::from_const_str("__azdrive_invite_save");
/// The line in place of the kit while the token server does not have the code yet.
pub const KIT_NOT_ACTIVE: AzString = AzString::from_const_str("__azdrive_kit_not_active");
/// The recovery sheet's boxes of the groups typed back: `__azdrive_sheet_group_<n>` (0-based,
/// in the order asked).
#[must_use]
pub fn sheet_group(slot: usize) -> AzString {
    AzString::from(format!("__azdrive_sheet_group_{slot}"))
}
/// The recovery sheet's "I have written it down".
pub const SHEET_DONE: AzString = AzString::from_const_str("__azdrive_sheet_done");
/// The recovery sheet's "Hide code and check" (the first step's button).
pub const SHEET_NEXT: AzString = AzString::from_const_str("__azdrive_sheet_next");
/// The check's "Show code again" (the second step's button).
pub const SHEET_BACK: AzString = AzString::from_const_str("__azdrive_sheet_back");
/// The recovery sheet's code (selectable text) and its "Copy".
pub const SHEET_CODE: AzString = AzString::from_const_str("__azdrive_sheet_code");
pub const SHEET_COPY: AzString = AzString::from_const_str("__azdrive_sheet_copy");
/// A drill's code, "Later" and "Check".
pub const DRILL_CODE: AzString = AzString::from_const_str("__azdrive_drill_code");
pub const DRILL_LATER: AzString = AzString::from_const_str("__azdrive_drill_later");
pub const DRILL_CHECK: AzString = AzString::from_const_str("__azdrive_drill_check");
/// Trusted contacts, the owner's "Add": the code, each person's name and contact key, Make.
pub const CONTACTS_CODE: AzString = AzString::from_const_str("__azdrive_contacts_code");
pub const CONTACTS_MAKE: AzString = AzString::from_const_str("__azdrive_contacts_make");
#[must_use]
pub fn contacts_name(slot: usize) -> AzString {
    AzString::from(format!("__azdrive_contacts_name_{slot}"))
}
#[must_use]
pub fn contacts_key(slot: usize) -> AzString {
    AzString::from(format!("__azdrive_contacts_key_{slot}"))
}
/// The shares made: a sealed share's text (by row), Done.
#[must_use]
pub fn contacts_share(row: usize) -> AzString {
    AzString::from(format!("__azdrive_contacts_share_{row}"))
}
/// The "Choose..." button of a person's key file.
#[must_use]
pub fn contacts_choose(slot: usize) -> AzString {
    AzString::from(format!("__azdrive_contacts_choose_{slot}"))
}
pub const CONTACTS_DONE: AzString = AzString::from_const_str("__azdrive_contacts_done");
/// A contact's side: the key made, the text pasted and Continue, the safety number, an answer
/// for a held share (by its place in the list), the reply.
pub const CONTACT_KEY_TEXT: AzString = AzString::from_const_str("__azdrive_contact_key_text");
pub const CONTACT_KEY_SAVE: AzString = AzString::from_const_str("__azdrive_contact_key_save");
pub const CONTACT_PASTE: AzString = AzString::from_const_str("__azdrive_contact_paste");
pub const CONTACT_PASTE_OK: AzString = AzString::from_const_str("__azdrive_contact_paste_ok");
pub const SAFETY_NUMBER: AzString = AzString::from_const_str("__azdrive_safety_number");
#[must_use]
pub fn contact_answer(index: usize) -> AzString {
    AzString::from(format!("__azdrive_contact_answer_{index}"))
}
pub const CONTACT_REPLY: AzString = AzString::from_const_str("__azdrive_contact_reply");
/// Options > Drives > Shares you hold for others: its three doors.
pub const CONTACT_BE: AzString = AzString::from_const_str("__azdrive_contact_be");
pub const CONTACT_TAKE: AzString = AzString::from_const_str("__azdrive_contact_take");
pub const CONTACT_HELP: AzString = AzString::from_const_str("__azdrive_contact_help");
/// Recover with trusted contacts: the request, the two answers' boxes, Recover; the code back.
pub const CONTACTS_REQUEST: AzString = AzString::from_const_str("__azdrive_contacts_request");
#[must_use]
pub fn contacts_answer_box(slot: usize) -> AzString {
    AzString::from(format!("__azdrive_contacts_answer_{slot}"))
}
pub const CONTACTS_RECOVER: AzString = AzString::from_const_str("__azdrive_contacts_recover");
pub const REBUILT_CODE: AzString = AzString::from_const_str("__azdrive_rebuilt_code");
/// Options > Drives' Recovery section, a drive's warning below two methods, a method's button:
/// `__azdrive_method_<drive>_<code|contacts|devices|passkey>_<test|add|remove|count>`.
pub const RECOVERY_METHODS: AzString = AzString::from_const_str("__azdrive_recovery_methods");
#[must_use]
pub fn method_warning(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_method_warning_{}", id_part(drive_id)))
}
#[must_use]
pub fn method_button(
    drive_id: &str,
    method: crate::recovery_health::Method,
    action: crate::recovery_health::MethodAction,
) -> AzString {
    use crate::recovery_health::{Method, MethodAction};
    let method = match method {
        Method::Code => "code",
        Method::Contacts => "contacts",
        Method::OtherDevice => "devices",
        Method::Passkey => "passkey",
    };
    let action = match action {
        MethodAction::Test => "test",
        MethodAction::Add => "add",
        MethodAction::Remove => "remove",
        MethodAction::CountAgain => "count",
    };
    AzString::from(format!("__azdrive_method_{}_{method}_{action}", id_part(drive_id)))
}
/// A printed share's paper buttons on the shares made: `__azdrive_share_<print|save|usb>_<row>`.
#[must_use]
pub fn share_paper(row: usize, what: &str) -> AzString {
    AzString::from(format!("__azdrive_share_{what}_{row}"))
}
/// "Unlock with the recovery code": the code's box.
pub const UNLOCK_CODE: AzString = AzString::from_const_str("__azdrive_unlock_code");
/// Recovering a drive this computer never had: Options > Drives' doors, the kit's code and
/// Find, a found drive's Lock down (by its place in the list), a pending recovery's Finish.
pub const KIT_RECOVER: AzString = AzString::from_const_str("__azdrive_kit_recover");
pub const CONTACTS_RECOVER_NEW: AzString = AzString::from_const_str("__azdrive_contacts_recover_new");
pub const KIT_RECOVER_CODE: AzString = AzString::from_const_str("__azdrive_kit_recover_code");
pub const KIT_RECOVER_FIND: AzString = AzString::from_const_str("__azdrive_kit_recover_find");
#[must_use]
pub fn kit_recover_lockdown(index: usize) -> AzString {
    AzString::from(format!("__azdrive_kit_recover_lockdown_{index}"))
}
#[must_use]
pub fn recovery_finish(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_recovery_finish_{}", id_part(drive_id)))
}
/// A drive's recovery keys in Options > Drives: the block, Check, Add another recovery code,
/// Make the kit find it, a key's Remove; the code typed to sign a change, and its OK.
#[must_use]
pub fn recovery_keys(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_recovery_keys_{}", id_part(drive_id)))
}
#[must_use]
pub fn recovery_keys_check(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_recovery_keys_check_{}", id_part(drive_id)))
}
#[must_use]
pub fn recovery_keys_add(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_recovery_keys_add_{}", id_part(drive_id)))
}
#[must_use]
pub fn recovery_keys_findable(drive_id: &str) -> AzString {
    AzString::from(format!("__azdrive_recovery_keys_findable_{}", id_part(drive_id)))
}
#[must_use]
pub fn recovery_key_remove(drive_id: &str, key_id: &str) -> AzString {
    AzString::from(format!(
        "__azdrive_recovery_key_remove_{}_{}",
        id_part(drive_id),
        id_part(key_id)
    ))
}
pub const RECOVERY_SIGN_CODE: AzString = AzString::from_const_str("__azdrive_recovery_sign_code");
pub const RECOVERY_SIGN_OK: AzString = AzString::from_const_str("__azdrive_recovery_sign_ok");
