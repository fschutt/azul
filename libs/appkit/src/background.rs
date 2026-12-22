//! "In the background": the setting of an app that looks for news while it is not on the screen (feature `azul`), over
//! `CallbackInfo::start_service`. Off until the person switches it on: checks now and then, or the app runs on.
//!
//! ```rust,ignore
//! background::offer(&kit, info);                  // once, when the window was created
//! rows.extend(background::rows(&kit_ref));         // on the app's settings page
//! ```
//!
//! On a desktop, and on a phone that gives an app no time in the background, there is no row. The app looks for news in its
//! lifecycle handler (`LifecycleEvent::CheckNow`).

use azul::{
    app::{ServiceConfig, ServiceSupport},
    callbacks::SegmentedOnChangeCallbackType,
    prelude::*,
    widgets::{Segmented, SegmentedState},
};

use crate::{
    l10n::{t, t_args, Arg},
    pieces::strs,
    ui::{note, row, set_value, Kit},
};

/// The key of the setting.
const KEY: &str = "background";
/// Minutes between two checks: what Android plans for every app while the phone lies still.
const CHECK_MINUTES: u32 = 15;

/// What an app does while it is not on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InBackground {
    /// Nothing.
    #[default]
    Off,
    /// It looks for news every quarter of an hour.
    Checks,
    /// It runs on with its connections; Android shows a quiet notification.
    Always,
}

impl InBackground {
    /// The value in the settings; anything else is `Off`.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        [Self::Checks, Self::Always].into_iter().find(|choice| value == Some(choice.value())).unwrap_or_default()
    }

    /// How the settings keep it.
    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Checks => "checks",
            Self::Always => "always",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Off => "kit-background-off",
            Self::Checks => "kit-background-checks",
            Self::Always => "kit-background-always",
        }
    }

    /// What `CallbackInfo::start_service` is asked for, `app` being the name on the notification.
    fn config(self, app: &str) -> Option<ServiceConfig> {
        let config = match self {
            Self::Off => return None,
            Self::Checks => ServiceConfig::periodic(CHECK_MINUTES),
            Self::Always => ServiceConfig::keepalive(app, t("kit-background-connected"), t("kit-background-stop")),
        };
        Some(config.with_ended(t_args("kit-background-ended", &[("app", Arg::from(app))])))
    }
}

/// What a system can do, as the choices of the row; none, no row.
#[must_use]
pub const fn choices(support: ServiceSupport) -> &'static [InBackground] {
    match support {
        ServiceSupport::Full => &[InBackground::Off, InBackground::Checks, InBackground::Always],
        ServiceSupport::PeriodicOnly => &[InBackground::Off, InBackground::Checks],
        ServiceSupport::NotNeeded | ServiceSupport::Unavailable => &[],
    }
}

/// The app looks for news in the background when the person wants it: the setting has its row, and what it says begins now.
pub fn offer(kit_ref: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.background = info.get_service_support();
    };
    follow(kit_ref, info);
}

/// The system does what the setting says now.
pub(crate) fn follow(kit_ref: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit_ref.clone();
    let Some(wanted) = kit
        .downcast_ref::<Kit>()
        .filter(|k| !choices(k.background).is_empty())
        .map(|k| InBackground::parse(k.settings.get(KEY)).config(k.spec.name))
    else {
        return;
    };
    match wanted {
        Some(config) => {
            info.start_service(config);
        }
        None => info.stop_service(),
    }
}

/// What the person chose, as far as this system does it.
#[must_use]
pub fn chosen(kit_ref: &RefAny) -> InBackground {
    let mut kit = kit_ref.clone();
    let Some((support, wanted)) = kit.downcast_ref::<Kit>().map(|k| (k.background, InBackground::parse(k.settings.get(KEY)))) else {
        return InBackground::Off;
    };
    if choices(support).contains(&wanted) {
        wanted
    } else {
        InBackground::Off
    }
}

/// Whether the system puts the app to sleep while it is not on the screen, but for the moments of a check: nothing is waited for then.
#[must_use]
pub fn sleeps(kit_ref: &RefAny) -> bool {
    let mut kit = kit_ref.clone();
    let offered = kit.downcast_ref::<Kit>().is_some_and(|k| !choices(k.background).is_empty());
    offered && chosen(kit_ref) != InBackground::Always
}

/// The row of the setting and, while it is on, how long it lasts. Nothing where the system has no choice.
#[must_use]
pub fn rows(kit_ref: &RefAny) -> Vec<Dom> {
    let mut kit = kit_ref.clone();
    let Some((choices, app)) = kit.downcast_ref::<Kit>().map(|k| (choices(k.background), k.spec.name)) else {
        return Vec::new();
    };
    if choices.is_empty() {
        return Vec::new();
    }
    let chosen = chosen(kit_ref);
    let labels: Vec<&str> = choices.iter().map(|choice| choice.label()).collect();
    let mut rows = vec![row(
        "kit-background",
        Segmented::create(strs(&labels))
            .with_selected_index(choices.iter().position(|choice| *choice == chosen).unwrap_or(0))
            .with_on_change(kit_ref.clone(), on_change as SegmentedOnChangeCallbackType)
            .dom()
            .with_id("appkit-background"),
    )];
    if chosen != InBackground::Off {
        rows.push(note(&t_args("kit-background-until", &[("app", Arg::from(app))])));
    }
    rows
}

extern "C" fn on_change(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(choice) = data
        .downcast_ref::<Kit>()
        .and_then(|k| choices(k.background).get(state.selected_index).copied())
    else {
        return Update::DoNothing;
    };
    set_value(&data, &mut info, KEY, choice.value());
    if choice != InBackground::Off {
        // the system shows its question only while the app is on the screen
        info.request_notification_permission();
    }
    follow(&data, &mut info);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "background_test.rs"]
mod background_test;
