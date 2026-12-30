//! The Add drive dialog's pages (its data is `add_drive`, what its buttons start `add_flow`):
//!
//! ```text
//! Choose     [Buy storage]          Azlin cloud storage, the first month free
//!            [Connect data source]  S3, WebDAV, FTP, Google Drive, GitHub, databases, ...
//!            [Enter code]           from another computer, or for a drive paid in cash
//! Country    < Back   "Where do you live?" (first, while no country is declared): why it is
//!            asked, [search], the matching countries (the guess picked)  [Cancel] [Continue]
//! Buy        < Back   "You live in Poland. [Change]"; the tiers (size, price a month or a
//!            year, in the country's currency)   [ ] Pay yearly
//!            with the token server's payment options: the pills in the country's order (a
//!            method each, where the payer finishes and "via <provider>", a switch where two
//!            providers offer it), the chosen pill's notes (what it tells about the payer, what
//!            the payer does), the details a provider wants from the app, the price,
//!            [ ] the consent the order needs
//!            Name [Azlin Storage]   [Create test drive] (a development server)  [Buy ...]
//!            the payment popover under Buy (its own window): [lock] host - what, legal name;
//!            for a card the artwork (brand, number, name) and Name on card; the provider's
//!            page in a <webview>; the price; [Open in browser instead] [Pay ...]
//! Sources    < Back   the sources of this build in their groups (a tile each)
//! Form       < Back   the source, Name, [Sign in to <provider>] and what the sign-in does
//!            (Google Drive, Dropbox, OneDrive), one field per setting (text, password, a
//!            switch, a choice, a path with Choose...), the test's sentence  [Test connection]
//!            [Cancel] [Add drive]
//! ```
//!
//! The dialog is azul's modal `Dialog` - a `<transient-window>` over AzDrive's window (or the
//! sheet of `--dialogs inline`); its content is a subtree of the window's DOM, so every click
//! here asks EVERY window to rebuild (`RefreshDomAllWindows`): the window builds the new page,
//! the dialog's window shows it. The widgets are azul's (Tile, Button, TextInput, CheckBox,
//! DropDown): they follow the app theme.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DialogOnCloseCallbackType,
        DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType,
        TileOnClickCallbackType,
    },
    dialog::{FileDialog, FileOpenResult},
    dom::WebViewEvent,
    misc::TransientAnchor,
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{
        ButtonType, CheckBoxState, Dialog, DialogClosedBy, DialogState, DropDown,
        OnTextInputReturn, TextInputState, TextInputValid, Tile,
    },
};
use azul_appkit::{
    help::help_mark,
    l10n::{self, t, t_args, Arg},
};
use azul_pay::{
    bridge::{clean_name, CardBrand},
    machine::{Chip, Page},
    Choice, Event as PayEvent, Method, PayerField, SecretUrl, State as PayState, SurfaceKind,
};
use azul_storage::{
    catalog::{FieldKind, FieldSpec, ServiceSpec},
    oauth::OAuthProvider,
};

use crate::{
    add_drive::{source_groups, v1_page_allowed, AddDialog, AddPage, BuyStep, OfferState, Periods, TiersState},
    countries,
    add_flow::{self, AddEvent},
    ids, look, pay_words,
    sign_in::{self, SignInSettings, SignInStep},
    source_words, with_state, DriveState, Popup,
};

// ==== Pieces ====

/// Every rebuild the dialog asks for reaches the window that holds its content.
pub(crate) fn everywhere(update: Update) -> Update {
    match update {
        Update::RefreshDom => Update::RefreshDomAllWindows,
        other => other,
    }
}

/// A button or a tile's event.
struct EventRef {
    app: RefAny,
    event: AddEvent,
}

fn event_ref(app: &RefAny, event: AddEvent) -> RefAny {
    RefAny::new(EventRef {
        app: app.clone(),
        event,
    })
}

/// Where a text field writes.
#[derive(Clone, Copy)]
enum TextTarget {
    /// The drive's name (a form's).
    Name,
    /// Buy storage's name.
    BuyName,
    /// The payment popover's cardholder name (drawn on the card artwork).
    CardName,
    /// A form's field.
    Field(&'static str),
    /// "Redeem voucher"'s code.
    VoucherCode,
    /// "Pick up a paid drive with a claim code"'s code.
    ClaimCode,
    /// The country picker's search.
    CountrySearch,
    /// The VAT number of a business (never printed).
    VatId,
    /// A payer's detail a method's provider wants from the app (never printed).
    Payer(PayerField),
}

/// The app, for a callback that builds its event from what it is given (a choice's index, the
/// web view's report).
struct AppRef {
    app: RefAny,
}

/// The providers of a pill's switch, in the switch's order (indices of the offer's providers).
struct ProviderRef {
    app: RefAny,
    providers: Vec<usize>,
}

struct TextRef {
    app: RefAny,
    target: TextTarget,
}

/// A form's switch, choice or path field.
struct KeyRef {
    app: RefAny,
    key: &'static str,
    /// A path field: a folder (else a file).
    folder: bool,
}

/// The dialog kit's text size (azul's wizard pages, settings rows and standard dialogs: text and
/// field values 13px, hints 12px): the dialog's text is set in it, a field's value has it from the widget.
const TEXT_SIZE: &str = "font-size: 13px;";

// The pieces take a key of the resources, or plain words as they are (appkit's label).

fn label(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text))
        .with_css("font-size: 12px; opacity: 0.75; margin-top: 10px; margin-bottom: 4px;")
}

fn note(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text))
        .with_css("font-size: 12px; opacity: 0.75; margin-top: 4px;")
}

fn line(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text)).with_css("margin-top: 8px;")
}

fn error_line(text: &str) -> Dom {
    line(text)
        .with_id(ids::ADD_ERROR)
        .with_css("color: system:danger; user-select: text;")
}

fn heading(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text)).with_css(
        "font-size: 11px; font-weight: bold; text-transform: uppercase; letter-spacing: 1px; \
         opacity: 0.7; margin: 12px 0px 6px 0px;",
    )
}

fn column(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_children(DomVec::from(children))
}

/// The buttons under a page, at its right.
fn buttons(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css(
            "display: flex; flex-direction: row; justify-content: flex-end; flex-wrap: wrap; \
             margin-top: 16px;",
        )
        .with_children(DomVec::from(children))
}

/// A dialog button running `event`; disabled with `why_not`.
fn button(
    app: &RefAny,
    text: &str,
    kind: ButtonType,
    event: AddEvent,
    id: AzString,
    why_not: Option<&str>,
) -> Dom {
    let mut b = Button::with_type(l10n::label(text), kind)
        .with_on_click(event_ref(app, event), on_event as ButtonOnClickCallbackType);
    if let Some(why) = why_not {
        b = b.with_disabled(l10n::label(why));
    }
    b.dom().with_id(id).with_css("margin-left: 6px; margin-top: 4px;")
}

/// Back, and beside it the (?) that says the words of `help`.
fn back_with_help(app: &RefAny, help: &str) -> Dom {
    back(app).with_child(help_mark(&t(help)))
}

/// "< Back" at the top of a page.
fn back(app: &RefAny) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; margin-bottom: 6px;")
        .with_child(
            Button::create(l10n::label("azdrive-add-back"))
                .with_icon(AzString::from("arrow_back"))
                .with_on_click(
                    event_ref(app, AddEvent::Back),
                    on_event as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::ADD_BACK),
        )
}

/// A big choice or a source: azul's Tile (an icon beside a title over a detail line).
fn tile(
    app: &RefAny,
    icon: &str,
    title: &str,
    detail: &str,
    event: AddEvent,
    selected: bool,
    css: &str,
) -> Dom {
    Tile::create(l10n::label(title))
        .with_icon(AzString::from(icon))
        .with_detail(l10n::label(detail))
        .with_selected(selected)
        .with_on_click(event_ref(app, event), on_event as TileOnClickCallbackType)
        .dom()
        .with_css(format!(
            "{css} {}",
            if selected { look::TILE_SELECTED } else { "" }
        ))
}

/// A tile of Buy storage's grids (the tiers, the payment pills): two to a line across the
/// dialog's 460 px, the width holding the tile's padding and the margin after it.
const TWO_TO_A_LINE: &str = "width: 222px; box-sizing: border-box; margin: 0px 8px 8px 0px;";

/// What Enter in the field of `target` runs: the main button of its page. Not where that button
/// orders or pays: money is spent by a press on it alone.
fn enter_event(target: TextTarget) -> Option<AddEvent> {
    match target {
        TextTarget::Name | TextTarget::Field(_) => Some(AddEvent::Save),
        TextTarget::VoucherCode => Some(AddEvent::RedeemVoucher),
        TextTarget::ClaimCode => Some(AddEvent::PickUp),
        TextTarget::BuyName
        | TextTarget::CardName
        | TextTarget::CountrySearch
        | TextTarget::VatId
        | TextTarget::Payer(_) => None,
    }
}

/// A text field writing to `target`; Enter in it presses the page's main button ([`enter_event`]).
fn text_field(app: &RefAny, value: &str, placeholder: &str, secret: bool, target: TextTarget) -> Dom {
    let base = if secret {
        TextInput::create_password()
    } else {
        TextInput::create()
    };
    let field = base
        .with_text(AzString::from(value))
        .with_placeholder(l10n::label(placeholder))
        .with_on_text_input(
            RefAny::new(TextRef {
                app: app.clone(),
                target,
            }),
            on_text as TextInputOnTextInputCallbackType,
        );
    let field = match enter_event(target) {
        Some(event) => crate::ui_dialogs::enter_presses(
            field,
            event_ref(app, event),
            on_event as ButtonOnClickCallbackType,
        ),
        None => field,
    };
    field
        .dom()
}

// ==== The dialog ====

/// The dialog's title and content for `d`; `development`: the token server is a development one
/// (Buy storage offers a test drive).
pub(crate) fn dialog(
    d: &AddDialog,
    development: bool,
    sign_in: &SignInSettings,
    app: &RefAny,
) -> (String, Dom) {
    let (title, page) = match d.page {
        AddPage::Choose => (t("azdrive-add-title"), choose(d, app)),
        AddPage::Buy => {
            let development = match &d.operator {
                Some(operator) => v1_page_allowed(&operator.address),
                None => development,
            };
            (t("azdrive-add-buy-title"), buy(d, development, app))
        }
        AddPage::Operators => {
            let page = column(vec![back(app), crate::ui_operators::page(&d.operators, d.busy(), app)]);
            (t("azdrive-operators-title"), page)
        }
        #[cfg(feature = "encryption")]
        AddPage::Storage => {
            let page = column(vec![back(app), crate::ui_storage_page::page(&d.storage, app)]);
            (t("azdrive-storage-title"), page)
        }
        AddPage::Country => (t("azdrive-add-country-title"), country(d, app)),
        AddPage::Sources => (t("azdrive-add-sources-title"), sources(app)),
        AddPage::Voucher => (t("azdrive-options-redeem-voucher"), voucher(d, app)),
        AddPage::ClaimCode if d.join => (t("azdrive-keys-gone-enter"), claim_code(d, app)),
        AddPage::ClaimCode => (t("azdrive-add-claim-title"), claim_code(d, app)),
        AddPage::Form => {
            let title = match (&d.editing, d.spec()) {
                (Some(_), _) => t_args(
                    "azdrive-add-keys-again",
                    &[("name", Arg::from(d.name.as_str()))],
                ),
                (None, Some(spec)) => {
                    t_args("azdrive-add-connect", &[("name", Arg::from(source_words::name(spec)))])
                }
                (None, None) => t("azdrive-add-sources-title"),
            };
            (title, form(d, sign_in, app))
        }
    };
    // Text that sets no size of its own (a check box's label, a status line) takes the dialog
    // kit's, not the dialog panel's larger one.
    let content = Dom::create_div()
        .with_id(ids::ADD_DRIVE)
        .with_css(crate::look::dialog_column())
        // its pages follow each other: on a desktop they are all one width
        .with_css(if azul_appkit::shell::is_phone() { "" } else { "width: 440px;" })
        .with_css(TEXT_SIZE)
        .with_child(page);
    (title, content)
}

/// The three choices, and why one of them did not open.
fn choose(d: &AddDialog, app: &RefAny) -> Dom {
    let css = "width: 100%; margin-bottom: 10px; padding: 10px;";
    let mut children = vec![
        tile(
            app,
            "shopping_cart",
            "azdrive-add-buy-title",
            "azdrive-add-buy-detail",
            AddEvent::ChooseBuy,
            false,
            css,
        )
        .with_id(ids::ADD_CHOICE_BUY),
        tile(
            app,
            "cable",
            "azdrive-add-connect-title",
            "azdrive-add-connect-detail",
            AddEvent::ChooseConnect,
            false,
            css,
        )
        .with_id(ids::ADD_CHOICE_CONNECT),
        tile(
            app,
            "vpn_key",
            "azdrive-add-claim-button",
            "azdrive-add-claim-detail",
            AddEvent::ClaimCodePage,
            false,
            css,
        )
        .with_id(ids::ADD_CHOICE_CLAIM),
    ];
    if !d.error.is_empty() {
        children.push(error_line(&d.error));
    }
    children.push(buttons(vec![
        #[cfg(feature = "encryption")]
        button(
            app,
            "azdrive-storage-title",
            ButtonType::Default,
            AddEvent::StoragePage,
            ids::ADD_CHOICE_STORAGE,
            None,
        ),
        button(
            app,
            "azdrive-operators-title",
            ButtonType::Default,
            AddEvent::OperatorsPage,
            ids::ADD_CHOICE_OPERATORS,
            None,
        ),
        button(
            app,
            "kit-button-cancel",
            ButtonType::Default,
            AddEvent::Cancel,
            ids::ADD_CANCEL,
            None,
        ),
    ]));
    column(children).with_id(ids::ADD_CHOOSE)
}

/// "Pick up a paid drive with a claim code": the code from the buyer's copy of a cash order,
/// the drive's name, Pick up.
fn claim_code(d: &AddDialog, app: &RefAny) -> Dom {
    let hint = if d.join { "" } else { "AZK1-XXXX-XXXX-..." };
    let mut children = vec![
        label(if d.join { "azdrive-keys-gone-code" } else { "azdrive-add-claim-code" }),
        text_field(app, &d.claim_code, hint, true, TextTarget::ClaimCode).with_id(ids::ADD_CLAIM_CODE),
        label("azdrive-add-name"),
        text_field(app, &d.buy_name, "Azlin Storage", false, TextTarget::BuyName)
            .with_id(ids::ADD_NAME),
    ];
    if !d.join {
        children.insert(0, back_with_help(app, "azdrive-add-drive-paid-cash-info"));
    }
    if !d.notice.is_empty() {
        children.push(line(&d.notice).with_id(ids::ADD_STATUS));
    }
    children.push(buttons(vec![
        button(
            app,
            "kit-button-cancel",
            ButtonType::Default,
            AddEvent::Cancel,
            ids::ADD_CANCEL,
            None,
        ),
        button(
            app,
            if d.join { "azdrive-keys-gone-join" } else { "azdrive-add-pick-up" },
            ButtonType::Primary,
            AddEvent::PickUp,
            ids::ADD_PICK_UP,
            d.busy().then_some("azdrive-add-wait-step"),
        ),
    ]));
    column(children)
}

/// Who sells, and where to ask about the order; nothing for Azlin.
fn seller(d: &AddDialog) -> Option<Dom> {
    let operator = d.operator.as_ref()?;
    let name = crate::ui_operators::name_of(&operator.name, operator.test);
    let seller = if operator.contact.is_empty() {
        name
    } else {
        let contact = Arg::from(operator.contact.as_str());
        t_args("azdrive-operators-seller", &[("name", Arg::from(name)), ("contact", contact)])
    };
    Some(
        Dom::create_span_with_text(AzString::from(seller))
            .with_css("font-size: 15px; font-weight: bold;")
            .with_id(ids::ADD_SELLER),
    )
}

/// Buy storage: the tiers and their prices, monthly or yearly, the name, Create test drive
/// (a development token server), Buy.
fn buy(d: &AddDialog, development: bool, app: &RefAny) -> Dom {
    let mut children = vec![back_with_help(app, "azdrive-add-every-file-info")];
    children.push(seller(d).unwrap_or_else(|| {
        Dom::create_span_with_text(l10n::label("azdrive-add-azlin-storage"))
            .with_css("font-size: 15px; font-weight: bold;")
    }));
    // The declared country: the tiers' currency and the methods follow it.
    if !d.country.is_empty() {
        let said = t_args(
            "azdrive-add-country-line",
            &[("country", Arg::from(countries::name(&d.country)))],
        );
        children.push(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; margin-top: 8px;")
                .with_child(
                    Dom::create_span_with_text(AzString::from(said))
                        .with_css("flex-grow: 1; min-width: 0px;")
                        .with_id(ids::ADD_COUNTRY_LINE),
                )
                .with_child(button(
                    app,
                    "azdrive-add-country-change",
                    ButtonType::Default,
                    AddEvent::ChangeCountry,
                    ids::ADD_COUNTRY,
                    d.busy().then_some("azdrive-add-wait-step"),
                )),
        );
    }
    match &d.tiers {
        TiersState::NotLoaded | TiersState::Loading => {
            children.push(line("azdrive-add-loading-storage-tiers").with_id(ids::ADD_STATUS));
        }
        // Refused for this buyer (a country Azlin does not sell to): said in the window's
        // language, and nothing to try again.
        TiersState::Refused(said) => {
            children.push(error_line(said).with_id(ids::ADD_STATUS));
        }
        TiersState::Failed(why) => {
            children.push(error_line(&t_args(
                "azdrive-add-tiers-failed",
                &[("why", Arg::from(l10n::t_label(why)))],
            )));
            children.push(buttons(vec![button(
                app,
                "azdrive-add-try-again",
                ButtonType::Default,
                AddEvent::RetryTiers,
                ids::ADD_RETRY,
                None,
            )]));
        }
        TiersState::Loaded(tiers) => {
            let cells: Vec<Dom> = tiers
                .tiers
                .iter()
                .enumerate()
                .map(|(index, tier)| {
                    let price = pay_words::tier_price(tier, d.yearly_for(tier))
                        .unwrap_or_else(|| t("azdrive-add-price-on-request"));
                    tile(
                        app,
                        "cloud",
                        &pay_words::quota(tier),
                        &price,
                        AddEvent::Tier(index),
                        index == d.tier,
                        TWO_TO_A_LINE,
                    )
                    .with_id(ids::add_tier(index))
                })
                .collect();
            children.push(
                Dom::create_div()
                    .with_css(
                        "display: flex; flex-direction: row; flex-wrap: wrap; margin-top: 10px; \
                         max-height: 260px; overflow-y: auto;",
                    )
                    .with_children(DomVec::from(cells)),
            );
            // A tier closed for now: "Notify me", kept on this computer.
            for (index, closed) in d.closed.iter().enumerate() {
                children.push(
                    Dom::create_div()
                        .with_css("display: flex; flex-direction: row; align-items: center;")
                        .with_child(line(&t_args(
                            "azdrive-add-tier-closed",
                            &[("tier", Arg::from(closed.as_str()))],
                        )))
                        .with_child(button(
                            app,
                            "azdrive-tier-wait",
                            ButtonType::Default,
                            AddEvent::WaitForTier(index),
                            ids::add_tier_wait(index),
                            None,
                        )),
                );
            }
            // The switch only where the tier is sold both ways; a tier sold by the year only
            // says so (its tile shows the year's price).
            match d.periods() {
                Periods::MonthOrYear => {
                    children.push(
                        Dom::create_div()
                            .with_css("display: flex; flex-direction: row; align-items: center;")
                            .with_child(
                                CheckBox::create(d.yearly)
                                    .with_accessibility_name(l10n::label("azdrive-add-pay-yearly"))
                                    .with_on_toggle(
                                        event_ref(app, AddEvent::Yearly),
                                        on_yearly as CheckBoxOnToggleCallbackType,
                                    )
                                    .dom()
                                    .with_id(ids::ADD_YEARLY),
                            )
                            .with_child(
                                Dom::create_span_with_text(AzString::from(
                                    pay_words::yearly_label(d.chosen_tier()),
                                ))
                                .with_css("margin-left: 8px; cursor: pointer;")
                                .with_callback(
                                    EventFilter::Hover(HoverEventFilter::Click),
                                    event_ref(app, AddEvent::Yearly),
                                    on_event,
                                ),
                            ),
                    );
                }
                Periods::YearOnly => {
                    children.push(note("azdrive-add-sold-by-the-year"));
                }
                Periods::MonthOnly => {}
            }
            if d.offer().is_some() {
                children.extend(payment(d, app));
            } else if matches!(d.offer, OfferState::Loading) {
                children.push(note("azdrive-add-loading-payment-options"));
            } else if let Some(sentence) = d.refused() {
                // The token server's own sentence (a country it does not serve), as it is.
                children.push(error_line(sentence));
            } else if let Some(why) = d.options_failed() {
                // A failed call is no reason to take a weaker page: the buyer asks again.
                children.push(error_line(&t_args(
                    "azdrive-add-options-failed",
                    &[("why", Arg::from(l10n::t_label(why)))],
                )));
                children.push(buttons(vec![button(
                    app,
                    "azdrive-add-try-again",
                    ButtonType::Default,
                    AddEvent::RetryOptions,
                    ids::ADD_RETRY_OPTIONS,
                    d.busy().then_some("azdrive-add-wait-step"),
                )]));
            }
            if !d.pays_with_pills() {
                if let Some(consent) = &tiers.withdrawal_consent {
                    children.push(note(consent));
                }
            }
            // The page is Azlin's word on its own sales.
            if d.operator.is_none() {
                children.push(
                    note(&t_args("azdrive-add-refund", &[("page", Arg::from(t("azdrive-refund-page")))]))
                        .with_id(ids::ADD_REFUND),
                );
            }
            children.push(label("azdrive-add-name"));
            children.push(
                text_field(app, &d.buy_name, "Azlin Storage", false, TextTarget::BuyName)
                    .with_id(ids::ADD_NAME),
            );
            if d.asks_vat_id() {
                children.push(label("azdrive-add-vat-id"));
                children.push(
                    text_field(app, &d.vat_id, "DE123456789", false, TextTarget::VatId)
                        .with_id(ids::ADD_VAT_ID),
                );
                if d.business().is_err() {
                    children.push(error_line("azdrive-add-vat-id-wrong").with_id(ids::ADD_VAT_ID_WRONG));
                }
            }
        }
    }
    // While the popover shows a page, it says what there is to say.
    if !d.notice.is_empty() && d.pay.presenting().is_none() {
        children.push(line(&d.notice).with_id(ids::ADD_STATUS));
    }
    // Cash by post: the posted order's claim code and its two pages.
    if matches!(d.pay, PayState::Posted { .. }) {
        children.extend(crate::cash::posted_pieces(d.kept.as_ref(), app));
    }
    let mut row = Vec::new();
    if d.paying() {
        if let PayState::Waiting {
            browser: Some(_), ..
        } = &d.pay
        {
            row.push(button(
                app,
                "azdrive-add-open-again",
                ButtonType::Default,
                AddEvent::OpenInBrowser,
                ids::ADD_OPEN_AGAIN,
                None,
            ));
        }
        row.push(button(
            app,
            "azdrive-add-stop-waiting",
            ButtonType::Default,
            AddEvent::StopWaiting,
            ids::ADD_STOP,
            None,
        ));
    } else {
        if matches!(d.pay, PayState::InFlight { .. }) {
            row.push(button(
                app,
                "azdrive-add-check-again",
                ButtonType::Default,
                AddEvent::CheckAgain,
                ids::ADD_CHECK_AGAIN,
                None,
            ));
        }
        let busy = d.busy().then_some("azdrive-add-wait-step");
        let not_loaded = d.order_waits_for();
        // Nothing can be bought where the token server refused this buyer.
        let not_loaded = not_loaded.or(d.refused());
        if development {
            row.push(button(
                app,
                "azdrive-add-test-drive",
                ButtonType::Default,
                AddEvent::CreateTestDrive,
                ids::ADD_CREATE_TEST,
                busy.or(not_loaded),
            ));
        }
        row.push(button(
            app,
            "kit-button-cancel",
            ButtonType::Default,
            AddEvent::Cancel,
            ids::ADD_CANCEL,
            None,
        ));
        let order = match d.offer().and_then(|o| o.legal.order_button.clone()) {
            Some(words) if d.pays_with_pills() => words,
            _ => d.buy_label(),
        };
        // Cash by post where the token server's tier list names it and no pill offers it.
        if d.cash_choice().is_some() {
            row.push(button(
                app,
                "azdrive-add-pay-cash",
                ButtonType::Default,
                AddEvent::PayCash,
                ids::ADD_PAY_CASH,
                busy.or(not_loaded),
            ));
        }
        row.push(button(
            app,
            &order,
            ButtonType::Primary,
            AddEvent::Buy,
            ids::ADD_BUY_BUTTON,
            busy.or(not_loaded),
        ));
        // The payment popover hangs off the order button's row: its own window.
        if let Some(popover) = pay_popover(d, app) {
            row.push(popover);
        }
    }
    if matches!(d.step, BuyStep::Paying { .. }) && matches!(d.pay, PayState::Choosing) {
        children.push(note("azdrive-add-paying-happens-payment-page"));
    }
    children.push(buttons(row));
    // A voucher is never a pill: a line of its own (azlin-pay's pills).
    if !d.paying() {
        children.push(buttons(vec![button(
            app,
            "azdrive-add-have-voucher",
            ButtonType::Default,
            AddEvent::VoucherPage,
            ids::ADD_VOUCHER,
            d.busy().then_some("azdrive-add-wait-step"),
        )]));
    }
    column(children).with_id(ids::ADD_BUY)
}

/// Buy storage's first question, "Where do you live?": why it is asked, the search, the
/// matching countries (the pick highlighted - first the guess from the locale), Continue.
fn country(d: &AddDialog, app: &RefAny) -> Dom {
    let mut children = vec![
        back_with_help(app, "azdrive-add-country-info"),
        text_field(
            app,
            &d.country_query,
            "azdrive-add-country-search",
            false,
            TextTarget::CountrySearch,
        )
        .with_id(ids::ADD_COUNTRY_SEARCH),
    ];
    let matches = d.country_matches();
    if matches.is_empty() {
        children.push(note("azdrive-add-country-none"));
    } else {
        let rows: Vec<Dom> = matches
            .iter()
            .map(|code| {
                // the code itself (a `&'static str`, what the event keeps), not a reference to it
                let code = *code;
                let picked = d.country_pick == Some(code);
                Dom::create_div()
                    .with_css(format!(
                        "{} {}",
                        look::ROW,
                        if picked { look::ROW_SELECTED } else { "" }
                    ))
                    .with_css("padding-left: 8px;")
                    .with_child(Dom::create_span_with_text(AzString::from(countries::name(
                        code,
                    ))))
                    .with_callback(
                        EventFilter::Hover(HoverEventFilter::Click),
                        event_ref(app, AddEvent::PickCountry(code)),
                        on_event,
                    )
                    .with_id(ids::add_country_option(code))
            })
            .collect();
        children.push(
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: column; margin-top: 8px; max-height: 260px; \
                     overflow-y: auto;",
                )
                .with_children(DomVec::from(rows))
                .with_id(ids::ADD_COUNTRY_LIST),
        );
    }
    if !d.notice.is_empty() {
        children.push(line(&d.notice).with_id(ids::ADD_STATUS));
    }
    children.push(buttons(vec![
        button(
            app,
            "kit-button-cancel",
            ButtonType::Default,
            AddEvent::Cancel,
            ids::ADD_CANCEL,
            None,
        ),
        button(
            app,
            "azdrive-add-country-continue",
            ButtonType::Primary,
            AddEvent::ConfirmCountry,
            ids::ADD_COUNTRY_CONTINUE,
            d.country_pick
                .is_none()
                .then_some("azdrive-add-country-pick-first"),
        ),
    ]));
    column(children).with_id(ids::ADD_COUNTRY_PAGE)
}

/// "Redeem voucher": its code, then the new drive it buys - the voucher's months (or its
/// value) of the tier it names, else of the tier chosen; named as Buy storage's name says.
fn voucher(d: &AddDialog, app: &RefAny) -> Dom {
    let mut children = vec![back(app)];
    children.extend(seller(d));
    children.extend([
        note("azdrive-add-voucher-buys-new-drive"),
        label("azdrive-voucher-code"),
        text_field(
            app,
            &d.voucher_code,
            "AZ-XXXX-XXXX",
            false,
            TextTarget::VoucherCode,
        )
        .with_id(ids::ADD_VOUCHER_CODE),
    ]);
    if !d.notice.is_empty() {
        children.push(line(&d.notice).with_id(ids::ADD_STATUS));
    }
    children.push(buttons(vec![
        button(
            app,
            "kit-button-cancel",
            ButtonType::Default,
            AddEvent::Cancel,
            ids::ADD_CANCEL,
            None,
        ),
        button(
            app,
            "azdrive-voucher-redeem",
            ButtonType::Primary,
            AddEvent::RedeemVoucher,
            ids::ADD_VOUCHER_REDEEM,
            d.busy().then_some("azdrive-add-wait-step"),
        ),
    ]));
    column(children)
}

// ==== Buy storage's payment ====

/// The country, the pills (each a method with its provider), a pill's provider switch, the
/// offer's price and the consent the order needs.
fn payment(d: &AddDialog, app: &RefAny) -> Vec<Dom> {
    let Some(offer) = d.offer() else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    let shown = d.pills();
    if shown.is_empty() {
        parts.push(note("azdrive-add-no-payment-method-app"));
        return parts;
    }
    parts.push(label("azdrive-add-pay"));
    let chosen = d.chosen_pill();
    let cells: Vec<Dom> = shown
        .iter()
        .map(|pill| {
            let pill = match &chosen {
                Some(c) if c.method == pill.method => c,
                _ => pill,
            };
            let selected = chosen.as_ref().is_some_and(|c| c.method == pill.method);
            // Where the payer finishes is said on the pill, before it is picked.
            let via = pay_words::via(pill.provider(offer));
            let hint = Choice::of(offer, pill, &d.pill_context())
                .and_then(|choice| pay_words::pill_hint(&choice));
            // Where the payer finishes and who takes the payment, a line each.
            let detail = match hint {
                Some(hint) => format!("{hint}\n{via}"),
                None => via,
            };
            tile(
                app,
                pill.method.icon(),
                &pay_words::method(pill.method),
                &detail,
                AddEvent::Pill(pill.method),
                selected,
                TWO_TO_A_LINE,
            )
            .with_id(ids::add_pill(pill.method.as_str()))
        })
        .collect();
    parts.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; margin-top: 4px;")
            .with_children(DomVec::from(cells)),
    );
    if let Some(pill) = chosen.as_ref().filter(|p| p.providers.len() > 1) {
        let names: Vec<AzString> = pill
            .providers
            .iter()
            .map(|&i| AzString::from(pay_words::via(&offer.providers[i])))
            .collect();
        let at = pill
            .providers
            .iter()
            .position(|&i| i == pill.chosen)
            .unwrap_or(0);
        parts.push(
            DropDown::create(StringVec::from(names))
                .with_selected(at)
                .with_accessibility_name(l10n::label("azdrive-add-payment-provider"))
                .with_on_choice_change(
                    RefAny::new(ProviderRef {
                        app: app.clone(),
                        providers: pill.providers.clone(),
                    }),
                    on_pill_provider as DropDownOnChoiceChangeCallbackType,
                )
                .dom()
                .with_id(ids::ADD_PROVIDER),
        );
    }
    // The chosen pill's notes: what it tells about the payer and who asks, what the payer does.
    if let Some(choice) = d.choice() {
        let notes: Vec<Dom> = pay_words::pill_note(&choice)
            .iter()
            .map(|sentence| note(sentence))
            .collect();
        if !notes.is_empty() {
            parts.push(column(notes).with_id(ids::ADD_PILL_NOTE));
        }
        // The details a provider wants from the app: exactly these, sent once with the order.
        let asked = choice.method.identity.app_fields().to_vec();
        if !asked.is_empty() {
            parts.push(label(&t_args(
                "azdrive-pay-payer-heading",
                &[("provider", Arg::from(choice.provider.spec.name))],
            )));
            for field in asked {
                let words = pay_words::payer_label(field);
                parts.push(
                    text_field(app, d.payer.get(field), &words, false, TextTarget::Payer(field))
                        .with_id(ids::add_payer(field.as_str())),
                );
            }
        }
    }
    // The price of the chosen method: its own charge. The offer's VAT line belongs to the offer's
    // price, so it stands only where the method charges that currency.
    match (d.price_shown(), &offer.price) {
        (Some(shown), Some(price)) if shown.currency == price.amount.currency => {
            let mut priced = price.clone();
            priced.amount = shown;
            parts.push(note(&pay_words::price(&priced)).with_id(ids::ADD_PRICE));
        }
        (Some(shown), _) => parts.push(note(&pay_words::show(&shown)).with_id(ids::ADD_PRICE)),
        (None, _) => {}
    }
    let consent = offer
        .legal
        .withdrawal_consent
        .clone()
        .unwrap_or_else(|| t("azdrive-add-consent"));
    parts.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; margin-top: 8px;")
            .with_child(
                CheckBox::create(d.consent)
                    .with_accessibility_name(l10n::label("azdrive-add-consent-name"))
                    .with_on_toggle(
                        event_ref(app, AddEvent::Consent),
                        on_consent as CheckBoxOnToggleCallbackType,
                    )
                    .dom()
                    .with_id(ids::ADD_CONSENT),
            )
            .with_child(
                Dom::create_span_with_text(AzString::from(consent))
                    .with_css("margin-left: 8px; font-size: 12px; flex-shrink: 1; min-width: 0px; cursor: pointer;")
                    .with_callback(
                        EventFilter::Hover(HoverEventFilter::Click),
                        event_ref(app, AddEvent::Consent),
                        on_event,
                    ),
            ),
    );
    parts
}

/// The amount the order costs: the checkout's own charge once there is one (what its page asks),
/// else what the order was shown at ([`AddDialog::price_shown`]: the chosen method's own charge,
/// not the offer's one price).
fn amount(d: &AddDialog) -> String {
    d.charge
        .clone()
        .or_else(|| d.price_shown())
        .map(|price| pay_words::show(&price))
        .unwrap_or_default()
}

/// The popover of the machine's checkout while it shows a page: a `<transient-window>` of the
/// dialog's (azul's Dialog, not modal, anchored under the order button, no light dismiss - an
/// outside click never drops a half-typed payment), with the verified-origin chip, for a card
/// the artwork and the cardholder name, the provider's page in the web view, the price, Pay and
/// "Open in browser instead".
fn pay_popover(d: &AddDialog, app: &RefAny) -> Option<Dom> {
    let (checkout, page) = d.pay.presenting()?;
    let chip = d.pay.chip()?;
    let fields = checkout.surface.kind == SurfaceKind::PopoverFields;
    let card = fields && checkout.choice.method.method == Method::Card;
    let mut parts = vec![chip_dom(&chip)];
    if card {
        parts.push(card_art(d, page));
        parts.push(label("azdrive-add-name-card"));
        parts.push(
            text_field(app, &d.card_name, "azdrive-add-name-card", false, TextTarget::CardName)
                .with_id(ids::PAY_NAME),
        );
    }
    let height = page
        .height
        .unwrap_or(if fields { 190 } else { 440 })
        .clamp(120, 640);
    parts.push(
        Dom::create_div()
            .with_css(look::PAY_SLOT)
            .with_child(pay_webview(app, &checkout.surface.url, height)),
    );
    let what = match d.chosen_tier() {
        Some(tier) => t_args(
            "azdrive-pay-what",
            &[
                ("quota", Arg::from(pay_words::quota(tier))),
                ("months", Arg::from(d.months())),
            ],
        ),
        None => String::new(),
    };
    parts.push(line(&format!("{what}   {}", amount(d))));
    if !d.notice.is_empty() {
        parts.push(line(&d.notice).with_id(ids::PAY_NOTICE));
    }
    let mut row = vec![button(
        app,
        "azdrive-add-open-browser",
        ButtonType::Default,
        AddEvent::OpenInBrowser,
        ids::PAY_BROWSER,
        None,
    )];
    if fields {
        let why_not = match &d.pay {
            PayState::Confirming { .. } => Some("azdrive-add-pay-confirming"),
            _ if !(page.ready && page.complete) => Some("azdrive-add-pay-details-first"),
            _ => None,
        };
        row.push(button(
            app,
            &t_args(
                "azdrive-pay-pay-amount",
                &[("amount", Arg::from(amount(d)))],
            ),
            ButtonType::Primary,
            AddEvent::PayConfirm,
            ids::PAY_CONFIRM,
            why_not,
        ));
    }
    parts.push(buttons(row));
    let title = format!(
        "{} {}",
        pay_words::method(checkout.choice.method.method),
        pay_words::via(&checkout.choice.provider)
    );
    let content = Dom::create_div()
        .with_id(ids::PAY_POPOVER)
        .with_css("display: flex; flex-direction: column; width: 360px; max-width: 100%;")
        .with_children(DomVec::from(parts));
    Some(
        Dialog::create(content)
            .with_title(AzString::from(title))
            .with_open(true)
            .with_modal(false)
            .with_anchor(TransientAnchor::Bottom)
            .with_closed_by(DialogClosedBy::None)
            .with_close_button(true)
            .with_on_close(
                event_ref(app, AddEvent::ClosePopover),
                on_popover_closed as DialogOnCloseCallbackType,
            )
            .dom(),
    )
}

/// The verified-origin chip: a lock, the host of the page shown (the last navigation the
/// policy allowed), what it is, the provider's legal name - outside the web view, so no page
/// can draw over it.
fn chip_dom(chip: &Chip) -> Dom {
    let second = match chip.seller {
        Some(seller) => t_args(
            "azdrive-add-sold-by",
            &[
                ("name", Arg::from(chip.legal_name)),
                ("seller", Arg::from(seller)),
            ],
        ),
        None => chip.legal_name.to_string(),
    };
    Dom::create_div()
        .with_id(ids::PAY_CHIP)
        .with_css(look::PAY_CHIP)
        .with_child(
            Dom::create_icon(AzString::from("lock"))
                .with_css("font-size: 16px; margin-right: 8px; flex-shrink: 0;"),
        )
        .with_child(column(vec![
            // Each span is a flex item, which drops a leading space (as in any browser): the
            // gap between the host and its words is the row's.
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; column-gap: 0.3em;")
                .with_child(
                    Dom::create_span_with_text(AzString::from(chip.host.as_str()))
                        .with_id(ids::PAY_HOST)
                        .with_css("font-weight: bold;"),
                )
                .with_child(Dom::create_span_with_text(AzString::from(format!(
                    "- {}",
                    pay_words::chip_page(chip.page, chip.provider)
                )))),
            Dom::create_span_with_text(AzString::from(second))
                .with_css("font-size: 11px; opacity: 0.8;"),
        ]))
}

/// The card artwork: the brand the fields page reported, the masked number (the provider's
/// last four once it echoes them), the cardholder's name as typed.
fn card_art(d: &AddDialog, page: &Page) -> Dom {
    let brand = page.brand.map_or("", CardBrand::label);
    let number = match &page.last4 {
        Some(last4) => format!("**** **** **** {last4}"),
        None => String::from("**** **** **** ****"),
    };
    let typed = clean_name(&d.card_name).to_uppercase();
    let holder = if typed.is_empty() {
        String::from("CARDHOLDER")
    } else {
        typed
    };
    Dom::create_div()
        .with_id(ids::PAY_CARD)
        .with_css(look::PAY_CARD)
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; justify-content: space-between;")
                .with_child(
                    Dom::create_span_with_text(AzString::from("AZLIN"))
                        .with_css("font-weight: bold; letter-spacing: 3px;"),
                )
                .with_child(
                    Dom::create_span_with_text(AzString::from(brand))
                        .with_id(ids::PAY_BRAND)
                        .with_css("font-weight: bold;"),
                ),
        )
        .with_child(
            Dom::create_span_with_text(AzString::from(number))
                .with_css("font-size: 17px; letter-spacing: 2px;"),
        )
        .with_child(
            Dom::create_span_with_text(AzString::from(holder))
                .with_css("font-size: 12px; opacity: 0.9;"),
        )
}

/// The provider's page (`url`) in the web view: every main-frame navigation, finished load and
/// failed load goes to the machine; the marker is how Pay finds it.
fn pay_webview(app: &RefAny, url: &SecretUrl, height: u32) -> Dom {
    let data = RefAny::new(AppRef { app: app.clone() });
    Dom::create_webview(AzString::from(url.reveal()))
        .with_marker(OptionString::Some(AzString::from(ids::PAY_WEBVIEW_MARKER)))
        .with_id(ids::PAY_WEBVIEW)
        .with_css(format!("width: 100%; height: {height}px;"))
        .with_callback(
            EventFilter::Component(ComponentEventFilter::WebViewNavigationRequested),
            data.clone(),
            on_pay_webview,
        )
        .with_callback(
            EventFilter::Component(ComponentEventFilter::WebViewLoadFinished),
            data.clone(),
            on_pay_webview,
        )
        .with_callback(
            EventFilter::Component(ComponentEventFilter::WebViewLoadFailed),
            data,
            on_pay_webview,
        )
}

/// The sources this build can open, in their groups.
fn sources(app: &RefAny) -> Dom {
    let (groups, unavailable) = source_groups();
    let mut list = Vec::new();
    for (group, specs) in groups {
        list.push(heading(&source_words::group(group)));
        let cells: Vec<Dom> = specs
            .iter()
            .map(|spec| {
                tile(
                    app,
                    spec.icon,
                    &source_words::name(spec),
                    &source_words::summary(spec),
                    AddEvent::Service(spec.id),
                    false,
                    // one to a line, so a source's summary is not cut off
                    "width: 100%; box-sizing: border-box; margin-bottom: 4px;",
                )
                .with_id(ids::add_service(spec.id))
            })
            .collect();
        list.push(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column;")
                .with_children(DomVec::from(cells)),
        );
    }
    let mut children = vec![
        back_with_help(app, "azdrive-add-connection-info"),
        Dom::create_div()
            .with_css(
                "display: flex; flex-direction: column; max-height: 380px; overflow-y: auto; \
                 margin-top: 4px;",
            )
            .with_children(DomVec::from(list)),
    ];
    if unavailable > 0 {
        children.push(note(&t_args(
            "azdrive-add-more-sources",
            &[("count", Arg::from(unavailable))],
        )));
    }
    children.push(buttons(vec![button(
        app,
        "kit-button-cancel",
        ButtonType::Default,
        AddEvent::Cancel,
        ids::ADD_CANCEL,
        None,
    )]));
    column(children).with_id(ids::ADD_SOURCES)
}

/// One field of a source's form.
fn field(d: &AddDialog, app: &RefAny, f: &'static FieldSpec) -> Dom {
    let title = source_words::field_title(f);
    let field_label = AzString::from(source_words::field_label(f));
    let placeholder = source_words::placeholder(f);
    let value = d.value(f.key);
    let control = match f.kind {
        FieldKind::Bool => {
            return Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: row; align-items: center; margin-top: 10px;",
                )
                .with_child(
                    CheckBox::create(d.bool_value(f.key))
                        .with_accessibility_name(field_label.clone())
                        .with_on_toggle(
                            RefAny::new(KeyRef {
                                app: app.clone(),
                                key: f.key,
                                folder: false,
                            }),
                            on_check as CheckBoxOnToggleCallbackType,
                        )
                        .dom()
                        .with_id(ids::add_field(f.key)),
                )
                .with_child(
                    Dom::create_span_with_text(field_label).with_css("margin-left: 8px;"),
                );
        }
        FieldKind::Choice(words) => {
            let selected = words.iter().position(|w| *w == value).unwrap_or(0);
            DropDown::create(StringVec::from(
                words
                    .iter()
                    .map(|w| AzString::from(*w))
                    .collect::<Vec<AzString>>(),
            ))
            .with_selected(selected)
            .with_accessibility_name(field_label)
            .with_on_choice_change(
                RefAny::new(KeyRef {
                    app: app.clone(),
                    key: f.key,
                    folder: false,
                }),
                on_choice as DropDownOnChoiceChangeCallbackType,
            )
            .dom()
            .with_id(ids::add_field(f.key))
        }
        FieldKind::Path => Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center;")
            .with_child(
                text_field(app, value, &placeholder, false, TextTarget::Field(f.key))
                    .with_id(ids::add_field(f.key))
                    .with_css("flex-grow: 1; min-width: 0px;"),
            )
            .with_child(
                Button::create(l10n::label("azdrive-add-choose-path"))
                    .with_on_click(
                        RefAny::new(KeyRef {
                            app: app.clone(),
                            key: f.key,
                            // A database is a file; every other path a folder.
                            folder: f.key != "path",
                        }),
                        on_choose_path as ButtonOnClickCallbackType,
                    )
                    .dom()
                    .with_id(ids::add_choose(f.key))
                    .with_css("margin-left: 6px;"),
            ),
        FieldKind::Secret => {
            text_field(app, value, &placeholder, true, TextTarget::Field(f.key))
                .with_id(ids::add_field(f.key))
        }
        FieldKind::Text | FieldKind::Url | FieldKind::Number => {
            text_field(app, value, &placeholder, false, TextTarget::Field(f.key))
                .with_id(ids::add_field(f.key))
        }
    };
    let mut parts = vec![label(&title), control];
    if !f.help.is_empty() {
        parts.push(note(&source_words::help(f)));
    }
    column(parts)
}

/// A consumer cloud's sign-in: "Sign in to <provider>" and what it does - or which setting
/// its OAuth client needs (the button is off then, and says it too).
fn sign_in_row(
    d: &AddDialog,
    settings: &SignInSettings,
    app: &RefAny,
    provider: &OAuthProvider,
) -> Dom {
    let missing = sign_in::plan(provider.scheme, settings).err();
    let (text, failed) = match (&d.sign_in, &missing) {
        (SignInStep::Idle, Some(why)) => (l10n::t_label(why), true),
        (SignInStep::Idle, None) => (String::new(), false),
        (SignInStep::Waiting, _) => (t("azdrive-add-sign-in-waiting"), false),
        (SignInStep::Exchanging, _) => (t("azdrive-add-signing-in"), false),
        (SignInStep::SignedIn, _) => (
            t_args("azdrive-add-signed-in", &[("provider", Arg::from(provider.name))]),
            false,
        ),
        (SignInStep::Failed(why), _) => (l10n::t_label(why), true),
    };
    let why_not = missing
        .as_deref()
        .or_else(|| d.signing_in().then_some("azdrive-add-sign-in-runs"));
    let label = t_args(
        if matches!(d.sign_in, SignInStep::SignedIn) {
            "azdrive-add-sign-in-again"
        } else {
            "azdrive-add-sign-in-to"
        },
        &[("provider", Arg::from(provider.name))],
    );
    let mut status = note(&text).with_id(ids::ADD_SIGN_IN_STATUS);
    if failed {
        status = status.with_css("color: system:danger; opacity: 1;");
    }
    let mut rows = vec![Dom::create_div()
        .with_css("display: flex; flex-direction: row; margin-top: 8px;")
        .with_child(button(
            app,
            &label,
            ButtonType::Primary,
            AddEvent::SignIn,
            ids::ADD_SIGN_IN,
            why_not,
        ))];
    if !text.is_empty() {
        rows.push(status);
    }
    column(rows)
}

/// A source's form: its name, its fields, the test's sentence, Test connection / Add drive.
fn form(d: &AddDialog, sign_in: &SignInSettings, app: &RefAny) -> Dom {
    let Some(spec) = d.spec() else {
        return column(vec![back(app), error_line("azdrive-add-choose-source-first")]);
    };
    let mut children = Vec::new();
    // the title names the source; a drive that lost its keys has its own name there
    if d.editing.is_some() {
        children.push(header(spec));
    } else {
        children.push(back(app));
    }
    if let Some(provider) = d.sign_in_provider() {
        children.push(sign_in_row(d, sign_in, app, provider));
    }
    let mut fields = vec![
        label("azdrive-add-name"),
        text_field(
            app,
            &d.name,
            &source_words::name(spec),
            false,
            TextTarget::Name,
        )
        .with_id(ids::ADD_NAME),
    ];
    fields.extend(spec.fields.iter().map(|f| field(d, app, f)));
    if spec.read_only {
        fields.push(note("azdrive-add-azdrive-browses-source-does"));
    }
    children.push(
        Dom::create_div()
            .with_css(
                "display: flex; flex-direction: column; max-height: 400px; overflow-y: auto; \
                 padding-right: 4px;",
            )
            .with_children(DomVec::from(fields)),
    );
    let status = if d.testing {
        Some((t("azdrive-add-testing"), false))
    } else {
        match &d.tested {
            Some(Ok(text)) => Some((l10n::t_label(text), false)),
            Some(Err(text)) => Some((
                t_args("azdrive-add-test-failed", &[("why", Arg::from(l10n::t_label(text)))]),
                true,
            )),
            None => None,
        }
    };
    if let Some((text, failed)) = status {
        let mut status = line(&text).with_id(ids::ADD_STATUS);
        if failed {
            status = status.with_css("color: system:danger;");
        }
        children.push(status);
    }
    if !d.error.is_empty() {
        children.push(error_line(&d.error));
    }
    let busy = d.testing.then_some("azdrive-add-test-runs");
    children.push(buttons(vec![
        button(
            app,
            "azdrive-add-test-connection",
            ButtonType::Default,
            AddEvent::Test,
            ids::ADD_TEST,
            busy,
        ),
        button(
            app,
            "kit-button-cancel",
            ButtonType::Default,
            AddEvent::Cancel,
            ids::ADD_CANCEL,
            None,
        ),
        button(
            app,
            if d.editing.is_some() {
                "azdrive-add-save-keys"
            } else {
                "azdrive-add-save-new"
            },
            ButtonType::Primary,
            AddEvent::Save,
            ids::ADD_SAVE,
            None,
        ),
    ]));
    column(children).with_id(ids::ADD_FORM)
}

/// The form's head: the source's icon, name and line.
fn header(spec: &ServiceSpec) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; margin-bottom: 4px;")
        .with_child(
            Dom::create_icon(AzString::from(spec.icon))
                .with_css("font-size: 28px; margin-right: 10px;"),
        )
        .with_child(column(vec![
            Dom::create_span_with_text(AzString::from(source_words::name(spec)))
                .with_css("font-size: 15px; font-weight: bold;"),
            note(&source_words::summary(spec)),
        ]))
}

// ==== The callbacks ====

extern "C" fn on_event(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, event)) = data
        .downcast_ref::<EventRef>()
        .map(|r| (r.app.clone(), r.event.clone()))
    else {
        return Update::DoNothing;
    };
    everywhere(with_state(&mut app, &mut info, |info, app, s| {
        add_flow::event(info, app, s, event)
    }))
}

extern "C" fn on_yearly(data: RefAny, info: CallbackInfo, _state: CheckBoxState) -> Update {
    on_event(data, info)
}

extern "C" fn on_consent(data: RefAny, info: CallbackInfo, _state: CheckBoxState) -> Update {
    on_event(data, info)
}

/// The payment popover's close button.
extern "C" fn on_popover_closed(data: RefAny, info: CallbackInfo, _state: DialogState) -> Update {
    on_event(data, info)
}

/// A pill's provider switch: its index of the switch's providers.
extern "C" fn on_pill_provider(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, provider)) = data
        .downcast_ref::<ProviderRef>()
        .and_then(|r| r.providers.get(index).map(|&p| (r.app.clone(), p)))
    else {
        return Update::DoNothing;
    };
    everywhere(with_state(&mut app, &mut info, |info, app, s| {
        add_flow::event(info, app, s, AddEvent::PillProvider(provider))
    }))
}

/// The payment page's web view reported: a main-frame navigation it asks about (the machine's
/// policy allows it, or it is cancelled here with `prevent_default` - a bridge message, a
/// return page, a login for the browser, a page off the provider's origins), a finished load
/// (the chip follows), a failed load (the next surface).
extern "C" fn on_pay_webview(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<AppRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    let event = match info.get_webview_event().into_option() {
        Some(WebViewEvent::NavigationRequested(navigation)) => PayEvent::Navigation {
            url: navigation.url.as_str().to_string(),
            redirect: navigation.is_redirect,
        },
        Some(WebViewEvent::LoadFinished(url)) => PayEvent::LoadFinished {
            url: url.as_str().to_string(),
        },
        Some(WebViewEvent::LoadFailed(error)) => PayEvent::LoadFailed {
            reason: error.reason.as_str().to_string(),
        },
        _ => return Update::DoNothing,
    };
    let navigation = matches!(event, PayEvent::Navigation { .. });
    // A navigation nobody decided on is cancelled.
    let mut cancel = navigation;
    let update = with_state(&mut app, &mut info, |info, app, s| {
        cancel = add_flow::pay(info, app, s, event);
    });
    if navigation && cancel {
        info.prevent_default();
    }
    everywhere(update)
}

/// A text field: the dialog keeps what it says (no rebuild: the field shows it already).
extern "C" fn on_text(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, target)) = data
        .downcast_ref::<TextRef>()
        .map(|r| (r.app.clone(), r.target))
    else {
        return keep;
    };
    let Some(mut s) = app.downcast_mut::<DriveState>() else {
        return keep;
    };
    let text = state.get_text().as_str().to_string();
    let mut redraw = false;
    if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
        match target {
            TextTarget::Name => d.set_name(&text),
            TextTarget::BuyName => d.buy_name = text,
            // The card artwork shows the name as it is typed: the window that holds the
            // popover's content builds it anew.
            TextTarget::CardName => {
                d.card_name = text;
                redraw = true;
            }
            TextTarget::Field(key) => d.set_value(key, &text),
            TextTarget::VoucherCode => {
                d.voucher_code = text;
                d.notice.clear();
            }
            TextTarget::ClaimCode => {
                d.claim_code = text;
                d.notice.clear();
            }
            // The list under the search follows every keystroke.
            TextTarget::CountrySearch => {
                d.search_country(&text);
                redraw = true;
            }
            // The order button waits while the number is wrong.
            TextTarget::VatId => {
                let before = d.order_waits_for();
                d.vat_id = text;
                redraw = d.order_waits_for() != before;
            }
            TextTarget::Payer(field) => d.set_payer(field, &text),
        }
    }
    OnTextInputReturn {
        update: if redraw {
            Update::RefreshDomAllWindows
        } else {
            Update::DoNothing
        },
        valid: TextInputValid::Yes,
    }
}

/// A switch of the form.
extern "C" fn on_check(mut data: RefAny, mut info: CallbackInfo, _state: CheckBoxState) -> Update {
    let Some((mut app, key)) = data
        .downcast_ref::<KeyRef>()
        .map(|r| (r.app.clone(), r.key))
    else {
        return Update::DoNothing;
    };
    everywhere(with_state(&mut app, &mut info, |_info, _app, s| {
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            d.toggle(key);
        }
    }))
}

/// A choice of the form.
extern "C" fn on_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, key)) = data
        .downcast_ref::<KeyRef>()
        .map(|r| (r.app.clone(), r.key))
    else {
        return Update::DoNothing;
    };
    everywhere(with_state(&mut app, &mut info, |_info, _app, s| {
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            d.choose(key, index);
        }
    }))
}

/// "Choose ...": the system's folder (or file) dialog fills a path field.
extern "C" fn on_choose_path(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((app, key, folder)) = data
        .downcast_ref::<KeyRef>()
        .map(|r| (r.app.clone(), r.key, r.folder))
    else {
        return Update::DoNothing;
    };
    let picker = RefAny::new(KeyRef { app, key, folder });
    if folder {
        let _request = FileDialog::open_directory(
            l10n::label("azdrive-add-choose-folder"),
            OptionString::None,
            picker,
            on_path_picked,
        );
    } else {
        let _request = FileDialog::open_file(
            l10n::label("azdrive-add-choose-database"),
            OptionString::None,
            OptionFileTypeList::None,
            picker,
            on_path_picked,
        );
    }
    Update::DoNothing
}

/// The system's dialog answered: the path goes into its field.
extern "C" fn on_path_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let text = path.inner.as_str().to_string();
    let Some((mut app, key)) = data
        .downcast_ref::<KeyRef>()
        .map(|r| (r.app.clone(), r.key))
    else {
        return Update::DoNothing;
    };
    everywhere(with_state(&mut app, &mut info, |_info, _app, s| {
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            d.set_value(key, &text);
        }
    }))
}

#[cfg(test)]
mod tests {
    use azcloud_kit::{Tier, Tiers};
    use azul::css::{
        CssDeclaration, CssProperty, LayoutWidth, LayoutWidthValue, StyleFontSizeValue,
    };

    use super::*;

    /// The font size (px) `dom`'s own sheets give it - the app's `with_css`, never a widget's
    /// UA default (rule priority 0).
    fn own_font_size(dom: &Dom) -> Option<f32> {
        dom.css
            .as_slice()
            .iter()
            .flat_map(|css| css.rules.as_slice().iter())
            .filter(|rule| rule.priority > 0)
            .flat_map(|rule| rule.declarations.as_slice().iter())
            .filter_map(|declaration| match declaration {
                CssDeclaration::Static(CssProperty::FontSize(StyleFontSizeValue::Exact(size))) => {
                    Some(size.inner.number.get())
                }
                _ => None,
            })
            .next_back()
    }

    /// The size the text `text` is set in inside `dom`: the nearest of its boxes that sets one
    /// (`None`: nothing inside `dom` does, the text takes what is around the dialog). `None`
    /// outside: no such text.
    fn size_of_text(dom: &Dom, text: &str, around: Option<f32>) -> Option<Option<f32>> {
        let here = own_font_size(dom).or(around);
        if dom.root.node_type.get_text().into_option().is_some_and(|t| t.as_str() == text) {
            return Some(here);
        }
        dom.children.as_slice().iter().find_map(|child| size_of_text(child, text, here))
    }

    /// The box with the id `id` in `dom`.
    fn with_id<'a>(dom: &'a Dom, id: &AzString) -> Option<&'a Dom> {
        if dom.root.has_id(id.clone()) {
            return Some(dom);
        }
        dom.children.as_slice().iter().find_map(|child| with_id(child, id))
    }

    /// Buy storage with two tiers loaded, for a buyer who declared where they live (the
    /// tiers come after that question).
    fn buy_page() -> Dom {
        let _words = crate::l10n::in_english();
        let tier = |id: &str, gb: u64| Tier {
            id: id.to_string(),
            quota_bytes: gb * 1_000_000_000,
            price_month: Some(crate::pay_words_tests::cents(99, "EUR")),
            price_year: Some(crate::pay_words_tests::cents(990, "EUR")),
            currency: crate::pay_words_tests::currency("EUR"),
            first_month_free: true,
            yearly_only: false,
            prepay: azcloud_kit::azlin_contract::Prepay::new(
                azcloud_kit::azlin_contract::Months::ALL.to_vec(),
            )
            .expect("every period"),
            methods: Vec::new(),
        };
        let mut d = AddDialog::new(1);
        assert!(d.set_country("DE"));
        d.choose_buy();
        d.tiers = TiersState::Loaded(Tiers {
            list: 7,
            tiers: vec![tier("100GB", 100), tier("1TB", 1000)],
            methods: vec!["sepa".to_string()],
            withdrawal_consent: None,
        });
        dialog(&d, false, &SignInSettings::default(), &RefAny::new(())).1
    }

    /// The width (px) `dom`'s own sheets give it.
    fn own_width(dom: &Dom) -> Option<f32> {
        dom.css
            .as_slice()
            .iter()
            .flat_map(|css| css.rules.as_slice().iter())
            .flat_map(|rule| rule.declarations.as_slice().iter())
            .filter_map(|declaration| match declaration {
                CssDeclaration::Static(CssProperty::Width(LayoutWidthValue::Exact(
                    LayoutWidth::Px(size),
                ))) => Some(size.number.get()),
                _ => None,
            })
            .next_back()
    }

    /// Every text `dom` shows, in document order.
    fn texts_of(dom: &Dom) -> Vec<String> {
        // An icon's empty text leaf is the slot its glyph is written into when it is styled,
        // no text of the tile's.
        let mut out: Vec<String> = dom
            .root
            .node_type
            .get_text()
            .into_option()
            .map(|t| t.as_str().to_string())
            .filter(|t| !t.is_empty())
            .into_iter()
            .collect();
        for child in dom.children.as_slice() {
            out.extend(texts_of(child));
        }
        out
    }

    /// Buy storage from Poland, paying through Stripe: BLIK (a code from the banking app) and
    /// PayPal (its website).
    fn polish_buy_page() -> Dom {
        let _words = crate::l10n::in_english();
        let tier = |id: &str, gb: u64| Tier {
            id: id.to_string(),
            quota_bytes: gb * 1_000_000_000,
            price_month: Some(crate::pay_words_tests::cents(449, "PLN")),
            price_year: Some(crate::pay_words_tests::cents(4490, "PLN")),
            currency: crate::pay_words_tests::currency("PLN"),
            first_month_free: true,
            yearly_only: false,
            prepay: azcloud_kit::azlin_contract::Prepay::new(
                azcloud_kit::azlin_contract::Months::ALL.to_vec(),
            )
            .expect("every period"),
            methods: Vec::new(),
        };
        let mut d = AddDialog::new(1);
        assert!(d.set_country("PL"));
        d.choose_buy();
        d.tiers = TiersState::Loaded(Tiers {
            list: 7,
            tiers: vec![tier("100GB", 100), tier("1TB", 1000)],
            methods: vec!["blik".to_string(), "paypal".to_string()],
            withdrawal_consent: None,
        });
        let offer = azul_pay::offer::Offer::parse(
            &serde_json::json!({"offers": [{"provider": "stripe",
                "methods": [{"method": "blik"}, {"method": "paypal"}]}]})
            .to_string(),
            &azul_pay::offer::OfferContext::for_token_url("https://token.azlin.io"),
        )
        .expect("an offer");
        d.offer_loaded(offer);
        assert!(d.pays_with_pills(), "harness: the page pays through the pills");
        dialog(&d, false, &SignInSettings::default(), &RefAny::new(())).1
    }

    /// A pill says its method, where the payer finishes and who takes the payment. In tiles
    /// three to a line that never fit beside the tiers' two (3 x 154 px > 460 px) the last two
    /// were cut through a letter ("Code from you", "Opens PayPal'"); the pills now stand two to
    /// a line as the tiers above them, with the hint and the provider on a line each.
    /// Enter in a form's field saves the drive, in a code's field takes the code; no Enter orders or
    /// pays.
    #[test]
    fn enter_runs_the_pages_main_button_but_never_an_order() {
        assert_eq!(enter_event(TextTarget::Field("bucket")), Some(AddEvent::Save));
        assert_eq!(enter_event(TextTarget::Name), Some(AddEvent::Save));
        assert_eq!(enter_event(TextTarget::VoucherCode), Some(AddEvent::RedeemVoucher));
        assert_eq!(enter_event(TextTarget::ClaimCode), Some(AddEvent::PickUp));
        assert_eq!(enter_event(TextTarget::BuyName), None);
        assert_eq!(enter_event(TextTarget::CardName), None);
    }

    #[test]
    fn a_pill_stands_as_wide_as_a_tier_and_says_its_hint_and_provider_on_lines_of_their_own() {
        let page = polish_buy_page();
        let tier = with_id(&page, &ids::add_tier(0)).expect("the first tier");
        let blik = with_id(&page, &ids::add_pill("blik")).expect("the BLIK pill");
        let paypal = with_id(&page, &ids::add_pill("paypal")).expect("the PayPal pill");
        assert_eq!(own_width(blik), own_width(tier), "a pill is as wide as a tier");
        assert_eq!(own_width(paypal), own_width(tier));
        assert_eq!(
            texts_of(blik),
            vec!["BLIK", "Code from your banking app", "via Stripe"]
        );
        assert_eq!(
            texts_of(paypal),
            vec!["PayPal", "Opens PayPal's website", "via Stripe"]
        );
    }

    /// Buy storage with a tier sold only by the year chosen: its tile and Buy say the year's
    /// price, and there is no "Pay yearly" switch to turn off.
    #[test]
    fn a_tier_sold_only_by_the_year_shows_the_years_price_and_no_switch() {
        let _words = crate::l10n::in_english();
        let mut d = AddDialog::new(1);
        assert!(d.set_country("DE"));
        d.choose_buy();
        d.tiers = TiersState::Loaded(Tiers {
            list: 7,
            tiers: vec![Tier {
                id: String::from("12TB"),
                quota_bytes: 12_000_000_000_000,
                price_month: None,
                price_year: Some(crate::pay_words_tests::cents(34_990, "EUR")),
                currency: crate::pay_words_tests::currency("EUR"),
                first_month_free: true,
                yearly_only: true,
                prepay: azcloud_kit::azlin_contract::Prepay::new(vec![
                    azcloud_kit::azlin_contract::Months::try_from(12).expect("12"),
                ])
                .expect("a year"),
                methods: Vec::new(),
            }],
            methods: vec!["sepa".to_string()],
            withdrawal_consent: None,
        });
        let page = dialog(&d, false, &SignInSettings::default(), &RefAny::new(())).1;
        let texts = texts_of(&page);
        assert!(texts.iter().any(|t| t == "EUR 349.90 a year"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("a month")), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Sold by the year only."), "{texts:?}");
        assert!(with_id(&page, &ids::ADD_YEARLY).is_none(), "no switch to a month");
    }

    /// A buyer in a country Azlin does not sell to: the refusal in the window's words, and no
    /// "Try again" (asking again does not change it).
    #[test]
    fn a_refused_country_shows_the_refusal_and_offers_no_try_again() {
        let _words = crate::l10n::in_english();
        let mut d = AddDialog::new(1);
        assert!(d.set_country("DE"));
        d.choose_buy();
        d.tiers = TiersState::Refused(String::from(
            "Azlin Storage is not sold in your country yet. Nothing was charged.",
        ));
        let page = dialog(&d, false, &SignInSettings::default(), &RefAny::new(())).1;
        assert!(texts_of(&page)
            .iter()
            .any(|t| t.starts_with("Azlin Storage is not sold in your country")));
        assert!(with_id(&page, &ids::ADD_RETRY).is_none(), "nothing to try again");
    }

    /// The dialog kit's sizes (azul's wizard pages, settings rows and standard dialogs): text and
    /// field values 13px, hints 12px. The yearly label took the dialog panel's 14px once.
    #[test]
    fn the_buy_pages_yearly_label_is_set_in_the_dialog_kits_text_size() {
        let page = buy_page();
        assert_eq!(
            size_of_text(&page, "Pay yearly (saves 16 %)", None),
            Some(Some(13.0)),
            "the yearly label: the dialog's text size"
        );
        // the text size of the name is the field's own
        with_id(&page, &ids::ADD_NAME).expect("the name field");
    }
}
