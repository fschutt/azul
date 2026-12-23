//! The install of the Azlin apps, a flow in the frame of the workspace: the Overview's card starts it on a computer
//! with no Azlin app (a phone installs none). Welcome; when the system has a package manager (brew, apt, dnf,
//! pacman, flatpak, winget) the apps are installed through it (the manager shows the command, runs it and shows its
//! output) unless the user picks Azlin's own way on its page. Azlin's own way (the only one without a package
//! manager): the install folder with the space needed and free; the apps (in
//! groups); the channel (stable or beta), auto-update and the update source; the summary; the install itself on a
//! `Thread` (fetch, verify, put in place, shortcuts) with its log; the end, whose Finish opens Updates.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    dom::ClipboardContent,
    file::FilePath,
    option::OptionString,
    prelude::*,
    str::String as AzString,
    vec::{StringPairVec, StringVec, StyledTextRunVec, WizardComponentVec, WizardOptionVec},
    widgets::{
        Button, ButtonType, RadioGroup, RadioGroupState, WizardComponent, WizardComponentsPage,
        WizardDestinationPage, WizardOption, WizardOptionsPage, WizardPageEvent, WizardPageEventKind,
        WizardProgressPage, WizardSummaryPage,
    },
};
use azul_appkit::{
    azlin_config::Channel,
    l10n::{t, t_args, Arg},
    pieces,
};

use crate::{
    jobs::{self, Job},
    model::{self, component_rows, needed_bytes, AppEntry, ComponentRow, PackageManager, Step},
    ws_look::{controls, frame_page, heading, muted, plain},
    Manager,
};

/// The option rows of the channel page, in order: Stable is row 0, then these.
const OPTION_BETA: usize = 1;
const OPTION_AUTOUPDATE: usize = 2;

/// The wizard's state.
pub(crate) struct Wizard {
    /// The steps of this run (the package manager's page only when one is found).
    pub(crate) steps: Vec<Step>,
    pub(crate) step: Step,
    /// The package manager on the PATH, for its page.
    pub(crate) package_manager: Option<PackageManager>,
    /// The apps are installed through the package manager (its page's choice; the default
    /// when there is one): no install folder, channel or update source then.
    pub(crate) through_manager: bool,
    /// The install folder as typed or browsed.
    pub(crate) path: String,
    /// The free bytes on the folder's drive, when known.
    pub(crate) available: Option<u64>,
    /// The component list with its ticks (the page keeps the tree's rule).
    pub(crate) components: WizardComponentsPage,
    /// The rows behind the page's components, in the same order: which app a tick installs.
    pub(crate) rows: Vec<ComponentRow>,
    /// The channel radio pair and the auto-update box.
    pub(crate) options: WizardOptionsPage,
    pub(crate) progress: InstallProgress,
    /// The progress page's log is open.
    pub(crate) show_log: bool,
    /// The package manager's command was copied (the page says so).
    pub(crate) copied: bool,
}

/// How far the install is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InstallProgress {
    /// The apps to install.
    pub(crate) total: usize,
    /// The apps done, installed or not.
    pub(crate) done: usize,
    pub(crate) failed: usize,
    /// The app being installed now (its name).
    pub(crate) current: String,
    /// What happened, oldest first.
    pub(crate) log: Vec<String>,
    /// Every app is done.
    pub(crate) finished: bool,
}

impl InstallProgress {
    /// How far along, 0 to 100.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn percent(&self) -> f32 {
        if self.total == 0 {
            return if self.finished { 100.0 } else { 0.0 };
        }
        (self.done as f32 * 100.0 / self.total as f32).min(100.0)
    }
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

impl Wizard {
    /// A first run whose install folder is `path`, with `package_manager` on the PATH.
    pub(crate) fn new(path: String, package_manager: Option<PackageManager>) -> Wizard {
        let rows = component_rows();
        // Through the manager only where Setup may run it: one that asks for root is shown, not
        // run (X-DELTA-AZDRIVE-KEYS-36).
        let through_manager = package_manager.is_some_and(|pm| !pm.runs_as_root());
        Wizard {
            steps: model::steps(package_manager, through_manager),
            step: Step::Welcome,
            package_manager,
            through_manager,
            available: None,
            components: components_page(&rows),
            rows,
            options: options_page(Channel::Stable, true),
            progress: InstallProgress::default(),
            show_log: false,
            copied: false,
            path,
        }
    }

    /// Whether a package manager of this computer can bring the apps: one that this program may run.
    pub(crate) fn has_manager(&self) -> bool {
        self.package_manager.is_some_and(|pm| !pm.runs_as_root())
    }

    /// The apps the ticks pick.
    pub(crate) fn selected(&self) -> Vec<&'static AppEntry> {
        self.components
            .components
            .as_ref()
            .iter()
            .zip(&self.rows)
            .filter(|(c, _)| c.checked)
            .filter_map(|(_, row)| row.entry)
            .collect()
    }

    /// The channel the radio pair says.
    pub(crate) fn channel(&self) -> Channel {
        let beta = self
            .options
            .options
            .as_ref()
            .get(OPTION_BETA)
            .is_some_and(|o| o.checked);
        if beta {
            Channel::Beta
        } else {
            Channel::Stable
        }
    }

    /// Whether auto-update is ticked.
    pub(crate) fn autoupdate(&self) -> bool {
        self.options
            .options
            .as_ref()
            .get(OPTION_AUTOUPDATE)
            .is_some_and(|o| o.checked)
    }

    fn announce(&self) {
        println!("{}", model::step_line(&self.steps, self.step));
    }

    /// The package manager the apps are installed through now (`None`: Azlin's own way).
    pub(crate) fn installing_through(&self) -> Option<PackageManager> {
        self.package_manager.filter(|_| self.through_manager)
    }

    /// The choice on the package manager's page: the steps follow it.
    pub(crate) fn choose_manager(&mut self, through: bool) {
        self.through_manager = through && self.package_manager.is_some_and(|pm| !pm.runs_as_root());
        self.steps = model::steps(self.package_manager, self.through_manager);
        println!("AZWORKSPACE_THROUGH {}", self.installing_through().map_or("azlin", PackageManager::name));
    }
}

fn components_page(rows: &[ComponentRow]) -> WizardComponentsPage {
    let components: Vec<WizardComponent> = rows
        .iter()
        .map(|row| {
            let label = if row.entry.is_some_and(|e| !e.is_runtime()) {
                row.label.to_string()
            } else {
                t(row.label)
            };
            let mut c = WizardComponent::create(s(&label), row.bytes)
                .with_depth(row.depth)
                .with_checked(true)
                .with_required(row.required);
            if !row.description_key.is_empty() {
                c = c.with_description(s(&t(row.description_key)));
            }
            c
        })
        .collect();
    WizardComponentsPage::create(WizardComponentVec::from_vec(components))
        .with_total_label(s(&t("azworkspace-space-required")))
}

fn options_page(channel: Channel, autoupdate: bool) -> WizardOptionsPage {
    WizardOptionsPage::create(WizardOptionVec::from_vec(vec![
        WizardOption::create(s(&t("azworkspace-channel-stable")), channel == Channel::Stable)
            .with_group(1)
            .with_description(s(&t("azworkspace-channel-stable-help"))),
        WizardOption::create(s(&t("azworkspace-channel-beta")), channel == Channel::Beta)
            .with_group(1)
            .with_description(s(&t("azworkspace-channel-beta-help"))),
        WizardOption::create(s(&t("azworkspace-autoupdate")), autoupdate)
            .with_description(s(&t("azworkspace-autoupdate-help"))),
    ]))
}

/// The free bytes on the drive the folder would be created on.
pub(crate) fn free_space(path: &str) -> Option<u64> {
    FilePath::create(s(path))
        .disk_space_for_new()
        .into_option()
        .map(|d| d.free)
}

/// The package manager's page: the choice between it (the default) and Azlin's own way, and
/// the command it runs for the ticked apps, with Copy.
fn package_manager_page(w: &Wizard, pm: PackageManager, app: &RefAny) -> Dom {
    let command = pm.install_command(&w.selected());
    let paragraph = |text: String| pieces::block("margin-bottom: 10px;", pieces::text(text));
    let choice = RadioGroup::create(StringVec::from_vec(vec![
        s(&t_args("azworkspace-pm-choose-manager", &[("manager", Arg::from(pm.name()))])),
        s(&t("azworkspace-pm-choose-azlin")),
    ]))
    .with_selected_index(usize::from(!w.through_manager))
    .with_accessibility_name(s(&t("azworkspace-step-package-manager")))
    .with_on_change(app.clone(), on_choose_manager)
    .dom()
    .with_id(s("workspace-pm-choice"));
    // A manager that asks for administrator rights is not offered as a way: Setup shows its command
    // and the user runs it (X-DELTA-AZDRIVE-KEYS-36).
    let (found, choice) = if pm.runs_as_root() {
        (
            paragraph(t_args(
                "azworkspace-pm-root",
                &[("manager", Arg::from(pm.name()))],
            )),
            Dom::create_div(),
        )
    } else {
        (
            paragraph(t_args(
                "azworkspace-pm-found",
                &[("manager", Arg::from(pm.name()))],
            )),
            pieces::block("margin-bottom: 12px;", choice),
        )
    };
    let mut children = vec![
        found,
        choice,
        paragraph(t_args(
            if w.through_manager {
                "azworkspace-pm-runs"
            } else {
                "azworkspace-pm-how"
            },
            &[("manager", Arg::from(pm.name()))],
        )),
        pieces::block(
            "font-family: monospace; padding: 8px; margin-bottom: 8px; border: 1px solid #c8c8c8; \
             background: rgba(127, 127, 127, 0.08); user-select: text;",
            pieces::text(command.as_str()),
        )
        .with_id(s("workspace-pm-command")),
        pieces::flex_row(
            "gap: 8px; margin-bottom: 14px;",
            vec![Button::create(s(&t("azworkspace-copy")))
                .with_icon(s("content_copy"))
                .with_on_click(app.clone(), on_copy_command)
                .dom()
                .with_id(s("workspace-pm-copy"))],
        ),
    ];
    if w.copied {
        children.push(paragraph(t("azworkspace-copied")));
    }
    pieces::column("padding: 4px 0px;", children)
}

/// The choice on the package manager's page: through it (0) or Azlin's own way (1).
extern "C" fn on_choose_manager(mut data: RefAny, _info: CallbackInfo, state: RadioGroupState) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.wizard.choose_manager(state.selected_index == 0);
    Update::RefreshDom
}

/// The summary before an install through the package manager: who installs, which apps, and
/// the command it runs.
fn manager_summary(w: &Wizard, pm: PackageManager) -> Dom {
    let names: Vec<&str> = w
        .selected()
        .iter()
        .filter(|e| !e.is_runtime())
        .map(|e| e.name)
        .collect();
    WizardSummaryPage::create(StringPairVec::from_vec(Vec::new()))
        .with_row(s(&t("azworkspace-ready-apps")), s(&names.join(", ")))
        .with_row(s(&t("azworkspace-ready-command")), s(&pm.install_command(&w.selected())))
        .dom()
}

/// The welcome page's words: what the install does and how the apps are checked (said only as far as it is true of
/// this build).
fn welcome_lines(m: &Manager) -> [String; 2] {
    [t("azworkspace-welcome-text"), t(model::Proof::of(m.keys, &m.updates).welcome_key())]
}

#[cfg(test)]
fn welcome_text(m: &Manager) -> String {
    welcome_lines(m).join("\n\n")
}

/// The current page and the reason Next is held on it (empty: it may go).
fn page(m: &Manager, app: &RefAny) -> (Dom, String) {
    let w = &m.wizard;
    match w.step {
        // What Setup does, then the storage question (skippable: both fields may stay empty).
        Step::Welcome => (
            pieces::column(
                "gap: 8px; min-width: 0px;",
                {
                    let [what, proof] = welcome_lines(m);
                    vec![plain(&what), muted(&proof), crate::storage::section(m, app)]
                },
            ),
            String::new(),
        ),
        Step::PackageManager => match w.package_manager {
            Some(pm) => (package_manager_page(w, pm, app), String::new()),
            None => (Dom::create_div(), String::new()),
        },
        Step::Destination => {
            let mut p =
                WizardDestinationPage::create(s(&w.path), needed_bytes(&w.selected()))
                    .with_labels(
                        s(&t("azworkspace-destination-field")),
                        s(&t("azworkspace-browse")),
                        s(&t("azworkspace-destination-dialog")),
                        s(&t("azworkspace-space-required")),
                        s(&t("azworkspace-space-available")),
                    )
                    .with_reasons(
                        s(&t("azworkspace-destination-empty")),
                        s(&t("azworkspace-destination-short")),
                    )
                    .with_on_event(app.clone(), on_page);
            if let Some(free) = w.available {
                p = p.with_available(free);
            }
            let reason = p.blocked_reason().as_str().to_string();
            (p.dom(), reason)
        }
        Step::Components => {
            let p = w.components.clone().with_on_event(app.clone(), on_page);
            let reason = p.blocked_reason().as_str().to_string();
            (p.dom(), reason)
        }
        // The channel and auto-update, then where the apps come from.
        Step::Channel => (
            pieces::column(
                "flex-grow: 1; min-height: 0px;",
                vec![
                    w.options.clone().with_on_event(app.clone(), on_page).dom(),
                    pieces::block(
                        "padding: 0px 24px 12px 24px;",
                        crate::settings::source_section(m, app),
                    ),
                ],
            ),
            String::new(),
        ),
        Step::Ready if w.installing_through().is_some() => {
            let pm = w.installing_through().unwrap_or(PackageManager::Homebrew);
            let reason = if w.selected().iter().any(|e| !e.is_runtime()) {
                String::new()
            } else {
                t("azworkspace-ready-no-apps")
            };
            (manager_summary(w, pm), reason)
        }
        Step::Ready => {
            let names: Vec<&str> = w
                .selected()
                .iter()
                .filter(|e| !e.is_runtime())
                .map(|e| e.name)
                .collect();
            let channel = match w.channel() {
                Channel::Stable => t("azworkspace-channel-stable"),
                Channel::Beta => t("azworkspace-channel-beta"),
            };
            let autoupdate = t(if w.autoupdate() {
                "azworkspace-yes"
            } else {
                "azworkspace-no"
            });
            let source = m
                .updates
                .manifest_url
                .clone()
                .filter(|_| model::has_source(&m.updates))
                .unwrap_or_else(|| t("azworkspace-source-unset"));
            let p = WizardSummaryPage::create(StringPairVec::from_vec(Vec::new()))
                .with_row(s(&t("azworkspace-ready-folder")), s(&w.path))
                .with_row(s(&t("azworkspace-ready-apps")), s(&names.join(", ")))
                .with_row(s(&t("azworkspace-ready-channel")), s(&channel))
                .with_row(s(&t("azworkspace-autoupdate")), s(&autoupdate))
                .with_row(s(&t("azworkspace-settings-source")), s(&source));
            // Nothing can be fetched by a build that cannot prove an update, nor without a
            // source: Install waits and says why.
            let reason = model::fetch_blocker(m.keys, &m.updates)
                .map(t)
                .unwrap_or_default();
            (p.dom(), reason)
        }
        Step::Installing => {
            let progress = &w.progress;
            let status = if progress.finished {
                t_args(
                    "azworkspace-installed-status",
                    &[
                        ("count", Arg::from(progress.done - progress.failed)),
                        ("failed", Arg::from(progress.failed)),
                    ],
                )
            } else {
                t("azworkspace-installing-status")
            };
            let p = WizardProgressPage::create(progress.percent())
                .with_status(s(&status))
                .with_current_item(s(&progress.current))
                .with_log(StringVec::from_vec(progress.log.iter().map(|l| s(l)).collect()))
                .with_show_log(w.show_log)
                .with_details_labels(
                    s(&t("azworkspace-show-details")),
                    s(&t("azworkspace-hide-details")),
                )
                .with_on_event(app.clone(), on_page);
            let reason = if progress.finished {
                String::new()
            } else {
                t("azworkspace-installing-wait")
            };
            (p.dom(), reason)
        }
        Step::Finish => {
            let done = w.progress.done - w.progress.failed;
            let mut lines = vec![plain(&t_args(
                "azworkspace-installed-status",
                &[("count", Arg::from(done)), ("failed", Arg::from(w.progress.failed))],
            ))];
            lines.extend(w.progress.log.iter().map(|l| muted(l)));
            (pieces::column("gap: 6px; min-width: 0px;", lines).with_id(s("workspace-install-done")), String::new())
        }
    }
}

/// What a button of the install does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    Back,
    Next,
    Finish,
    Cancel,
}

/// A button of the install: the manager's data and what it does.
struct PressRef {
    app: RefAny,
    press: Press,
}

fn flow_button(app: &RefAny, label: &str, id: &str, press: Press, primary: bool, held: &str) -> Dom {
    let mut b = Button::create(s(&t(label)))
        .with_button_type(if primary { ButtonType::Primary } else { ButtonType::Default })
        .with_on_click(RefAny::new(PressRef { app: app.clone(), press }), on_press as ButtonOnClickCallbackType);
    if !held.is_empty() {
        b = b.with_disabled(s(held));
    }
    b.dom().with_id(s(id))
}

/// The install, drawn in the frame as a page: the step and how far along, the page of the step, why Next waits,
/// and the buttons. The pages are the wizard's; the frame, the look and the buttons are the workspace's.
pub(crate) fn flow(m: &Manager, app: &RefAny) -> Dom {
    let w = &m.wizard;
    let (page, reason) = page(m, app);
    let index = w.steps.iter().position(|st| *st == w.step).unwrap_or(0);
    let head = pieces::flex_row(
        "gap: 10px; align-items: baseline;",
        vec![
            heading(&t(w.step.label_key())),
            muted(&t_args("azworkspace-install-step", &[("step", Arg::from(index + 1)), ("steps", Arg::from(w.steps.len()))])),
        ],
    )
    .with_id(s("workspace-install-step"));
    let mut buttons = Vec::new();
    if can_go_back(w.step) {
        buttons.push(flow_button(app, "azworkspace-button-back", "workspace-install-back", Press::Back, false, ""));
    }
    let held = if m.busy && w.step != Step::Finish { t("azworkspace-busy") } else { reason.clone() };
    match w.step {
        Step::Finish => buttons.push(flow_button(app, "azworkspace-button-finish", "workspace-install-finish", Press::Finish, true, "")),
        Step::Ready => buttons.push(flow_button(app, "azworkspace-button-install", "workspace-install-next", Press::Next, true, &held)),
        _ => buttons.push(flow_button(app, "azworkspace-button-next", "workspace-install-next", Press::Next, true, &held)),
    }
    if !matches!(w.step, Step::Installing | Step::Finish) {
        buttons.push(flow_button(app, "azworkspace-button-cancel", "workspace-install-cancel", Press::Cancel, false, ""));
    }
    let mut children = vec![head, pieces::column("flex-shrink: 0; min-width: 0px;", vec![page]).with_id(s("workspace-install-page"))];
    if !reason.is_empty() {
        children.push(muted(&reason).with_id(s("workspace-install-reason")));
    }
    children.push(controls(buttons));
    frame_page("workspace-page-install", children)
}

/// Back goes to a step already passed, never once the install began.
fn can_go_back(step: Step) -> bool {
    !matches!(step, Step::Welcome | Step::Installing | Step::Finish)
}

/// Opens the install over the page: a new run of the wizard on its first step. Not on a phone, which installs no
/// apps.
pub(crate) fn open(m: &mut Manager) {
    let way = crate::install_way(m);
    if way == crate::InstallWay::NotHere || m.install_open {
        return;
    }
    // an install that runs is shown again, not started over
    if installs(&m.wizard) {
        m.install_open = true;
        println!("AZWORKSPACE_SCREEN wizard");
        return;
    }
    // and one that ended while another page was on show, with what failed
    if std::mem::take(&mut m.install_unseen) {
        m.install_open = true;
        println!("AZWORKSPACE_SCREEN wizard");
        return;
    }
    if way != crate::InstallWay::Open {
        return;
    }
    let package_manager = m.wizard.package_manager;
    m.wizard = Wizard::new(m.places.install_dir.to_string_lossy().into_owned(), package_manager);
    // the page of the channel holds for every app: it starts with what was chosen for them (nothing chosen: Stable, and on)
    let chosen = m.updates.policy_for("");
    m.wizard.options = options_page(chosen.channel, chosen.autoupdate);
    m.install_open = true;
    m.notice.clear();
    println!("AZWORKSPACE_SCREEN wizard");
    m.wizard.announce();
}

/// Leaves the install: the page under it is back.
pub(crate) fn close(m: &mut Manager) {
    if !m.install_open {
        return;
    }
    m.install_open = false;
    println!("AZWORKSPACE_SCREEN {}", crate::place_name(m));
}

/// Cancel: on the first step the install closes, after it the question comes first.
pub(crate) fn cancel(m: &mut Manager) {
    match m.wizard.step {
        Step::Welcome => close(m),
        Step::Installing | Step::Finish => {}
        _ => m.confirm_cancel = true,
    }
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, press)) = data.downcast_ref::<PressRef>().map(|r| (r.app.clone(), r.press)) else {
        return Update::DoNothing;
    };
    let app_ref = app.clone();
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    pressed(&mut m, &mut info, &app_ref, press);
    Update::RefreshDom
}

/// What a button of the install does.
fn pressed(m: &mut Manager, info: &mut CallbackInfo, app: &RefAny, press: Press) {
    match press {
        Press::Next => {
            if m.busy {
                return;
            }
            let (_, reason) = page(m, app);
            if !reason.is_empty() {
                return;
            }
            match m.wizard.step {
                Step::Ready => {
                    start_install(m, info, app);
                    m.wizard.step = Step::Installing;
                }
                Step::Installing if !m.wizard.progress.finished => return,
                step => m.wizard.step = model::next_step(&m.wizard.steps, step),
            }
            if m.wizard.step == Step::Destination && m.wizard.available.is_none() {
                m.wizard.available = free_space(&m.wizard.path);
            }
            m.wizard.announce();
        }
        Press::Back => {
            if can_go_back(m.wizard.step) {
                m.wizard.step = model::previous_step(&m.wizard.steps, m.wizard.step);
                m.wizard.announce();
            }
        }
        Press::Finish => {
            // the installed apps are the Updates section
            println!("AZWORKSPACE_FINISHED show_apps=true");
            m.install_open = false;
            crate::ws_host_fleet::open_view(&mut m.ws, crate::ws_nav::View::Apps);
            println!("AZWORKSPACE_SCREEN apps");
        }
        Press::Cancel => cancel(m),
    }
}

/// The channel and auto-update of the wizard hold for every app from here on: the job writes them into the config, and the window
/// goes on with them too, so that the rows, a check and a second install use what was chosen and not what the start had read.
pub(crate) fn keep_choices(m: &mut Manager) {
    m.updates.set_channel(None, m.wizard.channel());
    m.updates.set_autoupdate(None, m.wizard.autoupdate());
}

/// Starts the install of the ticked apps: the choices go into the config on the worker, the
/// apps are fetched one after the other.
fn start_install(m: &mut Manager, info: &mut CallbackInfo, app: &RefAny) {
    if let Some(pm) = m.wizard.installing_through() {
        let runs = pm.install_runs(&m.wizard.selected());
        m.wizard.progress = InstallProgress {
            total: runs.len(),
            current: t_args("azworkspace-installing-through", &[("manager", Arg::from(pm.name()))]),
            ..InstallProgress::default()
        };
        m.busy = true;
        jobs::spawn(info, app, Job::ThroughManager { manager: pm, runs }, m.fetching());
        return;
    }
    keep_choices(m);
    let apps = m.wizard.selected();
    m.wizard.progress = InstallProgress {
        total: apps.len(),
        ..InstallProgress::default()
    };
    let mut fetching = m.fetching();
    fetching.places.install_dir = std::path::PathBuf::from(&m.wizard.path);
    let default_dir = azul_appkit::update::install_dir(&m.places.azlin_dir, &Default::default());
    let install_dir = (fetching.places.install_dir != default_dir).then(|| m.wizard.path.clone());
    m.places.install_dir = fetching.places.install_dir.clone();
    m.busy = true;
    jobs::spawn(
        info,
        app,
        Job::Install {
            apps,
            channel: m.wizard.channel(),
            autoupdate: m.wizard.autoupdate(),
            install_dir,
        },
        fetching,
    );
}

extern "C" fn on_page(mut data: RefAny, _info: CallbackInfo, event: WizardPageEvent) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let w = &mut m.wizard;
    match event.kind {
        WizardPageEventKind::PathChanged => {
            w.path = event.text.as_str().to_string();
            w.available = free_space(&w.path);
            println!("AZWORKSPACE_PATH {}", w.path);
        }
        WizardPageEventKind::ComponentToggled => {
            w.components.toggle(event.index, event.checked);
            w.copied = false;
            println!("AZWORKSPACE_TOTAL {}", needed_bytes(&w.selected()));
        }
        WizardPageEventKind::OptionToggled => {
            w.options.choose(event.index, event.checked);
            println!(
                "AZWORKSPACE_CHANNEL {} autoupdate={}",
                w.channel().name(),
                w.autoupdate()
            );
        }
        WizardPageEventKind::DetailsToggled => w.show_log = event.checked,
        WizardPageEventKind::LicenseAccepted => {}
    }
    Update::RefreshDom
}

/// Copy: the package manager's command onto the clipboard.
extern "C" fn on_copy_command(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let Some(pm) = m.wizard.package_manager else {
        return Update::DoNothing;
    };
    let command = pm.install_command(&m.wizard.selected());
    info.set_clipboard_content(ClipboardContent {
        plain_text: s(&command),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
    m.wizard.copied = true;
    println!("AZWORKSPACE_COPIED {command}");
    Update::RefreshDom
}

/// One step of the install, from the worker.
pub(crate) fn installed(w: &mut Wizard, key: &str, result: &Result<String, String>) {
    let name = model::entry(key).map_or(key, |e| e.name);
    w.progress.done += 1;
    match result {
        Ok(version) => {
            w.progress.log.push(t_args(
                "azworkspace-log-installed",
                &[("app", Arg::from(name)), ("version", Arg::from(version.as_str()))],
            ));
            println!("AZWORKSPACE_INSTALLED {key} {version}");
        }
        Err(why) => {
            w.progress.failed += 1;
            w.progress.log.push(t_args(
                "azworkspace-log-failed",
                &[("app", Arg::from(name)), ("reason", Arg::from(why.as_str()))],
            ));
            println!("AZWORKSPACE_INSTALL_FAILED {key} {why}");
        }
    }
    println!("AZWORKSPACE_PROGRESS {}", w.progress.percent().round());
}

/// A command of the package manager ran: its output into the log, the step counted.
pub(crate) fn ran_manager(w: &mut Wizard, command: &str, result: &Result<Vec<String>, String>) {
    w.progress.done += 1;
    w.progress.log.push(command.to_string());
    match result {
        Ok(lines) => {
            w.progress.log.extend(lines.iter().cloned());
            println!("AZWORKSPACE_MANAGER_RAN {command}");
        }
        Err(why) => {
            w.progress.failed += 1;
            w.progress.log.push(why.clone());
            println!("AZWORKSPACE_MANAGER_FAILED {why}");
        }
    }
    println!("AZWORKSPACE_PROGRESS {}", w.progress.percent().round());
}

/// Work on an app began.
pub(crate) fn started(w: &mut Wizard, key: &str) {
    let name = model::entry(key).map_or(key, |e| e.name);
    w.progress.current = t_args("azworkspace-installing-app", &[("app", Arg::from(name))]);
}

/// Whether an install is on its way.
pub(crate) fn installs(w: &Wizard) -> bool {
    w.step == Step::Installing && !w.progress.finished
}

/// The install is done.
pub(crate) fn finished(w: &mut Wizard) {
    w.progress.finished = true;
    w.progress.current.clear();
    println!(
        "AZWORKSPACE_DONE installed={} failed={}",
        w.progress.done - w.progress.failed,
        w.progress.failed
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A manager of a TEST build of the anchors (dev-dependency feature `test-hooks`): its config
    /// spells `allow_unsigned`, so what is under test is the source, not the missing key.
    fn manager(source: Option<&str>) -> Manager {
        let json = match source {
            Some(url) => {
                format!(r#"{{"updates": {{"allow_unsigned": true, "manifest_url": "{url}"}}}}"#)
            }
            None => r#"{"updates": {"allow_unsigned": true}}"#.to_string(),
        };
        let (config, _) = azul_appkit::azlin_config::AzlinConfig::parse(&json);
        Manager::for_test(
            std::path::PathBuf::from("/tmp/azlin-test/config.json"),
            config.updates,
        )
    }

    /// X-DELTA-AZDRIVE-KEYS-36 (AZ-Y14): a package manager that asks for administrator rights was the
    /// DEFAULT way to install (`pkexec` ran as root for package names nobody owns, in an unarmed build
    /// the only route that worked). It is shown, never offered as a way and never run; the ones that
    /// do not ask for root are the default as before.
    /// Finding 23 of the code review: the person went to another page while the apps were installed, and three failed.
    #[test]
    fn an_install_that_ended_unseen_is_shown_with_what_failed() {
        let _words = crate::l10n::in_english();
        let mut m = manager(None);
        m.wizard.step = Step::Installing;
        m.wizard.progress.failed = 3;
        m.wizard.progress.finished = true;
        m.install_unseen = true;
        open(&mut m);
        if crate::install_way(&m) != crate::InstallWay::NotHere {
            assert!(m.install_open && !m.install_unseen);
            assert_eq!((m.wizard.step, m.wizard.progress.failed), (Step::Installing, 3), "the run is shown, not started over");
        }
    }

    #[test]
    fn x_delta_azdrive_keys_36_a_package_manager_that_asks_for_root_is_shown_and_never_the_way() {
        let _words = crate::l10n::in_english();
        for pm in [
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Pacman,
        ] {
            let mut w = Wizard::new(String::from("/tmp/azlin"), Some(pm));
            assert_eq!(
                w.installing_through(),
                None,
                "{}: not the default",
                pm.name()
            );
            w.choose_manager(true);
            assert_eq!(
                w.installing_through(),
                None,
                "{}: not even when asked for",
                pm.name()
            );
            assert!(
                w.steps.contains(&Step::PackageManager),
                "the page that shows the command stays"
            );
            assert!(
                w.steps.contains(&Step::Destination),
                "Azlin's own way has its destination"
            );
        }
        for pm in [
            PackageManager::Homebrew,
            PackageManager::Flatpak,
            PackageManager::Winget,
        ] {
            let mut w = Wizard::new(String::from("/tmp/azlin"), Some(pm));
            assert_eq!(
                w.installing_through(),
                Some(pm),
                "{}: no root: the default",
                pm.name()
            );
            w.choose_manager(false);
            assert_eq!(w.installing_through(), None);
            w.choose_manager(true);
            assert_eq!(w.installing_through(), Some(pm));
        }
        // the page of a root manager has no choice to make, and still shows the command
        let mut m = manager(None);
        m.wizard = Wizard::new(String::from("/tmp/azlin"), Some(PackageManager::Apt));
        m.wizard.step = Step::PackageManager;
        let (dom, reason) = page(&m, &RefAny::new(0u8));
        assert_eq!(reason, "");
        assert!(
            !crate::has_id(&dom, "workspace-pm-choice"),
            "no choice offered"
        );
        assert!(
            crate::has_id(&dom, "workspace-pm-command"),
            "the command is shown"
        );
        assert!(
            crate::has_id(&dom, "workspace-pm-copy"),
            "and can be copied"
        );
    }

    /// REVIEW Y1: a build with no root key does not claim a signature check, and holds Install
    /// with the real reason - the missing key - whether or not a source is typed.
    #[test]
    fn y1_a_build_without_a_key_says_so_and_holds_install_instead_of_claiming_a_signature_check() {
        let _words = crate::l10n::in_english();
        let mut updates = azul_appkit::azlin_config::UpdatesSection::default();
        updates.manifest_url = Some("https://example.org/{app}/{channel}.json".to_string());
        let mut m = Manager::for_test(
            std::path::PathBuf::from("/tmp/azlin-test/config.json"),
            updates,
        );
        let welcome = welcome_text(&m);
        assert!(
            !welcome.contains("checked against its signature"),
            "{welcome}"
        );
        assert!(
            welcome.contains("has no update signing key"),
            "{welcome}"
        );
        m.wizard.step = Step::Ready;
        let (_, reason) = page(&m, &RefAny::new(0u8));
        assert_eq!(reason, t("azworkspace-ready-no-key"));
        // The test build that spells its choice says what it checks, which is not a signature.
        let test = manager(Some("https://example.org/{app}/{channel}.json"));
        let welcome = welcome_text(&test);
        assert!(
            !welcome.contains("checked against its signature"),
            "{welcome}"
        );
        assert!(welcome.contains("checksum"), "{welcome}");
    }

    /// The Updates page asks for the update source beside the channel: a first run has none
    /// configured, and the wizard is where the user meets that.
    #[test]
    fn the_updates_page_asks_for_the_update_source() {
        let _words = crate::l10n::in_english();
        let mut m = manager(None);
        m.wizard.step = Step::Channel;
        let (dom, reason) = page(&m, &RefAny::new(0u8));
        assert!(crate::has_id(&dom, "workspace-source"), "a field for the update source");
        assert!(crate::has_id(&dom, "workspace-source-help"), "a line that explains it");
        assert_eq!(reason, "", "the page itself never holds Next");
    }

    /// Without an update source nothing can be fetched: Install waits and says why, instead of
    /// failing every app with a path to a config file.
    #[test]
    fn without_an_update_source_install_waits_and_says_why() {
        let _words = crate::l10n::in_english();
        let mut m = manager(None);
        m.wizard.step = Step::Ready;
        let (_, reason) = page(&m, &RefAny::new(0u8));
        assert_eq!(reason, t("azworkspace-ready-no-source"));
        assert!(!reason.starts_with("azworkspace-"), "a sentence, not a key: {reason}");
        let mut m = manager(Some("https://example.org/{app}/{channel}.json"));
        m.wizard.step = Step::Ready;
        let (_, reason) = page(&m, &RefAny::new(0u8));
        assert_eq!(reason, "", "with a source Install may go");
    }

    /// X-DELTA-AZDRIVE-KEYS-37: what the welcome page claims about the check of an app follows the
    /// keys the manager was built with - "checked against its signature" only with a key, "not
    /// available" without one - whatever `UPDATE_ROOT_KEYS` says today.
    #[test]
    fn x_delta_azdrive_keys_37_the_welcome_claims_the_signature_only_with_a_key() {
        let _words = crate::l10n::in_english();
        let mut unarmed = manager(None);
        unarmed.updates = azul_appkit::azlin_config::UpdatesSection::default();
        unarmed.keys = &[];
        let mut armed = manager(None);
        armed.updates = azul_appkit::azlin_config::UpdatesSection::default();
        armed.keys = &["1:3:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"];
        let without = welcome_text(&unarmed);
        let with = welcome_text(&armed);
        assert_ne!(without, with, "the claim follows the keys");
        assert!(
            with.contains(&crate::t(model::Proof::Signed.welcome_key())),
            "{with}"
        );
        assert!(
            without.contains(&crate::t(model::Proof::Unavailable.welcome_key())),
            "{without}"
        );
    }
}
