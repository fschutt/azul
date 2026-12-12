//! A new issue or a new pull request, written on the list's page and created through the provider's
//! writes. The form replaces the list while it is open; Create sends it, Cancel drops it. What a
//! person typed stays in the form when the host refuses (the reason is on the form), and a created
//! item opens on its own page.
//!
//! The button of the list opens this form only for a sign-in whose host allows the write
//! ([`crate::write_ui::Offers`]); otherwise it opens the host's website as before.

use azul::{
    callbacks::TextAreaOnTextInputCallbackType,
    prelude::*,
    str::String as AzString,
    vec::DomVec,
    widgets::{Button, ButtonType, TextArea},
};
use azul_appkit::{l10n::t, pieces};
use azul_forge::{
    error::ForgeError,
    model::ItemKind,
    provider::Provider,
    write::{NewChange, NewIssue},
};

use crate::{
    action::{on_click, Action, Bound, Field},
    code::card_css,
    errors::error_text,
    page::{load_page, PageRequest, PageView},
    strip::{strip_dom, Source},
    write_ui::on_comment,
};

/// What is typed into the form.
#[derive(Debug, Clone, PartialEq)]
pub struct Composer {
    pub kind: ItemKind,
    pub title: String,
    pub body: String,
    /// The branch with the work (pull requests).
    pub head: String,
    /// The branch it goes into (pull requests); starts as the default branch.
    pub base: String,
    pub draft: bool,
    /// The request is on its way: Create does nothing until the answer is back.
    pub busy: bool,
    /// Why the host refused.
    pub error: Option<ForgeError>,
}

impl Composer {
    /// An empty form for `kind`; `base` is the default branch.
    #[must_use]
    pub fn new(kind: ItemKind, base: &str) -> Composer {
        Composer {
            kind,
            title: String::new(),
            body: String::new(),
            head: String::new(),
            base: base.to_string(),
            draft: false,
            busy: false,
            error: None,
        }
    }

    /// Whether Create can send it: a title, and for a pull request both branches.
    #[must_use]
    pub fn ready(&self) -> bool {
        !self.title.trim().is_empty()
            && (self.kind == ItemKind::Issue || (!self.head.trim().is_empty() && !self.base.trim().is_empty()))
    }

    /// Keeps the text typed into `field`. Any other field is not the form's: `false`.
    pub fn set(&mut self, field: Field, text: &str) -> bool {
        match field {
            Field::NewTitle => self.title = text.to_string(),
            Field::NewBody => self.body = text.to_string(),
            Field::NewHead => self.head = text.trim().to_string(),
            Field::NewBase => self.base = text.trim().to_string(),
            _ => return false,
        }
        true
    }
}

/// What to create and where the new item's page is read from afterwards.
#[derive(Debug, Clone)]
pub struct CreateRequest {
    /// The page request of the new item; its number and kind are filled in once it exists.
    pub page: PageRequest,
    pub form: Composer,
}

/// A created item and its page.
#[derive(Debug, Clone)]
pub struct Created {
    pub kind: ItemKind,
    pub number: u64,
    pub page: PageView,
}

/// Creates the item through the provider's writes, then reads its page. Blocking: a worker thread
/// calls it.
///
/// # Errors
///
/// [`ForgeError::Limit`] when the connection has no writes or the text cannot be sent as it is
/// (an empty or long title, a branch name that cannot be right); the host's error otherwise.
pub fn create_then_load(provider: &mut dyn Provider, request: &CreateRequest) -> Result<Created, ForgeError> {
    let repo = &request.page.repo;
    let form = &request.form;
    let item = {
        let Some(writer) = provider.writer() else {
            return Err(ForgeError::Limit(String::from("this connection cannot change anything")));
        };
        match form.kind {
            ItemKind::Issue => writer.create_issue(
                repo,
                &NewIssue {
                    title: form.title.trim().to_string(),
                    body: form.body.clone(),
                    labels: Vec::new(),
                    assignees: Vec::new(),
                    milestone: None,
                },
            )?,
            ItemKind::Change => writer.create_change(
                repo,
                &NewChange {
                    title: form.title.trim().to_string(),
                    body: form.body.clone(),
                    head: form.head.clone(),
                    base: form.base.clone(),
                    draft: form.draft,
                },
            )?,
        }
    };
    let mut page_request = request.page.clone();
    page_request.kind = item.kind;
    page_request.number = item.number;
    let page = load_page(provider, &page_request);
    Ok(Created {
        kind: item.kind,
        number: item.number,
        page,
    })
}

fn button(label_key: &str, kind: ButtonType, action: Action, bound: &Bound) -> Dom {
    Button::with_type(AzString::from(t(label_key)), kind)
        .with_on_click(bound.data_for(action), on_click)
        .dom()
        .with_css("margin-right: 8px;")
}

fn labelled(label_key: &str, field: Dom) -> Dom {
    pieces::column(
        "margin-bottom: 10px;",
        vec![
            pieces::text(t(label_key)).with_css("color: system:secondary-text; font-size: 12px; margin-bottom: 4px;"),
            field,
        ],
    )
}

/// The form: the source strip, a title, the text, for a pull request the two branches and the draft
/// switch, then Create and Cancel. The reason of a refusal is under the fields.
#[must_use]
pub fn compose_dom(form: &Composer, source: &Source, now_ms: i64, bound: &Bound) -> Dom {
    let change = form.kind == ItemKind::Change;
    let heading_key = if change { "azforge-compose-heading-change" } else { "azforge-compose-heading-issue" };
    let mut rows: Vec<Dom> = vec![
        pieces::text(t(heading_key)).with_css("font-size: 16px; font-weight: bold; margin-bottom: 10px;"),
        labelled(
            "azforge-compose-title",
            bound.text_input_with(Field::NewTitle, false, &t("azforge-compose-title-hint"), &form.title),
        ),
    ];
    if change {
        rows.push(labelled(
            "azforge-compose-head",
            bound.text_input_with(Field::NewHead, false, &t("azforge-compose-head-hint"), &form.head),
        ));
        rows.push(labelled(
            "azforge-compose-base",
            bound.text_input_with(Field::NewBase, false, &t("azforge-compose-base-hint"), &form.base),
        ));
    }
    rows.push(labelled(
        "azforge-compose-body",
        TextArea::create()
            .with_text(form.body.as_str())
            .with_placeholder(AzString::from(t("azforge-compose-body-hint")))
            .with_on_text_input(bound.typing_data(Field::NewBody), on_comment as TextAreaOnTextInputCallbackType)
            .dom()
            .with_css("min-height: 140px;"),
    ));
    if let Some(error) = &form.error {
        rows.push(
            pieces::text(error_text(error)).with_css("color: #a4262c; margin-bottom: 10px; display: block;"),
        );
    }
    let mut buttons: Vec<Dom> = Vec::new();
    if form.busy {
        buttons.push(
            pieces::text(t("azforge-compose-busy")).with_css("color: system:secondary-text; margin-right: 12px;"),
        );
    } else if form.ready() {
        let create_key = if change { "azforge-compose-create-change" } else { "azforge-compose-create-issue" };
        buttons.push(button(create_key, ButtonType::Primary, Action::SubmitCompose, bound));
    }
    if change && !form.busy {
        let draft_key = if form.draft { "azforge-compose-draft-on" } else { "azforge-compose-draft-off" };
        buttons.push(button(draft_key, ButtonType::Default, Action::ToggleComposeDraft, bound));
    }
    if !form.busy {
        buttons.push(button("azforge-compose-cancel", ButtonType::Default, Action::CancelCompose, bound));
    }
    rows.push(pieces::flex_row("align-items: center; flex-wrap: wrap;", buttons));
    pieces::column(
        "padding: 10px 16px;",
        vec![
            strip_dom(source, now_ms),
            Dom::create_div()
                .with_css(format!("{} padding: 14px 16px; margin: 12px 0px;", card_css()))
                .with_children(DomVec::from_vec(rows)),
        ],
    )
}

#[cfg(test)]
#[path = "compose_test.rs"]
mod compose_test;
