//! "What describes you best?": the one question of a new account, on the Overview until it is answered, and the same choice in the settings.
//! The answer is in the workspace of the account (`azworkspace_core::who`); what follows from it is in `ws_nav`, `ws_shown` and `ws_guide`.

use azul::{
    callbacks::DropDownOnChoiceChangeCallbackType,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::DropDown,
};
use azul_appkit::{l10n::t, pieces};
use azworkspace_core::who::Who;

use crate::{
    ws::Ws,
    ws_actions::{self, Act},
    ws_guide::Step,
    ws_look::{choice, frame_page},
};

/// The icon of an answer.
const fn icon(who: Who) -> &'static str {
    match who {
        Who::NotSaid => "help",
        Who::Business => "storefront",
        Who::Team => "groups",
        Who::Builder => "code",
        Who::Experienced => "tune",
    }
}

/// The key of the words of an answer.
const fn words(who: Who) -> &'static str {
    match who {
        Who::NotSaid => "azworkspace-you-title",
        Who::Business => "azworkspace-you-business",
        Who::Team => "azworkspace-you-team",
        Who::Builder => "azworkspace-you-builder",
        Who::Experienced => "azworkspace-you-experienced",
    }
}

/// The question, in the place of the Overview. Whoever was invited has the way in below it.
pub(crate) fn question(app: &RefAny) -> Dom {
    let answers = Who::ANSWERS.iter().map(|who| choice(app, icon(*who), &t(words(*who)), &format!("workspace-who-{}", who.name()), Act::IAm(*who)));
    let mut rows: Vec<Dom> = answers.collect();
    rows.push(pieces::block("height: 12px; flex-shrink: 0;", pieces::text("")));
    rows.push(choice(app, Step::Join.icon(), &t(Step::Join.title()), "workspace-start-join", Act::Start(Step::Join)));
    let title = pieces::block("font-size: 22px; font-weight: bold;", pieces::text(t("azworkspace-you-title"))).with_id("workspace-who-title");
    frame_page("workspace-page-who", vec![title, pieces::column("gap: 10px; width: 100%; max-width: 560px;", rows).with_id("workspace-who")])
}

/// The choice in the settings.
pub(crate) fn setting(ws: &Ws, app: &RefAny) -> Dom {
    let now = ws.workspace.who;
    // the question that is still open stands first, until there is an answer
    let choices: Vec<Who> = now.is_open().then_some(Who::NotSaid).into_iter().chain(Who::ANSWERS).collect();
    let names: Vec<AzString> = choices.iter().map(|who| AzString::from(t(words(*who)))).collect();
    let at = choices.iter().position(|who| *who == now).unwrap_or(0);
    DropDown::create(StringVec::from(names))
        .with_selected(at)
        .with_accessibility_name(AzString::from(t("azworkspace-you-title")))
        .with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), choices }), on_choice as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id("workspace-who-setting")
}

struct ChoiceRef {
    app: RefAny,
    choices: Vec<Who>,
}

extern "C" fn on_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, who)) = data.downcast_ref::<ChoiceRef>().and_then(|list| list.choices.get(index).map(|who| (list.app.clone(), *who))) else {
        return Update::DoNothing;
    };
    match who {
        Who::NotSaid => Update::DoNothing,
        Who::Business | Who::Team | Who::Builder | Who::Experienced => ws_actions::run(&mut app, &mut info, Act::IAm(who)),
    }
}

#[cfg(test)]
#[path = "ws_who_test.rs"]
mod ws_who_test;
