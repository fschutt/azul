//! Paying for an account, drawn: the plans, the ways to pay, and the wait for the payment. What the buttons do is [`crate::pay_page`]'s.
//!
//! Two places show it: Add drive > Other storage before a new account is opened, and the dialog "Plan and payments" of an account that is open.

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType,
        TileOnClickCallbackType,
    },
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{ButtonType, CheckBoxState, DropDown, OnTextInputReturn, TextInputState, TextInputValid, Tile},
};
use azul_appkit::l10n::{self, t, t_args, t_text, Arg};
use azul_pay::PayerField;

use crate::{
    account_devices::utc_day,
    actions::now_secs,
    countries,
    look,
    pay_page::{says_end, Dialog, PayEvent, PayPage, Shop, Step, Waiting, Ways},
    pay_words,
    ui_add_drive::everywhere,
    ui_storage_page::{copy_text, foot, words},
    with_state,
};

pub(crate) const PAGE: AzString = AzString::from_const_str("__azdrive_paying");
pub(crate) const COUNTRY: AzString = AzString::from_const_str("__azdrive_paying_country");
pub(crate) const YEARLY: AzString = AzString::from_const_str("__azdrive_paying_yearly");
pub(crate) const CONTINUE: AzString = AzString::from_const_str("__azdrive_paying_continue");
pub(crate) const CONSENT: AzString = AzString::from_const_str("__azdrive_paying_consent");
pub(crate) const ORDER: AzString = AzString::from_const_str("__azdrive_paying_order");
pub(crate) const PRICE: AzString = AzString::from_const_str("__azdrive_paying_price");
pub(crate) const SITE: AzString = AzString::from_const_str("__azdrive_paying_site");
pub(crate) const OPEN_AGAIN: AzString = AzString::from_const_str("__azdrive_paying_open_again");
pub(crate) const GIVE_UP: AzString = AzString::from_const_str("__azdrive_paying_give_up");
pub(crate) const VOUCHER: AzString = AzString::from_const_str("__azdrive_paying_voucher");
pub(crate) const REDEEM: AzString = AzString::from_const_str("__azdrive_paying_redeem");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_paying_problem");

const SMALL: &str = "font-size: 12px; opacity: 0.75;";
const HEADING: &str = "font-size: 12px; opacity: 0.75; margin-top: 12px; margin-bottom: 4px;";
const ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; margin-top: 8px;";

/// What the app does with a press: it gives the event to its page and starts the work.
pub(crate) type Does = fn(&mut RefAny, &mut CallbackInfo, PayEvent) -> Update;

/// What a button, a tile or a box carries.
struct Press {
    app: RefAny,
    does: Does,
    event: PayEvent,
}

/// "Copy", beside the number of a month.
struct Number(String);

/// Which text is typed.
#[derive(Clone, Copy)]
enum Typed {
    Voucher,
    Payer(PayerField),
}

/// What a field carries.
struct Field {
    app: RefAny,
    does: Does,
    typed: Typed,
}

/// The page with what every part of it needs.
struct Draw<'a> {
    page: &'a PayPage,
    app: &'a RefAny,
    does: Does,
    /// Why the buttons are off, as a key of the words.
    busy: Option<&'static str>,
}

/// The size of a plan as people write it: `1 TB` for `1TB`.
pub(crate) fn size(plan: &str) -> String {
    match plan.find(|sign: char| sign.is_ascii_alphabetic()) {
        Some(at) if at > 0 => l10n::decimal(&format!("{} {}", &plan[..at], &plan[at..])),
        Some(_) | None => plan.to_string(),
    }
}

fn label(key: &str, css: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(key)).with_css(css)
}

fn column(children: Vec<Dom>) -> Dom {
    Dom::create_div().with_css("display: flex; flex-direction: column;").with_children(DomVec::from(children))
}

/// The page, below the title of its dialog.
pub(crate) fn page(page: &PayPage, app: &RefAny, does: Does) -> Dom {
    let draw = Draw { page, app, does, busy: page.busy.then_some("azdrive-add-wait-step") };
    let mut lines = match (&page.step, &page.shop) {
        (Step::Asking, _) => vec![label("azdrive-paying-asks", "margin-top: 8px;")],
        (Step::Plans, None) => vec![draw.foot(vec![draw.again()])],
        (Step::Plans, Some(shop)) => draw.plans(shop),
        (Step::Ways(ways), _) => draw.ways(ways),
        (Step::Waiting(waiting), _) => draw.waiting(waiting),
        (Step::Coming, _) => vec![label("azdrive-paying-coming", "margin-top: 8px;")],
        (Step::Opening, _) => vec![label("azdrive-paying-opens", "margin-top: 8px;")],
    };
    if !page.note.is_empty() {
        lines.push(words(&t_text(&page.note), "margin-top: 8px;"));
    }
    if !page.error.is_empty() {
        lines.push(words(&t_text(&page.error), "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    column(lines).with_id(PAGE)
}

impl Draw<'_> {
    fn press(&self, event: PayEvent) -> RefAny {
        RefAny::new(Press { app: self.app.clone(), does: self.does, event })
    }

    fn button(&self, key: &str, kind: ButtonType, event: PayEvent, why_not: Option<&str>) -> Dom {
        let mut button = Button::with_type(l10n::label(key), kind).with_on_click(self.press(event), on_press as ButtonOnClickCallbackType);
        if let Some(why) = self.busy.or(why_not) {
            button = button.with_disabled(l10n::label(why));
        }
        button.dom().with_css("margin-left: 6px; margin-top: 4px;")
    }

    fn again(&self) -> Dom {
        self.button("azdrive-add-try-again", ButtonType::Default, PayEvent::Look, None)
    }

    /// The last row. In Add drive the page has a way back to the page before it.
    fn foot(&self, mut buttons: Vec<Dom>) -> Dom {
        if self.page.is_new || matches!(self.page.step, Step::Ways(_)) {
            buttons.insert(0, self.button("azdrive-add-back", ButtonType::Default, PayEvent::Back, None));
        }
        foot(buttons)
    }

    fn tile(&self, title: &str, detail: &str, event: PayEvent, is_chosen: bool) -> Dom {
        let chosen = if is_chosen { look::TILE_SELECTED } else { "" };
        Tile::create(AzString::from(title))
            .with_detail(AzString::from(detail))
            .with_selected(is_chosen)
            .with_on_click(self.press(event), on_press as TileOnClickCallbackType)
            .dom()
            .with_css(format!("flex-grow: 1; min-width: 180px; box-sizing: border-box; margin: 0px 8px 8px 0px; {chosen}"))
    }

    fn check(&self, name: &str, said: &str, is_on: bool, event: PayEvent, id: AzString) -> Dom {
        let check = CheckBox::create(is_on)
            .with_accessibility_name(AzString::from(name))
            .with_on_toggle(self.press(event), on_check as CheckBoxOnToggleCallbackType)
            .dom()
            .with_id(id);
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; margin-top: 8px;")
            .with_child(check)
            .with_child(words(said, "margin-left: 8px; flex-shrink: 1; min-width: 0px;"))
    }

    fn field(&self, name: &str, text: &str, typed: Typed) -> Dom {
        let field = RefAny::new(Field { app: self.app.clone(), does: self.does, typed });
        TextInput::create()
            .with_text(AzString::from(text))
            .with_accessibility_name(AzString::from(name))
            .with_on_text_input(field, on_typed as TextInputOnTextInputCallbackType)
            .dom()
            .with_css("flex-grow: 1; min-width: 160px;")
    }

    // ==== The plans ====

    fn plans(&self, shop: &Shop) -> Vec<Dom> {
        let page = self.page;
        let mut lines = Vec::new();
        if let Some(paid) = &shop.paid {
            let until = [
                ("when", Arg::from(utc_day(paid.until))),
                ("size", Arg::from(paid.plan.as_deref().map(size).unwrap_or_default())),
            ];
            lines.push(words(&t_args("azdrive-paying-until", &until), "font-weight: bold; margin-top: 8px;"));
        }
        for order in &shop.stuck {
            lines.push(words(&t_args("azdrive-paying-stuck", &[("order", Arg::from(order))]), "margin-top: 8px; user-select: text;"));
        }
        if let Some(ended) = &shop.ended {
            lines.push(words(&t_text(&says_end(ended)), "margin-top: 8px; user-select: text;"));
        }
        lines.extend(self.repeats(shop));
        lines.push(label("azdrive-paying-plan", HEADING));
        let tiles = page.plans().into_iter().map(|plan| {
            let price = page.list_price(plan).map(|(price, months)| {
                let key = if months.get() == 1 { "azdrive-pay-a-month" } else { "azdrive-pay-a-year" };
                t_args(key, &[("price", Arg::from(pay_words::show(&price)))])
            });
            let price = price.unwrap_or_else(|| t("azdrive-paying-not-sold-so"));
            self.tile(&size(plan), &price, PayEvent::Plan(plan.to_string()), plan == page.plan)
        });
        let tiles: Vec<Dom> = tiles.collect();
        lines.push(Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap;").with_children(DomVec::from(tiles)));
        if shop.on_sale.plan(&page.plan).is_some_and(|plan| plan.yearly_only) {
            lines.push(label("azdrive-add-sold-by-the-year", SMALL));
        } else {
            let yearly = t("azdrive-add-pay-yearly");
            lines.push(self.check(&yearly, &yearly, page.yearly, PayEvent::Yearly, YEARLY));
        }
        lines.push(label("azdrive-add-country-title", HEADING));
        lines.push(self.country());
        if let Some((days, from, left)) = page.days_left(now_secs()) {
            let args = [
                ("days", Arg::from(days)),
                ("from", Arg::from(size(from))),
                ("left", Arg::from(left)),
                ("size", Arg::from(size(&page.plan))),
            ];
            lines.push(words(&t_args("azdrive-paying-days", &args), "margin-top: 8px;"));
        }
        let first = page.country.is_none().then_some("azdrive-add-country-pick-first");
        let sold = page.list_price(&page.plan).is_none().then_some("azdrive-paying-not-sold-so");
        let mut buttons = Vec::new();
        if !page.error.is_empty() {
            buttons.push(self.again());
        }
        buttons.push(self.button("azdrive-storage-continue", ButtonType::Primary, PayEvent::Continue, first.or(sold)).with_id(CONTINUE));
        lines.push(self.foot(buttons));
        lines.push(label("azdrive-voucher-code", HEADING));
        lines.push(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center;")
                .with_child(self.field(&t("azdrive-voucher-code"), &page.voucher, Typed::Voucher).with_id(VOUCHER))
                .with_child(self.button("azdrive-voucher-redeem", ButtonType::Default, PayEvent::Redeem, None).with_id(REDEEM)),
        );
        lines.extend(self.months(shop));
        lines
    }

    fn country(&self) -> Dom {
        let listed = countries::search("");
        let at = self.page.country.and_then(|code| listed.iter().position(|other| *other == code));
        let names = std::iter::once(t("azdrive-paying-pick-country")).chain(listed.into_iter().map(countries::name));
        let names: Vec<AzString> = names.map(AzString::from).collect();
        DropDown::create(StringVec::from(names))
            .with_selected(at.map_or(0, |at| at + 1))
            .with_accessibility_name(l10n::label("azdrive-add-country-title"))
            .with_on_choice_change(self.press(PayEvent::Country(None)), on_country as DropDownOnChoiceChangeCallbackType)
            .dom()
            .with_id(COUNTRY)
    }

    /// The monthly payments, each with the button that ends it. After a bigger plan was paid, the months of the old order go on until somebody ends
    /// them, and each of them becomes a few days.
    fn repeats(&self, shop: &Shop) -> Vec<Dom> {
        let of_order = |(order, plan): &(String, String)| {
            let is_other = self.page.has_plan().is_some_and(|now| now != plan);
            let key = if is_other { "azdrive-paying-repeats-other" } else { "azdrive-paying-repeats" };
            let said = t_args(key, &[("size", Arg::from(size(plan)))]);
            Dom::create_div()
                .with_css(ROW)
                .with_child(words(&said, "flex-grow: 1; min-width: 180px;"))
                .with_child(self.button("azdrive-plan-cancel", ButtonType::Default, PayEvent::EndRepeats(order.clone()), None))
        };
        shop.repeats.iter().map(of_order).collect()
    }

    /// The months that the account got. Whoever wants money back gives their numbers to the operator: he cannot know which months of an order went to
    /// an account.
    fn months(&self, shop: &Shop) -> Vec<Dom> {
        if shop.months.is_empty() {
            return Vec::new();
        }
        let row = |month: &azcloud_kit::vault::GivenMonth| {
            let number = RefAny::new(Number(month.nonce.clone()));
            let copy = Button::with_type(l10n::label("azdrive-paying-copy"), ButtonType::Default)
                .with_on_click(number, on_copy as ButtonOnClickCallbackType)
                .dom();
            Dom::create_div()
                .with_css(ROW)
                .with_child(words(&format!("{}, {}", utc_day(month.at), size(&month.tier)), "flex-grow: 1; min-width: 180px;"))
                .with_child(copy)
        };
        let mut lines = vec![label("azdrive-paying-months", HEADING)];
        lines.extend(shop.months.iter().rev().map(row));
        lines
    }

    // ==== The ways to pay ====

    fn ways(&self, ways: &Ways) -> Vec<Dom> {
        let page = self.page;
        let pills = page.pills();
        if pills.is_empty() {
            return vec![label("azdrive-paying-no-way", "margin-top: 8px;"), self.foot(Vec::new())];
        }
        let choice = page.choice();
        let chosen = choice.as_ref().map(|choice| choice.method.method);
        let tiles = pills.iter().filter_map(|pill| {
            let of_pill = page.choice_of(pill)?;
            let via = pay_words::via(&of_pill.provider);
            let detail = match pay_words::pill_hint(&of_pill) {
                Some(hint) => format!("{hint}\n{via}"),
                None => via,
            };
            Some(self.tile(&pay_words::method(pill.method), &detail, PayEvent::Way(pill.method), chosen == Some(pill.method)))
        });
        let tiles: Vec<Dom> = tiles.collect();
        let mut lines = vec![
            label("azdrive-paying-how", HEADING),
            Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap;").with_children(DomVec::from(tiles)),
        ];
        if let Some(choice) = &choice {
            lines.extend(pay_words::pill_note(choice).iter().map(|said| words(said, SMALL)));
            for field in choice.method.identity.app_fields() {
                let name = pay_words::payer_label(*field);
                lines.push(words(&name, HEADING));
                lines.push(self.field(&name, ways.payer.get(*field), Typed::Payer(*field)));
            }
        }
        if let Some(quote) = page.price() {
            // The tax that the site names belongs to its own price, so it stands only beside the same amount.
            let of_offer = ways.offer.price.as_ref().filter(|price| price.amount == quote.price);
            let price = of_offer.map_or_else(|| pay_words::show(&quote.price), pay_words::price);
            let said = [("size", Arg::from(size(&quote.tier))), ("price", Arg::from(price)), ("months", Arg::from(quote.months))];
            lines.push(words(&t_args("azdrive-paying-price", &said), "font-weight: bold; margin-top: 12px;").with_id(PRICE));
        }
        if choice.as_ref().is_some_and(|choice| choice.method.recurring) {
            lines.push(label("azdrive-paying-monthly", "margin-top: 4px;"));
        }
        if let Some(shop) = &page.shop {
            let at = [("host", Arg::from(&shop.site))];
            lines.push(words(&t_args("azdrive-paying-at", &at), "margin-top: 4px;").with_id(SITE));
        }
        let consent = ways.offer.legal.consent(&l10n::locale()).map_or_else(|| t("azdrive-paying-consent"), str::to_string);
        lines.push(self.check(&t("azdrive-add-consent-name"), &consent, ways.consent, PayEvent::Consent, CONSENT));
        // A field that is typed does not draw the page anew, so the button cannot say that one is empty. The press does.
        let why_not = page.why_no_order().filter(|why| *why != "azdrive-paying-details-first");
        let order = self.button("azdrive-paying-order", ButtonType::Primary, PayEvent::Order, why_not).with_id(ORDER);
        lines.push(self.foot(vec![order]));
        lines
    }

    // ==== The wait ====

    fn waiting(&self, waiting: &Waiting) -> Vec<Dom> {
        let what = [("size", Arg::from(size(&waiting.plan))), ("price", Arg::from(pay_words::show(&waiting.costs)))];
        let mut buttons = vec![self.button("azdrive-paying-give-up", ButtonType::Default, PayEvent::GiveUp, None).with_id(GIVE_UP)];
        let how = if waiting.choice.is_some() {
            buttons.push(self.button("azdrive-add-open-again", ButtonType::Default, PayEvent::OpenAgain, None).with_id(OPEN_AGAIN));
            "azdrive-paying-waits"
        } else {
            "azdrive-paying-earlier"
        };
        vec![
            words(&t_args("azdrive-paying-what", &what), "font-weight: bold; margin-top: 8px;"),
            label(how, "margin-top: 8px;"),
            words(&t_args("azdrive-paying-number", &[("order", Arg::from(&waiting.order))]), "font-size: 12px; opacity: 0.75; user-select: text;"),
            self.foot(buttons),
        ]
    }
}

/// The dialog's title and content.
pub(crate) fn dialog_parts(d: &Dialog, app: &RefAny) -> (String, Dom) {
    let body = Dom::create_div().with_css(look::dialog_column()).with_child(page(&d.page, app, in_dialog));
    (t("azdrive-paying-title"), body)
}

fn in_dialog(app: &mut RefAny, info: &mut CallbackInfo, event: PayEvent) -> Update {
    everywhere(with_state(app, info, |info, app, s| crate::pay_page::press(info, app, s, event)))
}

// ==== What the person does ====

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, does, event)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does, p.event.clone())) else {
        return Update::DoNothing;
    };
    does(&mut app, &mut info, event)
}

extern "C" fn on_check(data: RefAny, info: CallbackInfo, _state: CheckBoxState) -> Update {
    on_press(data, info)
}

/// The first line of the list says that no country is chosen.
extern "C" fn on_country(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, does)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does)) else {
        return Update::DoNothing;
    };
    let code = index.checked_sub(1).and_then(|at| countries::search("").get(at).copied());
    does(&mut app, &mut info, PayEvent::Country(code))
}

/// The number is no secret: with it the operator finds a month that was used already.
extern "C" fn on_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(number) = data.downcast_ref::<Number>() {
        copy_text(&mut info, &number.0);
    }
    Update::DoNothing
}

extern "C" fn on_typed(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some((mut app, does, typed)) = data.downcast_ref::<Field>().map(|f| (f.app.clone(), f.does, f.typed)) {
        let text = state.get_text().as_str().to_string();
        let event = match typed {
            Typed::Voucher => PayEvent::Voucher(text),
            Typed::Payer(field) => PayEvent::Payer(field, text),
        };
        // The field shows what was typed by itself, so the page is not drawn again for it.
        let _drawn = does(&mut app, &mut info, event);
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}
